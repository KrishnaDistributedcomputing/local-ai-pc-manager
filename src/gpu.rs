//! NVIDIA GPU monitor (v0.8.2). Reads utilization, temperature, memory, power and clocks by
//! running the driver's own `nvidia-smi.exe` (no shell, absolute path from a folder only an
//! administrator can write to, output size and time limited) every few seconds, and only while a
//! page that shows it is open or the trainer needs the numbers.
//!
//! The parser is pure and fuzzed: whatever the tool prints, it returns samples or an error.

#![forbid(unsafe_code)]
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Samples kept for the charts (one every 3 seconds, so about 6 minutes).
pub const HISTORY: usize = 120;
const POLL: Duration = Duration::from_secs(3);
const RECHECK_MISSING: Duration = Duration::from_secs(60);
/// How often the GPU is read just for the usage history (no GPU page open).
const SLOW_POLL: Duration = Duration::from_secs(10);
/// Columns of the `--query-gpu` list below.
const FIELDS: usize = 13;
const QUERY: &str = "--query-gpu=index,name,driver_version,utilization.gpu,utilization.memory,temperature.gpu,memory.used,memory.total,power.draw,power.limit,clocks.sm,clocks.mem,fan.speed";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSample {
    pub index: u32,
    pub name: String,
    pub driver: String,
    pub util: Option<f32>,
    pub mem_util: Option<f32>,
    pub temp: Option<f32>,
    pub mem_used_mb: Option<f32>,
    pub mem_total_mb: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub sm_mhz: Option<f32>,
    pub mem_mhz: Option<f32>,
    pub fan_pct: Option<f32>,
}

impl GpuSample {
    pub fn mem_frac(&self) -> Option<f32> {
        match (self.mem_used_mb, self.mem_total_mb) {
            (Some(u), Some(t)) if t > 0.0 => Some((u / t).clamp(0.0, 1.0)),
            _ => None,
        }
    }
}

/// One value of the CSV: laptops print `[N/A]` or `[Not Supported]` for what they cannot read.
fn num(s: &str) -> Option<f32> {
    let s = s.trim();
    if s.starts_with('[') {
        return None;
    }
    s.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0 && *v < 1.0e7)
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_owned()
}

/// Parses `nvidia-smi --query-gpu=... --format=csv,noheader,nounits`.
pub fn parse_smi(text: &str) -> Result<Vec<GpuSample>, String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != FIELDS {
            let msg: String = clean(line, 120);
            return Err(format!("nvidia-smi answered in a form this version does not understand: {msg}"));
        }
        out.push(GpuSample {
            index: f[0].parse().unwrap_or(out.len() as u32),
            name: clean(f[1], 64),
            driver: clean(f[2], 24),
            util: num(f[3]).map(|v| v.min(100.0)),
            mem_util: num(f[4]).map(|v| v.min(100.0)),
            temp: num(f[5]),
            mem_used_mb: num(f[6]),
            mem_total_mb: num(f[7]),
            power_w: num(f[8]),
            power_limit_w: num(f[9]),
            sm_mhz: num(f[10]),
            mem_mhz: num(f[11]),
            fan_pct: num(f[12]),
        });
        if out.len() >= 8 {
            break;
        }
    }
    if out.is_empty() {
        return Err("nvidia-smi listed no GPU".to_owned());
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum GpuStatus {
    Starting,
    Ok,
    /// No NVIDIA driver tool on this PC (other GPU vendors, or the driver is not installed).
    Missing(String),
    Error(String),
}

#[derive(Clone, Copy, Debug)]
pub struct GpuPoint {
    pub util: f32,
    pub temp: f32,
}

#[derive(Clone, Debug)]
pub struct GpuInfo {
    pub status: GpuStatus,
    pub samples: Vec<GpuSample>,
    pub history: VecDeque<GpuPoint>,
    pub updated: Option<Instant>,
}

impl GpuInfo {
    fn new() -> Self {
        Self { status: GpuStatus::Starting, samples: Vec::new(), history: VecDeque::new(), updated: None }
    }

    /// The hottest reading across GPUs, used by the trainer's safety limit.
    pub fn max_temp(&self) -> Option<f32> {
        self.samples.iter().filter_map(|s| s.temp).fold(None, |a: Option<f32>, t| Some(a.map_or(t, |x| x.max(t))))
    }

    pub fn present(&self) -> bool {
        self.status == GpuStatus::Ok && !self.samples.is_empty()
    }

    fn push(&mut self, samples: Vec<GpuSample>) {
        if let Some(s) = samples.first() {
            if self.history.len() >= HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(GpuPoint { util: s.util.unwrap_or(0.0), temp: s.temp.unwrap_or(0.0) });
        }
        self.samples = samples;
        self.status = GpuStatus::Ok;
        self.updated = Some(Instant::now());
    }
}

/// Shared handle: the UI and the trainer read `info`; the sampler thread writes it.
pub struct Gpu {
    pub info: Mutex<GpuInfo>,
    epoch: Instant,
    want_until_ms: AtomicU64,
    /// The usage history wants a reading every 10 seconds, even when no GPU page is open.
    slow_until_ms: AtomicU64,
    /// Preview build only: the trainer says whether the fake GPU is busy.
    pub demo_load: AtomicBool,
}

impl Gpu {
    pub fn spawn(ctx: eframe::egui::Context) -> Arc<Gpu> {
        let gpu = Arc::new(Gpu {
            info: Mutex::new(GpuInfo::new()),
            epoch: Instant::now(),
            want_until_ms: AtomicU64::new(0),
            slow_until_ms: AtomicU64::new(0),
            demo_load: AtomicBool::new(false),
        });
        let g = Arc::clone(&gpu);
        let _ = std::thread::Builder::new().name("gpu".to_owned()).spawn(move || sampler(&g, &ctx));
        gpu
    }

    /// "Someone is looking": keep sampling for `d` from now.
    pub fn want(&self, d: Duration) {
        let until = (self.epoch.elapsed() + d).as_millis() as u64;
        self.want_until_ms.fetch_max(until, Ordering::Relaxed);
    }

    /// "Keep a slow reading going" for `d` from now (the usage history).
    pub fn want_slow(&self, d: Duration) {
        let until = (self.epoch.elapsed() + d).as_millis() as u64;
        self.slow_until_ms.fetch_max(until, Ordering::Relaxed);
    }

    fn slow_wanted(&self) -> bool {
        (self.epoch.elapsed().as_millis() as u64) < self.slow_until_ms.load(Ordering::Relaxed)
    }

    fn wanted(&self) -> bool {
        (self.epoch.elapsed().as_millis() as u64) < self.want_until_ms.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> GpuInfo {
        self.info.lock().map(|g| g.clone()).unwrap_or_else(|_| GpuInfo::new())
    }
}

fn sampler(g: &Gpu, ctx: &eframe::egui::Context) {
    let mut last = Instant::now().checked_sub(POLL).unwrap_or_else(Instant::now);
    let mut missing_since: Option<Instant> = None;
    let mut tick = 0u32;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let fast = g.wanted();
        if !fast && !g.slow_wanted() {
            continue;
        }
        let gap = if missing_since.is_some() {
            RECHECK_MISSING
        } else if fast {
            POLL
        } else {
            SLOW_POLL
        };
        if last.elapsed() < gap {
            continue;
        }
        last = Instant::now();
        tick = tick.wrapping_add(1);
        let result = if crate::llm::demo_mode() { Ok(demo_sample(tick, g.demo_load.load(Ordering::Relaxed))) } else { query() };
        if let Ok(mut info) = g.info.lock() {
            match result {
                Ok(s) => {
                    missing_since = None;
                    info.push(s);
                }
                Err(QueryError::Missing(m)) => {
                    missing_since.get_or_insert_with(Instant::now);
                    info.samples.clear();
                    info.status = GpuStatus::Missing(m);
                }
                Err(QueryError::Failed(m)) => {
                    info.samples.clear();
                    info.status = GpuStatus::Error(m);
                }
            }
        }
        // The slow reading (usage history, waiting for idle) needs no new frame: whoever uses it
        // reads the snapshot when they next draw.
        if fast {
            ctx.request_repaint();
        }
    }
}

enum QueryError {
    Missing(String),
    Failed(String),
}

#[cfg(windows)]
fn find_smi() -> Option<String> {
    use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;
    let mut c = vec![crate::cmd::system_exe("nvidia-smi.exe")];
    if let Some(pf) = crate::cmd::known_folder(&FOLDERID_ProgramFiles) {
        c.push(format!(r"{pf}\NVIDIA Corporation\NVSMI\nvidia-smi.exe"));
    }
    c.into_iter().find(|p| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false))
}

#[cfg(not(windows))]
fn find_smi() -> Option<String> {
    None
}

/// One reading on the calling thread (the MCP server and other worker-thread callers).
pub fn read_blocking() -> Result<Vec<GpuSample>, String> {
    if crate::llm::demo_mode() {
        return Ok(demo_sample(1, false));
    }
    query().map_err(|e| match e {
        QueryError::Missing(m) | QueryError::Failed(m) => m,
    })
}

fn query() -> Result<Vec<GpuSample>, QueryError> {
    let Some(exe) = find_smi() else {
        return Err(QueryError::Missing(
            "nvidia-smi was not found. This page needs an NVIDIA GPU with its driver installed (nvidia-smi.exe ships with the driver)."
                .to_owned(),
        ));
    };
    let (out, code) =
        crate::cmd::run_hidden(&exe, &[QUERY, "--format=csv,noheader,nounits"], Duration::from_secs(10)).map_err(QueryError::Failed)?;
    if code != 0 {
        return Err(QueryError::Failed(format!("nvidia-smi failed (exit code {code}): {}", clean(&out, 160))));
    }
    parse_smi(&out).map_err(QueryError::Failed)
}

/// Preview build: a believable laptop RTX GPU that gets busy when the fake trainer runs.
fn demo_sample(tick: u32, busy: bool) -> Vec<GpuSample> {
    let t = tick as f32;
    let wave = (t * 0.7).sin() * 0.5 + 0.5;
    let (util, temp, mem, power) = if busy {
        (86.0 + wave * 11.0, (62.0 + t.min(14.0) * 0.8 + wave * 2.0).min(78.0), 2350.0 + wave * 60.0, 44.0 + wave * 10.0)
    } else {
        (2.0 + wave * 5.0, 41.0 + wave * 1.5, 920.0, 11.0 + wave * 2.0)
    };
    vec![GpuSample {
        index: 0,
        name: "NVIDIA RTX A2000 Laptop GPU".to_owned(),
        driver: "566.36".to_owned(),
        util: Some(util),
        mem_util: Some(if busy { 61.0 } else { 3.0 }),
        temp: Some(temp),
        mem_used_mb: Some(mem),
        mem_total_mb: Some(4096.0),
        power_w: Some(power),
        power_limit_w: Some(60.0),
        sm_mhz: Some(if busy { 2130.0 } else { 210.0 }),
        mem_mhz: Some(if busy { 8001.0 } else { 405.0 }),
        fan_pct: None,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "0, NVIDIA GeForce RTX 4060 Laptop GPU, 566.36, 97, 61, 74, 6420, 8188, 82.50, 100.00, 2130, 8001, [N/A]\n";

    #[test]
    fn parses_a_normal_line() {
        let v = parse_smi(GOOD).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "NVIDIA GeForce RTX 4060 Laptop GPU");
        assert_eq!(v[0].util, Some(97.0));
        assert_eq!(v[0].temp, Some(74.0));
        assert_eq!(v[0].power_w, Some(82.5));
        assert_eq!(v[0].fan_pct, None);
        assert!((v[0].mem_frac().unwrap() - 0.784).abs() < 0.01);
    }

    #[test]
    fn unsupported_fields_become_none_and_two_gpus_work() {
        let t = "0, GPU A, 1.0, [N/A], [Not Supported], [N/A], [N/A], [N/A], [N/A], [N/A], [N/A], [N/A], [N/A]\n1, GPU B, 1.0, 5, 1, 40, 1, 2, 3, 4, 5, 6, 7\n";
        let v = parse_smi(t).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].util, None);
        assert_eq!(v[1].index, 1);
        assert_eq!(v[1].mem_frac(), Some(0.5));
    }

    #[test]
    fn bad_output_is_an_error_not_a_panic() {
        assert!(parse_smi("").is_err());
        assert!(parse_smi("NVIDIA-SMI has failed because it couldn't communicate with the NVIDIA driver.").is_err());
        assert!(parse_smi("1,2,3").is_err());
        // Wild numbers are rejected rather than shown.
        let v = parse_smi("0, G, d, -5, 1e99, NaN, inf, 9, 1, 1, 1, 1, 1").unwrap();
        assert_eq!(v[0].util, None);
        assert_eq!(v[0].temp, None);
        assert_eq!(v[0].mem_used_mb, None);
    }

    #[test]
    fn names_are_cleaned() {
        let v = parse_smi("0, \u{1b}[31mEvil\u{7} GPU, d, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1").unwrap();
        assert_eq!(v[0].name, "[31mEvil GPU");
    }

    #[test]
    fn history_is_bounded() {
        let mut i = GpuInfo::new();
        for _ in 0..(HISTORY + 20) {
            i.push(parse_smi(GOOD).unwrap());
        }
        assert_eq!(i.history.len(), HISTORY);
        assert_eq!(i.max_temp(), Some(74.0));
        assert!(i.present());
    }
}
