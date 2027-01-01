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
use crate::safety::{has_path_tricks, is_command_separator};

#[cfg(not(windows))]
use crate::autoruns_demo as imp;
#[cfg(windows)]
use crate::autoruns_win as imp;

pub use imp::collect;

/// Shown when a command cannot be reduced to a resolved executable path.
pub const UNRESOLVED_PROGRAM: &str = "<unresolved program>";
/// Shown when a candidate program path was identified but the file is not present.
pub const MISSING_PROGRAM: &str = "<missing program>";
/// Label for scheduled-task COM handlers (not a command line).
pub const COM_PROGRAM: &str = "COM";

/// A program path that has already been through resolve-or-redact.
///
/// The `value` field is private so other modules cannot wrap a raw ImagePath / command string.
/// Construct only via [`SanitizedProgram::from_command`], [`SanitizedProgram::from_service_image_path`],
/// or [`SanitizedProgram::from_existing_file`] (collector-confirmed paths).
#[derive(Clone, Debug, PartialEq, Eq, Default, Hash)]
pub struct SanitizedProgram {
    value: String,
}

impl SanitizedProgram {
    /// Run-key / task / startup command → resolve-or-redact.
    pub fn from_command(cmd: &str) -> Self {
        program_from_command(cmd)
    }

    /// Same as [`Self::from_command`] with an injectable resolver (tests / fuzz).
    pub fn from_command_with(cmd: &str, resolver: &dyn ProgramResolver) -> Self {
        program_from_command_with(cmd, resolver)
    }

    /// Service ImagePath / WMI PathName → resolve-or-redact (same sanitizer).
    pub fn from_service_image_path(image_path: &str) -> Self {
        service_program(image_path)
    }

    /// Same as [`Self::from_service_image_path`] with an injectable resolver.
    pub fn from_service_image_path_with(image_path: &str, resolver: &dyn ProgramResolver) -> Self {
        service_program_with(image_path, resolver)
    }

    /// Path the collector already confirmed exists as a local file (e.g. Startup-folder `.lnk`).
    pub fn from_existing_file(path: impl Into<String>) -> Self {
        Self { value: path.into() }
    }

    /// Scheduled-task COM handler — not a command; never run through the resolver.
    pub fn com_handler() -> Self {
        Self { value: COM_PROGRAM.to_owned() }
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }

    pub fn into_string(self) -> String {
        self.value
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn to_ascii_lowercase(&self) -> String {
        self.value.to_ascii_lowercase()
    }

    fn from_value(value: String) -> Self {
        Self { value }
    }
}

impl std::fmt::Display for SanitizedProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.value)
    }
}

impl std::ops::Deref for SanitizedProgram {
    type Target = str;
    fn deref(&self) -> &str {
        &self.value
    }
}

impl AsRef<str> for SanitizedProgram {
    fn as_ref(&self) -> &str {
        &self.value
    }
}

impl PartialEq<str> for SanitizedProgram {
    fn eq(&self, other: &str) -> bool {
        self.value == other
    }
}

impl PartialEq<&str> for SanitizedProgram {
    fn eq(&self, other: &&str) -> bool {
        self.value == *other
    }
}

impl From<SanitizedProgram> for String {
    fn from(p: SanitizedProgram) -> String {
        p.value
    }
}

/// Exists-on-disk / bare-name lookup used when exporting a program path.
///
/// Production uses [`FsProgramResolver`]. Tests inject a mock so Linux CI can prove resolve-or-redact
/// without a Windows filesystem.
pub trait ProgramResolver {
    /// True when `path` names an existing local file (after env-var expansion).
    fn file_exists(&self, path: &str) -> bool;
    /// Canonical / normalized path when the file exists (access-denied still counts).
    /// [`SanitizedProgram`] is built only from this return value, never from the raw command.
    fn canonical_file(&self, path: &str) -> Option<String>;
    /// Resolve a bare program name (`cmd.exe`) via PATH / App Paths. Never used for paths with `\`.
    fn resolve_bare_name(&self, name: &str) -> Option<String>;
    /// Target path of a `.lnk` shortcut (arguments ignored). None when it cannot be read.
    fn shortcut_target(&self, lnk_path: &str) -> Option<String>;
}

/// Production resolver: `Path::is_file`, plus PATH (and on Windows, App Paths) for bare names.
#[derive(Debug, Default, Clone, Copy)]
pub struct FsProgramResolver;

impl ProgramResolver for FsProgramResolver {
    fn file_exists(&self, path: &str) -> bool {
        fs_path_exists(path)
    }

    fn canonical_file(&self, path: &str) -> Option<String> {
        fs_canonical_file(path)
    }

    fn resolve_bare_name(&self, name: &str) -> Option<String> {
        resolve_bare_name_on_path(name)
    }

    fn shortcut_target(&self, lnk_path: &str) -> Option<String> {
        #[cfg(windows)]
        {
            crate::autoruns_win::shortcut_target(lnk_path)
        }
        #[cfg(not(windows))]
        {
            let _ = lnk_path;
            None
        }
    }
}

/// Test / fuzz mock: only paths and bare names registered with the mock resolve.
#[cfg(test)]
#[derive(Debug, Default, Clone)]
pub struct MockProgramResolver {
    files: std::collections::HashSet<String>,
    /// Present on disk but metadata/open is access-denied (still counts as resolved).
    access_denied: std::collections::HashSet<String>,
    bare: std::collections::HashMap<String, String>,
    /// `.lnk` path → target path (arguments never stored).
    shortcuts: std::collections::HashMap<String, String>,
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

    pub fn with_access_denied(mut self, paths: &[&str]) -> Self {
        for p in paths {
            self.access_denied.insert(normalize_path_key(p));
        }
        self
    }

    pub fn with_bare(mut self, names: &[(&str, &str)]) -> Self {
        for (name, resolved) in names {
            self.bare.insert(name.to_ascii_lowercase(), (*resolved).to_owned());
        }
        self
    }

    pub fn with_shortcut(mut self, lnk: &str, target: &str) -> Self {
        self.shortcuts.insert(normalize_path_key(lnk), (*target).to_owned());
        self
    }
}

#[cfg(test)]
impl ProgramResolver for MockProgramResolver {
    fn file_exists(&self, path: &str) -> bool {
        let key = normalize_path_key(path);
        self.files.contains(&key) || self.access_denied.contains(&key)
    }

    fn canonical_file(&self, path: &str) -> Option<String> {
        self.file_exists(path).then(|| normalize_export_path(path))
    }

    fn resolve_bare_name(&self, name: &str) -> Option<String> {
        self.bare.get(&name.to_ascii_lowercase()).cloned()
    }

    fn shortcut_target(&self, lnk_path: &str) -> Option<String> {
        self.shortcuts.get(&normalize_path_key(lnk_path)).cloned()
    }
}

/// Slash-normalized export form. Used by the mock; production prefers `canonicalize`.
/// Windows drive paths use `\`; Linux preview / temp paths keep `/`.
fn normalize_export_path(path: &str) -> String {
    let expanded = expand_windows_vars(path);
    if looks_windows_drive_path(&expanded) {
        expanded.replace('/', "\\")
    } else {
        expanded
    }
}

fn looks_windows_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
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
    pub program: SanitizedProgram,
    pub enabled: bool,
    pub signature: SigInfo,
}

/// Extensions recognised when scanning a command for a program-path candidate.
const PROGRAM_EXTS: &[&str] = &[".exe", ".com", ".bat", ".cmd", ".lnk", ".sys"];

/// Program path from a Run-key command or a task action, without arguments.
///
/// Fail-closed and structural — not shape heuristics:
/// 1. COM handlers / `N/A` are not commands ([`SanitizedProgram::com_handler`] / empty).
/// 2. `.lnk` shortcuts: take the shortcut path (including spaces / ` - ` in the file name) without
///    command-argument heuristics, read the target via [`ProgramResolver::shortcut_target`], then
///    resolve that target canonically. Shortcut arguments are never exported.
/// 3. Pull candidate prefixes (quoted interior / shortest extension-ending and spaced prefixes /
///    first token), with `%…%` env vars expanded first.
/// 4. Reject candidates with `.` / `..` segments (including trailing dots or spaces) or a
///    whitespace-then-`-`/`/`/`=` argument pattern, even if a resolver would follow them.
/// 5. Export **only** the path [`ProgramResolver::canonical_file`] returns (access-denied still
///    counts; PATH / App Paths only for bare names; WOW64 path pairs tried). Never the input text.
/// 6. Otherwise export [`MISSING_PROGRAM`] + safe basename only when a clean single path was not
///    found on disk; traversal / arg-shaped failures are [`UNRESOLVED_PROGRAM`]. Never export raw
///    unresolved text.
///
/// Separators are every Unicode whitespace / control / bidi / zero-width space
/// ([`is_command_separator`]). Normalisation never deletes them (see `clip_text` /
/// `clean_registry_text`); it maps them to ASCII spaces so boundaries survive.
pub fn program_from_command(cmd: &str) -> SanitizedProgram {
    program_from_command_with(cmd, &FsProgramResolver)
}

/// Same as [`program_from_command`], with an injectable resolver (tests / fuzz).
pub fn program_from_command_with(cmd: &str, resolver: &dyn ProgramResolver) -> SanitizedProgram {
    let cmd = trim_separators(cmd);
    if cmd.is_empty() {
        return SanitizedProgram::from_value(String::new());
    }
    if is_com_handler_action(cmd) {
        return SanitizedProgram::com_handler();
    }
    if cmd.eq_ignore_ascii_case("N/A") {
        return SanitizedProgram::from_value(String::new());
    }

    // Shortcuts first: never run the .lnk file name through whitespace-then-dash heuristics.
    let lnks = lnk_candidates(cmd);
    for lnk in &lnks {
        if let Some(resolved) = try_resolve_lnk(lnk, resolver) {
            return SanitizedProgram::from_value(resolved);
        }
    }
    if !lnks.is_empty() {
        // A .lnk entry whose target could not be resolved must not fall through to exporting the
        // shortcut path or treating its name as a command with arguments.
        return SanitizedProgram::from_value(UNRESOLVED_PROGRAM.to_owned());
    }

    let candidates = program_candidates(cmd);
    for cand in &candidates {
        if let Some(resolved) = try_resolve(cand, resolver) {
            return SanitizedProgram::from_value(resolved);
        }
    }

    let hint = candidates.first().map(String::as_str).unwrap_or(cmd);
    SanitizedProgram::from_value(redact_unresolved(hint))
}

fn is_lnk_path(p: &str) -> bool {
    p.trim_end_matches([' ', '\t', '"']).to_ascii_lowercase().ends_with(".lnk")
}

/// Shortcut paths from a command / Startup-folder entry. The full `.lnk` path is kept intact —
/// including spaces and ` - ` in the file name — and never split as arguments.
fn lnk_candidates(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |s: String| {
        let t = trim_separators(&s).to_owned();
        if is_lnk_path(&t) && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&t)) {
            out.push(normalize_nt_path(&expand_windows_vars(&t)));
        }
    };
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some((interior, _)) = rest.split_once('"') {
            push(trim_separators(interior).to_owned());
            return out;
        }
    }
    for prefix in spaced_path_prefixes(cmd) {
        push(prefix);
    }
    if is_lnk_path(cmd) {
        push(cmd.to_owned());
    }
    out
}

/// Resolve a `.lnk` to its target, then export the target's canonical path. Arguments are ignored.
fn try_resolve_lnk(lnk: &str, resolver: &dyn ProgramResolver) -> Option<String> {
    if lnk.is_empty() || looks_unc(lnk) || has_path_tricks(lnk) || has_dot_or_dotdot_segment(lnk) {
        return None;
    }
    // Do not apply whitespace-then-dash heuristics to the shortcut file name.
    let target = resolver.shortcut_target(lnk)?;
    let target = trim_separators(&target);
    if target.is_empty() || looks_unc(target) {
        return None;
    }
    try_resolve(target, resolver)
}

/// True when schtasks reports a COM handler rather than an executable command.
pub fn is_com_handler_action(raw: &str) -> bool {
    let t = trim_separators(raw);
    t.eq_ignore_ascii_case("COM handler") || t.eq_ignore_ascii_case("COM")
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

    // Unquoted: shortest extension-ending prefixes, then whitespace-accumulated path prefixes
    // (Program Files (x86)\…\app.exe without quotes).
    for prefix in extension_prefixes(cmd) {
        push(normalize_nt_path(&expand_windows_vars(&prefix)));
    }
    for prefix in spaced_path_prefixes(cmd) {
        push(normalize_nt_path(&expand_windows_vars(&prefix)));
    }
    if let Some(first) = first_separator_token(cmd) {
        let token = clip_glued_args(first);
        push(normalize_nt_path(&expand_windows_vars(token)));
    }
    out
}

/// Accumulate whitespace-separated tokens; emit each accumulation that ends at a program extension.
/// Shortest first — for unquoted `C:\Program Files (x86)\App\app.exe /args`.
fn spaced_path_prefixes(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for token in cmd.split(is_command_separator).filter(|t| !t.is_empty()) {
        if acc.is_empty() {
            acc.push_str(token);
        } else {
            acc.push(' ');
            acc.push_str(token);
        }
        let lower = acc.to_ascii_lowercase();
        if PROGRAM_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            out.push(acc.clone());
        }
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

/// True when a candidate must be redacted even if a filesystem lookup would succeed.
fn candidate_must_redact(candidate: &str) -> bool {
    if candidate.is_empty() {
        return true;
    }
    if has_path_tricks(candidate) || has_dot_or_dotdot_segment(candidate) {
        return true;
    }
    has_whitespace_arg_pattern(candidate)
}

/// `.` / `..` path segments, including Windows trailing-dot / trailing-space variants (`.. `, `...`).
fn has_dot_or_dotdot_segment(path: &str) -> bool {
    path.split(['\\', '/']).any(|seg| {
        let trimmed = seg.trim_end_matches([' ', '.']);
        (trimmed.is_empty() && !seg.is_empty()) || trimmed == "." || trimmed == ".." || seg == "." || seg == ".."
    })
}

/// Whitespace (or other command separator) followed by `-`, `/`, or `=` before the program ends.
fn has_whitespace_arg_pattern(s: &str) -> bool {
    let mut after_sep = false;
    for c in s.chars() {
        if is_command_separator(c) {
            after_sep = true;
            continue;
        }
        if after_sep && matches!(c, '-' | '/' | '=') {
            return true;
        }
        after_sep = false;
    }
    false
}

fn canonical_from_resolver(path: &str, resolver: &dyn ProgramResolver) -> Option<String> {
    let canon = resolver.canonical_file(path)?;
    if canon.is_empty() || looks_unc(&canon) || candidate_must_redact(&canon) || is_lnk_path(&canon) {
        return None;
    }
    Some(canon)
}

fn try_resolve(candidate: &str, resolver: &dyn ProgramResolver) -> Option<String> {
    if candidate_must_redact(candidate) || is_lnk_path(candidate) {
        return None;
    }
    let path = normalize_nt_path(&expand_windows_vars(candidate));
    if path.is_empty() || looks_unc(&path) || candidate_must_redact(&path) || is_lnk_path(&path) {
        return None;
    }
    let is_bare = !path.contains('\\') && !path.contains('/');
    if is_bare {
        if let Some(canon) = canonical_from_resolver(&path, resolver) {
            return Some(canon);
        }
        if let Some(p) = resolver.resolve_bare_name(&path) {
            return canonical_from_resolver(&p, resolver)
                .or_else(|| (!candidate_must_redact(&p) && !looks_unc(&p)).then(|| normalize_export_path(&p)));
        }
        // PATHEXT-style: `cmd` → `cmd.exe` via bare-name lookup only (never for paths with `\`).
        let lower = path.to_ascii_lowercase();
        if !PROGRAM_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            for ext in PROGRAM_EXTS {
                let with_ext = format!("{path}{ext}");
                if let Some(p) = resolver.resolve_bare_name(&with_ext) {
                    return canonical_from_resolver(&p, resolver)
                        .or_else(|| (!candidate_must_redact(&p) && !looks_unc(&p)).then(|| normalize_export_path(&p)));
                }
            }
        }
        return None;
    }
    wow64_path_alternates(&path).into_iter().find_map(|alt| canonical_from_resolver(&alt, resolver))
}

/// System32↔SysWOW64 and Program Files↔Program Files (x86) pairs for 32/64-bit layout.
fn wow64_path_alternates(path: &str) -> Vec<String> {
    let mut out = vec![path.to_owned()];
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    let push_alt = |out: &mut Vec<String>, alt: String| {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&alt)) {
            out.push(alt);
        }
    };
    if let Some(idx) = lower.find(r"\system32\") {
        let alt = format!(r"{}\SysWOW64\{}", &path[..idx], &path[idx + r"\system32\".len()..]);
        push_alt(&mut out, alt);
    }
    if let Some(idx) = lower.find(r"\syswow64\") {
        let alt = format!(r"{}\System32\{}", &path[..idx], &path[idx + r"\syswow64\".len()..]);
        push_alt(&mut out, alt);
    }
    if let Some(idx) = lower.find(r"\program files (x86)\") {
        let alt = format!(r"{}\Program Files\{}", &path[..idx], &path[idx + r"\program files (x86)\".len()..]);
        push_alt(&mut out, alt);
    } else if let Some(idx) = lower.find(r"\program files\") {
        // Only the non-(x86) form — avoid turning "(x86)" paths into "Program Files (x86) (x86)".
        let alt = format!(r"{}\Program Files (x86)\{}", &path[..idx], &path[idx + r"\program files\".len()..]);
        push_alt(&mut out, alt);
    }
    out
}

fn redact_unresolved(hint: &str) -> String {
    // Traversal / arg-shaped / multi-token → unresolved. Missing is only for a clean single path
    // that simply is not on disk.
    if candidate_must_redact(hint) || hint.chars().any(is_command_separator) || is_lnk_path(hint) {
        return UNRESOLVED_PROGRAM.to_owned();
    }
    if let Some(name) = safe_final_file_name(hint) {
        return format!("{MISSING_PROGRAM} {name}");
    }
    UNRESOLVED_PROGRAM.to_owned()
}

/// Final path component only when it matches the strict unresolved-basename pattern:
/// ASCII letters/digits/`.`/`-`/`_`, ≤64 chars, exactly one extension from [`PROGRAM_EXTS`].
fn safe_final_file_name(hint: &str) -> Option<String> {
    if hint.chars().any(is_command_separator) {
        return None;
    }
    let normalized = hint.replace('/', "\\");
    let name = normalized.rsplit('\\').next()?.trim();
    let name = clip_glued_args(name);
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let ext = PROGRAM_EXTS.iter().copied().find(|e| lower.ends_with(e))?;
    let stem = &name[..name.len() - ext.len()];
    if stem.is_empty() || stem.contains('.') {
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
    crate::safety::expand_vars(p, &|name| expand_env_var_name(name))
}

fn expand_env_var_name(name: &str) -> Option<String> {
    if let Some(v) = crate::cmd::trusted_var(name) {
        return Some(v);
    }
    // Fallbacks so Linux tests and incomplete environments still expand the common forms.
    match name.to_ascii_lowercase().as_str() {
        "windir" | "systemroot" => Some(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned())),
        "programfiles" | "programw6432" => Some(r"C:\Program Files".to_owned()),
        "programfiles(x86)" => Some(r"C:\Program Files (x86)".to_owned()),
        "commonprogramfiles" | "commonprogramw6432" => Some(r"C:\Program Files\Common Files".to_owned()),
        "commonprogramfiles(x86)" => Some(r"C:\Program Files (x86)\Common Files".to_owned()),
        "localappdata" => Some(r"C:\Users\demo\AppData\Local".to_owned()),
        "appdata" => Some(r"C:\Users\demo\AppData\Roaming".to_owned()),
        "programdata" | "allusersprofile" => Some(r"C:\ProgramData".to_owned()),
        _ => None,
    }
}

/// True when `path` names an existing local file. Access denied still counts as existing
/// (standard users often cannot open protected service binaries). Preferring `metadata` keeps
/// this `forbid(unsafe_code)` module free of Win32 calls; PermissionDenied is the ACL miss.
fn fs_path_exists(path: &str) -> bool {
    if path.is_empty() || looks_unc(path) {
        return false;
    }
    match std::fs::metadata(path) {
        Ok(m) => m.is_file(),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => true,
        Err(_) => false,
    }
}

/// Canonical path for export. On access-denied, return a slash-normalized path (never `..` text).
fn fs_canonical_file(path: &str) -> Option<String> {
    if !fs_path_exists(path) || candidate_must_redact(path) {
        return None;
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        let displayed = path_buf_display(&canon);
        let stripped = displayed.strip_prefix(r"\\?\").unwrap_or(&displayed);
        if stripped.is_empty() || looks_unc(stripped) || candidate_must_redact(stripped) {
            return None;
        }
        return Some(normalize_export_path(stripped));
    }
    Some(normalize_export_path(path))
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
        let displayed = path_buf_display(&candidate);
        if fs_path_exists(&displayed) {
            return Some(displayed);
        }
        if !has_ext {
            for ext in PROGRAM_EXTS {
                let candidate = dir.join(format!("{name}{ext}"));
                let displayed = path_buf_display(&candidate);
                if fs_path_exists(&displayed) {
                    return Some(displayed);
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
    fs_path_exists(&expanded).then_some(expanded)
}

/// The executable a service runs, from its ImagePath (which may be quoted and have arguments).
pub fn service_program(image_path: &str) -> SanitizedProgram {
    service_program_with(image_path, &FsProgramResolver)
}

/// Same as [`service_program`] with an injectable resolver.
pub fn service_program_with(image_path: &str, resolver: &dyn ProgramResolver) -> SanitizedProgram {
    let p = program_from_command_with(image_path, resolver);
    if p.as_str().starts_with(UNRESOLVED_PROGRAM) || p.as_str().starts_with(MISSING_PROGRAM) || p.as_str() == COM_PROGRAM {
        return p;
    }
    // Bare names that resolved via PATH stay as returned; unresolved bare ImagePath names that
    // somehow passed through as a plain name get the historic System32 default only when that file
    // exists under the resolver.
    if !p.contains('\\') && !p.contains('/') && !p.is_empty() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let under = format!(r"{root}\System32\{p}");
        if let Some(canon) = canonical_from_resolver(&under, resolver) {
            return SanitizedProgram::from_value(canon);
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
pub fn task_command(xml: &str) -> Option<SanitizedProgram> {
    task_command_with(xml, &FsProgramResolver)
}

/// Same as [`task_command`] with an injectable resolver.
/// COM-handler actions are not commands and never go through the program resolver.
pub fn task_command_with(xml: &str, resolver: &dyn ProgramResolver) -> Option<SanitizedProgram> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    if let Some(cmd) = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Command").and_then(|n| n.text()) {
        return Some(program_from_command_with(cmd.trim(), resolver));
    }
    if doc.descendants().any(|n| n.is_element() && n.tag_name().name() == "ComHandler") {
        return Some(SanitizedProgram::com_handler());
    }
    None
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
                r"C:\Tools\agent.exe",
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge_proxy.exe",
                r"C:\Tools\helper_target.exe",
            ])
            .with_bare(&[
                ("rundll32.exe", r"C:\Windows\System32\rundll32.exe"),
                ("powershell.exe", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
                ("cmd.exe", r"C:\Windows\System32\cmd.exe"),
                ("prog.exe", r"C:\Tools\prog.exe"),
            ])
            .with_files(&[r"C:\Tools\prog.exe"])
            .with_shortcut(
                r"C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk",
                r"C:\Tools\helper_target.exe",
            )
            .with_shortcut(r"C:\Startup\app.lnk", r"C:\Tools\helper_target.exe")
    }

    fn assert_no_marker(program: &str, cmd: &str) {
        assert!(!program.contains("PRIVATE_MARKER"), "leaked from {cmd:?} → {program:?}");
        assert!(!program.contains("EXPORT_RAW_ARG_MARKER_ZZ9"), "leaked from {cmd:?} → {program:?}");
        assert!(!program.contains("--token"), "token leaked from {cmd:?} → {program:?}");
    }

    fn is_unresolved(program: &SanitizedProgram) -> bool {
        let s = program.as_str();
        s == UNRESOLVED_PROGRAM
            || s.starts_with(&format!("{UNRESOLVED_PROGRAM} "))
            || s == MISSING_PROGRAM
            || s.starts_with(&format!("{MISSING_PROGRAM} "))
    }

    fn is_missing(program: &SanitizedProgram) -> bool {
        let s = program.as_str();
        s == MISSING_PROGRAM || s.starts_with(&format!("{MISSING_PROGRAM} "))
    }

    #[test]
    fn program_is_taken_without_arguments() {
        let r = system_resolver();
        assert_eq!(program_from_command_with(r#""C:\Program Files\App\app.exe" --start -x"#, &r), r"C:\Program Files\App\app.exe");
        assert_eq!(program_from_command_with(r#""C:\a b\c.exe""#, &r), r"C:\a b\c.exe");
        assert_eq!(program_from_command_with("", &r), "");
        // Unresolved path → placeholder + safe final name (never the raw path).
        assert_eq!(program_from_command_with(r"C:\Tools\a.exe", &empty_resolver()).as_str(), format!("{MISSING_PROGRAM} a.exe"));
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
        assert_eq!(program.as_str(), format!("{MISSING_PROGRAM} runner.exe"));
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
    fn shortcut_command_with_arguments_exports_target_not_lnk_or_args() {
        let r = system_resolver();
        let cmd = r#""C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk" /arg:LNK_ARG_MARKER"#;
        let program = program_from_command_with(cmd, &r);
        assert_eq!(program.as_str(), r"C:\Tools\helper_target.exe");
        assert!(!program.to_ascii_lowercase().contains(".lnk"));
        assert!(!program.contains("LNK_ARG_MARKER"));
        assert!(!program.contains("/arg"));
    }

    #[test]
    fn startup_folder_lnk_with_dash_in_name_exports_resolved_target() {
        let lnk = r"C:\Users\demo\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Pronghorn - AI-Powered Enterprise Application Platform.lnk";
        let target = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge_proxy.exe";
        let r = MockProgramResolver::new().with_files(&[target]).with_shortcut(lnk, target);
        let program = program_from_command_with(lnk, &r);
        assert_eq!(program.as_str(), target);
        assert!(!program.contains("Pronghorn"));
        assert!(!program.to_ascii_lowercase().contains(".lnk"));
        // Without a registered target, the spaced .lnk name must not become <missing program>.
        let denied = program_from_command_with(lnk, &empty_resolver());
        assert_eq!(denied.as_str(), UNRESOLVED_PROGRAM);
        assert!(!denied.contains("Pronghorn"));
        assert!(!denied.contains(MISSING_PROGRAM));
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
        // Export is the canonical path (8.3 names such as RUNNER~1 expand), never the raw command.
        let canon = std::fs::canonicalize(&exe).unwrap();
        let expected = canon.to_string_lossy();
        let expected = expected.strip_prefix(r"\\?\").unwrap_or(expected.as_ref());
        assert_eq!(program.as_str().replace('/', "\\").to_ascii_lowercase(), expected.replace('/', "\\").to_ascii_lowercase());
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
        assert_eq!(exported.as_str(), path.as_str());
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

            let line = crate::know_ingest::format_task_index_line(r"\Test\Export", &program, true, Some("Runs from a Temp folder"));
            assert!(!line.contains(MARKER), "Know my PC task line leaked marker: {line}");
            assert!(!line.contains("PRIVATE_MARKER"), "Know my PC PRIVATE leaked: {line}");

            if let Some(agent_line) =
                crate::agent_tools::format_flagged_task_line(r"\Test\Export", "Runs from a Temp folder", &program, true)
            {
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
        let denied = r"C:\Program Files\Windows Defender Advanced Threat Protection\MsSense.exe";
        let acl = MockProgramResolver::new().with_access_denied(&[denied]);
        assert_eq!(service_program_with(&format!(r#""{denied}""#), &acl).as_str(), denied);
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
        let com = r#"<?xml version="1.0"?>
<Task xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
  <Actions><ComHandler><ClassId>{00000000-0000-0000-0000-000000000000}</ClassId></ComHandler></Actions>
</Task>"#;
        assert_eq!(task_command_with(com, &empty_resolver()).as_deref(), Some(COM_PROGRAM));
        assert!(!task_command_with(com, &empty_resolver()).unwrap().contains(UNRESOLVED_PROGRAM));
    }

    fn assert_env_resolves(cmd: &str, env_file: &str, suffix: &str) {
        let r = MockProgramResolver::new().with_files(&[env_file]);
        let program = program_from_command_with(cmd, &r);
        assert!(!is_unresolved(&program), "{cmd:?} → {program:?}");
        assert!(!program.contains('%'), "unexpanded var from {cmd:?} → {program:?}");
        assert!(
            program.to_ascii_lowercase().replace('/', "\\").ends_with(&suffix.to_ascii_lowercase()),
            "{cmd:?} → {program:?}, expected suffix {suffix:?}"
        );
        assert!(!program.contains("PRIVATE_MARKER"), "{program}");
        assert!(!program.contains("/args"), "{program}");
        assert!(!program.contains("--token"), "{program}");
    }

    #[test]
    fn env_vars_expand_before_resolve() {
        // Register the env-form path: the mock expands with the same trusted folders as
        // production, so Linux fallbacks and a real Windows LOCALAPPDATA both match.
        assert_env_resolves(
            r"%CommonProgramFiles%\Microsoft Shared\ClickToRun\OfficeC2RClient.exe /args",
            r"%CommonProgramFiles%\Microsoft Shared\ClickToRun\OfficeC2RClient.exe",
            r"\microsoft shared\clicktorun\officec2rclient.exe",
        );
        assert_env_resolves(r"%ProgramFiles%\Vendor\app.exe --token=PRIVATE_MARKER", r"%ProgramFiles%\Vendor\app.exe", r"\vendor\app.exe");
        assert_env_resolves(
            r"%ProgramFiles(x86)%\Teams\current\Teams.exe --token=PRIVATE_MARKER",
            r"%ProgramFiles(x86)%\Teams\current\Teams.exe",
            r"\teams\current\teams.exe",
        );
        assert_env_resolves(
            r"%SystemRoot%\System32\cmd.exe /c C:\Temp\PRIVATE_MARKER.cmd",
            r"%SystemRoot%\System32\cmd.exe",
            r"\system32\cmd.exe",
        );
        assert_env_resolves(r"%windir%\system32\defrag.exe -c", r"%windir%\system32\defrag.exe", r"\system32\defrag.exe");
        assert_env_resolves(
            r"%LOCALAPPDATA%\Programs\app.exe --token=PRIVATE_MARKER",
            r"%LOCALAPPDATA%\Programs\app.exe",
            r"\programs\app.exe",
        );
        assert_env_resolves(r"%ProgramData%\Vendor\svc.exe /quiet", r"%ProgramData%\Vendor\svc.exe", r"\vendor\svc.exe");
    }

    #[test]
    fn access_denied_file_still_resolves() {
        let path = r"C:\Program Files\Windows Defender Advanced Threat Protection\MsSense.exe";
        let r = MockProgramResolver::new().with_access_denied(&[path]);
        let program = program_from_command_with(&format!(r#""{path}" -k netsvcs"#), &r);
        assert_eq!(program.as_str(), path);
        assert!(!program.contains(UNRESOLVED_PROGRAM));
        assert!(!program.contains(MISSING_PROGRAM));
    }

    #[test]
    fn unquoted_program_files_x86_prefix_resolves_shortest_exe() {
        let path = r"C:\Program Files (x86)\Teams\current\Teams.exe";
        let r = MockProgramResolver::new().with_files(&[path]);
        let cmd = r"C:\Program Files (x86)\Teams\current\Teams.exe --token=PRIVATE_MARKER";
        assert_eq!(program_from_command_with(cmd, &r).as_str(), path);
    }

    #[test]
    fn wow64_syswow64_alternate_resolves() {
        let wow = r"C:\Windows\SysWOW64\helper.exe";
        let r = MockProgramResolver::new().with_files(&[wow]);
        // Candidate under System32 is tried; alternate SysWOW64 hits.
        assert_eq!(program_from_command_with(r"C:\Windows\System32\helper.exe --x", &r).as_str(), wow);
        let sys32 = r"C:\Windows\System32\helper.exe";
        let r = MockProgramResolver::new().with_files(&[sys32]);
        assert_eq!(program_from_command_with(r"C:\Windows\SysWOW64\helper.exe --x", &r).as_str(), sys32);
    }

    #[test]
    fn wow64_program_files_x86_alternate_resolves() {
        let x86 = r"C:\Program Files (x86)\Teams\current\Teams.exe";
        let r = MockProgramResolver::new().with_files(&[x86]);
        assert_eq!(program_from_command_with(r"C:\Program Files\Teams\current\Teams.exe --x", &r).as_str(), x86);
        let pf = r"C:\Program Files\Teams\current\Teams.exe";
        let r = MockProgramResolver::new().with_files(&[pf]);
        assert_eq!(program_from_command_with(r"C:\Program Files (x86)\Teams\current\Teams.exe --x", &r).as_str(), pf);
    }

    #[test]
    fn com_handler_keeps_com_label_without_resolver() {
        assert_eq!(program_from_command("COM handler").as_str(), COM_PROGRAM);
        assert_eq!(program_from_command_with("COM handler", &empty_resolver()).as_str(), COM_PROGRAM);
        assert_eq!(program_from_command("COM").as_str(), COM_PROGRAM);
        assert!(program_from_command("N/A").is_empty());
        // Never becomes <unresolved program>.
        assert!(!program_from_command("COM handler").contains(UNRESOLVED_PROGRAM));
    }

    #[test]
    fn missing_program_label_for_absent_single_path() {
        let program = program_from_command_with(r"C:\Users\demo\AppData\Local\Granola\Granola.exe", &empty_resolver());
        assert!(is_missing(&program), "{program}");
        assert_eq!(program.as_str(), format!("{MISSING_PROGRAM} Granola.exe"));
        assert!(!program.contains(UNRESOLVED_PROGRAM));
    }

    #[test]
    fn traversal_and_arg_shaped_candidates_are_redacted_even_if_resolver_confirms() {
        const MARKER: &str = "PRIVATE_MARKER";
        let traversal = format!(r"C:\Tools\x --token={MARKER}\..\..\Windows\notepad.exe");
        let slash = format!(r"C:/Tools/x --token={MARKER}/../../Windows/notepad.exe");
        let mixed = format!(r"C:\Tools\x --token={MARKER}\..\..\WINDOWS\NOTEPAD.EXE");
        let trail = format!(r"C:\Tools\x --token={MARKER}\..\Windows\notepad.exe. ");
        let spaced_dots = format!(r"C:\Tools\x --token={MARKER}\.. \Windows\notepad.exe");
        // A hostile mock that claims the raw traversal text exists must still not export it.
        let mock = MockProgramResolver::new().with_files(&[
            &traversal,
            &slash,
            &mixed,
            &trail,
            &spaced_dots,
            r"C:\Windows\notepad.exe",
            r"C:\Windows\NOTEPAD.EXE",
        ]);
        for cmd in [&traversal, &slash, &mixed, &trail, &spaced_dots] {
            let program = program_from_command_with(cmd, &mock);
            assert!(!program.contains(MARKER), "leaked from {cmd:?} → {program:?}");
            assert!(!program.contains("--token"), "args leaked from {cmd:?} → {program:?}");
            assert!(!program.contains(".."), "traversal leaked from {cmd:?} → {program:?}");
            assert!(is_unresolved(&program), "{cmd:?} → {program:?}");
            assert!(!program.contains(MISSING_PROGRAM), "traversal must not look missing: {cmd:?} → {program:?}");
        }
        // A clean single path with `..` that a hostile resolver would follow stays unresolved,
        // never `<missing program> notepad.exe`.
        let alone = r"C:\Tools\x\..\..\Windows\notepad.exe";
        let alone_mock = MockProgramResolver::new().with_files(&[alone, r"C:\Windows\notepad.exe"]);
        let program = program_from_command_with(alone, &alone_mock);
        assert_eq!(program.as_str(), UNRESOLVED_PROGRAM);
        assert!(!program.contains("notepad"));
        // Resolver-confirmed clean path is exported from the canonical return, not a dotted alias.
        let dotted = r"C:\Windows\.\notepad.exe";
        let clean = MockProgramResolver::new().with_files(&[dotted, r"C:\Windows\notepad.exe"]);
        let program = program_from_command_with(dotted, &clean);
        assert!(is_unresolved(&program) || program.as_str() == r"C:\Windows\notepad.exe", "{program}");
        assert!(!program.contains(r"\.\"));
    }
}
