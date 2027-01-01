//! Trust check (v0.14.0), inspired by the signature checks of Sysinternals Sigcheck and the
//! highlighting in Autoruns: lists running programs and startup entries whose file is unsigned
//! or whose signature does not verify, with location hints (Temp, Downloads, AppData). It also
//! offers the optional VirusTotal hash lookup for a selected file. Everything runs offline
//! except a VirusTotal lookup the user asks for.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::inspect::{Sig, SigInfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Running,
    Startup,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Running => "Running program",
            Source::Startup => "Startup entry",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub source: Source,
    pub name: String,
    /// PID for running programs.
    pub pid: Option<u32>,
    pub path: String,
    pub signature: SigInfo,
    /// Where it lives, when that is worth a look ("Temp folder", "Downloads"...).
    pub location_hint: Option<&'static str>,
}

impl Item {
    /// Higher means more worth checking.
    pub fn concern(&self) -> u8 {
        let base = match self.signature.status {
            Sig::Invalid => 3,
            Sig::Unsigned => 2,
            _ => 0,
        };
        base + u8::from(self.location_hint.is_some() && base > 0)
    }
}

pub fn location_hint(path: &str) -> Option<&'static str> {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    if p.contains("\\temp\\") || p.contains("\\tmp\\") {
        Some("Temp folder")
    } else if p.contains("\\downloads\\") {
        Some("Downloads")
    } else if p.contains("\\appdata\\") {
        Some("AppData")
    } else if p.contains("\\programdata\\") {
        Some("ProgramData")
    } else if p.contains("\\users\\public\\") {
        Some("Public folder")
    } else {
        None
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub items: Vec<Item>,
    pub running_checked: usize,
    pub startup_checked: usize,
    /// Running programs whose file could not be read (protected, or ended).
    pub unreadable: usize,
}

pub fn scan() -> Report {
    let mut items = Vec::new();
    let mut running_checked = 0;
    let mut unreadable = 0;
    let mut seen: HashMap<String, ()> = HashMap::new();
    let host = crate::mcp::host::RealHost;
    let meta = crate::mcp::host::Host::proc_meta(&host);
    for m in &meta {
        let Some(exe) = m.exe.as_deref().filter(|e| !e.is_empty()) else {
            unreadable += 1;
            continue;
        };
        running_checked += 1;
        let sig = crate::inspect::signature_of(exe);
        if sig.status == Sig::Unavailable {
            unreadable += 1;
        }
        if sig.status.is_warning() {
            let key = format!("r:{}", exe.to_ascii_lowercase());
            if seen.insert(key, ()).is_some() {
                continue;
            }
            items.push(Item {
                source: Source::Running,
                name: crate::safety::file_name(exe).to_owned(),
                pid: Some(m.pid),
                path: exe.to_owned(),
                location_hint: location_hint(exe),
                signature: sig,
            });
        }
    }
    let entries = crate::autoruns::collect();
    let startup_checked = entries.len();
    for e in entries {
        if e.signature.status.is_warning() {
            items.push(Item {
                source: Source::Startup,
                name: e.name.clone(),
                pid: None,
                location_hint: location_hint(e.program.as_str()),
                path: e.program.clone().into_string(),
                signature: e.signature.clone(),
            });
        }
    }
    items.sort_by(|a, b| b.concern().cmp(&a.concern()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Report { items, running_checked, startup_checked, unreadable }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_hints() {
        assert_eq!(location_hint(r"C:\Users\me\AppData\Local\Temp\a.exe"), Some("Temp folder"));
        assert_eq!(location_hint(r"C:\Users\me\Downloads\a.exe"), Some("Downloads"));
        assert_eq!(location_hint(r"C:\Windows\System32\a.exe"), None);
    }

    #[test]
    fn invalid_signature_is_most_concerning() {
        let mk = |s| Item {
            source: Source::Running,
            name: "a".into(),
            pid: Some(1),
            path: r"C:\Users\me\Downloads\a.exe".into(),
            signature: SigInfo { status: s, signer: None },
            location_hint: Some("Downloads"),
        };
        assert!(mk(Sig::Invalid).concern() > mk(Sig::Unsigned).concern());
        assert_eq!(mk(Sig::Signed).concern(), 0);
    }
}
