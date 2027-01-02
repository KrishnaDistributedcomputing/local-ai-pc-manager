//! Made-up inspection data for the Linux preview build (screenshots). Never used on Windows.

use std::collections::HashMap;

use crate::inspect::{Detail, Module, Sig, SigInfo};

pub fn signature_of(path: &str) -> SigInfo {
    let p = path.to_ascii_lowercase();
    if p.contains("unsigned") || p.contains("helper") {
        SigInfo { status: Sig::Unsigned, signer: None }
    } else if p.contains("\\windows\\") {
        SigInfo { status: Sig::SignedCatalog, signer: None }
    } else {
        SigInfo { status: Sig::Signed, signer: Some("Example Software Inc.".to_owned()) }
    }
}

pub fn signatures(paths: &[String]) -> HashMap<String, SigInfo> {
    signatures_parallel(paths, 1)
}

pub fn signatures_parallel(paths: &[String], _workers: usize) -> HashMap<String, SigInfo> {
    paths.iter().map(|p| (p.clone(), signature_of(p))).collect()
}

/// Used through `inspect` on the Linux preview; kept for MCP demo host tests on Windows.
#[cfg_attr(windows, allow(dead_code))]
pub fn exe_path(pid: u32) -> Option<String> {
    Some(format!(r"C:\Program Files\Demo\pid-{pid}.exe"))
}

fn demo_path(name: &str) -> String {
    let sys = ["svchost.exe", "csrss.exe", "lsass.exe", "services.exe", "winlogon.exe", "dwm.exe", "explorer.exe", "conhost.exe"];
    if sys.iter().any(|s| name.eq_ignore_ascii_case(s)) {
        format!(r"C:\Windows\System32\{name}")
    } else {
        format!(r"C:\Program Files\{}\{name}", name.trim_end_matches(".exe"))
    }
}

pub fn detail(pid: u32, name: &str) -> Detail {
    let path = demo_path(name);
    let modules = ["ntdll.dll", "kernel32.dll", "kernelbase.dll", "user32.dll", "gdi32.dll", "advapi32.dll", "ole32.dll", "shell32.dll"]
        .iter()
        .map(|m| Module { name: (*m).to_owned(), path: format!(r"C:\Windows\System32\{m}") })
        .collect();
    let protected = ["csrss.exe", "lsass.exe", "System"].iter().any(|s| name.eq_ignore_ascii_case(s));
    Detail {
        pid,
        name: name.to_owned(),
        path: Some(path.clone()),
        path_note: None,
        started: Some("2026-12-24 07:15:02".to_owned()),
        threads: Some(12 + pid % 40),
        handles: if protected { None } else { Some(300 + pid % 900) },
        integrity: if protected { Some("System".to_owned()) } else { Some("Medium".to_owned()) },
        integrity_note: None,
        signature: signature_of(&path),
        modules,
        modules_note: if protected { Some(crate::inspect::ACCESS_DENIED.to_owned()) } else { None },
        gone: false,
    }
}

pub fn find_module(query: &str, pids: &[u32]) -> (Vec<(u32, Vec<String>)>, usize) {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return (Vec::new(), 0);
    }
    let hits = pids
        .iter()
        .take(6)
        .filter(|_| "ntdll.dll kernel32.dll user32.dll".contains(&q))
        .map(|&p| (p, vec![format!(r"C:\Windows\System32\{q}")]))
        .collect();
    (hits, 2)
}
