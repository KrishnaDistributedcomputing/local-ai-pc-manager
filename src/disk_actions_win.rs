//! Windows implementation of Disk usage Open in Explorer and Recycle Bin moves.
//!
//! Recycling uses `IFileOperation` with flags from [`crate::disk_actions::recycle_operation_flags`]:
//! `FOF_ALLOWUNDO` + `FOFX_RECYCLEONDELETE` (refuse permanent delete) + `FOF_NO_CONNECTED_ELEMENTS`
//! (do not also touch HTML companion folders). `FOF_NOCONFIRMATION` / `FOF_NO_UI` are never set.
//! Before `PerformOperations`, the volume is checked with `GetDriveTypeW` and `SHQueryRecycleBinW`.
//! `PreDeleteItem` aborts unless `TSF_DELETE_RECYCLE_IF_POSSIBLE` (`0x80`) is set. Success requires
//! `PostDeleteItem` with completed `SUCCEEDED(hrDelete)` (including live folder
//! `COPYENGINE_S_DONT_PROCESS_CHILDREN`), a non-null recycled item (`psiNewlyCreated`), the same
//! `0x80` bit in `dwFlags`, and when available a Recycle Bin path for the new item.
//! There is no `COPYENGINE_S_RECYCLED` in the SDK; `0x0027000A` is `COPYENGINE_S_ALREADY_DONE`.

// Unsafe is needed here: these Win32 / COM calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::core::{implement, Ref, HRESULT, PCWSTR};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetFileAttributesW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
    SHQueryRecycleBinW, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT, SHQUERYRBINFO,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};

use crate::disk_actions::{interpret_recycle_outcome, recycle_operation_flags, PostDeleteEvidence, Refuse};

// Win32 GetDriveTypeW return values (not always re-exported as named constants).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;

/// Parsing / filesystem path of a shell item (for Recycle Bin placement proof).
fn shell_item_path(item: &IShellItem) -> Option<String> {
    // Prefer filesystem path; fall back to absolute parsing name (Recycle Bin known-folder forms).
    for sigdn in [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING] {
        // SAFETY: GetDisplayName returns a CoTaskMem string; we copy then free.
        let owned = unsafe {
            let Ok(p) = item.GetDisplayName(sigdn) else { continue };
            let owned = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            owned
        };
        if let Some(s) = owned.filter(|s| !s.is_empty()) {
            return Some(s);
        }
    }
    None
}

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

/// Refuse when any ancestor (including the path itself) is a reparse point / junction.
pub fn refuse_if_ancestor_reparse(path: &Path) -> Result<(), Refuse> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        let w = wide(p);
        // SAFETY: NUL-terminated path; INVALID returns u32::MAX.
        let attrs = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
        if attrs != u32::MAX && attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(Refuse::ReparsePoint);
        }
        cur = p.parent().filter(|parent| parent.as_os_str().len() < p.as_os_str().len());
    }
    Ok(())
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

    // Refuse before PerformOperations when this volume has no Recycle Bin.
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: NUL-terminated root; info.cbSize is set; SHQueryRecycleBinW fills i64 fields.
    let hr = unsafe { SHQueryRecycleBinW(PCWSTR(w.as_ptr()), &mut info as *mut _) };
    if hr.is_err() {
        return Err(Refuse::UnsupportedVolume("the Recycle Bin is not available on this drive"));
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

struct SharedEvidence(Arc<Mutex<Option<PostDeleteEvidence>>>);

#[implement(IFileOperationProgressSink)]
struct RecycleSink(SharedEvidence);

impl IFileOperationProgressSink_Impl for RecycleSink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _hrresult: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, dwflags: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        // Abort permanent-delete paths: only continue when Windows will try to recycle.
        // windows crate / shobjidl_core.h: TSF_DELETE_RECYCLE_IF_POSSIBLE = 0x80 (not 0x1000).
        // Live C: folder dwFlags was 0x280 (= 0x200 | 0x80) — must accept.
        debug_assert_eq!(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, crate::disk_actions::TSF_DELETE_RECYCLE_IF_POSSIBLE);
        if !crate::disk_actions::pre_delete_allows_recycle(dwflags) {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_ABORT));
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        dwflags: u32,
        _: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        let new_item_path = psinewlycreated.as_ref().and_then(shell_item_path);
        let mut evidence = PostDeleteEvidence::new(hrdelete.0, psinewlycreated.as_ref().is_some(), dwflags);
        evidence.new_item_path = new_item_path;
        if let Ok(mut g) = self.0 .0.lock() {
            *g = Some(evidence);
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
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

    let evidence = Arc::new(Mutex::new(None));
    let sink_if: IFileOperationProgressSink = RecycleSink(SharedEvidence(Arc::clone(&evidence))).into();

    // SAFETY: CoCreateInstance of the shell FileOperation object; SHCreateItemFromParsingName on a
    // NUL-terminated path; DeleteItem with recycle-only flags; Advise/PostDeleteItem records evidence.
    let (perform_err, aborted) = unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        // Prefer the windows crate's named FILEOPERATION_FLAGS; builder is cross-checked in tests.
        let flags = FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NO_CONNECTED_ELEMENTS | FOF_SILENT | FOF_NOERRORUI;
        debug_assert_eq!(flags.0, recycle_operation_flags());
        op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
        // Advise once; DeleteItem's sink must be NULL when Advise is used (Microsoft docs).
        let _cookie = op.Advise(&sink_if).map_err(|e| e.to_string())?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None).map_err(|e| e.to_string())?;
        op.DeleteItem(&item, None).map_err(|e| e.to_string())?;
        let perform_err = op.PerformOperations().err().map(|e| e.message().to_string());
        let aborted = match op.GetAnyOperationsAborted() {
            Ok(b) => Some(b.as_bool()),
            Err(_) => None,
        };
        (perform_err, aborted)
    };
    let post = evidence.lock().ok().and_then(|g| g.clone());
    // Recycled: completed SUCCEEDED(hrDelete) + psiNewlyCreated + TSF 0x80 (see interpret_recycle_outcome).
    interpret_recycle_outcome(perform_err, aborted, post).into_result(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::{
        COPYENGINE_S_ALREADY_DONE, COPYENGINE_S_DONT_PROCESS_CHILDREN, COPYENGINE_S_USER_IGNORED, FOF_NOCONFIRMATION, FOF_NO_UI,
    };

    #[test]
    fn recycle_sdk_constants_match_windows_crate() {
        // shellapi.h / shobjidl_core.h values via the windows crate.
        assert_eq!(FOF_ALLOWUNDO.0, crate::disk_actions::FOF_ALLOWUNDO);
        assert_eq!(FOFX_RECYCLEONDELETE.0, crate::disk_actions::FOFX_RECYCLEONDELETE);
        assert_eq!(FOF_NO_CONNECTED_ELEMENTS.0, crate::disk_actions::FOF_NO_CONNECTED_ELEMENTS);
        assert_eq!(FOF_NOCONFIRMATION.0, crate::disk_actions::FOF_NOCONFIRMATION);
        assert_eq!(FOF_SILENT.0, crate::disk_actions::FOF_SILENT);
        assert_eq!(FOF_NOERRORUI.0, crate::disk_actions::FOF_NOERRORUI);
        assert_eq!(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, crate::disk_actions::TSF_DELETE_RECYCLE_IF_POSSIBLE);
        assert_eq!(TSF_DELETE_RECYCLE_IF_POSSIBLE.0, 0x80);
        assert_ne!(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, crate::disk_actions::TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC);
        // Live C: PreDeleteItem dwFlags was 0x280; 0x200 alone must refuse.
        assert!(crate::disk_actions::pre_delete_allows_recycle(0x280));
        assert!(!crate::disk_actions::pre_delete_allows_recycle(0x200));
        assert!(crate::disk_actions::pre_delete_allows_recycle(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32));
        assert!(!crate::disk_actions::pre_delete_allows_recycle(crate::disk_actions::TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC));
        assert_eq!(COPYENGINE_S_DONT_PROCESS_CHILDREN.0, crate::disk_actions::COPYENGINE_S_DONT_PROCESS_CHILDREN);
        assert_eq!(COPYENGINE_S_DONT_PROCESS_CHILDREN.0, 0x0027_0008);
        assert_eq!(COPYENGINE_S_ALREADY_DONE.0, crate::disk_actions::COPYENGINE_S_ALREADY_DONE);
        assert_eq!(COPYENGINE_S_USER_IGNORED.0, crate::disk_actions::COPYENGINE_S_USER_IGNORED);
        // Builder must equal the named-constant OR expression and must not include FOF_NO_UI / NOCONFIRMATION.
        let named = (FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NO_CONNECTED_ELEMENTS | FOF_SILENT | FOF_NOERRORUI).0;
        assert_eq!(recycle_operation_flags(), named);
        assert_eq!(recycle_operation_flags() & FOF_NOCONFIRMATION.0, 0);
        assert_ne!(recycle_operation_flags() & FOF_NO_UI.0, FOF_NO_UI.0);
    }
}
