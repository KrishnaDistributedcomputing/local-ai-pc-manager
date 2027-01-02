//! Windows side of process inspection (v0.12.0). Read-only; never asks for administrator rights.
//!
//! * image path: `QueryFullProcessImageNameW` with PROCESS_QUERY_LIMITED_INFORMATION
//! * threads: a Toolhelp thread snapshot
//! * handles: `GetProcessHandleCount`
//! * integrity level: the process token's TokenIntegrityLevel
//! * modules: `K32EnumProcessModulesEx` + `GetModuleFileNameExW`
//! * signature: the same WinVerifyTrust + catalog check the uninstaller uses (`launch_win`), plus the
//!   signer's name from the embedded signature (`CryptQueryObject`). Nothing goes online.

// Unsafe is needed here: these Win32 calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Security::Cryptography::{
    CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW, CryptMsgClose, CryptMsgGetParam,
    CryptQueryObject, CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
    CERT_QUERY_ENCODING_TYPE, CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO, CMSG_SIGNER_INFO_PARAM, HCERTSTORE,
};
use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::ProcessStatus::{GetModuleFileNameExW, K32EnumProcessModulesEx, LIST_MODULES_ALL};
use windows::Win32::System::Threading::{
    GetProcessHandleCount, GetProcessTimes, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

use crate::inspect::{Detail, Module, Sig, SigInfo, ACCESS_DENIED};
use crate::safety::FileSig;

const ERROR_ACCESS_DENIED_CODE: i32 = 5;

struct Proc(HANDLE);

impl Drop for Proc {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn denied(e: &windows::core::Error) -> bool {
    e.code().0 & 0xFFFF == ERROR_ACCESS_DENIED_CODE
}

fn image_path(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` UTF-16 units; `h` is an open process handle.
    unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
}

fn filetime_u64(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// Start time as "YYYY-MM-DD HH:MM:SS" local time.
fn start_label(h: HANDLE) -> Option<String> {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: all four out pointers are valid FILETIMEs; `h` is an open process handle.
    unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) }.ok()?;
    let ft = filetime_u64(c);
    if ft == 0 {
        return None;
    }
    // FILETIME counts 100 ns since 1601-01-01.
    let unix = (ft / 10_000_000).checked_sub(11_644_473_600)? as i64;
    Some(crate::procs::local_time_of(unix))
}

fn thread_count(pid: u32) -> Option<u32> {
    // SAFETY: plain Toolhelp call; the snapshot handle is closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.ok()?;
    let mut entry = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut n = 0u32;
    // SAFETY: `entry` has dwSize set as the API requires.
    let mut ok = unsafe { Thread32First(snap, &mut entry) }.is_ok();
    while ok {
        if entry.th32OwnerProcessID == pid {
            n += 1;
        }
        // SAFETY: same snapshot and entry.
        ok = unsafe { Thread32Next(snap, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is closed exactly once.
    unsafe {
        let _ = CloseHandle(snap);
    }
    Some(n)
}

fn handle_count(h: HANDLE) -> Option<u32> {
    let mut n = 0u32;
    // SAFETY: `n` is a valid out pointer.
    unsafe { GetProcessHandleCount(h, &mut n) }.ok()?;
    Some(n)
}

fn integrity(h: HANDLE) -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out pointer; closed below.
    unsafe { OpenProcessToken(h, TOKEN_QUERY, &mut token) }.map_err(|e| {
        if denied(&e) {
            ACCESS_DENIED.to_owned()
        } else {
            "not available".to_owned()
        }
    })?;
    let result = (|| {
        let mut need = 0u32;
        // SAFETY: a null buffer asks for the size.
        let _ = unsafe { GetTokenInformation(token, windows::Win32::Security::TokenIntegrityLevel, None, 0, &mut need) };
        if need == 0 || need > 4096 {
            return Err("not available".to_owned());
        }
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `need` bytes and is 8-aligned.
        unsafe {
            GetTokenInformation(token, windows::Win32::Security::TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), need, &mut need)
        }
        .map_err(|_| "not available".to_owned())?;
        // SAFETY: the buffer starts with a TOKEN_MANDATORY_LABEL written by Windows.
        let label = unsafe { &*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>() };
        let sid = label.Label.Sid;
        if sid.is_invalid() {
            return Err("not available".to_owned());
        }
        // SAFETY: `sid` is a valid SID inside `buf`.
        let rid = unsafe {
            let count = *GetSidSubAuthorityCount(sid);
            if count == 0 {
                return Err("not available".to_owned());
            }
            *GetSidSubAuthority(sid, u32::from(count - 1))
        };
        Ok(match rid {
            0x0000 => "Untrusted",
            0x1000 => "Low",
            0x2000 => "Medium",
            0x2100 => "Medium Plus",
            0x3000 => "High",
            0x4000 => "System",
            0x5000 => "Protected",
            _ => "Other",
        }
        .to_owned())
    })();
    // SAFETY: the token handle is closed exactly once.
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

fn modules(pid: u32) -> Result<Vec<Module>, String> {
    // SAFETY: plain OpenProcess; the handle is owned by the guard.
    let h = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) }.map_err(|e| {
        if denied(&e) {
            ACCESS_DENIED.to_owned()
        } else {
            "not available (the process may have ended)".to_owned()
        }
    })?;
    let p = Proc(h);
    let mut mods = vec![windows::Win32::Foundation::HMODULE::default(); 1024];
    let mut needed = 0u32;
    // SAFETY: `mods` is writable for its byte length.
    let ok = unsafe {
        K32EnumProcessModulesEx(
            p.0,
            mods.as_mut_ptr(),
            (mods.len() * std::mem::size_of::<windows::Win32::Foundation::HMODULE>()) as u32,
            &mut needed,
            LIST_MODULES_ALL.0,
        )
    };
    if !ok.as_bool() {
        return Err(ACCESS_DENIED.to_owned());
    }
    let n = (needed as usize / std::mem::size_of::<windows::Win32::Foundation::HMODULE>()).min(mods.len());
    let mut out = Vec::with_capacity(n);
    for &m in &mods[..n] {
        let mut buf = vec![0u16; 1024];
        // SAFETY: `buf` is writable for its length.
        let len = unsafe { GetModuleFileNameExW(Some(p.0), Some(m), &mut buf) } as usize;
        if len == 0 {
            continue;
        }
        let path = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        let name = path.rsplit('\\').next().unwrap_or(&path).to_owned();
        out.push(Module { name, path });
    }
    out.sort_by_key(|m| m.name.to_ascii_lowercase());
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn map_sig(s: FileSig) -> Sig {
    match s {
        FileSig::Signed => Sig::Signed,
        FileSig::SignedCatalog => Sig::SignedCatalog,
        FileSig::Unsigned => Sig::Unsigned,
        FileSig::Invalid => Sig::Invalid,
        FileSig::NotChecked | FileSig::Unknown => Sig::Unavailable,
    }
}

/// Signer name from an embedded signature. `None` when there is none (catalog-signed files).
fn embedded_signer(path: &str) -> Option<String> {
    let w = wide(path);
    let mut store = HCERTSTORE::default();
    let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: `w` is NUL-terminated; out pointers are valid; store and msg are released below.
    let ok = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            w.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            None,
            None,
            None,
            Some(&mut store),
            Some(&mut msg),
            None,
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let name = (|| {
        let mut size = 0u32;
        // SAFETY: asks for the size of the signer info.
        unsafe { CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, None, &mut size) }.ok()?;
        if size == 0 || size > 1 << 20 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `size` bytes and is aligned.
        unsafe { CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, Some(buf.as_mut_ptr().cast()), &mut size) }.ok()?;
        // SAFETY: the buffer holds a CMSG_SIGNER_INFO written by Windows.
        let info = unsafe { &*buf.as_ptr().cast::<CMSG_SIGNER_INFO>() };
        let mut find = CERT_INFO { Issuer: info.Issuer, SerialNumber: info.SerialNumber, ..Default::default() };
        // SAFETY: `find` points at issuer and serial number inside `buf`.
        let cert = unsafe {
            CertFindCertificateInStore(
                store,
                CERT_QUERY_ENCODING_TYPE(0x0001_0001),
                0,
                CERT_FIND_SUBJECT_CERT,
                Some((&mut find as *mut CERT_INFO).cast()),
                None,
            )
        };
        if cert.is_null() {
            return None;
        }
        let mut out = vec![0u16; 256];
        // SAFETY: `cert` is valid until freed; `out` is writable.
        let n = unsafe { CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut out)) } as usize;
        // SAFETY: the certificate context is freed exactly once.
        unsafe {
            let _ = CertFreeCertificateContext(Some(cert));
        }
        let s = String::from_utf16_lossy(&out[..n.saturating_sub(1).min(out.len())]);
        (!s.trim().is_empty()).then_some(s)
    })();
    // SAFETY: both handles were returned by CryptQueryObject and are released exactly once.
    unsafe {
        let _ = CryptMsgClose(Some(msg));
        let _ = CertCloseStore(Some(store), 0);
    }
    name
}

type Cache = Mutex<HashMap<String, (Option<std::time::SystemTime>, u64, SigInfo)>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Signature of one file, cached by path, size and modified time.
pub fn signature_of(path: &str) -> SigInfo {
    if !crate::safety::is_plain_local_path(path) {
        return SigInfo { status: Sig::Unavailable, signer: None };
    }
    let meta = std::fs::metadata(path).ok();
    let stamp = meta.as_ref().map(|m| (m.modified().ok(), m.len()));
    let key = path.to_ascii_lowercase();
    if let (Some((mt, len)), Ok(c)) = (stamp, cache().lock()) {
        if let Some((cmt, clen, info)) = c.get(&key) {
            if *cmt == mt && *clen == len {
                return info.clone();
            }
        }
    }
    let info = match crate::launch_win::open_locked(path) {
        Ok(file) => {
            let mut status = map_sig(crate::launch_win::signature(&file));
            // Store (MSIX/AppX) apps are signed as a package (AppxSignature.p7x), not per file, so a
            // file under WindowsApps without its own signature is not "unsigned".
            if status == Sig::Unsigned && path.to_ascii_lowercase().contains("\\program files\\windowsapps\\") {
                status = Sig::Unavailable;
            }
            let signer = if status == Sig::Signed || status == Sig::Invalid { embedded_signer(&file.final_path) } else { None };
            SigInfo { status, signer }
        }
        Err(_) => SigInfo { status: Sig::Unavailable, signer: None },
    };
    if let (Some((mt, len)), Ok(mut c)) = (stamp, cache().lock()) {
        if c.len() > 5000 {
            c.clear();
        }
        c.insert(key, (mt, len, info.clone()));
    }
    info
}

/// Signatures of many files (duplicates are checked once).
pub fn signatures(paths: &[String]) -> HashMap<String, SigInfo> {
    signatures_parallel(paths, 1)
}

/// Like [`signatures`], with bounded worker threads. Path results are cached inside [`signature_of`].
pub fn signatures_parallel(paths: &[String], workers: usize) -> HashMap<String, SigInfo> {
    let mut unique = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in paths {
        if p.is_empty() || !seen.insert(p.to_ascii_lowercase()) {
            continue;
        }
        unique.push(p.clone());
    }
    if unique.is_empty() {
        return HashMap::new();
    }
    let workers = workers.max(1).min(unique.len()).min(4);
    if workers <= 1 {
        return unique
            .into_iter()
            .map(|p| {
                let info = signature_of(&p);
                (p, info)
            })
            .collect();
    }
    let chunk = unique.len().div_ceil(workers);
    let parts: Vec<Vec<(String, SigInfo)>> = std::thread::scope(|scope| {
        unique
            .chunks(chunk)
            .map(|slice| scope.spawn(move || slice.iter().map(|p| (p.clone(), signature_of(p))).collect::<Vec<_>>()))
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    parts.into_iter().flatten().collect()
}

/// Full image path for a PID (`QueryFullProcessImageNameW`), when Windows allows it.
pub fn exe_path(pid: u32) -> Option<String> {
    // SAFETY: plain OpenProcess; the handle is closed when `Proc` drops.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let p = Proc(opened);
    image_path(p.0)
}

// ---------------------------------------------------------------------------------------------
// Details and module search
// ---------------------------------------------------------------------------------------------

pub fn detail(pid: u32, name: &str) -> Detail {
    let mut d = Detail { pid, name: name.to_owned(), ..Detail::default() };
    // SAFETY: plain OpenProcess; the handle is owned by the guard.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let h = match opened {
        Ok(h) => Proc(h),
        Err(e) => {
            d.gone = !denied(&e);
            let note = if denied(&e) { ACCESS_DENIED } else { "the process has ended" };
            d.path_note = Some(note.to_owned());
            d.integrity_note = Some(note.to_owned());
            d.signature = SigInfo { status: Sig::Unavailable, signer: None };
            match modules(pid) {
                Ok(m) => d.modules = m,
                Err(n) => d.modules_note = Some(n),
            }
            d.threads = thread_count(pid);
            return d;
        }
    };
    d.path = image_path(h.0);
    if d.path.is_none() {
        d.path_note = Some("not available".to_owned());
    }
    d.started = start_label(h.0);
    d.threads = thread_count(pid);
    d.handles = handle_count(h.0);
    match integrity(h.0) {
        Ok(i) => d.integrity = Some(i),
        Err(n) => d.integrity_note = Some(n),
    }
    d.signature = match &d.path {
        Some(p) => signature_of(p),
        None => SigInfo { status: Sig::Unavailable, signer: None },
    };
    match modules(pid) {
        Ok(m) => d.modules = m,
        Err(n) => d.modules_note = Some(n),
    }
    d
}

/// Processes that have a module whose name or path contains `query` (case-insensitive).
/// Returns (pid, matching module paths) and how many processes could not be read.
pub fn find_module(query: &str, pids: &[u32]) -> (Vec<(u32, Vec<String>)>, usize) {
    let q = query.trim().to_ascii_lowercase();
    let mut hits = Vec::new();
    let mut unreadable = 0;
    if q.is_empty() {
        return (hits, 0);
    }
    for &pid in pids {
        match modules(pid) {
            Ok(mods) => {
                let m: Vec<String> = mods
                    .into_iter()
                    .filter(|m| m.name.to_ascii_lowercase().contains(&q) || m.path.to_ascii_lowercase().contains(&q))
                    .map(|m| m.path)
                    .collect();
                if !m.is_empty() {
                    hits.push((pid, m));
                }
            }
            Err(_) => unreadable += 1,
        }
    }
    (hits, unreadable)
}
