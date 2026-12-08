//! Self-healing (v0.9.4): the decisions. Health checks look at real data (services, Ollama, disk,
//! processes, GPU temperature, settings and index files, the app's own last exit); a small
//! allow-list of fixes can put things right; each fix has a mode (Off / Ask me / Fix
//! automatically), a cooldown and a retry limit; everything is written to a log.
//!
//! This file is plain logic with no calls into Windows, so every rule is unit-tested. The parts
//! that touch the system (reading services, starting Ollama, deleting temp files) are in
//! `heal_ops.rs`; the page is `heal_page.rs`; the crash watchdog is `watchdog.rs`.
//!
//! Security model, unchanged: no shell and no command strings; nothing runs elevated; a fix can only
//! be one of the `Fix` variants below (an allow-list checked again where it runs); text that came
//! from the PC (process or service names, log lines) is data and is fenced before a model sees it.

#![forbid(unsafe_code)]
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manage::Service;
use crate::procs::{DiskRow, ProcRow};

// ---------------------------------------------------------------------------------------------
// Checks, fixes, modes
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Check {
    Services,
    Ollama,
    Disk,
    Hog,
    GpuTemp,
    Config,
    Index,
    Crash,
    Battery,
}

impl Check {
    pub const ALL: [Check; 9] = [
        Check::Services,
        Check::Ollama,
        Check::Disk,
        Check::Hog,
        Check::GpuTemp,
        Check::Battery,
        Check::Config,
        Check::Index,
        Check::Crash,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Check::Services => "services",
            Check::Ollama => "ollama",
            Check::Disk => "disk",
            Check::Hog => "hog",
            Check::GpuTemp => "gpu_temp",
            Check::Config => "config",
            Check::Index => "index",
            Check::Crash => "crash",
            Check::Battery => "battery",
        }
    }

    pub fn from_id(s: &str) -> Option<Check> {
        Check::ALL.into_iter().find(|c| c.id() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            Check::Services => "Stopped Windows services",
            Check::Ollama => "Ollama (local AI)",
            Check::Disk => "Free space on the system drive",
            Check::Hog => "A program hogging the PC",
            Check::GpuTemp => "GPU temperature",
            Check::Config => "Settings files",
            Check::Index => "Know my PC index",
            Check::Crash => "This app's own crashes",
            Check::Battery => "Battery",
        }
    }

    /// True when a fix exists that the owner can switch on.
    pub fn has_fix(self) -> bool {
        !matches!(self, Check::GpuTemp | Check::Crash | Check::Battery)
    }

    /// The default mode: only fixes that are clearly safe and undoable run by themselves.
    pub fn default_mode(self) -> Mode {
        match self {
            // Restarting Ollama, lowering a priority and restoring a damaged settings file (the damaged copy is kept)
            // are undoable and need no rights.
            Check::Ollama | Check::Hog | Check::Config => Mode::Auto,
            // Starting a service usually needs administrator rights; clearing temp files cannot be undone;
            // swapping the index is a bigger change.
            Check::Services | Check::Disk | Check::Index => Mode::Ask,
            // Nothing to fix: the page only tells you.
            Check::GpuTemp | Check::Crash | Check::Battery => Mode::Ask,
        }
    }

    /// Per-fix limits so nothing can loop.
    pub fn limits(self) -> Limits {
        match self {
            Check::Ollama => Limits { cooldown_secs: 10 * 60, max_tries: 3, window_secs: 6 * 3600 },
            Check::Services => Limits { cooldown_secs: 15 * 60, max_tries: 3, window_secs: 6 * 3600 },
            Check::Hog => Limits { cooldown_secs: 60 * 60, max_tries: 2, window_secs: 6 * 3600 },
            Check::Disk => Limits { cooldown_secs: 24 * 3600, max_tries: 2, window_secs: 48 * 3600 },
            Check::Config | Check::Index => Limits { cooldown_secs: 3600, max_tries: 2, window_secs: 24 * 3600 },
            Check::GpuTemp | Check::Crash | Check::Battery => Limits { cooldown_secs: 3600, max_tries: 1, window_secs: 3600 },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Off,
    #[default]
    Ask,
    Auto,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Off => "Off",
            Mode::Ask => "Ask me",
            Mode::Auto => "Fix automatically",
        }
    }
}

/// The only things self-healing can ever do. Each variant is tied to one check (`allowed`) and is
/// re-validated where it runs.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Fix {
    /// Start one stopped, automatic, non-protected service.
    StartService(String),
    /// Start Ollama from its normal install folder, as the user.
    StartOllama,
    /// Set one process to Below normal priority (identity checked by its start time).
    LowerPriority { pid: u32, name: String, created: Option<u64> },
    /// Delete app leftovers and user temp files older than 7 days.
    CleanTemp,
    /// Put the newest readable backup of one settings file back (the damaged copy is kept).
    RestoreSettings(String),
    /// Put the last-good index back (the damaged one is kept).
    RestoreIndex,
}

impl Fix {
    pub fn check(&self) -> Check {
        match self {
            Fix::StartService(_) => Check::Services,
            Fix::StartOllama => Check::Ollama,
            Fix::LowerPriority { .. } => Check::Hog,
            Fix::CleanTemp => Check::Disk,
            Fix::RestoreSettings(_) => Check::Config,
            Fix::RestoreIndex => Check::Index,
        }
    }

    /// Plain words for the button and the log.
    pub fn verb(&self) -> String {
        match self {
            Fix::StartService(n) => format!("start the service {n}"),
            Fix::StartOllama => "start Ollama".to_owned(),
            Fix::LowerPriority { name, .. } => format!("lower the priority of {name}"),
            Fix::CleanTemp => "clear old temporary files".to_owned(),
            Fix::RestoreSettings(n) => format!("restore {n} from the last good backup"),
            Fix::RestoreIndex => "restore the Know my PC index from the last good backup".to_owned(),
        }
    }
}

/// The allow-list: which fix may be attached to which check. Anything else is refused.
pub fn allowed(check: Check, fix: &Fix) -> bool {
    fix.check() == check
        && match fix {
            Fix::StartService(n) => crate::safety::valid_service_name(n) && !crate::manage::service_protected(n),
            Fix::LowerPriority { pid, name, .. } => {
                crate::agents::valid_process_name(name) && crate::procs::protection(*pid, name) == crate::procs::Protection::None
            }
            Fix::RestoreSettings(n) => SETTINGS_FILES.iter().any(|(f, _)| f == n),
            Fix::StartOllama | Fix::CleanTemp | Fix::RestoreIndex => true,
        }
}

/// The small settings files that are checked, and backed up. (File name, folder).
pub const SETTINGS_FILES: [(&str, Folder); 4] = [
    ("know.json", Folder::Config),
    ("providers.json", Folder::Agents),
    ("config.json", Folder::Trainer),
    ("self-healing.json", Folder::Config),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    Config,
    Agents,
    Trainer,
}

pub fn settings_path(name: &str) -> Option<PathBuf> {
    let (_, f) = SETTINGS_FILES.iter().find(|(n, _)| *n == name)?;
    let base = crate::cmd::app_config_dir();
    Some(match f {
        Folder::Config => base.join(name),
        Folder::Agents => base.join("agents").join(name),
        Folder::Trainer => base.join("trainer").join(name),
    })
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HealSettings {
    pub enabled: bool,
    pub interval_min: u32,
    pub modes: BTreeMap<String, Mode>,
    /// A process counts as a hog above this share of the whole CPU ...
    pub hog_cpu_pct: u32,
    /// ... or above this much memory ...
    pub hog_mem_gb: u32,
    /// ... for this long.
    pub hog_minutes: u32,
    /// Low disk space: below this many GB free, or below this percent free.
    pub disk_min_gb: u32,
    pub disk_min_pct: u32,
    /// Services the owner told it to leave alone.
    pub ignore_services: Vec<String>,
    /// The helper that relaunches the app after a crash.
    pub watchdog: bool,
}

impl Default for HealSettings {
    fn default() -> Self {
        HealSettings {
            enabled: true,
            interval_min: 5,
            modes: BTreeMap::new(),
            hog_cpu_pct: 70,
            hog_mem_gb: 6,
            hog_minutes: 10,
            disk_min_gb: 10,
            disk_min_pct: 10,
            ignore_services: Vec::new(),
            watchdog: true,
        }
    }
}

impl HealSettings {
    pub fn mode(&self, c: Check) -> Mode {
        let m = self.modes.get(c.id()).copied().unwrap_or_else(|| c.default_mode());
        // A check with nothing to fix cannot be set to fix automatically.
        if !c.has_fix() && m == Mode::Auto {
            Mode::Ask
        } else {
            m
        }
    }

    pub fn set_mode(&mut self, c: Check, m: Mode) {
        self.modes.insert(c.id().to_owned(), m);
    }

    /// Brings every value into its safe range (a hand-edited file cannot make it loop or go silent).
    pub fn clamped(mut self) -> HealSettings {
        self.interval_min = self.interval_min.clamp(1, 120);
        self.hog_cpu_pct = self.hog_cpu_pct.clamp(30, 100);
        self.hog_mem_gb = self.hog_mem_gb.clamp(1, 512);
        self.hog_minutes = self.hog_minutes.clamp(2, 240);
        self.disk_min_gb = self.disk_min_gb.clamp(1, 1000);
        self.disk_min_pct = self.disk_min_pct.clamp(1, 50);
        self.modes.retain(|k, _| Check::from_id(k).is_some());
        self.ignore_services.retain(|s| crate::safety::valid_service_name(s));
        self.ignore_services.sort();
        self.ignore_services.dedup();
        self.ignore_services.truncate(200);
        self
    }

    pub fn load() -> HealSettings {
        settings_path("self-healing.json")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<HealSettings>(&t).ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = settings_path("self-healing.json").ok_or("no settings folder")?;
        let text = serde_json::to_string_pretty(&self.clone().clamped()).map_err(|e| e.to_string())?;
        crate::agents::write_atomic(&p, &text)
    }
}

// ---------------------------------------------------------------------------------------------
// Findings
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Sev {
    Warn,
    Bad,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Finding {
    pub check: Check,
    /// Stable identity, so the same problem is not reported twice.
    pub key: String,
    pub sev: Sev,
    /// Short, for the timeline: "Ollama stopped".
    pub short: String,
    /// One or two plain sentences.
    pub detail: String,
    pub fix: Option<Fix>,
}

/// Findings from services: automatic services that were running at an earlier check and are
/// stopped now. Only services that should run all the time are looked at: Automatic, not
/// "Delayed Start" and not started on demand by a trigger (AppX Deployment Service, Biometric
/// Service and WAP Push start and stop by design, which used to raise a false alarm every few
/// minutes). A service that was never seen running is left alone as well.
pub fn eval_services(list: &[Service], was_running: &HashSet<String>, ignore: &[String]) -> Vec<Finding> {
    let mut out = Vec::new();
    for s in list {
        if !s.state.eq_ignore_ascii_case("stopped") || !s.should_be_running() {
            continue;
        }
        if !was_running.contains(&s.name.to_ascii_lowercase()) {
            continue;
        }
        if ignore.iter().any(|i| i.eq_ignore_ascii_case(&s.name)) {
            continue;
        }
        let fix = Fix::StartService(s.name.clone());
        if !allowed(Check::Services, &fix) {
            continue; // invalid or protected: never offered
        }
        out.push(Finding {
            check: Check::Services,
            key: format!("service:{}", s.name.to_ascii_lowercase()),
            sev: Sev::Warn,
            short: format!("{} stopped", crate::safety::clip_text(if s.display.is_empty() { &s.name } else { &s.display }, 60)),
            detail: format!(
                "The service “{}” is set to run all the time (Automatic, not on demand) and was running earlier, but it is stopped now.",
                crate::safety::clip_text(if s.display.is_empty() { &s.name } else { &s.display }, 80)
            ),
            fix: Some(fix),
        });
    }
    out
}

/// The set of automatic services that are running now (remembered for the next check).
pub fn running_set(list: &[Service]) -> HashSet<String> {
    list.iter().filter(|s| s.state.eq_ignore_ascii_case("running")).map(|s| s.name.to_ascii_lowercase()).collect()
}

/// Ollama: only when it is installed, and only after two failed checks in a row.
pub fn eval_ollama(installed: bool, responding: bool, fails_in_a_row: u32) -> Option<Finding> {
    if !installed || responding || fails_in_a_row < 2 {
        return None;
    }
    Some(Finding {
        check: Check::Ollama,
        key: "ollama".to_owned(),
        sev: Sev::Bad,
        short: "Ollama stopped".to_owned(),
        detail: "Ollama is installed but is not answering on this PC (127.0.0.1:11434), so Chat, Know my PC and agents cannot use a local model."
            .to_owned(),
        fix: Some(Fix::StartOllama),
    })
}

pub fn eval_disk(rows: &[DiskRow], system_drive: &str, s: &HealSettings, preview: Option<(usize, u64)>) -> Option<Finding> {
    let row =
        rows.iter().find(|r| r.mount.to_ascii_uppercase().starts_with(&system_drive.to_ascii_uppercase())).or_else(|| rows.first())?;
    if row.total == 0 {
        return None;
    }
    let gb = row.free as f64 / 1_073_741_824.0;
    let pct = row.free as f64 * 100.0 / row.total as f64;
    if gb >= f64::from(s.disk_min_gb) && pct >= f64::from(s.disk_min_pct) {
        return None;
    }
    let mut detail = format!(
        "{} has {gb:.1} GB free ({pct:.0}% of {:.0} GB). Windows and your programs slow down and updates fail when it gets this full.",
        row.mount.trim_end_matches('\\'),
        row.total as f64 / 1_073_741_824.0
    );
    if let Some((files, bytes)) = preview {
        detail.push_str(&format!(
            " Old temporary files could free about {} ({} files that have not been touched for 7 days).",
            crate::procs::fmt_bytes(bytes),
            files
        ));
    }
    Some(Finding {
        check: Check::Disk,
        key: format!("disk:{}", row.mount.to_ascii_lowercase()),
        sev: if gb < 3.0 || pct < 3.0 { Sev::Bad } else { Sev::Warn },
        short: format!("{} is nearly full", row.mount.trim_end_matches('\\')),
        detail,
        fix: Some(Fix::CleanTemp),
    })
}

/// Follows processes that stay above a limit. Pure: time is passed in.
#[derive(Default)]
pub struct HogTracker {
    /// (pid, name) -> (first seen above the limit, kind, start time of that process)
    seen: HashMap<(u32, String), (i64, HogKind, Option<u64>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HogKind {
    Cpu,
    Memory,
}

impl HogTracker {
    pub fn observe(&mut self, now: i64, rows: &[ProcRow], s: &HealSettings, created: &dyn Fn(u32) -> Option<u64>) -> Vec<Finding> {
        let me = std::process::id();
        let mem_limit = u64::from(s.hog_mem_gb) * 1_073_741_824;
        let mut now_hot: HashMap<(u32, String), HogKind> = HashMap::new();
        for r in rows {
            if r.pid == me {
                continue;
            }
            if r.cpu >= s.hog_cpu_pct as f32 {
                now_hot.insert((r.pid, r.name.clone()), HogKind::Cpu);
            } else if r.mem_bytes >= mem_limit {
                now_hot.insert((r.pid, r.name.clone()), HogKind::Memory);
            }
        }
        self.seen.retain(|k, _| now_hot.contains_key(k));
        for (k, kind) in &now_hot {
            let born = created(k.0);
            // a different start time under the same PID is a different process: start counting again
            if self.seen.get(k).is_some_and(|(_, _, b)| b.is_some() && born.is_some() && *b != born) {
                self.seen.remove(k);
            }
            self.seen.entry(k.clone()).or_insert((now, *kind, born));
        }
        let mut out = Vec::new();
        for ((pid, name), (since, kind, born)) in &self.seen {
            let mins = (now - since) / 60;
            if mins < i64::from(s.hog_minutes) {
                continue;
            }
            let row = rows.iter().find(|r| r.pid == *pid && &r.name == name);
            let safe_name = crate::safety::clip_text(name, 60);
            let (detail, fix) = match kind {
                HogKind::Cpu => {
                    let fix = Fix::LowerPriority { pid: *pid, name: name.clone(), created: *born };
                    (
                        format!(
                            "{safe_name} has used {:.0}% of the CPU for {mins} minutes. Lowering its priority lets everything else stay responsive; it keeps running, and “Set Normal” on the Processes page undoes it.",
                            row.map_or(0.0, |r| r.cpu)
                        ),
                        allowed(Check::Hog, &fix).then_some(fix),
                    )
                }
                HogKind::Memory => (
                    format!(
                        "{safe_name} has held {} of memory for {mins} minutes. Closing it is up to you; self-healing never closes programs.",
                        crate::procs::fmt_bytes(row.map_or(0, |r| r.mem_bytes))
                    ),
                    None,
                ),
            };
            out.push(Finding {
                check: Check::Hog,
                key: format!("hog:{pid}:{}", name.to_ascii_lowercase()),
                sev: Sev::Warn,
                short: format!("{safe_name} {}", if *kind == HogKind::Cpu { "hogging the CPU" } else { "using a lot of memory" }),
                detail,
                fix,
            });
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }
}

pub fn eval_gpu(temp: Option<f32>, limit_c: u32, trainer_running: bool) -> Option<Finding> {
    let t = temp?;
    if t <= limit_c as f32 {
        return None;
    }
    Some(Finding {
        check: Check::GpuTemp,
        key: "gpu_temp".to_owned(),
        sev: Sev::Bad,
        short: format!("GPU at {t:.0} °C"),
        detail: format!(
            "The GPU is at {t:.0} °C, above the {limit_c} °C limit. {}",
            if trainer_running {
                "The GPU Trainer stops its own run above this limit; check the fans and airflow."
            } else {
                "The GPU Trainer is not running, so something else is heating it. Check the Processes page and the fans."
            }
        ),
        fix: None,
    })
}

/// Battery checks. Notify only: nothing here ever changes a setting, so there is no fix.
pub fn eval_battery(o: &crate::battery::Obs) -> Vec<Finding> {
    use crate::battery::{abnormal_drain, HEALTH_WARN_PCT, LOW_PCT};
    let mut out = Vec::new();
    if o.discharging && o.percent < LOW_PCT {
        out.push(Finding {
            check: Check::Battery,
            key: "battery_low".to_owned(),
            sev: Sev::Bad,
            short: format!("Battery at {:.0}%", o.percent),
            detail: format!("The battery is at {:.0}% and the PC is running on it. Plug in soon so unsaved work is not lost.", o.percent),
            fix: None,
        });
    }
    if let Some(h) = o.health_pct.filter(|h| *h < HEALTH_WARN_PCT) {
        out.push(Finding {
            check: Check::Battery,
            key: "battery_health".to_owned(),
            sev: Sev::Warn,
            short: format!("Battery health {h:.0}%"),
            detail: format!(
                "The battery holds {h:.0}% of what it held when new{}. Runtime is clearly shorter now; a replacement is worth considering. Nothing is changed automatically.",
                o.cycles.map_or(String::new(), |c| format!(" after {c} charge cycles"))
            ),
            fix: None,
        });
    }
    if o.discharging && abnormal_drain(o.recent_w, o.typical_w) {
        let w = o.recent_w.unwrap_or(0.0);
        let usual = o.typical_w.map_or(String::new(), |t| format!(" (usual: {t:.0} W)"));
        let clue = o.top_cpu.as_ref().map_or(String::new(), |(n, c)| {
            format!(" The program using the most CPU is {n} at {c:.0}%; that is a clue, not a power reading.")
        });
        out.push(Finding {
            check: Check::Battery,
            key: "battery_drain".to_owned(),
            sev: Sev::Warn,
            short: format!("Battery draining fast ({w:.0} W)"),
            detail: format!(
                "Over the last 10 minutes on battery the PC used about {w:.0} W{usual}.{clue} Nothing is changed automatically."
            ),
            fix: None,
        });
    }
    out
}

/// What a settings file looks like to the checker.
#[derive(Clone, PartialEq, Debug)]
pub struct FileObs {
    pub name: String,
    /// None when the file is fine or does not exist; the reason when it cannot be read as JSON.
    pub problem: Option<String>,
    pub has_backup: bool,
}

pub fn eval_config(files: &[FileObs]) -> Vec<Finding> {
    files
        .iter()
        .filter_map(|f| {
            let why = f.problem.as_ref()?;
            let fix = Fix::RestoreSettings(f.name.clone());
            let can = f.has_backup && allowed(Check::Config, &fix);
            Some(Finding {
                check: Check::Config,
                key: format!("config:{}", f.name),
                sev: Sev::Bad,
                short: format!("{} is damaged", f.name),
                detail: format!(
                    "The settings file {} cannot be read ({}). The app is using defaults for it. {}",
                    f.name,
                    crate::safety::clip_text(why, 80),
                    if can {
                        "A good backup exists and can be put back; the damaged file is kept next to it."
                    } else {
                        "There is no backup yet, so the next time you save settings they are rewritten."
                    }
                ),
                fix: can.then_some(fix),
            })
        })
        .collect()
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct IndexObs {
    /// The app set a damaged index aside (index.damaged) or index.bin does not parse.
    pub problem: Option<String>,
    pub has_backup: bool,
}

pub fn eval_index(o: &IndexObs) -> Option<Finding> {
    let why = o.problem.as_ref()?;
    Some(Finding {
        check: Check::Index,
        key: "index".to_owned(),
        sev: Sev::Bad,
        short: "Know my PC index is damaged".to_owned(),
        detail: format!(
            "The search index cannot be read ({}). Chat cannot answer from your files until it is rebuilt. {}",
            crate::safety::clip_text(why, 80),
            if o.has_backup {
                "A good copy from before can be put back (the damaged one is kept); otherwise rebuild it on the Know my PC page."
            } else {
                "There is no earlier copy; rebuild it on the Know my PC page."
            }
        ),
        fix: o.has_backup.then_some(Fix::RestoreIndex),
    })
}

/// What the previous run of this app left behind.
#[derive(Clone, PartialEq, Debug)]
pub struct CrashObs {
    /// When the unclean exit was noticed (unix seconds).
    pub at: i64,
    pub version: String,
    /// The last line of crash.log, when it is newer than the previous start. Text from the app's own
    /// panic message: shown as data only.
    pub note: String,
}

pub fn eval_crash(prev: Option<&CrashObs>, safe_mode: bool, acknowledged: i64) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some(c) = prev.filter(|c| c.at > acknowledged) {
        out.push(Finding {
            check: Check::Crash,
            key: format!("crash:{}", c.at),
            sev: Sev::Warn,
            short: "Windows Toolbox closed unexpectedly".to_owned(),
            detail: format!(
                "The last run of Windows Toolbox {} did not close normally.{} Details are in crash.log in the app's settings folder.",
                crate::safety::clip_text(&c.version, 20),
                if c.note.is_empty() {
                    String::new()
                } else {
                    format!(" It said: “{}”.", crate::safety::clip_text(&one_line(&c.note), 140))
                }
            ),
            fix: None,
        });
    }
    if safe_mode {
        out.push(Finding {
            check: Check::Crash,
            key: "safe_mode".to_owned(),
            sev: Sev::Warn,
            short: "Running in safe mode".to_owned(),
            detail: "Windows Toolbox crashed twice within 5 minutes, so it restarted with the basic renderer and with the GPU Trainer, Know my PC re-scans, scheduled agents and automatic fixes switched off. Close it and open it again normally when you are ready.".to_owned(),
            fix: None,
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Cooldowns and retry limits
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    pub cooldown_secs: i64,
    pub max_tries: usize,
    pub window_secs: i64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Block {
    /// Tried a moment ago; wait this many seconds.
    Cooldown(i64),
    /// Tried the maximum number of times in the window: stop and tell the owner.
    GaveUp(usize),
}

#[derive(Default, Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Gate {
    tries: HashMap<String, Vec<i64>>,
}

impl Gate {
    /// May the fix for `key` be tried now?
    pub fn can_try(&self, key: &str, now: i64, lim: Limits) -> Result<(), Block> {
        let recent: Vec<i64> =
            self.tries.get(key).map(|v| v.iter().copied().filter(|t| now - t < lim.window_secs).collect()).unwrap_or_default();
        if recent.len() >= lim.max_tries {
            return Err(Block::GaveUp(recent.len()));
        }
        if let Some(last) = recent.iter().max() {
            let left = lim.cooldown_secs - (now - last);
            if left > 0 {
                return Err(Block::Cooldown(left));
            }
        }
        Ok(())
    }

    pub fn record(&mut self, key: &str, now: i64) {
        let v = self.tries.entry(key.to_owned()).or_default();
        v.push(now);
        let keep = v.len().saturating_sub(20);
        v.drain(..keep);
    }

    /// Forgets old attempts (also keeps the saved file small).
    pub fn prune(&mut self, now: i64) {
        for v in self.tries.values_mut() {
            v.retain(|t| now - t < 7 * 24 * 3600);
        }
        self.tries.retain(|_, v| !v.is_empty());
    }

    pub fn load() -> Gate {
        std::fs::read_to_string(crate::cmd::app_config_dir().join("self-healing-state.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string(self) {
            let _ = crate::agents::write_atomic(&crate::cmd::app_config_dir().join("self-healing-state.json"), &t);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Errors from running a fix
// ---------------------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FixError {
    /// Windows wants administrator rights for this: shown as "needs your OK" with plain instructions.
    NeedsAdmin(String),
    Failed(String),
}

// ---------------------------------------------------------------------------------------------
// Events (the timeline and the log)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventKind {
    /// A routine line: a check ran, nothing found.
    Check,
    /// A problem that has no fix, or that came back after the limit.
    Problem,
    /// A fix is waiting for the owner.
    Ask,
    Fixed,
    FixFailed,
    /// A problem that went away by itself.
    Resolved,
    /// Settings changed, backups made, and similar.
    Note,
}

impl EventKind {
    pub fn id(self) -> &'static str {
        match self {
            EventKind::Check => "check",
            EventKind::Problem => "problem",
            EventKind::Ask => "ask",
            EventKind::Fixed => "fixed",
            EventKind::FixFailed => "failed",
            EventKind::Resolved => "resolved",
            EventKind::Note => "note",
        }
    }

    pub fn from_id(s: &str) -> Option<EventKind> {
        [EventKind::Check, EventKind::Problem, EventKind::Ask, EventKind::Fixed, EventKind::FixFailed, EventKind::Resolved, EventKind::Note]
            .into_iter()
            .find(|k| k.id() == s)
    }

    /// Shown in the timeline unless "show every check" is on.
    pub fn headline(self) -> bool {
        !matches!(self, EventKind::Check)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub at: i64,
    pub kind: EventKind,
    pub check: Check,
    pub text: String,
}

pub fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Event {
    pub fn to_line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}",
            self.at,
            crate::cmd::local_stamp(self.at),
            self.kind.id(),
            self.check.id(),
            crate::safety::clip_text(&one_line(&self.text), 300)
        )
    }

    pub fn from_line(l: &str) -> Option<Event> {
        let mut p = l.splitn(5, '\t');
        let at = p.next()?.parse().ok()?;
        let _stamp = p.next()?;
        let kind = EventKind::from_id(p.next()?)?;
        let check = Check::from_id(p.next()?)?;
        let text = p.next()?.to_owned();
        Some(Event { at, kind, check, text })
    }
}

/// `%LocalAppData%\Windows Toolbox\self-healing.log` (the preview uses the config folder).
pub fn log_path() -> PathBuf {
    crate::knowledge::index_dir().parent().map_or_else(crate::cmd::app_config_dir, Path::to_path_buf).join("self-healing.log")
}

const LOG_MAX: u64 = 1_000_000;

pub fn append_log(path: &Path, events: &[Event]) {
    use std::io::Write;
    if events.is_empty() {
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        for e in events {
            let _ = writeln!(f, "{}", e.to_line());
        }
    }
}

/// The newest `max` events from the log (and the older file when the newer one is short).
pub fn read_log(path: &Path, max: usize) -> VecDeque<Event> {
    let mut out: VecDeque<Event> = VecDeque::new();
    for p in [path.with_extension("log.1"), path.to_path_buf()] {
        if let Ok(t) = std::fs::read_to_string(&p) {
            for l in t.lines() {
                if let Some(e) = Event::from_line(l) {
                    out.push_back(e);
                    if out.len() > max {
                        out.pop_front();
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The engine: observations in, orders out
// ---------------------------------------------------------------------------------------------

/// Everything one round of checking saw. Slow parts are collected on a worker thread.
#[derive(Clone, Default, Debug)]
pub struct Observation {
    /// None: services were not checked this round (Off, or the read failed: see `notes`).
    pub services: Option<Vec<Service>>,
    pub ollama_installed: bool,
    pub ollama_responding: Option<bool>,
    pub disk_rows: Vec<DiskRow>,
    pub system_drive: String,
    pub temp_preview: Option<(usize, u64)>,
    pub procs: Option<Vec<ProcRow>>,
    pub gpu_temp: Option<f32>,
    pub gpu_limit: u32,
    pub trainer_running: bool,
    /// None: no battery in this PC, or the check is off.
    pub battery: Option<crate::battery::Obs>,
    pub files: Option<Vec<FileObs>>,
    pub index: Option<IndexObs>,
    pub crash: Option<CrashObs>,
    pub safe_mode: bool,
    /// Plain-language lines about what could not be checked ("could not read services: access denied").
    pub notes: Vec<(Check, String)>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ItemState {
    /// Waiting for the next cycle or for the owner.
    Open,
    Running,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Plan {
    /// Nothing to fix (no fix exists): a heads-up.
    Report,
    /// Waiting for the owner's click. The text says why it is not automatic.
    Ask(String),
    /// Will be fixed automatically.
    Auto,
    /// Windows wants administrator rights: shown with plain instructions.
    NeedsAdmin(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub finding: Finding,
    pub plan: Plan,
    pub state: ItemState,
    pub first_seen: i64,
    /// Why an automatic fix has not run yet ("tried 5 minutes ago").
    pub waiting: Option<String>,
}

/// A fix the engine wants run now.
#[derive(Clone, PartialEq, Debug)]
pub struct Order {
    pub key: String,
    pub fix: Fix,
    pub short: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum CheckStatus {
    Off,
    NotYet,
    Ok(String),
    Problem(String),
    /// Cannot be checked on this PC (for example Ollama is not installed).
    NotApplicable(String),
}

/// How many events the engine keeps in memory (the log file has more).
pub const EVENTS_KEPT: usize = 1500;

pub struct Engine {
    pub settings: HealSettings,
    pub gate: Gate,
    pub items: Vec<Item>,
    pub events: VecDeque<Event>,
    pub status: BTreeMap<Check, CheckStatus>,
    pub last_run: Option<i64>,
    hogs: HogTracker,
    was_running: HashSet<String>,
    ollama_fails: u32,
    ack_crash: i64,
    /// Findings the owner dismissed; they stay quiet until the problem has gone and come back.
    dismissed: HashSet<String>,
    /// Looks up a process start time (swapped out in tests).
    pub created_of: fn(u32) -> Option<u64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Headline {
    AllGood,
    FixedToday(usize),
    HeadsUp(usize),
    NeedsOk(usize),
}

impl Engine {
    pub fn new(settings: HealSettings, gate: Gate, events: VecDeque<Event>) -> Engine {
        Engine {
            settings,
            gate,
            items: Vec::new(),
            events,
            status: BTreeMap::new(),
            last_run: None,
            hogs: HogTracker::default(),
            was_running: HashSet::new(),
            ollama_fails: 0,
            ack_crash: 0,
            dismissed: HashSet::new(),
            created_of: crate::procs::creation_time,
        }
    }

    fn push(&mut self, out: &mut Vec<Event>, at: i64, kind: EventKind, check: Check, text: String) {
        let e = Event { at, kind, check, text };
        self.events.push_back(e.clone());
        while self.events.len() > EVENTS_KEPT {
            self.events.pop_front();
        }
        out.push(e);
    }

    /// One round: evaluate the observation, update the open items, and say which fixes to run now.
    /// The returned events are for the log (they are already in `self.events`).
    pub fn step(&mut self, obs: &Observation, now: i64) -> (Vec<Order>, Vec<Event>) {
        let mut ev = Vec::new();
        let mut found: Vec<Finding> = Vec::new();
        let mut evaluated: HashSet<Check> = HashSet::new();
        let s = self.settings.clone();
        let on = |c: Check| s.mode(c) != Mode::Off;

        for (c, n) in &obs.notes {
            self.status.insert(*c, CheckStatus::NotYet);
            self.push(&mut ev, now, EventKind::Check, *c, format!("could not check: {n}"));
        }

        // services
        if !on(Check::Services) {
            self.status.insert(Check::Services, CheckStatus::Off);
        } else if let Some(list) = &obs.services {
            let f = eval_services(list, &self.was_running, &s.ignore_services);
            let auto = list.iter().filter(|x| x.should_be_running()).count();
            self.was_running.extend(running_set(list));
            self.status.insert(
                Check::Services,
                if f.is_empty() {
                    CheckStatus::Ok(format!("{auto} automatic services watched, none stopped by surprise"))
                } else {
                    CheckStatus::Problem(format!("{} stopped", f.len()))
                },
            );
            evaluated.insert(Check::Services);
            found.extend(f);
        }

        // Ollama
        if !on(Check::Ollama) {
            self.status.insert(Check::Ollama, CheckStatus::Off);
        } else if !obs.ollama_installed {
            self.ollama_fails = 0;
            self.status.insert(Check::Ollama, CheckStatus::NotApplicable("Ollama is not installed on this PC".to_owned()));
            evaluated.insert(Check::Ollama);
        } else if let Some(up) = obs.ollama_responding {
            self.ollama_fails = if up { 0 } else { self.ollama_fails + 1 };
            let f = eval_ollama(true, up, self.ollama_fails);
            self.status.insert(
                Check::Ollama,
                match (&f, up) {
                    (Some(_), _) => CheckStatus::Problem("not answering".to_owned()),
                    (None, true) => CheckStatus::Ok("answering on 127.0.0.1:11434".to_owned()),
                    (None, false) => CheckStatus::Ok("did not answer once; checking again before doing anything".to_owned()),
                },
            );
            evaluated.insert(Check::Ollama);
            found.extend(f);
        }

        // disk
        if !on(Check::Disk) {
            self.status.insert(Check::Disk, CheckStatus::Off);
        } else if !obs.disk_rows.is_empty() {
            let f = eval_disk(&obs.disk_rows, &obs.system_drive, &s, obs.temp_preview);
            let row = obs
                .disk_rows
                .iter()
                .find(|r| r.mount.to_ascii_uppercase().starts_with(&obs.system_drive.to_ascii_uppercase()))
                .or(obs.disk_rows.first());
            let txt = row
                .map(|r| {
                    format!(
                        "{} {:.0} GB free of {:.0} GB",
                        r.mount.trim_end_matches('\\'),
                        r.free as f64 / 1_073_741_824.0,
                        r.total as f64 / 1_073_741_824.0
                    )
                })
                .unwrap_or_default();
            self.status.insert(Check::Disk, if f.is_some() { CheckStatus::Problem(txt) } else { CheckStatus::Ok(txt) });
            evaluated.insert(Check::Disk);
            found.extend(f);
        }

        // hogs
        if !on(Check::Hog) {
            self.status.insert(Check::Hog, CheckStatus::Off);
            self.hogs = HogTracker::default();
        } else if let Some(rows) = &obs.procs {
            let created_of = self.created_of;
            let f = self.hogs.observe(now, rows, &s, &created_of);
            let top = rows.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu));
            let txt = top.map_or_else(String::new, |t| format!("busiest: {} at {:.0}% CPU", crate::safety::clip_text(&t.name, 40), t.cpu));
            self.status.insert(
                Check::Hog,
                if f.is_empty() {
                    CheckStatus::Ok(txt)
                } else {
                    CheckStatus::Problem(format!("{} over the limit for {} min", f.len(), s.hog_minutes))
                },
            );
            evaluated.insert(Check::Hog);
            found.extend(f);
        }

        // GPU
        if !on(Check::GpuTemp) {
            self.status.insert(Check::GpuTemp, CheckStatus::Off);
        } else if let Some(t) = obs.gpu_temp {
            let f = eval_gpu(Some(t), obs.gpu_limit, obs.trainer_running);
            let txt = format!("{t:.0} °C (limit {} °C)", obs.gpu_limit);
            self.status.insert(Check::GpuTemp, if f.is_some() { CheckStatus::Problem(txt) } else { CheckStatus::Ok(txt) });
            evaluated.insert(Check::GpuTemp);
            found.extend(f);
        } else {
            self.status.insert(Check::GpuTemp, CheckStatus::NotApplicable("no NVIDIA GPU reading".to_owned()));
            evaluated.insert(Check::GpuTemp);
        }

        // battery (notify only)
        if !on(Check::Battery) {
            self.status.insert(Check::Battery, CheckStatus::Off);
        } else if let Some(b) = &obs.battery {
            let f = eval_battery(b);
            let txt = format!(
                "{:.0}%{}{}",
                b.percent,
                if b.discharging { " on battery" } else { ", plugged in" },
                b.health_pct.map_or(String::new(), |h| format!(", health {h:.0}%"))
            );
            self.status.insert(Check::Battery, if f.is_empty() { CheckStatus::Ok(txt) } else { CheckStatus::Problem(txt) });
            evaluated.insert(Check::Battery);
            found.extend(f);
        } else {
            self.status.insert(Check::Battery, CheckStatus::NotApplicable("no battery in this PC".to_owned()));
            evaluated.insert(Check::Battery);
        }

        // settings files
        if !on(Check::Config) {
            self.status.insert(Check::Config, CheckStatus::Off);
        } else if let Some(files) = &obs.files {
            let f = eval_config(files);
            self.status.insert(
                Check::Config,
                if f.is_empty() {
                    CheckStatus::Ok(format!("{} settings files readable", files.len()))
                } else {
                    CheckStatus::Problem(format!("{} damaged", f.len()))
                },
            );
            evaluated.insert(Check::Config);
            found.extend(f);
        }

        // index
        if !on(Check::Index) {
            self.status.insert(Check::Index, CheckStatus::Off);
        } else if let Some(ix) = &obs.index {
            let f = eval_index(ix);
            self.status.insert(
                Check::Index,
                if f.is_some() { CheckStatus::Problem("damaged".to_owned()) } else { CheckStatus::Ok("readable".to_owned()) },
            );
            evaluated.insert(Check::Index);
            found.extend(f);
        }

        // this app's own exits
        if !on(Check::Crash) {
            self.status.insert(Check::Crash, CheckStatus::Off);
        } else {
            let f = eval_crash(obs.crash.as_ref(), obs.safe_mode, self.ack_crash);
            self.status.insert(
                Check::Crash,
                if f.is_empty() { CheckStatus::Ok("the last exit was clean".to_owned()) } else { CheckStatus::Problem(f[0].short.clone()) },
            );
            evaluated.insert(Check::Crash);
            found.extend(f);
        }

        let present: HashSet<String> = found.iter().map(|f| f.key.clone()).collect();
        self.dismissed.retain(|k| present.contains(k));
        found.retain(|f| !self.dismissed.contains(&f.key));

        // Items that are no longer found have resolved (only for checks that ran this round).
        let still: HashSet<&str> = found.iter().map(|f| f.key.as_str()).collect();
        let gone: Vec<Item> = self
            .items
            .iter()
            .filter(|i| evaluated.contains(&i.finding.check) && !still.contains(i.finding.key.as_str()))
            .cloned()
            .collect();
        self.items.retain(|i| !(evaluated.contains(&i.finding.check) && !still.contains(i.finding.key.as_str())));
        for g in gone {
            if g.finding.check != Check::Crash {
                self.push(&mut ev, now, EventKind::Resolved, g.finding.check, format!("{}: fine again", g.finding.short));
            }
        }

        // Update or add items, decide plans, issue orders.
        let mut orders = Vec::new();
        for f in found {
            let mode = s.mode(f.check);
            let idx = self.items.iter().position(|i| i.finding.key == f.key);
            let is_new = idx.is_none();
            let i = match idx {
                Some(i) => {
                    self.items[i].finding = f.clone();
                    i
                }
                None => {
                    self.items.push(Item {
                        finding: f.clone(),
                        plan: Plan::Report,
                        state: ItemState::Open,
                        first_seen: now,
                        waiting: None,
                    });
                    self.items.len() - 1
                }
            };
            if self.items[i].state == ItemState::Running {
                continue;
            }
            // keep an admin-needed plan until the problem goes away or the owner acts
            if matches!(self.items[i].plan, Plan::NeedsAdmin(_)) && !is_new {
                continue;
            }
            let (plan, wait) = self.plan_for(&f, mode, obs.safe_mode, now);
            let was = self.items[i].plan.clone();
            self.items[i].plan = plan.clone();
            self.items[i].waiting = wait;
            match (&plan, is_new || was != plan) {
                (Plan::Report, true) => self.push(&mut ev, now, EventKind::Problem, f.check, format!("{}. {}", f.short, f.detail)),
                (Plan::Ask(why), true) => self.push(&mut ev, now, EventKind::Ask, f.check, format!("{} → needs your OK ({why})", f.short)),
                (Plan::Auto, true) => self.push(&mut ev, now, EventKind::Check, f.check, format!("found: {}", f.short)),
                _ => {}
            }
            if plan == Plan::Auto && self.items[i].waiting.is_none() {
                if let Some(fix) = &f.fix {
                    if allowed(f.check, fix) {
                        self.gate.record(&gate_key(&f), now);
                        self.items[i].state = ItemState::Running;
                        orders.push(Order { key: f.key.clone(), fix: fix.clone(), short: f.short.clone() });
                    }
                }
            }
        }

        self.last_run = Some(now);
        // one summary line per round, so the log shows that every check ran
        let summary: Vec<String> = Check::ALL
            .iter()
            .map(|c| {
                let st = match self.status.get(c) {
                    Some(CheckStatus::Ok(_)) => "ok",
                    Some(CheckStatus::Problem(_)) => "PROBLEM",
                    Some(CheckStatus::Off) => "off",
                    Some(CheckStatus::NotApplicable(_)) => "n/a",
                    _ => "not checked",
                };
                format!("{} {st}", c.id())
            })
            .collect();
        self.push(&mut ev, now, EventKind::Check, Check::Crash, format!("round done: {}", summary.join(", ")));
        self.gate.prune(now);
        (orders, ev)
    }

    fn plan_for(&self, f: &Finding, mode: Mode, safe_mode: bool, now: i64) -> (Plan, Option<String>) {
        let Some(fix) = &f.fix else { return (Plan::Report, None) };
        if !allowed(f.check, fix) {
            return (Plan::Report, None);
        }
        match mode {
            Mode::Off => (Plan::Report, None),
            Mode::Ask => (Plan::Ask(format!("{} is set to ask first", f.check.title().to_lowercase())), None),
            Mode::Auto if safe_mode => (Plan::Ask("safe mode: automatic fixes are off".to_owned()), None),
            Mode::Auto => match self.gate.can_try(&gate_key(f), now, f.check.limits()) {
                Ok(()) => (Plan::Auto, None),
                Err(Block::Cooldown(s)) => (Plan::Auto, Some(format!("tried recently; next try in {} min", (s + 59) / 60))),
                Err(Block::GaveUp(n)) => {
                    (Plan::Ask(format!("tried {n} times without lasting success; it will not try again by itself")), None)
                }
            },
        }
    }

    /// The owner pressed the fix button. Cooldowns do not stop a click, but every attempt is counted.
    pub fn approve(&mut self, key: &str, now: i64) -> Option<(Order, Event)> {
        let i = self.items.iter().position(|i| i.finding.key == key)?;
        let f = self.items[i].finding.clone();
        let fix = f.fix.clone().filter(|x| allowed(f.check, x))?;
        if self.items[i].state == ItemState::Running {
            return None;
        }
        self.gate.record(&gate_key(&f), now);
        self.items[i].state = ItemState::Running;
        let mut out = Vec::new();
        self.push(&mut out, now, EventKind::Note, f.check, format!("you chose to {}", fix.verb()));
        Some((Order { key: key.to_owned(), fix, short: f.short }, out.pop().expect("one event")))
    }

    /// Result of a fix that ran.
    pub fn finished(&mut self, key: &str, now: i64, res: Result<String, FixError>) -> Event {
        let (check, short) = self
            .items
            .iter()
            .find(|i| i.finding.key == key)
            .map_or((Check::Crash, key.to_owned()), |i| (i.finding.check, i.finding.short.clone()));
        let mut out = Vec::new();
        match res {
            Ok(msg) => {
                self.items.retain(|i| i.finding.key != key);
                self.push(&mut out, now, EventKind::Fixed, check, format!("{short} → {msg}, OK"));
            }
            Err(FixError::NeedsAdmin(help)) => {
                if let Some(i) = self.items.iter_mut().find(|i| i.finding.key == key) {
                    i.state = ItemState::Open;
                    i.plan = Plan::NeedsAdmin(help.clone());
                    i.waiting = None;
                }
                self.push(&mut out, now, EventKind::Ask, check, format!("{short} → needs administrator rights, so it needs your OK"));
            }
            Err(FixError::Failed(why)) => {
                if let Some(i) = self.items.iter_mut().find(|i| i.finding.key == key) {
                    i.state = ItemState::Open;
                }
                self.push(&mut out, now, EventKind::FixFailed, check, format!("{short} → could not fix: {why}"));
            }
        }
        out.pop().expect("one event")
    }

    /// "Leave this one alone": a service goes on the ignore list; anything else is dismissed until it changes.
    pub fn dismiss(&mut self, key: &str, now: i64) -> Vec<Event> {
        let mut out = Vec::new();
        if let Some(i) = self.items.iter().position(|i| i.finding.key == key) {
            let it = self.items.remove(i);
            self.dismissed.insert(key.to_owned());
            if let Some(Fix::StartService(n)) = &it.finding.fix {
                if !self.settings.ignore_services.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                    self.settings.ignore_services.push(n.clone());
                }
            }
            if it.finding.check == Check::Crash {
                if let Some(t) = key.strip_prefix("crash:").and_then(|t| t.parse::<i64>().ok()) {
                    self.ack_crash = self.ack_crash.max(t);
                }
            }
            self.push(&mut out, now, EventKind::Note, it.finding.check, format!("{}: you chose to leave it alone", it.finding.short));
        }
        out
    }

    /// The big card at the top of the page.
    pub fn headline(&self, now: i64) -> Headline {
        let ask = self.items.iter().filter(|i| matches!(i.plan, Plan::Ask(_) | Plan::NeedsAdmin(_))).count();
        if ask > 0 {
            return Headline::NeedsOk(ask);
        }
        let heads = self.items.iter().filter(|i| i.plan == Plan::Report).count();
        if heads > 0 {
            return Headline::HeadsUp(heads);
        }
        let fixed = self.fixed_today(now);
        if fixed > 0 {
            Headline::FixedToday(fixed)
        } else {
            Headline::AllGood
        }
    }

    pub fn fixed_today(&self, now: i64) -> usize {
        let day = (now + crate::cmd::local_offset_secs()).div_euclid(86_400);
        self.events
            .iter()
            .filter(|e| e.kind == EventKind::Fixed && (e.at + crate::cmd::local_offset_secs()).div_euclid(86_400) == day)
            .count()
    }
}

/// Cooldowns are per kind of fix on one target, so a service that keeps stopping is not retried forever
/// while another service is still fixed normally.
pub fn gate_key(f: &Finding) -> String {
    f.key.clone()
}

// ---------------------------------------------------------------------------------------------
// Backups (rotating, last good)
// ---------------------------------------------------------------------------------------------

pub const BACKUPS_KEPT: usize = 5;

pub fn backup_root() -> PathBuf {
    crate::knowledge::index_dir().parent().map_or_else(crate::cmd::app_config_dir, Path::to_path_buf).join("backups")
}

fn is_valid_json(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok()
}

/// Reads a settings file: Ok(None) when it does not exist, Err(reason) when it is not valid JSON.
pub fn read_settings_file(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(b) => {
            let t = String::from_utf8(b).map_err(|_| "not valid text".to_owned())?;
            if t.trim().is_empty() {
                return Err("the file is empty".to_owned());
            }
            if is_valid_json(&t) {
                Ok(Some(t))
            } else {
                Err("it is not valid JSON".to_owned())
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("it cannot be read: {e}")),
    }
}

/// Copies a good settings file into `<root>/<name>/<unix>.json`, unless the newest copy is identical,
/// and keeps only the newest [`BACKUPS_KEPT`]. A file that is not valid JSON is never copied, so the
/// backups are always "last good".
pub fn backup_settings(root: &Path, name: &str, src: &Path, now: i64) -> Result<bool, String> {
    let Some(text) = read_settings_file(src)? else { return Ok(false) };
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut have = list_backups(root, name);
    if let Some(newest) = have.first() {
        if std::fs::read_to_string(newest).ok().as_deref() == Some(text.as_str()) {
            return Ok(false);
        }
    }
    let mut at = now;
    while dir.join(format!("{at}.json")).exists() {
        at += 1;
    }
    let dest = dir.join(format!("{at}.json"));
    let tmp = dir.join(format!("{at}.tmp"));
    std::fs::write(&tmp, &text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    have.insert(0, dest);
    for old in have.iter().skip(BACKUPS_KEPT) {
        let _ = std::fs::remove_file(old);
    }
    Ok(true)
}

/// Backups of one file, newest first.
pub fn list_backups(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut v: Vec<(i64, PathBuf)> = std::fs::read_dir(root.join(name))
        .map(|d| {
            d.filter_map(Result::ok)
                .filter_map(|e| {
                    let p = e.path();
                    let n = p.file_stem()?.to_str()?.parse::<i64>().ok()?;
                    (p.extension()? == "json").then_some((n, p))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|x| x.1).collect()
}

/// Puts the newest backup that is still valid JSON in place of `dest`. The damaged file is kept as
/// `<name>.damaged-<unix>` (so this can be undone). Returns the backup's age description.
pub fn restore_settings(root: &Path, name: &str, dest: &Path, now: i64) -> Result<String, String> {
    for b in list_backups(root, name) {
        let Ok(Some(text)) = read_settings_file(&b) else { continue };
        if dest.exists() {
            let keep = dest.with_file_name(format!("{}.damaged-{now}", dest.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
            std::fs::rename(dest, &keep).map_err(|e| format!("could not set the damaged file aside: {e}"))?;
        }
        crate::agents::write_atomic(dest, &text)?;
        let at = b.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        return Ok(format!("restored from the backup of {}", crate::cmd::local_stamp(at)));
    }
    Err("there is no readable backup".to_owned())
}

/// The index backup is one big file, refreshed at most daily and only while the index is readable.
pub fn index_backup_path(root: &Path) -> PathBuf {
    root.join("index").join("last-good.bin")
}

#[cfg(test)]
mod tests;
