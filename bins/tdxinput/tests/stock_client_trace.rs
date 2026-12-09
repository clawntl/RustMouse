//! Golden test: what the stock TDxInput.dll (1.3.26171.3006, 3DxWare
//! 10.9.14) showed `examples/tdxclient.rs` on 2026-12-09. The same checks
//! apply to our TDxInput.dll once it exists: run the client against it and
//! compare (docs/spec/tdxinput.md).

use std::collections::HashMap;

fn load() -> Vec<String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/traces/stock.tdxclient");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn fields(line: &str) -> HashMap<&str, &str> {
    line.split(' ')
        .filter_map(|kv| kv.split_once('='))
        .collect()
}

#[test]
fn stock_tdxclient() {
    let lines = load();
    let first = |prefix: &str| {
        lines
            .iter()
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix} line"))
            .as_str()
    };

    // TDxInfo.RevisionNumber is the DLL version without the build number.
    assert_eq!(fields(first("info "))["revision"], "1.3.26171");
    // Device.Type is the USB product id (SpaceMouse Pro 0xC62B), already
    // before Connect; IsConnected flips on Connect.
    let before = fields(first("device "));
    assert_eq!(before["type"], "50731");
    assert_eq!(before["connected"], "0");
    // All three connection points accept a sink (first cookie is 1).
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.starts_with("advise ") && l.ends_with("cookie=1"))
            .count(),
        3
    );
    assert_eq!(fields(first("loadpreferences "))["ok"], "true");
    let c = fields(first("connect "));
    assert_eq!((c["ok"], c["connected"]), ("true", "1"));

    // Keyboard: 15 keys, all programmable; names follow the device's
    // button bits (index = siapp button number), blank where unused.
    let k = fields(first("keyboard "));
    assert_eq!((k["keys"], k["programmable"]), ("15", "15"));
    let names: Vec<&str> = lines
        .iter()
        .filter(|l| l.starts_with("key n="))
        .map(|l| {
            l.split("name=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(
        names,
        [
            "Menu", "Fit", "T", "", "R", "F", "", "", "Roll +", "", "", "", "1", "2", "3"
        ]
    );

    // Sensor at rest: zero vectors, period 16.67 ms.
    assert!(first("sensor initial ").ends_with("period=16.67"));

    // Events.
    let mut down = Vec::new();
    let mut up = Vec::new();
    let mut sensor = 0;
    for l in lines.iter().filter(|l| l.starts_with("event ")) {
        let kind = l.split(' ').nth(2).unwrap();
        let f = fields(l);
        match kind {
            "keydown" => down.push(f["code"].parse::<i32>().unwrap()),
            "keyup" => up.push(f["code"].parse::<i32>().unwrap()),
            "devicechange" => {}
            "sensor" => {
                sensor += 1;
                let g = |k: &str| f[k].parse::<f64>().unwrap();
                // Translation in device units; Length is its norm.
                let tl = (g("tx").powi(2) + g("ty").powi(2) + g("tz").powi(2)).sqrt();
                assert!((tl - g("tlen")).abs() < 1e-6, "{l}");
                // Rotation: unit axis and an angle, or all zero at rest.
                let rl = (g("rx").powi(2) + g("ry").powi(2) + g("rz").powi(2)).sqrt();
                assert!(g("angle") == 0.0 || (rl - 1.0).abs() < 1e-6, "{l}");
                assert!(g("angle") >= 0.0);
                // Period while moving: the event period (16 ms).
                assert_eq!(g("period"), 16.0);
            }
            other => panic!("unexpected event {other}"),
        }
    }
    assert_eq!(sensor, 150, "trace keeps 150 sensor events");
    // Key codes are the siapp button numbers; Menu (31) also fires 32.
    assert_eq!(down, [31, 32, 5, 3, 9, 6]);
    assert_eq!(up, down, "every KeyDown has its KeyUp");

    let d = fields(first("disconnect "));
    assert_eq!((d["ok"], d["connected"]), ("true", "0"));
}
