//! Running helper programs safely, and small OS helpers shared by several pages.
//!
//! Every external program is started with an absolute path and an argument *array* (never through
//! `cmd.exe` or a shell string), without a console window, with stdin closed, and with a timeout.
//! stdout and stderr are drained on their own threads so a chatty program can never fill the pipe
//! buffer and stall.

// Unsafe is needed here: Win32 known-folder, ShellExecuteW and process-hardening calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
// Some helpers are only called by the Windows implementation; the Linux preview build skips them.
#![cfg_attr(not(windows), allow(dead_code))]

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Most output kept from a helper program. Anything beyond this is read and thrown away (so the
/// child can never block on a full pipe) but never stored, so a hostile or broken tool cannot
/// exhaust memory.
const MAX_OUTPUT: usize = 32 * 1024 * 1024;

/// Output of a finished program: (stdout, or stderr when stdout is empty; exit code).
///
/// `exe` must be an absolute local path (use [`system_exe`]); a bare name would be searched for
/// in the current directory and `PATH`, which is how binary planting works.
pub fn run_hidden(exe: &str, args: &[&str], timeout: Duration) -> Result<(String, i32), String> {
    run_hidden_env(exe, args, &[], timeout)
}

/// Like [`run_hidden`], with extra environment variables set for the child (used to pin
/// `PSModulePath` so PowerShell cannot be tricked into loading a module from elsewhere).
pub fn run_hidden_env(exe: &str, args: &[&str], env: &[(&str, &str)], timeout: Duration) -> Result<(String, i32), String> {
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(exe) {
        return Err(format!("refused to start {exe}: not an absolute local path"));
    }
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("could not start {exe}: {e}"))?;

    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut p) = pipe {
                let mut chunk = [0u8; 16 * 1024];
                while let Ok(n) = p.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let room = MAX_OUTPUT.saturating_sub(bytes.len());
                    bytes.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
            bytes
        })
    };
    let out_t = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} timed out", short_name(exe)));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = decode(&out_t.join().unwrap_or_default());
    let out = if out.trim().is_empty() { decode(&err_t.join().unwrap_or_default()) } else { out };
    Ok((out, status.code().unwrap_or(-1)))
}

/// Output of [`run_with_input`]: stdout and stderr kept apart, and the exit code.
pub struct Finished {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// Starts `exe` (absolute local path) with an argument array, writes `input` to its standard
/// input and closes it, and collects stdout and stderr separately (each capped), with a
/// timeout. `cwd` is the child's working folder. Used for the GitHub Copilot CLI, which reads
/// the prompt from standard input, so the prompt never appears on a command line.
pub fn run_with_input(
    exe: &str,
    args: &[&str],
    env: &[(&str, &str)],
    input: &str,
    cwd: &std::path::Path,
    timeout: Duration,
) -> Result<Finished, String> {
    use std::io::Write;
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(exe) {
        return Err(format!("refused to start {exe}: not an absolute local path"));
    }
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("could not start {}: {e}", short_name(exe)))?;
    let mut stdin = child.stdin.take();
    let input = input.as_bytes().to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(mut w) = stdin.take() {
            let _ = w.write_all(&input);
        }
        // Dropping the handle closes the pipe: end of the prompt.
    });
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut p) = pipe {
                let mut chunk = [0u8; 16 * 1024];
                while let Ok(n) = p.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let room = (4 * 1024 * 1024usize).saturating_sub(bytes.len());
                    bytes.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
            bytes
        })
    };
    let out_t = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} did not answer within {} s", short_name(exe), timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let _ = writer.join();
    Ok(Finished {
        stdout: decode(&out_t.join().unwrap_or_default()),
        stderr: decode(&err_t.join().unwrap_or_default()),
        code: status.code().unwrap_or(-1),
    })
}

/// Opens `exe args` in a new console window the user can see and type into (used for the
/// official `copilot login` sign-in). Returns as soon as it has started.
#[cfg(windows)]
pub fn start_in_console(exe: &str, args: &[&str]) -> Result<(), String> {
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    if !crate::safety::is_plain_local_path(exe) {
        return Err(format!("refused to start {exe}: not an absolute local path"));
    }
    Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start {}: {e}", short_name(exe)))
}

fn short_name(exe: &str) -> &str {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe)
}

/// Console tools print UTF-8 or UTF-16LE (with BOM); anything else is decoded lossily.
fn decode(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
        return String::from_utf16_lossy(&units);
    }
    // `wsl.exe` writes UTF-16LE without a BOM: ASCII text with a NUL after every character.
    if bytes.len() >= 4 && bytes.len().is_multiple_of(2) && bytes[1] == 0 && bytes[3] == 0 && bytes[0] != 0 && bytes[2] != 0 {
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// `C:\Windows`, from the OS (not from the `SystemRoot` environment variable, which any parent
/// process can change).
#[cfg(windows)]
pub fn system_root() -> String {
    use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a valid, writable buffer of the given length.
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    if n > 0 && n < buf.len() {
        String::from_utf16_lossy(&buf[..n])
    } else {
        r"C:\Windows".to_owned()
    }
}

#[cfg(not(windows))]
pub fn system_root() -> String {
    r"C:\Windows".to_owned()
}

/// Absolute path of a program under `System32`.
pub fn system_exe(rel: &str) -> String {
    format!(r"{}\System32\{rel}", system_root())
}

/// Windows directory used for `explorer.exe` (`GetWindowsDirectoryW` / `%WINDIR%`).
/// Explorer lives in this folder, not under System32.
#[cfg(windows)]
pub fn windows_dir() -> String {
    use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a valid, writable buffer of the given length.
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    if n > 0 && n < buf.len() {
        String::from_utf16_lossy(&buf[..n])
    } else {
        system_root()
    }
}

#[cfg(not(windows))]
pub fn windows_dir() -> String {
    system_root()
}

/// Absolute path of File Explorer (`%WINDIR%\explorer.exe`).
pub fn explorer_exe() -> String {
    format!(r"{}\explorer.exe", windows_dir())
}

/// `ShellExecuteW` "open". Private: callers go through the checked wrappers below so the app can
/// only ever open an allowlisted URI, a file it wrote itself, or an uninstaller it validated.
/// No shell string is built; UAC prompts appear if the target requires elevation.
#[cfg(windows)]
fn shell_execute(target: &str, params: Option<&str>, dir: Option<&str>) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = wide(target);
    let p = params.map(wide);
    let d = dir.map(wide);
    // SAFETY: all strings are NUL-terminated and outlive the call; the verb is a constant.
    let r = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(file.as_ptr()),
            p.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            d.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    let code = r.0 as isize;
    if code > 32 {
        Ok(())
    } else if code == 5 {
        Err("access denied or the elevation prompt was cancelled".to_owned())
    } else {
        Err(format!("Windows could not open it (code {code})"))
    }
}

#[cfg(not(windows))]
fn shell_execute(target: &str, _params: Option<&str>, _dir: Option<&str>) -> Result<(), String> {
    Err(format!("preview build: would open {target}"))
}

/// Opens an `http`, `https`, `ms-settings:` or `windowsdefender:` address. Anything else
/// (`file:`, other protocol handlers, program paths) is refused.
pub fn open_uri(uri: &str) -> Result<(), String> {
    crate::safety::check_open_uri(uri).map_err(|e| format!("refused to open that address: {e}"))?;
    shell_execute(uri, None, None)
}

/// Opens a plain local folder in File Explorer (Disk usage "Open in Explorer").
pub fn open_folder_path(p: &std::path::Path) -> Result<(), String> {
    let s = p.display().to_string();
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(&s) {
        return Err("refused to open a path that is not a plain local path".to_owned());
    }
    if !p.is_dir() {
        return Err("that folder no longer exists".to_owned());
    }
    shell_execute(&s, None, None)
}

/// Selects a plain local file in File Explorer (`explorer.exe /select,path`).
pub fn reveal_in_explorer(p: &std::path::Path) -> Result<(), String> {
    let s = p.display().to_string();
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(&s) {
        return Err("refused to open a path that is not a plain local path".to_owned());
    }
    if !p.is_file() {
        return Err("that file no longer exists".to_owned());
    }
    // explorer.exe lives under %WINDIR%, not System32; the select argument is a validated path.
    shell_execute(&explorer_exe(), Some(&format!("/select,{s}")), None)
}

/// Opens a report file or the reports folder that this app wrote: a plain local path that is a
/// folder, or a `.html` / `.csv` file.
pub fn open_report_path(p: &std::path::Path) -> Result<(), String> {
    let s = p.display().to_string();
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(&s) {
        return Err("refused to open a path that is not a plain local path".to_owned());
    }
    let ext_ok = p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("csv"));
    if !(p.is_dir() || ext_ok) {
        return Err("refused to open that kind of file".to_owned());
    }
    shell_execute(&s, None, None)
}

/// File types that open in a viewer or editor and cannot run code. Scripts, programs, web pages
/// and source files are only ever shown in their folder.
/// (Not .csv or .tsv: Excel evaluates formulas and DDE links in them. Not .pdf: those are never
/// indexed, and a PDF viewer runs more than a text editor does.)
pub const SAFE_OPEN_EXTS: &[&str] =
    &["txt", "md", "markdown", "rst", "log", "json", "jsonl", "yaml", "yml", "toml", "ini", "cfg", "conf", "docx"];

pub fn can_open_file(path: &str) -> bool {
    // The extension of the last path component only; a stream suffix (`a.txt:evil.exe`) or a
    // trailing dot or space (which Windows ignores) never matches.
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && SAFE_OPEN_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Opens a file the Know my PC index lists (the caller has checked that), or its folder.
/// Plain local paths only; files only of the safe types above.
pub fn open_indexed_file(path: &str, reveal: bool) -> Result<(), String> {
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(path) {
        return Err("refused to open a path that is not a plain local path".to_owned());
    }
    let p = std::path::Path::new(path);
    if reveal {
        let dir = p.parent().filter(|d| d.is_dir()).ok_or("the folder no longer exists")?;
        return shell_execute(&dir.display().to_string(), None, None);
    }
    if !can_open_file(path) {
        return Err("this kind of file is only shown in its folder, not opened".to_owned());
    }
    if !p.is_file() {
        return Err("the file no longer exists".to_owned());
    }
    shell_execute(path, None, None)
}

/// Opens Programs and Features (`control.exe appwiz.cpl`, fixed text).
pub fn open_programs_and_features() -> Result<(), String> {
    shell_execute(&system_exe("control.exe"), Some("appwiz.cpl"), None)
}

/// Absolute path of a Windows "known folder" (Documents, Program Files, ...), straight from the
/// shell rather than from environment variables, which any parent process can set.
#[cfg(windows)]
pub fn known_folder(id: &windows::core::GUID) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: the returned string is copied and then freed with CoTaskMemFree as documented.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.as_ptr() as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Folders whose programs are considered trustworthy: Program Files (both), and Windows.
pub fn trusted_roots() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows};
        let mut v: Vec<String> =
            [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_Windows].into_iter().filter_map(known_folder).collect();
        v.push(system_root());
        v
    }
    #[cfg(not(windows))]
    {
        vec![r"C:\Program Files".to_owned(), r"C:\Program Files (x86)".to_owned(), system_root()]
    }
}

/// Environment-style variables that may appear in an installer's command, answered from the
/// shell's known folders so a poisoned process environment cannot redirect a path.
pub fn trusted_var(name: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon,
            FOLDERID_ProgramFilesCommonX86, FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData,
        };
        let id = match name.to_ascii_lowercase().as_str() {
            "programfiles" | "programw6432" => &FOLDERID_ProgramFiles,
            "programfiles(x86)" => &FOLDERID_ProgramFilesX86,
            "commonprogramfiles" | "commonprogramw6432" => &FOLDERID_ProgramFilesCommon,
            "commonprogramfiles(x86)" => &FOLDERID_ProgramFilesCommonX86,
            "localappdata" => &FOLDERID_LocalAppData,
            "appdata" => &FOLDERID_RoamingAppData,
            "programdata" | "allusersprofile" => &FOLDERID_ProgramData,
            "systemroot" | "windir" => return Some(system_root()),
            _ => return None,
        };
        known_folder(id)
    }
    #[cfg(not(windows))]
    {
        match name.to_ascii_lowercase().as_str() {
            "programfiles" => Some(r"C:\Program Files".to_owned()),
            "systemroot" | "windir" => Some(system_root()),
            _ => None,
        }
    }
}

/// Hardening that must happen before anything else loads a DLL or allocates much.
///
/// * `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)`: later `LoadLibrary` calls (graphics
///   drivers, COM, shell extensions) look only in System32, never in the app folder or the
///   current directory.
/// * `SetDllDirectoryW("")`: removes the current directory from the legacy search path.
/// * `HeapEnableTerminationOnCorruption`: a corrupted heap ends the process instead of being
///   exploitable.
///
/// Failures are ignored on purpose: these calls only ever make the process stricter.
pub fn harden_process() {
    #[cfg(windows)]
    {
        use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_SYSTEM32};
        use windows::Win32::System::Memory::{HeapEnableTerminationOnCorruption, HeapSetInformation};
        // SAFETY: plain Win32 calls with constant arguments (a null heap means "all heaps").
        unsafe {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
            let _ = SetDllDirectoryW(windows::core::w!(""));
            let _ = HeapSetInformation(None, HeapEnableTerminationOnCorruption, None, 0);
            // PROCESS_MITIGATION_IMAGE_LOAD_POLICY (a 32-bit flag word): never map DLLs from
            // network shares (NoRemoteImages, bit 0) or files with a Low integrity label
            // (NoLowMandatoryLabelImages, bit 1), and prefer System32 copies of DLLs
            // (PreferSystem32Images, bit 2). Fails harmlessly on Windows versions without it.
            let image_load: u32 = 0b111;
            let _ = windows::Win32::System::Threading::SetProcessMitigationPolicy(
                windows::Win32::System::Threading::ProcessImageLoadPolicy,
                (&image_load as *const u32).cast(),
                std::mem::size_of::<u32>(),
            );
        }
    }
}

/// A folder for small app settings (the first-launch tip, and anything similar later).
/// On Windows this is `%AppData%\Windows Toolbox`, from the known Roaming folder so it follows
/// folder redirection. Environment overrides exist only in the Linux preview build.
pub fn app_config_dir() -> std::path::PathBuf {
    #[cfg(not(windows))]
    {
        if let Some(d) = std::env::var_os("TOOLBOX_CONFIG_DIR") {
            return std::path::PathBuf::from(d);
        }
        if let Some(h) = std::env::var_os("HOME") {
            return std::path::PathBuf::from(h).join(".config/windows-toolbox");
        }
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData};
        if let Some(s) = known_folder(&FOLDERID_RoamingAppData) {
            return std::path::PathBuf::from(s).join("Windows Toolbox");
        }
        // Known-folder lookup can fail under rare profiles; never fall back to the MSIX
        // install directory ("."), which is read-only under WindowsApps.
        if let Ok(s) = std::env::var("APPDATA") {
            if !s.is_empty() {
                return std::path::PathBuf::from(s).join("Windows Toolbox");
            }
        }
        if let Some(s) = known_folder(&FOLDERID_LocalAppData) {
            return std::path::PathBuf::from(s).join("Windows Toolbox");
        }
        if let Ok(s) = std::env::var("LOCALAPPDATA") {
            if !s.is_empty() {
                return std::path::PathBuf::from(s).join("Windows Toolbox");
            }
        }
    }
    std::path::PathBuf::from(".")
}

#[cfg(windows)]
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Seconds to add to UTC to get local time (from the OS clock, rounded to 15 minutes).
#[cfg(windows)]
pub fn local_offset_secs() -> i64 {
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    // SAFETY: plain Win32 calls with no arguments.
    let (l, u) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let mins = |d: u16, h: u16, m: u16| i64::from(d) * 1440 + i64::from(h) * 60 + i64::from(m);
    let mut diff = mins(l.wDay, l.wHour, l.wMinute) - mins(u.wDay, u.wHour, u.wMinute);
    // Month boundary: the day numbers wrap.
    if diff > 14 * 60 {
        diff -= i64::from(days_in_month(u.wYear, u.wMonth)) * 1440;
    } else if diff < -14 * 60 {
        diff += i64::from(days_in_month(l.wYear, l.wMonth)) * 1440;
    }
    ((diff as f64 / 15.0).round() as i64) * 15 * 60
}

#[cfg(windows)]
fn days_in_month(y: u16, m: u16) -> u16 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Linux preview only: the offset printed by `date +%z` (read once).
#[cfg(not(windows))]
pub fn local_offset_secs() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        let out = Command::new("date").arg("+%z").output().ok();
        let s = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
        if s.len() != 5 {
            return 0;
        }
        let sign = if s.starts_with('-') { -1 } else { 1 };
        let h: i64 = s[1..3].parse().unwrap_or(0);
        let m: i64 = s[3..5].parse().unwrap_or(0);
        sign * (h * 3600 + m * 60)
    })
}

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds for a date and time, or `None` when any part is out of range. Dates come from
/// logs and registry values that other programs can write, so they are range-checked before the
/// arithmetic (no overflow, no nonsense years).
pub fn checked_unix(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    let ok = (1970..=9999).contains(&y)
        && (1..=12).contains(&mo)
        && (1..=31).contains(&d)
        && (0..24).contains(&h)
        && (0..60).contains(&mi)
        && (0..=60).contains(&s);
    ok.then(|| days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// (year, month, day, hour, minute) for Unix seconds.
pub fn civil(ts: i64) -> (i64, i64, i64, i64, i64) {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, (secs % 3600) / 60)
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `YYYY-MM-DD HH:MM` in local time for Unix seconds.
pub fn local_stamp(ts: i64) -> String {
    let (y, mo, d, h, mi) = civil(ts.saturating_add(local_offset_secs()).clamp(-62_135_596_800, 253_402_300_799));
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip() {
        for ts in [0_i64, 951_782_400, 1_733_000_000, 1_798_761_600] {
            let (y, m, d, h, mi) = civil(ts);
            assert_eq!(days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60, ts - ts.rem_euclid(60));
        }
    }

    #[test]
    fn checked_unix_rejects_nonsense() {
        assert_eq!(checked_unix(1970, 1, 1, 0, 0, 0), Some(0));
        assert_eq!(checked_unix(2026, 12, 1, 20, 47, 2), Some(1_796_158_022));
        assert_eq!(checked_unix(i64::MAX, 1, 1, 0, 0, 0), None);
        assert_eq!(checked_unix(2026, 13, 1, 0, 0, 0), None);
        assert_eq!(checked_unix(2026, 1, 1, 24, 0, 0), None);
        assert_eq!(checked_unix(-5, 1, 1, 0, 0, 0), None);
        assert!(!local_stamp(i64::MAX).is_empty(), "extreme timestamps must not overflow or panic");
        assert!(!local_stamp(i64::MIN).is_empty());
    }

    #[test]
    fn decodes_utf16_without_a_bom() {
        let wsl: Vec<u8> = "Ubuntu\r\nDebian\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&wsl), "Ubuntu\r\nDebian\r\n");
        assert_eq!(decode(b"plain text"), "plain text");
        assert_eq!(decode(b"ab"), "ab");
    }

    #[test]
    fn decodes_utf16_bom() {
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    }

    #[test]
    fn explorer_exe_is_under_windows_dir_not_system32() {
        let path = explorer_exe();
        assert!(path.ends_with(r"\explorer.exe"), "{path}");
        assert!(!path.to_ascii_lowercase().contains(r"\system32\explorer.exe"), "explorer.exe must not be resolved under System32: {path}");
        let win = windows_dir();
        assert!(path.starts_with(&win), "explorer path {path} should start with windows_dir {win}");
    }

    #[test]
    fn only_non_executable_file_types_are_opened_from_a_citation() {
        for ok in [r"C:\n\a.md", r"C:\n\b.TXT", r"C:\n\c.docx", r"C:\n\d.json"] {
            assert!(can_open_file(ok), "{ok}");
        }
        for bad in [
            r"C:\n\a.ps1",
            r"C:\n\a.bat",
            r"C:\n\a.cmd",
            r"C:\n\a.py",
            r"C:\n\a.js",
            r"C:\n\a.html",
            r"C:\n\a.htm",
            r"C:\n\a.xml",
            r"C:\n\a.sh",
            r"C:\n\a.exe",
            r"C:\n\a.md.exe",
            r"C:\n\a.sql",
            r"C:\n\noext",
            r"C:\n\a.lnk",
            r"C:\n\a.url",
            r"C:\n\a.hta",
            r"C:\n\a.chm",
            r"C:\n\a.csv",
            r"C:\n\a.tsv",
            r"C:\n\a.pdf",
            r"C:\n\a.txt:evil.exe",
            r"C:\n\a.txt.",
            r"C:\n\a.txt ",
            r"C:\dir.txt\noext",
            r"C:\n\.txt",
            "/tmp/dir.md/run",
        ] {
            assert!(!can_open_file(bad), "{bad}");
            assert!(open_indexed_file(bad, false).is_err(), "{bad}");
        }
        #[cfg(windows)]
        assert!(open_indexed_file(r"\\server\share\a.md", false).is_err());
    }
}
