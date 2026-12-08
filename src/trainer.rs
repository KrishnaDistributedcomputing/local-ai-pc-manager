//! GPU Idle Trainer (v0.8.2): runs a training program you chose, only while you are away, and
//! gets out of the way the moment you are back.
//!
//! What it is: a small supervisor. It does not know anything about machine learning. You give it
//! a program and arguments (for example `wsl.exe -e bash -lc "cd ~/train && python train.py
//! --resume"`), and it starts that program when the PC has been idle long enough, is on AC power,
//! the GPU is cool and (optionally) it is inside your allowed hours; it stops or pauses it when
//! you touch the keyboard or mouse, unplug, or the GPU gets too hot.
//!
//! Safety design (see SECURITY_REVIEW.md, "GPU Idle Trainer"):
//! * no shell: the program is started directly with an argument list, never a command string;
//!   shells and script hosts are refused as the program;
//! * the exact program, arguments and folder are shown and confirmed by you; the confirmation is
//!   bound to a fingerprint kept in Credential Manager, so editing the config file by hand never
//!   makes anything run;
//! * runs as you, never elevated (refused when this app is elevated), below normal priority, in a
//!   Job object that kills the whole process tree when you stop it or this app closes;
//! * output is read through a size-limited line reader into a small ring buffer and a capped log.

#![forbid(unsafe_code)]
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::gpu::Gpu;
use crate::safety;
use crate::trainer_sys as sys;

pub const MAX_ARGS: usize = 64;
pub const MAX_ARG_LEN: usize = 2000;
pub const MAX_LOG_LINES: usize = 400;
pub const MAX_LOG_LINE: usize = 600;
const MAX_LOG_FILE: u64 = 5 * 1024 * 1024;
const MAX_CONFIG: usize = 64 * 1024;
/// Input newer than this means "you are here".
pub const ACTIVE_SECS: u64 = 5;
/// Re-start after cooling only when the GPU is this much below the limit.
pub const COOL_MARGIN: f32 = 5.0;
/// A start waits while another program keeps the GPU at least this busy (a game, a video call, a model).
pub const GPU_BUSY_PCT: f32 = 40.0;
/// A run is stopped when the GPU temperature has been unreadable this long.
const TEMP_BLIND_LIMIT: Duration = Duration::from_secs(60);
/// Programs that would turn the trainer into a general command runner.
const BLOCKED: &[&str] = &[
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "rundll32.exe",
    "regsvr32.exe",
    "msiexec.exe",
    "forfiles.exe",
    "bash.exe",
    "sh.exe",
    "conhost.exe",
    "schtasks.exe",
    "reg.exe",
    "net.exe",
    "sc.exe",
    "bitsadmin.exe",
    "certutil.exe",
];

// ---------------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OnActivity {
    #[default]
    Stop,
    Pause,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrainerConfig {
    /// Start by itself when the conditions are met.
    pub enabled: bool,
    pub program: String,
    pub args: Vec<String>,
    pub work_dir: String,
    pub idle_minutes: u32,
    pub ac_only: bool,
    pub max_temp_c: u32,
    pub window_enabled: bool,
    /// Minutes after midnight.
    pub window_start_min: u16,
    pub window_end_min: u16,
    pub on_activity: OnActivity,
}

impl Default for TrainerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            program: String::new(),
            args: Vec::new(),
            work_dir: String::new(),
            idle_minutes: 10,
            ac_only: true,
            max_temp_c: 83,
            window_enabled: false,
            window_start_min: 23 * 60,
            window_end_min: 7 * 60,
            on_activity: OnActivity::Stop,
        }
    }
}

/// Starting points for common setups. They only fill in the fields; you still confirm them.
pub const PRESETS: &[(&str, &str, &[&str], &str)] = &[
    (
        "WSL2 + Python script (QLoRA)",
        "wsl.exe",
        &["-e", "bash", "-lc", "cd ~/train && exec python train.py --resume_from_checkpoint auto"],
        "Edit the folder and script name. Your script must save checkpoints and resume from the latest one.",
    ),
    (
        "WSL2 + LLaMA-Factory",
        "wsl.exe",
        &["-e", "bash", "-lc", "cd ~/LLaMA-Factory && exec llamafactory-cli train my_config.yaml"],
        "Set resume_from_checkpoint in the YAML so each start continues where the last stopped.",
    ),
    (
        "Windows Python (full path)",
        r"C:\Python312\python.exe",
        &["train.py", "--resume"],
        "Use the full path of python.exe (a venv's Scripts\\python.exe is best) and set the working folder.",
    ),
];

impl TrainerConfig {
    pub fn is_wsl(&self) -> bool {
        is_wsl_name(&self.program)
    }

    /// The absolute program path that will be started.
    pub fn resolved_program(&self) -> String {
        if self.is_wsl() {
            crate::cmd::system_exe("wsl.exe")
        } else {
            self.program.trim().to_owned()
        }
    }

    /// Checks everything that can be checked without touching the disk.
    pub fn validate(&self) -> Result<(), String> {
        let prog = self.program.trim();
        if prog.is_empty() {
            return Err("choose the program to run (for example wsl.exe, or the full path of python.exe)".to_owned());
        }
        if prog.len() > 260 || prog.chars().any(char::is_control) {
            return Err("the program path is not valid".to_owned());
        }
        if !is_wsl_name(prog) {
            if !safety::is_plain_local_path(prog) {
                return Err(
                    "the program must be wsl.exe or a full path such as C:\\Python312\\python.exe (no network paths, no '..')".to_owned()
                );
            }
            if !prog.to_ascii_lowercase().ends_with(".exe") {
                return Err("the program must be an .exe file (scripts and batch files are not started directly)".to_owned());
            }
        }
        let name = safety::file_name(prog).to_ascii_lowercase();
        if BLOCKED.contains(&name.as_str()) {
            return Err(format!(
                "{name} is a command interpreter and is refused here. Run your training program directly (or through wsl.exe)"
            ));
        }
        if self.args.len() > MAX_ARGS {
            return Err(format!("at most {MAX_ARGS} arguments"));
        }
        for a in &self.args {
            if a.len() > MAX_ARG_LEN {
                return Err("an argument is too long".to_owned());
            }
            if a.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
                return Err("arguments are one per line and cannot contain line breaks".to_owned());
            }
        }
        let wd = self.work_dir.trim();
        if !wd.is_empty() && !safety::is_plain_local_path(wd) {
            return Err("the working folder must be a full local path such as D:\\train".to_owned());
        }
        if !(1..=240).contains(&self.idle_minutes) {
            return Err("idle time must be between 1 and 240 minutes".to_owned());
        }
        if !(50..=95).contains(&self.max_temp_c) {
            return Err("the temperature limit must be between 50 and 95 °C".to_owned());
        }
        if self.window_start_min >= 1440 || self.window_end_min >= 1440 {
            return Err("the allowed hours are not valid".to_owned());
        }
        if self.window_enabled && self.window_start_min == self.window_end_min {
            return Err("the allowed hours start and end at the same time".to_owned());
        }
        Ok(())
    }

    /// Identifies exactly what will run. Changing the program, an argument or the folder changes
    /// it, so a confirmation never carries over to different code. (FNV-1a, twice with different
    /// seeds: it detects edits, it is not a defence against someone who can already write to
    /// your Credential Manager.)
    pub fn fingerprint(&self) -> String {
        let mut data = Vec::new();
        data.extend_from_slice(self.resolved_program().to_ascii_lowercase().as_bytes());
        for a in &self.args {
            data.push(0);
            data.extend_from_slice(a.as_bytes());
        }
        data.extend_from_slice(&[0, 0]);
        data.extend_from_slice(self.work_dir.trim().to_ascii_lowercase().as_bytes());
        format!("{:016x}{:016x}", fnv(&data, 0xcbf2_9ce4_8422_2325), fnv(&data, 0x8422_2325_cbf2_9ce5))
    }

    /// The command as it will be shown for confirmation: one argument per line.
    pub fn command_preview(&self) -> String {
        let mut s = self.resolved_program();
        for a in &self.args {
            s.push_str("\n    ");
            s.push_str(a);
        }
        s
    }
}

fn fnv(data: &[u8], seed: u64) -> u64 {
    data.iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

fn is_wsl_name(p: &str) -> bool {
    let p = p.trim();
    p.eq_ignore_ascii_case("wsl.exe") || p.eq_ignore_ascii_case("wsl")
}

/// Has the owner confirmed exactly this command?
pub fn is_confirmed(cfg: &TrainerConfig) -> bool {
    crate::secrets::load(crate::secrets::TRAINER_CONFIRM).is_some_and(|s| s.expose() == cfg.fingerprint())
}

pub fn confirm(cfg: &TrainerConfig) -> Result<(), String> {
    cfg.validate()?;
    crate::secrets::store(crate::secrets::TRAINER_CONFIRM, &cfg.fingerprint())
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

pub fn trainer_dir() -> PathBuf {
    crate::cmd::app_config_dir().join("trainer")
}

fn config_path() -> PathBuf {
    trainer_dir().join("config.json")
}

fn stats_path() -> PathBuf {
    trainer_dir().join("stats.json")
}

pub fn log_path() -> PathBuf {
    trainer_dir().join("train.log")
}

pub fn load_config() -> Result<TrainerConfig, String> {
    match read_small(&config_path())? {
        None => Ok(TrainerConfig::default()),
        Some(t) => serde_json::from_str(&t).map_err(|e| format!("trainer config.json is damaged ({e}); defaults are used until you save")),
    }
}

pub fn save_config(cfg: &TrainerConfig) -> Result<(), String> {
    cfg.validate()?;
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    crate::agents::write_atomic(&config_path(), &text)
}

fn read_small(path: &std::path::Path) -> Result<Option<String>, String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not read {}: {e}", path.display())),
        Ok(m) if !m.is_file() || m.len() > MAX_CONFIG as u64 => return Err(format!("{} is not a normal small file", path.display())),
        Ok(_) => {}
    }
    std::fs::read_to_string(path).map(Some).map_err(|e| format!("could not read {}: {e}", path.display()))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Stats {
    /// Seconds a training process was running (not paused). "GPU hours" is this wall-clock time.
    pub total_secs: u64,
    pub runs: u32,
    pub last_start: i64,
    pub last_end: i64,
    pub last_exit: Option<i32>,
}

impl Stats {
    pub fn hours(&self) -> f64 {
        self.total_secs as f64 / 3600.0
    }
}

fn load_stats() -> Stats {
    read_small(&stats_path()).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_stats(s: &Stats) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = crate::agents::write_atomic(&stats_path(), &t);
    }
}

// ---------------------------------------------------------------------------------------------
// Decisions (pure, tested)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Conditions {
    pub idle_secs: u64,
    /// `None` when Windows does not know (desktops, some docks).
    pub on_ac: Option<bool>,
    pub gpu_temp: Option<f32>,
    /// GPU load in percent while nothing of ours is running (`None`: not readable).
    pub gpu_util: Option<f32>,
    pub gpu_present: bool,
    pub minute_of_day: u16,
    pub elevated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    None,
    Running,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Wait(String),
    Start,
    Continue,
    Pause(String),
    Resume,
    Stop(String),
}

/// Is `now` inside [start, end)? The window may cross midnight (23:00 to 07:00).
pub fn in_window(start: u16, end: u16, now: u16) -> bool {
    if start == end {
        return true;
    }
    if start < end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

pub fn hhmm(m: u16) -> String {
    format!("{:02}:{:02}", m / 60 % 24, m % 60)
}

/// True when the GPU temperature has been unreadable for longer than `TEMP_BLIND_LIMIT`.
fn temp_blind(lost_since: Option<Instant>, now: Instant) -> bool {
    lost_since.is_some_and(|t| now.saturating_duration_since(t) > TEMP_BLIND_LIMIT)
}

pub fn decide(cfg: &TrainerConfig, c: &Conditions, run: RunState, mode: Mode, hold: bool) -> Decision {
    let temp_limit = cfg.max_temp_c as f32;
    let hot = c.gpu_temp.filter(|t| *t > temp_limit);
    let window_ok = !cfg.window_enabled || in_window(cfg.window_start_min, cfg.window_end_min, c.minute_of_day);
    let ac_ok = !cfg.ac_only || c.on_ac != Some(false);
    if c.elevated {
        return if run == RunState::None {
            Decision::Wait("Windows Toolbox is running as administrator. Start it normally to use the trainer.".to_owned())
        } else {
            Decision::Stop("Windows Toolbox is running as administrator".to_owned())
        };
    }
    if run != RunState::None {
        if let Some(t) = hot {
            return Decision::Stop(format!("the GPU reached {t:.0} °C, above your {} °C limit", cfg.max_temp_c));
        }
        if mode == Mode::Auto {
            if !cfg.enabled {
                return Decision::Stop("automatic running was turned off".to_owned());
            }
            if !window_ok {
                return Decision::Stop("outside your allowed hours".to_owned());
            }
            if !ac_ok {
                return Decision::Stop("the PC is running on battery".to_owned());
            }
            let active = c.idle_secs < ACTIVE_SECS;
            let resume_after = u64::from(cfg.idle_minutes).saturating_mul(60).min(120);
            return match (run, active, cfg.on_activity) {
                (RunState::Running, true, OnActivity::Stop) => Decision::Stop("you are back (keyboard or mouse used)".to_owned()),
                (RunState::Running, true, OnActivity::Pause) => Decision::Pause("you are back (keyboard or mouse used)".to_owned()),
                (RunState::Paused, false, _) if c.idle_secs >= resume_after => Decision::Resume,
                _ => Decision::Continue,
            };
        }
        return Decision::Continue;
    }
    // Nothing is running.
    if let Some(t) = c.gpu_temp.filter(|t| *t > temp_limit - COOL_MARGIN) {
        return Decision::Wait(format!("the GPU is {t:.0} °C; it must cool below {:.0} °C first", temp_limit - COOL_MARGIN));
    }
    if mode == Mode::Manual {
        return Decision::Start;
    }
    if hold {
        return Decision::Wait("the last run was stopped or ended; press Start now to run again".to_owned());
    }
    if !cfg.enabled {
        return Decision::Wait("automatic running is off".to_owned());
    }
    if !c.gpu_present {
        return Decision::Wait("no NVIDIA GPU detected".to_owned());
    }
    if !window_ok {
        return Decision::Wait(format!("outside your allowed hours ({}–{})", hhmm(cfg.window_start_min), hhmm(cfg.window_end_min)));
    }
    if !ac_ok {
        return Decision::Wait("on battery; plug in to start".to_owned());
    }
    let need = u64::from(cfg.idle_minutes) * 60;
    if c.idle_secs < need {
        return Decision::Wait(format!(
            "waiting for {} min of no keyboard or mouse use ({} so far)",
            cfg.idle_minutes,
            fmt_dur(c.idle_secs)
        ));
    }
    // Only the owner's keyboard and mouse decide "away"; CPU load never does (a PC that is busy in the
    // background would otherwise never train). The GPU must be free, though: sharing it with a game or
    // a loaded model would slow both down.
    if let Some(u) = c.gpu_util.filter(|u| *u >= GPU_BUSY_PCT) {
        return Decision::Wait(format!("the GPU is busy with another program ({u:.0}% load); it starts when the GPU is free"));
    }
    Decision::Start
}

/// The plain-language "why is it waiting" lines for the Trainer page: what the rule looks at, and
/// the live values next to the limits.
pub fn waiting_why(
    cfg: &TrainerConfig,
    idle_secs: u64,
    gpu_util: Option<f32>,
    gpu_temp: Option<f32>,
    on_ac: Option<bool>,
    battery_pct: Option<f32>,
) -> Vec<String> {
    let need = u64::from(cfg.idle_minutes) * 60;
    let mark = |ok: bool| if ok { "ok" } else { "not yet" };
    let mut v = vec![
        "It starts by itself only when you are away and the GPU is free. How busy the CPU is does not matter, so a PC that is busy in the background can still train.".to_owned(),
        format!(
            "You are away: {} ({} of the {} min of no keyboard or mouse use).",
            mark(idle_secs >= need),
            fmt_dur(idle_secs),
            cfg.idle_minutes
        ),
    ];
    v.push(match gpu_util {
        Some(u) => format!("GPU is free: {} (load {u:.0}%, it must be under {GPU_BUSY_PCT:.0}%).", mark(u < GPU_BUSY_PCT)),
        None => "GPU is free: load not readable right now.".to_owned(),
    });
    if let Some(t) = gpu_temp {
        let limit = cfg.max_temp_c as f32 - COOL_MARGIN;
        v.push(format!("GPU is cool enough: {} ({t:.0} °C, it must be under {limit:.0} °C).", mark(t <= limit)));
    }
    v.push(power_line(cfg, on_ac, battery_pct));
    v
}

/// The "plugged in" line of the waiting box: the same rule `decide` uses.
pub fn power_line(cfg: &TrainerConfig, on_ac: Option<bool>, battery_pct: Option<f32>) -> String {
    let pct = battery_pct.map_or(String::new(), |p| format!(" at {p:.0}%"));
    match (cfg.ac_only, on_ac) {
        (true, Some(false)) => {
            format!("On AC power: not yet (the PC is running on its battery{pct}; it will not start by itself until you plug in).")
        }
        (true, Some(true)) => format!("On AC power: ok (plugged in{pct})."),
        (true, None) => "On AC power: ok (this PC does not report a battery, so it counts as plugged in).".to_owned(),
        (false, Some(false)) => format!("On AC power: not required (you allowed training on battery; the PC is on its battery{pct})."),
        (false, _) => "On AC power: not required (you allowed training on battery).".to_owned(),
    }
}

pub fn fmt_dur(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else if m > 0 {
        format!("{m} min {s:02} s")
    } else {
        format!("{s} s")
    }
}

// ---------------------------------------------------------------------------------------------
// Output lines
// ---------------------------------------------------------------------------------------------

/// Turns a byte stream into log lines. Carriage returns (progress bars) replace the previous
/// progress line instead of flooding the log; ANSI colour codes and control characters are
/// removed; very long lines are cut.
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct LineAsm {
    cur: Vec<u8>,
    last_progress: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl LineAsm {
    pub fn feed(&mut self, bytes: &[u8], emit: &mut dyn FnMut(String, bool)) {
        for &b in bytes {
            match b {
                b'\n' => {
                    self.flush(emit, false);
                }
                b'\r' => {
                    self.flush(emit, true);
                }
                _ => {
                    if self.cur.len() < MAX_LOG_LINE * 4 {
                        self.cur.push(b);
                    }
                }
            }
        }
    }

    pub fn finish(&mut self, emit: &mut dyn FnMut(String, bool)) {
        self.flush(emit, false);
    }

    fn flush(&mut self, emit: &mut dyn FnMut(String, bool), progress: bool) {
        if !self.cur.is_empty() {
            let text = clean_line(&String::from_utf8_lossy(&self.cur));
            self.cur.clear();
            if !text.is_empty() {
                emit(text, self.last_progress);
            }
            self.last_progress = progress;
        } else if !progress {
            self.last_progress = false;
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Removes ANSI escape sequences and control characters, and cuts the line.
pub fn clean_line(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    for n in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    it.next();
                    for n in it.by_ref() {
                        if n == '\u{7}' {
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if c == '\t' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
        if out.chars().count() >= MAX_LOG_LINE {
            out.push('…');
            break;
        }
    }
    out.trim_end().to_owned()
}

// ---------------------------------------------------------------------------------------------
// The supervisor thread
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Not running (waiting, stopped or finished).
    Idle,
    Running,
    Paused,
}

#[derive(Clone, Debug)]
pub struct View {
    pub config: TrainerConfig,
    pub config_error: Option<String>,
    pub confirmed: bool,
    pub phase: Phase,
    /// What is going on, in a sentence (why waiting, why it stopped, how it ended).
    pub status: String,
    /// Result of the last run: (ok, text).
    pub last_result: Option<(bool, String)>,
    pub mode: Mode,
    pub hold: bool,
    pub pid: Option<u32>,
    pub run_secs: u64,
    pub stats: Stats,
    pub idle_secs: u64,
    pub on_ac: Option<bool>,
    pub elevated: bool,
    pub log: VecDeque<String>,
}

pub enum Cmd {
    Start,
    Stop,
    Pause,
    Resume,
    SetConfig(Box<TrainerConfig>),
    Shutdown,
}

pub struct Trainer {
    shared: Arc<Mutex<View>>,
    tx: Sender<Cmd>,
}

impl Trainer {
    pub fn spawn(ctx: eframe::egui::Context, gpu: Arc<Gpu>) -> Self {
        let (config, config_error) = match load_config() {
            Ok(c) => (c, None),
            Err(e) => (TrainerConfig::default(), Some(e)),
        };
        let confirmed = !config.program.is_empty() && is_confirmed(&config);
        let view = View {
            config,
            config_error,
            confirmed,
            phase: Phase::Idle,
            status: "Starting…".to_owned(),
            last_result: None,
            mode: Mode::Auto,
            hold: false,
            pid: None,
            run_secs: 0,
            stats: load_stats(),
            idle_secs: 0,
            on_ac: None,
            elevated: false,
            log: VecDeque::new(),
        };
        let shared = Arc::new(Mutex::new(view));
        let (tx, rx) = channel();
        let s = Arc::clone(&shared);
        let _ = std::thread::Builder::new().name("trainer".to_owned()).spawn(move || worker(&ctx, &s, &rx, &gpu));
        Self { shared, tx }
    }

    pub fn view(&self) -> View {
        self.shared.lock().map(|v| v.clone()).unwrap_or_else(|p| p.into_inner().clone())
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

impl Drop for Trainer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

type LogFile = Arc<Mutex<Option<(std::fs::File, u64)>>>;

fn open_log() -> LogFile {
    let path = log_path();
    let _ = std::fs::create_dir_all(trainer_dir());
    if std::fs::metadata(&path).map(|m| m.len() > MAX_LOG_FILE).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let f = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
    let size = f.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    Arc::new(Mutex::new(f.map(|f| (f, size))))
}

fn local_minute() -> u16 {
    let t = crate::cmd::now_unix() + crate::cmd::local_offset_secs();
    (t.rem_euclid(86400) / 60) as u16
}

fn worker(ctx: &eframe::egui::Context, shared: &Arc<Mutex<View>>, rx: &Receiver<Cmd>, gpu: &Arc<Gpu>) {
    use std::io::Write;
    let mut proc: Option<sys::Proc> = None;
    let mut mode = Mode::Auto;
    let mut hold = false;
    let mut paused = false;
    let mut run_secs: u64 = 0;
    let mut last_tick = Instant::now();
    let mut last_save = Instant::now();
    let mut stats = shared.lock().map(|v| v.stats.clone()).unwrap_or_default();
    let mut status = String::new();
    let mut last_result: Option<(bool, String)> = None;
    let mut want_start = false;
    // The GPU was readable when the run started, and since when it is not (heat protection).
    let mut started_with_gpu = false;
    let mut temp_lost: Option<Instant> = None;
    let mut want_stop = false;
    let mut want_pause: Option<bool> = None;
    let log_file = open_log();

    let push_line = {
        let shared = Arc::clone(shared);
        let ctx = ctx.clone();
        let log_file = Arc::clone(&log_file);
        move |line: String, replace: bool| {
            if let Ok(mut v) = shared.lock() {
                if replace && !v.log.is_empty() {
                    v.log.pop_back();
                }
                if v.log.len() >= MAX_LOG_LINES {
                    v.log.pop_front();
                }
                v.log.push_back(line.clone());
            }
            if !replace {
                if let Ok(mut g) = log_file.lock() {
                    if let Some((f, size)) = g.as_mut() {
                        if *size < MAX_LOG_FILE {
                            let l = format!("{line}\n");
                            if f.write_all(l.as_bytes()).is_ok() {
                                *size += l.len() as u64;
                            }
                        }
                    }
                }
            }
            ctx.request_repaint();
        }
    };
    let sink: sys::Sink = Arc::new(push_line.clone());
    let note = |text: String| push_line(format!("── {text}"), false);

    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::Start) => want_start = !crate::startup::safe_mode(),
            Ok(Cmd::Stop) => want_stop = true,
            Ok(Cmd::Pause) => want_pause = Some(true),
            Ok(Cmd::Resume) => want_pause = Some(false),
            Ok(Cmd::SetConfig(c)) => {
                if let Ok(mut v) = shared.lock() {
                    if c.enabled && !v.config.enabled {
                        hold = false;
                    }
                    v.confirmed = !c.program.is_empty() && is_confirmed(&c);
                    v.config = *c;
                    v.config_error = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let (mut cfg, confirmed) = shared.lock().map(|v| (v.config.clone(), v.confirmed)).unwrap_or_default();
        if crate::startup::safe_mode() {
            cfg.enabled = false; // safe mode: the GPU Trainer stays off
        }
        let dt = last_tick.elapsed().as_secs();
        if dt > 0 {
            last_tick = Instant::now();
            if proc.is_some() && !paused {
                run_secs += dt;
                stats.total_secs += dt;
            }
        }
        // Keep the GPU numbers coming while we need them.
        if proc.is_some() {
            gpu.want(Duration::from_secs(10));
        } else if cfg.enabled {
            gpu.want_slow(Duration::from_secs(30)); // only deciding whether it is time to start
        }
        gpu.demo_load.store(proc.is_some() && !paused, std::sync::atomic::Ordering::Relaxed);
        let info = gpu.snapshot();
        let cond = Conditions {
            idle_secs: sys::idle_secs().unwrap_or(0),
            on_ac: sys::on_ac(),
            gpu_temp: info.max_temp(),
            gpu_util: info.samples.iter().filter_map(|s| s.util).fold(None, |a: Option<f32>, v| Some(a.map_or(v, |x| x.max(v)))),
            gpu_present: info.present(),
            minute_of_day: local_minute(),
            elevated: sys::elevated(),
        };

        // The process ended by itself?
        if let Some(p) = proc.as_mut() {
            if let Some(code) = p.try_wait() {
                proc = None;
                paused = false;
                mode = Mode::Auto;
                hold = true;
                stats.last_end = crate::cmd::now_unix();
                stats.last_exit = Some(code);
                save_stats(&stats);
                let (ok, text) = if code == 0 {
                    (true, "Training finished (exit code 0).".to_owned())
                } else {
                    (false, format!("The program stopped by itself with exit code {code}. Check the log below."))
                };
                note(text.clone());
                last_result = Some((ok, text));
            }
        }

        if proc.is_some() && started_with_gpu && cond.gpu_temp.is_none() {
            temp_lost.get_or_insert_with(Instant::now);
        } else {
            temp_lost = None;
        }
        let run = match (&proc, paused) {
            (None, _) => RunState::None,
            (Some(_), false) => RunState::Running,
            (Some(_), true) => RunState::Paused,
        };
        let mut decision = decide(&cfg, &cond, run, mode, hold);
        // nvidia-smi can fail or time out while the GPU is saturated. Without a temperature the
        // heat limit is blind, so a run does not continue unprotected for more than a minute.
        if temp_blind(temp_lost, Instant::now()) && !matches!(decision, Decision::Stop(_)) {
            decision = Decision::Stop("the GPU temperature could not be read for a minute".to_owned());
        }
        // Buttons.
        if want_stop {
            if proc.is_some() {
                decision = Decision::Stop("you pressed Stop".to_owned());
                // Stop means stop: do not start again by itself the next time you step away.
                hold = true;
            }
            if mode == Mode::Manual {
                mode = Mode::Auto;
            }
        } else if want_start && proc.is_none() {
            mode = Mode::Manual;
            hold = false;
            decision = decide(&cfg, &cond, RunState::None, Mode::Manual, false);
            if !matches!(decision, Decision::Start) {
                mode = Mode::Auto;
                last_result = Some((false, format!("Could not start: {}", reason_of(&decision))));
            }
        } else if let Some(p) = want_pause {
            decision = if p && run == RunState::Running {
                Decision::Pause("you pressed Pause".to_owned())
            } else if !p && run == RunState::Paused {
                Decision::Resume
            } else {
                decision
            };
        }
        want_start = false;
        want_stop = false;
        want_pause = None;

        let mut next_status = String::new();
        match decision {
            Decision::Wait(r) => next_status = format!("Waiting: {r}"),
            Decision::Start => {
                // Checked again here, not only when the config was loaded, so a confirmation that
                // was removed or changed since then cannot be used.
                if !(confirmed && is_confirmed(&cfg)) {
                    next_status = "Waiting: confirm the command under Settings first".to_owned();
                    mode = Mode::Auto;
                } else if let Err(e) = cfg.validate().and_then(|()| crate::trainer_setup::verify_if_bundled(&cfg)) {
                    next_status = format!("Waiting: {e}");
                    mode = Mode::Auto;
                    last_result = Some((false, e));
                    hold = true;
                } else {
                    let prog = cfg.resolved_program();
                    let wd = if cfg.work_dir.trim().is_empty() { None } else { Some(cfg.work_dir.trim().to_owned()) };
                    if !sys::program_exists(&prog) {
                        let e = format!("{prog} was not found");
                        next_status = format!("Waiting: {e}");
                        mode = Mode::Auto;
                        last_result = Some((false, e));
                        hold = true;
                    } else {
                        match sys::Proc::spawn(&prog, &cfg.args, wd.as_deref(), Arc::clone(&sink)) {
                            Ok(p) => {
                                note(format!(
                                    "Started {} ({})",
                                    safety::file_name(&prog),
                                    if mode == Mode::Manual { "by you" } else { "while you are away" }
                                ));
                                proc = Some(p);
                                started_with_gpu = cond.gpu_temp.is_some();
                                temp_lost = None;
                                paused = false;
                                run_secs = 0;
                                stats.runs += 1;
                                stats.last_start = crate::cmd::now_unix();
                                last_result = None;
                                save_stats(&stats);
                            }
                            Err(e) => {
                                note(format!("Could not start: {e}"));
                                last_result = Some((false, format!("Could not start: {e}")));
                                mode = Mode::Auto;
                                hold = true;
                            }
                        }
                    }
                }
            }
            Decision::Continue => {}
            Decision::Pause(r) => {
                if let Some(p) = proc.as_mut() {
                    match p.pause() {
                        Ok(()) => {
                            paused = true;
                            note(format!("Paused: {r}"));
                        }
                        Err(e) => {
                            // Pausing failed: stopping is always possible and always safe to resume from checkpoints.
                            note(format!("Could not pause ({e}); stopping instead"));
                            p.kill();
                            proc = None;
                            paused = false;
                            mode = Mode::Auto;
                            last_result = Some((true, format!("Stopped: {r}")));
                        }
                    }
                }
            }
            Decision::Resume => {
                if let Some(p) = proc.as_mut() {
                    p.resume();
                    paused = false;
                    note("Resumed".to_owned());
                }
            }
            Decision::Stop(r) => {
                if let Some(mut p) = proc.take() {
                    p.kill();
                    paused = false;
                    mode = Mode::Auto;
                    stats.last_end = crate::cmd::now_unix();
                    save_stats(&stats);
                    note(format!("Stopped: {r}"));
                    last_result = Some((true, format!("Stopped: {r}.")));
                }
            }
        }
        if proc.is_some() {
            next_status = if paused { "Paused".to_owned() } else { "Training is running".to_owned() };
        }
        status = if next_status.is_empty() { status } else { next_status };
        if last_save.elapsed() > Duration::from_secs(60) {
            last_save = Instant::now();
            if proc.is_some() {
                save_stats(&stats);
            }
        }
        if let Ok(mut v) = shared.lock() {
            v.phase = match (&proc, paused) {
                (None, _) => Phase::Idle,
                (Some(_), false) => Phase::Running,
                (Some(_), true) => Phase::Paused,
            };
            v.status = status.clone();
            v.last_result = last_result.clone();
            v.mode = mode;
            v.hold = hold;
            v.pid = proc.as_ref().map(sys::Proc::pid);
            v.run_secs = run_secs;
            v.stats = stats.clone();
            v.idle_secs = cond.idle_secs;
            v.on_ac = cond.on_ac;
            v.elevated = cond.elevated;
        }
        ctx.request_repaint_after(crate::pace::trainer_repaint(proc.is_some()));
    }
    if let Some(mut p) = proc.take() {
        p.kill();
        save_stats(&stats);
    }
}

fn reason_of(d: &Decision) -> String {
    match d {
        Decision::Wait(r) | Decision::Pause(r) | Decision::Stop(r) => r.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> TrainerConfig {
        TrainerConfig {
            enabled: true,
            program: "wsl.exe".to_owned(),
            args: vec!["-e".into(), "bash".into(), "-lc".into(), "cd ~/t && python train.py".into()],
            ..TrainerConfig::default()
        }
    }

    fn cond() -> Conditions {
        Conditions {
            idle_secs: 900,
            on_ac: Some(true),
            gpu_temp: Some(50.0),
            gpu_util: Some(3.0),
            gpu_present: true,
            minute_of_day: 12 * 60,
            elevated: false,
        }
    }

    #[test]
    fn validation_accepts_the_presets_and_refuses_shells() {
        assert!(cfg().validate().is_ok());
        for (_, prog, args, _) in PRESETS {
            let c = TrainerConfig {
                program: (*prog).to_owned(),
                args: args.iter().map(|s| (*s).to_owned()).collect(),
                ..TrainerConfig::default()
            };
            assert!(c.validate().is_ok(), "{prog}");
        }
        for bad in [
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            r"C:\tools\run.bat",
            r"\\server\share\x.exe",
            r"C:\a\..\b\x.exe",
            "python.exe",
            "",
            r"C:\Windows\System32\bash.exe",
        ] {
            let c = TrainerConfig { program: bad.to_owned(), ..TrainerConfig::default() };
            assert!(c.validate().is_err(), "{bad}");
        }
        let mut c = cfg();
        c.args.push("a\nb".into());
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.work_dir = r"\\server\x".into();
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.max_temp_c = 120;
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.window_enabled = true;
        c.window_start_min = 600;
        c.window_end_min = 600;
        assert!(c.validate().is_err());
    }

    #[test]
    fn fingerprint_changes_with_the_command() {
        let a = cfg();
        let mut b = cfg();
        assert_eq!(a.fingerprint(), b.fingerprint());
        b.args[3].push('x');
        assert_ne!(a.fingerprint(), b.fingerprint());
        let mut c = cfg();
        c.work_dir = r"D:\train".into();
        assert_ne!(a.fingerprint(), c.fingerprint());
        // Timing settings do not need a new confirmation.
        let mut d = cfg();
        d.idle_minutes = 30;
        assert_eq!(a.fingerprint(), d.fingerprint());
        // Argument boundaries matter: ["ab"] is not ["a","b"].
        let mut e = cfg();
        e.args = vec!["ab".into()];
        let mut f = cfg();
        f.args = vec!["a".into(), "b".into()];
        assert_ne!(e.fingerprint(), f.fingerprint());
    }

    #[test]
    fn confirmation_is_bound_to_the_fingerprint() {
        let c = cfg();
        confirm(&c).unwrap();
        assert!(is_confirmed(&c));
        let mut other = cfg();
        other.args[3] = "rm -rf ~".into();
        assert!(!is_confirmed(&other));
    }

    #[test]
    fn window_crosses_midnight() {
        assert!(in_window(23 * 60, 7 * 60, 23 * 60 + 30));
        assert!(in_window(23 * 60, 7 * 60, 3 * 60));
        assert!(!in_window(23 * 60, 7 * 60, 12 * 60));
        assert!(!in_window(23 * 60, 7 * 60, 7 * 60));
        assert!(in_window(9 * 60, 17 * 60, 9 * 60));
        assert!(!in_window(9 * 60, 17 * 60, 17 * 60));
        assert_eq!(hhmm(23 * 60 + 5), "23:05");
    }

    #[test]
    fn the_waiting_explanation_names_the_rule_and_the_live_values() {
        let c = cfg();
        let t = waiting_why(&c, 120, Some(55.0), Some(50.0), Some(true), Some(80.0)).join("\n");
        assert!(t.contains("does not matter"), "{t}");
        assert!(t.contains("You are away: not yet") && t.contains("2 min 00 s of the 10 min"), "{t}");
        assert!(t.contains("GPU is free: not yet (load 55%, it must be under 40%)"), "{t}");
        assert!(t.contains("cool enough: ok (50 °C"), "{t}");
        let t = waiting_why(&c, 3600, None, None, None, None).join("\n");
        assert!(t.contains("You are away: ok") && t.contains("load not readable"), "{t}");
    }

    #[test]
    fn the_waiting_box_says_whether_the_pc_is_plugged_in() {
        let c = cfg();
        assert!(c.ac_only, "training waits for AC power unless the owner turns that off");
        let on_ac = waiting_why(&c, 120, None, None, Some(true), Some(80.0)).join("\n");
        assert!(on_ac.contains("On AC power: ok (plugged in at 80%)"), "{on_ac}");
        let on_bat = waiting_why(&c, 3600, None, None, Some(false), Some(62.0)).join("\n");
        assert!(
            on_bat.contains("On AC power: not yet") && on_bat.contains("battery at 62%") && on_bat.contains("until you plug in"),
            "{on_bat}"
        );
        let desktop = waiting_why(&c, 3600, None, None, None, None).join("\n");
        assert!(desktop.contains("On AC power: ok") && desktop.contains("does not report a battery"), "{desktop}");
        let mut allowed = cfg();
        allowed.ac_only = false;
        let t = waiting_why(&allowed, 3600, None, None, Some(false), Some(62.0)).join("\n");
        assert!(t.contains("not required"), "{t}");
    }

    #[test]
    fn on_battery_never_starts_by_itself_but_a_manual_start_is_the_owners_call() {
        let c = cfg();
        let mut x = cond();
        x.on_ac = Some(false);
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("plug in")));
        assert_eq!(decide(&c, &x, RunState::None, Mode::Manual, false), Decision::Start);
        // and a run that was started automatically stops when the charger is pulled
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Stop(r) if r.contains("battery")));
        x.on_ac = Some(true);
        assert_eq!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Start);
    }

    #[test]
    fn a_busy_cpu_never_blocks_the_trainer_but_a_busy_gpu_does() {
        // The rule has no CPU input at all: Conditions carries only idle time, power, GPU load and heat.
        let c = cfg();
        let mut x = cond();
        x.gpu_util = Some(39.0);
        assert_eq!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Start);
        x.gpu_util = Some(95.0);
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(_)));
        // a manual Start now and a run that is already going ignore the load of other programs
        assert_eq!(decide(&c, &x, RunState::None, Mode::Manual, false), Decision::Start);
        assert_eq!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Continue);
        // being at the keyboard is what means "not away"
        x.gpu_util = Some(1.0);
        x.idle_secs = 30;
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("no keyboard or mouse")));
    }

    #[test]
    fn starts_only_when_everything_is_right() {
        let c = cfg();
        assert_eq!(decide(&c, &cond(), RunState::None, Mode::Auto, false), Decision::Start);
        let mut x = cond();
        x.idle_secs = 120;
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("10 min")));
        let mut x = cond();
        x.on_ac = Some(false);
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("battery")));
        let mut x = cond();
        x.on_ac = None; // unknown power source: allowed
        assert_eq!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Start);
        let mut x = cond();
        x.gpu_temp = Some(80.0); // above limit - margin
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("cool")));
        let mut x = cond();
        x.gpu_present = false;
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(_)));
        let mut x = cond();
        x.gpu_util = Some(GPU_BUSY_PCT);
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("busy with another program")));
        x.gpu_util = None; // not readable: the temperature rules still protect the card
        assert_eq!(decide(&c, &x, RunState::None, Mode::Auto, false), Decision::Start);
        let mut off = cfg();
        off.enabled = false;
        assert!(matches!(decide(&off, &cond(), RunState::None, Mode::Auto, false), Decision::Wait(_)));
        assert!(matches!(decide(&c, &cond(), RunState::None, Mode::Auto, true), Decision::Wait(_)));
        let mut w = cfg();
        w.window_enabled = true;
        assert!(matches!(decide(&w, &cond(), RunState::None, Mode::Auto, false), Decision::Wait(r) if r.contains("hours")));
        let mut x = cond();
        x.minute_of_day = 2 * 60;
        assert_eq!(decide(&w, &x, RunState::None, Mode::Auto, false), Decision::Start);
    }

    #[test]
    fn manual_start_ignores_idle_but_not_heat_or_admin() {
        let c = TrainerConfig { enabled: false, ..cfg() };
        let mut x = cond();
        x.idle_secs = 0;
        x.on_ac = Some(false);
        assert_eq!(decide(&c, &x, RunState::None, Mode::Manual, false), Decision::Start);
        x.gpu_temp = Some(90.0);
        assert!(matches!(decide(&c, &x, RunState::None, Mode::Manual, false), Decision::Wait(_)));
        let mut y = cond();
        y.elevated = true;
        assert!(matches!(decide(&c, &y, RunState::None, Mode::Manual, false), Decision::Wait(r) if r.contains("administrator")));
        assert!(matches!(decide(&c, &y, RunState::Running, Mode::Manual, false), Decision::Stop(_)));
    }

    #[test]
    fn stops_or_pauses_when_the_user_returns() {
        let mut c = cfg();
        let mut x = cond();
        x.idle_secs = 1;
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Stop(r) if r.contains("back")));
        c.on_activity = OnActivity::Pause;
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Pause(_)));
        // Still busy: stay paused. Idle for 2 minutes: resume.
        assert_eq!(decide(&c, &x, RunState::Paused, Mode::Auto, false), Decision::Continue);
        x.idle_secs = 130;
        assert_eq!(decide(&c, &x, RunState::Paused, Mode::Auto, false), Decision::Resume);
        // Manual runs are not interrupted by activity.
        x.idle_secs = 0;
        assert_eq!(decide(&c, &x, RunState::Running, Mode::Manual, false), Decision::Continue);
    }

    #[test]
    fn heat_battery_and_hours_stop_a_run() {
        let c = cfg();
        let mut x = cond();
        x.gpu_temp = Some(84.0);
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Stop(r) if r.contains("84")));
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Manual, false), Decision::Stop(_)));
        assert!(matches!(decide(&c, &x, RunState::Paused, Mode::Auto, false), Decision::Stop(_)));
        let mut x = cond();
        x.on_ac = Some(false);
        assert!(matches!(decide(&c, &x, RunState::Running, Mode::Auto, false), Decision::Stop(r) if r.contains("battery")));
        let mut w = cfg();
        w.window_enabled = true;
        assert!(matches!(decide(&w, &cond(), RunState::Running, Mode::Auto, false), Decision::Stop(r) if r.contains("hours")));
        let mut off = cfg();
        off.enabled = false;
        assert!(matches!(decide(&off, &cond(), RunState::Running, Mode::Auto, false), Decision::Stop(_)));
        assert_eq!(decide(&c, &cond(), RunState::Running, Mode::Auto, false), Decision::Continue);
    }

    fn lines(chunks: &[&[u8]]) -> Vec<(String, bool)> {
        let mut a = LineAsm::default();
        let mut out = Vec::new();
        for c in chunks {
            a.feed(c, &mut |s, r| out.push((s, r)));
        }
        a.finish(&mut |s, r| out.push((s, r)));
        out
    }

    #[test]
    fn progress_bars_replace_instead_of_flooding() {
        let v = lines(&[b"start\n10%\r20%\r30%\r\ndone\n"]);
        assert_eq!(
            v,
            vec![("start".into(), false), ("10%".into(), false), ("20%".into(), true), ("30%".into(), true), ("done".into(), false)]
        );
        // Split across chunks, CRLF endings and blank lines.
        let v = lines(&[b"a\r", b"\nb\n\n\nc"]);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(v.iter().all(|x| !x.1));
    }

    #[test]
    fn ansi_and_control_characters_are_removed_and_long_lines_cut() {
        assert_eq!(clean_line("\u{1b}[31mred\u{1b}[0m\u{7}\tok"), "red ok");
        assert_eq!(clean_line("\u{1b}]0;title\u{7}hello"), "hello");
        let long = "x".repeat(5000);
        assert!(clean_line(&long).chars().count() <= MAX_LOG_LINE + 1);
        let v = lines(&[long.as_bytes(), b"\n"]);
        assert!(v[0].0.chars().count() <= MAX_LOG_LINE + 1);
        // Invalid UTF-8 never panics.
        let v = lines(&[&[0xff, 0xfe, b'\n']]);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn a_run_without_a_temperature_is_stopped_after_a_minute() {
        let now = Instant::now();
        assert!(!temp_blind(None, now));
        assert!(!temp_blind(now.checked_sub(Duration::from_secs(10)), now));
        assert!(temp_blind(now.checked_sub(Duration::from_secs(61)), now));
    }

    #[test]
    fn durations_read_well() {
        assert_eq!(fmt_dur(5), "5 s");
        assert_eq!(fmt_dur(125), "2 min 05 s");
        assert_eq!(fmt_dur(3 * 3600 + 7 * 60), "3 h 07 min");
        let s = Stats { total_secs: 5400, ..Stats::default() };
        assert!((s.hours() - 1.5).abs() < 1e-9);
    }
}
