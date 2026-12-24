//! Windows Restart Manager calls for "who has this file open". Read-only: the session is only
//! used to ask `RmGetList`; nothing is shut down or restarted.

// Unsafe is needed here: the Restart Manager calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, WIN32_ERROR};
use windows::Win32::System::RestartManager::{
    RmConsole, RmCritical, RmEndSession, RmExplorer, RmGetList, RmMainWindow, RmOtherWindow, RmRegisterResources, RmService,
    RmStartSession, CCH_RM_SESSION_KEY, RM_PROCESS_INFO,
};

use crate::filelock::User;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn from_wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session was started by RmStartSession and is ended exactly once.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

pub fn who_uses(path: &str) -> Result<Vec<User>, String> {
    let mut handle = 0u32;
    let mut key = vec![0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: `handle` and `key` are valid out buffers; key holds CCH_RM_SESSION_KEY + 1 units.
    let rc = unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) };
    if rc != WIN32_ERROR(0) {
        return Err(format!("Restart Manager could not start (error {})", rc.0));
    }
    let session = Session(handle);
    let w = wide(path);
    let files = [PCWSTR(w.as_ptr())];
    // SAFETY: `files` holds one NUL-terminated path that lives until the call returns.
    let rc = unsafe { RmRegisterResources(session.0, Some(&files), None, None) };
    if rc != WIN32_ERROR(0) {
        return Err(format!("Windows could not check this file (error {})", rc.0));
    }
    let mut list: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..6 {
        let mut needed = 0u32;
        let mut count = list.len() as u32;
        let mut reasons = 0u32;
        let ptr = if list.is_empty() { None } else { Some(list.as_mut_ptr()) };
        // SAFETY: `list` holds `count` entries; the out pointers are valid.
        let rc = unsafe { RmGetList(session.0, &mut needed, &mut count, ptr, &mut reasons) };
        if rc == WIN32_ERROR(0) {
            list.truncate(count as usize);
            break;
        }
        if rc == ERROR_MORE_DATA {
            list = vec![RM_PROCESS_INFO::default(); needed as usize + 4];
            continue;
        }
        return Err(format!("Windows could not list the programs using this file (error {})", rc.0));
    }
    Ok(list
        .iter()
        .map(|p| {
            let kind = match p.ApplicationType {
                t if t == RmMainWindow || t == RmOtherWindow => "Application",
                t if t == RmService => "Service",
                t if t == RmExplorer => "Explorer",
                t if t == RmConsole => "Console",
                t if t == RmCritical => "Critical",
                _ => "Other",
            };
            let svc = from_wide(&p.strServiceShortName);
            let mut name = from_wide(&p.strAppName);
            if name.is_empty() {
                name = svc;
            }
            User { pid: p.Process.dwProcessId, name, kind: kind.to_owned(), restartable: p.bRestartable.as_bool() }
        })
        .collect())
}
