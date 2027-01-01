//! Data types for the IT-management pages (Inventory, Software, Patches, Services, Event Logs,
//! Scheduled Tasks) plus the background-job plumbing they share.
//!
//! The Windows implementations live in `manage_win.rs`; the Linux preview uses `manage_demo.rs`.
//! Every load and every action runs on a worker thread; the UI thread only polls channels.

#![forbid(unsafe_code)]
// Some helpers are only called by the Windows implementation; the Linux preview build skips them.
#![cfg_attr(not(windows), allow(dead_code))]

use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui;

use crate::safety::{clip_text, valid_task_path};

#[cfg(not(windows))]
pub(crate) use crate::manage_demo as imp;
#[cfg(windows)]
pub(crate) use crate::manage_win as imp;

// ---------------------------------------------------------------------------------------------
// Background jobs
// ---------------------------------------------------------------------------------------------

/// A value loaded on a worker thread. `data` is `None` until the first load finishes.
pub struct Job<T> {
    rx: Option<Receiver<Result<T, String>>>,
    pub data: Option<Result<T, String>>,
    pub loaded_at: Option<String>,
    /// When the last load finished (for the cache TTL).
    pub loaded_instant: Option<std::time::Instant>,
    /// Bumped whenever `data` is replaced, so shared copies can tell when they are stale.
    generation: u64,
    shared: Option<(u64, std::rc::Rc<T>)>,
}

impl<T: Send + 'static> Default for Job<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn new() -> Self {
        Self { rx: None, data: None, loaded_at: None, loaded_instant: None, generation: 0, shared: None }
    }

    /// Starts a (re)load unless one is already running.
    pub fn start(&mut self, ctx: &egui::Context, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("the query failed unexpectedly".to_owned()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    /// Starts the first load if nothing has been loaded yet.
    pub fn ensure(&mut self, ctx: &egui::Context, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
        if self.data.is_none() {
            self.start(ctx, f);
        }
    }

    /// Like `ensure`, but also reloads in the background when the cached result is older than
    /// `ttl`. The old result stays on screen while the new one loads.
    pub fn ensure_ttl(&mut self, ctx: &egui::Context, ttl: std::time::Duration, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
        let stale = self.data.is_some() && self.loaded_instant.is_some_and(|t| t.elapsed() > ttl);
        if self.data.is_none() || (stale && self.rx.is_none()) {
            self.start(ctx, f);
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            if let Ok(r) = rx.try_recv() {
                self.data = Some(r);
                self.generation += 1;
                self.loaded_at = Some(crate::procs::local_time_label());
                self.loaded_instant = Some(std::time::Instant::now());
                self.rx = None;
            }
        }
    }

    /// Drops an in-flight receiver without writing `data`. A late worker result is ignored.
    pub fn abandon(&mut self) {
        self.rx = None;
    }

    /// Monotonic counter bumped whenever `data` is replaced. Used to bind Disk selections to a scan.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn loading(&self) -> bool {
        self.rx.is_some()
    }

    pub fn ok(&self) -> Option<&T> {
        self.data.as_ref().and_then(|r| r.as_ref().ok())
    }

    pub fn err(&self) -> Option<&str> {
        self.data.as_ref().and_then(|r| r.as_ref().err()).map(String::as_str)
    }
}

/// Which list to reload after an action finishes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reload {
    Nothing,
    Services,
    Tasks,
    Software,
    /// Wake the process sampler after a priority change.
    Processes,
    /// Wake the sampler and clear the process selection after a successful end-process.
    EndedProcess,
}

pub struct OpDone {
    pub message: String,
    pub ok: bool,
    pub reload: Reload,
}

/// Runs user-confirmed actions (service control, task changes, uninstall) off the UI thread.
pub struct Ops {
    tx: Sender<OpDone>,
    rx: Receiver<OpDone>,
    pub running: usize,
}

impl Ops {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, running: 0 }
    }

    pub fn run(&mut self, ctx: &egui::Context, reload: Reload, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.running += 1;
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("the action failed unexpectedly".to_owned()));
            let (message, ok) = match r {
                Ok(m) => (m, true),
                Err(e) => (e, false),
            };
            let _ = tx.send(OpDone { message, ok, reload });
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) -> Vec<OpDone> {
        let done: Vec<OpDone> = self.rx.try_iter().collect();
        self.running = self.running.saturating_sub(done.len());
        done
    }
}

// ---------------------------------------------------------------------------------------------
// Inventory
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct Inventory {
    /// Computer name, manufacturer, model, serial, ...
    pub system: Vec<(String, String)>,
    pub os: Vec<(String, String)>,
    pub cpu: Vec<(String, String)>,
    /// BIOS and motherboard.
    pub firmware: Vec<(String, String)>,
    pub mem_total: u64,
    pub mem_slots: Option<u32>,
    pub memory: Vec<MemModule>,
    pub disks: Vec<DiskInfo>,
    pub gpus: Vec<Gpu>,
    pub nics: Vec<Nic>,
    /// Which sources failed and what was used instead.
    pub notes: Vec<String>,
}

#[derive(Clone, Default, Debug)]
pub struct MemModule {
    pub slot: String,
    pub capacity: u64,
    pub speed_mhz: Option<u32>,
    pub manufacturer: String,
    pub part: String,
}

#[derive(Clone, Default, Debug)]
pub struct DiskInfo {
    pub model: String,
    pub size: u64,
    /// SSD / HDD / Unknown
    pub media: String,
    pub bus: String,
    /// Healthy / Warning / Unhealthy / Unknown (Storage Spaces health, else Win32_DiskDrive status)
    pub health: String,
}

#[derive(Clone, Default, Debug)]
pub struct Gpu {
    pub name: String,
    pub vram: Option<u64>,
    pub driver: String,
    pub resolution: String,
}

#[derive(Clone, Default, Debug)]
pub struct Nic {
    pub name: String,
    pub mac: String,
    pub ips: Vec<String>,
    pub gateway: Vec<String>,
    pub dns: Vec<String>,
    pub dhcp: bool,
}

impl Inventory {
    /// A value from one of the key/value sections, for summaries.
    pub fn get<'a>(section: &'a [(String, String)], key: &str) -> Option<&'a str> {
        section.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

// ---------------------------------------------------------------------------------------------
// Software
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct Program {
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// `YYYY-MM-DD`, or empty when unknown.
    pub installed: String,
    pub size_kb: Option<u64>,
    /// The registry `UninstallString` (a command line written by the installer).
    pub uninstall: Option<String>,
    /// Machine (64-bit) / Machine (32-bit) / Current user
    pub scope: &'static str,
}

// ---------------------------------------------------------------------------------------------
// Patches
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct Patch {
    pub kb: String,
    pub description: String,
    /// `YYYY-MM-DD`, or empty when Windows did not record it.
    pub installed: String,
    pub installed_by: String,
}

#[derive(Clone, Default, Debug)]
pub struct Patches {
    pub list: Vec<Patch>,
    /// Newest install date among the hotfixes.
    pub last_install: Option<String>,
    pub pending_reboot: bool,
}

// ---------------------------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    /// Running / Stopped / Start pending / ...
    pub state: String,
    /// Auto / Manual / Disabled / Boot / System
    pub start: String,
    pub account: String,
    pub path: String,
    pub description: String,
    /// Windows starts it when something needs it (a device, a network event, an RPC call), so a
    /// stopped state is normal. Read from the service's `TriggerInfo` registry key.
    pub trigger_start: bool,
    /// "Automatic (Delayed Start)": starts a couple of minutes after sign-in and may stop again.
    pub delayed: bool,
}

impl Service {
    /// True for a service that should be running all the time: Automatic, not delayed, not started
    /// on demand. Only these are worth a warning when they are stopped.
    pub fn should_be_running(&self) -> bool {
        self.start.eq_ignore_ascii_case("auto") && !self.delayed && !self.trigger_start
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SvcOp {
    Start,
    Stop,
    Restart,
}

impl SvcOp {
    pub fn label(self) -> &'static str {
        match self {
            SvcOp::Start => "Start",
            SvcOp::Stop => "Stop",
            SvcOp::Restart => "Restart",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartType {
    Automatic,
    Manual,
    Disabled,
}

impl StartType {
    pub fn label(self) -> &'static str {
        match self {
            StartType::Automatic => "Automatic",
            StartType::Manual => "Manual",
            StartType::Disabled => "Disabled",
        }
    }
}

/// Services this app never stops, restarts or reconfigures: stopping them can crash or lock up
/// Windows, or switch off its protection.
const CRITICAL_SERVICES: &[&str] = &[
    "rpcss",
    "rpceptmapper",
    "dcomlaunch",
    "lsm",
    "samss",
    "eventlog",
    "plugplay",
    "power",
    "profsvc",
    "schedule",
    "bfe",
    "mpssvc",
    "windefend",
    "wdnissvc",
    "securityhealthservice",
    "sense",
    "winmgmt",
    "cryptsvc",
    "dnscache",
    "nsi",
    "gpsvc",
    "brokerinfrastructure",
    "systemeventsbroker",
    "coremessagingregistrar",
    "staterepository",
    "lanmanworkstation",
    "audiosrv",
    "audioendpointbuilder",
    "netprofm",
    "nlasvc",
    "dhcp",
    "wscsvc",
    "keyiso",
    "vaultsvc",
    "usermanager",
    "trustedinstaller",
    "sgrmbroker",
    "appinfo",
    "wuauserv",
    "lanmanserver",
];

pub fn service_protected(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    CRITICAL_SERVICES.contains(&n.as_str())
}

// ---------------------------------------------------------------------------------------------
// Event logs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogName {
    System,
    Application,
    Security,
}

impl LogName {
    pub fn label(self) -> &'static str {
        match self {
            LogName::System => "System",
            LogName::Application => "Application",
            LogName::Security => "Security",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Range {
    Day,
    Week,
}

impl Range {
    pub fn label(self) -> &'static str {
        match self {
            Range::Day => "Last 24 hours",
            Range::Week => "Last 7 days",
        }
    }
    pub fn millis(self) -> u64 {
        match self {
            Range::Day => 86_400_000,
            Range::Week => 7 * 86_400_000,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Level {
    Critical,
    Error,
    Warning,
    /// Security log: failed logons, failed access checks and other audit failures.
    AuditFailure,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Critical => "Critical",
            Level::Error => "Error",
            Level::Warning => "Warning",
            Level::AuditFailure => "Audit failure",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub ts: i64,
    /// Local `YYYY-MM-DD HH:MM`.
    pub time: String,
    pub level: Level,
    pub source: String,
    pub id: u32,
    pub message: String,
}

/// The newest events of one log, at most this many.
pub const MAX_EVENTS: usize = 500;
/// More scheduled tasks than this are ignored (a real PC has a few hundred).
pub const MAX_TASKS: usize = 20_000;

/// XML 1.0 Char production — drop U+FFFE / U+FFFF and other gaps before parse so one bad
/// provider/message character cannot refuse the whole wevtutil batch.
fn is_xml10_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r')
        || ('\u{20}'..='\u{D7FF}').contains(&c)
        || ('\u{E000}'..='\u{FFFD}').contains(&c)
        || ('\u{10000}'..='\u{10FFFF}').contains(&c)
}

fn strip_non_xml10_chars(s: &str) -> String {
    s.chars().filter(|&c| is_xml10_char(c)).collect()
}

/// Parses `wevtutil qe ... /f:RenderedXml` output (a sequence of `<Event>` elements).
pub fn parse_events(xml: &str, security: bool) -> Result<Vec<Event>, String> {
    let cleaned = strip_non_xml10_chars(xml.trim_start_matches('\u{feff}'));
    let wrapped = format!("<Events>{cleaned}</Events>");
    // No DTDs (so no entity tricks) and a cap on the number of nodes.
    let opts = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 2_000_000, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(&wrapped, opts).map_err(|e| format!("could not read the event log output: {e}"))?;
    let mut out = Vec::new();
    fn child<'a, 'i>(parent: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
        parent.children().find(|n| n.has_tag_name(name))
    }
    for ev in doc.root_element().children().filter(|n| n.has_tag_name("Event")).take(MAX_EVENTS * 2) {
        let Some(sys) = child(ev, "System") else { continue };
        let source = clip_text(child(sys, "Provider").and_then(|p| p.attribute("Name")).unwrap_or(""), 200);
        let id = child(sys, "EventID").and_then(|n| n.text()).and_then(|t| t.trim().parse().ok()).unwrap_or(0);
        let lvl = child(sys, "Level").and_then(|n| n.text()).and_then(|t| t.trim().parse::<u8>().ok()).unwrap_or(0);
        let when = child(sys, "TimeCreated").and_then(|n| n.attribute("SystemTime")).unwrap_or("");
        let level = if security {
            Level::AuditFailure
        } else {
            match lvl {
                1 => Level::Critical,
                2 => Level::Error,
                _ => Level::Warning,
            }
        };
        let message = child(ev, "RenderingInfo")
            .and_then(|r| child(r, "Message"))
            .and_then(|m| m.text())
            .map(|m| clip_text(&m.split_whitespace().collect::<Vec<_>>().join(" "), 4000))
            .unwrap_or_default();
        let ts = parse_iso_utc(when).unwrap_or(0);
        out.push(Event { ts, time: crate::cmd::local_stamp(ts), level, source, id, message });
    }
    Ok(out)
}

/// `2026-12-01T20:47:02.1234567Z` -> Unix seconds. Out-of-range parts give `None`.
pub fn parse_iso_utc(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let time = time.trim_end_matches('Z');
    let mut t = time.split(':');
    let h = t.next()?.parse::<i64>().ok()?;
    let mi = t.next()?.parse::<i64>().ok()?;
    let se = t.next().and_then(|s| s.split('.').next()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    crate::cmd::checked_unix(y, mo, da, h, mi, se)
}

// ---------------------------------------------------------------------------------------------
// Crashes and reliability (v0.8.3)
// ---------------------------------------------------------------------------------------------

/// One Windows Error Reporting report (`Report.wer`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WerReport {
    pub time: i64,
    /// `APPCRASH`, `AppHangB1`, `BlueScreen`, ...
    pub kind: String,
    pub app: String,
    pub version: String,
    pub module: String,
    pub code: String,
    /// The first few signature values, for report types this app does not know.
    pub other: String,
}

/// One row of the Reliability Monitor history (`Win32_ReliabilityRecords`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reliability {
    /// Local `YYYY-MM-DD HH:MM`.
    pub time: String,
    pub source: String,
    pub product: String,
    pub message: String,
}

/// Everything the crash analyzer reads. Read-only.
#[derive(Clone, Debug, Default)]
pub struct CrashData {
    /// App crash / hang / WER events (Application log) and unexpected shutdown / blue screen
    /// events (System log), newest first.
    pub events: Vec<Event>,
    pub wer: Vec<WerReport>,
    pub reliability: Vec<Reliability>,
    /// Sources that could not be read, and why.
    pub notes: Vec<String>,
}

/// `Report.wer` is UTF-16 LE with a byte-order mark; accept UTF-8 too.
pub fn decode_wer(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Windows FILETIME (100 ns ticks since 1601) as text -> Unix seconds.
pub fn filetime_to_unix(s: &str) -> Option<i64> {
    let t: i64 = s.trim().parse().ok()?;
    let secs = t / 10_000_000 - 11_644_473_600;
    (0..253_402_300_799).contains(&secs).then_some(secs)
}

/// Reads the interesting lines of a `Report.wer`. Returns `None` when it has no event type.
pub fn parse_wer(text: &str) -> Option<WerReport> {
    let mut kv: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut names: std::collections::HashMap<usize, &str> = std::collections::HashMap::new();
    let mut values: std::collections::HashMap<usize, &str> = std::collections::HashMap::new();
    for line in text.lines().take(2_000) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if let Some(rest) = k.strip_prefix("Sig[") {
            if let Some((idx, field)) = rest.split_once("].") {
                if let Ok(i) = idx.parse::<usize>() {
                    match field {
                        "Name" => names.insert(i, v),
                        "Value" => values.insert(i, v),
                        _ => None,
                    };
                }
            }
        } else {
            kv.entry(k).or_insert(v);
        }
    }
    let kind = clip_text(kv.get("EventType")?, 40);
    let sig = |name: &str| -> String {
        names
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(name))
            .and_then(|(i, _)| values.get(i))
            .map(|v| clip_text(v, 120))
            .unwrap_or_default()
    };
    let app = {
        let a = sig("Application Name");
        if a.is_empty() {
            clip_text(kv.get("AppName").or_else(|| kv.get("NsAppName")).copied().unwrap_or(""), 120)
        } else {
            a
        }
    };
    let (module, code) = (sig("Fault Module Name"), sig("Exception Code"));
    let mut other = String::new();
    if module.is_empty() && code.is_empty() {
        let mut idx: Vec<usize> = names.keys().copied().collect();
        idx.sort_unstable();
        for i in idx.into_iter().take(5) {
            if let Some(v) = values.get(&i) {
                other.push_str(&format!("{}={} ", clip_text(names[&i], 30), clip_text(v, 40)));
            }
        }
    }
    Some(WerReport {
        time: kv.get("EventTime").and_then(|t| filetime_to_unix(t)).unwrap_or(0),
        kind,
        app,
        version: sig("Application Version"),
        module,
        code,
        other: other.trim().to_owned(),
    })
}

// ---------------------------------------------------------------------------------------------
// Scheduled tasks
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct Task {
    /// Full path such as `\Microsoft\Windows\Defrag\ScheduledDefrag`.
    pub path: String,
    pub status: String,
    pub next_run: String,
    pub last_run: String,
    pub last_result: String,
    pub author: String,
    /// Program path only (resolve-or-redact); never raw Task To Run with arguments.
    pub action: crate::autoruns::SanitizedProgram,
    pub run_as: String,
    pub enabled: bool,
    /// Why this task deserves a look (runs from Temp, AppData or Downloads).
    pub flag: Option<&'static str>,
}

impl Task {
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or(&self.path)
    }
    pub fn folder(&self) -> &str {
        match self.path.rfind('\\') {
            Some(0) | None => "\\",
            Some(i) => &self.path[..i],
        }
    }
    pub fn is_microsoft(&self) -> bool {
        self.path.to_ascii_lowercase().starts_with("\\microsoft\\")
    }
}

/// Windows tasks that keep updates and security protection working. The app refuses to disable
/// them (enabling is always allowed).
const PROTECTED_TASK_PREFIXES: &[&str] = &[
    "\\microsoft\\windows\\windows defender\\",
    "\\microsoft\\windows\\windowsupdate\\",
    "\\microsoft\\windows\\updateorchestrator\\",
    "\\microsoft\\windows\\waasmedic\\",
    "\\microsoft\\windows\\servicing\\",
    "\\microsoft\\windows\\time synchronization\\",
    "\\microsoft\\windows\\data integrity scan\\",
];

pub fn task_protected(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    PROTECTED_TASK_PREFIXES.iter().any(|x| p.starts_with(x))
}

pub fn task_flag(action: &str) -> Option<&'static str> {
    let a = action.to_ascii_lowercase();
    if a.contains("\\temp\\") || a.contains("%temp%") || a.contains("%tmp%") {
        Some("Runs from a Temp folder")
    } else if a.contains("\\downloads\\") {
        Some("Runs from Downloads")
    } else if a.contains("\\appdata\\") || a.contains("%appdata%") || a.contains("%localappdata%") {
        Some("Runs from AppData")
    } else {
        None
    }
}

/// Parses `schtasks /query /fo csv /v`. Columns are read by position because the header text is
/// localised: 1 TaskName, 2 Next Run Time, 3 Status, 5 Last Run Time, 6 Last Result, 7 Author,
/// 8 Task To Run, 11 Scheduled Task State, 14 Run As User. Tasks with several triggers appear
/// once per trigger; only the first row is kept.
pub fn parse_schtasks_csv(text: &str) -> Vec<Task> {
    let mut rdr = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut header_name: Option<String> = None;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for rec in rdr.records().flatten() {
        let col = |i: usize| clip_text(rec.get(i).unwrap_or("").trim(), 2000);
        if rec.len() < 15 {
            continue;
        }
        // The task path is kept exactly as written (never "cleaned"): it is later passed to
        // schtasks, and a cleaned name could point at a different task. Odd names are skipped.
        let name = rec.get(1).unwrap_or("").trim().to_owned();
        match &header_name {
            None => {
                header_name = Some(name);
                continue;
            }
            Some(h) if *h == name => continue, // header repeated per folder
            _ => {}
        }
        if !valid_task_path(&name) || !seen.insert(name.clone()) {
            continue;
        }
        if out.len() >= MAX_TASKS {
            break;
        }
        let raw_action = col(8);
        let state = col(11).to_ascii_lowercase();
        let status = col(3);
        // Flag from the raw action (Temp/AppData may appear only in arguments); store program only.
        let flag = task_flag(&raw_action);
        let action = crate::autoruns::SanitizedProgram::from_command(&raw_action);
        out.push(Task {
            flag,
            path: name,
            enabled: !(state.contains("disabled") || status.eq_ignore_ascii_case("disabled")),
            status,
            next_run: col(2),
            last_run: col(5),
            last_result: col(6),
            author: col(7),
            action,
            run_as: col(14),
        });
    }
    out.sort_by(|a, b| b.flag.is_some().cmp(&a.flag.is_some()).then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase())));
    out
}

impl<T: Clone> Job<T> {
    /// Shared handle to the loaded value. The value is copied once per load, not once per frame,
    /// so pages can hold it while drawing and still change `self`.
    pub fn ok_rc(&mut self) -> Option<std::rc::Rc<T>> {
        let Some(ok) = self.data.as_ref().and_then(|r| r.as_ref().ok()) else {
            self.shared = None;
            return None;
        };
        if !matches!(&self.shared, Some((g, _)) if *g == self.generation) {
            self.shared = Some((self.generation, std::rc::Rc::new(ok.clone())));
        }
        self.shared.as_ref().map(|(_, v)| v.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_report_is_read_from_utf16() {
        let text = "Version=1\r\nEventType=APPCRASH\r\nEventTime=134090000000000000\r\nAppName=Microsoft Teams\r\nSig[0].Name=Application Name\r\nSig[0].Value=Teams.exe\r\nSig[1].Name=Application Version\r\nSig[1].Value=24295.605\r\nSig[3].Name=Fault Module Name\r\nSig[3].Value=ntdll.dll\r\nSig[6].Name=Exception Code\r\nSig[6].Value=c0000005\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let r = parse_wer(&decode_wer(&bytes)).expect("report");
        assert_eq!(
            (r.kind.as_str(), r.app.as_str(), r.module.as_str(), r.code.as_str(), r.version.as_str()),
            ("APPCRASH", "Teams.exe", "ntdll.dll", "c0000005", "24295.605")
        );
        assert!(r.time > 1_700_000_000 && r.time < 2_000_000_000, "{}", r.time);
        assert!(parse_wer("no equals sign here").is_none());
        assert!(parse_wer("EventTime=1\n").is_none(), "needs an EventType");
    }

    #[test]
    fn wer_unknown_kinds_keep_their_first_signature_values() {
        let r =
            parse_wer("EventType=LiveKernelEvent\nSig[0].Name=Code\nSig[0].Value=141\nSig[1].Name=Parameter 1\nSig[1].Value=ffffa40a\n")
                .unwrap();
        assert!(r.module.is_empty() && r.other.contains("Code=141"), "{r:?}");
        assert_eq!(filetime_to_unix("0"), None);
        assert_eq!(filetime_to_unix("-5"), None);
        assert_eq!(filetime_to_unix("116444736000000000"), Some(0));
    }

    #[test]
    fn schtasks_csv() {
        let csv = "\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Updater\",\"12/2/2026 9:00:00 AM\",\"Ready\",\"Interactive only\",\"12/1/2026 9:00:00 AM\",\"0\",\"PC\\bob\",\"C:\\Users\\bob\\AppData\\Local\\Temp\\x.exe\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"bob\"\n\
\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Microsoft\\Windows\\Defrag\\ScheduledDefrag\",\"N/A\",\"Disabled\",\"\",\"\",\"0\",\"Microsoft\",\"%windir%\\system32\\defrag.exe -c\",\"\",\"\",\"Disabled\",\"\",\"\",\"SYSTEM\"\n";
        let t = parse_schtasks_csv(csv);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].name(), "Updater");
        assert_eq!(t[0].flag, Some("Runs from a Temp folder"));
        // Resolve-or-redact: full path only when the file exists; else placeholder (+ safe basename).
        assert!(
            t[0].action.contains(crate::autoruns::UNRESOLVED_PROGRAM) || t[0].action.to_ascii_lowercase().ends_with("x.exe"),
            "{}",
            t[0].action
        );
        assert!(!t[0].action.contains("--"), "action must not keep args: {}", t[0].action);
        assert!(!t[1].enabled);
        assert_eq!(t[1].folder(), "\\Microsoft\\Windows\\Defrag");
        assert!(!t[1].action.contains("-c"), "task args must not remain: {}", t[1].action);
    }

    #[test]
    fn protected_tasks() {
        assert!(task_protected("\\Microsoft\\Windows\\Windows Defender\\Windows Defender Scheduled Scan"));
        assert!(task_protected("\\MICROSOFT\\WINDOWS\\WindowsUpdate\\Scheduled Start"));
        assert!(!task_protected("\\Vendor\\Updater"));
        assert!(!task_protected("\\Microsoft\\Windows\\WindowsUpdateEvil"), "whole folder names only");
    }

    #[test]
    fn iso_dates_are_range_checked() {
        assert_eq!(parse_iso_utc("2026-12-01T20:47:02.1234567Z"), Some(1_796_158_022));
        assert_eq!(parse_iso_utc("9223372036854775807-01-01T00:00:00Z"), None);
        assert_eq!(parse_iso_utc("2026-13-45T99:99:99Z"), None);
        assert_eq!(parse_iso_utc("-2026-01-01T00:00:00Z"), None);
        assert_eq!(parse_iso_utc("garbage"), None);
        assert_eq!(parse_iso_utc("T"), None);
    }

    #[test]
    fn malformed_event_xml_is_an_error_not_a_panic() {
        for bad in [
            "<Event><System>",
            "<Event></Wrong>",
            "\u{0}\u{1}<<<>>>",
            "<!DOCTYPE x [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]><Event>&b;</Event>",
            "<Event><System><EventID>99999999999999999999</EventID><Level>-1</Level><TimeCreated SystemTime=\"x\"/></System></Event>",
        ] {
            // Either an error or a harmless row; never a panic.
            let _ = parse_events(bad, false);
        }
        assert!(parse_events("<!DOCTYPE x [<!ENTITY a \"aaaa\">]><Event>&a;</Event>", false).is_err(), "DTDs are refused");
        // Out-of-range ids and levels fall back to defaults.
        let e = parse_events(
            "<Event><System><EventID>99999999999999999999</EventID><Level>300</Level><Provider Name=\"P\"/></System></Event>",
            false,
        )
        .unwrap();
        assert_eq!(e[0].id, 0);
        assert_eq!(e[0].level, Level::Warning);
    }

    #[test]
    fn event_text_is_cleaned_and_limited() {
        let xml = format!(
            "<Event><System><Provider Name=\"A\u{202E}B\"/><EventID>1</EventID><Level>2</Level><TimeCreated SystemTime=\"2026-12-01T00:00:00Z\"/></System><RenderingInfo><Message>{}</Message></RenderingInfo></Event>",
            "x".repeat(50_000)
        );
        let e = parse_events(&xml, false).unwrap();
        assert_eq!(e[0].source, "A B");
        assert!(e[0].message.len() <= 4000);
    }

    /// CI seed from `fuzz_events_wellformed` on `de141f0`: provider `"\u{fffe}"` is not an XML 1.0
    /// Char. Strip it so the event still parses; do not refuse the whole batch.
    #[test]
    fn event_xml_noncharacter_fffe_in_provider_is_stripped() {
        let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name=\"\u{fffe}\"/><EventID>0</EventID><Level>0</Level><TimeCreated SystemTime=\"0000-00-00T00:00:00.0Z\"/></System><RenderingInfo Culture='en-US'><Message></Message></RenderingInfo></Event>";
        let e = parse_events(xml, false).expect("U+FFFE must not refuse well-tagged event XML");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].id, 0);
        assert!(e[0].source.is_empty() || !e[0].source.contains('\u{fffe}'));
    }

    #[test]
    fn malformed_schtasks_csv_does_not_panic() {
        for bad in ["", "\"", "\"a\",\"b", "a,b,c\n\n,,,", &"\"x\",".repeat(10_000), "\"\\ok\"\n"] {
            let _ = parse_schtasks_csv(bad);
        }
        // A task path with control characters or a quote is skipped, never offered for changes.
        let row = |name: &str| {
            format!("\"PC\",\"{name}\",\"\",\"Ready\",\"\",\"\",\"0\",\"a\",\"x.exe\",\"\",\"\",\"Enabled\",\"\",\"\",\"u\"\n")
        };
        let hdr = row("TaskName");
        let csv = format!("{hdr}{}{}{}", row("\\Good"), row("\\Bad\u{0007}"), row("\\a/b"));
        let t = parse_schtasks_csv(&csv);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].path, "\\Good");
    }

    #[test]
    fn events_xml() {
        let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Disk'/><EventID>153</EventID><Level>3</Level><TimeCreated SystemTime='2026-12-01T20:47:02.1234567Z'/></System><RenderingInfo Culture='en-US'><Message>The IO operation\n  was retried.</Message></RenderingInfo></Event>";
        let e = parse_events(xml, false).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].source, "Disk");
        assert_eq!(e[0].id, 153);
        assert_eq!(e[0].level, Level::Warning);
        assert_eq!(e[0].message, "The IO operation was retried.");
        assert_eq!(parse_iso_utc("1970-01-02T00:00:01Z"), Some(86_401));
    }
}
