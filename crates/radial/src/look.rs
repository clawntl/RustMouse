//! How the menu looks, whatever draws it.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::{INNER, OUTER};

/// Half the space between two items.
pub const GAP: f32 = 2.5;
/// Rounding of the items' corners.
pub const CORNER: f32 = 7.0;
/// Width and height of an icon.
pub const ICON: f32 = 34.0;
/// Between an icon and its label.
pub const SPACE: f32 = 4.0;

/// 0xRRGGBB.
pub type Rgb = u32;

/// Colours of the menu.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub(crate) item: Rgb,
    pub(crate) hub: Rgb,
    pub(crate) text: Rgb,
    pub(crate) faint: Rgb,
    pub(crate) accent: Rgb,
}

impl Theme {
    pub const DARK: Self = Self {
        item: 0x2B2D31,
        hub: 0x1E1F22,
        text: 0xF2F3F5,
        faint: 0xA3A7AE,
        accent: 0x4C8DFF,
    };
    pub const LIGHT: Self = Self {
        item: 0xFBFBFC,
        hub: 0xEDEEF0,
        text: 0x1B1C1E,
        faint: 0x5E6269,
        accent: 0x1F6FEB,
    };

    pub(crate) fn is_dark(&self) -> bool {
        luminance(self.item) < 0.5
    }

    /// The item under the pointer: a tint of the accent colour, so that text
    /// and icons stay readable.
    pub(crate) fn hover(&self) -> Rgb {
        let (a, b) = (self.item.to_be_bytes(), self.accent.to_be_bytes());
        u32::from_be_bytes([0, 1, 2, 3].map(|i| {
            let (a, b) = (f32::from(a[i]), f32::from(b[i]));
            (a + (b - a) * 0.24) as u8
        }))
    }
}

/// Perceived brightness, 0 to 1.
pub fn luminance(c: Rgb) -> f32 {
    let [_, r, g, b] = c.to_be_bytes().map(f32::from);
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

/// Between two colours.
pub fn mix(from: Rgb, to: Rgb, part: f32) -> Rgb {
    [16, 8, 0].into_iter().fold(0, |c, shift| {
        let at = |c: Rgb| (c >> shift & 0xFF) as f32;
        let v = at(from) + (at(to) - at(from)) * part;
        c | (v.round() as Rgb) << shift
    })
}

/// The point at `radius` in the direction `angle` (0 up, clockwise).
pub fn polar(radius: f32, angle: f32) -> (f32, f32) {
    let (sin, cos) = (angle - FRAC_PI_2).sin_cos();
    (radius * cos, radius * sin)
}

/// How much each item is highlighted, from 0 to 1, on the way to its state.
#[derive(Debug, Clone, PartialEq)]
pub struct Glow(Vec<f32>);

impl Glow {
    /// At its end, with one item lit.
    pub fn of(count: usize, lit: Option<usize>) -> Self {
        Self((0..count).map(|i| f32::from(lit == Some(i))).collect())
    }

    pub(crate) fn at(&self, item: usize) -> f32 {
        self.0.get(item).copied().unwrap_or(0.0)
    }

    /// Goes on by a part of the whole way. False if there was nothing to do.
    pub fn step(&mut self, lit: Option<usize>, part: f32) -> bool {
        let mut moved = false;
        for (i, glow) in self.0.iter_mut().enumerate() {
            let to = f32::from(lit == Some(i));
            let next = *glow + (to - *glow).clamp(-part, part);
            moved |= next != *glow;
            *glow = next;
        }
        moved
    }
}

/// Width for the text of an item, in the middle of the ring.
pub fn item_width(count: usize) -> f32 {
    let chord = 2.0 * (INNER + OUTER) / 2.0 * (TAU / count.max(2) as f32 / 2.0).sin();
    (chord - 8.0).clamp(40.0, 108.0)
}
