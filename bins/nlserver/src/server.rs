//! The bridge's two ports: discovery over HTTPS and the WebSocket
//! (`docs/spec/nlproxy.md` §1).

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tidy3dmouse_nl_proto::discovery::{
    HOST, HTTPS_PORT, NLPROXY_PATH, NlProxyInfo, SERVER_HEADER, SUBPROTOCOL, WSS_PORT,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::accept_hdr_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode, header};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::page::{BACKLOG, Link};
use crate::session::Session;

/// The stock bridge's version. Pages may compare it.
const VERSION: &str = "1.5.0.21893";
/// A script for the browser's script manager. Onshape uses a 3D mouse only
/// where the browser says that it runs on Windows or a Mac.
#[cfg(not(windows))]
pub const SCRIPT_PATH: &str = "/tidy3dmouse.user.js";
/// Written after how the project spacenav-ws gets around it (MIT license).
#[cfg(not(windows))]
const SCRIPT: &str = include_str!("tidy3dmouse.user.js");
/// For a handshake, a request, and for a message to leave.
const PATIENCE: Duration = Duration::from_secs(10);
/// The largest request head.
const HEAD: usize = 16 * 1024;
/// The largest message: an app's icons come in one.
const MESSAGE: usize = 32 * 1024 * 1024;
/// Connections at a time.
const CONNECTIONS: usize = 128;

/// The stock address.
pub fn stock_address() -> Ipv4Addr {
    HOST.parse().expect("an IPv4 address")
}

/// How to run a server.
pub struct Options {
    /// The address to listen at.
    pub address: Ipv4Addr,
    /// The discovery port and the WebSocket port; 0 for any.
    pub ports: (u16, u16),
    /// The bridge's certificate.
    pub tls: Arc<ServerConfig>,
    /// Exit after this long without a connection. `None`: never.
    pub idle_exit: Option<Duration>,
}

impl Options {
    /// The stock address and ports.
    pub fn new(tls: Arc<ServerConfig>) -> Self {
        Self {
            address: stock_address(),
            ports: (HTTPS_PORT, WSS_PORT),
            tls,
            idle_exit: Some(Duration::from_secs(600)),
        }
    }
}

/// Counts what is connected.
struct Activity {
    connections: AtomicUsize,
    last: Mutex<Instant>,
}

/// One connection, until dropped.
struct Alive(Arc<Activity>);

impl Alive {
    fn new(activity: &Arc<Activity>) -> Option<Self> {
        let n = activity.connections.fetch_add(1, Ordering::SeqCst);
        let alive = Self(activity.clone());
        (n < CONNECTIONS).then_some(alive)
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        *self.0.last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A bridge that listens.
pub struct Server {
    discovery: TcpListener,
    sockets: TcpListener,
    tls: TlsAcceptor,
    idle_exit: Option<Duration>,
}

impl Server {
    /// Takes the ports. Fails if another bridge has them.
    pub async fn bind(options: Options) -> io::Result<Self> {
        let at = |port| SocketAddr::from((options.address, port));
        Ok(Self {
            discovery: TcpListener::bind(at(options.ports.0)).await?,
            sockets: TcpListener::bind(at(options.ports.1)).await?,
            tls: options.tls.into(),
            idle_exit: options.idle_exit,
        })
    }

    /// The ports it listens at: discovery, WebSocket.
    pub fn ports(&self) -> io::Result<(u16, u16)> {
        let port = |l: &TcpListener| l.local_addr().map(|a| a.port());
        Ok((port(&self.discovery)?, port(&self.sockets)?))
    }

    /// Serves pages until it has been idle for long enough.
    pub async fn run(self) -> io::Result<()> {
        let (_, port) = self.ports()?;
        let activity = Arc::new(Activity {
            connections: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
        });
        loop {
            tokio::select! {
                c = self.discovery.accept() => {
                    if let Some((tcp, alive)) = accepted(c, &activity).await {
                        let tls = self.tls.clone();
                        tokio::spawn(async move {
                            let _alive = alive;
                            if let Err(e) = discovery(tcp, tls, port).await {
                                tracing::debug!(%e, "discovery");
                            }
                        });
                    }
                }
                c = self.sockets.accept() => {
                    if let Some((tcp, alive)) = accepted(c, &activity).await {
                        let tls = self.tls.clone();
                        tokio::spawn(async move {
                            if let Err(e) = socket(tcp, tls, alive).await {
                                tracing::info!(%e, "connection ended");
                            }
                        });
                    }
                }
                () = idle(&activity, self.idle_exit) => return Ok(()),
            }
        }
    }
}

/// Resolves when nothing has been connected for `limit`.
async fn idle(activity: &Activity, limit: Option<Duration>) {
    let Some(limit) = limit else {
        return std::future::pending().await;
    };
    loop {
        let last = *activity.last.lock().unwrap_or_else(|e| e.into_inner());
        let left = if activity.connections.load(Ordering::SeqCst) == 0 {
            match limit.checked_sub(last.elapsed()) {
                Some(left) if !left.is_zero() => left,
                _ => return,
            }
        } else {
            limit
        };
        tokio::time::sleep(left).await;
    }
}

async fn accepted(
    connection: io::Result<(TcpStream, SocketAddr)>,
    activity: &Arc<Activity>,
) -> Option<(TcpStream, Alive)> {
    match connection {
        Ok((tcp, _)) => {
            // Frames are small and must not wait for each other.
            let _ = tcp.set_nodelay(true);
            Some((tcp, Alive::new(activity)?))
        }
        Err(e) => {
            tracing::warn!(%e, "accept");
            // Out of something; trying again at once would not help.
            tokio::time::sleep(Duration::from_millis(100)).await;
            None
        }
    }
}

async fn handshake(tcp: TcpStream, tls: &TlsAcceptor) -> io::Result<TlsStream<TcpStream>> {
    timeout(PATIENCE, tls.accept(tcp)).await?
}

/// Answers one HTTPS request.
async fn discovery(tcp: TcpStream, tls: TlsAcceptor, port: u16) -> io::Result<()> {
    let mut stream = handshake(tcp, &tls).await?;
    let request = async {
        let mut head = Vec::new();
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut part = [0; 1024];
            let n = stream.read(&mut part).await?;
            if n == 0 || head.len() > HEAD {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            head.extend_from_slice(&part[..n]);
        }
        Ok(head)
    };
    let head = timeout(PATIENCE, request).await??;
    let reply = respond(&String::from_utf8_lossy(&head), port);
    stream.write_all(reply.as_bytes()).await?;
    stream.shutdown().await
}

/// The reply to a request, given its head.
fn respond(head: &str, port: u16) -> String {
    let mut lines = head.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (request.next(), request.next().unwrap_or_default());
    let field = |name: &str| {
        let fields = lines.clone().filter_map(|l| l.split_once(':'));
        let mut values = fields.filter(|(n, _)| n.eq_ignore_ascii_case(name));
        values.next().map(|(_, v)| v.trim())
    };
    let known = target.split('?').next() == Some(NLPROXY_PATH);
    #[cfg(not(windows))]
    if method == Some("GET") && target.split('?').next() == Some(SCRIPT_PATH) {
        return format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/javascript; charset=utf-8\r\n\
             Content-Length: {}\r\nX-Content-Type-Options: nosniff\r\n\
             Cache-Control: no-cache\r\nConnection: close\r\n\r\n{SCRIPT}",
            SCRIPT.len()
        );
    }
    let (status, body) = match method {
        Some("GET") if known => {
            let info = NlProxyInfo {
                port,
                version: VERSION.to_owned(),
            };
            ("200 OK", info.to_stock_body())
        }
        // Browsers ask first before a public page may reach this computer.
        Some("OPTIONS") if known => ("204 No Content", String::new()),
        Some("GET" | "OPTIONS") => ("404 Not Found", String::new()),
        _ => ("405 Method Not Allowed", String::new()),
    };
    let mut reply = format!("HTTP/1.1 {status}\r\nServer: {SERVER_HEADER}\r\n");
    let mut add = |name: &str, value: &str| {
        reply.push_str(&format!("{name}: {value}\r\n"));
    };
    if let Some(origin) = field("Origin").filter(|o| o.bytes().all(|b| b.is_ascii_graphic())) {
        add("Access-Control-Allow-Origin", origin);
        add("Vary", "Origin");
        if method == Some("OPTIONS") {
            add("Access-Control-Allow-Methods", "GET, OPTIONS");
            add("Access-Control-Allow-Headers", "Accept, Content-Type");
            if field("Access-Control-Request-Private-Network") == Some("true") {
                add("Access-Control-Allow-Private-Network", "true");
            }
        }
    }
    if !body.is_empty() {
        add("Content-Type", "application/json; charset=utf-8");
    }
    if !status.starts_with("204") {
        add("Content-Length", &body.len().to_string());
    }
    add("Cache-Control", "no-cache");
    add("X-Content-Type-Options", "nosniff");
    add("Connection", "close");
    reply + "\r\n" + &body
}

type Fault = Box<dyn std::error::Error + Send + Sync>;

/// Serves one page.
async fn socket(tcp: TcpStream, tls: TlsAcceptor, alive: Alive) -> Result<(), Fault> {
    let stream = handshake(tcp, &tls).await?;
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MESSAGE))
        .max_frame_size(Some(MESSAGE));
    let accept = accept_hdr_async_with_config(stream, upgrade, Some(limits));
    let (mut sink, mut source) = timeout(PATIENCE, accept).await??.split();
    let (out, mut messages) = mpsc::channel::<String>(BACKLOG);
    let link = Arc::new(Link::new(out));
    let mut session = Session::new(link.clone(), alive)?;
    let writer = async {
        while let Some(m) = messages.recv().await {
            timeout(PATIENCE, sink.send(Message::text(m))).await??;
        }
        Ok::<(), Fault>(())
    };
    let reader = async {
        while let Some(m) = source.next().await {
            match m? {
                Message::Text(text) => {
                    if let Err(e) = session.message(&text) {
                        tracing::warn!(%e, "bad message");
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
            if link.is_closed() {
                break;
            }
        }
        Ok::<(), Fault>(())
    };
    tokio::select! {
        r = writer => r,
        r = reader => r,
    }
}

/// Accepts pages that speak WAMP v1. Any web site may ask, as with the stock
/// bridge: it gets nothing but the motion of the device, and only while it
/// says that its own view has the focus.
fn upgrade(request: &Request, mut response: Response) -> Result<Response, ErrorResponse> {
    let list = request.headers().get_all(header::SEC_WEBSOCKET_PROTOCOL);
    let offered = list
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|p| p.trim() == SUBPROTOCOL);
    if !offered {
        let mut refusal = ErrorResponse::new(None);
        *refusal.status_mut() = StatusCode::BAD_REQUEST;
        return Err(refusal);
    }
    let origin = request.headers().get(header::ORIGIN);
    tracing::info!(?origin, "page connected");
    let headers = response.headers_mut();
    headers.insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static(SUBPROTOCOL),
    );
    headers.insert(header::SERVER, HeaderValue::from_static(SERVER_HEADER));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_replies() {
        let get = "GET /3dconnexion/nlproxy HTTP/1.1\r\nHost: 127.51.68.120:8181\r\n\
                   Origin: https://cad.onshape.com\r\n\r\n";
        let reply = respond(get, WSS_PORT);
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\nServer: 3DxNLServer\r\n"));
        assert!(reply.contains("\r\nAccess-Control-Allow-Origin: https://cad.onshape.com\r\n"));
        assert!(reply.contains("\r\nContent-Length: 44\r\n"));
        assert!(
            reply.ends_with("\r\n\r\n{ \"port\" : 8182, \"version\" : \"1.5.0.21893\" }"),
            "{reply}"
        );

        let ask = get.replace("GET", "OPTIONS").replace(
            "Origin",
            "Access-Control-Request-Private-Network: true\r\nOrigin",
        );
        let reply = respond(&ask, WSS_PORT);
        assert!(reply.starts_with("HTTP/1.1 204 "));
        assert!(reply.contains("\r\nAccess-Control-Allow-Private-Network: true\r\n"));

        assert!(respond("GET / HTTP/1.1\r\n\r\n", 1).starts_with("HTTP/1.1 404 "));
        #[cfg(not(windows))]
        {
            let script = respond("GET /tidy3dmouse.user.js HTTP/1.1\r\n\r\n", 1);
            assert!(script.starts_with("HTTP/1.1 200 ") && script.ends_with(SCRIPT));
        }
        assert!(respond("POST /3dconnexion/nlproxy HTTP/1.1\r\n\r\n", 1).contains(" 405 "));
        assert!(respond("\r\n\r\n", 1).contains(" 405 "));
    }
}
