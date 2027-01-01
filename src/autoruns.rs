//! Startup entries (v0.12.0), inspired by Autoruns: a read-only list of what starts automatically,
//! with the signature status of each program. Nothing is enabled, disabled or deleted here.
//!
//! Sources: Run and RunOnce (HKCU and HKLM, including the 32-bit view), the Startup folders,
//! scheduled tasks that start at logon or boot, and auto-start services.
//! Command lines and arguments are never shown, only the program path.

#![forbid(unsafe_code)]
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;

use crate::inspect::{Sig, SigInfo};
use crate::safety::is_command_separator;

#[cfg(not(windows))]
use crate::autoruns_demo as imp;
#[cfg(windows)]
use crate::autoruns_win as imp;

pub use imp::collect;

/// Shown when an unquoted command cannot be reduced to a trusted executable path.
pub const COMMAND_HIDDEN: &str = "(command hidden)";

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

/// Extensions accepted for a resolvable unquoted executable prefix.
const RESOLVABLE_EXTS: &[&str] = &[".exe", ".com", ".bat", ".cmd", ".lnk", ".sys"];

/// Program path from a Run-key command or a task action, without arguments.
///
/// Allow-list only — nothing after the executable is ever kept:
/// - (a) Quoted: the quoted segment must itself be a plausible executable path (ends at a program
///   extension). A whole command inside one pair of quotes (`"C:\Tools\agent.exe --token=X"`) is
///   truncated to the first extension prefix that resolves, or redacted — never exported raw.
///   Unmatched quotes → [`COMMAND_HIDDEN`].
/// - (b) Unquoted: the **shortest** prefix ending in a known program extension at a **separator**
///   boundary that resolves to an existing local file or a known system binary. The remainder
///   after that prefix must be empty or start with a separator (and is never exported).
///   Unquoted resolved candidates must not contain whitespace/control after the drive/dir
///   portion unless the whole candidate is a real on-disk path.
/// - Otherwise: the file name of the first separator-delimited token (or of an embedded exe
///   boundary inside a glued token), or [`COMMAND_HIDDEN`].
///
/// Separators are every Unicode whitespace / control / bidi / zero-width space
/// ([`is_command_separator`]). Normalisation never deletes them (see `clip_text` /
/// `clean_registry_text`); it maps them to ASCII spaces so boundaries survive.
pub fn program_from_command(cmd: &str) -> String {
    let cmd = trim_separators(cmd);
    if cmd.is_empty() {
        return String::new();
    }

    if let Some(rest) = cmd.strip_prefix('"') {
        return match rest.split_once('"') {
            Some((path, _)) => program_from_quoted_interior(path),
            None => COMMAND_HIDDEN.to_owned(),
        };
    }

    if let Some(resolved) = shortest_resolvable_exe_prefix(cmd) {
        return resolved;
    }

    first_token_file_name(cmd).unwrap_or_else(|| COMMAND_HIDDEN.to_owned())
}

/// Quoted Run-key / task interiors. Keep a clean path ending at an extension; never keep args that
/// were stuffed inside the same quotes as the executable.
fn program_from_quoted_interior(interior: &str) -> String {
    let path = expand_windows_vars(trim_separators(interior));
    if path.is_empty() {
        return String::new();
    }
    // Same shortest-prefix rule as unquoted (`cmd.exe /c …\.cmd` → `cmd.exe`).
    if let Some(resolved) = shortest_resolvable_exe_prefix(&path) {
        return resolved;
    }
    let Some(end) = first_exe_extension_end(&path) else {
        return COMMAND_HIDDEN.to_owned();
    };
    let prefix = trim_separators(&path[..end]);
    let rem = &path[end..];
    if !rem.is_empty() {
        // Extension then more text, and the prefix did not resolve → redact.
        return COMMAND_HIDDEN.to_owned();
    }
    // Ends at an extension. Keep only a plausible single path (`Program Files\…\app.exe`).
    // Whole commands stuffed into one quote pair (`runner /c …`, `runner DOMAIN\x scripts\y.exe`) redact.
    if !plausible_quoted_single_path(prefix) {
        return COMMAND_HIDDEN.to_owned();
    }
    prefix.to_owned()
}

fn looks_like_glued_arg_start(rem: &str) -> bool {
    rem.chars().next().is_some_and(|c| matches!(c, '-' | '/' | '=' | ',' | '|' | '&' | '>' | '<' | '('))
}

/// True when a separator is followed by `-`, `/`, or `=` — classic in-quote argument shape.
fn quoted_interior_has_arg_pattern(path: &str) -> bool {
    let mut after_sep = false;
    for c in path.chars() {
        if is_command_separator(c) {
            after_sep = true;
            continue;
        }
        if after_sep {
            if matches!(c, '-' | '/' | '=') {
                return true;
            }
            after_sep = false;
        }
    }
    false
}

/// A quoted path may include spaces inside at most one path component (`Program Files`). More than
/// one spaced component, or separator-then-`-`/`/`/`=`, means the quotes held a whole command.
fn plausible_quoted_single_path(path: &str) -> bool {
    if quoted_interior_has_arg_pattern(path) {
        return false;
    }
    let mut spaced_components = 0usize;
    for comp in path.split(['\\', '/']) {
        if comp.chars().any(is_command_separator) {
            spaced_components += 1;
            if spaced_components > 1 {
                return false;
            }
        }
    }
    true
}

/// Byte index just past the first program extension that ends the path or is followed by a
/// separator / glued-arg marker.
fn first_exe_extension_end(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    let mut best: Option<usize> = None;
    for ext in RESOLVABLE_EXTS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(ext) {
            let at = from + i + ext.len();
            let ok = at == lower.len()
                || s[at..].chars().next().is_some_and(|c| is_command_separator(c) || looks_like_glued_arg_start(&s[at..]));
            if ok {
                best = Some(best.map_or(at, |b| b.min(at)));
            }
            from = from + i + 1;
        }
    }
    best
}

fn trim_separators(s: &str) -> &str {
    s.trim_matches(is_command_separator)
}

fn first_separator_token(cmd: &str) -> Option<&str> {
    let start = cmd.find(|c: char| !is_command_separator(c))?;
    let rest = &cmd[start..];
    let end = rest.find(is_command_separator).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|t| !t.is_empty())
}

/// File name of the first token. If args were previously glued onto an exe (`agent.exe--token=X`),
/// keep only through the embedded extension — never the glued suffix.
fn first_token_file_name(cmd: &str) -> Option<String> {
    let first = first_separator_token(cmd)?;
    let lower = first.to_ascii_lowercase();
    let mut best: Option<usize> = None;
    for ext in RESOLVABLE_EXTS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(ext) {
            let at = from + i + ext.len();
            // Extension ends the token, or is followed by non-path glue (args stuck on).
            let ok = at == lower.len()
                || lower.as_bytes().get(at).is_some_and(|b| {
                    let c = *b as char;
                    is_command_separator(c) || matches!(c, '-' | '/' | '=' | ',' | '|' | '&' | '>' | '<' | '(')
                });
            if ok {
                best = Some(best.map_or(at, |b| b.min(at)));
            }
            from = from + i + 1;
        }
    }
    let path_part = match best {
        Some(at) => &first[..at],
        None => first,
    };
    // Windows paths use `\`; Linux Path::file_name would keep the whole token.
    let name = path_part.rsplit(['\\', '/']).next().map(str::trim).filter(|n| !n.is_empty())?;
    if name.chars().any(is_command_separator) {
        None
    } else {
        Some(name.to_owned())
    }
}

/// Shortest `cmd` prefix that ends with a program extension at a separator boundary and resolves.
///
/// Shortest-first prevents `cmd.exe /c C:\Windows\System32\x.cmd` from matching as one "program"
/// under `%WINDIR%` (the longest `.cmd` prefix used to win and leak the script path).
fn shortest_resolvable_exe_prefix(cmd: &str) -> Option<String> {
    let lower = cmd.to_ascii_lowercase();
    let mut ends: Vec<usize> = Vec::new();
    for ext in RESOLVABLE_EXTS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(ext) {
            let start = from + i;
            let at = start + ext.len();
            let boundary = at == lower.len() || cmd[at..].chars().next().is_some_and(is_command_separator);
            if boundary {
                ends.push(at);
            }
            from = start + 1;
        }
    }
    ends.sort_unstable();
    ends.dedup();
    for &end in ends.iter() {
        let candidate = expand_windows_vars(trim_separators(&cmd[..end]));
        // Remainder after the prefix must be empty or a separator (never export it).
        let rem = &cmd[end..];
        if !rem.is_empty() && !rem.chars().next().is_some_and(is_command_separator) {
            continue;
        }
        if !unquoted_candidate_separators_ok(&candidate) {
            continue;
        }
        if resolves_as_program(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Unquoted candidates may keep whitespace only inside a real on-disk path (e.g. Program Files).
/// Any separator in a non-file candidate is treated as an argument boundary and rejected here.
fn unquoted_candidate_separators_ok(path: &str) -> bool {
    if !path.chars().any(is_command_separator) {
        return true;
    }
    // Spaced path is only legal when it names an existing local file (quoted paths bypass this).
    !looks_unc(path) && Path::new(path).is_file()
}

fn resolves_as_program(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    // Known system / NT paths first — never hit the filesystem for those.
    if is_known_system_binary(path) {
        return true;
    }
    // Never touch the filesystem for UNC shares (remote lookup risk).
    if looks_unc(path) {
        return false;
    }
    // A real on-disk path may contain spaces (`C:\Program Files\…\app.exe`).
    Path::new(path).is_file()
}

fn looks_unc(path: &str) -> bool {
    let lower = trim_separators(path).replace('/', "\\").to_ascii_lowercase();
    lower.starts_with(r"\\?\unc\") || (lower.starts_with(r"\\") && !lower.starts_with(r"\\?\"))
}

/// Paths under the Windows directory (or `\SystemRoot\` / `\??\`) with a program extension and
/// **no** separator characters. Multi-token / glued strings are never "known".
fn is_known_system_binary(path: &str) -> bool {
    if path.chars().any(is_command_separator) {
        return false;
    }
    let lower = path.to_ascii_lowercase().replace('/', "\\");
    if !RESOLVABLE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return false;
    }
    if lower.starts_with(r"\systemroot\") || lower.starts_with(r"\??\") {
        return true;
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned()).to_ascii_lowercase().replace('/', "\\");
    let root = root.trim_end_matches('\\');
    lower.starts_with(&format!("{root}\\")) || lower.starts_with(r"c:\windows\")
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
    if p == COMMAND_HIDDEN {
        return p;
    }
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
        assert_eq!(program_from_command(r#""C:\a b\c.exe""#), r"C:\a b\c.exe");
        assert_eq!(program_from_command(""), "");
        // Unquoted non-system path without a real file → file name of first token only.
        assert_eq!(program_from_command(r"C:\Tools\a.exe"), "a.exe");
    }

    #[test]
    fn unquoted_launcher_does_not_keep_later_exe_or_arg_markers() {
        let cmd = r"cmd /c echo ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert_eq!(program.to_ascii_lowercase(), "cmd");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));

        // Quoted path still keeps the full program path and drops args.
        let spaced = r#""C:\Program Files\Vendor\app.exe" --token UNIQUE_ARG_MARKER_99"#;
        let program = program_from_command(spaced);
        assert_eq!(program, r"C:\Program Files\Vendor\app.exe");
        assert!(!program.contains("UNIQUE_ARG_MARKER_99"));
    }

    #[test]
    fn path_prefixed_command_with_args_does_not_keep_later_exe_or_markers() {
        let cmd = r"C:\Tools\runner --label ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert_eq!(program, "runner");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));
    }

    #[test]
    fn positional_bare_token_before_extension_is_omitted() {
        let cmd = r"C:\Tools\runner CASE42 C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert_eq!(program, "runner");
        assert!(!program.contains("CASE42"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));
    }

    #[test]
    fn path_shaped_arguments_after_exe_are_stripped() {
        // Known system binary prefix resolves; arguments after it are dropped.
        std::env::set_var("SystemRoot", r"C:\Windows");
        assert_eq!(
            program_from_command(r#"C:\Windows\System32\rundll32.exe C:\Temp\MARKER_DLL\foo.dll,Entry"#),
            r"C:\Windows\System32\rundll32.exe"
        );
        // Non-system unquoted exe → file name only (never the path-shaped argument).
        let program = program_from_command(r"C:\Tools\prog.exe C:\some\file.txt");
        assert_eq!(program, "prog.exe");
        assert!(!program.contains("file.txt"));
        let program = program_from_command(r"C:\Tools\prog.exe /config:C:\x\y.json");
        assert_eq!(program, "prog.exe");
        let program = program_from_command(r"C:\Tools\runner.exe C:\Temp\CASE42.cmd");
        assert_eq!(program, "runner.exe");
        assert!(!program.contains("CASE42"));
    }

    #[test]
    fn system_launcher_arguments_are_never_kept() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        // Longest extension used to be `.cmd` under Windows-directory trust → leaked the secret path.
        let program = program_from_command(r"C:\Windows\System32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd");
        assert_eq!(program, r"C:\Windows\System32\cmd.exe");
        assert!(!program.contains("PRIVATE_MARKER"));
        assert!(!program.contains("backup.cmd"));
        assert!(!program.contains("/c"));

        let program = program_from_command(r"rundll32.exe x.dll,Entry SECRET_ARG");
        assert_eq!(program.to_ascii_lowercase(), "rundll32.exe");
        assert!(!program.contains("SECRET_ARG"));
        assert!(!program.contains("x.dll"));

        let program = program_from_command(r"powershell.exe -File C:\x.ps1 -Token abc");
        assert_eq!(program.to_ascii_lowercase(), "powershell.exe");
        assert!(!program.contains("Token"));
        assert!(!program.contains(r"C:\x.ps1"));
    }

    /// Live smoke shape: Microsoft logon task `cmd.exe /c <script>.cmd` under system32. Longest
    /// resolvable prefix used to accept the whole string because it starts under `%WINDIR%` and
    /// ends in `.cmd`. Shortest prefix must stop at `cmd.exe`.
    #[test]
    fn live_cmd_exe_slash_c_system32_script_exports_only_cmd() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let shapes = [
            r"C:\WINDOWS\system32\cmd.exe /c C:\WINDOWS\system32\PRIVATE_MARKER_logon.cmd",
            r"C:\Windows\System32\cmd.exe /c C:\Windows\System32\PRIVATE_MARKER_logon.cmd",
            r"C:\WINDOWS\system32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd",
            r"C:\Windows\System32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd",
        ];
        for cmd in shapes {
            let program = program_from_command(cmd);
            assert_eq!(program.to_ascii_lowercase(), r"c:\windows\system32\cmd.exe", "unexpected program from {cmd:?} → {program:?}");
            assert!(!program.contains("PRIVATE_MARKER"), "leaked from {cmd:?} → {program:?}");
            assert!(!program.to_ascii_lowercase().contains(".cmd"), "script leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("/c"), "args leaked from {cmd:?} → {program:?}");
        }
    }

    /// Regression seeds: any separator (tab, CR/LF, NBSP, ZWSP, ideographic space, …) between
    /// program and args — including after `clip_text` / `clean_registry_text` normalisation.
    #[test]
    fn separator_characters_never_glue_program_to_arguments() {
        const MARKER: &str = "PRIVATE_MARKER";
        let seps = ["\t", "\n", "\r", "\r\n", "\u{00A0}", "\u{2000}", "\u{2003}", "\u{200B}", "\u{3000}", "\u{202E}", " \t "];
        for sep in seps {
            let raw = format!(r"C:\Tools\agent.exe{sep}--token={MARKER}");
            for cmd in [&raw, &crate::safety::clip_text(&raw, 2000), &crate::safety::clean_registry_text(&raw)] {
                let program = program_from_command(cmd);
                assert!(!program.contains(MARKER), "leaked from {cmd:?} → {program:?}");
                assert!(!program.contains("--token"), "leaked from {cmd:?} → {program:?}");
                assert!(
                    program.eq_ignore_ascii_case("agent.exe") || program.to_ascii_lowercase().ends_with(r"\agent.exe"),
                    "unexpected program from {cmd:?} → {program:?}"
                );
            }
        }
        // Previously-joined form (separators already deleted upstream) must still not keep the marker.
        let glued = format!(r"C:\Tools\agent.exe--token={MARKER}");
        let program = program_from_command(&glued);
        assert!(!program.contains(MARKER), "{program}");
        assert_eq!(program.to_ascii_lowercase(), "agent.exe");
    }

    #[test]
    fn relative_backslash_arguments_never_leak() {
        let program = program_from_command(r"prog.exe sub\dir\file.cfg");
        assert_eq!(program, "prog.exe");
        assert!(!program.contains("sub\\"));
        assert!(!program.contains("file.cfg"));

        let program = program_from_command(r"tool sub\x");
        assert_eq!(program, "tool");
        assert!(!program.contains('\\'));

        // Relative helper.exe after DOMAIN\user must not keep DOMAIN\CASE42.
        let cmd = r"C:\Tools\runner DOMAIN\CASE42 scripts\helper.exe";
        let program = program_from_command(cmd);
        assert!(!program.contains("CASE42"), "{program}");
        assert!(!program.contains("DOMAIN"), "{program}");
        assert!(!program.to_ascii_lowercase().contains("helper.exe"), "{program}");
        assert_eq!(program, "runner");
    }

    #[test]
    fn path_shaped_argument_before_identified_exe_is_omitted() {
        let cmd = r"C:\Tools\runner C:\Temp\CASE42.cmd";
        let program = program_from_command(cmd);
        assert_eq!(program, "runner");
        assert!(!program.contains("CASE42"));

        let cmd = r"C:\Tools\runner DOMAIN\CASE42 C:\Temp\helper.exe";
        let program = program_from_command(cmd);
        assert_eq!(program, "runner");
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
    fn unmatched_quote_is_hidden() {
        assert_eq!(program_from_command(r#""C:\Tools\app.exe --secret=X"#), COMMAND_HIDDEN);
    }

    /// Whole command inside one pair of quotes (Run keys / tasks) must not export args.
    #[test]
    fn quoted_whole_command_never_keeps_arguments() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        const MARKER: &str = "PRIVATE_MARKER";
        // Fully quoted executable + args — must not keep the token.
        let program = program_from_command(&format!(r#""C:\Tools\agent.exe --token={MARKER}""#));
        assert!(!program.contains(MARKER), "{program}");
        assert!(!program.contains("--token"), "{program}");
        assert_eq!(program, COMMAND_HIDDEN);

        // Quoted path with spaces and no args — keep the path.
        let program = program_from_command(r#""C:\Program Files\Vendor\app.exe""#);
        assert_eq!(program, r"C:\Program Files\Vendor\app.exe");

        // Quoted system launcher with /c script — keep only cmd.exe.
        let program = program_from_command(r#""C:\Windows\System32\cmd.exe /c C:\Windows\System32\PRIVATE_MARKER_logon.cmd""#);
        assert_eq!(program, r"C:\Windows\System32\cmd.exe");
        assert!(!program.contains(MARKER));
        assert!(!program.contains("/c"));
        assert!(!program.to_ascii_lowercase().contains(".cmd"));

        let program = program_from_command(&format!(r#""C:\WINDOWS\system32\cmd.exe /c C:\Temp\{MARKER}\backup.cmd""#));
        assert_eq!(program.to_ascii_lowercase(), r"c:\windows\system32\cmd.exe");
        assert!(!program.contains(MARKER));

        // Non-resolving launcher with /c …\.cmd inside one quote pair → redact (never keep .cmd path).
        let program = program_from_command(&format!(r#""C:\Tools\runner /c C:\Temp\{MARKER}\backup.cmd""#));
        assert_eq!(program, COMMAND_HIDDEN);
        assert!(!program.contains(MARKER));

        let program = program_from_command(&format!(r#""C:\Tools\runner DOMAIN\{MARKER} scripts\helper.exe""#));
        assert_eq!(program, COMMAND_HIDDEN);
        assert!(!program.contains(MARKER));
    }

    #[test]
    fn existing_file_prefix_is_exported_without_args() {
        let dir = std::env::temp_dir().join(format!("procwell-autoruns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        std::fs::write(&exe, b"demo").unwrap();
        let cmd = format!("{} --secret=EXPORT_RAW_ARG_MARKER_ZZ9", exe.display());
        let program = program_from_command(&cmd);
        assert_eq!(Path::new(&program), exe.as_path());
        assert!(!program.contains("EXPORT_RAW_ARG_MARKER_ZZ9"));
        let _ = std::fs::remove_dir_all(&dir);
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
            format!(r#"C:\Tools\prog.exe C:\some\{MARKER}.txt"#),
            format!(r#"C:\Tools\prog.exe /config:C:\x\{MARKER}.json"#),
            format!(r#"C:\Tools\runner C:\Temp\{MARKER}.cmd"#),
            format!(r#"C:\Tools\runner DOMAIN\{MARKER} C:\Temp\helper.exe"#),
            format!(r#"C:\Tools\runner DOMAIN\{MARKER} scripts\helper.exe"#),
            format!(r#"prog.exe sub\dir\{MARKER}.cfg"#),
            format!(r#"tool sub\{MARKER}"#),
            format!(r#"C:\Windows\System32\rundll32.exe C:\Temp\{MARKER}\foo.dll,Entry"#),
            format!(r#"powershell.exe -File C:\Temp\{MARKER}.ps1"#),
            format!(r#"C:\Windows\System32\cmd.exe /c C:\Temp\{MARKER}\backup.cmd"#),
            format!(r#"C:\WINDOWS\system32\cmd.exe /c C:\WINDOWS\system32\{MARKER}_logon.cmd"#),
            format!(r#"C:\Windows\System32\cmd.exe /c C:\Windows\System32\{MARKER}_logon.cmd"#),
            format!(r#""C:\Tools\agent.exe --token={MARKER}""#),
            r#""C:\Tools\agent.exe --token=PRIVATE_MARKER""#.to_owned(),
            format!(r#""C:\Windows\System32\cmd.exe /c C:\Windows\System32\{MARKER}_logon.cmd""#),
            r#""C:\Program Files\Vendor\app.exe""#.to_owned(),
            format!(r#"rundll32.exe x.dll,Entry {MARKER}"#),
            format!(r#"powershell.exe -File C:\x.ps1 -Token {MARKER}"#),
            format!(r#"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -File C:\Temp\{MARKER}.ps1"#),
            format!("C:\\Tools\\agent.exe\t--token={MARKER}"),
            format!("C:\\Tools\\agent.exe\u{00A0}--token={MARKER}"),
            format!("C:\\Tools\\agent.exe\u{200B}--token={MARKER}"),
            format!("C:\\Tools\\agent.exe\u{3000}--token={MARKER}"),
            crate::safety::clip_text(&format!("C:\\Tools\\agent.exe\t--token={MARKER}"), 2000),
            crate::safety::clean_registry_text(&format!("C:\\Tools\\agent.exe\t--token={MARKER}")),
            format!(r#"C:\Tools\agent.exe--token={MARKER}"#),
        ];
        std::env::set_var("SystemRoot", r"C:\Windows");
        for cmd in &dirty {
            let program = program_from_command(cmd);
            assert!(!program.contains(MARKER), "program_from_command leaked marker from {cmd:?} → {program:?}");
            assert!(!program.contains(r"sub\"), "relative arg leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("/c "), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("-File"), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("-Token"), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("--token"), "token arg leaked from {cmd:?} → {program:?}");

            let line = crate::know_ingest::format_task_index_line(r"\Test\Export", cmd, true, Some("Runs from a Temp folder"));
            assert!(!line.contains(MARKER), "Know my PC task line leaked marker: {line}");

            if let Some(agent_line) = crate::agent_tools::format_flagged_task_line(r"\Test\Export", "Runs from a Temp folder", cmd, true) {
                assert!(!agent_line.contains(MARKER), "agent prompt line leaked marker: {agent_line}");
            }

            let startup_program = program_from_command(cmd);
            assert!(!startup_program.contains(MARKER));
        }

        let csv = format!(
            "\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Test\\Marker\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"C:\\Tools\\app.exe sub\\\\dir\\\\{MARKER}.cfg\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n\
\"PC\",\"\\Test\\Tab\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"C:\\Tools\\agent.exe\t--token={MARKER}\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n"
        );
        let tasks = crate::manage::parse_schtasks_csv(&csv);
        assert!(tasks.len() >= 2, "expected parsed tasks");
        for t in &tasks {
            assert!(!t.action.contains(MARKER), "Task.action still holds raw args: {}", t.action);
            assert!(!t.action.contains(r"sub\"), "relative arg leaked: {}", t.action);
            assert!(!t.action.contains("--token"), "token leaked: {}", t.action);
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
