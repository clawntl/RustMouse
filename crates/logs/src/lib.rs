//! Tidy3DMouse's folders and log files.
//!
//! A program writes `<name>.log`. When it starts again, that file becomes
//! `<name>-<when it was last written, in UTC>.log`, so a restart does not
//! erase what happened before it. Those are deleted after [`KEEP`].

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub use tidy_store::Folders;

/// How long an earlier log is kept after it was last written.
pub const KEEP: Duration = Duration::from_secs(14 * DAY);
const DAY: u64 = 24 * 60 * 60;

/// The user's folders. Until 0.2.2 this was called RustMouse: what is in the
/// folders with that name comes along.
pub fn folders() -> Folders {
    Folders::new("Tidy3DMouse").formerly("RustMouse")
}

/// For what programs keep on this computer: `%LOCALAPPDATA%\Tidy3DMouse`, or
/// `~/.local/share/Tidy3DMouse`.
pub fn local_folder() -> Option<PathBuf> {
    if cfg!(windows) {
        folders().cache()
    } else {
        folders().data()
    }
}

/// `%LOCALAPPDATA%\Tidy3DMouse\logs`, `None` if Windows does not say where that is.
pub fn folder() -> Option<PathBuf> {
    let own = cfg!(windows).then(local_folder)??;
    Some(own.join("logs"))
}

/// Starts `<name>.log` in `folder`. Trouble with earlier logs is ignored: the
/// new one matters more.
pub fn start(folder: &Path, name: &str) -> io::Result<File> {
    start_at(folder, name, SystemTime::now())
}

fn start_at(folder: &Path, name: &str, now: SystemTime) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    let current = folder.join(format!("{name}.log"));
    if let Ok(about) = fs::metadata(&current)
        && about.len() > 0
        && let Ok(written) = about.modified()
    {
        let _ = fs::rename(&current, free_name(folder, name, written));
    }
    delete_old(folder, name, now);
    File::create(current)
}

/// A name that no file has yet: two logs can end in the same second.
fn free_name(folder: &Path, name: &str, written: SystemTime) -> PathBuf {
    let stamp = stamp(written);
    let mut path = folder.join(format!("{name}-{stamp}.log"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{name}-{stamp}-{number}.log"));
        number += 1;
    }
    path
}

fn delete_old(folder: &Path, name: &str, now: SystemTime) {
    let Ok(files) = fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten() {
        let old = || {
            now.duration_since(file.metadata().ok()?.modified().ok()?)
                .ok()
        };
        if is_earlier(&file.file_name().to_string_lossy(), name) && old().is_some_and(|t| t > KEEP)
        {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Whether [`free_name`] made this name for the program `name`. Nothing else
/// in the folder is deleted.
fn is_earlier(file: &str, name: &str) -> bool {
    file.strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.strip_suffix(".log"))
        .is_some_and(|stamp| {
            stamp.len() >= "20261231-040214".len()
                && stamp.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        })
}

/// `20261231-040214`, in UTC as the times in the log.
fn stamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (mut days, rest) = (seconds / DAY, seconds % DAY);
    let mut year = 1970;
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!(
        "{year}{month:02}{:02}-{hour:02}{minute:02}{second:02}",
        days + 1
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn write(path: &Path, text: &str, written: SystemTime) {
        let mut file = File::create(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file.set_modified(written).unwrap();
    }

    #[test]
    fn stamps() {
        assert_eq!(stamp(at(0)), "19700101-000000");
        assert_eq!(stamp(at(951_782_400)), "20000229-000000");
        assert_eq!(stamp(at(1_709_251_199)), "20240229-235959");
        assert_eq!(stamp(at(1_798_689_734)), "20261231-040214");
        assert_eq!(stamp(at(1_798_761_600)), "20270101-000000");
    }

    #[test]
    fn keeps_earlier_logs_for_a_while() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let now = at(1_798_689_734);
        // Nothing to keep yet.
        drop(start_at(&folder, "a", now).unwrap());
        let day = Duration::from_secs(DAY);
        // Two that ended in the same second, and an empty one.
        for text in ["first", "second", ""] {
            write(&folder.join("a.log"), text, now);
            drop(start_at(&folder, "a", now).unwrap());
        }
        let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(read("a-20261231-040214.log"), "first");
        assert_eq!(read("a-20261231-040214-2.log"), "second");
        assert_eq!(read("a.log"), "");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);

        // Files that are not this program's earlier logs stay.
        for other in ["b-20200101-000000.log", "a-notes.log", "a.txt"] {
            write(&folder.join(other), "x", at(0));
        }
        drop(start_at(&folder, "a", now + KEEP - day).unwrap());
        assert_eq!(read("a-20261231-040214.log"), "first");
        drop(start_at(&folder, "a", now + KEEP + day).unwrap());
        let mut left: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["a-notes.log", "a.log", "a.txt", "b-20200101-000000.log"]
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
