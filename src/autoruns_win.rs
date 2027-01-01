//! Windows side of the startup entries list (v0.12.0). Read-only.
//!
//! Shortcut targets use `IShellLinkW` (unsafe Win32 / COM). Every unsafe block has a SAFETY comment.

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

use crate::autoruns::{program_from_command, service_program, task_command, task_enabled, task_trigger_kind, Entry, Kind};
use crate::inspect::signature_of;
use crate::winreg::{self, Root};

/// Target path of a `.lnk` shortcut (arguments are ignored). Empty / None when the shortcut cannot
/// be read or has no filesystem target.
pub fn shortcut_target(lnk_path: &str) -> Option<String> {
    if lnk_path.is_empty() || !crate::safety::is_plain_local_path(lnk_path) {
        return None;
    }
    let wide: Vec<u16> = lnk_path.encode_utf16().chain([0]).collect();
    // SAFETY: COM init for this call; matched with CoUninitialize below. Nested inits are refcounted.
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

    // SAFETY: CoCreateInstance of ShellLink; IPersistFile::Load on a NUL-terminated path; GetPath
    // writes into a caller-owned buffer. Arguments are never read.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 260];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let target = String::from_utf16_lossy(&buf[..end]);
        let target = target.trim();
        if target.is_empty() || !crate::safety::is_plain_local_path(target) {
            return None;
        }
        Some(target.to_owned())
    }
}

fn run_keys() -> Vec<Entry> {
    let run = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let once = r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce";
    let wow = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    let wow_once = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce";
    let mut out = Vec::new();
    for (root, key, label) in [
        (Root::Hkcu, run, "HKCU Run"),
        (Root::Hkcu, once, "HKCU RunOnce"),
        (Root::Hklm, run, "HKLM Run"),
        (Root::Hklm, once, "HKLM RunOnce"),
        (Root::Hklm, wow, "HKLM Run (32-bit)"),
        (Root::Hklm, wow_once, "HKLM RunOnce (32-bit)"),
    ] {
        for (name, command) in winreg::enum_string_values(root, key) {
            out.push(Entry {
                kind: Kind::RunKey,
                location: label.to_owned(),
                name,
                program: program_from_command(&command),
                enabled: true,
                signature: Default::default(),
            });
        }
    }
    out
}

fn startup_folders() -> Vec<Entry> {
    let folders = [
        ("User Startup folder", crate::cmd::trusted_var("appdata").map(|p| format!(r"{p}\Microsoft\Windows\Start Menu\Programs\Startup"))),
        (
            "All-users Startup folder",
            crate::cmd::trusted_var("programdata").map(|p| format!(r"{p}\Microsoft\Windows\Start Menu\Programs\StartUp")),
        ),
    ];
    let mut out = Vec::new();
    for (label, dir) in folders {
        let Some(dir) = dir else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") || !e.path().is_file() {
                continue;
            }
            // Resolve .lnk targets through the shared sanitizer; never export the shortcut file name
            // or its arguments field.
            let path = e.path().display().to_string();
            out.push(Entry {
                kind: Kind::StartupFolder,
                location: label.to_owned(),
                name,
                program: program_from_command(&path),
                enabled: true,
                signature: Default::default(),
            });
        }
    }
    out
}

const MAX_TASK_FILE: u64 = 2 * 1024 * 1024;

fn walk_tasks(dir: &Path, root: &Path, out: &mut Vec<Entry>, budget: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let p = e.path();
        if p.is_dir() {
            walk_tasks(&p, root, out, budget);
            continue;
        }
        *budget -= 1;
        if e.metadata().map_or(true, |m| m.len() > MAX_TASK_FILE) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let xml = decode_xml(&bytes);
        let Some(kind) = task_trigger_kind(&xml) else { continue };
        let rel = p.strip_prefix(root).unwrap_or(&p).display().to_string();
        out.push(Entry {
            kind,
            location: format!(r"\{rel}"),
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            program: task_command(&xml).unwrap_or_default(),
            enabled: task_enabled(&xml),
            signature: Default::default(),
        });
    }
}

fn decode_xml(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Logon and boot tasks from schtasks.exe. A standard user cannot list
/// C:\Windows\System32\Tasks (access denied), but schtasks /query works without admin and
/// reports the schedule type of each trigger ("At logon time", "At system start up").
fn tasks_from_schtasks() -> Vec<Entry> {
    let Ok(list) = crate::manage::imp::load_tasks() else { return Vec::new() };
    let raw = SCHTASKS_TYPES.lock().map(|m| m.clone()).unwrap_or_default();
    let mut out: Vec<Entry> = Vec::new();
    for t in list {
        let kinds: Vec<Kind> = raw
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(&t.path))
            .filter_map(|(_, ty)| {
                let ty = ty.to_ascii_lowercase();
                if ty.starts_with("at logon") {
                    Some(Kind::LogonTask)
                } else if ty.starts_with("at system start") {
                    Some(Kind::BootTask)
                } else {
                    None
                }
            })
            .collect();
        let Some(&kind) = kinds.iter().min_by_key(|k| if **k == Kind::LogonTask { 0 } else { 1 }) else { continue };
        if out.iter().any(|e| e.location.eq_ignore_ascii_case(&t.path)) {
            continue;
        }
        // Task.action is already resolve-or-redact (COM handlers stay "COM", never re-resolved).
        let program = if t.action.is_empty() || t.action.eq_ignore_ascii_case("N/A") {
            crate::autoruns::SanitizedProgram::default()
        } else {
            t.action.clone()
        };
        out.push(Entry {
            kind,
            location: t.path.clone(),
            name: t.path.rsplit('\\').next().unwrap_or(&t.path).to_owned(),
            program,
            enabled: t.enabled,
            signature: Default::default(),
        });
    }
    out
}

static SCHTASKS_TYPES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Reads schtasks CSV and remembers (task path, schedule type) for each row, because a task with
/// several triggers has one row per trigger and the parsed Task does not keep the type.
fn remember_schedule_types() {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(crate::cmd::system_exe("schtasks.exe"));
    cmd.args(["/query", "/fo", "csv", "/v"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::cmd::CREATE_NO_WINDOW);
    }
    let Ok(out) = cmd.output() else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut types = Vec::new();
    let mut rdr = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes());
    for rec in rdr.records().flatten() {
        if rec.len() > 18 {
            types.push((rec.get(1).unwrap_or("").trim().to_owned(), rec.get(18).unwrap_or("").trim().to_owned()));
        }
    }
    if let Ok(mut m) = SCHTASKS_TYPES.lock() {
        *m = types;
    }
}

fn tasks() -> Vec<Entry> {
    let root = PathBuf::from(crate::cmd::system_root()).join(r"System32\Tasks");
    if std::fs::read_dir(&root).is_err() {
        remember_schedule_types();
        return tasks_from_schtasks();
    }
    let mut out = Vec::new();
    let mut budget = 5000;
    walk_tasks(&root, &root, &mut out, &mut budget);
    out
}

fn services() -> Vec<Entry> {
    let Ok(list) = crate::manage::imp::load_services() else { return Vec::new() };
    list.into_iter()
        .filter(|s| matches!(s.start.to_ascii_lowercase().as_str(), "auto" | "boot" | "system"))
        .map(|s| Entry {
            kind: Kind::AutoService,
            location: format!("Service ({})", s.start),
            program: service_program(&s.path),
            name: if s.display.is_empty() { s.name } else { s.display },
            enabled: true,
            signature: Default::default(),
        })
        .collect()
}

pub fn collect() -> Vec<Entry> {
    let mut all = run_keys();
    all.extend(startup_folders());
    all.extend(tasks());
    all.extend(services());
    for e in &mut all {
        e.signature = if e.program.is_empty() { Default::default() } else { signature_of(e.program.as_str()) };
    }
    all.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    all
}
