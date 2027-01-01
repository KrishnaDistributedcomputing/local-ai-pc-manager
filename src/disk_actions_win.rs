//! Windows implementation of Disk usage Open in Explorer and Recycle Bin moves.
//!
//! Recycling uses `IFileOperation` with `FOF_ALLOWUNDO` and `FOFX_RECYCLEONDELETE` so Windows
//! refuses the operation instead of permanently deleting when a Recycle Bin is not available.
//! A progress sink records `PostDeleteItem` so success is only claimed when Windows confirms a
//! Recycle Bin item was created.

// Unsafe is needed here: these Win32 / COM calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::core::{implement, Ref, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetFileAttributesW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
    FILEOPERATION_FLAGS, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NO_UI,
};

use crate::disk_actions::{interpret_recycle_outcome, PathIdentity, PostDeleteEvidence, Refuse};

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

/// Capture volume serial + file index for TOCTOU checks. Opens with backup semantics so folders work.
pub fn capture_identity(path: &Path) -> Result<PathIdentity, Refuse> {
    refuse_if_ancestor_reparse(path)?;
    let w = wide(path);
    // SAFETY: open for metadata only; share read/write/delete so we do not block the owner.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|_| Refuse::Missing)?;
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: handle from CreateFileW above.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let guard = HandleGuard(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: valid open handle; info is a real out-parameter.
    unsafe { GetFileInformationByHandle(guard.0, &mut info) }.map_err(|_| Refuse::Missing)?;
    Ok(PathIdentity {
        volume_serial: info.dwVolumeSerialNumber,
        file_index_high: info.nFileIndexHigh,
        file_index_low: info.nFileIndexLow,
        is_dir: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
    })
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
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        dwflags: u32,
        _: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        let evidence = PostDeleteEvidence { hr: hrdelete.0, recycled_item_created: psinewlycreated.as_ref().is_some(), flags: dwflags };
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
    // NUL-terminated path; DeleteItem + FOFX_RECYCLEONDELETE refuses permanent delete when the
    // Recycle Bin cannot take the item; Advise/PostDeleteItem records per-item evidence.
    let (perform_err, aborted) = unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let flags = FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOF_NO_UI.0 | FOFX_RECYCLEONDELETE.0);
        op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
        // Advise once; DeleteItem's sink must be NULL when Advise is used (Microsoft docs).
        let _cookie = op.Advise(&sink_if).map_err(|e| e.to_string())?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None).map_err(|e| e.to_string())?;
        op.DeleteItem(&item, None).map_err(|e| e.to_string())?;
        let perform_err = op.PerformOperations().err().map(|e| e.message().to_string());
        // Query abort even when PerformOperations failed.
        let aborted = match op.GetAnyOperationsAborted() {
            Ok(b) => Some(b.as_bool()),
            Err(_) => None,
        };
        (perform_err, aborted)
    };
    let post = evidence.lock().ok().and_then(|g| *g);
    interpret_recycle_outcome(perform_err, aborted, post).into_result(path)
}
