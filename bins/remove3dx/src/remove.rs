//! Removes what `scan` finds.

use std::fs;
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::scan::{self, Folders, Item};
use crate::sys;

/// How long to wait, in all, for other programs' installations to end. The
/// installer gives us 30 minutes.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// How it ended for one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Now,
    /// When Windows starts the next time.
    Restart,
}

struct Log(Option<fs::File>);

impl Log {
    fn line(&mut self, text: &str) {
        println!("{text}");
        if let Some(file) = &mut self.0 {
            let _ = writeln!(file, "{text}");
        }
    }
}

/// Removes everything, and returns the exit code.
pub fn all(settings: bool) -> u8 {
    let mut log =
        Log(fs::File::create(std::env::temp_dir().join("tidy3dmouse-remove-3dxware.log")).ok());
    let windows = Folders::read().windows;
    let mut restart = false;
    let patient_until = Instant::now() + PATIENCE;
    let mut run = |items: Vec<Item>, log: &mut Log| {
        for item in items {
            match remove(&item, &windows, patient_until, log) {
                Ok(Done::Now) => log.line(&format!("removed: {item}")),
                Ok(Done::Restart) => {
                    restart = true;
                    log.line(&format!("goes when Windows starts next: {item}"));
                }
                // What stays is counted at the end.
                Err(e) => log.line(&format!("not removed: {item}: {e}")),
            }
        }
    };
    // Their server holds the device, and would be started again.
    run(only(|i| matches!(i, Item::Process { .. })), &mut log);
    // Their own uninstallers know best. Each can take others with it.
    let mut tried = Vec::new();
    while let Some(next) = only(|i| matches!(i, Item::Product { .. }) && !tried.contains(i))
        .into_iter()
        .next()
    {
        tried.push(next.clone());
        run(vec![next], &mut log);
    }
    // While an uninstaller is there, its files have to be: it can be repeated.
    if !only(|i| matches!(i, Item::Product { .. })).is_empty() {
        log.line("3DxWare's own uninstaller did not work, so nothing else was removed");
        return 1;
    }
    run(only(|i| !i.is_settings() || settings), &mut log);
    let left: Vec<Item> = only(|i| !i.is_settings() || settings);
    for item in &left {
        log.line(&format!("still there: {item}"));
    }
    code(left.is_empty(), restart)
}

/// See `main.rs`.
fn code(all_gone: bool, restart: bool) -> u8 {
    match (all_gone, restart) {
        (true, false) => 0,
        // A driver or a folder in use is still seen until then.
        (_, true) => 3,
        (false, false) => 1,
    }
}

fn only(mut wanted: impl FnMut(&Item) -> bool) -> Vec<Item> {
    let mut all = scan::all();
    all.retain(|i| wanted(i));
    all
}

fn remove(item: &Item, windows: &Path, patient_until: Instant, log: &mut Log) -> io::Result<Done> {
    let tool = |name: &str, args: &str| call(&windows.join("System32").join(name), args);
    match item {
        Item::Product { program, args, .. } => {
            let mut told = false;
            in_turn(
                || start(program, args),
                || {
                    if !told {
                        log.line(&format!("waiting for another installation: {item}"));
                        told = true;
                    }
                    let more = Instant::now() < patient_until;
                    if more {
                        std::thread::sleep(Duration::from_secs(3));
                    }
                    more
                },
            )
        }
        Item::Process { id, file } => match sys::end(*id, file) {
            true => Ok(Done::Now),
            false => Err(io::Error::other("it does not end")),
        },
        Item::Service(name) => {
            // Fails if it is not running.
            let _ = tool("sc.exe", &format!("stop \"{name}\""));
            tool("sc.exe", &format!("delete \"{name}\""))
        }
        Item::Driver { inf, .. } => {
            // The device gets Windows' own driver at once.
            tool(
                "pnputil.exe",
                &format!("/delete-driver {inf} /uninstall /force"),
            )
        }
        Item::Certificate(id) => tool("certutil.exe", &format!("-f -delstore Root {id}")),
        Item::File(path) => delete_file(path),
        Item::Folder { path, .. } => delete_folder(path),
        Item::Key { hive, key, .. } => {
            let (root, path) = hive.path(key);
            root.remove_tree(path).map_err(io::Error::other)?;
            Ok(Done::Now)
        }
        Item::Value { hive, key, name } => {
            let (root, path) = hive.path(key);
            let key = root.options().read().write().open(path);
            key.and_then(|k| k.remove_value(name))
                .map_err(io::Error::other)?;
            Ok(Done::Now)
        }
    }
}

/// Windows Installer does one installation at a time, and refuses others with
/// 1618. `wait` returns whether to try again.
fn in_turn(
    mut start: impl FnMut() -> io::Result<i32>,
    mut wait: impl FnMut() -> bool,
) -> io::Result<Done> {
    loop {
        let code = start()?;
        if code != 1618 || !wait() {
            return result(code);
        }
    }
}

fn call(program: &Path, args: &str) -> io::Result<Done> {
    result(start(program, args)?)
}

/// Runs a program, waits for it, and returns its exit code.
fn start(program: &Path, args: &str) -> io::Result<i32> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = Command::new(program)
        .raw_arg(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    Ok(status.code().unwrap_or(-1))
}

/// Windows Installer's codes; the other programs have 0 only, or 3010 too.
fn result(code: i32) -> io::Result<Done> {
    match code {
        // 1605: another uninstaller has taken it out already.
        0 | 1605 => Ok(Done::Now),
        3010 | 1641 => Ok(Done::Restart),
        code => Err(io::Error::other(format!("exit code {code}"))),
    }
}

fn delete_file(path: &Path) -> io::Result<Done> {
    match fs::remove_file(path) {
        Ok(()) => Ok(Done::Now),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Done::Now),
        Err(_) => {
            // In use. The name has to be free, for Tidy3DMouse's file.
            let old = free_name(path);
            fs::rename(path, &old)?;
            sys::delete_on_restart(&old)?;
            Ok(Done::Restart)
        }
    }
}

fn free_name(path: &Path) -> PathBuf {
    let named = |i: u32| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".old{i}"));
        PathBuf::from(name)
    };
    (1..).map(named).find(|p| !p.exists()).unwrap_or_default()
}

/// Deletes a folder with everything in it. A link is deleted, not what it
/// points to.
fn delete_folder(path: &Path) -> io::Result<Done> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        fs::remove_dir(path)?;
        return Ok(Done::Now);
    }
    for _ in 0..5 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(Done::Now),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Done::Now),
            // A virus scanner may be looking at it.
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    // Something in it is in use.
    later(path)?;
    Ok(Done::Restart)
}

/// What is in it first: Windows deletes only empty folders then.
fn later(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        for entry in fs::read_dir(path)? {
            later(&entry?.path())?;
        }
    }
    sys::delete_on_restart(path)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn codes() {
        assert_eq!(result(0).unwrap(), Done::Now);
        assert_eq!(result(1605).unwrap(), Done::Now);
        assert_eq!(result(3010).unwrap(), Done::Restart);
        assert!(result(1603).is_err());
        assert_eq!(
            (code(true, false), code(false, true), code(false, false)),
            (0, 3, 1)
        );
    }

    #[test]
    fn waits_for_other_installations() {
        let run = |codes: &[i32], patience: u32| {
            let (mut codes, mut waited) = (codes.iter(), 0);
            let done = in_turn(
                || Ok(*codes.next().unwrap()),
                || {
                    waited += 1;
                    waited <= patience
                },
            );
            (done.ok(), waited)
        };
        assert_eq!(run(&[1618, 1618, 0], 5), (Some(Done::Now), 2));
        assert_eq!(run(&[1618, 3010], 5), (Some(Done::Restart), 1));
        assert_eq!(run(&[1603], 5), (None, 0), "another error is not repeated");
        assert_eq!(run(&[1618, 1618], 1), (None, 2), "not for ever");
    }

    #[test]
    fn folders_and_links() {
        let root = std::env::temp_dir().join(format!("remove3dx-{}", std::process::id()));
        let (theirs, mine) = (root.join("3Dconnexion"), root.join("mine"));
        fs::create_dir_all(theirs.join("a/b")).unwrap();
        fs::create_dir_all(&mine).unwrap();
        fs::write(theirs.join("a/b/c.txt"), "").unwrap();
        fs::write(mine.join("precious.txt"), "").unwrap();
        // A junction needs no special rights.
        let link = theirs.join("link");
        let made = Command::new("cmd")
            .raw_arg(format!(
                "/c mklink /J \"{}\" \"{}\" >nul",
                link.display(),
                mine.display()
            ))
            .status();
        assert!(made.unwrap().success() && link.join("precious.txt").exists());
        assert_eq!(delete_folder(&theirs).unwrap(), Done::Now);
        assert!(!theirs.exists() && mine.join("precious.txt").exists());

        let file = root.join("siappdll.dll");
        fs::write(&file, "").unwrap();
        assert_eq!(delete_file(&file).unwrap(), Done::Now);
        assert_eq!(delete_file(&file).unwrap(), Done::Now, "gone already");
        // Held so that it cannot even be renamed: an error, and it stays.
        fs::write(&file, "").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        assert!(delete_file(&file).is_err());
        drop(held);
        assert!(file.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
