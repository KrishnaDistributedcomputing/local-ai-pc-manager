//! Duplicate apps (v0.9.2): grouping, safety rules and the recommendation, as plain logic with no
//! Windows calls, so every rule is unit-tested on any platform.
//!
//! The Windows side (`dupes_win.rs`) reads the uninstall registry, Store packages and usage
//! evidence, and runs removals; the Linux preview uses `dupes_demo.rs`. This file decides:
//!
//! 1. which entries are the same app (`normalize_name`, `normalize_publisher`, `build_groups`),
//! 2. which groups must never get a removal suggestion (`family_of`: side-by-side by design,
//!    system parts, things the running Toolbox needs),
//! 3. which copy to keep and how sure we are (`recommend`),
//! 4. whether a selection and an uninstall command are acceptable (`check_selection`,
//!    `plan_for`, `recheck`).
//!
//! Nothing here deletes anything. Removal always runs the program's own uninstaller.

#![forbid(unsafe_code)]
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use crate::safety::{self, UninstallPlan};

/// Entries beyond this many are ignored (a damaged registry cannot make the page crawl).
pub const MAX_ENTRIES: usize = 6_000;
/// Most items one removal run will accept.
pub const MAX_REMOVALS: usize = 25;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Arch {
    X64,
    X86,
    Arm64,
    Neutral,
    Unknown,
}

impl Arch {
    pub fn label(self) -> &'static str {
        match self {
            Arch::X64 => "64-bit",
            Arch::X86 => "32-bit",
            Arch::Arm64 => "ARM64",
            Arch::Neutral => "any CPU",
            Arch::Unknown => "arch unknown",
        }
    }
    fn rank(self) -> u8 {
        match self {
            Arch::X64 | Arch::Arm64 => 3,
            Arch::Neutral => 2,
            Arch::Unknown => 1,
            Arch::X86 => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Machine,
    User,
    Store,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Machine => "All users",
            Scope::User => "Current user",
            Scope::Store => "Store app",
        }
    }
}

/// Where an entry comes from, and so how it is removed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Source {
    /// An `Uninstall` key. `machine` is HKLM (else HKCU); `key` is the path below the hive.
    Registry { machine: bool, key: String },
    /// An MSIX / Store package, by package full name.
    Msix { full_name: String },
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    /// Stable id: `reg:HKLM:<key>` / `reg:HKCU:<key>` / `msix:<full name>`.
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub arch: Arch,
    pub scope: Scope,
    pub source: Source,
    pub install_location: String,
    /// `YYYY-MM-DD` or empty.
    pub installed: String,
    pub size_kb: Option<u64>,
    pub uninstall: Option<String>,
    pub quiet_uninstall: Option<String>,
    /// `SystemComponent=1`, a framework package, or a package signed by Windows itself.
    pub system_component: bool,
    /// The installer set `NoRemove=1`.
    pub no_remove: bool,
}

impl AppEntry {
    pub fn registry_id(machine: bool, key: &str) -> String {
        format!("reg:{}:{key}", if machine { "HKLM" } else { "HKCU" })
    }
    pub fn msix_id(full_name: &str) -> String {
        format!("msix:{full_name}")
    }
}

/// How we know a copy is in use. All of it is best effort and read-only.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Usage {
    /// A process is running from the install folder.
    pub running: bool,
    /// A Run / startup entry starts something in the install folder.
    pub startup: bool,
    /// The current user's default app for some file type is in the install folder.
    pub association: bool,
    /// Unix seconds of the newest Prefetch file for the program, or of its exe's modified time.
    pub last_used: Option<i64>,
    pub last_used_from: Option<UsedFrom>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsedFrom {
    /// Windows Prefetch: when the program last ran (needs administrator to read).
    Prefetch,
    /// The program file's modified time: roughly when it was last updated, not when it was used.
    ExeModified,
}

impl Usage {
    pub fn in_use(&self) -> bool {
        self.running || self.startup || self.association
    }

    pub fn evidence(&self) -> String {
        let mut v = Vec::new();
        if self.running {
            v.push("running now");
        }
        if self.startup {
            v.push("starts with Windows");
        }
        if self.association {
            v.push("opens your files");
        }
        v.join(", ")
    }

    /// "ran 3 days ago" / "program file changed 40 days ago" / "no usage data".
    pub fn last_label(&self, now: i64) -> String {
        match (self.last_used, self.last_used_from) {
            (Some(t), Some(from)) => {
                let days = (now - t).max(0) / 86_400;
                let ago = match days {
                    0 => "today".to_owned(),
                    1 => "1 day ago".to_owned(),
                    d => format!("{d} days ago"),
                };
                match from {
                    UsedFrom::Prefetch => format!("ran {ago}"),
                    UsedFrom::ExeModified => format!("program file changed {ago}"),
                }
            }
            _ => "no usage data".to_owned(),
        }
    }

    fn recently_run(&self, now: i64, days: i64) -> bool {
        self.last_used_from == Some(UsedFrom::Prefetch) && self.last_used.is_some_and(|t| now - t <= days * 86_400)
    }
}

// ---------------------------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------------------------

/// Words that describe a build, not an app.
fn is_arch_word(t: &str) -> bool {
    matches!(t, "x64" | "x86" | "64-bit" | "32-bit" | "64bit" | "32bit" | "amd64" | "arm64" | "win64" | "win32" | "x64-based")
}

/// `en-us`, `pt_br`, `zh-hans`: two letters, a separator, two to four letters.
pub fn is_locale_word(t: &str) -> bool {
    let b = t.as_bytes();
    (5..=7).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b[1].is_ascii_alphabetic()
        && (b[2] == b'-' || b[2] == b'_')
        && b[3..].iter().all(u8::is_ascii_alphabetic)
}

/// `1.2.3`, `v2.0`, `23.01b`: digits and dots with at least one dot.
fn is_version_word(t: &str) -> bool {
    let t = t.strip_prefix('v').unwrap_or(t);
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    !t.is_empty() && t.contains('.') && t.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn is_noise(t: &str) -> bool {
    is_arch_word(t) || is_locale_word(t) || is_version_word(t) || matches!(t, "version" | "-" | "–" | "—" | "preview")
}

/// Lower-case name without versions, build words, locale codes and "Preview". Noise inside
/// parentheses ("(x64)", "(en-US)", "(64-bit x64)", "(x64 edition)") is dropped with the parentheses.
pub fn normalize_name(name: &str) -> String {
    let lower: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '™' | '®' | '©'))
        .collect::<String>()
        .to_lowercase()
        .replace("(r)", "")
        .replace("(tm)", "");
    let mut out: Vec<String> = Vec::new();
    let mut rest = lower.as_str();
    loop {
        let Some(open) = rest.find('(') else {
            push_words(&mut out, rest);
            break;
        };
        push_words(&mut out, &rest[..open]);
        let after = &rest[open + 1..];
        match after.find(')') {
            Some(close) => {
                let kept: Vec<&str> = after[..close]
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|t| !t.is_empty() && !is_noise(t) && !matches!(*t, "edition" | "bit" | "msi" | "installer"))
                    .collect();
                if !kept.is_empty() {
                    out.push(format!("({})", kept.join(" ")));
                }
                rest = &after[close + 1..];
            }
            None => {
                push_words(&mut out, after);
                break;
            }
        }
    }
    out.join(" ")
}

fn push_words(out: &mut Vec<String>, s: &str) {
    for t in s.split(|c: char| c.is_whitespace() || c == ',') {
        if !t.is_empty() && !is_noise(t) {
            out.push(t.to_owned());
        }
    }
}

/// Lower-case publisher without company suffixes; understands a certificate subject
/// (`CN=Acme, O=...`) as used by Store packages.
pub fn normalize_publisher(p: &str) -> String {
    let p = p.trim();
    let from_dn = p
        .split(',')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("CN=").or_else(|| part.strip_prefix("cn=")))
        .map(|s| s.trim_matches('"'));
    let base = from_dn.unwrap_or(p);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '™' | '®' | '©'))
        .map(|c| if c.is_alphanumeric() || c == '+' || c == '#' { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect();
    let toks: Vec<&str> = cleaned
        .split_whitespace()
        .filter(|t| {
            !matches!(
                *t,
                "inc"
                    | "incorporated"
                    | "llc"
                    | "ltd"
                    | "limited"
                    | "corp"
                    | "corporation"
                    | "co"
                    | "company"
                    | "gmbh"
                    | "ag"
                    | "ab"
                    | "sa"
                    | "bv"
                    | "plc"
                    | "the"
                    | "oy"
                    | "srl"
                    | "pty"
            )
        })
        .collect();
    toks.join(" ")
}

/// Numeric parts of a version string (`"23.01.2"` -> `[23, 1, 2]`). Empty when there are no digits.
pub fn parse_version(v: &str) -> Vec<u64> {
    let mut parts = Vec::new();
    for piece in v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '_', '+', ' ']).take(8) {
        let digits: String = piece.chars().take_while(char::is_ascii_digit).collect();
        match digits.parse::<u64>() {
            Ok(n) => parts.push(n),
            Err(_) => break,
        }
    }
    parts
}

/// Compares version numbers part by part, with missing parts as zero. `None` if either side has no digits.
pub fn cmp_version(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let (pa, pb) = (parse_version(a), parse_version(b));
    if pa.is_empty() || pb.is_empty() {
        return None;
    }
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let (x, y) = (pa.get(i).copied().unwrap_or(0), pb.get(i).copied().unwrap_or(0));
        if x != y {
            return Some(x.cmp(&y));
        }
    }
    Some(std::cmp::Ordering::Equal)
}

/// Build of an entry: from the name ("(x64)", "32-bit"), else from where it was found.
pub fn detect_arch(name: &str, wow6432: bool) -> Arch {
    let l = name.to_lowercase();
    let has = |w: &str| l.split(|c: char| !(c.is_alphanumeric() || c == '-')).any(|t| t == w);
    if has("arm64") {
        Arch::Arm64
    } else if has("x64") || has("64-bit") || has("64bit") || has("amd64") || has("win64") {
        Arch::X64
    } else if has("x86") || has("32-bit") || has("32bit") || has("win32") || wow6432 {
        Arch::X86
    } else {
        Arch::Unknown
    }
}

// ---------------------------------------------------------------------------------------------
// Side-by-side families
// ---------------------------------------------------------------------------------------------

/// Apps that are meant to exist several times, parts of Windows or of the toolchain, and the
/// app's own dependencies. A group in one of these is shown (so you know why) but never gets a
/// removal suggestion and its rows cannot be ticked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    VcRedist,
    DotNet,
    WindowsSdk,
    Driver,
    Python,
    Java,
    WebView2,
    VisualStudio,
    SharedRuntime,
    OfficeParts,
    Toolbox,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Family::VcRedist => "Visual C++ Redistributable",
            Family::DotNet => ".NET runtime or SDK",
            Family::WindowsSdk => "Windows SDK / kit",
            Family::Driver => "Driver or firmware package",
            Family::Python => "Python",
            Family::Java => "Java",
            Family::WebView2 => "WebView2 runtime",
            Family::VisualStudio => "Visual Studio",
            Family::SharedRuntime => "Shared runtime",
            Family::OfficeParts => "Microsoft 365 / Office components",
            Family::Toolbox => "Windows Toolbox",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Family::VcRedist => "Programs are built against a specific Visual C++ runtime, and several versions (and both 32-bit and 64-bit) are installed side by side on purpose. Removing one can stop a program from starting.",
            Family::DotNet => ".NET runtimes and SDKs of different versions are installed side by side on purpose; each app or project picks the one it needs.",
            Family::WindowsSdk => "Windows SDK and kit versions are meant to be installed together; build tools choose between them.",
            Family::Driver => "Drivers and firmware packages are managed by Windows Update or the hardware maker. Remove them only with the maker's tool.",
            Family::Python => "Different Python minor versions (3.11, 3.12 ...) are meant to coexist, and the Python launcher is shared by all of them. Remove a version from Python's own installer if you no longer need it.",
            Family::Java => "Java runtimes and JDKs of different versions coexist on purpose; each program picks the one it needs.",
            Family::WebView2 => "Many apps draw their windows with the WebView2 runtime; it is updated in place and should not be removed.",
            Family::VisualStudio => "Visual Studio editions and versions are separate installs managed by the Visual Studio Installer.",
            Family::SharedRuntime => "This is a shared runtime that other programs load; copies for different builds are normal.",
            Family::OfficeParts => "Language packs and the Click-to-Run components of Microsoft 365 / Office appear several times by design. Manage them in Settings or the Office installer.",
            Family::Toolbox => "This is Windows Toolbox itself or something it needs to run.",
        }
    }
}

/// Decides from the raw display name and publisher whether the app is a protected family.
pub fn family_of(name: &str, publisher: &str) -> Option<Family> {
    let n = name.to_lowercase();
    let p = publisher.to_lowercase();
    let words: Vec<&str> = n.split(|c: char| !(c.is_alphanumeric() || c == '+' || c == '.')).filter(|w| !w.is_empty()).collect();
    let has_word = |w: &str| words.contains(&w);
    if n.contains("windows toolbox") {
        return Some(Family::Toolbox);
    }
    if n.contains("visual c++") && (n.contains("redistributable") || n.contains("runtime")) || n.starts_with("microsoft vc") {
        return Some(Family::VcRedist);
    }
    if n.starts_with("microsoft .net")
        || n.starts_with(".net")
        || n.contains(".net runtime")
        || n.contains(".net sdk")
        || n.contains(".net desktop")
        || n.contains(".net framework")
        || n.contains(".net host")
        || n.contains("asp.net")
        || n.contains("windows desktop runtime")
        || n.contains("targeting pack")
        || n.contains("apphost pack")
    {
        return Some(Family::DotNet);
    }
    if n.contains("windows software development kit")
        || n.contains("windows sdk")
        || n.contains("windows kits")
        || n.contains("windows driver kit")
        || n.contains("windows app certification kit")
    {
        return Some(Family::WindowsSdk);
    }
    if n.contains("webview2") {
        return Some(Family::WebView2);
    }
    if n.contains("visual studio") {
        return Some(Family::VisualStudio);
    }
    if n.starts_with("microsoft 365") || n.starts_with("microsoft office") || n.starts_with("office 16 click") {
        return Some(Family::OfficeParts);
    }
    if n.starts_with("python") {
        return Some(Family::Python);
    }
    if n.starts_with("java(tm)")
        || n.starts_with("java ")
        || has_word("jdk")
        || has_word("jre")
        || n.contains("java development kit")
        || n.contains("java runtime")
    {
        return Some(Family::Java);
    }
    let maker =
        ["intel", "nvidia", "advanced micro devices", "amd", "realtek", "qualcomm", "broadcom", "mediatek", "synaptics", "logitech"]
            .iter()
            .any(|m| p.contains(m));
    if n.contains("driver")
        || n.contains("firmware")
        || n.contains("chipset")
        || (maker
            && [
                "management engine",
                "rapid storage",
                "serial io",
                "thunderbolt",
                "bluetooth",
                "wireless",
                "wi-fi",
                "graphics",
                "audio",
                "physx",
                "dptf",
            ]
            .iter()
            .any(|k| n.contains(k)))
    {
        return Some(Family::Driver);
    }
    if n.contains("directx")
        || n.contains("xna framework")
        || n.contains("openal")
        || n.contains("physx")
        || n.contains("odbc")
        || n.contains("ole db")
        || n.contains("sql server")
    {
        return Some(Family::SharedRuntime);
    }
    None
}

/// True if the entry lives in the folder of the running program (or contains it).
pub fn is_toolbox_dependency(e: &AppEntry, toolbox_exe: Option<&str>) -> bool {
    let (Some(exe), loc) = (toolbox_exe, e.install_location.trim()) else { return false };
    !loc.is_empty() && safety::is_plain_local_path(loc) && safety::is_under(exe, loc.trim_end_matches(['\\', '/']))
}

// ---------------------------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DupKind {
    /// Two or more different versions.
    Versions,
    /// A 32-bit and a 64-bit copy.
    Architectures,
    /// A Store package and a classic installer copy.
    StoreAndDesktop,
    /// A per-user copy and an all-users copy.
    UserAndMachine,
    /// The same version listed more than once.
    Repeated,
}

impl DupKind {
    pub fn label(self) -> &'static str {
        match self {
            DupKind::Versions => "Several versions",
            DupKind::Architectures => "32-bit + 64-bit",
            DupKind::StoreAndDesktop => "Store + classic",
            DupKind::UserAndMachine => "Per-user + all-users",
            DupKind::Repeated => "Listed twice",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Confidence::High => "High confidence",
            Confidence::Medium => "Medium confidence",
            Confidence::Low => "Low confidence",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// The copy to keep.
    Keep,
    /// Also kept: something shows it is in use.
    KeepInUse,
    /// A candidate for removal.
    Remove,
    /// Part of a side-by-side family: keep, needed side by side.
    Protected(Family),
    /// No usable uninstaller, a system component, or the installer forbids removal.
    NotRemovable(&'static str),
}

impl Verdict {
    pub fn label(self) -> String {
        match self {
            Verdict::Keep => "Keep".to_owned(),
            Verdict::KeepInUse => "Keep (in use)".to_owned(),
            Verdict::Remove => "Can be removed".to_owned(),
            Verdict::Protected(_) => "Keep, needed side by side".to_owned(),
            Verdict::NotRemovable(r) => format!("Keep ({r})"),
        }
    }
    pub fn removable(self) -> bool {
        self == Verdict::Remove
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    pub entry: AppEntry,
    pub usage: Usage,
    pub verdict: Verdict,
    /// One sentence on why this verdict.
    pub why: String,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub publisher: String,
    pub kinds: Vec<DupKind>,
    pub family: Option<Family>,
    pub members: Vec<Member>,
    pub confidence: Option<Confidence>,
    /// The recommendation in one or two sentences.
    pub summary: String,
    /// Space freed if every removal candidate went, in KB.
    pub reclaim_kb: u64,
}

impl Group {
    pub fn candidates(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| m.verdict.removable())
    }
}

pub struct Ctx<'a> {
    pub toolbox_exe: Option<&'a str>,
    pub now: i64,
}

fn name_key(e: &AppEntry) -> String {
    let n = normalize_name(&e.name);
    if n.is_empty() {
        e.name.to_lowercase()
    } else {
        n
    }
}

/// Groups entries that are the same app and returns only groups with two or more members.
pub fn build_groups(entries: Vec<AppEntry>, usage: &HashMap<String, Usage>, ctx: &Ctx) -> Vec<Group> {
    // The same id seen twice (a key listed in two views): keep the first.
    let mut seen = HashSet::new();
    let entries: Vec<AppEntry> =
        entries.into_iter().filter(|e| !e.name.trim().is_empty() && seen.insert(e.id.clone())).take(MAX_ENTRIES).collect();

    // Store listings often add a tagline ("Spotify - Music and Podcasts"). A Store entry joins a
    // classic one of the same publisher when the classic name is the first words of its name.
    let keyed: Vec<(String, String, AppEntry)> =
        entries.into_iter().map(|e| (name_key(&e), normalize_publisher(&e.publisher), e)).collect();
    let classic: Vec<(String, String)> =
        keyed.iter().filter(|(_, _, e)| e.scope != Scope::Store).map(|(n, p, _)| (n.clone(), p.clone())).collect();
    // name key -> publisher key -> entries
    let mut by_name: BTreeMap<String, BTreeMap<String, Vec<AppEntry>>> = BTreeMap::new();
    for (mut nk, pk, e) in keyed {
        if e.scope == Scope::Store && !pk.is_empty() {
            let best = classic
                .iter()
                .filter(|(cn, cp)| {
                    *cp == pk && cn.len() >= 3 && nk.len() > cn.len() && nk.starts_with(cn.as_str()) && nk.as_bytes()[cn.len()] == b' '
                })
                .max_by_key(|(cn, _)| cn.len());
            if let Some((cn, _)) = best {
                nk = cn.clone();
            }
        }
        by_name.entry(nk).or_default().entry(pk).or_default().push(e);
    }
    let mut groups = Vec::new();
    for (_name, mut pubs) in by_name {
        // Entries without a publisher join the only publisher bucket of that name, if there is exactly one.
        if pubs.len() == 2 && pubs.contains_key("") {
            if let Some(blank) = pubs.remove("") {
                if let Some(other) = pubs.values_mut().next() {
                    other.extend(blank);
                }
            }
        }
        for (_publisher, list) in pubs {
            if list.len() >= 2 {
                groups.push(make_group(list, usage, ctx));
            }
        }
    }
    groups.sort_by(|a, b| {
        let (ra, rb) = (a.candidates().next().is_some(), b.candidates().next().is_some());
        rb.cmp(&ra).then(b.reclaim_kb.cmp(&a.reclaim_kb)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    groups
}

fn make_group(list: Vec<AppEntry>, usage: &HashMap<String, Usage>, ctx: &Ctx) -> Group {
    let mut members: Vec<Member> = list
        .into_iter()
        .map(|entry| {
            let usage = usage.get(&entry.id).cloned().unwrap_or_default();
            Member { entry, usage, verdict: Verdict::Keep, why: String::new() }
        })
        .collect();
    // The newest member's name and publisher represent the group.
    let rep = (0..members.len())
        .max_by(|&a, &b| cmp_version(&members[a].entry.version, &members[b].entry.version).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or(0);
    let name = display_name(&members[rep].entry.name);
    let publisher = members
        .iter()
        .map(|m| m.entry.publisher.as_str())
        .find(|p| !p.is_empty() && !p.starts_with("CN="))
        .unwrap_or(&members[rep].entry.publisher)
        .to_owned();
    let kinds = dup_kinds(&members);
    let family = members
        .iter()
        .find_map(|m| family_of(&m.entry.name, &m.entry.publisher))
        .or_else(|| members.iter().any(|m| is_toolbox_dependency(&m.entry, ctx.toolbox_exe)).then_some(Family::Toolbox));
    let mut g = Group { name, publisher, kinds, family, members: Vec::new(), confidence: None, summary: String::new(), reclaim_kb: 0 };
    recommend(&mut g, &mut members, ctx);
    g.members = members;
    g.reclaim_kb = g.candidates().filter_map(|m| m.entry.size_kb).sum();
    g
}

/// "Mozilla Firefox (x64 en-US)" -> "Mozilla Firefox": the raw name with the same noise removed, original casing kept.
fn display_name(raw: &str) -> String {
    let mut s = String::new();
    let mut depth = 0;
    for c in raw.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => s.push(c),
            _ => {}
        }
    }
    let kept: Vec<&str> = s.split_whitespace().filter(|t| !is_noise(&t.to_lowercase())).collect();
    let out = kept.join(" ");
    if out.is_empty() {
        raw.trim().to_owned()
    } else {
        out
    }
}

fn dup_kinds(members: &[Member]) -> Vec<DupKind> {
    let mut kinds = Vec::new();
    let versions: HashSet<Vec<u64>> = members.iter().map(|m| parse_version(&m.entry.version)).filter(|v| !v.is_empty()).collect();
    let texts: HashSet<&str> = members.iter().map(|m| m.entry.version.as_str()).collect();
    if versions.len() > 1 || (versions.is_empty() && texts.len() > 1) {
        kinds.push(DupKind::Versions);
    }
    let has = |a: Arch| members.iter().any(|m| m.entry.arch == a);
    if has(Arch::X86) && (has(Arch::X64) || has(Arch::Arm64)) {
        kinds.push(DupKind::Architectures);
    }
    if members.iter().any(|m| m.entry.scope == Scope::Store) && members.iter().any(|m| m.entry.scope != Scope::Store) {
        kinds.push(DupKind::StoreAndDesktop);
    }
    if members.iter().any(|m| m.entry.scope == Scope::User) && members.iter().any(|m| m.entry.scope == Scope::Machine) {
        kinds.push(DupKind::UserAndMachine);
    }
    if kinds.is_empty() {
        kinds.push(DupKind::Repeated);
    }
    kinds
}

/// Why this entry cannot be removed by the app, if it cannot.
pub fn not_removable(e: &AppEntry) -> Option<&'static str> {
    if e.system_component {
        return Some("system component");
    }
    if e.no_remove {
        return Some("the installer forbids removal");
    }
    match &e.source {
        Source::Msix { .. } => None,
        Source::Registry { .. } => {
            let blank = |s: &Option<String>| s.as_deref().is_none_or(|u| u.trim().is_empty());
            (blank(&e.uninstall) && blank(&e.quiet_uninstall)).then_some("no uninstaller registered")
        }
    }
}

fn better(a: &Member, b: &Member, now: i64) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let ver = cmp_version(&a.entry.version, &b.entry.version).unwrap_or(Equal);
    ver.then_with(|| a.usage.recently_run(now, 90).cmp(&b.usage.recently_run(now, 90)))
        .then_with(|| a.usage.last_used.cmp(&b.usage.last_used))
        .then_with(|| a.entry.arch.rank().cmp(&b.entry.arch.rank()))
        .then_with(|| (a.entry.scope == Scope::Machine).cmp(&(b.entry.scope == Scope::Machine)))
        .then_with(|| a.entry.installed.cmp(&b.entry.installed))
        .then_with(|| b.entry.id.cmp(&a.entry.id))
}

/// Fills in verdicts, the confidence and the summary for one group.
fn recommend(g: &mut Group, members: &mut [Member], ctx: &Ctx) {
    let now = ctx.now;
    // 1. Protected families and the app's own dependencies: nothing is suggested.
    if let Some(f) = g.family {
        for m in members.iter_mut() {
            m.verdict = Verdict::Protected(f);
            m.why = f.reason().to_owned();
        }
        g.summary = format!("Keep all of them. {}", f.reason());
        return;
    }
    // 2. Entries that must stay for their own reasons are never candidates.
    let blocked: Vec<Option<&'static str>> = members.iter().map(|m| not_removable(&m.entry)).collect();
    let toolbox: Vec<bool> = members.iter().map(|m| is_toolbox_dependency(&m.entry, ctx.toolbox_exe)).collect();
    // 3. Choose the copy to keep: the one in use; else the newest.
    let used: Vec<usize> = (0..members.len()).filter(|&i| members[i].usage.in_use()).collect();
    let pick = |idx: &[usize]| idx.iter().copied().max_by(|&a, &b| better(&members[a], &members[b], now));
    let all: Vec<usize> = (0..members.len()).collect();
    let keeper = if used.len() == 1 {
        used[0]
    } else if used.len() > 1 {
        pick(&used).unwrap_or(0)
    } else {
        pick(&all).unwrap_or(0)
    };

    let mut removable = 0usize;
    for i in 0..members.len() {
        let (verdict, why) = if i == keeper {
            if used.contains(&i) {
                (Verdict::KeepInUse, format!("Kept because it is in use ({}).", members[i].usage.evidence()))
            } else {
                let newest = members
                    .iter()
                    .all(|o| cmp_version(&members[i].entry.version, &o.entry.version).is_none_or(|c| c != std::cmp::Ordering::Less));
                let why = if newest && members.iter().any(|o| o.entry.version != members[i].entry.version) {
                    "Kept because it is the newest version."
                } else {
                    "Kept as the best of the identical copies (64-bit and all-users preferred)."
                };
                (Verdict::Keep, why.to_owned())
            }
        } else if let Some(reason) = blocked[i] {
            (Verdict::NotRemovable(reason), format!("Cannot be removed here: {reason}."))
        } else if toolbox[i] {
            (Verdict::Protected(Family::Toolbox), Family::Toolbox.reason().to_owned())
        } else if members[i].usage.in_use() {
            (Verdict::KeepInUse, format!("Kept because it is in use ({}).", members[i].usage.evidence()))
        } else {
            removable += 1;
            (Verdict::Remove, remove_reason(&members[i], &members[keeper], now))
        };
        members[i].verdict = verdict;
        members[i].why = why;
    }

    if removable == 0 {
        g.confidence = None;
        g.summary =
            "Nothing here can be removed safely by this app. Keep all copies, or use Programs and Features if you know which one to drop."
                .to_owned();
        return;
    }
    let (conf, notes) = confidence(g, members, keeper, now);
    g.confidence = Some(conf);
    let k = &members[keeper].entry;
    let mut s = format!("Keep {} {} ({}, {}).", display_name(&k.name), k.version, k.arch.label(), k.scope.label().to_lowercase());
    if used.is_empty() {
        s.push_str(" Nothing shows that any copy is in use right now, so the newest build is kept.");
    }
    let _ = write!(s, " {removable} cop{} can be removed.", if removable == 1 { "y" } else { "ies" });
    for n in notes {
        s.push(' ');
        s.push_str(&n);
    }
    g.summary = s;
}

fn remove_reason(m: &Member, keeper: &Member, now: i64) -> String {
    let mut parts = Vec::new();
    match cmp_version(&m.entry.version, &keeper.entry.version) {
        Some(std::cmp::Ordering::Less) => parts.push(format!("an older version ({} < {})", m.entry.version, keeper.entry.version)),
        Some(std::cmp::Ordering::Greater) => {
            parts.push(format!("a newer version ({} > {}) that nothing uses", m.entry.version, keeper.entry.version))
        }
        Some(std::cmp::Ordering::Equal) => parts.push("the same version".to_owned()),
        None => parts.push("a copy with an unreadable version".to_owned()),
    }
    if m.entry.arch == Arch::X86 && keeper.entry.arch != Arch::X86 && keeper.entry.arch != Arch::Unknown {
        parts.push("a 32-bit copy of a program that has a 64-bit one".to_owned());
    }
    if m.entry.scope == Scope::User && keeper.entry.scope == Scope::Machine {
        parts.push("a per-user copy next to an all-users one".to_owned());
    }
    if m.entry.scope == Scope::Store && keeper.entry.scope != Scope::Store {
        parts.push("a Store copy next to a classic install".to_owned());
    }
    if m.entry.scope != Scope::Store && keeper.entry.scope == Scope::Store {
        parts.push("a classic install next to a Store copy".to_owned());
    }
    format!(
        "{}; not running, not started with Windows, not the default for any file type ({}).",
        capitalise(&parts.join(", ")),
        m.usage.last_label(now)
    )
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

fn confidence(g: &Group, members: &[Member], keeper: usize, now: i64) -> (Confidence, Vec<String>) {
    let mut level = Confidence::High;
    let mut notes: Vec<String> = Vec::new();
    let mut lower = |lvl: Confidence, note: &str| {
        level = level.min(lvl);
        if !notes.iter().any(|n| n == note) {
            notes.push(note.to_owned());
        }
    };
    let k = &members[keeper];
    for m in members.iter().filter(|m| m.verdict.removable()) {
        match cmp_version(&m.entry.version, &k.entry.version) {
            Some(std::cmp::Ordering::Greater) => {
                lower(Confidence::Low, "The copy you use is older than one that can be removed; check that you do not want the newer one.")
            }
            None => lower(Confidence::Medium, "A version could not be read, so versions were not compared."),
            _ => {}
        }
        if let (Some(a), Some(b)) = (m.usage.last_used, k.usage.last_used) {
            if m.usage.last_used_from == Some(UsedFrom::Prefetch) && k.usage.last_used_from == Some(UsedFrom::Prefetch) && a > b {
                lower(Confidence::Low, "A removal candidate ran more recently than the copy to keep.");
            }
        }
        if m.usage.recently_run(now, 30) {
            lower(Confidence::Medium, "A removal candidate ran in the last 30 days.");
        }
        if m.entry.install_location.trim().is_empty() {
            lower(Confidence::Medium, "An install location is not recorded, so usage could not be matched to it.");
        }
    }
    if g.kinds.contains(&DupKind::StoreAndDesktop) {
        lower(Confidence::Medium, "A Store copy and a classic copy can keep separate settings and data.");
    }
    let preview = |m: &Member| m.entry.name.to_lowercase().contains("preview");
    if members.iter().any(preview) && !members.iter().all(preview) {
        lower(Confidence::Medium, "One copy is a Preview build, which may be a deliberate second channel.");
    }
    if !members.iter().any(|m| m.usage.in_use() || m.usage.last_used.is_some()) {
        notes.push("No usage data was available (Prefetch needs administrator rights), so the choice rests on versions.".to_owned());
    }
    (level, notes)
}

// ---------------------------------------------------------------------------------------------
// Selection and re-check
// ---------------------------------------------------------------------------------------------

/// Validates what the user ticked: every id exists, is a removal candidate, appears once, and no
/// group loses all its copies. Returns the members in the order given.
pub fn check_selection<'a>(groups: &'a [Group], ids: &[String]) -> Result<Vec<&'a Member>, String> {
    if ids.is_empty() {
        return Err("nothing is selected".to_owned());
    }
    if ids.len() > MAX_REMOVALS {
        return Err(format!("at most {MAX_REMOVALS} items can be removed in one run"));
    }
    let mut chosen = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id.as_str()) {
            return Err("the same item is selected twice".to_owned());
        }
        let m =
            groups.iter().flat_map(|g| g.members.iter()).find(|m| &m.entry.id == id).ok_or("a selected item is no longer in the list")?;
        if !m.verdict.removable() {
            return Err(format!("{} is not a removal candidate ({})", m.entry.name, m.verdict.label()));
        }
        chosen.push(m);
    }
    for g in groups {
        if g.members.iter().all(|m| seen.contains(m.entry.id.as_str())) {
            return Err(format!("every copy of {} is selected; one must stay", g.name));
        }
    }
    Ok(chosen)
}

/// Re-reads the world right before an item runs (the caller passes freshly built groups): the
/// item must still be a removal candidate, still identical to what was reviewed, and at least one
/// other copy of its group must still stay.
pub fn recheck<'a>(reviewed: &AppEntry, fresh: &'a [Group]) -> Result<&'a Member, String> {
    let (g, m) = fresh
        .iter()
        .find_map(|g| g.members.iter().find(|m| m.entry.id == reviewed.id).map(|m| (g, m)))
        .ok_or_else(|| format!("{} is no longer installed or no longer a duplicate", reviewed.name))?;
    let e = &m.entry;
    if e.version != reviewed.version
        || e.name != reviewed.name
        || e.uninstall != reviewed.uninstall
        || e.quiet_uninstall != reviewed.quiet_uninstall
        || e.install_location != reviewed.install_location
        || e.source != reviewed.source
    {
        return Err(format!("{} changed after you reviewed it", reviewed.name));
    }
    if !m.verdict.removable() {
        return Err(format!("{} is no longer a removal candidate ({})", reviewed.name, m.verdict.label()));
    }
    if !g.members.iter().any(|o| o.entry.id != reviewed.id && !o.verdict.removable()) {
        return Err(format!("no other copy of {} would remain", reviewed.name));
    }
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// Uninstall commands
// ---------------------------------------------------------------------------------------------

/// The command for a registry entry as a validated plan: the quiet command if there is one and it
/// passes every rule of `safety::plan_uninstall`, else the ordinary one. MSI entries become
/// `<System32>\msiexec.exe /x {GUID} /passive /norestart`. No shell is ever involved; command
/// interpreters, script hosts and `rundll32` are refused.
pub fn plan_for(
    e: &AppEntry,
    roots: &[String],
    system_msiexec: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<UninstallPlan, String> {
    let mut last = "this program has no uninstaller registered".to_owned();
    let mut quiet_note = None;
    for (raw, quiet) in [(e.quiet_uninstall.as_deref(), true), (e.uninstall.as_deref(), false)] {
        let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else { continue };
        match safety::plan_uninstall(raw, roots, system_msiexec, lookup) {
            Ok(mut plan) => {
                if safety::same_local_path(&plan.exe, system_msiexec) {
                    plan.args = format!("{} /passive /norestart", plan.args);
                }
                if let Some(n) = quiet_note {
                    plan.warnings.insert(0, n);
                }
                return Ok(plan);
            }
            Err(err) => {
                last = err;
                if quiet {
                    quiet_note = Some(
                        "The silent uninstall command was not accepted, so the ordinary uninstaller is used and may show its own window."
                            .to_owned(),
                    );
                }
            }
        }
    }
    Err(last)
}

/// How the run treats the exit code of an uninstaller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Exit {
    Ok,
    /// 3010 / 1641: done, but Windows wants a restart.
    NeedsRestart,
    /// 1605 / 1614: the product is not installed any more.
    AlreadyGone,
    Cancelled,
    Failed(u32),
}

pub fn interpret_exit(code: u32) -> Exit {
    match code {
        0 => Exit::Ok,
        3010 | 1641 => Exit::NeedsRestart,
        1605 | 1614 => Exit::AlreadyGone,
        1602 | 1223 => Exit::Cancelled,
        c => Exit::Failed(c),
    }
}

/// One line of the audit log. Text fields are cut and stripped of line breaks so a hostile
/// program name cannot forge a log line.
pub fn audit_line(stamp: &str, event: &str, id: &str, detail: &str) -> String {
    let clean = |s: &str, n: usize| -> String { s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(n).collect() };
    format!("{} | {} | {} | {}", clean(stamp, 32), clean(event, 24), clean(id, 300), clean(detail, 600))
}

/// The result of one scan, as the page shows it.
#[derive(Clone, Debug, Default)]
pub struct Scanned {
    pub groups: Vec<Group>,
    /// Things that could not be read (Store packages, Prefetch, ...), shown above the list.
    pub notes: Vec<String>,
    pub admin: bool,
    /// Prefetch could be read, so "last run" dates are real run dates.
    pub prefetch: bool,
    /// How many installed entries were looked at.
    pub entries: usize,
}

// ---------------------------------------------------------------------------------------------
// Review and run (platform independent; the platform supplies a `Backend`)
// ---------------------------------------------------------------------------------------------

/// Everything the run needs from the operating system. The Windows implementation is in
/// `dupes_win.rs`; tests use a fake. Every method may block (they run on a worker thread).
pub trait Backend {
    /// Reads the whole picture again and returns the groups.
    fn scan(&self) -> Result<Vec<Group>, String>;
    fn is_admin(&self) -> bool;
    /// Creates a System Restore point and says what was created.
    fn restore_point(&self, description: &str) -> Result<String, String>;
    /// The validated command for a registry entry, checked against the real file.
    fn plan(&self, e: &AppEntry) -> Result<UninstallPlan, String>;
    /// Starts the plan's program and waits for it; returns the exit code.
    fn run_uninstaller(&self, plan: &UninstallPlan) -> Result<u32, String>;
    /// Removes a Store package for the current user.
    fn remove_msix(&self, full_name: &str) -> Result<(), String>;
    /// True when the entry has disappeared (polls for a while: some uninstallers hand over to a helper).
    fn gone(&self, e: &AppEntry) -> bool;
    fn audit(&self, line: &str);
    fn stamp(&self) -> String;
}

#[derive(Clone, Debug)]
pub struct ReviewItem {
    pub entry: AppEntry,
    /// Exactly what will run (or the Store removal), for the review window.
    pub command: String,
    pub signature: String,
    pub warnings: Vec<String>,
    /// All-users entries need an elevated Windows Toolbox.
    pub needs_admin: bool,
    pub plan: Option<UninstallPlan>,
    pub kept: String,
}

#[derive(Clone, Debug)]
pub struct Review {
    pub items: Vec<ReviewItem>,
    pub admin: bool,
    pub total_kb: u64,
}

impl Review {
    pub fn needs_admin(&self) -> bool {
        self.items.iter().any(|i| i.needs_admin)
    }
}

/// Validates the ticked ids against a fresh scan and builds what the review window shows.
/// Nothing is started. An item whose command is refused makes the whole review fail, so the
/// window never lists something that would not run.
pub fn prepare(b: &dyn Backend, ids: &[String]) -> Result<Review, String> {
    let groups = b.scan()?;
    let chosen = check_selection(&groups, ids)?;
    let mut items = Vec::new();
    let mut total_kb = 0u64;
    for m in chosen {
        let g = groups.iter().find(|g| g.members.iter().any(|x| x.entry.id == m.entry.id)).ok_or("group not found")?;
        let kept = g
            .members
            .iter()
            .filter(|x| !x.verdict.removable())
            .map(|x| format!("{} {}", display_name(&x.entry.name), x.entry.version))
            .collect::<Vec<_>>()
            .join(", ");
        let (command, signature, warnings, plan) = match &m.entry.source {
            Source::Registry { .. } => {
                let plan = b.plan(&m.entry).map_err(|e| format!("{} {}: {e}", m.entry.name, m.entry.version))?;
                (plan.command_line(), plan.signature.label().to_owned(), plan.warnings.clone(), Some(plan))
            }
            Source::Msix { full_name } => {
                (format!("Remove the Store package {full_name} for the current user"), "Store package".to_owned(), Vec::new(), None)
            }
        };
        total_kb += m.entry.size_kb.unwrap_or(0);
        items.push(ReviewItem {
            needs_admin: matches!(m.entry.source, Source::Registry { machine: true, .. }),
            entry: m.entry.clone(),
            command,
            signature,
            warnings,
            plan,
            kept,
        });
    }
    Ok(Review { items, admin: b.is_admin(), total_kb })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RestorePolicy {
    /// Create a restore point first, and stop if that fails.
    Create,
    /// The user confirmed going on without one.
    Skip,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Removed,
    RemovedRestart,
    AlreadyGone,
    /// The uninstaller finished but the entry is still listed.
    StillListed,
    Failed,
    Cancelled,
    Skipped,
}

impl Status {
    pub fn success(self) -> bool {
        matches!(self, Status::Removed | Status::RemovedRestart | Status::AlreadyGone)
    }
    pub fn label(self) -> &'static str {
        match self {
            Status::Removed => "Removed",
            Status::RemovedRestart => "Removed (restart needed)",
            Status::AlreadyGone => "Already gone",
            Status::StillListed => "Still listed",
            Status::Failed => "Failed",
            Status::Cancelled => "Cancelled",
            Status::Skipped => "Not run",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ItemResult {
    pub status: Status,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub enum ItemState {
    Checking,
    Running,
    Done(ItemResult),
}

#[derive(Clone, Debug)]
pub enum RunEvent {
    /// `Ok(text)`: what was created or skipped; `Err`: why the run stopped.
    RestorePoint(Result<String, String>),
    Item {
        index: usize,
        state: ItemState,
    },
    Finished {
        removed: usize,
        problems: usize,
        restart: bool,
        stopped: Option<String>,
    },
}

const RESTORE_TEXT: &str = "Windows Toolbox: before removing duplicate apps";

/// Runs a reviewed list one item at a time. Order: admin check, restore point, then for each item
/// a fresh scan and `recheck` (the item must still be exactly what was reviewed and still a
/// removal candidate), the uninstaller (or Store removal), and a check that the entry is gone.
/// The run stops at the first problem; the rest are reported as not run. Files are never deleted
/// directly: only the program's own uninstaller or the package manager removes anything.
pub fn run(
    b: &dyn Backend,
    review: &Review,
    policy: RestorePolicy,
    cancel: &std::sync::atomic::AtomicBool,
    emit: &mut dyn FnMut(RunEvent),
) {
    use std::sync::atomic::Ordering;
    let n = review.items.len();
    let stop = |emit: &mut dyn FnMut(RunEvent), why: &str, start: usize, results: &mut Vec<Status>| {
        for i in start..n {
            results.push(Status::Skipped);
            emit(RunEvent::Item {
                index: i,
                state: ItemState::Done(ItemResult { status: Status::Skipped, detail: "not started".to_owned() }),
            });
        }
        let removed = results.iter().filter(|s| s.success()).count();
        emit(RunEvent::Finished {
            removed,
            problems: results.iter().filter(|s| !s.success() && **s != Status::Skipped).count(),
            restart: false,
            stopped: Some(why.to_owned()),
        });
    };
    let mut results: Vec<Status> = Vec::new();
    if review.needs_admin() && !b.is_admin() {
        let why = "Some items are installed for all users and need Windows Toolbox to run as administrator. Nothing was started.";
        b.audit(&audit_line(&b.stamp(), "refused", "-", why));
        emit(RunEvent::RestorePoint(Err("needs administrator".to_owned())));
        stop(emit, why, 0, &mut results);
        return;
    }
    match policy {
        RestorePolicy::Create => match b.restore_point(RESTORE_TEXT) {
            Ok(t) => {
                b.audit(&audit_line(&b.stamp(), "restore-point", "-", &t));
                emit(RunEvent::RestorePoint(Ok(t)));
            }
            Err(e) => {
                b.audit(&audit_line(&b.stamp(), "restore-point-failed", "-", &e));
                emit(RunEvent::RestorePoint(Err(e.clone())));
                stop(emit, &format!("No restore point could be created ({e}). Nothing was removed."), 0, &mut results);
                return;
            }
        },
        RestorePolicy::Skip => {
            b.audit(&audit_line(&b.stamp(), "restore-point-skipped", "-", "the user confirmed continuing without one"));
            emit(RunEvent::RestorePoint(Ok("Skipped (you confirmed continuing without a restore point)".to_owned())));
        }
    }
    let mut restart = false;
    for (i, item) in review.items.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            stop(emit, "Stopped at your request.", i, &mut results);
            return;
        }
        emit(RunEvent::Item { index: i, state: ItemState::Checking });
        let id = &item.entry.id;
        let done = |emit: &mut dyn FnMut(RunEvent), results: &mut Vec<Status>, status: Status, detail: String| {
            b.audit(&audit_line(&b.stamp(), status.label(), id, &detail));
            results.push(status);
            emit(RunEvent::Item { index: i, state: ItemState::Done(ItemResult { status, detail }) });
        };
        // Re-check before execute.
        let fresh = match b.scan() {
            Ok(g) => g,
            Err(e) => {
                done(emit, &mut results, Status::Failed, format!("could not re-read the installed apps: {e}"));
                stop(emit, "Stopped: the installed apps could not be re-read.", i + 1, &mut results);
                return;
            }
        };
        let member = match recheck(&item.entry, &fresh) {
            Ok(m) => m,
            Err(e) => {
                done(emit, &mut results, Status::Skipped, e.clone());
                stop(emit, &format!("Stopped: {e}."), i + 1, &mut results);
                return;
            }
        };
        let live_plan = match (&member.entry.source, &item.plan) {
            (Source::Registry { .. }, Some(reviewed)) => match b.plan(&member.entry) {
                Ok(p) if p.command_line() == reviewed.command_line() && p.trust == reviewed.trust && p.signature == reviewed.signature => {
                    Some(p)
                }
                Ok(_) => {
                    done(
                        emit,
                        &mut results,
                        Status::Skipped,
                        "the uninstall command or the program's signature differs from what you reviewed".to_owned(),
                    );
                    stop(emit, "Stopped: the command changed after review.", i + 1, &mut results);
                    return;
                }
                Err(e) => {
                    done(emit, &mut results, Status::Skipped, format!("the uninstall command is no longer accepted: {e}"));
                    stop(emit, "Stopped: the command was refused.", i + 1, &mut results);
                    return;
                }
            },
            (Source::Registry { .. }, None) => {
                done(emit, &mut results, Status::Skipped, "no command was reviewed".to_owned());
                stop(emit, "Stopped.", i + 1, &mut results);
                return;
            }
            (Source::Msix { .. }, _) => None,
        };
        emit(RunEvent::Item { index: i, state: ItemState::Running });
        b.audit(&audit_line(&b.stamp(), "start", id, &item.command));
        let outcome: Result<Exit, String> = match (&member.entry.source, &live_plan) {
            (Source::Msix { full_name }, _) => b.remove_msix(full_name).map(|()| Exit::Ok),
            (_, Some(p)) => b.run_uninstaller(p).map(interpret_exit),
            _ => Err("no command".to_owned()),
        };
        let exit = match outcome {
            Ok(x) => x,
            Err(e) => {
                done(emit, &mut results, Status::Failed, e.clone());
                stop(emit, &format!("Stopped: {e}"), i + 1, &mut results);
                return;
            }
        };
        match exit {
            Exit::Cancelled => {
                done(emit, &mut results, Status::Cancelled, "the uninstaller was cancelled".to_owned());
                stop(emit, "Stopped: an uninstaller was cancelled.", i + 1, &mut results);
                return;
            }
            Exit::Failed(code) => {
                done(emit, &mut results, Status::Failed, format!("the uninstaller reported error {code}"));
                stop(emit, &format!("Stopped: an uninstaller reported error {code}."), i + 1, &mut results);
                return;
            }
            Exit::Ok | Exit::NeedsRestart | Exit::AlreadyGone => {}
        }
        if b.gone(&member.entry) {
            let status = match exit {
                Exit::NeedsRestart => {
                    restart = true;
                    Status::RemovedRestart
                }
                Exit::AlreadyGone => Status::AlreadyGone,
                _ => Status::Removed,
            };
            done(emit, &mut results, status, "verified: the entry is no longer listed".to_owned());
        } else {
            done(
                emit,
                &mut results,
                Status::StillListed,
                "the uninstaller finished but the entry is still listed (it may have been cancelled in its window)".to_owned(),
            );
            stop(emit, "Stopped: the last item is still listed.", i + 1, &mut results);
            return;
        }
    }
    let removed = results.iter().filter(|s| s.success()).count();
    b.audit(&audit_line(&b.stamp(), "finished", "-", &format!("{removed} removed")));
    emit(RunEvent::Finished { removed, problems: 0, restart, stopped: None });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn entry(name: &str, version: &str, publisher: &str) -> AppEntry {
        let key = format!("{name} {version}");
        AppEntry {
            id: AppEntry::registry_id(true, &key),
            name: name.to_owned(),
            version: version.to_owned(),
            publisher: publisher.to_owned(),
            arch: detect_arch(name, false),
            scope: Scope::Machine,
            source: Source::Registry { machine: true, key: key.clone() },
            install_location: format!(r"C:\Program Files\{name} {version}"),
            installed: "2026-01-01".to_owned(),
            size_kb: Some(10_000),
            uninstall: Some(format!(r#""C:\Program Files\{name} {version}\uninstall.exe" /S"#)),
            quiet_uninstall: None,
            system_component: false,
            no_remove: false,
        }
    }

    fn ctx() -> Ctx<'static> {
        Ctx { toolbox_exe: Some(r"C:\Program Files\Windows Toolbox\windows-toolbox.exe"), now: 1_800_000_000 }
    }

    fn groups(v: Vec<AppEntry>, usage: HashMap<String, Usage>) -> Vec<Group> {
        build_groups(v, &usage, &ctx())
    }

    fn roots() -> Vec<String> {
        vec![r"C:\Program Files".to_owned(), r"C:\Program Files (x86)".to_owned(), r"C:\Windows".to_owned()]
    }
    const MSI: &str = r"C:\Windows\System32\msiexec.exe";
    fn no_vars(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn names_lose_version_arch_locale_and_preview() {
        assert_eq!(normalize_name("Mozilla Firefox (x64 en-US)"), "mozilla firefox");
        assert_eq!(normalize_name("Mozilla Firefox (x86 de)"), "mozilla firefox (de)", "a bare two-letter code is not treated as a locale");
        for (a, b) in [
            ("7-Zip 23.01 (x64)", "7-Zip 24.08 (x64 edition)"),
            ("Notepad++ (64-bit x64)", "Notepad++"),
            ("Foo App v2.1.3", "Foo App"),
            ("Spotify Preview", "Spotify"),
            ("Zoom Workplace (64-bit)", "Zoom Workplace"),
            ("Some App - en-us", "Some App"),
        ] {
            let (na, nb) = (normalize_name(a), normalize_name(b));
            assert!(!na.is_empty());
            assert_eq!(na, nb, "{a} / {b}");
        }
        // Numbers that are part of a product name stay.
        assert_eq!(normalize_name("Microsoft Visual Studio 2022"), "microsoft visual studio 2022");
        assert_ne!(normalize_name("Foo 2019"), normalize_name("Foo 2022"));
        assert_eq!(normalize_name("Acme® Pro™ (R)"), "acme pro");
        assert_eq!(normalize_name(""), "");
        assert_eq!(normalize_name("(x64)"), "");
    }

    #[test]
    fn publishers_ignore_company_suffixes_and_read_certificate_subjects() {
        assert_eq!(normalize_publisher("Microsoft Corporation"), "microsoft");
        assert_eq!(normalize_publisher("Microsoft Corp."), "microsoft");
        assert_eq!(normalize_publisher("Spotify AB"), "spotify");
        assert_eq!(normalize_publisher("CN=Spotify AB, O=Spotify AB, L=Stockholm, C=SE"), "spotify");
        assert_eq!(normalize_publisher("Igor Pavlov"), "igor pavlov");
        assert_eq!(normalize_publisher(""), "");
    }

    #[test]
    fn versions_compare_numerically() {
        use std::cmp::Ordering::*;
        assert_eq!(cmp_version("23.01", "24.08"), Some(Less));
        assert_eq!(cmp_version("1.10", "1.9"), Some(Greater));
        assert_eq!(cmp_version("2.0", "2.0.0.0"), Some(Equal));
        assert_eq!(cmp_version("v3.1-beta", "3.1"), Some(Equal));
        assert_eq!(cmp_version("", "1.0"), None);
        assert_eq!(cmp_version("abc", "1.0"), None);
        assert_eq!(parse_version("99999999999999999999999.1"), Vec::<u64>::new());
    }

    #[test]
    fn architecture_comes_from_the_name_then_the_registry_view() {
        assert_eq!(detect_arch("App (x64)", false), Arch::X64);
        assert_eq!(detect_arch("App 64-bit", true), Arch::X64);
        assert_eq!(detect_arch("App", true), Arch::X86);
        assert_eq!(detect_arch("App (ARM64)", false), Arch::Arm64);
        assert_eq!(detect_arch("App", false), Arch::Unknown);
        assert_eq!(detect_arch("Boxx64tool", false), Arch::Unknown);
    }

    #[test]
    fn versions_group_and_the_newest_is_kept() {
        let g = groups(
            vec![
                entry("7-Zip 23.01 (x64)", "23.01", "Igor Pavlov"),
                entry("7-Zip 24.08 (x64)", "24.08", "Igor Pavlov"),
                entry("Other", "1.0", "X"),
            ],
            HashMap::new(),
        );
        assert_eq!(g.len(), 1);
        let g = &g[0];
        assert_eq!(g.name, "7-Zip");
        assert_eq!(g.kinds, vec![DupKind::Versions]);
        let keep = g.members.iter().find(|m| m.verdict == Verdict::Keep).unwrap();
        assert_eq!(keep.entry.version, "24.08");
        let rm: Vec<_> = g.candidates().collect();
        assert_eq!(rm.len(), 1);
        assert_eq!(rm[0].entry.version, "23.01");
        assert_eq!(g.confidence, Some(Confidence::High));
        assert_eq!(g.reclaim_kb, 10_000);
        assert!(rm[0].why.contains("older version"));
    }

    #[test]
    fn x86_next_to_x64_removes_the_32_bit_copy() {
        let mut a = entry("Firefox (x64 en-US)", "128.0", "Mozilla");
        a.install_location = r"C:\Program Files\Mozilla Firefox".into();
        let mut b = entry("Firefox (x86 en-US)", "128.0", "Mozilla");
        b.arch = Arch::X86;
        b.source = Source::Registry { machine: true, key: "WOW6432 Firefox".into() };
        b.id = AppEntry::registry_id(true, "WOW6432 Firefox");
        b.install_location = r"C:\Program Files (x86)\Mozilla Firefox".into();
        let g = groups(vec![a, b], HashMap::new());
        assert_eq!(g.len(), 1);
        assert!(g[0].kinds.contains(&DupKind::Architectures));
        let rm = g[0].candidates().next().unwrap();
        assert_eq!(rm.entry.arch, Arch::X86);
        assert!(rm.why.contains("32-bit"));
    }

    #[test]
    fn per_user_next_to_machine_and_store_next_to_classic() {
        let a = entry("Zoom", "6.0", "Zoom Video Communications, Inc.");
        let mut b = entry("Zoom", "6.0", "Zoom Video Communications");
        b.scope = Scope::User;
        b.id = AppEntry::registry_id(false, "Zoom");
        b.source = Source::Registry { machine: false, key: "Zoom".into() };
        let g = groups(vec![a, b], HashMap::new());
        assert_eq!(g[0].kinds, vec![DupKind::UserAndMachine]);
        assert_eq!(g[0].candidates().next().unwrap().entry.scope, Scope::User);

        let a = entry("Spotify", "1.2.50", "Spotify AB");
        let mut s = entry("Spotify", "1.2.50.0", "CN=Spotify AB, O=Spotify AB, C=SE");
        s.scope = Scope::Store;
        s.id = AppEntry::msix_id("SpotifyAB.SpotifyMusic_1.2.50.0_x64__zpdnekdrzrea0");
        s.source = Source::Msix { full_name: "SpotifyAB.SpotifyMusic_1.2.50.0_x64__zpdnekdrzrea0".into() };
        s.uninstall = None;
        let g = groups(vec![a, s], HashMap::new());
        assert_eq!(g.len(), 1, "Store and classic copies are grouped despite a certificate-subject publisher");
        assert!(g[0].kinds.contains(&DupKind::StoreAndDesktop));
        assert_eq!(g[0].confidence, Some(Confidence::Medium), "Store plus classic is never High");
    }

    #[test]
    fn different_publishers_with_the_same_name_are_not_grouped() {
        let g = groups(vec![entry("Notes", "1.0", "Alice"), entry("Notes", "2.0", "Bob")], HashMap::new());
        assert!(g.is_empty());
        // A missing publisher joins the only publisher.
        let g = groups(vec![entry("Notes", "1.0", "Alice"), entry("Notes", "2.0", "")], HashMap::new());
        assert_eq!(g.len(), 1);
        // ... but not when there are two candidates.
        let g = groups(vec![entry("Notes", "1.0", "Alice"), entry("Notes", "2.0", "Bob"), entry("Notes", "3.0", "")], HashMap::new());
        assert!(g.is_empty());
    }

    #[test]
    fn side_by_side_families_never_get_suggestions() {
        for (n, p) in [
            ("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.38.33135", "Microsoft Corporation"),
            ("Microsoft .NET Runtime - 8.0.4 (x64)", "Microsoft Corporation"),
            ("Microsoft Windows Desktop Runtime - 6.0.29 (x64)", "Microsoft Corporation"),
            ("Windows Software Development Kit - Windows 10.0.22621.755", "Microsoft Corporation"),
            ("NVIDIA Graphics Driver 551.23", "NVIDIA Corporation"),
            ("Python 3.12.1 (64-bit)", "Python Software Foundation"),
            ("Python 3.11.8 Core Interpreter (64-bit)", "Python Software Foundation"),
            ("Java(TM) SE Development Kit 17", "Oracle"),
            ("Eclipse Temurin JDK 21", "Eclipse Adoptium"),
            ("Microsoft Edge WebView2 Runtime", "Microsoft Corporation"),
            ("Microsoft 365 - en-us", "Microsoft Corporation"),
            ("Microsoft Visual Studio Installer", "Microsoft Corporation"),
            ("Intel(R) Wireless Bluetooth(R)", "Intel Corporation"),
            ("Microsoft ODBC Driver 17 for SQL Server", "Microsoft Corporation"),
            ("Windows Toolbox", "Dana"),
        ] {
            assert!(family_of(n, p).is_some(), "{n} should be protected");
        }
        for (n, p) in [
            ("7-Zip 23.01", "Igor Pavlov"),
            ("Spotify", "Spotify AB"),
            ("Notepad++", "Notepad++ Team"),
            ("Zoom", "Zoom"),
            ("VLC media player", "VideoLAN"),
        ] {
            assert!(family_of(n, p).is_none(), "{n} must not be protected");
        }
        let g = groups(
            vec![
                entry("Microsoft Visual C++ 2015-2022 Redistributable (x64)", "14.38", "Microsoft Corporation"),
                entry("Microsoft Visual C++ 2015-2022 Redistributable (x64)", "14.30", "Microsoft Corporation"),
            ],
            HashMap::new(),
        );
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].family, Some(Family::VcRedist));
        assert!(g[0].members.iter().all(|m| matches!(m.verdict, Verdict::Protected(_))));
        assert_eq!(g[0].confidence, None);
        assert_eq!(g[0].reclaim_kb, 0);
        assert!(g[0].summary.starts_with("Keep all"));
    }

    #[test]
    fn system_components_and_missing_uninstallers_are_not_candidates() {
        let a = entry("Tool", "1.0", "P");
        let mut b = entry("Tool", "0.9", "P");
        b.uninstall = None;
        let mut c = entry("Tool", "0.8", "P");
        c.no_remove = true;
        let mut d = entry("Tool", "0.7", "P");
        d.system_component = true;
        let g = groups(vec![a, b, c, d], HashMap::new());
        assert_eq!(g[0].candidates().count(), 0);
        assert_eq!(g[0].confidence, None);
        assert!(g[0].members.iter().any(|m| matches!(m.verdict, Verdict::NotRemovable("no uninstaller registered"))));
        assert!(g[0].members.iter().any(|m| matches!(m.verdict, Verdict::NotRemovable("the installer forbids removal"))));
        assert!(g[0].members.iter().any(|m| matches!(m.verdict, Verdict::NotRemovable("system component"))));
    }

    #[test]
    fn what_the_running_toolbox_needs_is_never_removed() {
        let mut a = entry("Helper Lib", "1.0", "P");
        a.install_location = r"C:\Program Files\Windows Toolbox".into();
        let b = entry("Helper Lib", "2.0", "P");
        let g = groups(vec![a, b], HashMap::new());
        assert_eq!(g[0].family, Some(Family::Toolbox));
        assert_eq!(g[0].candidates().count(), 0);
        // A folder that merely shares a prefix is not the Toolbox's.
        let mut c = entry("Lib2", "1.0", "P");
        c.install_location = r"C:\Program Files\Windows Toolbox Extras".into();
        assert!(!is_toolbox_dependency(&c, Some(r"C:\Program Files\Windows Toolbox\windows-toolbox.exe")));
        c.install_location = String::new();
        assert!(!is_toolbox_dependency(&c, Some(r"C:\Program Files\Windows Toolbox\windows-toolbox.exe")));
    }

    #[test]
    fn the_copy_in_use_is_kept_even_when_it_is_older() {
        let old = entry("Editor", "1.0", "P");
        let new = entry("Editor", "2.0", "P");
        let mut u = HashMap::new();
        u.insert(old.id.clone(), Usage { running: true, ..Default::default() });
        let g = groups(vec![old, new], u);
        let keep = g[0].members.iter().find(|m| m.verdict == Verdict::KeepInUse).unwrap();
        assert_eq!(keep.entry.version, "1.0");
        assert_eq!(g[0].confidence, Some(Confidence::Low), "removing the newer unused copy is a judgement call");
        assert!(g[0].summary.contains("older than one that can be removed"));
    }

    #[test]
    fn everything_in_use_is_kept() {
        let a = entry("Editor", "1.0", "P");
        let b = entry("Editor", "2.0", "P");
        let c = entry("Editor", "3.0", "P");
        let mut u = HashMap::new();
        u.insert(a.id.clone(), Usage { startup: true, ..Default::default() });
        u.insert(b.id.clone(), Usage { association: true, ..Default::default() });
        let g = groups(vec![a, b, c], u);
        let verdicts: Vec<_> = g[0].members.iter().map(|m| (m.entry.version.clone(), m.verdict)).collect();
        assert!(verdicts.contains(&("1.0".to_owned(), Verdict::KeepInUse)));
        assert!(verdicts.contains(&("2.0".to_owned(), Verdict::KeepInUse)));
        assert!(verdicts.contains(&("3.0".to_owned(), Verdict::Remove)));
    }

    #[test]
    fn recent_prefetch_use_lowers_confidence() {
        let a = entry("Tool", "1.0", "P");
        let b = entry("Tool", "2.0", "P");
        let now = ctx().now;
        let mut u = HashMap::new();
        u.insert(a.id.clone(), Usage { last_used: Some(now - 5 * 86_400), last_used_from: Some(UsedFrom::Prefetch), ..Default::default() });
        u.insert(
            b.id.clone(),
            Usage { last_used: Some(now - 40 * 86_400), last_used_from: Some(UsedFrom::Prefetch), ..Default::default() },
        );
        let g = groups(vec![a, b], u);
        assert_eq!(g[0].confidence, Some(Confidence::Low), "the older copy ran more recently than the newer one");
        // A program-file date is not evidence of use.
        let a = entry("Tool", "1.0", "P");
        let b = entry("Tool", "2.0", "P");
        let mut u = HashMap::new();
        u.insert(a.id.clone(), Usage { last_used: Some(now), last_used_from: Some(UsedFrom::ExeModified), ..Default::default() });
        let g = groups(vec![a, b], u);
        assert_eq!(g[0].confidence, Some(Confidence::High));
    }

    #[test]
    fn identical_copies_prefer_64_bit_and_all_users() {
        let mut a = entry("Same", "1.0", "P");
        a.scope = Scope::User;
        a.id = AppEntry::registry_id(false, "Same");
        let b = entry("Same", "1.0", "P");
        let g = groups(vec![a, b], HashMap::new());
        let keep = g[0].members.iter().find(|m| m.verdict == Verdict::Keep).unwrap();
        assert_eq!(keep.entry.scope, Scope::Machine);
        assert!(keep.why.contains("best of the identical"));
        assert_eq!(g[0].kinds, vec![DupKind::UserAndMachine]);
    }

    #[test]
    fn selection_rules() {
        let g = groups(vec![entry("A", "1.0", "P"), entry("A", "2.0", "P"), entry("A", "3.0", "P")], HashMap::new());
        let ids: Vec<String> = g[0].candidates().map(|m| m.entry.id.clone()).collect();
        assert_eq!(ids.len(), 2);
        assert!(check_selection(&g, &ids).is_ok(), "keeping the newest, both older ones may go");
        assert!(check_selection(&g, &[]).is_err());
        assert!(check_selection(&g, &[ids[0].clone(), ids[0].clone()]).unwrap_err().contains("twice"));
        let keeper = g[0].members.iter().find(|m| m.verdict == Verdict::Keep).unwrap().entry.id.clone();
        assert!(check_selection(&g, &[keeper]).unwrap_err().contains("not a removal candidate"));
        assert!(check_selection(&g, &["reg:HKLM:nope".to_owned()]).unwrap_err().contains("no longer in the list"));
        let many: Vec<String> = (0..MAX_REMOVALS + 1).map(|i| format!("x{i}")).collect();
        assert!(check_selection(&g, &many).is_err());
        // Even if a bug marked every copy removable, the last one stays.
        let mut forced = g.clone();
        for m in &mut forced[0].members {
            m.verdict = Verdict::Remove;
        }
        let all: Vec<String> = forced[0].members.iter().map(|m| m.entry.id.clone()).collect();
        assert!(check_selection(&forced, &all).unwrap_err().contains("one must stay"));
    }

    #[test]
    fn recheck_refuses_anything_that_changed() {
        let g = groups(vec![entry("A", "1.0", "P"), entry("A", "2.0", "P")], HashMap::new());
        let reviewed = g[0].candidates().next().unwrap().entry.clone();
        assert!(recheck(&reviewed, &g).is_ok());
        assert!(recheck(&reviewed, &[]).unwrap_err().contains("no longer installed"));
        // Uninstall command rewritten after review
        let mut tampered = g.clone();
        for m in &mut tampered[0].members {
            if m.entry.id == reviewed.id {
                m.entry.uninstall = Some(r"C:\Users\x\other.exe".into());
            }
        }
        assert!(recheck(&reviewed, &tampered).unwrap_err().contains("changed after you reviewed"));
        // The only copy left, or no longer a candidate.
        let mut sole = g.clone();
        sole[0].members.retain(|m| m.entry.id == reviewed.id);
        assert!(recheck(&reviewed, &sole).unwrap_err().contains("no other copy"));
        let mut used = g.clone();
        for m in &mut used[0].members {
            if m.entry.id == reviewed.id {
                m.verdict = Verdict::KeepInUse;
            }
        }
        assert!(recheck(&reviewed, &used).unwrap_err().contains("no longer a removal candidate"));
    }

    #[test]
    fn uninstall_commands_are_parsed_safely() {
        let mut e = entry("A", "1.0", "P");
        e.uninstall = Some(r#""C:\Program Files\A\unins000.exe" /SILENT"#.into());
        let p = plan_for(&e, &roots(), MSI, &no_vars).unwrap();
        assert_eq!(p.exe, r"C:\Program Files\A\unins000.exe");
        assert_eq!(p.args, "/SILENT");

        // MSI: rebuilt from the product code only.
        e.uninstall = Some("MsiExec.exe /I{12345678-1234-1234-1234-123456789ABC}".into());
        let p = plan_for(&e, &roots(), MSI, &no_vars).unwrap();
        assert_eq!(p.exe, MSI);
        assert_eq!(p.args, "/x {12345678-1234-1234-1234-123456789ABC} /passive /norestart");
        e.uninstall = Some("MsiExec.exe /X{12345678-1234-1234-1234-123456789ABC} & more".into());
        assert_eq!(plan_for(&e, &roots(), MSI, &no_vars).unwrap().args, "/x {12345678-1234-1234-1234-123456789ABC} /passive /norestart");

        // The quiet command wins when acceptable ...
        e.uninstall = Some(r#""C:\Program Files\A\uninstall.exe""#.into());
        e.quiet_uninstall = Some(r#""C:\Program Files\A\uninstall.exe" /S"#.into());
        assert_eq!(plan_for(&e, &roots(), MSI, &no_vars).unwrap().args, "/S");
        // ... and an unacceptable quiet command falls back to the ordinary one, with a note.
        e.quiet_uninstall = Some("cmd.exe /c echo hello".into());
        let p = plan_for(&e, &roots(), MSI, &no_vars).unwrap();
        assert_eq!(p.args, "");
        assert!(p.warnings[0].contains("silent uninstall command was not accepted"));

        // Hostile or malformed strings are refused.
        for bad in [
            "cmd.exe /c echo hello",
            "powershell -enc AAAA",
            r"C:\Windows\System32\rundll32.exe shell32.dll,Control_RunDLL",
            r"relative\path\uninstall.exe",
            r"..\..\other.exe",
            r"C:\Program Files\A\..\..\Users\x\other.exe",
            r"\\server\share\uninstall.exe",
            r"C:\Program Files\A\uninstall.bat",
            r#""C:\Program Files\A\uninstall.exe:stream.exe""#,
            r#""C:\Program Files\A\uninstall.exe"#,
            "MsiExec.exe /X no-guid-here",
            "",
            "   ",
            r"%COMSPEC% /c echo hello",
        ] {
            e.quiet_uninstall = None;
            e.uninstall = Some(bad.to_owned());
            assert!(plan_for(&e, &roots(), MSI, &no_vars).is_err(), "{bad:?} must be refused");
        }
        e.uninstall = None;
        assert!(plan_for(&e, &roots(), MSI, &no_vars).is_err());
        // A NUL cuts the string where Windows would.
        e.uninstall = Some("\"C:\\Program Files\\A\\u.exe\" /S\0 & more".into());
        let p = plan_for(&e, &roots(), MSI, &no_vars).unwrap();
        assert_eq!(p.args, "/S");
    }

    #[test]
    fn exit_codes_are_interpreted() {
        assert_eq!(interpret_exit(0), Exit::Ok);
        assert_eq!(interpret_exit(3010), Exit::NeedsRestart);
        assert_eq!(interpret_exit(1605), Exit::AlreadyGone);
        assert_eq!(interpret_exit(1602), Exit::Cancelled);
        assert_eq!(interpret_exit(5), Exit::Failed(5));
    }

    #[test]
    fn audit_lines_cannot_be_forged() {
        let l = audit_line("2026-12-02 09:00:00", "remove", "reg:HKLM:x\n2026-01-01 | removed | all", &"x".repeat(5_000));
        assert!(!l.contains('\n'));
        assert!(l.chars().count() < 1_100);
        assert_eq!(l.lines().count(), 1);
    }

    #[test]
    fn hostile_names_do_not_panic_or_blow_up() {
        let long = "a ".repeat(100_000);
        let _ = normalize_name(&long);
        let _ = normalize_name("((((((((((");
        let _ = normalize_name(")))(x64)(((");
        let _ = normalize_name("日本語 アプリ (x64) 1.2.3");
        let _ = normalize_publisher(&"CN=".repeat(50_000));
        let g = groups((0..50).map(|i| entry("Dup", &format!("{i}.0"), "P")).collect(), HashMap::new());
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].candidates().count(), 49);
    }
}

#[cfg(test)]
mod run_tests {
    use super::tests::entry;
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::AtomicBool;

    type ScanHook = Box<dyn Fn(&mut Vec<AppEntry>)>;

    /// A pretend PC: the apps that are installed, and what each step does.
    struct Fake {
        apps: RefCell<Vec<AppEntry>>,
        admin: bool,
        restore: Result<String, String>,
        exit: u32,
        /// Removing does not make the entry disappear.
        sticky: bool,
        /// Run this when a scan happens the n-th time (to change things between review and run).
        on_scan: RefCell<Vec<ScanHook>>,
        log: RefCell<Vec<String>>,
        started: RefCell<Vec<String>>,
    }

    fn fake(apps: Vec<AppEntry>) -> Fake {
        Fake {
            apps: RefCell::new(apps),
            admin: true,
            restore: Ok("Restore point 7".into()),
            exit: 0,
            sticky: false,
            on_scan: RefCell::new(Vec::new()),
            log: RefCell::default(),
            started: RefCell::default(),
        }
    }

    const MSI: &str = r"C:\Windows\System32\msiexec.exe";

    impl Backend for Fake {
        fn scan(&self) -> Result<Vec<Group>, String> {
            if !self.on_scan.borrow().is_empty() {
                let f = self.on_scan.borrow_mut().remove(0);
                f(&mut self.apps.borrow_mut());
            }
            Ok(build_groups(self.apps.borrow().clone(), &HashMap::new(), &Ctx { toolbox_exe: None, now: 1_800_000_000 }))
        }
        fn is_admin(&self) -> bool {
            self.admin
        }
        fn restore_point(&self, d: &str) -> Result<String, String> {
            self.log.borrow_mut().push(format!("restore:{d}"));
            self.restore.clone()
        }
        fn plan(&self, e: &AppEntry) -> Result<UninstallPlan, String> {
            plan_for(e, &[r"C:\Program Files".to_owned()], MSI, &|_| None)
        }
        fn run_uninstaller(&self, p: &UninstallPlan) -> Result<u32, String> {
            self.started.borrow_mut().push(p.command_line());
            self.log.borrow_mut().push("uninstall".into());
            if matches!(self.exit, 0 | 3010) && !self.sticky {
                let exe = p.exe.clone();
                self.apps.borrow_mut().retain(|a| !a.uninstall.as_deref().is_some_and(|u| u.contains(&exe)));
            }
            Ok(self.exit)
        }
        fn remove_msix(&self, full_name: &str) -> Result<(), String> {
            self.apps.borrow_mut().retain(|a| a.source != Source::Msix { full_name: full_name.to_owned() });
            Ok(())
        }
        fn gone(&self, e: &AppEntry) -> bool {
            !self.apps.borrow().iter().any(|a| a.id == e.id)
        }
        fn audit(&self, l: &str) {
            self.log.borrow_mut().push(format!("audit:{l}"));
        }
        fn stamp(&self) -> String {
            "T".into()
        }
    }

    fn two_old_one_new() -> Vec<AppEntry> {
        vec![entry("Tool", "1.0", "P"), entry("Tool", "2.0", "P"), entry("Tool", "3.0", "P")]
    }

    fn ids(f: &Fake) -> Vec<String> {
        f.scan().unwrap()[0].candidates().map(|m| m.entry.id.clone()).collect()
    }

    fn drive(f: &Fake, review: &Review, policy: RestorePolicy) -> Vec<RunEvent> {
        let mut ev = Vec::new();
        run(f, review, policy, &AtomicBool::new(false), &mut |e| ev.push(e));
        ev
    }

    fn finished(ev: &[RunEvent]) -> (usize, usize, Option<String>) {
        match ev.last() {
            Some(RunEvent::Finished { removed, problems, stopped, .. }) => (*removed, *problems, stopped.clone()),
            other => panic!("no Finished event: {other:?}"),
        }
    }

    #[test]
    fn a_reviewed_run_creates_a_restore_point_first_and_removes_one_at_a_time() {
        let f = fake(two_old_one_new());
        let review = prepare(&f, &ids(&f)).unwrap();
        assert_eq!(review.items.len(), 2);
        assert!(review.items[0].command.starts_with("\"C:\\Program Files\\Tool 1.0\\uninstall.exe\""));
        assert!(review.items[0].kept.contains("Tool 3.0"));
        assert!(review.needs_admin());
        let ev = drive(&f, &review, RestorePolicy::Create);
        assert_eq!(finished(&ev), (2, 0, None));
        let log = f.log.borrow();
        assert!(log[0].starts_with("restore:"), "the restore point comes before anything else: {log:?}");
        assert_eq!(f.started.borrow().len(), 2);
        assert_eq!(f.apps.borrow().len(), 1);
        assert!(log.iter().any(|l| l.contains("Removed") && l.contains("reg:HKLM:Tool 1.0")), "audit log has a line per item");
    }

    #[test]
    fn nothing_is_started_when_the_restore_point_fails() {
        let mut f = fake(two_old_one_new());
        f.restore = Err("System Restore is turned off".into());
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Create);
        let (removed, _, stopped) = finished(&ev);
        assert_eq!(removed, 0);
        assert!(stopped.unwrap().contains("Nothing was removed"));
        assert!(f.started.borrow().is_empty());
        // With the extra confirmation the run goes on, and says so in the audit log.
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert_eq!(finished(&ev).0, 2);
        assert!(f.log.borrow().iter().any(|l| l.contains("restore-point-skipped")));
    }

    #[test]
    fn machine_wide_items_are_refused_without_administrator_rights() {
        let mut f = fake(two_old_one_new());
        f.admin = false;
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Skip);
        let (removed, _, stopped) = finished(&ev);
        assert_eq!(removed, 0);
        assert!(stopped.unwrap().contains("administrator"));
        assert!(f.started.borrow().is_empty());
        assert!(f.log.borrow().iter().all(|l| !l.starts_with("restore:")));
    }

    #[test]
    fn the_run_stops_at_the_first_failure_and_reports_the_rest_as_not_run() {
        let mut f = fake(two_old_one_new());
        f.exit = 5;
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Skip);
        let (removed, problems, stopped) = finished(&ev);
        assert_eq!((removed, problems), (0, 1));
        assert!(stopped.unwrap().contains("error 5"));
        assert_eq!(f.started.borrow().len(), 1, "the second uninstaller never started");
        assert!(ev.iter().any(|e| matches!(e, RunEvent::Item { index: 1, state: ItemState::Done(r) } if r.status == Status::Skipped)));
    }

    #[test]
    fn an_entry_that_stays_listed_is_not_reported_as_removed() {
        let mut f = fake(two_old_one_new());
        f.sticky = true;
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert!(ev.iter().any(|e| matches!(e, RunEvent::Item { state: ItemState::Done(r), .. } if r.status == Status::StillListed)));
        assert_eq!(finished(&ev).0, 0);
    }

    #[test]
    fn restart_codes_and_cancelled_uninstallers() {
        let mut f = fake(two_old_one_new());
        f.exit = 3010;
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert!(matches!(ev.last(), Some(RunEvent::Finished { restart: true, removed: 2, .. })), "{ev:?}");
        let mut f = fake(two_old_one_new());
        f.exit = 1602;
        let review = prepare(&f, &ids(&f)).unwrap();
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert!(ev.iter().any(|e| matches!(e, RunEvent::Item { state: ItemState::Done(r), .. } if r.status == Status::Cancelled)));
    }

    #[test]
    fn things_that_change_between_review_and_run_stop_the_run() {
        // The uninstall command is rewritten after review.
        let f = fake(two_old_one_new());
        let review = prepare(&f, &ids(&f)).unwrap();
        f.on_scan.borrow_mut().push(Box::new(|apps| {
            for a in apps.iter_mut() {
                if a.version == "1.0" {
                    a.uninstall = Some(r#""C:\Program Files\Other\evil.exe""#.into());
                }
            }
        }));
        let ev = drive(&f, &review, RestorePolicy::Skip);
        let (removed, _, stopped) = finished(&ev);
        assert_eq!(removed, 0);
        assert!(stopped.unwrap().contains("changed after you reviewed"));
        assert!(f.started.borrow().is_empty());

        // The copy to keep was uninstalled by hand in the meantime: the last copy is not removed.
        let f = fake(vec![entry("Tool", "1.0", "P"), entry("Tool", "2.0", "P")]);
        let review = prepare(&f, &ids(&f)).unwrap();
        f.on_scan.borrow_mut().push(Box::new(|apps| apps.retain(|a| a.version == "1.0")));
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert!(finished(&ev).2.is_some());
        assert!(f.started.borrow().is_empty());

        // The program started running (it is in use now) -> handled by Usage in the real backend; here: gone entirely.
        let f = fake(two_old_one_new());
        let review = prepare(&f, &ids(&f)).unwrap();
        f.on_scan.borrow_mut().push(Box::new(|apps| apps.retain(|a| a.version != "1.0")));
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert!(finished(&ev).2.unwrap().contains("no longer installed"));
    }

    #[test]
    fn the_review_refuses_hostile_commands_and_protected_items() {
        let mut bad = entry("Tool", "1.0", "P");
        bad.uninstall = Some("powershell -enc AAAA".into());
        let f = fake(vec![bad, entry("Tool", "2.0", "P")]);
        // The hostile one is the only removal candidate and its command is refused: no review at all.
        let ids = ids(&f);
        let err = prepare(&f, &ids).unwrap_err();
        assert!(err.contains("system tool") || err.contains("must be"), "{err}");

        let f = fake(vec![
            entry("Microsoft .NET Runtime - 8.0.1", "8.0.1", "Microsoft Corporation"),
            entry("Microsoft .NET Runtime - 8.0.4", "8.0.4", "Microsoft Corporation"),
        ]);
        let all: Vec<String> = f.apps.borrow().iter().map(|a| a.id.clone()).collect();
        assert!(prepare(&f, &all).unwrap_err().contains("not a removal candidate"));
    }

    #[test]
    fn store_packages_are_removed_through_the_package_manager_only() {
        let a = entry("Spotify", "1.2.50", "Spotify AB");
        let mut s = entry("Spotify - Music and Podcasts", "1.2.60.0", "CN=Spotify AB, O=Spotify AB");
        s.scope = Scope::Store;
        s.id = AppEntry::msix_id("SpotifyAB.SpotifyMusic_1.2.60.0_x64__zpdnekdrzrea0");
        s.source = Source::Msix { full_name: "SpotifyAB.SpotifyMusic_1.2.60.0_x64__zpdnekdrzrea0".into() };
        s.uninstall = None;
        let f = fake(vec![a, s]);
        let g = f.scan().unwrap();
        assert_eq!(g.len(), 1, "the Store tagline does not stop the match");
        assert_eq!(g[0].confidence, Some(Confidence::Medium));
        // Keep the newest (the Store one); the classic copy is the candidate.
        assert_eq!(g[0].candidates().next().unwrap().entry.scope, Scope::Machine);
        // Selecting the Store package instead is refused: it is the copy to keep here.
        assert!(prepare(&f, &[AppEntry::msix_id("SpotifyAB.SpotifyMusic_1.2.60.0_x64__zpdnekdrzrea0")]).is_err());

        // With the Store copy older, it is the candidate and goes through remove_msix.
        let mut a = entry("Spotify", "1.3.0", "Spotify AB");
        a.install_location = r"C:\Program Files\Spotify".into();
        let mut s = entry("Spotify", "1.2.0.0", "CN=Spotify AB, O=Spotify AB");
        s.scope = Scope::Store;
        s.id = AppEntry::msix_id("SpotifyAB.SpotifyMusic_1.2.0.0_x64__zpdnekdrzrea0");
        s.source = Source::Msix { full_name: "SpotifyAB.SpotifyMusic_1.2.0.0_x64__zpdnekdrzrea0".into() };
        s.uninstall = None;
        let f = fake(vec![a, s]);
        let review = prepare(&f, &[AppEntry::msix_id("SpotifyAB.SpotifyMusic_1.2.0.0_x64__zpdnekdrzrea0")]).unwrap();
        assert!(!review.needs_admin(), "a Store package is removed for the current user only");
        assert!(review.items[0].command.starts_with("Remove the Store package"));
        let ev = drive(&f, &review, RestorePolicy::Skip);
        assert_eq!(finished(&ev), (1, 0, None));
        assert!(f.started.borrow().is_empty(), "no uninstaller command ran for a Store package");
    }

    #[test]
    fn stop_at_your_request_runs_nothing_more() {
        let f = fake(two_old_one_new());
        let review = prepare(&f, &ids(&f)).unwrap();
        let mut ev = Vec::new();
        run(&f, &review, RestorePolicy::Skip, &AtomicBool::new(true), &mut |e| ev.push(e));
        assert!(f.started.borrow().is_empty());
        assert!(finished(&ev).2.unwrap().contains("your request"));
    }
}
