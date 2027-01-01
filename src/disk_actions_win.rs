//! Windows implementation of Disk usage Open in Explorer and Recycle Bin moves.
//!
//! Recycling uses `IFileOperation` with `FOF_ALLOWUNDO` and `FOFX_RECYCLEONDELETE` so Windows
//! refuses the operation instead of permanently deleting when a Recycle Bin is not available.

// Unsafe is needed here: these Win32 / COM calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetFileAttributesW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FILEOPERATION_FLAGS, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO,
    FOF_NO_UI,
};

use crate::disk_actions::Refuse;

// Win32 GetDriveTypeW return values (not always re-exported as named constants).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn drive_root(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        let letter = (bytes[0] as char).to_ascii_uppercase();
        if letter.is_ascii_alphabetic() {
            return Some(format!("{letter}:\\"));
        }
    }
    None
}

pub fn volume_allows_recycle(path: &Path) -> Result<(), Refuse> {
    let root = drive_root(path).ok_or(Refuse::UnsupportedVolume("only fixed local drives can be recycled from here"))?;
    let w = wide(Path::new(&root));
    // SAFETY: NUL-terminated root path such as C:\.
    let drive = unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) };
    match drive {
        DRIVE_FIXED => {}
        DRIVE_REMOVABLE => {
            return Err(Refuse::UnsupportedVolume("removable drives do not always have a Recycle Bin"));
        }
        DRIVE_REMOTE => return Err(Refuse::UnsupportedVolume("network locations are not recycled from here")),
        DRIVE_CDROM => return Err(Refuse::UnsupportedVolume("optical drives cannot use the Recycle Bin")),
        _ => return Err(Refuse::UnsupportedVolume("only fixed local drives can be recycled from here")),
    }
    let item = wide(path);
    // SAFETY: attributes of an existing path; INVALID returns u32::MAX.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(item.as_ptr())) };
    if attrs == u32::MAX {
        return Err(Refuse::Missing);
    }
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(Refuse::ReparsePoint);
    }
    Ok(())
}

pub fn open_in_explorer(path: &Path) -> Result<String, String> {
    let s = path.display().to_string();
    if !crate::safety::is_plain_local_path(&s) {
        return Err(Refuse::NotLocal.message());
    }
    if path.is_dir() {
        crate::cmd::open_folder_path(path)?;
        return Ok(format!("Opened {}", path.display()));
    }
    if path.is_file() {
        crate::cmd::reveal_in_explorer(path)?;
        return Ok(format!("Selected {} in Explorer", path.display()));
    }
    Err(Refuse::Missing.message())
}

pub fn move_to_recycle_bin(path: &Path) -> Result<String, String> {
    let wide_path = wide(path);
    // SAFETY: COM init for this worker thread; matched with CoUninitialize in ComGuard.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: balances CoInitializeEx on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _com = ComGuard;

    // SAFETY: CoCreateInstance of the shell FileOperation object; SHCreateItemFromParsingName on a
    // NUL-terminated path; DeleteItem + FOFX_RECYCLEONDELETE refuses permanent delete when the
    // Recycle Bin cannot take the item.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let flags = FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOF_NO_UI.0 | FOFX_RECYCLEONDELETE.0);
        op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None).map_err(|e| e.to_string())?;
        op.DeleteItem(&item, None).map_err(|e| e.to_string())?;
        op.PerformOperations()
            .map_err(|e| format!("Could not move to the Recycle Bin ({}). Nothing was permanently deleted.", e.message()))?;
        let aborted = op.GetAnyOperationsAborted().unwrap_or(true.into());
        if aborted.as_bool() {
            return Err("The move to the Recycle Bin was cancelled. The original is unchanged.".into());
        }
    }
    Ok(format!("Moved {} to the Recycle Bin", path.display()))
}
