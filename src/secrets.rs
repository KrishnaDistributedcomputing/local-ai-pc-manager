//! API keys and tokens for the LLM providers.
//!
//! On Windows they live in the Windows Credential Manager (generic credentials of the current
//! user, `CredWriteW` / `CredReadW` / `CredDeleteW`), which encrypts them with the user's DPAPI
//! keys. They are never written to a config file, never put on a command line and never
//! logged; `Secret` hides its value from `Debug` and wipes its memory when dropped.
//!
//! The Linux preview keeps them in memory only.

// Unsafe is needed here: Windows Credential Manager calls, and zeroing a String's bytes on drop. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::fmt;

/// Credential Manager target names (shown in Control Panel › Credential Manager).
pub const OPENAI_KEY: &str = "WindowsToolbox/llm/openai-compatible";
pub const COPILOT_TOKEN: &str = "WindowsToolbox/llm/github-copilot-token";
/// Fingerprint of the GPU trainer command the owner confirmed (not a secret; kept here so that
/// editing a file in AppData cannot confirm anything).
pub const TRAINER_CONFIRM: &str = "WindowsToolbox/trainer/confirmed-command";

/// Longest secret accepted (Credential Manager allows 2560 bytes for a generic credential).
pub const MAX_SECRET: usize = 2048;

pub struct Secret(String);

impl Secret {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<hidden>)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // SAFETY: zero bytes are valid UTF-8, so the String stays a valid String.
        unsafe { self.0.as_bytes_mut().fill(0) };
    }
}

/// Checks a key or token before storing it: printable ASCII, no spaces, sensible length.
pub fn check_secret(s: &str) -> Result<(), String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("the key is empty".to_owned());
    }
    if s.len() > MAX_SECRET {
        return Err("the key is too long".to_owned());
    }
    if !s.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the key contains spaces or characters that keys never contain".to_owned());
    }
    Ok(())
}

/// GitHub tokens the Copilot CLI accepts: fine-grained PATs (`github_pat_`) and OAuth tokens
/// (`gho_`, `ghu_`). Classic PATs (`ghp_`) are not supported by Copilot.
pub fn check_github_token(s: &str) -> Result<(), String> {
    check_secret(s)?;
    let s = s.trim();
    if s.starts_with("ghp_") {
        return Err("classic personal access tokens (ghp_) are not supported by Copilot; create a fine-grained token with the \"Copilot Requests\" permission".to_owned());
    }
    if !(s.starts_with("github_pat_") || s.starts_with("gho_") || s.starts_with("ghu_")) {
        return Err("this does not look like a GitHub token (github_pat_…, gho_… or ghu_…)".to_owned());
    }
    Ok(())
}

/// Removes a secret's value from text that may be shown or stored (error messages).
pub fn scrub(text: &str, secret: Option<&Secret>) -> String {
    match secret {
        Some(s) if s.expose().len() >= 6 => text.replace(s.expose(), "<hidden>"),
        _ => text.to_owned(),
    }
}

#[cfg(windows)]
mod imp {
    use super::Secret;
    use crate::cmd::wide;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    pub fn store(target: &str, value: &str) -> Result<(), String> {
        let mut t = wide(target);
        let mut user = wide("Windows Toolbox");
        let mut blob = value.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(t.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: every pointer in `cred` points into a buffer that outlives the call.
        let r = unsafe { CredWriteW(&cred, 0) };
        blob.fill(0);
        r.map_err(|e| format!("could not save to Windows Credential Manager: {}", e.message()))
    }

    pub fn load(target: &str) -> Option<Secret> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: on success CredReadW returns a buffer we read once and free with CredFree.
        unsafe {
            CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut p).ok()?;
            if p.is_null() {
                return None;
            }
            let c = &*p;
            let bytes = if c.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(p as *const _);
            let s = String::from_utf8(bytes).ok()?;
            (!s.is_empty()).then(|| Secret::new(s))
        }
    }

    pub fn delete(target: &str) -> Result<(), String> {
        let t = wide(target);
        // SAFETY: `t` is a NUL-terminated wide string that outlives the call.
        match unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code().0 as u32 == 0x8007_0490 => Ok(()), // ERROR_NOT_FOUND
            Err(e) => Err(format!("could not remove the key: {}", e.message())),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Secret;
    use std::collections::HashMap;
    use std::sync::Mutex;

    static MEM: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn store(target: &str, value: &str) -> Result<(), String> {
        let mut g = MEM.lock().map_err(|_| "lock")?;
        g.get_or_insert_with(HashMap::new).insert(target.to_owned(), value.to_owned());
        Ok(())
    }

    pub fn load(target: &str) -> Option<Secret> {
        let g = MEM.lock().ok()?;
        g.as_ref()?.get(target).map(|s| Secret::new(s.clone()))
    }

    pub fn delete(target: &str) -> Result<(), String> {
        if let Ok(mut g) = MEM.lock() {
            if let Some(m) = g.as_mut() {
                m.remove(target);
            }
        }
        Ok(())
    }
}

pub fn store(target: &str, value: &str) -> Result<(), String> {
    check_secret(value)?;
    imp::store(target, value.trim())
}

pub fn load(target: &str) -> Option<Secret> {
    imp::load(target)
}

pub fn delete(target: &str) -> Result<(), String> {
    imp::delete(target)
}

pub fn exists(target: &str) -> bool {
    load(target).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_and_checked() {
        let s = Secret::new("sk-test-123456".into());
        assert_eq!(format!("{s:?}"), "Secret(<hidden>)");
        assert_eq!(scrub("bad key sk-test-123456 refused", Some(&s)), "bad key <hidden> refused");
        assert!(check_secret("").is_err());
        assert!(check_secret("has space").is_err());
        assert!(check_secret("sk-ok").is_ok());
        assert!(check_github_token("ghp_classic").is_err());
        assert!(check_github_token("github_pat_11ABC").is_ok());
        assert!(check_github_token("gho_x").is_ok());
        assert!(check_github_token("sk-openai").is_err());
        store("t/x", "value-1").unwrap();
        assert_eq!(load("t/x").unwrap().expose(), "value-1");
        delete("t/x").unwrap();
        assert!(load("t/x").is_none());
    }
}
