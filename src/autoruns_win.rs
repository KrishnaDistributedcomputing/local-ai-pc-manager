//! Windows side of the startup entries list (v0.12.0). Read-only.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::autoruns::{program_from_command, service_program, task_command, task_enabled, task_trigger_kind, Entry, Kind};
use crate::inspect::signature_of;
use crate::winreg::{self, Root};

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
            out.push(Entry {
                kind: Kind::StartupFolder,
                location: label.to_owned(),
                name,
                program: e.path().display().to_string(),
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

fn tasks() -> Vec<Entry> {
    let root = PathBuf::from(crate::cmd::system_root()).join(r"System32\Tasks");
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
        e.signature = if e.program.is_empty() { Default::default() } else { signature_of(&e.program) };
    }
    all.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    all
}
