//! Keyboard shortcuts as text: `Ctrl+Shift+S`, or several one after the
//! other: `Ctrl+0, Ctrl+1`.

use crate::profile::KeyStroke;

/// Held keys, in the order they are written. By Windows virtual-key code.
const MODIFIERS: [(&str, u16); 4] = [
    ("Ctrl", 0xA2),
    ("Alt", 0xA4),
    ("Shift", 0xA0),
    ("Win", 0x5B),
];

/// Keys that are not a letter, a digit or an F key.
const NAMED: [(&str, u16); 50] = [
    ("Esc", 0x1B),
    ("Enter", 0x0D),
    ("Tab", 0x09),
    ("Space", 0x20),
    ("Backspace", 0x08),
    ("Delete", 0x2E),
    ("Insert", 0x2D),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Pause", 0x13),
    ("PrintScreen", 0x2C),
    ("Num0", 0x60),
    ("Num1", 0x61),
    ("Num2", 0x62),
    ("Num3", 0x63),
    ("Num4", 0x64),
    ("Num5", 0x65),
    ("Num6", 0x66),
    ("Num7", 0x67),
    ("Num8", 0x68),
    ("Num9", 0x69),
    ("Num+", 0x6B),
    ("Num-", 0x6D),
    ("Num*", 0x6A),
    ("Num/", 0x6F),
    // The code says where the key is on a US keyboard.
    ("=", 0xBB),
    ("Comma", 0xBC),
    ("-", 0xBD),
    (".", 0xBE),
    ("/", 0xBF),
    (";", 0xBA),
    ("`", 0xC0),
    ("[", 0xDB),
    ("\\", 0xDC),
    ("]", 0xDD),
    ("BrowserBack", 0xA6),
    ("BrowserForward", 0xA7),
    ("VolumeMute", 0xAD),
    ("VolumeDown", 0xAE),
    ("VolumeUp", 0xAF),
    ("MediaNext", 0xB0),
    ("MediaPrevious", 0xB1),
    ("MediaStop", 0xB2),
    ("MediaPlay", 0xB3),
];

fn key(name: &str) -> Option<u16> {
    let same = |n: &&(&str, u16)| n.0.eq_ignore_ascii_case(name);
    if let Some(k) = NAMED.iter().find(same) {
        return Some(k.1);
    }
    let upper = name.to_ascii_uppercase();
    match upper.as_bytes() {
        [c @ (b'A'..=b'Z' | b'0'..=b'9')] => Some(u16::from(*c)),
        [b'F', ..] => match upper[1..].parse() {
            Ok(n @ 1..=24u16) => Some(0x6F + n),
            _ => None,
        },
        _ => None,
    }
}

fn name(key: u16) -> Option<String> {
    if let Some(k) = NAMED.iter().find(|k| k.1 == key) {
        return Some(k.0.into());
    }
    match key {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(key as u8).into()),
        0x70..=0x87 => Some(format!("F{}", key - 0x6F)),
        _ => None,
    }
}

/// Reads shortcuts. `None` if there is something it does not know.
pub fn parse(text: &str) -> Option<Vec<KeyStroke>> {
    let mut out = Vec::new();
    for chord in text.split(',') {
        let mut rest = chord.trim();
        let mut held = Vec::new();
        'modifiers: loop {
            for (name, vk) in MODIFIERS {
                let start = rest.get(..name.len()).unwrap_or("");
                if start.eq_ignore_ascii_case(name)
                    && let Some(r) = rest[name.len()..].trim_start().strip_prefix('+')
                {
                    rest = r.trim_start();
                    if !held.contains(&vk) {
                        held.push(vk);
                    }
                    continue 'modifiers;
                }
            }
            break;
        }
        let key = key(rest)?;
        out.extend(held.iter().map(|&k| (k, true)));
        out.extend([(key, true), (key, false)]);
        out.extend(held.iter().rev().map(|&k| (k, false)));
    }
    Some(out)
}

/// The text for key strokes, for what [`parse`] can make.
pub fn text(keys: &[KeyStroke]) -> String {
    let mut held: Vec<u16> = Vec::new();
    let mut chords = Vec::new();
    for &(key, pressed) in keys {
        let modifier = MODIFIERS.iter().any(|m| m.1 == key);
        if modifier && pressed {
            held.push(key);
        } else if modifier {
            held.retain(|&k| k != key);
        } else if pressed {
            let mut chord = String::new();
            for (name, _) in MODIFIERS.iter().filter(|m| held.contains(&m.1)) {
                chord += name;
                chord.push('+');
            }
            chords.push(chord + &name(key).unwrap_or_else(|| format!("key {key:#x}")));
        }
    }
    chords.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for s in [
            "A",
            "Ctrl+Z",
            "Ctrl+Alt+Shift+F12",
            "Ctrl+0, Ctrl+1",
            "Esc",
            "Ctrl+Num+",
            "Shift+Comma",
            "Win+=",
        ] {
            assert_eq!(text(&parse(s).unwrap()), s);
        }
        let same = parse(" shift + ctrl+ s ").unwrap();
        assert_eq!(text(&same), "Ctrl+Shift+S");
        // Everything that goes down comes up.
        assert_eq!(same.iter().filter(|k| k.1).count() * 2, same.len());
    }

    #[test]
    fn nonsense() {
        for s in ["", "Ctrl", "Ctrl+", "Ctrl+Foo", "F25", "A,", "é", "AB"] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
}
