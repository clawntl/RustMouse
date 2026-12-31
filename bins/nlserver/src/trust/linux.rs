//! The certificate authorities that the current user's browsers trust.
//!
//! Browsers on Linux have a database each: Firefox and its relatives one for
//! each profile, Chromium and its relatives one for the user. `certutil`, from
//! the tools of NSS, writes them. A running browser reads its own again when it
//! starts the next time.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use tokio_rustls::rustls::pki_types::CertificateDer;

/// What the authority is called in the databases.
const NAME: &str = "Tidy3DMouse browser bridge CA";

/// Folders with profiles of Firefox and its relatives, below the user's.
const PROFILES: [&str; 11] = [
    ".mozilla/firefox",
    ".config/mozilla/firefox",
    ".waterfox",
    ".librewolf",
    ".config/librewolf/librewolf",
    ".floorp",
    ".zen",
    ".cachy",
    "snap/firefox/common/.mozilla/firefox",
    ".var/app/org.mozilla.firefox/.mozilla/firefox",
    ".var/app/net.waterfox.waterfox/.waterfox",
];

/// Databases of Chromium and its relatives. Newer ones use the second if
/// there is no first.
const SHARED: [&str; 2] = [".pki/nssdb", ".local/share/pki/nssdb"];

fn home() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.ok_or_else(|| io::Error::other("no HOME"))
}

/// The databases that are there.
fn databases(home: &Path) -> Vec<PathBuf> {
    let profiles = PROFILES
        .iter()
        .filter_map(|p| std::fs::read_dir(home.join(p)).ok());
    let profiles = profiles.flatten().flatten().map(|p| p.path());
    let mut all: Vec<_> = SHARED
        .iter()
        .map(|s| home.join(s))
        .chain(profiles)
        .filter(|d| d.join("cert9.db").is_file())
        .collect();
    all.sort();
    all
}

fn certutil(database: &Path, arguments: &[&str]) -> io::Result<bool> {
    let mut place = std::ffi::OsString::from("sql:");
    place.push(database);
    let run = Command::new("certutil")
        .arg("-d")
        .arg(place)
        .args(arguments)
        .output();
    let output = run.map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::other(
            "certutil is not installed (package libnss3-tools in Debian and Ubuntu, nss in Arch)",
        ),
        _ => e,
    })?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        tracing::debug!(database = %database.display(), text = text.trim(), "certutil");
    }
    Ok(output.status.success())
}

/// Has the user's browsers trust an authority. Nobody else asks the user: they
/// must have agreed before.
pub fn add(authority: &CertificateDer<'_>) -> io::Result<()> {
    add_in(&home()?, authority)
}

fn add_in(home: &Path, authority: &CertificateDer<'_>) -> io::Result<()> {
    if !SHARED
        .iter()
        .any(|s| home.join(s).join("cert9.db").exists())
    {
        // For a Chromium that comes later.
        let new = home.join(SHARED[0]);
        std::fs::create_dir_all(&new)?;
        certutil(&new, &["-N", "--empty-password"])?;
    }
    let file = std::env::temp_dir().join(format!("tidy3dmouse-ca-{}.der", std::process::id()));
    std::fs::write(&file, authority)?;
    let path = file.to_string_lossy().into_owned();
    let mut trusted = 0;
    let mut result = Ok(());
    for database in databases(home) {
        match certutil(&database, &["-A", "-t", "C,,", "-n", NAME, "-i", &path]) {
            Ok(true) => trusted += 1,
            Ok(false) => {
                tracing::warn!(database = %database.display(), "the certificate was not added");
            }
            Err(e) => result = Err(e),
        }
    }
    std::fs::remove_file(&file)?;
    result?;
    match trusted {
        0 => Err(io::Error::other("no browser took the certificate")),
        _ => Ok(()),
    }
}

/// Stops trusting the authority, and any older one of ours. False if none was
/// trusted.
pub fn remove(_authority: &CertificateDer<'_>) -> io::Result<bool> {
    remove_in(&home()?)
}

fn remove_in(home: &Path) -> io::Result<bool> {
    // Each call takes out one.
    const MOST: usize = 20;
    let mut removed = false;
    for database in databases(home) {
        for _ in 0..MOST {
            if !certutil(&database, &["-D", "-n", NAME])? {
                break;
            }
            removed = true;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::Identity;
    use crate::server::stock_address;

    #[test]
    fn there_and_back() {
        if Command::new("certutil").arg("-H").output().is_err() {
            assert!(std::env::var_os("CI").is_none(), "no certutil");
            return;
        }
        let home = std::env::temp_dir().join(format!("tidy3dmouse-trust-{}", std::process::id()));
        let profile = home.join(".mozilla/firefox/abc.default");
        std::fs::create_dir_all(&profile).unwrap();
        assert!(certutil(&profile, &["-N", "--empty-password"]).unwrap());
        let ca = Identity::generate(stock_address()).unwrap().ca().unwrap();
        add_in(&home, &ca).unwrap();
        // The profile, and one for Chromium.
        assert_eq!(databases(&home).len(), 2);
        for d in databases(&home) {
            // Good for servers.
            assert!(certutil(&d, &["-V", "-u", "L", "-n", NAME]).unwrap());
        }
        assert!(remove_in(&home).unwrap());
        assert!(!remove_in(&home).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
