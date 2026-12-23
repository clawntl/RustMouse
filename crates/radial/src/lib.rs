//! The radial menu: a round pop-up menu at the mouse pointer.
//!
//! [`open`] shows it on a thread of its own, and that thread ends with the
//! menu. The application underneath keeps the keyboard focus. Ways to
//! choose:
//!
//! - point and click;
//! - point and press the device key again;
//! - hold the device key, point, and let go.
//!
//! Esc, a click in the middle or outside, or another window coming to the
//! front closes it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(windows)]
mod draw;
pub mod icon;
#[cfg(target_os = "linux")]
mod linux;
mod look;
pub mod soft;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use draw::{Canvas, render};
pub use icon::draw as draw_icon;
#[cfg(target_os = "linux")]
pub use linux::{animations, open};
pub use look::{Glow, Theme};
#[cfg(not(windows))]
pub use soft::{Canvas, render};
#[cfg(windows)]
pub use win::{animations, open};

/// Outer radius of the ring at 96 dpi.
pub const OUTER: f32 = 196.0;
/// Inner radius of the ring.
pub const INNER: f32 = 66.0;
/// Room for the shadow around the ring.
pub const MARGIN: f32 = 26.0;
/// Pointing still counts this far out, so nobody has to aim.
pub const REACH: f32 = OUTER * 1.7;

/// What a menu shows. The first item is at the top, the others follow
/// clockwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<Item>,
}

/// One item of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    /// An SVG or PNG file, made for a light background.
    pub icon: Option<Vec<u8>>,
}

/// The item of `count` in the direction (`x` right, `y` down) from the
/// middle, in units at 96 dpi.
pub fn item_at(count: usize, x: f32, y: f32) -> Option<usize> {
    let distance = x.hypot(y);
    if count == 0 || !(INNER..=REACH).contains(&distance) {
        return None;
    }
    let turn = x.atan2(-y) / std::f32::consts::TAU;
    let i = (turn * count as f32).round() as isize;
    Some(i.rem_euclid(count as isize) as usize)
}

const NOTHING: u8 = 0;
const PRESSED: u8 = 1;
const RELEASED: u8 = 2;
const CLOSE: u8 = 3;

/// Passes the device key on to an open menu. Does nothing once the menu is
/// closed.
#[derive(Debug, Clone, Default)]
pub struct Control(Arc<AtomicU8>);

impl Control {
    /// The key that opened the menu was pressed again: chooses what the
    /// mouse points at, or closes the menu.
    pub fn pressed(&self) {
        self.0.store(PRESSED, Ordering::Relaxed);
    }

    /// The key was let go: chooses, if it was held while pointing.
    pub fn released(&self) {
        self.0.store(RELEASED, Ordering::Relaxed);
    }

    /// Closes the menu without a choice.
    pub fn close(&self) {
        self.0.store(CLOSE, Ordering::Relaxed);
    }

    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    fn take(&self) -> u8 {
        self.0.swap(NOTHING, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions() {
        // Up, right, down, left.
        assert_eq!(item_at(4, 0.0, -100.0), Some(0));
        assert_eq!(item_at(4, 100.0, 0.0), Some(1));
        assert_eq!(item_at(4, 0.0, 100.0), Some(2));
        assert_eq!(item_at(4, -100.0, 0.0), Some(3));
        // Either side of straight up is still the first item.
        assert_eq!(item_at(8, 20.0, -100.0), Some(0));
        assert_eq!(item_at(8, -20.0, -100.0), Some(0));
        assert_eq!(item_at(8, -100.0, -100.0), Some(7));
        // The middle, and far away.
        assert_eq!(item_at(8, 10.0, 10.0), None);
        assert_eq!(item_at(8, 0.0, -REACH - 1.0), None);
        assert_eq!(item_at(0, 0.0, -100.0), None);
    }
}
