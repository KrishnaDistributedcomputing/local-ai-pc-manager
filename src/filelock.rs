//! Who has this file open? (v0.14.0), inspired by Sysinternals Handle "find handle or DLL" but
//! without a driver: the Restart Manager API (`RmStartSession`, `RmRegisterResources`,
//! `RmGetList`) lists the programs that use a file. It is the same list Windows shows when it
//! says a file is in use. Read-only, no admin. Restart Manager reports programs of the current
//! user and, without admin, may miss programs of other users or services.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub pid: u32,
    pub name: String,
    /// "Application", "Service", "Explorer", "Console", "Critical" or "Other".
    pub kind: String,
    pub restartable: bool,
}

/// Checks the file path the user typed or picked.
pub fn check_file(p: &str) -> Result<String, String> {
    let p = p.trim().trim_matches('"').to_owned();
    if p.is_empty() {
        return Err("Choose a file first.".to_owned());
    }
    if cfg!(windows) && !crate::safety::is_plain_local_path(&p) {
        return Err("Enter a local file such as C:\\Users\\me\\Documents\\report.docx.".to_owned());
    }
    let path = std::path::Path::new(&p);
    if path.is_dir() {
        return Err("That is a folder. Choose a file.".to_owned());
    }
    if !path.is_file() {
        return Err(format!("{p} does not exist."));
    }
    Ok(p)
}

pub fn who_uses(path: &str) -> Result<Vec<User>, String> {
    // Low CPU and disk priority while asking the Restart Manager.
    let _priority = crate::diskuse::background_priority();
    #[cfg(windows)]
    {
        crate::filelock_win::who_uses(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(vec![
            User { pid: 9880, name: "Visual Studio Code".into(), kind: "Application".into(), restartable: true },
            User { pid: 14212, name: "Google Chrome".into(), kind: "Application".into(), restartable: true },
        ])
    }
}
