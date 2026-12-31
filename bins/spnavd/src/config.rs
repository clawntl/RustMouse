//! The settings, in the format of spacenavd's `/etc/spnavrc`.
//!
//! Provenance: names, defaults and limits from `src/cfgfile.c` of spacenavd
//! 476a17b (GPL-3.0).
//!
//! Tidy3DMouse reads that file, but never writes it: what a client such as
//! `spnavcfg` saves goes into a file of our own, which then counts instead.
//! What each user set in our settings window is kept in a file next to it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::Serialize;
use serde::de::DeserializeOwned;
use tidy3dmouse_options::driver::Driver;

use crate::server::Helper;

/// Buttons that can be set up.
pub const BUTTONS: usize = 64;

/// Something a button does here, instead of telling the clients.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Action {
    #[default]
    None,
    SensitivityReset,
    SensitivityUp,
    SensitivityDown,
    DisableRotation,
    DisableTranslation,
    DominantAxis,
}

impl Action {
    /// All, in the order of their numbers.
    pub const ALL: [(Self, &str); 7] = [
        (Self::None, "none"),
        (Self::SensitivityReset, "sensitivity-reset"),
        (Self::SensitivityUp, "sensitivity-up"),
        (Self::SensitivityDown, "sensitivity-down"),
        (Self::DisableRotation, "disable-rotation"),
        (Self::DisableTranslation, "disable-translation"),
        (Self::DominantAxis, "dominant-axis"),
    ];
}

/// All settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Of everything.
    pub sensitivity: f32,
    /// Of each axis: movements, then rotations.
    pub axes: [f32; 6],
    /// Smaller values of the device's axes count as nothing.
    pub dead_zone: [i32; 6],
    /// Axes that go the other way.
    pub invert: [bool; 6],
    /// Which axis one of the device's is, or -1 for none.
    pub axis_map: [i32; 6],
    /// Which number a button has.
    pub button_map: [i32; BUTTONS],
    /// Which one it has after it was held down, or -1.
    pub hold_map: [i32; BUTTONS],
    /// For how long, in milliseconds.
    pub hold_time: i32,
    /// What buttons do.
    pub actions: [Action; BUTTONS],
    /// Y and Z change places.
    pub swap_yz: bool,
    /// 0 off, 1 on, 2 on while there are clients.
    pub led: i32,
    /// Only kept: Tidy3DMouse never takes the device for itself.
    pub grab: bool,
    /// Milliseconds after which a movement is sent again, or -1.
    pub repeat: i32,
    /// Only kept: there is no support for serial devices.
    pub serial: String,
    /// Only kept: systemd opens the socket.
    pub socket: String,
    /// Lines that Tidy3DMouse does not use.
    pub other: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sensitivity: 1.0,
            axes: [1.0; 6],
            dead_zone: [2; 6],
            invert: [false; 6],
            axis_map: [0, 1, 2, 3, 4, 5],
            button_map: std::array::from_fn(|i| i as i32),
            hold_map: [-1; BUTTONS],
            hold_time: 350,
            actions: [Action::None; BUTTONS],
            swap_yz: false,
            led: 1,
            grab: true,
            repeat: -1,
            serial: String::new(),
            socket: String::new(),
            other: Vec::new(),
        }
    }
}

const SENSITIVITY: [&str; 6] = [
    "sensitivity-translation-x",
    "sensitivity-translation-y",
    "sensitivity-translation-z",
    "sensitivity-rotation-x",
    "sensitivity-rotation-y",
    "sensitivity-rotation-z",
];
/// Old names of `dead-zone0` to `dead-zone5`.
const DEAD_ZONE: [&str; 6] = [
    "dead-zone-translation-x",
    "dead-zone-translation-y",
    "dead-zone-translation-z",
    "dead-zone-rotation-x",
    "dead-zone-rotation-y",
    "dead-zone-rotation-z",
];

fn number(text: &str) -> Option<i32> {
    match text {
        "false" | "off" | "no" => Some(0),
        "true" | "on" | "yes" => Some(1),
        _ => text.parse().ok(),
    }
}

fn factor(text: &str) -> Option<f32> {
    text.parse().ok().filter(|v: &f32| v.is_finite())
}

/// A number of a button.
fn button(text: &str) -> Option<i32> {
    number(text).filter(|v| (0..BUTTONS as i32).contains(v))
}

impl Config {
    /// Reads the text of a file. Lines that make no sense are left out.
    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        for line in text.lines() {
            let mut words = line.split([' ', '\t', '=']).filter(|w| !w.is_empty());
            let Some(key) = words.next().filter(|k| !k.starts_with('#')) else {
                continue;
            };
            if let Some(value) = words.next() {
                config.set(key, value);
            }
        }
        config
    }

    fn set(&mut self, key: &str, value: &str) -> Option<()> {
        let place = |names: [&str; 6]| names.iter().position(|n| *n == key);
        // The number behind a name: `bnmap12`.
        let behind = |name: &str| key.strip_prefix(name)?.parse::<usize>().ok();
        if let Some(i) = place(SENSITIVITY) {
            self.axes[i] = factor(value)?;
        } else if let Some(i) = place(DEAD_ZONE).or_else(|| behind("dead-zone")) {
            *self.dead_zone.get_mut(i)? = number(value)?;
        } else if let Some(i) = behind("axismap") {
            let axis = number(value).filter(|v| (0..6).contains(v))?;
            *self.axis_map.get_mut(i)? = axis;
        } else if let Some(i) = behind("bnmap") {
            *self.button_map.get_mut(i)? = button(value)?;
        } else if let Some(i) = behind("bnhold") {
            *self.hold_map.get_mut(i)? = button(value)?;
        } else if let Some(i) = behind("bnact") {
            let action = Action::ALL.iter().find(|a| a.1 == value)?;
            *self.actions.get_mut(i)? = action.0;
        } else {
            match key {
                "sensitivity" => self.sensitivity = factor(value)?,
                "sensitivity-translation" => self.axes[..3].fill(factor(value)?),
                "sensitivity-rotation" => self.axes[3..].fill(factor(value)?),
                "dead-zone" => self.dead_zone.fill(number(value)?),
                "invert-trans" | "invert-rot" => {
                    let first = if key == "invert-rot" { 3 } else { 0 };
                    for (i, axis) in ['x', 'y', 'z'].into_iter().enumerate() {
                        self.invert[first + i] |= value.contains(axis);
                    }
                }
                "swap-yz" => self.swap_yz = number(value)? != 0,
                "led" if value == "auto" => self.led = 2,
                "led" => self.led = number(value).filter(|v| (0..3).contains(v))?,
                "grab" => self.grab = number(value)? != 0,
                "repeat-interval" => self.repeat = number(value)?,
                "hold-timeout" => self.hold_time = number(value).filter(|v| *v >= 0)?,
                "serial" => self.serial = value.into(),
                "socket" => self.socket = value.into(),
                _ => self.other.push((key.into(), value.into())),
            }
        }
        Some(())
    }

    /// The text of a file with everything that is not the default.
    pub fn text(&self) -> String {
        let mut out = String::from("# Saved by Tidy3DMouse, in place of /etc/spnavrc.\n");
        let normal = Self::default();
        let mut line = |key: &str, value: String| {
            let _ = writeln!(out, "{key} = {value}");
        };
        let yes = |v: bool| if v { "true" } else { "false" }.to_owned();
        if self.sensitivity != normal.sensitivity {
            line("sensitivity", self.sensitivity.to_string());
        }
        for i in 0..6 {
            if self.axes[i] != normal.axes[i] {
                line(SENSITIVITY[i], self.axes[i].to_string());
            }
            if self.dead_zone[i] != normal.dead_zone[i] {
                line(&format!("dead-zone{i}"), self.dead_zone[i].to_string());
            }
            // The file has no word for "none".
            if self.axis_map[i] != normal.axis_map[i] && self.axis_map[i] >= 0 {
                line(&format!("axismap{i}"), self.axis_map[i].to_string());
            }
        }
        for (key, first) in [("invert-trans", 0), ("invert-rot", 3)] {
            let axes = "xyz".chars().enumerate();
            let axes = axes.filter(|(i, _)| self.invert[first + i]);
            let axes: String = axes.map(|(_, c)| c).collect();
            if !axes.is_empty() {
                line(key, axes);
            }
        }
        for i in 0..BUTTONS {
            if self.button_map[i] != normal.button_map[i] {
                line(&format!("bnmap{i}"), self.button_map[i].to_string());
            }
            if self.hold_map[i] >= 0 {
                line(&format!("bnhold{i}"), self.hold_map[i].to_string());
            }
            if self.actions[i] != Action::None {
                let name = Action::ALL[self.actions[i] as usize].1;
                line(&format!("bnact{i}"), name.into());
            }
        }
        if self.hold_time != normal.hold_time {
            line("hold-timeout", self.hold_time.to_string());
        }
        if self.swap_yz {
            line("swap-yz", yes(true));
        }
        if self.led != normal.led {
            line("led", if self.led == 2 { "auto" } else { "off" }.into());
        }
        if !self.grab {
            line("grab", yes(false));
        }
        if self.repeat != normal.repeat {
            line("repeat-interval", self.repeat.to_string());
        }
        for (key, value) in [("serial", &self.serial), ("socket", &self.socket)] {
            if !value.is_empty() {
                line(key, value.clone());
            }
        }
        for (key, value) in &self.other {
            line(key, value.clone());
        }
        out
    }
}

/// Where the settings are.
#[derive(Debug, Clone)]
pub struct Files {
    /// spacenavd's.
    pub system: PathBuf,
    /// Ours, which counts if it is there.
    pub own: PathBuf,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            system: "/etc/spnavrc".into(),
            own: "/var/lib/tidy3dmouse/spnavrc".into(),
        }
    }
}

impl Files {
    /// The saved settings, or the defaults if there are none.
    pub fn load(&self) -> Config {
        let read = |path: &Path| fs::read_to_string(path).ok();
        let text = read(&self.own).or_else(|| read(&self.system));
        text.map_or_else(Config::default, |t| Config::parse(&t))
    }

    /// Saves them in our file: all of it, or nothing if that fails.
    pub fn save(&self, config: &Config) -> io::Result<()> {
        if let Some(folder) = self.own.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = self.own.with_extension("new");
        fs::write(&new, config.text())?;
        fs::rename(&new, &self.own)
    }

    /// Where a user's own settings are.
    fn of_user(&self, user: u32) -> PathBuf {
        let folder = self.own.parent().unwrap_or(Path::new(""));
        folder.join(format!("user-{user}.json"))
    }

    /// What the settings window of a user sent last.
    pub fn load_user(&self, user: u32) -> Driver {
        read(&self.of_user(user))
    }

    /// Keeps it, as [`Self::save`] does.
    pub fn save_user(&self, user: u32, settings: &Driver) -> io::Result<()> {
        write(&self.of_user(user), settings)
    }

    fn of_helper(&self, user: u32) -> PathBuf {
        self.of_user(user).with_extension("helper.json")
    }

    /// Which keys the program in a user's session acts on, as it said last.
    pub fn load_helper(&self, user: u32) -> Helper {
        read(&self.of_helper(user))
    }

    /// Keeps it.
    pub fn save_helper(&self, user: u32, helper: &Helper) -> io::Result<()> {
        write(&self.of_helper(user), helper)
    }
}

fn read<T: Default + DeserializeOwned>(path: &Path) -> T {
    let text = fs::read(path).ok();
    let read = text.and_then(|t| serde_json::from_slice(&t).ok());
    read.unwrap_or_default()
}

fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension("new");
    fs::write(&new, serde_json::to_vec(value)?)?;
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_format() {
        let c = Config::parse(
            "# comment\n\n sensitivity = 2.5\nsensitivity-rotation=0.5\n\
             sensitivity-rotation-z 3\ndead-zone = 5\ndead-zone1 = 7\n\
             dead-zone-rotation-x = 9\ninvert-trans = xz\ninvert-rot = y\n\
             swap-yz = true\naxismap2 = 1\nbnmap3 = 4\nbnact5 = sensitivity-up\n\
             bnhold1 = 6\nled = auto\ngrab = off\nkbmap0 = Control_L\n",
        );
        assert_eq!(c.sensitivity, 2.5);
        assert_eq!(c.axes, [1.0, 1.0, 1.0, 0.5, 0.5, 3.0]);
        assert_eq!(c.dead_zone, [5, 7, 5, 9, 5, 5]);
        assert_eq!(c.invert, [true, false, true, false, true, false]);
        assert!(c.swap_yz && !c.grab);
        assert_eq!(c.axis_map[2], 1);
        assert_eq!((c.button_map[3], c.hold_map[1], c.led), (4, 6, 2));
        assert_eq!(c.actions[5], Action::SensitivityUp);
        assert_eq!(c.other, [("kbmap0".into(), "Control_L".into())]);
        // Nothing is lost when it is written.
        assert_eq!(Config::parse(&c.text()), c);
    }

    #[test]
    fn nonsense_changes_nothing() {
        let c = Config::parse(
            "sensitivity = NaN\ndead-zone9 = 1\naxismap0 = 8\nbnmap99 = 1\nbnmap1 = 64\n\
             bnact1 = dance\nled = 7\nhold-timeout = -1\nsensitivity\n=\nrepeat-interval = x\n",
        );
        assert_eq!(c, Config::default());
    }

    #[test]
    fn numbers_of_actions() {
        for (i, (action, _)) in Action::ALL.iter().enumerate() {
            assert_eq!(*action as usize, i);
        }
    }

    #[test]
    fn our_file_counts_first() {
        let folder =
            std::env::temp_dir().join(format!("tidy3dmouse-spnavd-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let files = Files {
            system: folder.join("spnavrc"),
            own: folder.join("state/spnavrc"),
        };
        assert_eq!(files.load(), Config::default());
        fs::write(&files.system, "sensitivity = 2").unwrap();
        let mut c = files.load();
        assert_eq!(c.sensitivity, 2.0);
        c.sensitivity = 3.0;
        files.save(&c).unwrap();
        assert_eq!(files.load(), c);
        assert_eq!(
            fs::read_to_string(&files.system).unwrap(),
            "sensitivity = 2"
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
