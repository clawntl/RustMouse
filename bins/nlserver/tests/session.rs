//! A web page's whole session: a client that answers with what Onshape
//! answered (`crates/nl-proto/tests/traces/onshape.wamp`), over TLS, on our
//! bridge, siappdll and rmservice, all in this process.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use nlserver::cert::{Identity, provider};
use nlserver::server::{Options, Server, stock_address};
use rmservice::device::Input;
use rmservice::server::Device;
use rmservice::win::{InputSender, Service};
use rustmouse_dllexports::built_file;
use rustmouse_hid::VirtualKey;
use rustmouse_nl_proto::discovery::NlProxyInfo;
use rustmouse_spw_proto::event::Event;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::IpAddr;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{WebSocketStream, client_async};

const ORIGIN: &str = "https://cad.onshape.com";
/// The time between a page's frames.
const FRAME: Duration = Duration::from_millis(8);

/// rmservice in this process, under a name prefix, with a fake device; and
/// our siappdll, loaded so that the bridge finds it.
fn device_server(prefix: &str) -> InputSender {
    let options = rmservice::win::Options {
        prefix: prefix.to_owned(),
        stock_message: true,
        idle_exit: None,
        hid: false,
        foreground: None,
        settings: None,
        bridge: None,
        rpc: None,
    };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send(service.sender()).unwrap();
        service.run().unwrap();
    });
    let input = rx.recv().unwrap();
    input.send(Input::Added(Device {
        pid: 0xC62B,
        version: 0x0437,
        name: "SpaceMouse Pro".into(),
        buttons: 15,
        path: "fake".into(),
    }));
    let dll = built_file(Some("rustmouse-siappdll"), "siappdll.dll");
    let dll = rustmouse_capi::wide(dll.to_str().unwrap());
    // SAFETY: a NUL-terminated path of our own DLL.
    let dll = unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(dll.as_ptr()) };
    assert!(!dll.is_null());
    input
}

/// The bridge on free ports, until it has been idle for a while.
fn bridge(identity: &Identity) -> ((u16, u16), std::thread::JoinHandle<()>) {
    let options = Options {
        ports: (0, 0),
        idle_exit: Some(Duration::from_millis(300)),
        ..Options::new(identity.server_config().unwrap())
    };
    let (tx, rx) = channel();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let server = Server::bind(options).await.unwrap();
            tx.send(server.ports().unwrap()).unwrap();
            server.run().await.unwrap();
        });
    });
    (rx.recv().unwrap(), thread)
}

/// Connects like a browser that trusts only our authority.
async fn connect(identity: &Identity, port: u16) -> TlsStream<TcpStream> {
    let mut roots = RootCertStore::empty();
    roots.add(identity.ca().unwrap()).unwrap();
    let config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = TcpStream::connect((stock_address(), port)).await.unwrap();
    let name = ServerName::IpAddress(IpAddr::V4(stock_address().into()));
    let tls = TlsConnector::from(Arc::new(config));
    tls.connect(name, tcp).await.unwrap()
}

struct Page {
    socket: WebSocketStream<TlsStream<TcpStream>>,
    calls: u32,
    topic: String,
    /// The answers to `self:read`; anything else is an unknown property.
    view: BTreeMap<&'static str, Value>,
    /// Every read and update that came in.
    log: Vec<(String, Value)>,
    /// Results of the page's own calls.
    results: BTreeMap<String, Value>,
    moving: bool,
    time: f64,
}

impl Page {
    async fn send(&mut self, v: Value) {
        self.socket
            .send(Message::text(v.to_string()))
            .await
            .unwrap();
    }

    async fn call(&mut self, args: &[Value]) -> String {
        self.calls += 1;
        let id = format!("0.{}", self.calls);
        let mut m = vec![json!(2), json!(id)];
        m.extend_from_slice(args);
        self.send(Value::Array(m)).await;
        id
    }

    async fn update(&mut self, properties: Value) -> String {
        let topic = json!(self.topic);
        self.call(&[json!("3dx_rpc:update"), topic, properties])
            .await
    }

    async fn result(&mut self, args: &[Value]) -> Value {
        let id = self.call(args).await;
        self.until(&id, |p| p.results.contains_key(&id)).await;
        self.results.remove(&id).unwrap()
    }

    /// Lives the page's life until `done`.
    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        let mut frame = Instant::now() + FRAME;
        while !done(self) {
            tokio::select! {
                m = self.socket.next() => self.message(m.unwrap().unwrap()).await,
                () = sleep_until(frame), if self.moving => {
                    frame = Instant::now() + FRAME;
                    self.time += 8.0;
                    self.update(json!({"frame": {"time": self.time}})).await;
                }
                () = sleep_until(end) => panic!("no {what} after {:#?}", self.log),
            }
        }
    }

    async fn message(&mut self, m: Message) {
        let Message::Text(text) = m else { return };
        let m: Value = serde_json::from_str(&text).unwrap();
        match m[0].as_u64().unwrap() {
            3 => {
                let id = m[1].as_str().unwrap().to_owned();
                self.results.insert(id, m[2].clone());
            }
            4 => panic!("refused: {m}"),
            8 => {
                assert_eq!(m[1], json!(self.topic));
                let (id, name) = (&m[2][1], m[2][4].as_str().unwrap());
                let answer = if m[2][2] == "self:read" {
                    self.log.push((format!("read {name}"), Value::Null));
                    match self.view.get(name) {
                        Some(v) => json!([3, id, v]),
                        None => json!([
                            4,
                            id,
                            "self:read#generic",
                            format!("{name} unknown property")
                        ]),
                    }
                } else if name == "view.target" {
                    self.log.push((name.to_owned(), m[2][5].clone()));
                    let why = "view.target unknown property";
                    json!([4, id, "self:update#generic", why])
                } else {
                    let value = m[2][5].clone();
                    self.log.push((name.to_owned(), value.clone()));
                    if name == "motion" {
                        self.moving = value == true;
                    }
                    if let Some(v) = self.view.get_mut(name) {
                        *v = value;
                    }
                    json!([3, id, null])
                };
                self.send(answer).await;
            }
            _ => panic!("{m}"),
        }
    }

    fn count(&self, name: &str, value: Value) -> usize {
        let entry = (name.to_owned(), value);
        self.log.iter().filter(|e| **e == entry).count()
    }
}

/// Onshape's answers (`onshape.wamp`, t=83679 to 83691).
fn onshape() -> BTreeMap<&'static str, Value> {
    let extents = json!([
        -0.04908990350689499,
        -0.03986753415922,
        -0.11178490676872789,
        0.04908990350689499,
        0.03986753415922,
        -0.009877825966400421
    ]);
    let model = json!([
        -0.042000025,
        -2.5000000000000006e-06,
        -0.030001395274828,
        0.042000025,
        0.0270741314615285,
        0.019897398978993598
    ]);
    let affine = json!([
        0.8660254057273916,
        0.49999999663470657,
        6.730586890502096e-09,
        0,
        -0.25,
        0.4330126941204071,
        0.8660253882408142,
        0,
        0.4330126941204071,
        -0.75,
        0.5,
        0,
        0.026340754027635357,
        -0.03208770937363648,
        0.02536368519727132,
        1
    ]);
    let front = json!([1, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1]);
    let system = json!([1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1]);
    BTreeMap::from([
        ("selection.empty", json!(true)),
        ("view.perspective", json!(false)),
        ("view.affine", affine),
        (
            "view.target",
            json!([
                0.022093119099736214,
                -0.024634525179862976,
                0.02046637050807476
            ]),
        ),
        ("view.constructionPlane", Value::Null),
        ("view.extents", extents),
        ("coordinateSystem", system),
        ("views.front", front),
        ("model.extents", model),
        ("hit.lookat", Value::Null),
    ])
}

fn numbers(v: &Value) -> Vec<f64> {
    let list = v.as_array().unwrap();
    list.iter().map(|x| x.as_f64().unwrap()).collect()
}

/// siappdll's files for the page's commands and icons. It puts them in the
/// user's own folder, named after the process.
fn published() -> Vec<(String, String)> {
    let base = std::env::var("LOCALAPPDATA").unwrap();
    let own = format!("{}.", std::process::id());
    let files = std::fs::read_dir(format!(r"{base}\3Dconnexion\3DxWare\Cfg\Ext"));
    let files = files.into_iter().flatten().flatten();
    files
        .map(|f| (f.file_name().to_string_lossy().into_owned(), f.path()))
        .filter(|(name, _)| name.starts_with(&own))
        .map(|(name, path)| (name, std::fs::read_to_string(path).unwrap_or_default()))
        .collect()
}

async fn page(identity: &Identity, ports: (u16, u16), input: &InputSender) {
    // Finding the bridge.
    let mut https = connect(identity, ports.0).await;
    let request = format!(
        "GET /3dconnexion/nlproxy HTTP/1.1\r\nHost: 127.51.68.120\r\nOrigin: {ORIGIN}\r\n\r\n"
    );
    https.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    https.read_to_string(&mut reply).await.unwrap();
    let (_, body) = reply.split_once("\r\n\r\n").unwrap();
    assert_eq!(NlProxyInfo::parse(body).unwrap().port, ports.1);

    // Without the subprotocol it is no page.
    let plain = format!("wss://127.51.68.120:{}/", ports.1).into_client_request();
    let stream = connect(identity, ports.1).await;
    assert!(client_async(plain.unwrap(), stream).await.is_err());

    let mut request = format!("wss://127.51.68.120:{}/", ports.1)
        .into_client_request()
        .unwrap();
    let headers = request.headers_mut();
    headers.insert("Sec-WebSocket-Protocol", "wamp".parse().unwrap());
    headers.insert("Origin", ORIGIN.parse().unwrap());
    let stream = connect(identity, ports.1).await;
    let (mut socket, response) = client_async(request, stream).await.unwrap();
    assert_eq!(response.headers()["Sec-WebSocket-Protocol"], "wamp");
    assert_eq!(response.headers()["Server"], "3DxNLServer");

    let welcome = socket.next().await.unwrap().unwrap().into_text().unwrap();
    let welcome: Value = serde_json::from_str(&welcome).unwrap();
    assert_eq!((&welcome[0], &welcome[2]), (&json!(0), &json!(1)));
    let mut p = Page {
        socket,
        calls: 0,
        topic: String::new(),
        view: onshape(),
        log: Vec::new(),
        results: BTreeMap::new(),
        moving: false,
        time: 8000.0,
    };

    // Setting up, as Onshape does it.
    p.send(json!([1, "3dx_rpc", "wss://127.51.68.120/3dconnexion#"]))
        .await;
    p.send(json!([1, "3dconnexion", "wss://127.51.68.120/3dconnexion"]))
        .await;
    p.send(json!([1, "self", format!("{ORIGIN}/documents/x")]))
        .await;
    let create = json!("3dx_rpc:create");
    let mouse = p
        .result(&[create.clone(), json!("3dconnexion:3dmouse"), json!("0.6.0")])
        .await;
    let options = json!({"version": 0.6, "name": "Onshape", "rowMajorOrder": false});
    let controller = json!("3dconnexion:3dcontroller");
    let controller = p
        .result(&[create, controller, mouse["connexion"].clone(), options])
        .await;
    p.topic = format!("3dconnexion:3dcontroller/{}", controller["instance"]);
    assert!(p.log.is_empty(), "calls before the page listens");
    p.send(json!([5, p.topic])).await;
    p.update(json!({"focus": true})).await;
    p.update(json!({"frame": {"timingSource": 1}})).await;
    let tree = json!({"nodes": [{"id": "Sketch", "label": "Sketch", "type": 0, "nodes": [
        {"id": "Action_Id_Sketch", "label": "Commands", "type": 1, "nodes": [
            {"id": "extrude", "label": "Extrude", "type": 2, "description": ""}]}]}]});
    p.update(json!({"commands": {"activeSet": "Sketch", "tree": tree}}))
        .await;
    let icon = json!({"id": "extrude", "type": 3, "index": 0, "data": "PHN2Zy8+"});
    let last = p.update(json!({"images": [icon]})).await;
    p.until("set-up", |p| p.results.contains_key(&last)).await;
    assert_eq!(p.results.remove(&last), Some(json!({})));
    p.until("settings", |p| {
        p.log.iter().any(|(n, _)| n == "settings.changed")
    })
    .await;
    assert_eq!(p.log[0], ("hit.selectionOnly".into(), json!(false)));
    let files = published();
    for (kind, id) in [("commands.xml", "extrude"), ("images.xml", "extrude")] {
        let found = files
            .iter()
            .any(|(n, text)| n.ends_with(kind) && text.contains(id));
        assert!(found, "no {id} in {kind}: {files:?}");
    }

    // The cap: right, then released.
    p.log.clear();
    let before = p.view["view.affine"].clone();
    input.send(Input::Motion([200, 0, 0, 0, 0, 0]));
    p.until("frames", |p| p.count("transaction", json!(0)) >= 5)
        .await;
    input.send(Input::Motion([0; 6]));
    p.until("the end", |p| p.count("motion", json!(false)) == 1)
        .await;
    assert_eq!(p.count("motion", json!(true)), 1);
    let writes: Vec<&(String, Value)> = p
        .log
        .iter()
        .filter(|(n, _)| !n.starts_with("read "))
        .collect();
    let first = writes.iter().position(|(n, _)| n == "transaction").unwrap();
    assert_eq!(writes[first].1, json!(1));
    let mut inside = false;
    for (name, value) in &writes {
        match name.as_str() {
            "transaction" => inside = *value != 0,
            "view.affine" | "view.extents" => assert!(inside, "{name} outside a frame"),
            _ => {}
        }
    }
    // Reads wait for the page, so there are none between the frames.
    let start = p.log.iter().position(|(n, _)| n == "transaction").unwrap();
    let end = p.log.iter().rposition(|(n, _)| n == "transaction").unwrap();
    assert!(
        p.log[start..end]
            .iter()
            .all(|(n, _)| !n.starts_with("read "))
    );
    // It pans in every frame: the camera, and the target straight ahead of
    // it, at the depth stock wrote (`onshape.wamp`, t=83737).
    let mut last = numbers(&before);
    let mut frames = 0;
    for pair in writes.windows(2) {
        let [(first, target), (second, m)] = pair else {
            unreachable!()
        };
        if second == "view.affine" {
            assert_eq!(first, "view.target");
            let (target, m) = (numbers(target), numbers(m));
            let ahead: Vec<f64> = (0..3)
                .map(|k| (0..3).map(|i| (target[i] - m[12 + i]) * m[4 * k + i]).sum())
                .collect();
            assert!(ahead[0].abs() < 1e-9 && ahead[1].abs() < 1e-9, "{ahead:?}");
            assert!((ahead[2] + 0.009878).abs() < 1e-6, "{ahead:?}");
            assert!((0..3).any(|i| m[12 + i] != last[12 + i]), "stands still");
            last = m;
            frames += 1;
        }
    }
    assert!(frames >= 4, "{frames} frames");
    // Along its own x axis, and without turning.
    let after = &p.view["view.affine"];
    let at = |m: &Value, i: usize| m[i].as_f64().unwrap();
    let way: f64 = (0..3)
        .map(|i| (at(after, 12 + i) - at(&before, 12 + i)) * at(&before, i))
        .sum();
    assert!(way.abs() > 1e-4, "moved by {way}");
    assert!((0..12).all(|i| (at(after, i) - at(&before, i)).abs() < 1e-9));

    // A button with one of the page's commands, and one with a view.
    for pressed in [true, false] {
        input.send(Input::Event(Event::App {
            pressed: pressed.into(),
            action_id: "extrude".into(),
        }));
    }
    p.until("the command", |p| {
        p.count("commands.activeCommand", json!("extrude")) == 1
            && p.count("commands.activeCommand", json!("")) == 1
    })
    .await;
    p.log.clear();
    input.send(Input::Button(VirtualKey::Top, true));
    input.send(Input::Button(VirtualKey::Top, false));
    p.until("the top view", |p| p.count("motion", json!(false)) == 1)
        .await;
    // `views.front` has z up; from the top the camera looks along -z.
    let axis = &p.view["view.affine"];
    assert!((at(axis, 10) - 1.0).abs() < 1e-6, "{axis}");

    // Without the focus the device is not the page's.
    let last = p.update(json!({"focus": false})).await;
    p.until("no focus", |p| p.results.contains_key(&last)).await;
    p.log.clear();
    input.send(Input::Motion([200, 0, 0, 0, 0, 0]));
    let quiet = timeout(Duration::from_millis(200), p.socket.next()).await;
    assert!(quiet.is_err(), "{quiet:?}");
    p.socket.close(None).await.unwrap();
}

#[test]
fn onshape_session() {
    let folder: PathBuf = std::env::temp_dir().join(format!("rmnl-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // SAFETY: the only test here, and no other thread runs yet.
    unsafe {
        std::env::set_var("RUSTMOUSE_PREFIX", format!("rmnl-{}-", std::process::id()));
        // The settings of the real Onshape stay out of it.
        std::env::set_var("APPDATA", &folder);
    }
    let prefix = std::env::var("RUSTMOUSE_PREFIX").unwrap();
    let input = device_server(&prefix);
    let identity = Identity::generate(stock_address()).unwrap();
    // As the bridge itself uses it: from its files.
    identity.save(&folder.join("web")).unwrap();
    let identity = Identity::load(&folder.join("web")).unwrap();
    let (ports, thread) = bridge(&identity);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(page(&identity, ports, &input));
    // With the page gone, the bridge cleans up and exits.
    thread.join().unwrap();
    assert_eq!(published(), []);
    std::fs::remove_dir_all(&folder).unwrap();
}
