//! How fast the cap moves things.

use serde::{Deserialize, Serialize};

/// Speeds are kept in this range.
pub const SPEED: std::ops::RangeInclusive<f32> = 0.1..=5.0;

/// How motion is changed on its way to applications.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speed {
    /// Of everything.
    pub overall: f32,
    /// Move X, Y, Z, then turn X, Y, Z, in the frame applications see.
    pub axes: [f32; 6],
    /// Directions that go the other way.
    pub reversed: [bool; 6],
    /// Directions that do nothing.
    pub off: [bool; 6],
    /// Only the strongest direction counts.
    pub dominant: bool,
}

impl Default for Speed {
    fn default() -> Self {
        Self {
            overall: 1.0,
            axes: [1.0; 6],
            reversed: [false; 6],
            off: [false; 6],
            dominant: false,
        }
    }
}

impl Speed {
    /// The axes an application gets.
    pub fn apply(&self, axes: [i32; 6]) -> [i32; 6] {
        let limit = |v: f32| {
            if v.is_finite() {
                v.clamp(*SPEED.start(), *SPEED.end())
            } else {
                1.0
            }
        };
        let mut out = axes;
        for (i, v) in out.iter_mut().enumerate() {
            let sign = if self.reversed[i] { -1.0 } else { 1.0 };
            let factor = if self.off[i] { 0.0 } else { sign };
            let factor = factor * limit(self.overall) * limit(self.axes[i]);
            *v = (*v as f32 * factor).round() as i32;
        }
        if self.dominant {
            let top = (0..6).rev().max_by_key(|&i| out[i].unsigned_abs());
            for (i, v) in out.iter_mut().enumerate() {
                if Some(i) != top {
                    *v = 0;
                }
            }
        }
        out
    }
}
