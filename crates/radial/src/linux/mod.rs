//! The menu on the screen, under Linux.
//!
//! On Wayland the menu is a layer above all windows
//! (`wlr-layer-shell-unstable-v1`: KDE Plasma, Sway, Hyprland, COSMIC and
//! others, but not GNOME). Elsewhere it is a window of X11, through XWayland
//! if need be. The application keeps the keyboard in both cases.

mod wayland;
mod x11;

use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::look::{Glow, Theme, luminance};
use crate::soft::Canvas;
use crate::{CLOSE, Control, MARGIN, Menu, NOTHING, OUTER, PRESSED, RELEASED, item_at};

/// Holding the device key at least this long means "choose on release".
const HOLD: Duration = Duration::from_millis(250);
/// Fading and growing in.
const FADE: Duration = Duration::from_millis(120);
/// Fading out. The choice does not wait for it.
const LEAVE: Duration = Duration::from_millis(90);
/// How long a highlight takes.
const LIGHT: Duration = Duration::from_millis(80);
/// The size it grows from.
const SMALL: f32 = 0.92;
/// How often there is something to do.
const FRAME: Duration = Duration::from_millis(10);

type Failure = Box<dyn Error + Send + Sync>;
/// What was chosen, and what is left to do: fading out.
type Outcome = (Option<usize>, Box<dyn FnOnce()>);

/// Shows the menu that `menu` makes at the mouse pointer. `done` gets the
/// chosen item, or `None`, on the menu's thread once the menu takes no more
/// input; it may still be fading out then. `menu` runs on that thread too, so
/// it may read files.
pub fn open(
    menu: impl FnOnce() -> Menu + Send + 'static,
    done: impl FnOnce(Option<usize>) + Send + 'static,
) -> Control {
    let control = Control::default();
    let theirs = control.clone();
    std::thread::spawn(move || {
        // `done` has to run whatever happens, or the key stays with a menu
        // that is gone.
        let shown = catch_unwind(AssertUnwindSafe(|| run(menu(), &theirs)));
        let shown = shown.unwrap_or_else(|_| Err("it panicked".into()));
        match shown {
            Ok((choice, leave)) => {
                done(choice);
                leave();
            }
            Err(e) => {
                tracing::error!(%e, "radial menu failed");
                done(None);
            }
        }
    });
    control
}

fn run(menu: Menu, control: &Control) -> Result<Outcome, Failure> {
    let theme = Theme::system();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        match wayland::Shell::connect()? {
            Some(shell) => return shell.run(menu, theme, control),
            None => tracing::debug!("no layers here, so a window of X11"),
        }
    }
    x11::run(menu, theme, control)
}

/// There is no common setting to switch animations off.
pub fn animations() -> bool {
    true
}

impl Theme {
    /// Dark or light like the user's desktop, with the user's accent colour.
    pub fn system() -> Self {
        static LAST: Mutex<Option<Theme>> = Mutex::new(None);

        let set = |theme| *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(theme);
        let last = *LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(theme) = last {
            // Asking takes a while. The next menu has it if it changed.
            std::thread::spawn(move || set(ask()));
            return theme;
        }
        let theme = ask();
        set(theme);
        theme
    }
}

/// Asks the desktop's portal (`org.freedesktop.appearance`).
fn ask() -> Theme {
    let light = setting("color-scheme").is_some_and(|a| a.ends_with(" 2"));
    let mut theme = if light { Theme::LIGHT } else { Theme::DARK };
    let accent = setting("accent-color").and_then(|a| accent(&a));
    if let Some(c) = accent {
        // An accent the ring's own colour would not show.
        if (luminance(c) - luminance(theme.item)).abs() > 0.12 {
            theme.accent = c;
        }
    }
    theme
}

fn setting(name: &str) -> Option<String> {
    const ASK: [&str; 9] = [
        "--user",
        "--timeout=2",
        "call",
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        "Read",
        "ss",
        "org.freedesktop.appearance",
    ];
    let answer = Command::new("busctl").args(ASK).arg(name).output().ok()?;
    let answer = String::from_utf8(answer.stdout).ok()?;
    Some(answer.trim_end().to_owned()).filter(|a| !a.is_empty())
}

/// `v v (ddd) 0.2 0.5 1`. Values outside 0 to 1 mean that there is none.
fn accent(answer: &str) -> Option<u32> {
    let parts = answer.split_whitespace().rev().take(3);
    let parts: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
    let [b, g, r] = parts[..] else { return None };
    [r, g, b].into_iter().try_fold(0, |c, v| {
        let byte = (0.0..=1.0).contains(&v).then(|| (v * 255.0).round() as u32);
        Some(c << 8 | byte?)
    })
}

/// The menu while it is open: what it looks like from moment to moment.
struct Frames {
    canvas: Canvas,
    scale: f32,
    count: usize,
    glow: Glow,
    hover: Option<usize>,
    start: Instant,
    last: Instant,
    grown: bool,
}

impl Frames {
    fn new(menu: Menu, theme: Theme, scale: f32) -> Result<Self, Failure> {
        let count = menu.items.len();
        let now = Instant::now();
        Ok(Self {
            canvas: Canvas::new(menu, theme, scale)?,
            scale,
            count,
            glow: Glow::of(count, None),
            hover: None,
            start: now,
            last: now,
            grown: false,
        })
    }

    /// Width and height in pixels.
    fn size(&self) -> i32 {
        self.canvas.size
    }

    /// From its corner to its middle, in pixels.
    fn half(&self) -> f32 {
        (OUTER + MARGIN) * self.scale
    }

    /// Follows the pointer, in pixels from the middle. Gives the menu's
    /// opacity if it was drawn again.
    fn step(&mut self, pointer: Option<(f32, f32)>) -> Option<f32> {
        let item = |(x, y)| item_at(self.count, x / self.scale, y / self.scale);
        let now = pointer.and_then(item);
        let part = self.start.elapsed().div_duration_f32(FADE).min(1.0);
        let moved = self
            .glow
            .step(now, self.last.elapsed().div_duration_f32(LIGHT));
        self.last = Instant::now();
        if !moved && now == self.hover && self.grown {
            return None;
        }
        (self.hover, self.grown) = (now, part >= 1.0);
        // Fast at first, then slower.
        let eased = 1.0 - (1.0 - part).powi(3);
        let size = SMALL + (1.0 - SMALL) * eased;
        if let Err(e) = self.canvas.draw_part(self.hover, &self.glow, size) {
            tracing::error!(%e, "radial menu not drawn");
        }
        Some(eased)
    }

    /// What the device key does to the menu: chooses, or closes it.
    fn key(&self, control: &Control) -> Option<Option<usize>> {
        match control.take() {
            PRESSED => Some(self.hover),
            RELEASED if self.start.elapsed() >= HOLD && self.hover.is_some() => Some(self.hover),
            CLOSE => Some(None),
            NOTHING.. => None,
        }
    }

    /// Fades out: shows the menu weaker and weaker.
    fn leave(&self, mut show: impl FnMut(&Self, f32) -> Result<(), Failure>) {
        let start = Instant::now();
        loop {
            let part = start.elapsed().div_duration_f32(LEAVE);
            if part >= 1.0 || show(self, 1.0 - part).is_err() {
                return;
            }
            std::thread::sleep(FRAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents() {
        assert_eq!(accent("v v (ddd) 1 0.5 0"), Some(0xFF8000));
        assert_eq!(accent("v v (ddd) -1 -1 -1"), None);
        assert_eq!(accent("v v u 2"), None);
    }
}
