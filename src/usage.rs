//! Usage history (v0.9.4): how busy the CPU, memory, GPU and video memory have been over the last
//! hour, today and the last 7 days. Real measurements only.
//!
//! Every 10 seconds one reading of each (the same numbers the Dashboard shows) is folded into the
//! current minute. When a minute ends, its average and peak are appended as one short line to
//! `%LocalAppData%\Windows Toolbox\usage-history\minutes.csv`. Lines older than 7 days are dropped
//! when the file is read and about once an hour while running, so the file stays under about
//! 0.6 MB (10,080 minutes at roughly 55 bytes; about 0.8 MB on a laptop, whose minutes carry six more battery numbers). Nothing is ever sent anywhere.
//!
//! The history only has minutes in which Windows Toolbox was open; a closed app measures nothing,
//! so every figure says how many minutes it is based on. A GPU that cannot be read (no NVIDIA
//! driver) simply has no GPU figures.
//!
//! The aggregation is plain logic with no clock or file access of its own, so it is unit-tested.

#![forbid(unsafe_code)]
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const KEEP_SECS: i64 = 7 * 24 * 3600;
pub const SAMPLE_EVERY: Duration = Duration::from_secs(10);
/// Minutes of data needed before an average is shown.
pub const ENOUGH_MINUTES: usize = 5;
const MAX_FILE_BYTES: u64 = 4 << 20;
const HEADER: &str = "# windows-toolbox usage history v2: minute,samples,cpu_avg,cpu_max,ram_avg,ram_max,gpu_n,gpu_avg,gpu_max,vram_n,vram_avg_mb,vram_max_mb,vram_total_mb[,batt_n,batt_pct,ac_n,discharging_n,discharge_dW,charging_n] (percent values in tenths; the 6 battery fields are only on minutes that have a battery reading, so older files and PCs without a battery stay valid)";

/// One reading. Percentages are 0..=100, video memory is in megabytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub cpu: f32,
    pub ram: f32,
    pub gpu: Option<f32>,
    pub vram_mb: Option<f32>,
    pub vram_total_mb: Option<f32>,
    /// Battery state; None on a PC without a battery.
    pub batt: Option<crate::battery::Sample>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Cpu,
    Ram,
    Gpu,
    Vram,
}

impl Metric {
    pub const ALL: [Metric; 4] = [Metric::Cpu, Metric::Ram, Metric::Gpu, Metric::Vram];

    pub fn label(self) -> &'static str {
        match self {
            Metric::Cpu => "CPU",
            Metric::Ram => "Memory",
            Metric::Gpu => "GPU load",
            Metric::Vram => "Video memory",
        }
    }
}

/// Average and peak of one metric in one minute. `n == 0` means nothing was read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Agg {
    pub n: u16,
    pub avg: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Minute {
    /// Start of the minute, unix seconds.
    pub t: i64,
    pub n: u16,
    pub cpu: Agg,
    pub ram: Agg,
    pub gpu: Agg,
    /// Video memory used, in MB.
    pub vram: Agg,
    pub vram_total: u32,
    /// Battery readings of the minute (`n == 0`: none, e.g. a desktop).
    pub batt: crate::battery::Agg,
}

impl Minute {
    pub fn agg(&self, m: Metric) -> Agg {
        match m {
            Metric::Cpu => self.cpu,
            Metric::Ram => self.ram,
            Metric::Gpu => self.gpu,
            Metric::Vram => self.vram,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Sum {
    n: u16,
    sum: f64,
    max: f32,
}

impl Sum {
    fn add(&mut self, v: f32) {
        self.n = self.n.saturating_add(1);
        self.sum += f64::from(v);
        self.max = self.max.max(v);
    }

    fn done(self) -> Agg {
        if self.n == 0 {
            Agg::default()
        } else {
            Agg { n: self.n, avg: (self.sum / f64::from(self.n)) as f32, max: self.max }
        }
    }
}

/// The minute being collected.
#[derive(Clone, Copy, Default, Debug)]
pub struct Accum {
    t: i64,
    n: u16,
    cpu: Sum,
    ram: Sum,
    gpu: Sum,
    vram: Sum,
    vram_total: f32,
    batt: crate::battery::Accum,
}

fn clean(v: f32, hi: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, hi)
    } else {
        0.0
    }
}

impl Accum {
    fn add(&mut self, s: Sample) {
        self.n = self.n.saturating_add(1);
        self.cpu.add(clean(s.cpu, 100.0));
        self.ram.add(clean(s.ram, 100.0));
        if let Some(g) = s.gpu {
            self.gpu.add(clean(g, 100.0));
        }
        if let Some(v) = s.vram_mb {
            self.vram.add(clean(v, 1.0e6));
        }
        if let Some(t) = s.vram_total_mb {
            self.vram_total = clean(t, 1.0e6);
        }
        if let Some(b) = s.batt {
            self.batt.add(b);
        }
    }

    fn minute(&self) -> Minute {
        Minute {
            t: self.t,
            n: self.n,
            cpu: self.cpu.done(),
            ram: self.ram.done(),
            gpu: self.gpu.done(),
            vram: self.vram.done(),
            vram_total: self.vram_total.round() as u32,
            batt: self.batt.done(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Range {
    LastHour,
    Today,
    Week,
}

impl Range {
    pub const ALL: [Range; 3] = [Range::LastHour, Range::Today, Range::Week];

    pub fn label(self) -> &'static str {
        match self {
            Range::LastHour => "Last hour",
            Range::Today => "Today",
            Range::Week => "Last 7 days",
        }
    }

    /// First second included. `offset`: seconds to add to UTC to get local time.
    pub fn start(self, now: i64, offset: i64) -> i64 {
        match self {
            Range::LastHour => now - 3600,
            Range::Today => (now + offset).div_euclid(86_400) * 86_400 - offset,
            Range::Week => now - KEEP_SECS,
        }
    }

    /// Chart bucket length in seconds.
    pub fn bucket(self) -> i64 {
        match self {
            Range::LastHour => 60,
            Range::Today => 600,
            Range::Week => 3600,
        }
    }
}

/// One metric over a range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub avg: f32,
    pub peak: f32,
    /// Minutes that had a reading.
    pub minutes: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RangeStats {
    /// Minutes with any reading at all.
    pub covered: usize,
    pub cpu: Option<Stat>,
    pub ram: Option<Stat>,
    pub gpu: Option<Stat>,
    pub vram: Option<Stat>,
    pub vram_total_mb: u32,
}

impl RangeStats {
    pub fn ready(&self) -> bool {
        self.covered >= ENOUGH_MINUTES
    }

    pub fn stat(&self, m: Metric) -> Option<Stat> {
        match m {
            Metric::Cpu => self.cpu,
            Metric::Ram => self.ram,
            Metric::Gpu => self.gpu,
            Metric::Vram => self.vram,
        }
    }
}

/// "collecting… (3 minutes so far)"
pub fn collecting_text(minutes: usize) -> String {
    format!("collecting… ({minutes} {} so far)", if minutes == 1 { "minute" } else { "minutes" })
}

/// "3 h 20 min of data" / "42 minutes of data"
pub fn covered_text(minutes: usize) -> String {
    if minutes >= 120 {
        format!("{} h {:02} min of data", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} {} of data", if minutes == 1 { "minute" } else { "minutes" })
    }
}

/// A point of a chart: the average of each metric in one bucket (None: no reading then).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub t: i64,
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub gpu: Option<f32>,
    pub vram: Option<f32>,
}

/// Minutes in a range that were at or above a level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// Minutes that had a reading.
    pub covered: usize,
    pub over: usize,
}

impl Busy {
    /// Percent of the covered minutes (0 when there is nothing).
    pub fn share(self) -> f32 {
        if self.covered == 0 {
            0.0
        } else {
            self.over as f32 * 100.0 / self.covered as f32
        }
    }
}

/// An hour of the day needs this many minutes of readings before it can be called the busiest.
pub const MIN_HOUR_MINUTES: usize = 10;

#[derive(Clone, Debug, Default)]
pub struct History {
    pub minutes: VecDeque<Minute>,
    cur: Accum,
}

fn weighted(items: impl Iterator<Item = Agg>) -> Option<(f32, f32, usize)> {
    let (mut n, mut sum, mut peak, mut mins) = (0u64, 0.0f64, 0.0f32, 0usize);
    for a in items.filter(|a| a.n > 0) {
        n += u64::from(a.n);
        sum += f64::from(a.avg) * f64::from(a.n);
        peak = peak.max(a.max);
        mins += 1;
    }
    (n > 0).then(|| ((sum / n as f64) as f32, peak, mins))
}

impl History {
    pub fn from_minutes(minutes: VecDeque<Minute>) -> History {
        History { minutes, cur: Accum::default() }
    }

    /// Adds one reading. Returns the minute that just ended, if this reading started a new one.
    pub fn push(&mut self, now: i64, s: Sample) -> Option<Minute> {
        let t = now.div_euclid(60) * 60;
        let mut finished = None;
        if self.cur.n > 0 && self.cur.t != t {
            let m = self.cur.minute();
            // a clock that jumped back must not put minutes out of order or twice
            if self.minutes.back().is_none_or(|b| m.t > b.t) {
                self.minutes.push_back(m);
                finished = Some(m);
            }
            self.cur = Accum::default();
        }
        if self.cur.n == 0 {
            self.cur.t = t;
        }
        self.cur.add(s);
        finished
    }

    /// Drops minutes older than 7 days. Returns how many went.
    pub fn prune(&mut self, now: i64) -> usize {
        let mut gone = 0;
        while self.minutes.front().is_some_and(|m| now - m.t >= KEEP_SECS) {
            self.minutes.pop_front();
            gone += 1;
        }
        gone
    }

    /// Finished minutes plus the one in progress.
    fn all(&self) -> impl Iterator<Item = Minute> + '_ {
        self.minutes.iter().copied().chain((self.cur.n > 0).then(|| self.cur.minute()))
    }

    /// Minutes (finished and in progress) from `from` up to `now`, oldest first.
    pub fn minutes_since(&self, from: i64, now: i64) -> Vec<Minute> {
        self.all().filter(|m| m.t + 60 > from && m.t <= now).collect()
    }

    pub fn stats(&self, now: i64, range: Range, offset: i64) -> RangeStats {
        let from = range.start(now, offset);
        let ms: Vec<Minute> = self.all().filter(|m| m.t + 60 > from && m.t <= now).collect();
        let st = |m: Metric| weighted(ms.iter().map(|x| x.agg(m))).map(|(avg, peak, minutes)| Stat { avg, peak, minutes });
        RangeStats {
            covered: ms.len(),
            cpu: st(Metric::Cpu),
            ram: st(Metric::Ram),
            gpu: st(Metric::Gpu),
            vram: st(Metric::Vram),
            vram_total_mb: ms.iter().rev().map(|m| m.vram_total).find(|v| *v > 0).unwrap_or(0),
        }
    }

    /// How many of the minutes in `range` had an average of `threshold` percent or more.
    pub fn busy(&self, now: i64, range: Range, offset: i64, m: Metric, threshold: f32) -> Busy {
        let from = range.start(now, offset);
        let mut b = Busy::default();
        for x in self.all().filter(|x| x.t + 60 > from && x.t <= now) {
            let a = x.agg(m);
            if a.n == 0 {
                continue;
            }
            b.covered += 1;
            if a.avg >= threshold {
                b.over += 1;
            }
        }
        b
    }

    /// The local clock hour (0..=23) with the highest average of `m`, and that average. Hours with
    /// fewer than `MIN_HOUR_MINUTES` of readings are skipped so a single busy minute is not a trend.
    pub fn busiest_hour(&self, now: i64, range: Range, offset: i64, m: Metric) -> Option<(u8, f32)> {
        let from = range.start(now, offset);
        let mut sum = [0.0f64; 24];
        let mut n = [0usize; 24];
        for x in self.all().filter(|x| x.t + 60 > from && x.t <= now) {
            let a = x.agg(m);
            if a.n == 0 {
                continue;
            }
            let h = (x.t + offset).div_euclid(3600).rem_euclid(24) as usize;
            sum[h] += f64::from(a.avg);
            n[h] += 1;
        }
        (0..24).filter(|&h| n[h] >= MIN_HOUR_MINUTES).map(|h| (h as u8, (sum[h] / n[h] as f64) as f32)).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Chart points, oldest first: one per bucket from the start of the range to `now`.
    pub fn series(&self, now: i64, range: Range, offset: i64) -> Vec<Point> {
        let b = range.bucket();
        let from = range.start(now, offset).div_euclid(b) * b;
        let n = ((now - from) / b + 1).clamp(1, 400) as usize;
        let mut pts: Vec<Vec<Minute>> = vec![Vec::new(); n];
        for m in self.all() {
            if m.t < from || m.t > now {
                continue;
            }
            let i = ((m.t - from) / b) as usize;
            if let Some(v) = pts.get_mut(i) {
                v.push(m);
            }
        }
        pts.into_iter()
            .enumerate()
            .map(|(i, v)| {
                let avg = |m: Metric| weighted(v.iter().map(|x| x.agg(m))).map(|(a, _, _)| a);
                Point {
                    t: from + i as i64 * b,
                    cpu: avg(Metric::Cpu),
                    ram: avg(Metric::Ram),
                    gpu: avg(Metric::Gpu),
                    vram: avg(Metric::Vram),
                }
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------------

fn tenths(v: f32) -> i64 {
    (f64::from(v) * 10.0).round() as i64
}

pub fn to_line(m: &Minute) -> String {
    format!(
        "{},{},{},{},{},{},{},{},{},{},{},{},{}{}",
        m.t,
        m.n,
        tenths(m.cpu.avg),
        tenths(m.cpu.max),
        tenths(m.ram.avg),
        tenths(m.ram.max),
        m.gpu.n,
        tenths(m.gpu.avg),
        tenths(m.gpu.max),
        m.vram.n,
        m.vram.avg.round() as i64,
        m.vram.max.round() as i64,
        m.vram_total,
        crate::battery::csv_tail(&m.batt)
    )
}

/// Reads one line; anything that is not a sane minute is refused, so a damaged or edited file
/// cannot put nonsense on the charts.
pub fn from_line(l: &str) -> Option<Minute> {
    let v: Vec<i64> = l.trim().split(',').map(|x| x.trim().parse::<i64>()).collect::<Result<_, _>>().ok()?;
    // 13 fields (v1, and PCs without a battery) or 13 + 6 battery fields (v2)
    if (v.len() != 13 && v.len() != 19) || v[0] < 1_000_000_000 || v[0] > 10_000_000_000 || v[0] % 60 != 0 {
        return None;
    }
    let pct = |x: i64| (0..=1000).contains(&x).then_some(x as f32 / 10.0);
    let n = |x: i64| (0..=600).contains(&x).then_some(x as u16);
    let mb = |x: i64| (0..=1_000_000).contains(&x).then_some(x as f32);
    let (total, gn, vn) = (n(v[1])?, n(v[6])?, n(v[9])?);
    if total == 0 {
        return None;
    }
    let (cpu, ram) = (Agg { n: total, avg: pct(v[2])?, max: pct(v[3])? }, Agg { n: total, avg: pct(v[4])?, max: pct(v[5])? });
    let gpu = if gn > 0 { Agg { n: gn, avg: pct(v[7])?, max: pct(v[8])? } } else { Agg::default() };
    let vram = if vn > 0 { Agg { n: vn, avg: mb(v[10])?, max: mb(v[11])? } } else { Agg::default() };
    let batt = if v.len() == 19 { crate::battery::from_csv_tail(&v[13..])? } else { crate::battery::Agg::default() };
    Some(Minute { t: v[0], n: total, cpu, ram, gpu, vram, vram_total: u32::try_from(v[12]).ok().filter(|t| *t <= 1_000_000)?, batt })
}

/// Reads the file: sane lines only, oldest first, no duplicates, nothing older than 7 days.
/// Returns the minutes and whether the file has lines that should be dropped (so it is rewritten).
pub fn read_file(path: &Path, now: i64) -> (VecDeque<Minute>, bool) {
    let Ok(m) = std::fs::metadata(path) else { return (VecDeque::new(), false) };
    if m.len() > MAX_FILE_BYTES {
        return (VecDeque::new(), true);
    }
    let Ok(text) = std::fs::read_to_string(path) else { return (VecDeque::new(), true) };
    let mut out: VecDeque<Minute> = VecDeque::new();
    let mut lines = 0usize;
    for l in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        lines += 1;
        if let Some(m) = from_line(l) {
            if now - m.t < KEEP_SECS && m.t <= now + 120 && out.back().is_none_or(|b| m.t > b.t) {
                out.push_back(m);
            }
        }
    }
    let dirty = out.len() != lines;
    (out, dirty)
}

pub fn write_file(path: &Path, minutes: &VecDeque<Minute>) -> Result<(), String> {
    let mut text = String::with_capacity(minutes.len() * 56 + HEADER.len() + 2);
    text.push_str(HEADER);
    text.push('\n');
    for m in minutes {
        text.push_str(&to_line(m));
        text.push('\n');
    }
    crate::agents::write_atomic(path, &text)
}

pub fn append_line(path: &Path, m: &Minute) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let new = !path.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
    if new {
        writeln!(f, "{HEADER}").map_err(|e| e.to_string())?;
    }
    writeln!(f, "{}", to_line(m)).map_err(|e| e.to_string())
}

/// The saved history, read only (nothing is rewritten), for the MCP server. The preview build
/// returns the believable demo week.
pub fn load_readonly(now: i64) -> History {
    if crate::llm::demo_mode() {
        return History::from_minutes(demo_minutes(now));
    }
    History::from_minutes(read_file(&file_path(), now).0)
}

pub fn file_path() -> PathBuf {
    crate::heal::log_path().with_file_name("usage-history").join("minutes.csv")
}

/// The history the app keeps: in memory, mirrored to the file one finished minute at a time.
pub struct Store {
    pub hist: History,
    path: Option<PathBuf>,
    last_sample: Option<Instant>,
    last_prune: i64,
}

impl Store {
    pub fn open(now: i64) -> Store {
        if crate::llm::demo_mode() {
            // Preview builds only: a screenshot can replay a real history file, moved so it ends now.
            #[cfg(not(windows))]
            if let Some(f) = std::env::var_os("TOOLBOX_SHOT_USAGE") {
                let text = std::fs::read_to_string(&f).unwrap_or_default();
                let mut minutes: VecDeque<Minute> = text.lines().filter_map(from_line).collect();
                if let Some(last) = minutes.back().map(|m| m.t) {
                    let shift = now.div_euclid(60) * 60 - last;
                    for m in &mut minutes {
                        m.t += shift;
                    }
                    return Store { hist: History::from_minutes(minutes), path: None, last_sample: None, last_prune: now };
                }
            }
            return Store { hist: History::from_minutes(demo_minutes(now)), path: None, last_sample: None, last_prune: now };
        }
        let path = file_path();
        let (minutes, dirty) = read_file(&path, now);
        if dirty {
            let _ = write_file(&path, &minutes);
        }
        Store { hist: History::from_minutes(minutes), path: Some(path), last_sample: None, last_prune: now }
    }

    /// True when a new reading is due (every 10 seconds).
    pub fn due(&self) -> bool {
        self.last_sample.is_none_or(|t| t.elapsed() >= SAMPLE_EVERY)
    }

    pub fn record(&mut self, now: i64, s: Sample) {
        self.last_sample = Some(Instant::now());
        if let Some(m) = self.hist.push(now, s) {
            if let Some(p) = &self.path {
                let _ = append_line(p, &m);
            }
        }
        if now - self.last_prune > 3600 {
            self.last_prune = now;
            if self.hist.prune(now) > 0 {
                if let Some(p) = &self.path {
                    let _ = write_file(p, &self.hist.minutes);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Preview build only: a believable week, so the cards and charts can be shown without a real PC
// ---------------------------------------------------------------------------------------------

fn demo_minutes(now: i64) -> VecDeque<Minute> {
    let mut out = VecDeque::new();
    let start = (now - KEEP_SECS).div_euclid(60) * 60 + 60;
    let off = crate::cmd::local_offset_secs();
    let mut t = start;
    while t < now - 60 {
        let local = t + off;
        let hour = local.div_euclid(3600).rem_euclid(24);
        let day = local.div_euclid(86_400);
        // the PC is on from about 08:00 to 23:00 and busy in two work blocks and an evening of GPU work
        if (8..23).contains(&hour) || day.rem_euclid(3) == 0 && hour < 2 {
            let phase = (t / 60) as f32;
            let wob = (phase * 0.11).sin() * 0.5 + (phase * 0.031).cos() * 0.5;
            let work = matches!(hour, 9..=11 | 14..=17);
            let gpu_job = matches!(hour, 20..=22) || day.rem_euclid(3) == 0 && hour < 2;
            let cpu = (if work { 38.0 } else { 14.0 } + wob * 12.0 + if gpu_job { 10.0 } else { 0.0 }).clamp(2.0, 96.0);
            let ram = (46.0 + if work { 12.0 } else { 0.0 } + (phase * 0.004).sin() * 5.0 + wob * 2.0).clamp(20.0, 92.0);
            let gpu = if gpu_job {
                (72.0 + wob * 20.0).clamp(30.0, 99.0)
            } else {
                (3.0 + wob.abs() * 6.0 + if work { 8.0 } else { 0.0 }).clamp(0.0, 40.0)
            };
            let vram = if gpu_job { 3000.0 + wob * 250.0 } else { 700.0 + if work { 400.0 } else { 0.0 } + wob * 60.0 };
            let a = |avg: f32, spread: f32, n: u16| Agg { n, avg, max: (avg + spread).min(100.0) };
            out.push_back(Minute {
                t,
                n: 6,
                cpu: a(cpu, 14.0, 6),
                ram: a(ram, 2.0, 6),
                gpu: a(gpu, 15.0, 6),
                vram: Agg { n: 6, avg: vram, max: vram + 120.0 },
                vram_total: 4096,
                batt: crate::battery::demo_agg(t),
            });
        }
        t += 60;
    }
    out
}

#[cfg(test)]
mod tests;
