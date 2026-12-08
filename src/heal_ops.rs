//! Self-healing (v0.9.4): the parts that touch the PC. Reading, starting Ollama, clearing old
//! temporary files, backups, the "did the last run end cleanly" marker. Everything runs as the
//! signed-in user; nothing asks for administrator rights. A fix that Windows refuses for lack of
//! rights comes back as `FixError::NeedsAdmin` and the page shows plain steps instead.
//!
//! All of it runs on worker threads; the page only polls.

#![forbid(unsafe_code)]
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::heal::{
    allowed, backup_root, backup_settings, index_backup_path, read_settings_file, restore_settings, settings_path, Check, CrashObs, Fix,
    FixError, HealSettings, IndexObs, Observation, SETTINGS_FILES,
};
use crate::knowledge::{Index, Knowledge};

// ---------------------------------------------------------------------------------------------
// Ollama
// ---------------------------------------------------------------------------------------------

pub const OLLAMA_ADDR: &str = "127.0.0.1:11434";

/// True when something answers `GET /api/version` on loopback with HTTP 200. A raw, tiny request:
/// no redirects, no proxy, no name lookup, and nothing is sent anywhere but this PC.
pub fn ollama_up() -> bool {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    let Ok(addr) = OLLAMA_ADDR.parse::<SocketAddr>() else { return false };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    if s.write_all(b"GET /api/version HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").is_err() {
        return false;
    }
    let mut buf = [0u8; 64];
    let n = s.read(&mut buf).unwrap_or(0);
    is_http_200(&buf[..n])
}

pub fn is_http_200(head: &[u8]) -> bool {
    head.starts_with(b"HTTP/1.0 200") || head.starts_with(b"HTTP/1.1 200")
}

/// Where Ollama is installed, if it is: its normal per-user and per-machine folders only.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum OllamaExe {
    /// `ollama app.exe` (the tray app that starts the server).
    App(PathBuf),
    /// `ollama.exe`, started with `serve`.
    Cli(PathBuf),
}

pub fn pick_ollama(candidates: &[PathBuf]) -> Option<OllamaExe> {
    let is_file = |p: &PathBuf| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    let lower = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    candidates
        .iter()
        .find(|p| is_file(p) && lower(p) == "ollama app.exe")
        .map(|p| OllamaExe::App(p.clone()))
        .or_else(|| candidates.iter().find(|p| is_file(p) && lower(p) == "ollama.exe").map(|p| OllamaExe::Cli(p.clone())))
}

fn ollama_candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramFiles};
        let mut v = Vec::new();
        if let Some(l) = crate::cmd::known_folder(&FOLDERID_LocalAppData) {
            v.push(PathBuf::from(&l).join("Programs").join("Ollama").join("ollama app.exe"));
            v.push(PathBuf::from(&l).join("Programs").join("Ollama").join("ollama.exe"));
        }
        if let Some(p) = crate::cmd::known_folder(&FOLDERID_ProgramFiles) {
            v.push(PathBuf::from(&p).join("Ollama").join("ollama app.exe"));
            v.push(PathBuf::from(&p).join("Ollama").join("ollama.exe"));
        }
        v
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn ollama_installed() -> Option<OllamaExe> {
    pick_ollama(&ollama_candidates())
}

/// Starts Ollama as the user and waits up to 25 seconds for it to answer.
pub(crate) fn start_ollama() -> Result<String, FixError> {
    let Some(exe) = ollama_installed() else {
        return Err(FixError::Failed("Ollama is not installed in its usual folder".to_owned()));
    };
    let mut cmd = match &exe {
        OllamaExe::App(p) => std::process::Command::new(p),
        OllamaExe::Cli(p) => {
            let mut c = std::process::Command::new(p);
            c.arg("serve");
            c
        }
    };
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::cmd::CREATE_NO_WINDOW);
    }
    // The child is left running on its own; this app does not own it.
    cmd.spawn().map_err(|e| FixError::Failed(format!("could not start Ollama: {e}")))?;
    for _ in 0..25 {
        std::thread::sleep(Duration::from_secs(1));
        if ollama_up() {
            return Ok("Ollama restarted and answering".to_owned());
        }
    }
    Err(FixError::Failed("Ollama was started but is not answering yet; it will be checked again".to_owned()))
}

// ---------------------------------------------------------------------------------------------
// Old temporary files
// ---------------------------------------------------------------------------------------------

pub const TEMP_MAX_AGE_SECS: u64 = 7 * 24 * 3600;
const WALK_CAP: usize = 200_000;
const DEPTH_CAP: usize = 12;

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct CleanReport {
    pub files: usize,
    pub bytes: u64,
    /// In use, no permission, or a link that was not followed.
    pub skipped: usize,
}

fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

/// Deletes (or, with `dry_run`, only counts) plain files under `root` that nobody has changed for
/// `min_age`. Never follows a link or junction, never touches a file newer than `min_age`, never
/// leaves `root`, only removes folders that end up empty and are themselves old.
pub fn clean_old_files(root: &Path, min_age: Duration, now: SystemTime, dry_run: bool) -> CleanReport {
    clean_with(root, min_age, now, dry_run, true)
}

/// `check_created`: a file also has to have been *created* `min_age` ago, so a file that was copied
/// here yesterday with an old "modified" date is left alone. (Tests turn it off because a test
/// cannot back-date the creation time.)
fn clean_with(root: &Path, min_age: Duration, now: SystemTime, dry_run: bool, check_created: bool) -> CleanReport {
    let mut rep = CleanReport::default();
    let mut seen = 0usize;
    let age = Age { min_age, now, check_created };
    clean_dir(root, &age, dry_run, 0, &mut seen, &mut rep);
    rep
}

#[derive(Clone, Copy)]
struct Age {
    min_age: Duration,
    now: SystemTime,
    check_created: bool,
}

fn old_enough(m: &std::fs::Metadata, a: &Age) -> bool {
    let mut newest = m.modified().ok();
    if a.check_created {
        newest = [newest, m.created().ok()].into_iter().flatten().max();
    }
    newest.is_some_and(|t| a.now.duration_since(t).is_ok_and(|d| d >= a.min_age))
}

fn clean_dir(dir: &Path, age: &Age, dry: bool, depth: usize, seen: &mut usize, rep: &mut CleanReport) {
    if depth > DEPTH_CAP {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        *seen += 1;
        if *seen > WALK_CAP {
            return;
        }
        let p = e.path();
        let Ok(m) = std::fs::symlink_metadata(&p) else { continue };
        if is_link(&m) {
            rep.skipped += 1;
            continue;
        }
        if m.is_dir() {
            clean_dir(&p, age, dry, depth + 1, seen, rep);
            if !dry && old_enough(&m, age) {
                let _ = std::fs::remove_dir(&p); // only succeeds when empty
            }
        } else if m.is_file() && old_enough(&m, age) {
            if dry {
                rep.files += 1;
                rep.bytes += m.len();
            } else {
                match std::fs::remove_file(&p) {
                    Ok(()) => {
                        rep.files += 1;
                        rep.bytes += m.len();
                    }
                    Err(_) => rep.skipped += 1,
                }
            }
        }
    }
}

/// True when `p` is exactly a user's `...\AppData\Local\Temp`. Anything else is refused, so a wrong
/// or poisoned path can never turn this into "delete files somewhere else".
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_user_temp_root(p: &str) -> bool {
    if !crate::safety::is_plain_local_path(p) {
        return false;
    }
    let n = p.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
    let parts: Vec<&str> = n.split('\\').collect();
    parts.len() >= 5 && parts[parts.len() - 3..] == ["appdata", "local", "temp"] && parts.iter().all(|c| !c.is_empty())
}

/// `%LocalAppData%\Temp` from the shell's known folders (never from the environment). None on the preview build.
pub fn user_temp_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        let l = crate::cmd::known_folder(&FOLDERID_LocalAppData)?;
        let p = format!(r"{}\Temp", l.trim_end_matches('\\'));
        (is_user_temp_root(&p) && !crate::know_ingest::is_link_path(Path::new(&p))).then(|| PathBuf::from(p))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Leftovers of this app's own atomic writes (`*.tmp`, `*.tmp123`, `index.bin.tmp`) older than an hour.
pub fn clean_app_leftovers(dirs: &[PathBuf], now: SystemTime, dry_run: bool) -> CleanReport {
    clean_leftovers_with(dirs, &Age { min_age: Duration::from_secs(3600), now, check_created: true }, dry_run)
}

fn clean_leftovers_with(dirs: &[PathBuf], age: &Age, dry_run: bool) -> CleanReport {
    let mut rep = CleanReport::default();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            let is_tmp = ext == "tmp" || (ext.starts_with("tmp") && ext[3..].chars().all(|c| c.is_ascii_digit()));
            if !is_tmp {
                continue;
            }
            let Ok(m) = std::fs::symlink_metadata(&p) else { continue };
            if !m.is_file() || is_link(&m) || !old_enough(&m, age) {
                continue;
            }
            if dry_run || std::fs::remove_file(&p).is_ok() {
                rep.files += 1;
                rep.bytes += m.len();
            } else {
                rep.skipped += 1;
            }
        }
    }
    rep
}

pub fn app_dirs() -> Vec<PathBuf> {
    let base = crate::cmd::app_config_dir();
    vec![base.clone(), base.join("agents"), base.join("trainer"), crate::knowledge::index_dir(), backup_root()]
}

fn clean_temp(dry: bool) -> CleanReport {
    let now = SystemTime::now();
    let mut r = clean_app_leftovers(&app_dirs(), now, dry);
    if let Some(root) = user_temp_root() {
        let t = clean_old_files(&root, Duration::from_secs(TEMP_MAX_AGE_SECS), now, dry);
        r.files += t.files;
        r.bytes += t.bytes;
        r.skipped += t.skipped;
    }
    r
}

// ---------------------------------------------------------------------------------------------
// Settings, index, backups
// ---------------------------------------------------------------------------------------------

pub fn observe_files(root: &Path) -> Vec<crate::heal::FileObs> {
    SETTINGS_FILES
        .iter()
        .filter_map(|(n, _)| {
            let p = settings_path(n)?;
            let problem = read_settings_file(&p).err();
            let has_backup = !crate::heal::list_backups(root, n).is_empty();
            Some(crate::heal::FileObs { name: (*n).to_owned(), problem, has_backup })
        })
        .collect()
}

pub fn observe_index(dir: &Path, root: &Path) -> IndexObs {
    let bin = dir.join("index.bin");
    let has_backup = Index::quick_check(&index_backup_path(root)).is_ok();
    let problem = match std::fs::metadata(&bin) {
        Ok(_) => Index::quick_check(&bin).err(),
        Err(_) => {
            let set_aside = std::fs::read_dir(dir)
                .map(|d| d.filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().starts_with("index.damaged")))
                .unwrap_or(false);
            set_aside.then(|| "the damaged file was set aside and nothing replaced it".to_owned())
        }
    };
    IndexObs { problem, has_backup }
}

/// Rotating "last good" copies of the settings files, and a daily copy of a healthy index.
pub fn run_backups(root: &Path, now: i64, index_dir: &Path, indexer_idle: bool) -> Vec<String> {
    let mut notes = Vec::new();
    for (n, _) in SETTINGS_FILES {
        if let Some(p) = settings_path(n) {
            match backup_settings(root, n, &p, now) {
                Ok(true) => notes.push(format!("backed up {n}")),
                Ok(false) => {}
                Err(_) => {} // damaged or unreadable: never copied over a good backup
            }
        }
    }
    if indexer_idle && backup_index(root, now, index_dir) == Ok(true) {
        notes.push("backed up the Know my PC index".to_owned());
    }
    notes
}

const INDEX_BACKUP_EVERY_SECS: u64 = 24 * 3600;
const INDEX_BACKUP_MAX_BYTES: u64 = 1 << 30;

/// Copies a healthy `index.bin` to `backups/index/last-good.bin` at most once a day. The copy goes
/// through a temporary file and is checked before it replaces the old one.
pub fn backup_index(root: &Path, now: i64, dir: &Path) -> Result<bool, String> {
    let _ = now;
    let src = dir.join("index.bin");
    let Ok(m) = std::fs::metadata(&src) else { return Ok(false) };
    if m.len() > INDEX_BACKUP_MAX_BYTES || Index::quick_check(&src).is_err() {
        return Ok(false);
    }
    let dest = index_backup_path(root);
    if let Ok(dm) = std::fs::metadata(&dest) {
        let fresh = dm
            .modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|d| d.as_secs() < INDEX_BACKUP_EVERY_SECS);
        if fresh && Index::quick_check(&dest).is_ok() {
            return Ok(false);
        }
    }
    std::fs::create_dir_all(dest.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    let tmp = dest.with_extension("tmp");
    std::fs::copy(&src, &tmp).map_err(|e| e.to_string())?;
    if Index::quick_check(&tmp).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err("the copy did not verify".to_owned());
    }
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Puts the last-good index back. The damaged file is kept as `index.damaged-<unix>`.
pub fn restore_index(root: &Path, dir: &Path, now: i64) -> Result<String, String> {
    let bak = index_backup_path(root);
    Index::quick_check(&bak).map_err(|e| format!("the backup is not usable: {e}"))?;
    let bin = dir.join("index.bin");
    if bin.exists() {
        std::fs::rename(&bin, dir.join(format!("index.damaged-{now}")))
            .map_err(|e| format!("could not set the damaged index aside: {e}"))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("index.bin.tmp");
    std::fs::copy(&bak, &tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &bin).map_err(|e| e.to_string())?;
    let at = std::fs::metadata(&bak)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    Ok(format!("restored from the backup of {}", crate::cmd::local_stamp(at)))
}

// ---------------------------------------------------------------------------------------------
// The "last run ended cleanly" marker
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub pid: u32,
    pub started: i64,
    pub version: String,
    pub clean: bool,
    #[serde(default)]
    pub safe_mode: bool,
}

fn session_path() -> PathBuf {
    crate::cmd::app_config_dir().join("session.json")
}

pub fn read_session() -> Option<Session> {
    serde_json::from_str(&std::fs::read_to_string(session_path()).ok()?).ok()
}

fn write_session(s: &Session) {
    if let Ok(t) = serde_json::to_string(s) {
        let _ = crate::agents::write_atomic(&session_path(), &t);
    }
}

/// What the watchdog saw when the main window's process ended: (pid, exit code).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastExit {
    pub pid: u32,
    pub code: u32,
    pub at: i64,
}

fn last_exit_path() -> PathBuf {
    crate::cmd::app_config_dir().join("last-exit.json")
}

pub fn write_last_exit(e: &LastExit) {
    if let Ok(t) = serde_json::to_string(e) {
        let _ = crate::agents::write_atomic(&last_exit_path(), &t);
    }
}

fn read_last_exit() -> Option<LastExit> {
    serde_json::from_str(&std::fs::read_to_string(last_exit_path()).ok()?).ok()
}

/// Decides from the previous marker whether the last run crashed. A run that did not mark itself
/// clean only counts as a crash when there is evidence of one (the watchdog saw a crash exit code,
/// or the panic hook wrote crash.log): Windows ending the session at log-off or shutdown also
/// leaves no clean marker and must not be reported as a crash. `alive`: that process still runs.
pub fn crash_from_previous(prev: Option<&Session>, alive: bool, now: i64, note: String, exit: Option<&LastExit>) -> Option<CrashObs> {
    let p = prev?;
    if p.clean || alive {
        return None;
    }
    let seen_crash = exit.is_some_and(|e| e.pid == p.pid && crate::watchdog::is_crash_code(e.code));
    if !seen_crash && note.is_empty() {
        return None;
    }
    Some(CrashObs { at: now, version: p.version.clone(), note })
}

/// The last block of crash.log, when the file was written after `since`.
fn recent_crash_note(since: i64) -> String {
    let path = crate::cmd::app_config_dir().join("crash.log");
    let Ok(m) = std::fs::metadata(&path) else { return String::new() };
    let modified = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    if modified < since {
        return String::new();
    }
    let Ok(text) = std::fs::read_to_string(&path) else { return String::new() };
    let tail: Vec<&str> = text.lines().rev().take(12).collect();
    // the line that follows the last "-----" header is the message
    tail.iter().rev().skip_while(|l| !l.starts_with("-----")).nth(1).map(|l| (*l).to_owned()).unwrap_or_default()
}

/// Called once when the window is about to open. Returns what the previous run left behind.
pub fn session_begin(now: i64, safe_mode: bool, recovered: bool) -> Option<CrashObs> {
    let prev = read_session();
    let alive = prev.as_ref().is_some_and(|p| p.pid != std::process::id() && crate::procs::creation_time(p.pid).is_some());
    let note = prev.as_ref().map_or(String::new(), |p| recent_crash_note(p.started));
    let crash = crash_from_previous(prev.as_ref(), alive, now, note, read_last_exit().as_ref());
    write_session(&Session {
        pid: std::process::id(),
        started: now,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        clean: false,
        safe_mode,
    });
    let mut notes = Vec::new();
    if crash.is_some() && !recovered {
        notes.push(crate::heal::Event {
            at: now,
            kind: crate::heal::EventKind::Problem,
            check: Check::Crash,
            text: "the last run of Windows Toolbox did not close normally".to_owned(),
        });
    }
    if safe_mode {
        notes.push(crate::heal::Event {
            at: now,
            kind: crate::heal::EventKind::Note,
            check: Check::Crash,
            text: "started in safe mode".to_owned(),
        });
    }
    crate::heal::append_log(&crate::heal::log_path(), &notes);
    crash
}

/// Called when the window closed normally.
pub fn session_end() {
    if let Some(mut s) = read_session() {
        if s.pid == std::process::id() {
            s.clean = true;
            write_session(&s);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// One round of checks, and running a fix
// ---------------------------------------------------------------------------------------------

/// What the page hands to the worker (copied from the sampler and the GPU reader on the UI thread).
#[derive(Clone)]
pub struct CollectInput {
    pub settings: HealSettings,
    pub procs: Vec<crate::procs::ProcRow>,
    pub disks: Vec<crate::procs::DiskRow>,
    pub have_stats: bool,
    pub gpu_temp: Option<f32>,
    pub gpu_limit: u32,
    pub trainer_running: bool,
    pub battery: Option<crate::battery::Obs>,
    pub crash: Option<CrashObs>,
    pub safe_mode: bool,
    pub know: Option<Knowledge>,
    pub indexer_idle: bool,
}

pub fn system_drive() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_Windows;
        if let Some(w) = crate::cmd::known_folder(&FOLDERID_Windows) {
            return w.chars().take(2).collect();
        }
        "C:".to_owned()
    }
    #[cfg(not(windows))]
    {
        "/".to_owned()
    }
}

/// Runs every enabled check once. Blocking: worker thread only.
pub fn collect(i: &CollectInput, now: i64) -> (Observation, Vec<String>) {
    let s = &i.settings;
    let on = |c: Check| s.mode(c) != crate::heal::Mode::Off;
    let root = backup_root();
    let mut obs =
        Observation { gpu_limit: i.gpu_limit, trainer_running: i.trainer_running, safe_mode: i.safe_mode, ..Observation::default() };
    obs.system_drive = system_drive();

    if on(Check::Services) {
        match crate::manage::imp::load_services() {
            Ok(v) => obs.services = Some(v),
            Err(e) => obs.notes.push((Check::Services, crate::safety::clip_text(&e, 100))),
        }
    }
    if on(Check::Ollama) {
        obs.ollama_installed = ollama_installed().is_some() || crate::llm::demo_mode();
        if obs.ollama_installed {
            obs.ollama_responding = Some(ollama_up());
        }
    }
    if on(Check::Disk) && i.have_stats {
        obs.disk_rows = i.disks.clone();
        let low = crate::heal::eval_disk(&obs.disk_rows, &obs.system_drive, s, None).is_some();
        if low {
            let r = clean_temp(true);
            obs.temp_preview = Some((r.files, r.bytes));
        }
    }
    if on(Check::Hog) && i.have_stats {
        obs.procs = Some(i.procs.clone());
    }
    if on(Check::GpuTemp) {
        obs.gpu_temp = i.gpu_temp;
    }
    if on(Check::Battery) {
        obs.battery = i.battery.clone();
    }
    if on(Check::Config) {
        obs.files = Some(observe_files(&root));
    }
    if on(Check::Index) {
        if let Some(k) = &i.know {
            if k.loaded() {
                obs.index = Some(observe_index(&k.dir, &root));
            }
        }
    }
    obs.crash = i.crash.clone();
    let notes = if s.enabled { run_backups(&root, now, &crate::knowledge::index_dir(), i.indexer_idle) } else { Vec::new() };
    (obs, notes)
}

fn needs_admin(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("access denied") || m.contains("administrator")
}

/// Runs one allow-listed fix. Blocking: worker thread only. The allow-list is checked again here.
pub fn run_fix(fix: &Fix, know: Option<&Knowledge>, now: i64) -> Result<String, FixError> {
    if !allowed(fix.check(), fix) {
        return Err(FixError::Failed("that fix is not on the allow-list".to_owned()));
    }
    match fix {
        Fix::StartService(name) => match crate::manage::imp::service_control(name, crate::manage::SvcOp::Start) {
            Ok(_) => Ok(format!("{name} started")),
            Err(e) if needs_admin(&e) => Err(FixError::NeedsAdmin(format!(
                "Windows only lets administrators start “{name}”. Open Services, find it, right-click → Start; or close Windows Toolbox and open it again with “Run as administrator”, then press the button again."
            ))),
            Err(e) => Err(FixError::Failed(crate::safety::clip_text(&e, 160))),
        },
        Fix::StartOllama => start_ollama(),
        Fix::LowerPriority { pid, name, created } => crate::procs::set_priority(*pid, name, *created, crate::procs::Priority::BelowNormal)
            .map(|()| format!("{name} now runs at Below normal priority"))
            .map_err(|e| FixError::Failed(crate::safety::clip_text(&e, 160))),
        Fix::CleanTemp => {
            let r = clean_temp(false);
            Ok(format!("{} old files removed, {} freed{}", r.files, crate::procs::fmt_bytes(r.bytes), if r.skipped > 0 { format!(" ({} in use were left)", r.skipped) } else { String::new() }))
        }
        Fix::RestoreSettings(name) => {
            let dest = settings_path(name).ok_or_else(|| FixError::Failed("unknown settings file".to_owned()))?;
            restore_settings(&backup_root(), name, &dest, now).map(|m| format!("{name} {m}; reopen the app to use it")).map_err(FixError::Failed)
        }
        Fix::RestoreIndex => {
            let Some(k) = know else { return Err(FixError::Failed("Know my PC is not running".to_owned())) };
            if !matches!(k.progress().state, crate::knowledge::RunState::Idle | crate::knowledge::RunState::Done | crate::knowledge::RunState::Failed(_) | crate::knowledge::RunState::NeedModel(_)) {
                return Err(FixError::Failed("Know my PC is working right now; try again when it has finished".to_owned()));
            }
            let r = restore_index(&backup_root(), &k.dir, now).map_err(FixError::Failed)?;
            k.reload();
            Ok(format!("Know my PC index {r}"))
        }
    }
}

#[cfg(test)]
mod tests;
