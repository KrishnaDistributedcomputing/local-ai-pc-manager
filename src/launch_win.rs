//! Windows only: checks a file's Authenticode signature on an open handle, and starts a confirmed
//! uninstaller without a time-of-check / time-of-use gap.
//!
//! The uninstaller is opened with share mode `FILE_SHARE_READ` only, so while the handle is open
//! nobody can open it for writing, rename it or delete it (and NTFS will not rename a folder that
//! contains an open file). With the handle held, the app
//! 1. asks Windows for the file's real path (`GetFinalPathNameByHandleW`, which resolves links and
//!    junctions) and checks it is still the plain local path that was shown, with the same trust,
//! 2. re-checks the Authenticode signature of the locked bytes (`WinVerifyTrust` on the handle),
//!    which must match what the dialog showed,
//! 3. starts the process suspended, checks that its image is that same file, then lets it run.
//!
//! The handle is closed only after the process exists.

// Unsafe is needed here: Win32 file-handle, WinVerifyTrust and CreateProcess calls (windows crate) have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_ELEVATION_REQUIRED, ERROR_SHARING_VIOLATION, GENERIC_READ, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminEnumCatalogFromHash,
    CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext, CATALOG_INFO,
};
use windows::Win32::Security::WinTrust::{
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
    WTD_UI_NONE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileInformationByHandle, GetFileType, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_NAME_NORMALIZED, FILE_SHARE_READ, FILE_TYPE_DISK, GETFINALPATHNAMEBYHANDLE_FLAGS, OPEN_EXISTING,
    VOLUME_NAME_DOS,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, QueryFullProcessImageNameW, ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_SUSPENDED,
    CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, PROCESS_NAME_WIN32, STARTUPINFOW,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::cmd::wide;
use crate::safety::{self, FileSig, Trust, UninstallPlan};

/// An open file handle that denies writers and deleters; closed on drop.
pub struct LockedFile {
    handle: HANDLE,
    /// The file's real path (links resolved), as a plain local path.
    pub final_path: String,
}

impl Drop for LockedFile {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

/// Opens `path` for reading with sharing limited to other readers, and resolves its real path.
pub fn open_locked(path: &str) -> Result<LockedFile, String> {
    if !safety::is_plain_local_path(path) {
        return Err("the program is not a plain local path".to_owned());
    }
    let w = wide(path);
    // SAFETY: `w` is NUL-terminated and outlives the call; no security attributes or template.
    let handle =
        unsafe { CreateFileW(PCWSTR(w.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }
            .map_err(|e| match win32_code(&e) {
                c if c == ERROR_SHARING_VIOLATION.0 => "another program has the program open for writing".to_owned(),
                2 | 3 => format!("program not found: {path}"),
                _ => format!("could not open the program: {}", e.message()),
            })?;
    // From here the guard closes the handle on every path.
    let mut locked = LockedFile { handle, final_path: String::new() };
    // SAFETY: valid handle; `info` is a properly sized out struct.
    unsafe {
        if GetFileType(handle) != FILE_TYPE_DISK {
            return Err("the program is not a file on disk".to_owned());
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        GetFileInformationByHandle(handle, &mut info).map_err(|e| e.message().to_string())?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            return Err("the program path is a folder".to_owned());
        }
    }
    let raw = final_path_raw(handle)?;
    locked.final_path = safety::final_path_to_plain(&raw)
        .ok_or_else(|| format!("the program resolves to a network or device path ({})", safety::clip_text(&raw, 300)))?;
    Ok(locked)
}

fn final_path_raw(handle: HANDLE) -> Result<String, String> {
    let mut buf = vec![0u16; 1024];
    for _ in 0..2 {
        // SAFETY: valid handle; `buf` is writable for its whole length.
        let n = unsafe {
            GetFinalPathNameByHandleW(handle, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0))
        } as usize;
        if n == 0 {
            return Err("Windows could not tell where the uninstaller really is".to_owned());
        }
        if n < buf.len() {
            return Ok(String::from_utf16_lossy(&buf[..n]));
        }
        buf = vec![0u16; n + 1];
    }
    Err("the uninstaller path is too long".to_owned())
}

/// Authenticode status of the bytes behind `file` (embedded signature first, then the Windows
/// catalogs). Revocation is not checked online, so this never touches the network.
pub fn signature(file: &LockedFile) -> FileSig {
    let path = wide(&file.final_path);
    // SAFETY: the structs are zero-initialised and filled as WinVerifyTrust documents; `path`,
    // `info` and the handle outlive both calls; the state is always closed.
    let code = unsafe {
        let mut info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(path.as_ptr()),
            hFile: file.handle,
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut info;
        verify(&mut data)
    };
    match safety::classify_wintrust(code) {
        FileSig::Unsigned => catalog_signature(file, &path).unwrap_or(FileSig::Unsigned),
        other => other,
    }
}

/// Runs WinVerifyTrust (verify, then close) with the common settings.
unsafe fn verify(data: &mut WINTRUST_DATA) -> u32 {
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the caller guarantees `data` is fully initialised for the chosen union member.
    let r = unsafe { WinVerifyTrust(HWND::default(), &mut action, (data as *mut WINTRUST_DATA).cast()) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: same `data` as above; this call releases the state the first call created.
    let _ = unsafe { WinVerifyTrust(HWND::default(), &mut action, (data as *mut WINTRUST_DATA).cast()) };
    r as u32
}

/// Looks the file's SHA-256 hash up in the system catalogs and verifies the catalog. `None` when
/// the file is in no catalog.
fn catalog_signature(file: &LockedFile, path: &[u16]) -> Option<FileSig> {
    // SAFETY: every out pointer is valid; contexts are released on every path below.
    unsafe {
        let mut admin: isize = 0;
        CryptCATAdminAcquireContext2(&mut admin, None, w!("SHA256"), None, None).ok()?;
        let result = (|| {
            let mut size = 0u32;
            let _ = CryptCATAdminCalcHashFromFileHandle2(admin, file.handle, &mut size, None, None);
            if size == 0 || size > 64 {
                return None;
            }
            let mut hash = vec![0u8; size as usize];
            CryptCATAdminCalcHashFromFileHandle2(admin, file.handle, &mut size, Some(hash.as_mut_ptr()), None).ok()?;
            let cat = CryptCATAdminEnumCatalogFromHash(admin, &hash, None, None);
            if cat == 0 {
                return None;
            }
            let mut info = CATALOG_INFO { cbStruct: std::mem::size_of::<CATALOG_INFO>() as u32, ..Default::default() };
            let got = CryptCATCatalogInfoFromContext(cat, &mut info, 0);
            let sig = got.ok().map(|_| {
                let tag: Vec<u16> = hash.iter().map(|b| format!("{b:02X}")).collect::<String>().encode_utf16().chain([0]).collect();
                let mut ci = WINTRUST_CATALOG_INFO {
                    cbStruct: std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32,
                    dwCatalogVersion: 0,
                    pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                    pcwszMemberTag: PCWSTR(tag.as_ptr()),
                    pcwszMemberFilePath: PCWSTR(path.as_ptr()),
                    hMemberFile: file.handle,
                    pbCalculatedFileHash: hash.as_mut_ptr(),
                    cbCalculatedFileHash: size,
                    pcCatalogContext: std::ptr::null_mut(),
                    hCatAdmin: admin,
                };
                let mut data: WINTRUST_DATA = std::mem::zeroed();
                data.dwUnionChoice = WTD_CHOICE_CATALOG;
                data.Anonymous.pCatalog = &mut ci;
                match safety::classify_wintrust(verify(&mut data)) {
                    FileSig::Signed => FileSig::SignedCatalog,
                    other => other,
                }
            });
            let _ = CryptCATAdminReleaseCatalogContext(admin, cat, 0);
            sig
        })();
        let _ = CryptCATAdminReleaseContext(admin, 0);
        result
    }
}

/// Checks the confirmed plan against the locked file: same real path, same trust, same signature.
fn recheck(plan: &UninstallPlan, file: &LockedFile) -> Result<(), String> {
    if !safety::same_local_path(&file.final_path, &plan.exe) {
        return Err(format!(
            "the uninstaller now resolves to {} instead of the path that was shown (a link or junction may have been changed)",
            file.final_path
        ));
    }
    let trusted = crate::cmd::trusted_roots().iter().any(|r| safety::is_under(&file.final_path, r));
    let trust = if trusted { Trust::Trusted } else { Trust::Untrusted };
    if trust != plan.trust {
        return Err("the uninstaller's location changed trust level after it was shown".to_owned());
    }
    safety::launch_signature_check(plan.signature, signature(file))
}

/// Starts the uninstaller the user confirmed, with the checks described at the top of this file.
pub fn launch_uninstaller(plan: &UninstallPlan) -> Result<(), String> {
    launch_uninstaller_wait(plan, None).map(|_| ())
}

/// Like `launch_uninstaller`, and with `Some(timeout)` also waits for the process to end and
/// returns its exit code (`None` when no wait was asked for). The file lock is released as soon
/// as the process exists, so an uninstaller that deletes its own folder is not blocked.
pub fn launch_uninstaller_wait(plan: &UninstallPlan, wait: Option<std::time::Duration>) -> Result<Option<u32>, String> {
    let file = open_locked(&plan.exe)?;
    recheck(plan, &file)?;
    let dir = std::path::Path::new(&file.final_path).parent().map(|d| wide(&d.display().to_string()));
    let app = wide(&file.final_path);
    let mut cmdline = wide(&plan.command_line());
    let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: all strings are NUL-terminated and outlive the call (`cmdline` is writable, as
    // CreateProcessW requires); no handles are inherited.
    let created = unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            None,
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &si,
            &mut pi,
        )
    };
    match created {
        Ok(()) => {
            let check = image_matches(pi.hProcess, &file.final_path);
            // SAFETY: handles from CreateProcessW; the suspended process is either resumed or terminated.
            unsafe {
                if check.is_ok() {
                    ResumeThread(pi.hThread);
                } else {
                    let _ = TerminateProcess(pi.hProcess, 1);
                }
                let _ = CloseHandle(pi.hThread);
            }
            drop(file);
            let exit = match (&check, wait) {
                (Ok(()), Some(t)) => Some(wait_exit(pi.hProcess, t)),
                _ => None,
            };
            // SAFETY: the process handle from CreateProcessW, closed once.
            unsafe {
                let _ = CloseHandle(pi.hProcess);
            }
            check?;
            exit.transpose()
        }
        // Uninstallers that require administrator rights cannot be started by CreateProcess from
        // a standard process; ShellExecuteEx shows the UAC prompt. The file is still locked.
        Err(e) if win32_code(&e) == ERROR_ELEVATION_REQUIRED.0 => {
            let r = elevate(&file, plan, dir.as_deref(), wait);
            drop(file);
            r
        }
        Err(e) => Err(format!("Windows could not start the uninstaller: {}", e.message())),
    }
}

/// Waits for a process to end and reads its exit code.
fn wait_exit(process: HANDLE, timeout: std::time::Duration) -> Result<u32, String> {
    let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1).min(u32::MAX - 1);
    // SAFETY: a live process handle owned by the caller.
    let r = unsafe { WaitForSingleObject(process, ms) };
    if r != WAIT_OBJECT_0 {
        return Err(format!("the uninstaller was still running after {} minutes; the app stopped waiting for it", timeout.as_secs() / 60));
    }
    let mut code = 0u32;
    // SAFETY: as above; `code` is a valid out pointer.
    unsafe { GetExitCodeProcess(process, &mut code) }.map_err(|e| format!("could not read the uninstaller's result: {}", e.message()))?;
    Ok(code)
}

fn elevate(file: &LockedFile, plan: &UninstallPlan, dir: Option<&[u16]>, wait: Option<std::time::Duration>) -> Result<Option<u32>, String> {
    let app = wide(&file.final_path);
    let params = (!plan.args.is_empty()).then(|| wide(&plan.args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("open"),
        lpFile: PCWSTR(app.as_ptr()),
        lpParameters: params.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        lpDirectory: dir.map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the struct and all strings outlive the call; the verb is a constant.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        if win32_code(&e) == ERROR_CANCELLED.0 {
            "the elevation prompt was cancelled".to_owned()
        } else {
            format!("Windows could not start the uninstaller: {}", e.message())
        }
    })?;
    if info.hProcess.is_invalid() {
        return Ok(None);
    }
    let check = image_matches(info.hProcess, &file.final_path);
    let exit = match (&check, wait) {
        (Ok(()), Some(t)) => Some(wait_exit(info.hProcess, t)),
        _ => None,
    };
    // SAFETY: SEE_MASK_NOCLOSEPROCESS hands us the process handle, closed once here.
    unsafe {
        let _ = CloseHandle(info.hProcess);
    }
    // The elevated process is already running; a mismatch is reported (it cannot be undone).
    check.map_err(|e| format!("{e} (the elevated process was already started)"))?;
    exit.transpose()
}

/// The started process's image is the file that was checked.
fn image_matches(process: HANDLE, expected: &str) -> Result<(), String> {
    let mut buf = vec![0u16; 2048];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` units; the handle is a live process handle.
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }
        .map_err(|e| format!("could not confirm which program started: {}", e.message()))?;
    let image = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    if safety::same_local_path(&image, expected) {
        Ok(())
    } else {
        Err(format!("a different program ({image}) started instead of the checked uninstaller; it was stopped"))
    }
}
