//! Each app's settings, kept from run to run.
//!
//! The files are the stock library's (writing `0x18002aee0`, reading
//! `0x18002c6c0`, TDxNavLib x64 SHA-256 `5f8361f7…5c40`), in the same place,
//! so what a user has set up for an app stays:
//! `%APPDATA%\3Dconnexion\3DxWare\navlib\<app>.user.config`. Elsewhere they
//! are with RustMouse's own, in `~/.config/RustMouse/navlib`.

use std::path::PathBuf;

use rustmouse_appext::Element;
use rustmouse_navlib::Settings;

const PATH: [&str; 3] = [
    "configuration",
    "userSettings",
    "_3dmouse.properties.settings",
];

/// Settings that go by another name in the file.
const PIVOT: &str = "PivotMode";

fn file(app: &str) -> Option<PathBuf> {
    // App names are free text.
    let name: String = app
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    Some(folder()?.join(format!("{name}.user.config")))
}

fn folder() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        return Some(set("APPDATA")?.join(r"3Dconnexion\3DxWare\navlib"));
    }
    let base = set("XDG_CONFIG_HOME").filter(|b| b.is_absolute());
    let base = base.or_else(|| Some(set("HOME")?.join(".config")));
    Some(base?.join("RustMouse/navlib"))
}

/// The settings `app` was last used with.
pub fn load(app: &str) -> Settings {
    file(app)
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|text| parse(&text))
        .unwrap_or_default()
}

/// Keeps the settings for the next run. If that fails, they last as long as
/// the app runs.
pub fn save(app: &str, settings: Settings) {
    let Some(file) = file(app) else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, document(settings).to_file());
}

fn parse(text: &str) -> Option<Settings> {
    let root = Element::parse(text).filter(|e| e.name == PATH[0])?;
    let list = root.get(PATH[1])?.get(PATH[2])?;
    let mut settings = Settings::default();
    for e in list.children.iter().filter(|e| e.name == "setting") {
        let name = e.attributes.iter().find(|(n, _)| n == "name");
        let (Some((_, name)), Some(value)) = (name, e.value("value")) else {
            continue;
        };
        match name.as_str() {
            PIVOT => settings.auto_pivot = value != "ManualPivot",
            name => settings.set(name, value),
        }
    }
    // A new session starts with a working cap.
    settings.suspended = false;
    Some(settings)
}

fn document(settings: Settings) -> Element {
    let mut list = Element::new(PATH[2]);
    for name in Settings::NAMES {
        let (name, value) = match name {
            "SuspendInput" => continue,
            "AutoPivot" if settings.auto_pivot => (PIVOT, "AutoPivot".into()),
            "AutoPivot" => (PIVOT, "ManualPivot".into()),
            name => (name, settings.get(name)),
        };
        let setting = Element::new("setting")
            .with("name", name)
            .with("serializeAs", "String")
            .child(Element::text("value", &value));
        list = list.child(setting);
    }
    Element::new(PATH[0]).child(Element::new(PATH[1]).child(list))
}

#[cfg(test)]
mod tests {
    use rustmouse_navlib::MotionModel;

    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings {
            model: MotionModel::Walk,
            auto_pivot: false,
            lock_horizon: true,
            suspended: true,
            ..Settings::default()
        };
        let text = document(s).to_file();
        assert!(text.contains(
            "<setting name=\"PivotMode\" serializeAs=\"String\"><value>ManualPivot</value>"
        ));
        s.suspended = false;
        assert_eq!(parse(&text), Some(s));
        assert_eq!(parse("<configuration/>"), None);
        assert_eq!(parse("no xml"), None);
    }

    #[test]
    fn names_stay_in_the_folder() {
        let f = file("..\\a/b:c").unwrap();
        assert!(f.ends_with("navlib/.._a_b_c.user.config"));
    }
}
