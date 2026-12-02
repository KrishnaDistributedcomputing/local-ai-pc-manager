//! The native Windows "choose a folder" dialog (IFileOpenDialog, through the `rfd` crate).
//! It only returns a path the user clicked on; the caller still validates it like a typed one.

#![forbid(unsafe_code)]

/// Opens the folder picker and waits. `Ok(None)` means the user cancelled. Run it on a worker
/// thread: it blocks until the dialog is closed.
#[cfg(windows)]
pub fn pick_folder(title: &str) -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new().set_title(title).pick_folder().map(|p| p.to_string_lossy().into_owned()))
}

/// The preview build on Linux has no native dialog; the Windows build does.
#[cfg(not(windows))]
pub fn pick_folder(_title: &str) -> Result<Option<String>, String> {
    Err("The folder picker is part of the Windows build. In this preview, type a path under Advanced.".to_owned())
}
