//! What a HID report descriptor says about a 3D mouse.
//!
//! Windows answers these questions itself (`HidP_GetCaps`); on Linux the
//! descriptor is read from `/sys/class/hidraw/*/device/report_descriptor`.
//! Items are as in "Device Class Definition for HID 1.11", §6.2.2.

use crate::devices::{USAGE_MULTI_AXIS_CONTROLLER, USAGE_PAGE_GENERIC_DESKTOP};

const USAGE_PAGE_BUTTON: u32 = 9;
/// X, Y, Z, Rx, Ry and Rz of the generic desktop page.
const AXES: std::ops::RangeInclusive<u32> = 0x30..=0x35;

/// The multi-axis collection of a device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    /// Smallest and largest value of the axes, if the device calls them
    /// absolute. The older ones call them relative.
    pub range: Option<(i32, i32)>,
    /// How many buttons it declares; not all of them need to exist.
    pub buttons: u32,
}

/// Global items, which last until they are changed.
#[derive(Clone, Copy, Default)]
struct Globals {
    page: u32,
    min: i32,
    max: i32,
}

impl Layout {
    /// Reads a report descriptor. `None` if it has no multi-axis collection:
    /// then it is not a 3D mouse.
    pub fn parse(descriptor: &[u8]) -> Option<Self> {
        let mut found = None;
        let mut globals = Globals::default();
        let mut stack = Vec::new();
        // Usages with their page in the upper half, and a range of them.
        let mut usages: Vec<u32> = Vec::new();
        let mut range = (None, None);
        let mut depth = 0u32;
        let mut inside = false;
        let mut rest = descriptor;
        while let Some((&prefix, after)) = rest.split_first() {
            if prefix == 0xFE {
                // A long item: its size, a tag, the data. None are defined.
                rest = after.get(2 + usize::from(*after.first()?)..)?;
                continue;
            }
            let size = [0, 1, 2, 4][usize::from(prefix & 3)];
            // The descriptor may be cut off; what was read counts.
            let Some((data, next)) = after.split_at_checked(size) else {
                break;
            };
            rest = next;
            let mut bytes = [0; 4];
            bytes[..size].copy_from_slice(data);
            let value = u32::from_le_bytes(bytes);
            let signed = match size {
                1 => i32::from(value as u8 as i8),
                2 => i32::from(value as u16 as i16),
                _ => value as i32,
            };
            let usage = if size == 4 {
                value
            } else {
                globals.page << 16 | value
            };
            match prefix & 0xFC {
                0x04 => globals.page = value,
                0x14 => globals.min = signed,
                // Above a minimum that is not negative it has no sign.
                0x24 if globals.min >= 0 => globals.max = value as i32,
                0x24 => globals.max = signed,
                0xA4 => stack.push(globals),
                0xB4 => globals = stack.pop().unwrap_or(globals),
                0x08 => usages.push(usage),
                0x18 => range.0 = Some(usage),
                0x28 => range.1 = Some(usage),
                0xA0 => {
                    let wanted = u32::from(USAGE_PAGE_GENERIC_DESKTOP) << 16
                        | u32::from(USAGE_MULTI_AXIS_CONTROLLER);
                    if depth == 0 {
                        inside = usages.first() == Some(&wanted);
                        if inside {
                            found.get_or_insert(Self::default());
                        }
                    }
                    depth += 1;
                }
                0xC0 => depth = depth.saturating_sub(1),
                // An input that is not just padding.
                0x80 if inside && value & 1 == 0 => {
                    let layout = found.get_or_insert_default();
                    let ends = range.0.zip(range.1);
                    let first = usages.first().copied().or(range.0).unwrap_or(0);
                    let axes = first >> 16 == u32::from(USAGE_PAGE_GENERIC_DESKTOP)
                        && AXES.contains(&(first & 0xFFFF));
                    if axes && value & 4 == 0 {
                        layout.range = Some((globals.min, globals.max));
                    }
                    if first >> 16 == USAGE_PAGE_BUTTON {
                        let many = ends.map_or(0, |(a, b)| b.saturating_sub(a).min(255) + 1);
                        layout.buttons += many + usages.len() as u32;
                    }
                }
                _ => {}
            }
            // Main items use up the usages in front of them.
            if prefix & 0x0C == 0 {
                usages.clear();
                range = (None, None);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made up after the reports that a SpaceMouse Pro sends.
    const RELATIVE: &[u8] = &[
        0x05, 0x01, 0x09, 0x08, 0xA1, 0x01, // multi-axis controller
        0xA1, 0x00, 0x85, 0x01, 0x16, 0xA2, 0xFE, 0x26, 0x5E, 0x01, // -350 to 350
        0x09, 0x30, 0x09, 0x31, 0x09, 0x32, 0x75, 0x10, 0x95, 0x03, 0x81, 0x06,
        0xC0, // X, Y, Z
        0xA1, 0x02, 0x85, 0x03, 0x05, 0x09, 0x19, 0x01, 0x29, 0x02, 0x15, 0x00, 0x25, 0x01, 0x75,
        0x01, 0x95, 0x02, 0x81, 0x02, // buttons 1 and 2
        0x95, 0x0E, 0x81, 0x03, 0xC0, 0xC0,
    ];

    #[test]
    fn older_device() {
        let expect = Layout {
            range: None,
            buttons: 2,
        };
        assert_eq!(Layout::parse(RELATIVE), Some(expect));
    }

    #[test]
    fn newer_device() {
        let mut d = RELATIVE.to_vec();
        let at = d.windows(2).position(|w| w == [0x81, 0x06]).unwrap();
        d[at + 1] = 0x02;
        assert_eq!(Layout::parse(&d).unwrap().range, Some((-350, 350)));
    }

    #[test]
    fn other_devices() {
        // A mouse, which has X and Y as well.
        let mut d = RELATIVE.to_vec();
        d[3] = 0x02;
        assert_eq!(Layout::parse(&d), None);
        assert_eq!(Layout::parse(&[]), None);
    }

    #[test]
    fn after_another_collection() {
        let mut d = vec![0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0xC0];
        d.extend(RELATIVE);
        assert_eq!(Layout::parse(&d).unwrap().buttons, 2);
    }

    #[test]
    fn never_panics() {
        for cut in 0..RELATIVE.len() {
            Layout::parse(&RELATIVE[..cut]);
            for value in [0, 0x7F, 0xFE, 0xFF] {
                let mut d = RELATIVE.to_vec();
                d[cut] = value;
                Layout::parse(&d);
            }
        }
    }
}
