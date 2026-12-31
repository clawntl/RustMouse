//! Registry access. Every value the DLL reads or writes is a string.

use std::ptr::{null, null_mut};

use tidy3dmouse_capi::wide;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
pub use windows_sys::Win32::System::Registry::HKEY;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW,
};

/// A predefined key, as a plain number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    User,
    Machine,
    /// A key the app passed in.
    App(HKEY),
}

impl Hive {
    fn raw(self) -> HKEY {
        match self {
            Self::User => HKEY_CURRENT_USER,
            Self::Machine => HKEY_LOCAL_MACHINE,
            Self::App(k) => k,
        }
    }
}

/// An open key.
#[derive(Debug)]
pub struct Key(HKEY);

// SAFETY: registry handles may be used and closed on any thread.
unsafe impl Send for Key {}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened by this type, closed only here.
        unsafe { RegCloseKey(self.0) };
    }
}

fn open(root: HKEY, path: &[u16], access: u32) -> Option<Key> {
    let mut key = null_mut();
    // SAFETY: `path` is NUL-terminated (see the callers); a bad root only
    // makes the call fail.
    let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, access, &mut key) };
    (status == ERROR_SUCCESS).then_some(Key(key))
}

fn create(root: HKEY, path: &[u16]) -> Option<Key> {
    let mut key = null_mut();
    // SAFETY: as in `open`; class, security and disposition may be null.
    let status = unsafe {
        RegCreateKeyExW(
            root,
            path.as_ptr(),
            0,
            null(),
            0,
            KEY_ALL_ACCESS,
            null(),
            &mut key,
            null_mut(),
        )
    };
    (status == ERROR_SUCCESS).then_some(Key(key))
}

fn terminated(s: &[u16]) -> Vec<u16> {
    s.iter().copied().chain([0]).collect()
}

impl Key {
    /// Opens a key for reading.
    pub fn read(hive: Hive, path: &[u16]) -> Option<Self> {
        open(hive.raw(), &terminated(path), KEY_READ)
    }

    /// Opens a key for writing.
    pub fn write(hive: Hive, path: &[u16]) -> Option<Self> {
        open(hive.raw(), &terminated(path), KEY_ALL_ACCESS)
    }

    /// Opens a key for writing, creating it if needed.
    pub fn create(hive: Hive, path: &[u16]) -> Option<Self> {
        create(hive.raw(), &terminated(path))
    }

    /// Opens a subkey for reading.
    pub fn sub(&self, name: &[u16]) -> Option<Self> {
        open(self.0, &terminated(name), KEY_READ)
    }

    /// Opens a subkey for writing.
    pub fn sub_write(&self, name: &[u16]) -> Option<Self> {
        open(self.0, &terminated(name), KEY_ALL_ACCESS)
    }

    /// Opens a subkey for writing, creating it if needed.
    pub fn sub_create(&self, name: &[u16]) -> Option<Self> {
        create(self.0, &terminated(name))
    }

    /// Hands the handle to the app, which closes it.
    pub fn into_raw(self) -> HKEY {
        let key = self.0;
        std::mem::forget(self);
        key
    }

    /// The bytes of a value of at most `cap` bytes.
    pub fn bytes(&self, name: &[u16], cap: u32) -> Option<Vec<u8>> {
        let name = terminated(name);
        let mut data = vec![0u8; cap as usize];
        let mut len = cap;
        // SAFETY: NUL-terminated name; `data` has `len` bytes.
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                null_mut(),
                data.as_mut_ptr(),
                &mut len,
            )
        };
        data.truncate(len as usize);
        (status == ERROR_SUCCESS).then_some(data)
    }

    /// A string value that fits `cap` characters including its NUL.
    pub fn string(&self, name: &str, cap: usize) -> Option<Vec<u16>> {
        let cap = u32::try_from(cap * 2).unwrap_or(u32::MAX - 1);
        let name: Vec<u16> = name.encode_utf16().collect();
        Some(characters(&self.bytes(&name, cap)?))
    }

    /// Writes a string value.
    pub fn set(&self, name: &[u16], value: &[u16]) -> bool {
        set(self.0, name, value)
    }

    /// Name and data of value number `index`; `Err(true)` after the last.
    pub fn value_at(
        &self,
        index: u32,
        name_cap: u32,
        cap: u32,
    ) -> Result<(Vec<u16>, Vec<u8>), bool> {
        const ERROR_NO_MORE_ITEMS: u32 = 0x103;
        let (mut name, mut data) = (vec![0u16; name_cap as usize], vec![0u8; cap as usize]);
        let (mut name_len, mut len) = (name_cap, cap);
        // SAFETY: both buffers have the sizes passed.
        let status = unsafe {
            RegEnumValueW(
                self.0,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                null(),
                null_mut(),
                data.as_mut_ptr(),
                &mut len,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(status == ERROR_NO_MORE_ITEMS);
        }
        name.truncate(name_len as usize);
        data.truncate(len as usize);
        Ok((name, data))
    }

    /// Names of the subkeys.
    pub fn subkeys(&self) -> impl Iterator<Item = Vec<u16>> + '_ {
        (0..).map_while(|i| {
            let mut name = [0u16; 0x200];
            let mut len = name.len() as u32;
            // SAFETY: `name` has `len` characters; the rest may be null.
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    name.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            (status == ERROR_SUCCESS).then(|| name[..len as usize].to_vec())
        })
    }

    /// When the key was last changed.
    pub fn last_write(&self) -> Option<FILETIME> {
        let mut time = FILETIME::default();
        // SAFETY: a valid out pointer; everything else may be null.
        let status = unsafe {
            RegQueryInfoKeyW(
                self.0,
                null_mut(),
                null_mut(),
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut time,
            )
        };
        (status == ERROR_SUCCESS).then_some(time)
    }
}

/// The characters of a string value up to its NUL.
pub fn characters(data: &[u8]) -> Vec<u16> {
    data.chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect()
}

/// Writes a string value to a key the app may own.
pub fn set(key: HKEY, name: &[u16], value: &[u16]) -> bool {
    let (name, value) = (terminated(name), terminated(value));
    // SAFETY: NUL-terminated strings; the size covers `value` with its NUL.
    let status = unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    status == ERROR_SUCCESS
}

/// Deletes everything in a key, and with `whole` the key itself. A missing
/// key counts as success unless `whole`.
pub fn delete(hive: Hive, path: &[u16], whole: bool) -> bool {
    let path = terminated(path);
    let emptied = match open(hive.raw(), &path, KEY_ALL_ACCESS) {
        // SAFETY: an open key; null means its contents.
        Some(key) => unsafe { RegDeleteTreeW(key.0, null()) == ERROR_SUCCESS },
        None => true,
    };
    // SAFETY: NUL-terminated path; only an empty key is deleted.
    emptied && (!whole || unsafe { RegDeleteKeyW(hive.raw(), path.as_ptr()) } == ERROR_SUCCESS)
}

/// `software\3Dconnexion\3DxWare`.
pub fn base() -> Vec<u16> {
    let mut s = wide("software\\3Dconnexion\\3DxWare");
    s.pop();
    s
}
