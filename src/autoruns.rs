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
/// Whitelist: emit only the resolved program path, never any remainder.
/// - Quoted: the quoted segment only (unmatched quotes → empty).
/// - Non-path launcher (`cmd /c …`): the first whitespace token only.
/// - Path-prefixed (`C:\…` or `\…`): stop at the first executable token (known extension at a
///   token boundary). Nothing after that token is kept, including path-shaped arguments.
///   Ambiguous forms (flag, bare word, or a second absolute path before an extension is found)
///   return empty so callers omit them.
pub fn program_from_command(cmd: &str) -> String {
    let cmd = cmd.trim();
    let exe = if let Some(rest) = cmd.strip_prefix('"') {
        match rest.split_once('"') {
            Some((path, _)) => path.to_owned(),
            None => String::new(), // unmatched opening quote
        }
    } else {
        let looks_like_path = cmd.starts_with('\\') || (cmd.len() >= 2 && cmd.as_bytes()[1] == b':');
        if !looks_like_path {
            // Launcher or bare name: never scan later arguments for another .exe.
            cmd.split_whitespace().next().unwrap_or("").to_owned()
        } else {
            match end_of_first_executable_path(cmd) {
                Some(e) => cmd[..e].to_owned(),
                None => String::new(),
            }
        }
    };
    expand_windows_vars(exe.trim())
}

const PROGRAM_EXTS: &[&str] = &[".exe", ".com", ".bat", ".cmd", ".lnk", ".sys"];

fn token_ends_with_program_ext(tok: &str) -> bool {
    let lower = tok.to_ascii_lowercase();
    PROGRAM_EXTS.iter().any(|ext| lower.ends_with(ext))
}

/// End index (exclusive) of the first absolute path that ends with a known program extension.
/// Stops at that token — path-shaped arguments after it are never included.
fn end_of_first_executable_path(cmd: &str) -> Option<usize> {
    let bytes = cmd.as_bytes();
    if !(cmd.starts_with('\\') || (cmd.len() >= 2 && bytes[1] == b':')) {
        return None;
    }
    let mut pos = 0usize;
    let mut tok_index = 0usize;
    while pos < cmd.len() {
        while pos < cmd.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= cmd.len() {
            break;
        }
        let start = pos;
        while pos < cmd.len() && !bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let tok = &cmd[start..pos];
        if tok_index > 0 {
            let t = tok.as_bytes();
            if t.first().is_some_and(|b| *b == b'-' || *b == b'/') {
                // Flag before the executable was identified.
                return None;
            }
            // A second absolute path means the first token was not a complete program.
            if tok.starts_with('\\') || (tok.len() >= 2 && t[1] == b':') {
                return None;
            }
            // Bare positional (no `\`) before an extension — ambiguous.
            if !tok.contains('\\') {
                return None;
            }
        }
        if token_ends_with_program_ext(tok) {
            return Some(pos);
        }
        tok_index += 1;
    }
    None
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
    fn path_prefixed_command_with_args_does_not_keep_later_exe_or_markers() {
        let cmd = r"C:\Tools\runner --label ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert!(program.is_empty(), "ambiguous path-prefixed command must be omitted, got {program:?}");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));
    }

    #[test]
    fn positional_bare_token_before_extension_is_omitted() {
        let cmd = r"C:\Tools\runner CASE42 C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert!(program.is_empty(), "positional CASE42 must omit the whole command, got {program:?}");
        assert!(!program.contains("CASE42"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));
    }

    #[test]
    fn path_shaped_arguments_after_exe_are_stripped() {
        assert_eq!(program_from_command(r"C:\Tools\prog.exe C:\some\file.txt"), r"C:\Tools\prog.exe");
        assert_eq!(program_from_command(r"C:\Tools\prog.exe /config:C:\x\y.json"), r"C:\Tools\prog.exe");
        assert_eq!(
            program_from_command(r#"C:\Windows\System32\rundll32.exe C:\Temp\MARKER_DLL\foo.dll,Entry"#),
            r"C:\Windows\System32\rundll32.exe"
        );
        let program = program_from_command(r"C:\Tools\runner.exe C:\Temp\CASE42.cmd");
        assert_eq!(program, r"C:\Tools\runner.exe");
        assert!(!program.contains("CASE42"));
    }

    #[test]
    fn path_shaped_argument_before_identified_exe_is_omitted() {
        // No extension on the first token; second token is a path-shaped argument.
        let cmd = r"C:\Tools\runner C:\Temp\CASE42.cmd";
        let program = program_from_command(cmd);
        assert!(program.is_empty(), "must omit, got {program:?}");
        assert!(!program.contains("CASE42"));

        let cmd = r"C:\Tools\runner DOMAIN\CASE42 C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert!(program.is_empty(), "must omit, got {program:?}");
        assert!(!program.contains("CASE42"));
    }

    #[test]
    fn shortcut_command_with_arguments_keeps_only_lnk_path() {
        let cmd = r#""C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk" /arg:LNK_ARG_MARKER"#;
        let program = program_from_command(cmd);
        assert!(program.to_ascii_lowercase().ends_with("helper.lnk"), "{program}");
        assert!(!program.contains("LNK_ARG_MARKER"));
        assert!(!program.contains("/arg"));
    }

    #[test]
    fn unmatched_quote_is_omitted() {
        assert_eq!(program_from_command(r#""C:\Tools\app.exe --secret=X"#), "");
    }

    /// Property-style: every export/AI builder that touches startup or task commands must run the
    /// raw string through [`program_from_command`] so argument markers never appear in output.
    #[test]
    fn export_and_ai_builders_never_emit_raw_command_markers() {
        const MARKER: &str = "EXPORT_RAW_ARG_MARKER_ZZ9";
        let dirty = [
            format!(r#"C:\Tools\app.exe --secret={MARKER}"#),
            format!(r#"C:\Tools\runner {MARKER} C:\Temp\helper.exe"#),
            format!(r#""C:\Startup\app.lnk" /arg:{MARKER}"#),
            format!(r#"cmd /c echo {MARKER}"#),
            format!(r#""C:\Program Files\Vendor\app.exe" /silent {MARKER}"#),
            // Path-shaped / backslash-containing arguments.
            format!(r#"C:\Tools\prog.exe C:\some\{MARKER}.txt"#),
            format!(r#"C:\Tools\prog.exe /config:C:\x\{MARKER}.json"#),
            format!(r#"C:\Tools\runner C:\Temp\{MARKER}.cmd"#),
            format!(r#"C:\Tools\runner DOMAIN\{MARKER} C:\Temp\helper.exe"#),
            format!(r#"C:\Windows\System32\rundll32.exe C:\Temp\{MARKER}\foo.dll,Entry"#),
            format!(r#"powershell.exe -File C:\Temp\{MARKER}.ps1"#),
        ];
        for cmd in &dirty {
            let program = program_from_command(cmd);
            assert!(!program.contains(MARKER), "program_from_command leaked marker from {cmd:?} → {program:?}");

            let line = crate::know_ingest::format_task_index_line(r"\Test\Export", cmd, true, Some("Runs from a Temp folder"));
            assert!(!line.contains(MARKER), "Know my PC task line leaked marker: {line}");

            if let Some(agent_line) = crate::agent_tools::format_flagged_task_line(r"\Test\Export", "Runs from a Temp folder", cmd, true) {
                assert!(!agent_line.contains(MARKER), "agent prompt line leaked marker: {agent_line}");
            }

            // Snapshot / MCP startup row shape: program field only.
            let startup_program = program_from_command(cmd);
            assert!(!startup_program.contains(MARKER));
        }

        // Scheduled-task CSV parser must store only the sanitized program path.
        let csv = format!(
            "\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Test\\Marker\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"C:\\Tools\\app.exe C:\\Temp\\{MARKER}.txt\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n"
        );
        let tasks = crate::manage::parse_schtasks_csv(&csv);
        assert!(!tasks.is_empty(), "expected a parsed task");
        for t in &tasks {
            assert!(!t.action.contains(MARKER), "Task.action still holds raw args: {}", t.action);
            assert!(!t.action.contains(r"C:\Temp"), "path-shaped arg leaked: {}", t.action);
        }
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
