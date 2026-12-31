//! Golden test: reports captured from a real SpaceMouse Pro (046D:C62B,
//! bcdDevice 0x0437, InputReportByteLength 7) with
//! `hidmon --raw`, 2026-12-09, 3DxWare 10.9.14 installed.

use tidy3dmouse_hid::{Decoder, Event, VirtualKey, button_to_vkey, lookup};

fn hex(s: &str) -> Vec<u8> {
    s.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

#[test]
fn axes_capture() {
    let mut d = Decoder::new();
    let cases = [
        ("01 FD FF 00 00 00 00", [-3, 0, 0, 0, 0, 0]),
        ("02 00 00 08 00 00 00", [-3, 0, 0, 0, 8, 0]),
        ("01 23 00 1C 00 00 00", [35, 28, 0, 0, 8, 0]),
        ("02 2E 00 E6 FF FB FF", [35, 28, 0, 46, -26, -5]),
        ("02 9F FF 5E 01 06 00", [35, 28, 0, -97, 350, 6]),
        ("01 60 FF 29 00 6B 00", [-160, 41, 107, -97, 350, 6]),
        ("02 00 00 B2 FE 1B FF", [-160, 41, 107, 0, -334, -229]),
        ("01 00 00 00 00 00 00", [0, 0, 0, 0, -334, -229]),
        ("02 00 00 00 00 00 00", [0, 0, 0, 0, 0, 0]),
    ];
    for (raw, want) in cases {
        assert_eq!(d.feed(&hex(raw)), Ok(Event::Motion(want)), "{raw}");
    }
}

#[test]
fn buttons_capture() {
    use VirtualKey::*;
    let pro = lookup(0x046D, 0xC62B).unwrap();
    let cases = [
        ("03 01 00 00 00 00 00", Menu),
        ("03 02 00 00 00 00 00", Fit),
        ("03 04 00 00 00 00 00", Top),
        ("03 10 00 00 00 00 00", Right),
        ("03 20 00 00 00 00 00", Front),
        ("03 00 01 00 00 00 00", RollCw),
        ("03 00 10 00 00 00 00", K1),
        ("03 00 20 00 00 00 00", K2),
        ("03 00 40 00 00 00 00", K3),
        ("03 00 80 00 00 00 00", K4),
        ("03 00 00 40 00 00 00", Esc),
        ("03 00 00 80 00 00 00", Alt),
        ("03 00 00 00 01 00 00", Shift),
        ("03 00 00 00 02 00 00", Ctrl),
        ("03 00 00 00 04 00 00", Rotate),
    ];
    let mut d = Decoder::new();
    let release = hex("03 00 00 00 00 00 00");
    for (raw, key) in cases {
        let ev = d.feed(&hex(raw)).unwrap();
        let changes: Vec<_> = ev.button_changes().collect();
        assert_eq!(changes.len(), 1, "{raw}");
        let (bit, down) = changes[0];
        assert!(down);
        assert_eq!(button_to_vkey(pro, bit), Some(key), "{raw}");
        let up = d.feed(&release).unwrap();
        assert_eq!(up.button_changes().collect::<Vec<_>>(), vec![(bit, false)]);
    }
}
