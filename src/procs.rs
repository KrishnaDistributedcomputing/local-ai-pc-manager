//! Process sampling, system-wide stats, heavy-usage alerts, and process actions.

// Unsafe is needed here: Win32 process calls (OpenProcess, TerminateProcess, SetPriorityClass...) have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};

type Early = Option<(Receiver<std::sync::Arc<Stats>>, Sender<()>)>;
static EARLY: std::sync::Mutex<Early> = std::sync::Mutex::new(None);
static EARLY_CTX: std::sync::Mutex<Option<eframe::egui::Context>> = std::sync::Mutex::new(None);
use std::sync::Arc;
use std::time::{Duration, Instant};

use sysinfo::{
    CpuRefreshKind, DiskRefreshKind, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System, MINIMUM_CPU_UPDATE_INTERVAL,
};

#[cfg(not(windows))]
#[path = "procs_demo.rs"]
mod demo;

pub use native::{creation_time, local_time_label, process_identity, process_tree_entries, resume, set_priority, suspend, terminate};

const HISTORY_SECS: f32 = 60.0;
/// Older alerts are dropped so the list cannot grow without bound.
const MAX_ALERTS: usize = 50;

#[derive(Clone, Debug)]
pub struct ProcRow {
    pub pid: u32,
    pub name: String,
    /// Percent of total CPU capacity (like Task Manager), 0..100.
    pub cpu: f32,
    pub mem_bytes: u64,
    /// Disk read + write in bytes/second since the previous sample.
    pub disk_bps: f64,
}

#[derive(Clone, Debug)]
pub struct DiskRow {
    pub mount: String,
    pub used: u64,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct NicRow {
    pub name: String,
    pub down_bps: f64,
    pub up_bps: f64,
}

#[derive(Clone, Copy)]
pub struct Sample {
    pub t: f32,
    pub cpu: f32,
    pub mem: u64,
    pub swap: u64,
    pub net_down: f64,
    pub net_up: f64,
    pub disk_io: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum AlertKind {
    Cpu,
    Memory,
}

impl AlertKind {
    pub fn label(self) -> &'static str {
        match self {
            AlertKind::Cpu => "CPU",
            AlertKind::Memory => "Memory",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Alert {
    pub id: u64,
    pub pid: u32,
    pub name: String,
    pub kind: AlertKind,
    pub value: String,
    pub at: String,
}

pub struct Alerts {
    next_id: u64,
    watching: HashMap<(u32, AlertKind), Instant>,
    dismissed: HashSet<(u32, AlertKind)>,
    pub active: Vec<Alert>,
}

impl Alerts {
    pub fn new() -> Self {
        Self { next_id: 1, watching: HashMap::new(), dismissed: HashSet::new(), active: Vec::new() }
    }

    pub fn update(&mut self, rows: &[ProcRow], cpu_pct: f32, mem_bytes: u64, hold: Duration) {
        let live: HashSet<u32> = rows.iter().map(|r| r.pid).collect();
        for r in rows {
            if protection(r.pid, &r.name) == Protection::Critical {
                continue;
            }
            self.consider(r, AlertKind::Cpu, r.cpu >= cpu_pct, hold, format!("{:.0}%", r.cpu));
            self.consider(r, AlertKind::Memory, r.mem_bytes >= mem_bytes, hold, fmt_bytes(r.mem_bytes));
        }
        self.watching.retain(|(pid, _), _| live.contains(pid));
        self.dismissed.retain(|(pid, _)| live.contains(pid));
    }

    fn consider(&mut self, r: &ProcRow, kind: AlertKind, over: bool, hold: Duration, value: String) {
        let key = (r.pid, kind);
        if !over {
            self.watching.remove(&key);
            self.dismissed.remove(&key);
            return;
        }
        if let Some(a) = self.active.iter_mut().find(|a| a.pid == r.pid && a.kind == kind) {
            a.value = value;
            a.name = r.name.clone();
            return;
        }
        if self.dismissed.contains(&key) {
            return;
        }
        let start = *self.watching.entry(key).or_insert_with(Instant::now);
        if start.elapsed() >= hold {
            self.active.insert(0, Alert { id: self.next_id, pid: r.pid, name: r.name.clone(), kind, value, at: local_time_label() });
            self.next_id += 1;
            self.watching.remove(&key);
            self.active.truncate(MAX_ALERTS);
        }
    }

    pub fn dismiss(&mut self, id: u64) {
        if let Some(i) = self.active.iter().position(|a| a.id == id) {
            let a = self.active.remove(i);
            self.dismissed.insert((a.pid, a.kind));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Protection {
    None,
    /// Killing it would break the session; only a warning-confirm is offered.
    Warn,
    /// Never touched by this app.
    Critical,
}

const CRITICAL: &[&str] = &[
    "system",
    "system idle process",
    "registry",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "winlogon.exe",
    "fontdrvhost.exe",
    "dwm.exe",
];

pub fn protection(pid: u32, name: &str) -> Protection {
    let n = name.to_ascii_lowercase();
    if pid <= 4 || pid == std::process::id() || CRITICAL.contains(&n.as_str()) {
        Protection::Critical
    } else if n == "explorer.exe" {
        Protection::Warn
    } else {
        Protection::None
    }
}

/// One snapshot of everything the pages show. Produced by the sampler thread every 2 s.
#[derive(Clone, Default)]
pub struct Stats {
    pub rows: Vec<ProcRow>,
    /// Parent PID of each process (v0.12.0, for the process tree). Missing when unknown.
    pub parents: HashMap<u32, u32>,
    /// Process creation times as Windows FILETIME ticks (100-ns since 1601), from
    /// `GetProcessTimes` on Windows. Used to drop stale parent links after PID reuse. Missing when
    /// the stamp cannot be read (tree links then fail closed).
    pub started: HashMap<u32, u64>,
    pub total_cpu: f32,
    pub per_core: Vec<f32>,
    /// False until a sample that measured CPU usage has landed; the UI shows "—" until then.
    pub cpu_ready: bool,
    /// False until the CPU brand list has been read (not the usage PDH query).
    pub cpu_brand_ready: bool,
    pub cpu_brand: String,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// False until disks have been enumerated at least once (empty list then means none found).
    pub disks_ready: bool,
    pub disk_rows: Vec<DiskRow>,
    pub disk_read_bps: f64,
    pub disk_write_bps: f64,
    /// False until the first network byte delta after adapter init has been computed.
    pub net_ready: bool,
    pub nic_rows: Vec<NicRow>,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub uptime_secs: u64,
    pub history: VecDeque<Sample>,
}

impl Stats {
    pub fn exists(&self, pid: u32) -> bool {
        self.rows.iter().any(|r| r.pid == pid)
    }
}

/// Compares the name and creation time captured at selection with what the just-opened process
/// reports. Used by `open_checked`; unit-tested without Windows.
///
/// It fails closed: if the current name cannot be read, or either creation time is unknown, the
/// action is refused rather than guessed. (PIDs are reused, so "probably the same" is not enough
/// to end a process.)
#[cfg_attr(not(windows), allow(dead_code))]
pub fn identity_matches(
    expected_name: &str,
    expected_created: Option<u64>,
    actual_file: &str,
    actual_created: Option<u64>,
) -> Result<(), String> {
    if actual_file.is_empty() {
        return Err("could not be identified (its name cannot be read); nothing was changed".to_owned());
    }
    if expected_name.is_empty() || !actual_file.eq_ignore_ascii_case(expected_name) {
        return Err(format!("now belongs to {actual_file}, not {expected_name}; nothing was changed"));
    }
    match (expected_created, actual_created) {
        (Some(want), Some(got)) if want == got => Ok(()),
        (Some(_), Some(_)) => Err(format!("now belongs to {actual_file} (same name, started later); nothing was changed")),
        _ => Err("could not be verified (start time unavailable); refresh the list, select it again and retry".to_owned()),
    }
}

/// Handle to the background sampler thread. The UI thread never calls sysinfo itself, so a slow
/// process or drive query can never freeze the window.
pub struct Sampler {
    rx: Receiver<Arc<Stats>>,
    wake: Sender<()>,
}

impl Sampler {
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let early = EARLY.lock().unwrap_or_else(|e| e.into_inner()).take();
        let (rx, wake) = match early {
            // Started before the window existed: just give it the context for repaints.
            Some((rx, wake)) => {
                *EARLY_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
                (rx, wake)
            }
            None => Self::start_thread(Some(ctx)),
        };
        Self { rx, wake }
    }

    /// Starts the sampler thread before the renderer is initialised, so the first process
    /// snapshot is ready by the time the first frame is drawn.
    pub fn spawn_early() {
        let (rx, wake) = Self::start_thread(None);
        *EARLY.lock().unwrap_or_else(|e| e.into_inner()) = Some((rx, wake));
    }

    fn start_thread(ctx: Option<eframe::egui::Context>) -> (Receiver<Arc<Stats>>, Sender<()>) {
        if let Some(c) = ctx {
            *EARLY_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
        }
        let (tx, rx) = channel();
        let (wake, wake_rx) = channel::<()>();
        std::thread::Builder::new()
            .name("sampler".to_owned())
            .spawn(move || {
                let ctx_repaint = || {
                    if let Some(c) = EARLY_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        c.request_repaint();
                    }
                };
                // Gap diagnostic: compare this mark to `first frame` and to
                // `dashboard has process data`. First snapshot must not wait on PDH or a full
                // sysinfo process open of every PID.
                crate::perf::mark("sampler thread started");
                let mut engine = Engine::new();
                // Toolhelp + system memory only — no per-PID OpenProcess (working sets). Cold AV
                // scanning of every process handle delayed the first send on warm-up launches.
                engine.take_first_snapshot();
                let first = engine.share();
                let n = first.rows.len();
                if tx.send(first).is_err() {
                    return;
                }
                crate::perf::mark(&format!("sampler sent first snapshot ({n} processes)"));
                ctx_repaint();
                // Working sets next (still before CPU PDH), then brand / disks / networks, then CPU%.
                engine.fill_working_sets();
                if tx.send(engine.share()).is_err() {
                    return;
                }
                crate::perf::mark("sampler sent working-set snapshot");
                ctx_repaint();
                engine.prime_cpu_metadata();
                engine.ensure_io_sources();
                // Two CPU usage samples are required; the first after an empty System is often
                // 0% or 100%. Publish brand/disks/first network delta after the prime refresh while
                // CPU% stays held; then wait and take the second sample before marking cpu_ready.
                crate::perf::mark("sampler cpu prime refresh starting");
                engine.refresh();
                if tx.send(engine.share()).is_err() {
                    return;
                }
                crate::perf::mark("sampler sent brand/disks/network snapshot");
                ctx_repaint();
                std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
                crate::perf::mark("sampler cpu second refresh starting");
                engine.refresh();
                loop {
                    let snap = engine.share();
                    let n = snap.rows.len();
                    if tx.send(snap).is_err() {
                        break; // the window has closed
                    }
                    crate::perf::mark(&format!("sampler sent a snapshot ({n} processes)"));
                    // Only a page with live numbers needs a new frame for every reading; the others pick
                    // the reading up whenever they next draw (the usage history asks for one every 10 s).
                    if crate::pace::live() {
                        ctx_repaint();
                    }
                    match wake_rx.recv_timeout(crate::pace::sample_every()) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    while wake_rx.try_recv().is_ok() {}
                    crate::perf::mark("sampler refresh starting");
                    engine.refresh();
                }
            })
            .expect("failed to start the sampler thread");
        (rx, wake)
    }

    /// The newest snapshot, if one arrived since the last call.
    pub fn latest(&self) -> Option<Arc<Stats>> {
        self.rx.try_iter().last()
    }

    /// Ask for a fresh sample now (for example right after ending a process).
    pub fn wake(&self) {
        let _ = self.wake.send(());
    }
}

/// One snapshot taken on the calling thread (about 1 s, so CPU use can be measured). For agent
/// tools, which run on a worker thread.
pub fn snapshot_blocking() -> Stats {
    let mut e = Engine::new();
    e.prime_cpu_metadata();
    e.ensure_io_sources();
    e.refresh(); // primes CPU counters / first network delta / disk enum
    std::thread::sleep(Duration::from_millis(1000));
    e.refresh();
    e.s
}

/// Keeps FILETIME creation stamps across samples: only new PIDs are opened, gone PIDs are dropped.
/// `read` is called only for PIDs missing from the cache. Unit-tested with a fake reader.
pub fn merge_creation_stamps(cache: &mut HashMap<u32, u64>, live_pids: &[u32], mut read: impl FnMut(u32) -> Option<u64>) {
    let live: HashSet<u32> = live_pids.iter().copied().collect();
    cache.retain(|pid, _| live.contains(pid));
    for &pid in live_pids {
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(pid) {
            if let Some(t) = read(pid) {
                slot.insert(t);
            }
        }
    }
}

/// Disk list refresh: storage and IO rates every sample; disk "kind" only once (it does not change).
fn disk_refresh_kind(first: bool) -> DiskRefreshKind {
    if first {
        DiskRefreshKind::everything()
    } else {
        DiskRefreshKind::nothing().with_storage().with_io_usage()
    }
}

/// sysinfo 0.40 constructors are fallible (`Error::Unsupported`); a missing source just leaves its
/// part of the dashboard empty instead of panicking.
struct Engine {
    sys: Option<System>,
    disks: Option<Disks>,
    networks: Option<Networks>,
    last: Instant,
    started: Instant,
    cores: f32,
    /// Read every process's disk counters, whatever page is open (agent tools do).
    all_io: bool,
    /// True until the first disk refresh has included kind metadata.
    disks_need_kind: bool,
    /// Surviving-PID cache of GetProcessTimes stamps (avoids OpenProcess on every sample).
    started_cache: HashMap<u32, u64>,
    /// How many times `refresh_cpu_usage` has run. The first reading after an empty System is
    /// unreliable (often 0% or 100%); UI CPU stays off until this reaches [`CPU_USAGE_SAMPLES_READY`].
    cpu_usage_samples: u8,
    s: Stats,
}

/// Number of `refresh_cpu_usage` calls required before `Stats::cpu_ready` becomes true.
pub const CPU_USAGE_SAMPLES_READY: u8 = 2;

/// Drops unreliable CPU figures until two usage samples exist. Pure helper for the sampler and tests.
pub fn hold_cpu_until_ready(s: &mut Stats, usage_samples: u8) {
    if usage_samples < CPU_USAGE_SAMPLES_READY {
        s.cpu_ready = false;
        s.total_cpu = 0.0;
        s.per_core.clear();
        for r in &mut s.rows {
            r.cpu = 0.0;
        }
    } else {
        s.cpu_ready = true;
    }
}

impl Engine {
    /// Empty `System` only — no CPU PDH init and no process opens. The first snapshot is filled by
    /// `take_first_snapshot` (Toolhelp on Windows) so Dashboard data is not blocked ~500 ms+.
    fn new() -> Self {
        let t_sys = Instant::now();
        let sys = System::new().ok();
        crate::perf::timed_ms("sampler System::new", t_sys);
        Self {
            cores: 1.0,
            all_io: false,
            disks_need_kind: true,
            started_cache: HashMap::new(),
            cpu_usage_samples: 0,
            sys,
            disks: None,
            networks: None,
            last: Instant::now(),
            started: Instant::now(),
            s: Stats {
                cpu_brand: "Unknown CPU".to_owned(),
                uptime_secs: System::uptime().unwrap_or(0),
                cpu_ready: false,
                cpu_brand_ready: false,
                disks_ready: false,
                net_ready: false,
                ..Stats::default()
            },
        }
    }

    /// Fast first Dashboard payload: names/PIDs without blocking on CPU usage or per-PID opens.
    fn take_first_snapshot(&mut self) {
        #[cfg(not(windows))]
        if demo::enabled() {
            demo::seed(&mut self.s);
            self.s.cpu_ready = true;
            self.s.cpu_brand_ready = true;
            self.s.disks_ready = true;
            self.s.net_ready = true;
            return;
        }
        #[cfg(windows)]
        self.first_from_toolhelp();
        #[cfg(not(windows))]
        self.first_light_sysinfo();
    }

    /// Toolhelp list + system memory only. Per-PID working sets wait for [`Self::fill_working_sets`]
    /// so a cold AV scan of every `OpenProcess` cannot delay the first Dashboard send.
    #[cfg(windows)]
    fn first_from_toolhelp(&mut self) {
        let t_list = Instant::now();
        let entries = process_tree_entries();
        crate::perf::timed_ms("sampler Toolhelp32", t_list);

        let t_mem = Instant::now();
        if let Some(sys) = self.sys.as_mut() {
            sys.refresh_memory();
            self.s.mem_used = sys.used_memory();
            self.s.mem_total = sys.total_memory();
            self.s.swap_used = sys.used_swap();
            self.s.swap_total = sys.total_swap();
        }
        crate::perf::timed_ms("sampler system memory", t_mem);

        let mut rows = Vec::with_capacity(entries.len());
        let mut parents = HashMap::with_capacity(entries.len());
        for e in &entries {
            if e.ppid != 0 {
                parents.insert(e.pid, e.ppid);
            }
            rows.push(ProcRow { pid: e.pid, name: e.image.clone(), cpu: 0.0, mem_bytes: 0, disk_bps: 0.0 });
        }

        self.s.rows = rows;
        self.s.parents = parents;
        self.s.started.clear();
        self.s.total_cpu = 0.0;
        self.s.per_core.clear();
        self.s.cpu_ready = false;
        self.s.cpu_brand_ready = false;
        self.s.disks_ready = false;
        self.s.net_ready = false;
        if let Ok(up) = System::uptime() {
            self.s.uptime_secs = up;
        }
    }

    /// Per-PID working sets after the first send. Opens each process with limited query rights.
    #[cfg(windows)]
    fn fill_working_sets(&mut self) {
        let t_ws = Instant::now();
        for r in &mut self.s.rows {
            r.mem_bytes = native::working_set_bytes(r.pid).unwrap_or(0);
        }
        crate::perf::timed_ms("sampler working sets", t_ws);
    }

    #[cfg(not(windows))]
    fn fill_working_sets(&mut self) {
        // Non-Windows first snapshot already has memory from sysinfo when available.
    }

    /// Linux / non-demo: process names + memory only (no CPU usage sleep).
    #[cfg(not(windows))]
    fn first_light_sysinfo(&mut self) {
        let t0 = Instant::now();
        let kind = ProcessRefreshKind::nothing().with_memory();
        if let Some(sys) = self.sys.as_mut() {
            let t = Instant::now();
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            crate::perf::timed_ms("sampler refresh processes (light)", t);
            let t = Instant::now();
            sys.refresh_memory();
            crate::perf::timed_ms("sampler system memory", t);
            self.cores = sys.cpus().len().max(1) as f32;
        }
        let secs = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        self.refresh_system(secs);
        self.s.cpu_ready = false;
        self.s.total_cpu = 0.0;
        self.s.per_core.clear();
        crate::perf::timed_ms("sampler first light refresh", t0);
    }

    /// CPU brand and core count without opening the slow PDH usage query.
    fn prime_cpu_metadata(&mut self) {
        let t0 = Instant::now();
        if let Some(sys) = self.sys.as_mut() {
            sys.refresh_cpu_specifics(CpuRefreshKind::nothing());
            let cpus = sys.cpus();
            self.cores = cpus.len().max(1) as f32;
            if let Some(c) = cpus.first() {
                let brand = c.brand().trim();
                if !brand.is_empty() {
                    self.s.cpu_brand = brand.to_owned();
                }
            }
            // Brand list has been read even when the string stays "Unknown CPU".
            self.s.cpu_brand_ready = true;
        }
        crate::perf::timed_ms("sampler cpu list (no usage)", t0);
    }

    /// Drive and NIC lists (skipped so the first process snapshot can race the window).
    fn ensure_io_sources(&mut self) {
        if self.disks.is_none() {
            let t0 = Instant::now();
            // Storage + IO only: kind metadata waits for the next disk refresh.
            self.disks = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage().with_io_usage()).ok();
            self.disks_need_kind = true;
            crate::perf::timed_ms("sampler disks init", t0);
        }
        if self.networks.is_none() {
            let t0 = Instant::now();
            self.networks = Networks::new_with_refreshed_list().ok();
            crate::perf::timed_ms("sampler networks init", t0);
        }
    }

    /// Snapshot for the UI: one deep clone wrapped in Arc (shared until the next sample).
    fn share(&self) -> Arc<Stats> {
        Arc::new(self.s.clone())
    }

    fn refresh(&mut self) {
        #[cfg(not(windows))]
        if demo::enabled() {
            demo::fill(&mut self.s);
            self.s.cpu_ready = true;
            self.s.cpu_brand_ready = true;
            self.s.disks_ready = true;
            self.s.net_ready = true;
            return;
        }
        let t0 = Instant::now();
        // Name/pid/parent come from the snapshot; only memory + CPU (+ disk IO when a page needs it).
        // exe/cmd/cwd/environ/user stay UpdateKind::Never (ProcessRefreshKind::nothing defaults).
        let mut kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
        if self.all_io || crate::pace::wants_disk_io() {
            kind = kind.with_disk_usage();
        }
        if let Some(sys) = self.sys.as_mut() {
            let t = Instant::now();
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            crate::perf::timed_ms("sampler refresh processes", t);
            let t = Instant::now();
            sys.refresh_cpu_usage();
            self.cpu_usage_samples = self.cpu_usage_samples.saturating_add(1);
            crate::perf::timed_ms("sampler refresh cpu usage", t);
            let t = Instant::now();
            sys.refresh_memory();
            crate::perf::timed_ms("sampler refresh memory", t);
            if sys.cpus().len() as f32 != self.cores {
                self.cores = sys.cpus().len().max(1) as f32;
            }
        }
        if let Some(disks) = self.disks.as_mut() {
            let t = Instant::now();
            let first = self.disks_need_kind;
            disks.refresh_specifics(true, disk_refresh_kind(first));
            self.disks_need_kind = false;
            crate::perf::timed_ms("sampler refresh disks", t);
        }
        if let Some(networks) = self.networks.as_mut() {
            let t = Instant::now();
            networks.refresh(true);
            crate::perf::timed_ms("sampler refresh networks", t);
        }
        let secs = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        let t = Instant::now();
        self.refresh_system(secs);
        self.refresh_disks(secs);
        self.refresh_networks(secs);
        crate::perf::timed_ms("sampler build rows", t);
        // Never publish the first sysinfo CPU reading (can be 100% or 0% after empty System::new).
        hold_cpu_until_ready(&mut self.s, self.cpu_usage_samples);
        if self.s.cpu_ready {
            self.push_history();
        }
        crate::perf::timed_ms("sampler refresh", t0);
    }

    fn refresh_system(&mut self, secs: f64) {
        let Some(sys) = self.sys.as_ref() else { return };
        self.s.rows = sys
            .processes()
            .iter()
            .map(|(pid, p)| {
                let d = p.disk_usage();
                ProcRow {
                    pid: pid.as_u32(),
                    name: p.name().to_string_lossy().into_owned(),
                    cpu: (p.cpu_usage() / self.cores).min(100.0),
                    mem_bytes: p.memory(),
                    disk_bps: (d.read_bytes + d.written_bytes) as f64 / secs,
                }
            })
            .collect();
        self.s.parents = sys.processes().iter().filter_map(|(pid, p)| p.parent().map(|pp| (pid.as_u32(), pp.as_u32()))).collect();
        // Full-precision creation times for tree links. On Windows this is GetProcessTimes
        // (FILETIME). Deferred until the Processes page is open: opening every PID on the first
        // Dashboard sample was the main reason "dashboard has process data" took ~1 s on a PC.
        // Surviving PIDs reuse the cache so revisiting Processes stays cheap.
        if crate::pace::wants_creation_stamps() {
            let pids: Vec<u32> = self.s.rows.iter().map(|r| r.pid).collect();
            merge_creation_stamps(&mut self.started_cache, &pids, creation_time);
            self.s.started = self.started_cache.clone();
        } else {
            self.s.started.clear();
        }
        self.s.total_cpu = sys.global_cpu_usage();
        self.s.per_core = sys.cpus().iter().map(|c| c.usage().min(100.0)).collect();
        self.s.mem_used = sys.used_memory();
        self.s.mem_total = sys.total_memory();
        self.s.swap_used = sys.used_swap();
        self.s.swap_total = sys.total_swap();
        if let Ok(up) = System::uptime() {
            self.s.uptime_secs = up;
        }
    }

    fn refresh_disks(&mut self, secs: f64) {
        let Some(disks) = self.disks.as_ref() else { return };
        let mut seen_disks = HashSet::new();
        let mut read = 0u64;
        let mut write = 0u64;
        self.s.disk_rows = disks
            .iter()
            .filter(|d| d.total_space() > 0)
            .map(|d| {
                let key = d.name().to_string_lossy().into_owned();
                if seen_disks.insert(key) {
                    let u = d.usage();
                    read += u.read_bytes;
                    write += u.written_bytes;
                }
                let total = d.total_space();
                let free = d.available_space();
                DiskRow { mount: d.mount_point().display().to_string(), used: total.saturating_sub(free), free, total }
            })
            .collect();
        self.s.disk_read_bps = read as f64 / secs;
        self.s.disk_write_bps = write as f64 / secs;
        // Enumeration finished (possibly with zero rows) — UI may show "No disk found".
        self.s.disks_ready = true;
    }

    fn refresh_networks(&mut self, secs: f64) {
        let Some(networks) = self.networks.as_ref() else { return };
        let mut down = 0.0;
        let mut up = 0.0;
        self.s.nic_rows = networks
            .iter()
            .map(|(name, data)| (name.to_string_lossy(), data))
            .filter(|(name, _)| !is_loopback(name))
            .map(|(name, data)| {
                let d = data.received() as f64 / secs;
                let u = data.transmitted() as f64 / secs;
                down += d;
                up += u;
                NicRow { name: crate::safety::clip_text(&name, 128), down_bps: d, up_bps: u }
            })
            .collect();
        self.s.nic_rows.sort_by(|a, b| b.down_bps.total_cmp(&a.down_bps));
        self.s.net_down_bps = down;
        self.s.net_up_bps = up;
        // `Networks::new_with_refreshed_list` set the baseline; this refresh is the first delta.
        self.s.net_ready = true;
    }

    fn push_history(&mut self) {
        let t = self.started.elapsed().as_secs_f32();
        self.s.history.push_back(Sample {
            t,
            cpu: self.s.total_cpu,
            mem: self.s.mem_used,
            swap: self.s.swap_used,
            net_down: self.s.net_down_bps,
            net_up: self.s.net_up_bps,
            disk_io: self.s.disk_read_bps + self.s.disk_write_bps,
        });
        while self.s.history.front().is_some_and(|s| t - s.t > HISTORY_SECS) {
            self.s.history.pop_front();
        }
    }
}

fn is_loopback(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("loopback") || n == "lo" || n.starts_with("lo:")
}

#[derive(Clone, Copy)]
pub enum Priority {
    Normal,
    BelowNormal,
    Idle,
}

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Priority::Normal => "Normal",
            Priority::BelowNormal => "Below normal",
            Priority::Idle => "Idle (lowest)",
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{Priority, TreeSnapEntry};
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, SetPriorityClass, TerminateProcess, BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
        NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SET_INFORMATION, PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE,
    };

    /// Working set only (no image path / creation time). Used for the first Dashboard sample.
    pub fn working_set_bytes(pid: u32) -> Option<u64> {
        // SAFETY: plain OpenProcess; the handle is owned by the guard.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let p = Proc(h);
        let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let cb = c.cb;
        // SAFETY: PROCESS_MEMORY_COUNTERS_EX starts with PROCESS_MEMORY_COUNTERS; cb is its size.
        unsafe { GetProcessMemoryInfo(p.0, (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(), cb) }.ok()?;
        Some(c.WorkingSetSize as u64)
    }

    /// One Toolhelp process snapshot: pid, parent and image together.
    pub fn process_tree_entries() -> Vec<TreeSnapEntry> {
        // SAFETY: plain Win32 call; the snapshot handle is closed when this returns.
        let snap = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
            Ok(h) => h,
            Err(_) => return Vec::new(),
        };
        struct Snap(HANDLE);
        impl Drop for Snap {
            fn drop(&mut self) {
                // SAFETY: handle from CreateToolhelp32Snapshot; closed once.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
        let snap = Snap(snap);
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut out = Vec::new();
        // SAFETY: `entry` has dwSize set as the API requires; `snap.0` is a valid snapshot.
        let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) }.is_ok();
        while ok {
            let nul = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let image = String::from_utf16_lossy(&entry.szExeFile[..nul]);
            out.push(TreeSnapEntry { pid: entry.th32ProcessID, ppid: entry.th32ParentProcessID, image });
            // SAFETY: same snapshot and entry contract as Process32FirstW.
            ok = unsafe { Process32NextW(snap.0, &mut entry) }.is_ok();
        }
        out
    }

    fn class(p: Priority) -> PROCESS_CREATION_FLAGS {
        match p {
            Priority::Normal => NORMAL_PRIORITY_CLASS,
            Priority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            Priority::Idle => IDLE_PRIORITY_CLASS,
        }
    }

    fn explain(e: &windows::core::Error) -> String {
        if e.code().0 as u32 == 0x8007_0005 {
            "access denied (needs admin): Windows protects this process".to_owned()
        } else {
            e.message()
        }
    }

    /// Closes the process handle when dropped.
    struct Proc(HANDLE);

    impl Drop for Proc {
        fn drop(&mut self) {
            // SAFETY: the handle came from OpenProcess and is closed exactly once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn filetime_u64(high: u32, low: u32) -> u64 {
        (u64::from(high) << 32) | u64::from(low)
    }

    /// Creation time from `GetProcessTimes` (FILETIME ticks), if it can be read.
    fn creation_from_handle(h: HANDLE) -> Option<u64> {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::GetProcessTimes;
        let mut created = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: `h` is a valid process handle with PROCESS_QUERY_LIMITED_INFORMATION.
        unsafe { GetProcessTimes(h, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
        let v = filetime_u64(created.dwHighDateTime, created.dwLowDateTime);
        (v != 0).then_some(v)
    }

    /// Captures the process creation time at selection (or any other moment before an action).
    /// Opens the process once and reads only `GetProcessTimes` (no image-path query).
    pub fn creation_time(pid: u32) -> Option<u64> {
        // SAFETY: plain Win32 call; the handle is owned by the guard.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let p = Proc(h);
        creation_from_handle(p.0)
    }

    fn image_from_handle(h: HANDLE) -> String {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` is writable for `len` UTF-16 units; `h` is a valid process handle.
        let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        path.rsplit('\\').next().unwrap_or(&path).to_owned()
    }

    /// Image file name and FILETIME creation from one `OpenProcess` handle.
    pub fn process_identity(pid: u32) -> Option<(String, Option<u64>)> {
        // SAFETY: plain Win32 call; the handle is owned by the guard.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let p = Proc(h);
        let file = image_from_handle(p.0);
        let created = creation_from_handle(p.0);
        if file.is_empty() && created.is_none() {
            return None;
        }
        Some((file, created))
    }

    /// Opens `pid` and makes sure it is still the program the user picked. PIDs are reused, so
    /// between the click and the action the number could belong to a different process. The
    /// check uses the executable name and, when known, the `GetProcessTimes` creation time
    /// captured at selection.
    fn open_checked(pid: u32, access: PROCESS_ACCESS_RIGHTS, expected: &str, expected_created: Option<u64>) -> Result<Proc, String> {
        // SAFETY: plain Win32 call; the handle is owned by the guard.
        let h = unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(|e| explain(&e))?;
        let p = Proc(h);
        let file = image_from_handle(p.0);
        let actual_created = creation_from_handle(p.0);
        super::identity_matches(expected, expected_created, &file, actual_created).map_err(|e| format!("PID {pid} {e}"))?;
        // The UI already hides these actions for system processes; enforce it here too, on the
        // name Windows reports right now (not the one the UI remembered).
        if super::protection(pid, &file) == super::Protection::Critical {
            return Err(format!("{file} is a protected system process - nothing was changed"));
        }
        Ok(p)
    }

    pub fn set_priority(pid: u32, expected: &str, expected_created: Option<u64>, prio: Priority) -> Result<(), String> {
        let p = open_checked(pid, PROCESS_SET_INFORMATION, expected, expected_created)?;
        // SAFETY: `p.0` is a valid process handle with PROCESS_SET_INFORMATION.
        unsafe { SetPriorityClass(p.0, class(prio)) }.map_err(|e| explain(&e))
    }

    pub fn terminate(pid: u32, expected: &str, expected_created: Option<u64>) -> Result<(), String> {
        let p = open_checked(pid, PROCESS_TERMINATE, expected, expected_created)?;
        // SAFETY: `p.0` is a valid process handle with PROCESS_TERMINATE.
        unsafe { TerminateProcess(p.0, 1) }.map_err(|e| explain(&e))
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(process: HANDLE) -> i32;
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    fn nt_status(st: i32) -> Result<(), String> {
        if st >= 0 {
            Ok(())
        } else if st as u32 == 0xC000_0022 {
            Err("access denied (needs admin): Windows protects this process".to_owned())
        } else {
            Err(format!("Windows refused (status 0x{:08X})", st as u32))
        }
    }

    /// Suspends every thread of the process (like the Suspend command of process tools).
    pub fn suspend(pid: u32, expected: &str, expected_created: Option<u64>) -> Result<(), String> {
        let p = open_checked(pid, PROCESS_SUSPEND_RESUME, expected, expected_created)?;
        // SAFETY: `p.0` is a valid process handle opened with PROCESS_SUSPEND_RESUME.
        nt_status(unsafe { NtSuspendProcess(p.0) })
    }

    pub fn resume(pid: u32, expected: &str, expected_created: Option<u64>) -> Result<(), String> {
        let p = open_checked(pid, PROCESS_SUSPEND_RESUME, expected, expected_created)?;
        // SAFETY: `p.0` is a valid process handle opened with PROCESS_SUSPEND_RESUME.
        nt_status(unsafe { NtResumeProcess(p.0) })
    }

    pub fn local_time_label() -> String {
        // SAFETY: no arguments; returns the local time by value.
        let st = unsafe { GetLocalTime() };
        let (hour, ampm) = match st.wHour {
            0 => (12, "AM"),
            1..=11 => (st.wHour, "AM"),
            12 => (12, "PM"),
            h => (h - 12, "PM"),
        };
        format!("{hour}:{:02}:{:02} {ampm}", st.wMinute, st.wSecond)
    }
}

#[cfg(not(windows))]
mod native {
    use super::{Priority, TreeSnapEntry};

    pub fn creation_time(pid: u32) -> Option<u64> {
        process_identity(pid).and_then(|(_, c)| c)
    }

    pub fn process_identity(pid: u32) -> Option<(String, Option<u64>)> {
        // Preview build: stable stand-in matching cmdline_demo::demo_created (pid * 1000).
        Some((format!("pid-{pid}.exe"), Some(u64::from(pid).saturating_mul(1000))))
    }

    /// One coherent enumeration for the Linux preview (sysinfo in one refresh).
    pub fn process_tree_entries() -> Vec<TreeSnapEntry> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
        let Ok(mut sys) = System::new() else {
            return Vec::new();
        };
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        sys.processes()
            .iter()
            .map(|(pid, p)| TreeSnapEntry {
                pid: pid.as_u32(),
                ppid: p.parent().map(|x| x.as_u32()).unwrap_or(0),
                image: p.name().to_string_lossy().into_owned(),
            })
            .collect()
    }

    pub fn set_priority(_pid: u32, _expected: &str, _expected_created: Option<u64>, _prio: Priority) -> Result<(), String> {
        Err("not supported on this platform (preview build)".to_owned())
    }

    pub fn terminate(_pid: u32, _expected: &str, _expected_created: Option<u64>) -> Result<(), String> {
        Err("not supported on this platform (preview build)".to_owned())
    }

    pub fn suspend(_pid: u32, _expected: &str, _expected_created: Option<u64>) -> Result<(), String> {
        Err("not supported on this platform (preview build)".to_owned())
    }

    pub fn resume(_pid: u32, _expected: &str, _expected_created: Option<u64>) -> Result<(), String> {
        Err("not supported on this platform (preview build)".to_owned())
    }

    pub fn local_time_label() -> String {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
            + crate::cmd::local_offset_secs();
        let secs = secs.rem_euclid(86_400);
        let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
        let (hour, ampm) = match h {
            0 => (12, "AM"),
            1..=11 => (h, "AM"),
            12 => (12, "PM"),
            h => (h - 12, "PM"),
        };
        format!("{hour}:{m:02}:{s:02} {ampm}")
    }
}

/// "YYYY-MM-DD HH:MM:SS" in local time for Unix seconds.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn local_time_of(unix: i64) -> String {
    let t = unix.saturating_add(crate::cmd::local_offset_secs()).clamp(-62_135_596_800, 253_402_300_799);
    let (y, mo, d, h, mi) = crate::cmd::civil(t);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{:02}", t.rem_euclid(60))
}

/// Adds thousands separators to a non-negative integer: 1234567 -> "1,234,567".
pub fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// One decimal below 100, whole numbers from 100 up (with thousands separators).
fn scaled(v: f64) -> String {
    if v >= 99.95 {
        group_thousands(v.round() as u64)
    } else {
        format!("{v:.1}")
    }
}

/// Byte sizes: "512 B", "445 KB", "7.3 MB", "28.3 GB", "1.5 TB".
pub fn fmt_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let v = n as f64;
    if v >= TB {
        format!("{} TB", scaled(v / TB))
    } else if v >= GB {
        format!("{} GB", scaled(v / GB))
    } else if v >= MB {
        format!("{} MB", scaled(v / MB))
    } else if v >= KB {
        format!("{} KB", scaled(v / KB))
    } else {
        format!("{n} B")
    }
}

/// Rates: "0 B/s", "7.3 KB/s", "445 KB/s", "7.3 MB/s".
pub fn fmt_bps(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bps = if bps.is_finite() { bps.max(0.0) } else { 0.0 };
    if bps >= GB {
        format!("{} GB/s", scaled(bps / GB))
    } else if bps >= MB {
        format!("{} MB/s", scaled(bps / MB))
    } else if bps >= KB {
        format!("{} KB/s", scaled(bps / KB))
    } else {
        format!("{} B/s", bps.round() as u64)
    }
}

/// Percentages as whole numbers: "53%".
pub fn fmt_percent(v: f32) -> String {
    format!("{:.0}%", v.max(0.0))
}

#[cfg(test)]
mod fmt_tests {
    use super::*;

    #[test]
    fn cpu_brand_clock_and_subtitle_read_cleanly() {
        let raw = "Intel(R) Core(TM) i7-11370H CPU @ 3.30GHz";
        assert_eq!(clean_cpu_brand(raw), "Intel Core i7-11370H");
        assert_eq!(clean_cpu_clock(raw).as_deref(), Some("3.3 GHz"));
        assert_eq!(clean_cpu_clock("Intel Core i7 @ 3.30 GHz").as_deref(), Some("3.3 GHz"));
        assert_eq!(clean_cpu_brand("11th Gen Intel(R) Core(TM) i7-11370H CPU @ 3.30GHz"), "Intel Core i7-11370H");
        let amd = "AMD Ryzen 7 5800X 8-Core Processor";
        assert_eq!(clean_cpu_brand(amd), "AMD Ryzen 7 5800X");
        assert_eq!(clean_cpu_brand("AMD Ryzen(TM) 5 5600G with Radeon Graphics"), "AMD Ryzen 5 5600G");
        assert_eq!(clean_cpu_brand("Unknown CPU"), "Unknown CPU");
        assert_eq!(clean_cpu_brand(""), "Unknown CPU");
        let sub = format_dashboard_subtitle(raw, 2_016_000);
        assert!(sub.contains("Intel Core i7-11370H"), "{sub}");
        assert!(sub.contains("3.3 GHz"), "{sub}");
        assert!(sub.contains("Up 23 days, 8 hours"), "{sub}");
    }

    #[test]
    fn friendly_uptime_uses_singular_and_plural() {
        assert_eq!(fmt_uptime_friendly(86_400 + 8 * 3_600), "Up 1 day, 8 hours");
        assert_eq!(fmt_uptime_friendly(23 * 86_400 + 8 * 3_600), "Up 23 days, 8 hours");
        assert_eq!(fmt_uptime_friendly(5 * 3_600 + 12 * 60), "Up 5 hours, 12 minutes");
        assert_eq!(fmt_uptime_friendly(35 * 60), "Up 35 minutes");
        assert_eq!(fmt_uptime_friendly(60), "Up 1 minute");
    }

    #[test]
    fn sizes_and_rates_scale_sensibly() {
        assert_eq!(fmt_bytes(30_386_257_920), "28.3 GB");
        assert_eq!(fmt_bytes(445 * 1024), "445 KB");
        assert_eq!(fmt_bytes(300), "300 B");
        assert_eq!(fmt_bps(445.3 * 1024.0), "445 KB/s");
        assert_eq!(fmt_bps(7.34 * 1_048_576.0), "7.3 MB/s");
        assert_eq!(fmt_bps(7.26 * 1024.0), "7.3 KB/s");
        assert_eq!(fmt_percent(52.6), "53%");
        assert_eq!(group_thousands(1234567), "1,234,567");
        assert_eq!(group_thousands(999), "999");
    }

    #[test]
    fn merge_creation_stamps_only_reads_new_pids() {
        let mut cache = HashMap::from([(1, 100u64), (2, 200)]);
        let mut reads = Vec::new();
        merge_creation_stamps(&mut cache, &[2, 3], |pid| {
            reads.push(pid);
            Some(u64::from(pid) * 100)
        });
        assert_eq!(reads, vec![3], "surviving PID 2 must not be re-opened");
        assert_eq!(cache.get(&1), None, "gone PID dropped");
        assert_eq!(cache.get(&2), Some(&200));
        assert_eq!(cache.get(&3), Some(&300));
    }

    #[test]
    fn disk_refresh_skips_kind_after_the_first_pass() {
        let first = disk_refresh_kind(true);
        assert!(first.kind() && first.storage() && first.io_usage());
        let later = disk_refresh_kind(false);
        assert!(!later.kind() && later.storage() && later.io_usage());
    }

    #[test]
    fn no_cpu_sample_yet_clears_figures_until_two_usage_reads() {
        let mut s = Stats {
            rows: vec![
                ProcRow { pid: 1, name: "a.exe".into(), cpu: 100.0, mem_bytes: 1, disk_bps: 0.0 },
                ProcRow { pid: 2, name: "b.exe".into(), cpu: 50.0, mem_bytes: 2, disk_bps: 0.0 },
            ],
            total_cpu: 100.0,
            per_core: vec![100.0, 100.0],
            cpu_ready: true,
            ..Stats::default()
        };
        hold_cpu_until_ready(&mut s, 0);
        assert!(!s.cpu_ready);
        assert_eq!(s.total_cpu, 0.0);
        assert!(s.per_core.is_empty());
        assert!(s.rows.iter().all(|r| r.cpu == 0.0));
        hold_cpu_until_ready(&mut s, 1);
        assert!(!s.cpu_ready, "first sysinfo CPU reading must not be published");
        s.total_cpu = 42.0;
        s.per_core = vec![10.0];
        s.rows[0].cpu = 12.0;
        hold_cpu_until_ready(&mut s, CPU_USAGE_SAMPLES_READY);
        assert!(s.cpu_ready);
        assert_eq!(s.total_cpu, 42.0);
        assert_eq!(s.per_core, vec![10.0]);
        assert_eq!(s.rows[0].cpu, 12.0);
    }

    #[test]
    fn dashboard_placeholders_wait_for_brand_disks_and_network() {
        let sub = format_dashboard_subtitle_state(false, "Unknown CPU", 3_600);
        assert!(sub.starts_with("Measuring…"), "{sub}");
        assert!(!sub.contains("Unknown CPU"), "{sub}");
        let sub_ready = format_dashboard_subtitle_state(true, "Intel(R) Core(TM) i7-11370H CPU @ 3.30GHz", 3_600);
        assert!(sub_ready.contains("Intel Core i7-11370H"), "{sub_ready}");

        assert_eq!(disk_card_view(false, &[], "C:"), DiskCardView::Loading);
        assert_eq!(disk_card_view(true, &[], "C:"), DiskCardView::NoneFound);
        let rows = [DiskRow { mount: r"C:\".into(), used: 50, free: 50, total: 100 }];
        match disk_card_view(true, &rows, "C:") {
            DiskCardView::Ready { frac, value, sub } => {
                assert!((frac - 0.5).abs() < f32::EPSILON);
                assert_eq!(value, "50%");
                assert!(sub.contains("free of"), "{sub}");
            }
            other => panic!("expected Ready, got {other:?}"),
        }

        assert_eq!(net_card_view(false, 0.0, 0.0), NetCardView::Loading);
        match net_card_view(true, 1024.0, 512.0) {
            NetCardView::Ready { value, sub } => {
                assert!(!value.is_empty());
                assert!(sub.contains('↓') && sub.contains('↑'), "{sub}");
            }
            NetCardView::Loading => panic!("expected Ready"),
        }
    }
}

pub fn fmt_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    if d > 0 {
        format!("{d}d {h}h {m}m")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// User-facing uptime for the Dashboard subtitle: `Up 23 days, 8 hours`.
pub fn fmt_uptime_friendly(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    let plural = |n: u64, one: &str, many: &str| if n == 1 { one.to_owned() } else { format!("{n} {many}") };
    if d > 0 {
        format!("Up {}, {}", plural(d, "1 day", "days"), plural(h, "1 hour", "hours"))
    } else if h > 0 {
        format!("Up {}, {}", plural(h, "1 hour", "hours"), plural(m, "1 minute", "minutes"))
    } else {
        format!("Up {}", plural(m.max(1), "1 minute", "minutes"))
    }
}

fn strip_gen_prefix(s: &str) -> String {
    if let Some(i) = s.find("Gen ") {
        let prefix = &s[..i];
        if prefix.ends_with("th ") || prefix.ends_with("nd ") || prefix.ends_with("rd ") || prefix.ends_with("st ") {
            return s[i + 4..].trim().to_owned();
        }
    }
    s.trim().to_owned()
}

/// CPU marketing string without frequency: keeps Intel/AMD, drops (R)/(TM), Gen prefixes, and suffix noise.
pub fn clean_cpu_brand(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown cpu") {
        return "Unknown CPU".to_owned();
    }
    let mut s = trimmed.to_owned();
    if let Some(i) = s.find('@') {
        s.truncate(i);
    }
    for junk in ["(R)", "(TM)", "(tm)"] {
        s = s.replace(junk, "");
    }
    let mut s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    for suffix in [" CPU", " Processor", " with Radeon Graphics", " w/ Radeon Graphics"] {
        while let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.to_owned();
        }
    }
    if let Some(i) = s.rfind(' ') {
        let tail = &s[i + 1..];
        if tail.ends_with("-Core") && tail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            s.truncate(i);
        }
    }
    strip_gen_prefix(&s)
}

fn format_ghz(ghz: f64) -> String {
    let mut s = format!("{ghz:.2}");
    while s.contains('.') && (s.ends_with('0') || s.ends_with('.')) {
        if s.ends_with('.') {
            s.pop();
            break;
        }
        s.pop();
    }
    format!("{s} GHz")
}

/// Parsed base clock from a WMI CPU string, e.g. `3.3 GHz`.
pub fn clean_cpu_clock(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let at = lower.find('@')?;
    let rest = raw[at + 1..].trim();
    let mut end = 0usize;
    for (i, c) in rest.char_indices() {
        if c.is_ascii_digit() || c == '.' {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    let digits = rest.get(..end)?.trim();
    if digits.is_empty() {
        return None;
    }
    let ghz: f64 = digits.parse().ok()?;
    if ghz <= 0.0 || !ghz.is_finite() {
        return None;
    }
    Some(format_ghz(ghz))
}

/// Dashboard page subtitle: brand, optional clock, friendly uptime.
pub fn format_dashboard_subtitle(brand_raw: &str, uptime_secs: u64) -> String {
    let brand = clean_cpu_brand(brand_raw);
    let up = fmt_uptime_friendly(uptime_secs);
    match clean_cpu_clock(brand_raw) {
        Some(ghz) => format!("{brand} · {ghz} · {up}"),
        None => format!("{brand} · {up}"),
    }
}

/// Subtitle while the brand list is still unread — never shows the "Unknown CPU" placeholder.
pub fn format_dashboard_subtitle_state(brand_ready: bool, brand_raw: &str, uptime_secs: u64) -> String {
    if !brand_ready {
        return format!("Measuring… · {}", fmt_uptime_friendly(uptime_secs));
    }
    format_dashboard_subtitle(brand_raw, uptime_secs)
}

/// Disk gauge on the Dashboard before/after the first disk enumeration.
#[derive(Clone, Debug, PartialEq)]
pub enum DiskCardView {
    Loading,
    NoneFound,
    Ready { frac: f32, value: String, sub: String },
}

/// Pure helper for the Disk card: `NoneFound` only after a completed empty enumeration.
pub fn disk_card_view(ready: bool, rows: &[DiskRow], system_drive: &str) -> DiskCardView {
    if !ready {
        return DiskCardView::Loading;
    }
    let drive = rows.iter().find(|d| d.mount.to_ascii_uppercase().starts_with(&system_drive.to_ascii_uppercase())).or_else(|| rows.first());
    match drive {
        None => DiskCardView::NoneFound,
        Some(d) => {
            let frac = if d.total == 0 { 0.0 } else { d.used as f32 / d.total as f32 };
            DiskCardView::Ready {
                frac,
                value: format!("{:.0}%", frac * 100.0),
                sub: format!("{} free of {}", fmt_bytes(d.free), fmt_bytes(d.total)),
            }
        }
    }
}

/// Network gauge before/after the first byte delta.
#[derive(Clone, Debug, PartialEq)]
pub enum NetCardView {
    Loading,
    Ready { value: String, sub: String },
}

/// Pure helper for the Network card (neutral `—` until the first delta exists).
pub fn net_card_view(ready: bool, down_bps: f64, up_bps: f64) -> NetCardView {
    if !ready {
        return NetCardView::Loading;
    }
    let now = down_bps + up_bps;
    NetCardView::Ready { value: fmt_bps(now), sub: format!("↓ {}   ↑ {}", fmt_bps(down_bps), fmt_bps(up_bps)) }
}

/// One process in an end-tree confirmation: identity frozen when the dialog opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeMember {
    pub pid: u32,
    pub name: String,
    pub created: Option<u64>,
}

/// One row from a single point-in-time process enumeration (Toolhelp on Windows): pid, parent, image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSnapEntry {
    pub pid: u32,
    pub ppid: u32,
    pub image: String,
}

/// Single snapshot pass for end-process-tree.
///
/// `selected` is the identity from the user's original selection (pid + image + FILETIME) and is
/// never replaced. `entries` must come from one enumeration (pid + ppid + image together). Each
/// admitted member is opened once for creation; a child is included only when its snapshot ppid
/// equals a verified member, the open image matches the snapshot image, and creation >= parent
/// creation. Links from an earlier enumeration are never combined with identities read later.
pub fn snapshot_end_tree(
    selected: &TreeMember,
    entries: &[TreeSnapEntry],
    mut read_identity: impl FnMut(u32) -> Option<(String, Option<u64>)>,
) -> Result<(TreeMember, Vec<TreeMember>), String> {
    let Some(root_entry) = entries.iter().find(|e| e.pid == selected.pid) else {
        return Err("the process has ended".to_owned());
    };
    if !root_entry.image.eq_ignore_ascii_case(&selected.name) {
        return Err("the process has ended".to_owned());
    }
    match read_identity(selected.pid) {
        Some((name, created)) if identity_matches(&selected.name, selected.created, &name, created).is_ok() => {}
        _ => return Err("the process has ended".to_owned()),
    }
    // Root stays the selection — never refresh name/creation from the live handle.
    let root = selected.clone();
    let mut by_parent: HashMap<u32, Vec<&TreeSnapEntry>> = HashMap::new();
    for e in entries {
        by_parent.entry(e.ppid).or_default().push(e);
    }
    let mut members = Vec::new();
    let mut verified: HashMap<u32, TreeMember> = HashMap::new();
    verified.insert(root.pid, root.clone());
    let mut queue = vec![root.pid];
    while let Some(parent_pid) = queue.pop() {
        let Some(parent) = verified.get(&parent_pid).cloned() else { continue };
        let Some(parent_created) = parent.created else { continue };
        let Some(children) = by_parent.get(&parent_pid) else { continue };
        for child in children {
            if child.pid == parent_pid || verified.contains_key(&child.pid) {
                continue;
            }
            let Some((live_image, created)) = read_identity(child.pid) else {
                continue;
            };
            // PID reused between enumeration and open: snapshot image no longer matches.
            if !live_image.eq_ignore_ascii_case(&child.image) {
                continue;
            }
            let Some(child_created) = created else { continue };
            if child_created < parent_created {
                continue;
            }
            let member = TreeMember { pid: child.pid, name: child.image.clone(), created: Some(child_created) };
            verified.insert(member.pid, member.clone());
            members.push(member);
            queue.push(child.pid);
        }
    }
    Ok((root, members))
}

#[cfg(test)]
mod tests {
    use super::{identity_matches, snapshot_end_tree, TreeMember, TreeSnapEntry};
    use std::collections::HashMap;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum TreeMemberCheck {
        Match,
        Skip(String),
    }

    fn check_tree_member(expected: &TreeMember, live_name: Option<&str>, live_created: Option<u64>) -> TreeMemberCheck {
        match live_name {
            None => TreeMemberCheck::Skip(format!("{} ({}) is gone or could not be identified", expected.name, expected.pid)),
            Some(name) => match identity_matches(&expected.name, expected.created, name, live_created) {
                Ok(()) => TreeMemberCheck::Match,
                Err(e) => TreeMemberCheck::Skip(format!("{} ({}): {e}", expected.name, expected.pid)),
            },
        }
    }

    /// Plans an end-tree execute from a frozen snapshot. Never invents members that were not listed
    /// when the dialog opened (a child that appeared later is not included).
    fn plan_end_tree(members: &[TreeMember], live: &HashMap<u32, (String, Option<u64>)>) -> (Vec<TreeMember>, Vec<String>) {
        let mut ok = Vec::new();
        let mut skipped = Vec::new();
        for m in members {
            let (name, created) = match live.get(&m.pid) {
                Some((n, c)) => (Some(n.as_str()), *c),
                None => (None, None),
            };
            match check_tree_member(m, name, created) {
                TreeMemberCheck::Match => ok.push(m.clone()),
                TreeMemberCheck::Skip(why) => skipped.push(why),
            }
        }
        (ok, skipped)
    }

    fn entries(rows: &[(u32, u32, &str)]) -> Vec<TreeSnapEntry> {
        rows.iter().map(|&(pid, ppid, image)| TreeSnapEntry { pid, ppid, image: image.into() }).collect()
    }

    #[test]
    fn identity_name_and_start_time() {
        assert!(identity_matches("chrome.exe", Some(100), "chrome.exe", Some(100)).is_ok());
        assert!(identity_matches("chrome.exe", Some(100), "CHROME.EXE", Some(100)).is_ok());
        // Name changed: PID was reused by a different program.
        let e = identity_matches("chrome.exe", Some(100), "notepad.exe", Some(200)).unwrap_err();
        assert!(e.contains("notepad.exe"));
        // Same name, later start: PID was reused by a new instance.
        let e = identity_matches("chrome.exe", Some(100), "chrome.exe", Some(200)).unwrap_err();
        assert!(e.contains("started later"));
        // Fail closed: unknown start time on either side, or an unreadable name, refuses the action.
        assert!(identity_matches("chrome.exe", Some(100), "chrome.exe", None).is_err());
        assert!(identity_matches("chrome.exe", None, "chrome.exe", Some(100)).is_err());
        assert!(identity_matches("chrome.exe", None, "chrome.exe", None).is_err());
        assert!(identity_matches("chrome.exe", Some(100), "", Some(100)).is_err());
        assert!(identity_matches("", Some(100), "chrome.exe", Some(100)).is_err());
    }

    #[test]
    fn protected_processes() {
        use super::{protection, Protection};
        assert_eq!(protection(4, "System"), Protection::Critical);
        assert_eq!(protection(900, "LSASS.EXE"), Protection::Critical);
        assert_eq!(protection(std::process::id(), "procwell.exe"), Protection::Critical);
        assert_eq!(protection(5000, "explorer.exe"), Protection::Warn);
        assert_eq!(protection(5000, "notepad.exe"), Protection::None);
    }

    #[test]
    fn end_tree_skips_pid_reuse() {
        let snap = TreeMember { pid: 201, name: "chrome.exe".into(), created: Some(2010) };
        // Same PID, later creation: a new process reused the number.
        match check_tree_member(&snap, Some("chrome.exe"), Some(9999)) {
            TreeMemberCheck::Skip(why) => assert!(why.contains("started later") || why.contains("201"), "{why}"),
            TreeMemberCheck::Match => panic!("pid reuse must not match"),
        }
    }

    #[test]
    fn end_tree_skips_mismatched_image() {
        let snap = TreeMember { pid: 201, name: "chrome.exe".into(), created: Some(2010) };
        match check_tree_member(&snap, Some("notepad.exe"), Some(2010)) {
            TreeMemberCheck::Skip(why) => assert!(why.contains("notepad.exe"), "{why}"),
            TreeMemberCheck::Match => panic!("image mismatch must not match"),
        }
    }

    #[test]
    fn end_tree_never_auto_includes_a_new_child() {
        let snap = vec![TreeMember { pid: 201, name: "chrome.exe".into(), created: Some(2010) }];
        let mut live = HashMap::new();
        live.insert(201, ("chrome.exe".into(), Some(2010)));
        // A child that appeared after the dialog opened is live but not in the snapshot.
        live.insert(202, ("chrome.exe".into(), Some(2020)));
        let (ok, skipped) = plan_end_tree(&snap, &live);
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].pid, 201);
        assert!(skipped.is_empty());
        assert!(!ok.iter().any(|m| m.pid == 202), "new child must not be auto-included");
    }

    #[test]
    fn end_tree_snapshot_reads_identity_once_and_ignores_later_change() {
        // Mock source whose creation time for pid 201 changes between calls. Snapshot must read
        // each child once, keep the selected root stamp, and refuse terminate when live differs.
        use std::cell::RefCell;
        use std::collections::HashMap as Map;
        let per_pid_calls: RefCell<Map<u32, u32>> = RefCell::new(Map::new());
        let snap = entries(&[(200, 1, "chrome.exe"), (201, 200, "chrome.exe")]);
        let selected = TreeMember { pid: 200, name: "chrome.exe".into(), created: Some(2000) };
        let (root, members) = snapshot_end_tree(&selected, &snap, |pid| {
            let mut counts = per_pid_calls.borrow_mut();
            let n = counts.entry(pid).or_insert(0);
            *n += 1;
            let call = *n;
            drop(counts);
            let created = match (pid, call) {
                (200, 1) => Some(2000), // verify selection
                (201, 1) => Some(2010),
                (201, _) => Some(9999), // second+ read — must not be used for the snapshot
                _ => Some(0),
            };
            Some(("chrome.exe".to_owned(), created))
        })
        .expect("selected root still live");
        assert_eq!(*per_pid_calls.borrow().get(&200).unwrap_or(&0), 1);
        assert_eq!(*per_pid_calls.borrow().get(&201).unwrap_or(&0), 1);
        assert_eq!(root, selected, "root identity must stay the selection");
        assert_eq!(members, vec![TreeMember { pid: 201, name: "chrome.exe".into(), created: Some(2010) }]);

        // Live process at execute now reports a different creation for 201.
        let mut live = HashMap::new();
        live.insert(201, ("chrome.exe".into(), Some(9999)));
        let (ok, skipped) = plan_end_tree(&members, &live);
        assert!(ok.is_empty(), "changed creation must never be terminated");
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].contains("started later") || skipped[0].contains("201"), "{}", skipped[0]);
    }

    #[test]
    fn end_tree_aborts_when_root_pid_reused_between_selection_and_dialog() {
        // Selection remembered creation 2000; the pid was reused and now reports 9999.
        let selected = TreeMember { pid: 200, name: "chrome.exe".into(), created: Some(2000) };
        let snap = entries(&[(200, 1, "chrome.exe"), (201, 200, "chrome.exe")]);
        let err = snapshot_end_tree(&selected, &snap, |pid| match pid {
            200 => Some(("chrome.exe".into(), Some(9999))),
            201 => Some(("chrome.exe".into(), Some(9999))),
            _ => None,
        })
        .expect_err("reused root must abort");
        assert!(err.contains("the process has ended"), "{err}");
        // Nothing listed or terminated: empty plan from an empty snapshot.
        let (ok, skipped) = plan_end_tree(&[], &HashMap::new());
        assert!(ok.is_empty() && skipped.is_empty());
    }

    #[test]
    fn end_tree_excludes_child_when_pid_reused_between_enumeration_and_open() {
        // Enumeration still lists chrome.exe at 201 under 200; before open, that PID was reused
        // by notepad.exe — image no longer matches the snapshot, so the child is excluded.
        let selected = TreeMember { pid: 200, name: "chrome.exe".into(), created: Some(2000) };
        let snap = entries(&[(200, 1, "chrome.exe"), (201, 200, "chrome.exe")]);
        let (_root, members) = snapshot_end_tree(&selected, &snap, |pid| match pid {
            200 => Some(("chrome.exe".into(), Some(2000))),
            201 => Some(("notepad.exe".into(), Some(9999))),
            _ => None,
        })
        .expect("root still live");
        assert!(members.is_empty(), "reused child PID must not be listed: {members:?}");
        let (ok, skipped) = plan_end_tree(&members, &HashMap::new());
        assert!(ok.is_empty() && skipped.is_empty());
    }
}
