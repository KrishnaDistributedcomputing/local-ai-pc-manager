//! ProfileList registry paths (Windows only).

// Unsafe lives in `winreg`. This module only reads string values.
#![forbid(unsafe_code)]

const PROFILE_LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

/// `ProfilesDirectory` from ProfileList (for example `D:\Profiles` when relocated).
pub fn profiles_directory() -> Option<String> {
    crate::winreg::read_string(crate::winreg::Root::Hklm, PROFILE_LIST, "ProfilesDirectory")
        .map(|p| crate::profiles::normalize_path(&p))
        .filter(|p| p.len() >= 3)
}

/// `ProfileImagePath` for every ProfileList SID. Empty when the key cannot be read.
pub fn profile_list_paths() -> Vec<String> {
    let mut out = Vec::new();
    for sid in crate::winreg::enum_subkeys(crate::winreg::Root::Hklm, PROFILE_LIST) {
        let sub = format!(r"{PROFILE_LIST}\{sid}");
        if let Some(p) = crate::winreg::read_string(crate::winreg::Root::Hklm, &sub, "ProfileImagePath") {
            let p = crate::profiles::normalize_path(&p);
            if p.len() >= 3 {
                out.push(p);
            }
        }
    }
    out
}
