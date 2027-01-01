//! ProfileList registry paths (Windows only).

// Unsafe lives in `winreg`. This module only reads string values.
#![forbid(unsafe_code)]

/// `ProfileImagePath` for every ProfileList SID. Empty when the key cannot be read.
pub fn profile_list_paths() -> Vec<String> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let mut out = Vec::new();
    for sid in crate::winreg::enum_subkeys(crate::winreg::Root::Hklm, KEY) {
        let sub = format!(r"{KEY}\{sid}");
        if let Some(p) = crate::winreg::read_string(crate::winreg::Root::Hklm, &sub, "ProfileImagePath") {
            let p = crate::profiles::normalize_path(&p);
            if p.len() >= 3 {
                out.push(p);
            }
        }
    }
    out
}
