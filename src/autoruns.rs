//! Startup entries (v0.12.0), inspired by Autoruns: a read-only list of what starts automatically,
//! with the signature status of each program. Nothing is enabled, disabled or deleted here.
//!
//! Sources: Run and RunOnce (HKCU and HKLM, including the 32-bit view), the Startup folders,
//! scheduled tasks that start at logon or boot, and services that start automatically.
//! Command lines and arguments are never shown, only the program path.

#![forbid(unsafe_code)]
#![cfg_attr(not(windows), allow(dead_code))]

use crate::inspect::{Sig, SigInfo};

#[cfg(not(windows))]
use crate::autoruns_demo as imp;
#[cfg(windows)]
use crate::autoruns_win as imp;

pub use imp::collect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    RunKey,
    StartupFolder,
    LogonTask,
    BootTask,
    AutoService,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::RunKey => "Run key",
            Kind::StartupFolder => "Startup folder",
            Kind::LogonTask => "Task at logon",
            Kind::BootTask => "Task at boot",
            Kind::AutoService => "Auto-start service",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    /// Where it is registered, e.g. "HKCU Run".
    pub location: String,
    pub name: String,
    /// Program path only (no arguments). Empty when it could not be worked out.
    pub program: String,
    pub enabled: bool,
    pub signature: SigInfo,
}

/// Program path from a Run-key command or a task action, without arguments. Handles quotes,
/// environment variables are left as written except the common %windir%/%SystemRoot%.
///
/// Unquoted commands that do not start with a path (`C:\…` or `\…`) take only the first token
/// (the launcher). Scanning later tokens for `.exe` would keep argument markers such as
/// `cmd /c echo ARG C:\Temp\helper.exe`.
pub fn program_from_command(cmd: &str) -> String {
    let cmd = cmd.trim();
    let exe = if let Some(rest) = cmd.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").to_owned()
    } else {
        let looks_like_path = cmd.starts_with('\\') || (cmd.len() >= 2 && cmd.as_bytes()[1] == b':');
        if !looks_like_path {
            // Launcher or bare name: never scan later arguments for another .exe.
            cmd.split_whitespace().next().unwrap_or("").to_owned()
        } else {
            let lower = cmd.to_ascii_lowercase();
            // Unquoted path: ends at the first extension that is followed by a space or the end.
            let mut end = None;
            for ext in [".exe", ".com", ".bat", ".cmd", ".lnk"] {
                let mut from = 0;
                while let Some(i) = lower[from..].find(ext) {
                    let at = from + i + ext.len();
                    if at == lower.len() || lower[at..].starts_with(' ') {
                        end = Some(end.map_or(at, |e: usize| e.min(at)));
                        break;
                    }
                    from = from + i + 1;
                }
            }
            match end {
                Some(e) => cmd[..e].to_owned(),
                None => cmd.split_whitespace().next().unwrap_or("").to_owned(),
            }
        }
    };
    expand_windows_vars(exe.trim())
}

fn expand_windows_vars(p: &str) -> String {
    let lower = p.to_ascii_lowercase();
    for v in ["%windir%", "%systemroot%"] {
        if lower.starts_with(v) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            return format!("{root}{}", &p[v.len()..]);
        }
    }
    p.to_owned()
}

/// The executable a service runs, from its ImagePath (which may be quoted and have arguments).
pub fn service_program(image_path: &str) -> String {
    let p = program_from_command(image_path);
    // Kernel drivers use \SystemRoot\... .
    if let Some(rest) = p.strip_prefix(r"\SystemRoot\").or_else(|| p.strip_prefix(r"\systemroot\")) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        return format!(r"{root}\{rest}");
    }
    if let Some(rest) = p.strip_prefix(r"\??\") {
        return rest.to_owned();
    }
    if !p.contains('\\') && !p.is_empty() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        return format!(r"{root}\System32\{p}");
    }
    p
}

/// Scheduled-task triggers that mean "starts by itself": logon or boot.
pub fn task_trigger_kind(xml: &str) -> Option<Kind> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let mut boot = false;
    for t in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Triggers") {
        for trig in t.children().filter(|n| n.is_element()) {
            match trig.tag_name().name() {
                "LogonTrigger" => return Some(Kind::LogonTask),
                "BootTrigger" => boot = true,
                _ => {}
            }
        }
    }
    boot.then_some(Kind::BootTask)
}

/// First `<Exec><Command>` of a task, as a program path.
pub fn task_command(xml: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let cmd = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Command")?.text()?.trim().to_owned();
    Some(program_from_command(&cmd))
}

pub fn task_enabled(xml: &str) -> bool {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return true };
    !doc.descendants().any(|n| {
        n.is_element()
            && n.tag_name().name() == "Enabled"
            && n.parent().is_some_and(|p| p.tag_name().name() == "Settings")
            && n.text().is_some_and(|t| t.trim().eq_ignore_ascii_case("false"))
    })
}

/// Case-insensitive search over name, program and location.
pub fn matches(e: &Entry, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    q.is_empty()
        || e.name.to_ascii_lowercase().contains(&q)
        || e.program.to_ascii_lowercase().contains(&q)
        || e.location.to_ascii_lowercase().contains(&q)
        || e.kind.label().to_ascii_lowercase().contains(&q)
}

pub fn unsigned_count(entries: &[Entry]) -> usize {
    entries.iter().filter(|e| e.signature.status == Sig::Unsigned || e.signature.status == Sig::Invalid).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_is_taken_without_arguments() {
        assert_eq!(program_from_command(r#""C:\Program Files\App\app.exe" --start -x"#), r"C:\Program Files\App\app.exe");
        assert_eq!(program_from_command(r"C:\Program Files\App\app.exe /silent"), r"C:\Program Files\App\app.exe");
        assert_eq!(program_from_command(r"C:\Tools\a.exe"), r"C:\Tools\a.exe");
        assert_eq!(program_from_command(r#""C:\a b\c.exe""#), r"C:\a b\c.exe");
        assert_eq!(program_from_command(""), "");
    }

    #[test]
    fn unquoted_launcher_does_not_keep_later_exe_or_arg_markers() {
        let cmd = r"cmd /c echo ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert_eq!(program.to_ascii_lowercase(), "cmd");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));

        let spaced = r"C:\Program Files\Vendor\app.exe --token UNIQUE_ARG_MARKER_99";
        let program = program_from_command(spaced);
        assert_eq!(program, r"C:\Program Files\Vendor\app.exe");
        assert!(!program.contains("UNIQUE_ARG_MARKER_99"));
    }

    #[test]
    fn service_paths_are_normalised() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        assert_eq!(service_program(r"\SystemRoot\System32\drivers\x.sys"), r"C:\Windows\System32\drivers\x.sys");
        assert_eq!(service_program(r#""C:\Program Files\S\svc.exe" -k netsvcs"#), r"C:\Program Files\S\svc.exe");
        assert_eq!(service_program(r"C:\Windows\system32\svchost.exe -k netsvcs -p"), r"C:\Windows\system32\svchost.exe");
    }

    const TASK: &str = r#"<?xml version="1.0"?>
<Task xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
  <Settings><Enabled>false</Enabled></Settings>
  <Actions><Exec><Command>"C:\Program Files\X\x.exe"</Command><Arguments>--token secret</Arguments></Exec></Actions>
</Task>"#;

    #[test]
    fn task_xml_trigger_command_and_enabled() {
        assert_eq!(task_trigger_kind(TASK), Some(Kind::LogonTask));
        assert_eq!(task_command(TASK).as_deref(), Some(r"C:\Program Files\X\x.exe"));
        assert!(!task_enabled(TASK));
        let boot = TASK.replace("LogonTrigger", "BootTrigger");
        assert_eq!(task_trigger_kind(&boot), Some(Kind::BootTask));
        let time = TASK.replace("LogonTrigger", "TimeTrigger");
        assert_eq!(task_trigger_kind(&time), None);
        assert_eq!(task_trigger_kind("not xml"), None);
    }
}
