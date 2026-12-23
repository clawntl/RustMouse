//! Decoding of 3D mouse HID input reports.
//!
//! Report layouts [inferred from the HID report descriptors seen by
//! open-source drivers; to verify on the device in phase 0]:
//!
//! | ID | Payload | Devices |
//! |----|---------|---------|
//! | 1 | TX, TY, TZ as `i16` LE (6 bytes) | older 046D devices |
//! | 1 | TX, TY, TZ, RX, RY, RZ as `i16` LE (12 bytes) | newer 256F devices |
//! | 2 | RX, RY, RZ as `i16` LE (6 bytes) | older 046D devices |
//! | 3 | button bitmask, LE, bit n = HID button n + 1 | all |
//!
//! Axes are in the device's HID frame (X right, Y towards the user, Z down);
//! conversion to the SiApp frame belongs to the server, not to this layer.
//!
//! Reports are passed in including their report-ID byte, as Windows
//! `ReadFile` and hidapi both return them.

/// Index of each axis in [`Axes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Axis {
    Tx = 0,
    Ty = 1,
    Tz = 2,
    Rx = 3,
    Ry = 4,
    Rz = 5,
}

/// Six raw axis values: TX, TY, TZ, RX, RY, RZ.
pub type Axes = [i16; 6];

/// Report ID carrying translation (or all six axes on newer devices).
pub const REPORT_TRANSLATION: u8 = 1;
/// Report ID carrying rotation on older devices.
pub const REPORT_ROTATION: u8 = 2;
/// Report ID carrying the button bitmask.
pub const REPORT_BUTTONS: u8 = 3;

/// HID output report 4 switches the LED; any non-zero SiSetLEDs mask turns
/// it on (HIDDev.dll 10.8.26171.3006 `UdDevSetLEDs` and `0x180033ab0`,
/// SHA-256 `d7b4c561…8c58`). PID 0xC63C takes colour commands instead,
/// which are not decoded.
pub fn led_report(pid: u16, on: bool) -> Option<[u8; 2]> {
    (pid != 0xC63C).then_some([4, u8::from(on)])
}

/// Something a report changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// An axis report arrived. Carries the full current axis state.
    Motion(Axes),
    /// The button state changed.
    Buttons {
        /// Previous bitmask.
        old: u64,
        /// New bitmask.
        new: u64,
    },
}

impl Event {
    /// For a [`Event::Buttons`] event, iterates `(bit, pressed)` for every bit
    /// that changed.
    pub fn button_changes(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        let (old, new) = match *self {
            Event::Buttons { old, new } => (old, new),
            Event::Motion(_) => (0, 0),
        };
        let changed = old ^ new;
        (0..64u32)
            .filter(move |b| changed & (1 << b) != 0)
            .map(move |b| (b, new & (1 << b) != 0))
    }
}

/// Why a report was not decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// The report was empty.
    Empty,
    /// The report ID is not one this decoder handles.
    UnknownReport(u8),
    /// A known report ID with a payload too short to decode.
    Short {
        /// Report ID.
        id: u8,
        /// Payload length (without the ID byte).
        len: usize,
    },
    /// Buttons report that did not change the state.
    Unchanged,
}

/// Stateful report decoder for one device.
#[derive(Debug, Clone, Default)]
pub struct Decoder {
    axes: Axes,
    buttons: u64,
}

fn axes3(p: &[u8]) -> [i16; 3] {
    [0, 1, 2].map(|i| i16::from_le_bytes([p[2 * i], p[2 * i + 1]]))
}

impl Decoder {
    /// A decoder with everything at rest.
    pub fn new() -> Self {
        Self::default()
    }

    /// Current axis state.
    pub fn axes(&self) -> Axes {
        self.axes
    }

    /// Current button bitmask.
    pub fn buttons(&self) -> u64 {
        self.buttons
    }

    /// Feeds one input report (starting with its report ID).
    pub fn feed(&mut self, report: &[u8]) -> Result<Event, Skip> {
        let (&id, payload) = report.split_first().ok_or(Skip::Empty)?;
        let short = Skip::Short {
            id,
            len: payload.len(),
        };
        match id {
            REPORT_TRANSLATION if payload.len() >= 12 => {
                self.axes[..3].copy_from_slice(&axes3(payload));
                self.axes[3..].copy_from_slice(&axes3(&payload[6..]));
                Ok(Event::Motion(self.axes))
            }
            REPORT_TRANSLATION if payload.len() >= 6 => {
                self.axes[..3].copy_from_slice(&axes3(payload));
                Ok(Event::Motion(self.axes))
            }
            REPORT_ROTATION if payload.len() >= 6 => {
                self.axes[3..].copy_from_slice(&axes3(payload));
                Ok(Event::Motion(self.axes))
            }
            REPORT_TRANSLATION | REPORT_ROTATION => Err(short),
            REPORT_BUTTONS if !payload.is_empty() => {
                let mut bytes = [0u8; 8];
                let n = payload.len().min(8);
                bytes[..n].copy_from_slice(&payload[..n]);
                let new = u64::from_le_bytes(bytes);
                let old = std::mem::replace(&mut self.buttons, new);
                if old == new {
                    Err(Skip::Unchanged)
                } else {
                    Ok(Event::Buttons { old, new })
                }
            }
            REPORT_BUTTONS => Err(short),
            other => Err(Skip::UnknownReport(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(v: &[i16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn report(id: u8, payload: &[u8]) -> Vec<u8> {
        let mut r = vec![id];
        r.extend_from_slice(payload);
        r
    }

    #[test]
    fn split_axes() {
        let mut d = Decoder::new();
        let ev = d.feed(&report(1, &le(&[10, -20, 350]))).unwrap();
        assert_eq!(ev, Event::Motion([10, -20, 350, 0, 0, 0]));
        let ev = d.feed(&report(2, &le(&[-350, 1, -1]))).unwrap();
        assert_eq!(ev, Event::Motion([10, -20, 350, -350, 1, -1]));
        assert_eq!(d.axes()[Axis::Rx as usize], -350);
    }

    #[test]
    fn combined_axes() {
        let mut d = Decoder::new();
        let ev = d.feed(&report(1, &le(&[1, 2, 3, 4, 5, 6]))).unwrap();
        assert_eq!(ev, Event::Motion([1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn padded_reports_decode() {
        // Windows pads reads to InputReportByteLength.
        let mut d = Decoder::new();
        let mut p = le(&[7, 8, 9]);
        p.resize(12, 0);
        assert_eq!(
            d.feed(&report(2, &p[..6])).unwrap(),
            Event::Motion([0, 0, 0, 7, 8, 9])
        );
    }

    #[test]
    fn buttons() {
        let mut d = Decoder::new();
        let ev = d.feed(&report(3, &[0x01, 0x10, 0, 0])).unwrap();
        assert_eq!(
            ev,
            Event::Buttons {
                old: 0,
                new: 0x1001
            }
        );
        assert_eq!(
            ev.button_changes().collect::<Vec<_>>(),
            vec![(0, true), (12, true)]
        );
        assert_eq!(
            d.feed(&report(3, &[0x01, 0x10, 0, 0])),
            Err(Skip::Unchanged)
        );
        let ev = d.feed(&report(3, &[0, 0x10, 0, 0x04])).unwrap();
        assert_eq!(
            ev.button_changes().collect::<Vec<_>>(),
            vec![(0, false), (26, true)]
        );
        assert_eq!(d.buttons(), 0x0400_1000);
    }

    #[test]
    fn rejects() {
        let mut d = Decoder::new();
        assert_eq!(d.feed(&[]), Err(Skip::Empty));
        assert_eq!(d.feed(&[1, 0, 0]), Err(Skip::Short { id: 1, len: 2 }));
        assert_eq!(d.feed(&[3]), Err(Skip::Short { id: 3, len: 0 }));
        assert_eq!(d.feed(&[0x17, 1]), Err(Skip::UnknownReport(0x17)));
    }
}
