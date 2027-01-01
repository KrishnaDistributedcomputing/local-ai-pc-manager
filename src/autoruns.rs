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

/// Shown when a command cannot be reduced to a resolved executable path.
pub const UNRESOLVED_PROGRAM: &str = "<unresolved program>";

/// Exists-on-disk / bare-name lookup used when exporting a program path.
///
/// Production uses [`FsProgramResolver`]. Tests inject a mock so Linux CI can prove resolve-or-redact
/// without a Windows filesystem.
pub trait ProgramResolver {
    /// True when `path` names an existing local file (after env-var expansion).
    fn file_exists(&self, path: &str) -> bool;
    /// Resolve a bare program name (`cmd.exe`) via PATH / App Paths. Never used for paths with `\`.
    fn resolve_bare_name(&self, name: &str) -> Option<String>;
}

/// Production resolver: `Path::is_file`, plus PATH (and on Windows, App Paths) for bare names.
#[derive(Debug, Default, Clone, Copy)]
pub struct FsProgramResolver;

impl ProgramResolver for FsProgramResolver {
    fn file_exists(&self, path: &str) -> bool {
        if path.is_empty() || looks_unc(path) {
            return false;
        }
        Path::new(path).is_file()
    }

    fn resolve_bare_name(&self, name: &str) -> Option<String> {
        resolve_bare_name_on_path(name)
    }
}

/// Test / fuzz mock: only paths and bare names registered with the mock resolve.
#[cfg(test)]
#[derive(Debug, Default, Clone)]
pub struct MockProgramResolver {
    files: std::collections::HashSet<String>,
    bare: std::collections::HashMap<String, String>,
}

#[cfg(test)]
impl MockProgramResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_files(mut self, paths: &[&str]) -> Self {
        for p in paths {
            self.files.insert(normalize_path_key(p));
        }
        self
    }

    pub fn with_bare(mut self, names: &[(&str, &str)]) -> Self {
        for (name, resolved) in names {
            self.bare.insert(name.to_ascii_lowercase(), (*resolved).to_owned());
        }
        self
    }
}

#[cfg(test)]
impl ProgramResolver for MockProgramResolver {
    fn file_exists(&self, path: &str) -> bool {
        self.files.contains(&normalize_path_key(path))
    }

    fn resolve_bare_name(&self, name: &str) -> Option<String> {
        self.bare.get(&name.to_ascii_lowercase()).cloned()
    }
}

#[cfg(test)]
fn normalize_path_key(path: &str) -> String {
    expand_windows_vars(path).replace('/', "\\").to_ascii_lowercase()
}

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

/// Extensions recognised when scanning a command for a program-path candidate.
const PROGRAM_EXTS: &[&str] = &[".exe", ".com", ".bat", ".cmd", ".lnk", ".sys"];

/// Program path from a Run-key command or a task action, without arguments.
///
/// Fail-closed and structural — not shape heuristics:
/// 1. Pull candidate prefixes (quoted interior / shortest extension-ending prefixes / first token).
/// 2. Export a candidate **in full** only when [`ProgramResolver`] says it exists as a local file
///    (or, for a bare name with no `\`, when PATH / App Paths resolves it).
/// 3. Otherwise export [`UNRESOLVED_PROGRAM`], optionally plus a safe final file name
///    (no whitespace, no `=`, at most one `.ext`). Never export raw unresolved text.
///
/// Separators are every Unicode whitespace / control / bidi / zero-width space
/// ([`is_command_separator`]). Normalisation never deletes them (see `clip_text` /
/// `clean_registry_text`); it maps them to ASCII spaces so boundaries survive.
pub fn program_from_command(cmd: &str) -> String {
    program_from_command_with(cmd, &FsProgramResolver)
}

/// Same as [`program_from_command`], with an injectable resolver (tests / fuzz).
pub fn program_from_command_with(cmd: &str, resolver: &dyn ProgramResolver) -> String {
    let cmd = trim_separators(cmd);
    if cmd.is_empty() {
        return String::new();
    }

    let candidates = program_candidates(cmd);
    for cand in &candidates {
        if let Some(resolved) = try_resolve(cand, resolver) {
            return resolved;
        }
    }

    let hint = candidates.first().map(String::as_str).unwrap_or(cmd);
    redact_unresolved(hint)
}

fn program_candidates(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |s: String| {
        let t = trim_separators(&s).to_owned();
        if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&t)) {
            out.push(t);
        }
    };

    if let Some(rest) = cmd.strip_prefix('"') {
        match rest.split_once('"') {
            Some((interior, _)) => {
                let interior = trim_separators(interior);
                if interior.is_empty() {
                    return out;
                }
                // Shortest extension prefixes first (so `agent.exe --token` does not stay whole).
                for prefix in extension_prefixes(interior) {
                    push(normalize_nt_path(&expand_windows_vars(&prefix)));
                }
                push(normalize_nt_path(&expand_windows_vars(interior)));
            }
            None => {
                // Unmatched quote — still try prefixes of the remainder; never export raw.
                let interior = trim_separators(rest);
                for prefix in extension_prefixes(interior) {
                    push(normalize_nt_path(&expand_windows_vars(&prefix)));
                }
                push(normalize_nt_path(&expand_windows_vars(interior)));
            }
        }
        return out;
    }

    for prefix in extension_prefixes(cmd) {
        push(normalize_nt_path(&expand_windows_vars(&prefix)));
    }
    if let Some(first) = first_separator_token(cmd) {
        let token = clip_glued_args(first);
        push(normalize_nt_path(&expand_windows_vars(token)));
    }
    out
}

/// Prefixes of `s` that end at a program extension on a separator / end / glued-arg boundary.
/// Shortest first — avoids swallowing a later `.cmd` script path into the program.
fn extension_prefixes(s: &str) -> Vec<String> {
    let lower = s.to_ascii_lowercase();
    let mut ends: Vec<usize> = Vec::new();
    for ext in PROGRAM_EXTS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(ext) {
            let start = from + i;
            let at = start + ext.len();
            let boundary = at == lower.len()
                || s[at..].chars().next().is_some_and(|c| is_command_separator(c) || looks_like_glued_arg_start(&s[at..]));
            if boundary {
                ends.push(at);
            }
            from = start + 1;
        }
    }
    ends.sort_unstable();
    ends.dedup();
    ends.into_iter()
        .filter(|&end| {
            let rem = &s[end..];
            rem.is_empty() || rem.chars().next().is_some_and(is_command_separator) || looks_like_glued_arg_start(rem)
        })
        .map(|end| trim_separators(&s[..end]).to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

fn looks_like_glued_arg_start(rem: &str) -> bool {
    rem.chars().next().is_some_and(|c| matches!(c, '-' | '/' | '=' | ',' | '|' | '&' | '>' | '<' | '('))
}

fn clip_glued_args(token: &str) -> &str {
    let lower = token.to_ascii_lowercase();
    let mut best: Option<usize> = None;
    for ext in PROGRAM_EXTS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(ext) {
            let at = from + i + ext.len();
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
    match best {
        Some(at) => &token[..at],
        None => token,
    }
}

fn try_resolve(candidate: &str, resolver: &dyn ProgramResolver) -> Option<String> {
    let path = normalize_nt_path(&expand_windows_vars(candidate));
    if path.is_empty() || looks_unc(&path) {
        return None;
    }
    let is_bare = !path.contains('\\') && !path.contains('/');
    if is_bare {
        if resolver.file_exists(&path) {
            return Some(path);
        }
        if let Some(p) = resolver.resolve_bare_name(&path) {
            return Some(p);
        }
        // PATHEXT-style: `cmd` → `cmd.exe` via bare-name lookup only (never for paths with `\`).
        let lower = path.to_ascii_lowercase();
        if !PROGRAM_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            for ext in PROGRAM_EXTS {
                let with_ext = format!("{path}{ext}");
                if let Some(p) = resolver.resolve_bare_name(&with_ext) {
                    return Some(p);
                }
            }
        }
        return None;
    }
    if resolver.file_exists(&path) {
        Some(path)
    } else {
        None
    }
}

fn redact_unresolved(hint: &str) -> String {
    // Never take a basename from a multi-token hint (that would export a later path-shaped arg).
    let leaf = if hint.chars().any(is_command_separator) {
        first_separator_token(hint).map(clip_glued_args).and_then(safe_final_file_name)
    } else {
        safe_final_file_name(hint)
    };
    match leaf {
        Some(name) => format!("{UNRESOLVED_PROGRAM} {name}"),
        None => UNRESOLVED_PROGRAM.to_owned(),
    }
}

/// Final path component only when it is a simple name: no whitespace/`=`, at most one `.ext`.
fn safe_final_file_name(hint: &str) -> Option<String> {
    if hint.chars().any(is_command_separator) {
        return None;
    }
    let normalized = hint.replace('/', "\\");
    let name = normalized.rsplit('\\').next()?.trim();
    let name = clip_glued_args(name);
    if name.is_empty() {
        return None;
    }
    if name.chars().any(|c| is_command_separator(c) || c == '=') {
        return None;
    }
    if name.chars().filter(|&c| c == '.').count() > 1 {
        return None;
    }
    // Prefer names that look like a program (have an extension); bare `runner` stays hidden.
    if !PROGRAM_EXTS.iter().any(|ext| name.to_ascii_lowercase().ends_with(ext)) {
        return None;
    }
    Some(name.to_owned())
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

fn looks_unc(path: &str) -> bool {
    let lower = trim_separators(path).replace('/', "\\").to_ascii_lowercase();
    lower.starts_with(r"\\?\unc\") || (lower.starts_with(r"\\") && !lower.starts_with(r"\\?\"))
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

/// Expand `\SystemRoot\` / `\??\` so the resolver can see a real path.
fn normalize_nt_path(p: &str) -> String {
    let lower = p.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix(r"\systemroot\") {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        // Keep the original casing of the suffix.
        let suffix = &p[p.len() - rest.len()..];
        return format!(r"{root}\{suffix}");
    }
    if lower.starts_with(r"\??\") && p.len() >= 4 {
        return p[4..].to_owned();
    }
    p.to_owned()
}

fn resolve_bare_name_on_path(name: &str) -> Option<String> {
    if name.is_empty() || name.contains(['\\', '/']) || name.chars().any(is_command_separator) {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    let lower = name.to_ascii_lowercase();
    let has_ext = PROGRAM_EXTS.iter().any(|ext| lower.ends_with(ext));
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(path_buf_display(&candidate));
        }
        if !has_ext {
            for ext in PROGRAM_EXTS {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(path_buf_display(&candidate));
                }
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(p) = resolve_bare_name_app_paths(name) {
            return Some(p);
        }
        if !has_ext {
            for ext in PROGRAM_EXTS {
                if let Some(p) = resolve_bare_name_app_paths(&format!("{name}{ext}")) {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn path_buf_display(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(windows)]
fn resolve_bare_name_app_paths(name: &str) -> Option<String> {
    let key_path = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{name}");
    let value = crate::winreg::read_string(crate::winreg::Root::Hklm, &key_path, "")?;
    let value = trim_separators(value.trim_matches('"'));
    let expanded = normalize_nt_path(&expand_windows_vars(value));
    Path::new(&expanded).is_file().then_some(expanded)
}

/// The executable a service runs, from its ImagePath (which may be quoted and have arguments).
pub fn service_program(image_path: &str) -> String {
    service_program_with(image_path, &FsProgramResolver)
}

/// Same as [`service_program`] with an injectable resolver.
pub fn service_program_with(image_path: &str, resolver: &dyn ProgramResolver) -> String {
    let p = program_from_command_with(image_path, resolver);
    if p.starts_with(UNRESOLVED_PROGRAM) {
        return p;
    }
    // Bare names that resolved via PATH stay as returned; unresolved bare ImagePath names that
    // somehow passed through as a plain name get the historic System32 default only when that file
    // exists under the resolver.
    if !p.contains('\\') && !p.contains('/') && !p.is_empty() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let under = format!(r"{root}\System32\{p}");
        if resolver.file_exists(&under) {
            return under;
        }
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
    task_command_with(xml, &FsProgramResolver)
}

/// Same as [`task_command`] with an injectable resolver.
pub fn task_command_with(xml: &str, resolver: &dyn ProgramResolver) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let cmd = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Command")?.text()?.trim().to_owned();
    Some(program_from_command_with(&cmd, resolver))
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

    fn empty_resolver() -> MockProgramResolver {
        MockProgramResolver::new()
    }

    /// Files that unit tests treat as present at scan time (Linux cannot see real Windows paths).
    fn system_resolver() -> MockProgramResolver {
        MockProgramResolver::new()
            .with_files(&[
                r"C:\Program Files\App\app.exe",
                r"C:\a b\c.exe",
                r"C:\Program Files\Vendor\app.exe",
                r"C:\Windows\System32\rundll32.exe",
                r"C:\Windows\System32\cmd.exe",
                r"C:\WINDOWS\system32\cmd.exe",
                r"C:\Windows\system32\svchost.exe",
                r"C:\Windows\System32\drivers\x.sys",
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
                r"C:\Program Files\S\svc.exe",
                r"C:\Program Files\X\x.exe",
                r"C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk",
                r"C:\Startup\app.lnk",
                r"C:\Tools\agent.exe",
            ])
            .with_bare(&[
                ("rundll32.exe", r"C:\Windows\System32\rundll32.exe"),
                ("powershell.exe", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
                ("cmd.exe", r"C:\Windows\System32\cmd.exe"),
                ("prog.exe", r"C:\Tools\prog.exe"),
            ])
            .with_files(&[r"C:\Tools\prog.exe"])
    }

    fn assert_no_marker(program: &str, cmd: &str) {
        assert!(!program.contains("PRIVATE_MARKER"), "leaked from {cmd:?} → {program:?}");
        assert!(!program.contains("EXPORT_RAW_ARG_MARKER_ZZ9"), "leaked from {cmd:?} → {program:?}");
        assert!(!program.contains("--token"), "token leaked from {cmd:?} → {program:?}");
    }

    fn is_unresolved(program: &str) -> bool {
        program == UNRESOLVED_PROGRAM || program.starts_with(&format!("{UNRESOLVED_PROGRAM} "))
    }

    #[test]
    fn program_is_taken_without_arguments() {
        let r = system_resolver();
        assert_eq!(program_from_command_with(r#""C:\Program Files\App\app.exe" --start -x"#, &r), r"C:\Program Files\App\app.exe");
        assert_eq!(program_from_command_with(r#""C:\a b\c.exe""#, &r), r"C:\a b\c.exe");
        assert_eq!(program_from_command_with("", &r), "");
        // Unresolved path → placeholder + safe final name (never the raw path).
        assert_eq!(program_from_command_with(r"C:\Tools\a.exe", &empty_resolver()), format!("{UNRESOLVED_PROGRAM} a.exe"));
    }

    #[test]
    fn unquoted_launcher_does_not_keep_later_exe_or_arg_markers() {
        let r = system_resolver();
        let cmd = r"cmd /c echo ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command_with(cmd, &r);
        assert_eq!(program.to_ascii_lowercase(), r"c:\windows\system32\cmd.exe");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.to_ascii_lowercase().contains("helper.exe"));

        let spaced = r#""C:\Program Files\Vendor\app.exe" --token UNIQUE_ARG_MARKER_99"#;
        let program = program_from_command_with(spaced, &r);
        assert_eq!(program, r"C:\Program Files\Vendor\app.exe");
        assert!(!program.contains("UNIQUE_ARG_MARKER_99"));
    }

    #[test]
    fn path_prefixed_command_with_args_does_not_keep_later_exe_or_markers() {
        let cmd = r"C:\Tools\runner --label ARG_MARKER C:\Temp\helper.exe";
        let program = program_from_command_with(cmd, &empty_resolver());
        assert!(is_unresolved(&program), "{program}");
        assert!(!program.contains("ARG_MARKER"));
        assert!(!program.contains("PRIVATE_MARKER"));
        // Bare `runner` has no program extension → placeholder only.
        assert_eq!(program, UNRESOLVED_PROGRAM);
    }

    #[test]
    fn positional_bare_token_before_extension_is_omitted() {
        let cmd = r"C:\Tools\runner CASE42 C:\Temp\helper.exe";
        let program = program_from_command_with(cmd, &empty_resolver());
        assert!(!program.contains("CASE42"));
        assert!(!program.contains("PRIVATE_MARKER"));
        // Shortest extension candidate is helper.exe path — unresolved → safe basename only.
        assert!(is_unresolved(&program), "{program}");
        assert!(!program.contains("CASE42"));
    }

    #[test]
    fn path_shaped_arguments_after_exe_are_stripped() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let r = system_resolver();
        assert_eq!(
            program_from_command_with(r#"C:\Windows\System32\rundll32.exe C:\Temp\MARKER_DLL\foo.dll,Entry"#, &r),
            r"C:\Windows\System32\rundll32.exe"
        );
        let program = program_from_command_with(r"C:\Tools\prog.exe C:\some\file.txt", &r);
        assert_eq!(program, r"C:\Tools\prog.exe");
        assert!(!program.contains("file.txt"));
        let program = program_from_command_with(r"C:\Tools\prog.exe /config:C:\x\y.json", &r);
        assert_eq!(program, r"C:\Tools\prog.exe");
        let program = program_from_command_with(r"C:\Tools\runner.exe C:\Temp\CASE42.cmd", &empty_resolver());
        assert_eq!(program, format!("{UNRESOLVED_PROGRAM} runner.exe"));
        assert!(!program.contains("CASE42"));
    }

    #[test]
    fn system_launcher_arguments_are_never_kept() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let r = system_resolver();
        let program = program_from_command_with(r"C:\Windows\System32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd", &r);
        assert_eq!(program, r"C:\Windows\System32\cmd.exe");
        assert!(!program.contains("PRIVATE_MARKER"));
        assert!(!program.contains("backup.cmd"));
        assert!(!program.contains("/c"));

        let program = program_from_command_with(r"rundll32.exe x.dll,Entry SECRET_ARG", &r);
        assert_eq!(program, r"C:\Windows\System32\rundll32.exe");
        assert!(!program.contains("SECRET_ARG"));
        assert!(!program.contains("x.dll"));

        let program = program_from_command_with(r"powershell.exe -File C:\x.ps1 -Token abc", &r);
        assert_eq!(program, r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        assert!(!program.contains("Token"));
        assert!(!program.contains(r"C:\x.ps1"));
    }

    /// Live smoke shape: Microsoft logon task `cmd.exe /c <script>.cmd` under system32.
    #[test]
    fn live_cmd_exe_slash_c_system32_script_exports_only_cmd() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let r = system_resolver();
        let shapes = [
            r"C:\WINDOWS\system32\cmd.exe /c C:\WINDOWS\system32\PRIVATE_MARKER_logon.cmd",
            r"C:\Windows\System32\cmd.exe /c C:\Windows\System32\PRIVATE_MARKER_logon.cmd",
            r"C:\WINDOWS\system32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd",
            r"C:\Windows\System32\cmd.exe /c C:\Temp\PRIVATE_MARKER\backup.cmd",
        ];
        for cmd in shapes {
            let program = program_from_command_with(cmd, &r);
            assert_eq!(program.to_ascii_lowercase(), r"c:\windows\system32\cmd.exe", "unexpected program from {cmd:?} → {program:?}");
            assert!(!program.contains("PRIVATE_MARKER"), "leaked from {cmd:?} → {program:?}");
            assert!(!program.to_ascii_lowercase().contains(".cmd"), "script leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("/c"), "args leaked from {cmd:?} → {program:?}");
        }
    }

    /// Round 10 ChatGPT BLOCK seed: quoted positional args ending in `.exe` must not keep the
    /// whole string — resolve-or-redact only.
    #[test]
    fn quoted_positional_args_ending_in_exe_never_export_raw() {
        const MARKER: &str = "PRIVATE_MARKER";
        let cmd = format!(r#""C:\Tools\runner token={MARKER} C:\Temp\helper.exe""#);
        let program = program_from_command_with(&cmd, &empty_resolver());
        assert_no_marker(&program, &cmd);
        assert_eq!(program, UNRESOLVED_PROGRAM);
    }

    #[test]
    fn separator_characters_never_glue_program_to_arguments() {
        const MARKER: &str = "PRIVATE_MARKER";
        let r = system_resolver();
        let seps = ["\t", "\n", "\r", "\r\n", "\u{00A0}", "\u{2000}", "\u{2003}", "\u{200B}", "\u{3000}", "\u{202E}", " \t "];
        for sep in seps {
            let raw = format!(r"C:\Tools\agent.exe{sep}--token={MARKER}");
            for cmd in [&raw, &crate::safety::clip_text(&raw, 2000), &crate::safety::clean_registry_text(&raw)] {
                let program = program_from_command_with(cmd, &r);
                assert!(!program.contains(MARKER), "leaked from {cmd:?} → {program:?}");
                assert!(!program.contains("--token"), "leaked from {cmd:?} → {program:?}");
                assert_eq!(program, r"C:\Tools\agent.exe", "unexpected program from {cmd:?} → {program:?}");
            }
        }
        let glued = format!(r"C:\Tools\agent.exe--token={MARKER}");
        let program = program_from_command_with(&glued, &r);
        assert!(!program.contains(MARKER), "{program}");
        assert_eq!(program, r"C:\Tools\agent.exe");
    }

    #[test]
    fn relative_backslash_arguments_never_leak() {
        let r = system_resolver();
        let program = program_from_command_with(r"prog.exe sub\dir\file.cfg", &r);
        assert_eq!(program, r"C:\Tools\prog.exe");
        assert!(!program.contains("sub\\"));
        assert!(!program.contains("file.cfg"));

        let program = program_from_command_with(r"tool sub\x", &empty_resolver());
        assert_eq!(program, UNRESOLVED_PROGRAM);
        assert!(!program.contains('\\'));

        let cmd = r"C:\Tools\runner DOMAIN\CASE42 scripts\helper.exe";
        let program = program_from_command_with(cmd, &empty_resolver());
        assert!(!program.contains("CASE42"), "{program}");
        assert!(!program.contains("DOMAIN"), "{program}");
        assert!(is_unresolved(&program), "{program}");
    }

    #[test]
    fn path_shaped_argument_before_identified_exe_is_omitted() {
        let cmd = r"C:\Tools\runner C:\Temp\CASE42.cmd";
        let program = program_from_command_with(cmd, &empty_resolver());
        assert!(!program.contains("CASE42"));
        assert!(is_unresolved(&program), "{program}");

        let cmd = r"C:\Tools\runner DOMAIN\CASE42 C:\Temp\helper.exe";
        let program = program_from_command_with(cmd, &empty_resolver());
        assert!(!program.contains("CASE42"));
        assert!(is_unresolved(&program), "{program}");
    }

    #[test]
    fn shortcut_command_with_arguments_keeps_only_lnk_path() {
        let r = system_resolver();
        let cmd = r#""C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk" /arg:LNK_ARG_MARKER"#;
        let program = program_from_command_with(cmd, &r);
        assert!(program.to_ascii_lowercase().ends_with("helper.lnk"), "{program}");
        assert!(!program.contains("LNK_ARG_MARKER"));
        assert!(!program.contains("/arg"));
    }

    #[test]
    fn unmatched_quote_is_hidden() {
        let program = program_from_command_with(r#""C:\Tools\app.exe --secret=X"#, &empty_resolver());
        assert!(is_unresolved(&program), "{program}");
        assert!(!program.contains("secret"));
    }

    #[test]
    fn quoted_whole_command_never_keeps_arguments() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        const MARKER: &str = "PRIVATE_MARKER";
        let r = system_resolver();

        let program = program_from_command_with(&format!(r#""C:\Tools\agent.exe --token={MARKER}""#), &r);
        assert!(!program.contains(MARKER), "{program}");
        assert!(!program.contains("--token"), "{program}");
        assert_eq!(program, r"C:\Tools\agent.exe");

        let program = program_from_command_with(r#""C:\Program Files\Vendor\app.exe""#, &r);
        assert_eq!(program, r"C:\Program Files\Vendor\app.exe");

        let program = program_from_command_with(r#""C:\Windows\System32\cmd.exe /c C:\Windows\System32\PRIVATE_MARKER_logon.cmd""#, &r);
        assert_eq!(program, r"C:\Windows\System32\cmd.exe");
        assert!(!program.contains(MARKER));
        assert!(!program.contains("/c"));
        assert!(!program.to_ascii_lowercase().contains(".cmd"));

        let program = program_from_command_with(&format!(r#""C:\WINDOWS\system32\cmd.exe /c C:\Temp\{MARKER}\backup.cmd""#), &r);
        assert_eq!(program.to_ascii_lowercase(), r"c:\windows\system32\cmd.exe");
        assert!(!program.contains(MARKER));

        let program = program_from_command_with(&format!(r#""C:\Tools\runner /c C:\Temp\{MARKER}\backup.cmd""#), &empty_resolver());
        assert!(is_unresolved(&program), "{program}");
        assert!(!program.contains(MARKER));

        let program = program_from_command_with(&format!(r#""C:\Tools\runner DOMAIN\{MARKER} scripts\helper.exe""#), &empty_resolver());
        assert!(is_unresolved(&program), "{program}");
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

    #[test]
    fn marker_in_resolved_path_may_appear_only_when_resolver_confirms_file() {
        const MARKER: &str = "PRIVATE_MARKER";
        // Marker in arguments — empty resolver must not export it.
        let denied = program_from_command_with(&format!(r#""C:\Tools\app.exe" --token={MARKER}"#), &empty_resolver());
        assert!(!denied.contains(MARKER), "{denied}");
        assert!(is_unresolved(&denied), "{denied}");

        // Full path containing the marker is exported only when the resolver confirms that file.
        let path = format!(r"C:\Tools\{MARKER}_app.exe");
        let cmd = format!(r#""{path}" --other=1"#);
        let denied_path = program_from_command_with(&cmd, &empty_resolver());
        assert!(is_unresolved(&denied_path), "{denied_path}");
        assert!(!denied_path.contains(r"C:\Tools\"), "{denied_path}");

        let allowed = MockProgramResolver::new().with_files(&[&path]);
        let exported = program_from_command_with(&cmd, &allowed);
        assert_eq!(exported, path);
        assert!(exported.contains(MARKER));
    }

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
            r#""C:\Tools\runner token=PRIVATE_MARKER C:\Temp\helper.exe""#.to_owned(),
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
        // Empty resolver: fail-closed — markers must never appear (Fs on Linux also finds nothing).
        let empty = empty_resolver();
        for cmd in &dirty {
            let program = program_from_command_with(cmd, &empty);
            assert!(!program.contains(MARKER), "program_from_command leaked marker from {cmd:?} → {program:?}");
            assert!(!program.contains("PRIVATE_MARKER"), "PRIVATE leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("/c "), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("-File"), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("-Token"), "launcher args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("--token"), "token arg leaked from {cmd:?} → {program:?}");

            let line = crate::know_ingest::format_task_index_line(r"\Test\Export", cmd, true, Some("Runs from a Temp folder"));
            assert!(!line.contains(MARKER), "Know my PC task line leaked marker: {line}");
            assert!(!line.contains("PRIVATE_MARKER"), "Know my PC PRIVATE leaked: {line}");

            if let Some(agent_line) = crate::agent_tools::format_flagged_task_line(r"\Test\Export", "Runs from a Temp folder", cmd, true) {
                assert!(!agent_line.contains(MARKER), "agent prompt line leaked marker: {agent_line}");
                assert!(!agent_line.contains("PRIVATE_MARKER"), "agent PRIVATE leaked: {agent_line}");
            }
        }

        let csv = format!(
            "\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Test\\Marker\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"C:\\Tools\\app.exe sub\\\\dir\\\\{MARKER}.cfg\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n\
\"PC\",\"\\Test\\Tab\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"C:\\Tools\\agent.exe\t--token={MARKER}\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n\
\"PC\",\"\\Test\\QuotedPos\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"\"\"C:\\Tools\\runner token=PRIVATE_MARKER C:\\Temp\\helper.exe\"\"\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n"
        );
        let tasks = crate::manage::parse_schtasks_csv(&csv);
        assert!(tasks.len() >= 2, "expected parsed tasks");
        for t in &tasks {
            assert!(!t.action.contains(MARKER), "Task.action still holds raw args: {}", t.action);
            assert!(!t.action.contains("PRIVATE_MARKER"), "Task.action PRIVATE leaked: {}", t.action);
            assert!(!t.action.contains("--token"), "token leaked: {}", t.action);
        }
    }

    #[test]
    fn service_paths_are_normalised() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let r = system_resolver();
        assert_eq!(service_program_with(r"\SystemRoot\System32\drivers\x.sys", &r), r"C:\Windows\System32\drivers\x.sys");
        assert_eq!(service_program_with(r#""C:\Program Files\S\svc.exe" -k netsvcs"#, &r), r"C:\Program Files\S\svc.exe");
        assert_eq!(service_program_with(r"C:\Windows\system32\svchost.exe -k netsvcs -p", &r), r"C:\Windows\system32\svchost.exe");
    }

    const TASK: &str = r#"<?xml version="1.0"?>
<Task xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
  <Settings><Enabled>false</Enabled></Settings>
  <Actions><Exec><Command>"C:\Program Files\X\x.exe"</Command><Arguments>--token secret</Arguments></Exec></Actions>
</Task>"#;

    #[test]
    fn task_xml_trigger_command_and_enabled() {
        let r = system_resolver();
        assert_eq!(task_trigger_kind(TASK), Some(Kind::LogonTask));
        assert_eq!(task_command_with(TASK, &r).as_deref(), Some(r"C:\Program Files\X\x.exe"));
        assert!(!task_enabled(TASK));
        let boot = TASK.replace("LogonTrigger", "BootTrigger");
        assert_eq!(task_trigger_kind(&boot), Some(Kind::BootTask));
        let time = TASK.replace("LogonTrigger", "TimeTrigger");
        assert_eq!(task_trigger_kind(&time), None);
        assert_eq!(task_trigger_kind("not xml"), None);
    }
}
