//! Small read-only registry helpers (HKLM / HKCU) built on the `windows` crate.

// Unsafe is needed here: Win32 registry calls (RegGetValueW, RegEnumKeyExW...) have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::ffi::c_void;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Root {
    Hklm,
    Hkcu,
}

impl Root {
    fn hkey(self) -> HKEY {
        match self {
            Root::Hklm => HKEY_LOCAL_MACHINE,
            Root::Hkcu => HKEY_CURRENT_USER,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Root::Hklm => "HKLM",
            Root::Hkcu => "HKCU",
        }
    }
}

pub use crate::cmd::wide;

/// Registry strings longer than this are ignored (the longest legitimate values here are a
/// few hundred characters). Stops a hostile 1 MB value from being copied around.
const MAX_STRING_BYTES: usize = 64 * 1024;
/// At most this many subkeys / values are read from one key.
const MAX_ENTRIES: u32 = 20_000;

pub fn read_dword(root: Root, subkey: &str, value: &str) -> Option<u32> {
    let sub = wide(subkey);
    let val = wide(value);
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: `data` is a valid 4-byte buffer; both strings are NUL-terminated.
    let err = unsafe {
        RegGetValueW(
            root.hkey(),
            PCWSTR(sub.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast::<c_void>()),
            Some(&mut size),
        )
    };
    (err.0 == 0).then_some(data)
}

fn read_string_from(hkey: HKEY, subkey: Option<&str>, value: &str) -> Option<String> {
    let sub = subkey.map(wide);
    let val = wide(value);
    let mut buf = vec![0u16; 1024];
    // Retry with the size the API reports when the value is longer than the buffer.
    for _ in 0..3 {
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` is valid for `size` bytes; strings are NUL-terminated.
        let err = unsafe {
            RegGetValueW(
                hkey,
                sub.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
                PCWSTR(val.as_ptr()),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                Some(buf.as_mut_ptr().cast::<c_void>()),
                Some(&mut size),
            )
        };
        if err == ERROR_MORE_DATA {
            if size as usize > MAX_STRING_BYTES {
                return None;
            }
            buf = vec![0u16; (size as usize).div_ceil(2) + 2];
            continue;
        }
        if err.0 != 0 {
            return None;
        }
        let len = (size as usize / 2).min(buf.len());
        // Windows APIs read a string up to its first NUL; do the same so that what the app
        // checks is what Windows would use, and drop control characters.
        return Some(crate::safety::clean_registry_text(&String::from_utf16_lossy(&buf[..len])));
    }
    None
}

pub fn read_string(root: Root, subkey: &str, value: &str) -> Option<String> {
    read_string_from(root.hkey(), Some(subkey), value)
}

pub fn key_exists(root: Root, subkey: &str) -> bool {
    let sub = wide(subkey);
    let mut h = HKEY::default();
    // SAFETY: valid out pointer and NUL-terminated subkey.
    let err = unsafe { RegOpenKeyExW(root.hkey(), PCWSTR(sub.as_ptr()), None, KEY_READ, &mut h) };
    if err.0 == 0 {
        // SAFETY: `h` was just opened successfully.
        unsafe {
            let _ = RegCloseKey(h);
        }
        true
    } else {
        false
    }
}

/// Opens a key for reading; the guard closes it when dropped.
struct Key(HKEY);

impl Key {
    fn open(root: Root, subkey: &str) -> Option<Self> {
        let sub = wide(subkey);
        let mut h = HKEY::default();
        // SAFETY: valid out pointer and NUL-terminated subkey.
        let err = unsafe { RegOpenKeyExW(root.hkey(), PCWSTR(sub.as_ptr()), None, KEY_READ, &mut h) };
        (err.0 == 0).then_some(Self(h))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `Key::open` and is closed exactly once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// All string values under a key as `(name, data)`; REG_EXPAND_SZ data is expanded.
pub fn enum_string_values(root: Root, subkey: &str) -> Vec<(String, String)> {
    let Some(key) = Key::open(root, subkey) else { return Vec::new() };
    let mut out = Vec::new();
    let mut name = vec![0u16; 16_384];
    for index in 0..MAX_ENTRIES {
        let mut name_len = name.len() as u32;
        // SAFETY: `name` is valid for `name_len` UTF-16 units; the key is open.
        let err = unsafe { RegEnumValueW(key.0, index, Some(PWSTR(name.as_mut_ptr())), &mut name_len, None, None, None, None) };
        if err.0 != 0 {
            break;
        }
        // On success the API reports the length without the NUL, never more than the buffer.
        let n = String::from_utf16_lossy(&name[..(name_len as usize).min(name.len())]);
        if let Some(data) = read_string_from(key.0, None, &n) {
            out.push((n, data));
        }
    }
    out
}

/// Names of the direct subkeys of a key.
pub fn enum_subkeys(root: Root, subkey: &str) -> Vec<String> {
    let Some(key) = Key::open(root, subkey) else { return Vec::new() };
    let mut out = Vec::new();
    let mut name = vec![0u16; 512];
    // The index always advances, so a name that does not fit (registry key names are at most
    // 255 characters, so this should not happen) is skipped instead of retried forever.
    for index in 0..MAX_ENTRIES {
        let mut len = name.len() as u32;
        // SAFETY: `name` is valid for `len` UTF-16 units; the key is open.
        let err = unsafe { RegEnumKeyExW(key.0, index, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) };
        if err == ERROR_MORE_DATA {
            continue;
        }
        if err.0 != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..(len as usize).min(name.len())]));
    }
    out
}
