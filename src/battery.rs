//! Battery monitor (v0.9.8): what the battery is doing and how healthy it is, in plain language.
//!
//! This file is plain logic with no Windows calls, no clock and no files, so all of it is unit
//! tested. The numbers come from `battery_sys.rs` (Windows: the `ROOT\WMI` battery classes and
//! `GetSystemPowerStatus`; the Linux preview: demo data) as a [`Raw`] and are turned into a
//! [`Reading`] here. Nothing here changes any setting.
//!
//! What is measured and what is estimated:
//! * charge, capacity, wear, cycles, rate, voltage: read from the battery itself;
//! * time left / time to full: capacity divided by the present rate (or Windows' own figure), so
//!   it moves with what the PC is doing right now;
//! * "typical" figures: averages of this app's own history (only minutes the app was open);
//! * "programs that use the most power": there is no per-program power reading on Windows, so
//!   CPU use is shown as a rough clue and labelled an estimate.

#![forbid(unsafe_code)]

use crate::usage::Minute;

/// Health below this is reported by self-healing (notify only).
pub const HEALTH_WARN_PCT: f32 = 70.0;
/// "Low battery" for self-healing: below this and discharging.
pub const LOW_PCT: f32 = 15.0;
/// Windows reports this when it has no estimate (`GetSystemPowerStatus`, `BatteryRuntime`).
pub const UNKNOWN_U32: u64 = 0xFFFF_FFFF;
/// Times longer than this are not shown (the rate is too small to mean anything).
const MAX_SHOWN_SECS: f32 = 48.0 * 3600.0;

// ---------------------------------------------------------------------------------------------
// Raw values and the reading made from them
// ---------------------------------------------------------------------------------------------

// The registry-based power mode is read on Windows only; the Linux preview never builds most of these.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PowerMode {
    #[default]
    Balanced,
    BestEfficiency,
    BetterPerformance,
    BestPerformance,
    Unknown,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl PowerMode {
    pub fn label(self) -> &'static str {
        match self {
            PowerMode::Balanced => "Balanced",
            PowerMode::BestEfficiency => "Best power efficiency",
            PowerMode::BetterPerformance => "Better performance",
            PowerMode::BestPerformance => "Best performance",
            PowerMode::Unknown => "not readable",
        }
    }

    /// Windows' "power mode" slider is a power-scheme overlay identified by a GUID; the all-zero
    /// GUID means "no overlay" (Balanced).
    pub fn from_guid(g: &str) -> PowerMode {
        match g.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase().as_str() {
            "00000000-0000-0000-0000-000000000000" => PowerMode::Balanced,
            "961cc777-2547-4f9d-8174-7d86181b8a7a" => PowerMode::BestEfficiency,
            "3af9b8d9-7c97-431d-ad78-34a8bfea439f" => PowerMode::BetterPerformance,
            "ded574b5-45a0-4f42-8737-46345c09c238" => PowerMode::BestPerformance,
            _ => PowerMode::Unknown,
        }
    }
}

/// The power mode from the two registry values Windows keeps: the active "overlay" (the Power mode
/// slider) and the active power plan. No overlay value means the slider was never moved (Balanced).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn power_mode_from(overlay: Option<&str>, plan: Option<&str>) -> PowerMode {
    if let Some(o) = overlay.map(str::trim).filter(|o| !o.is_empty()) {
        return PowerMode::from_guid(o);
    }
    match plan.map(|p| p.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("381b4222-f694-41f0-9685-ff5bb260df2e") => PowerMode::Balanced,
        Some("a1841308-3541-4fab-bc81-f71556f20b4a") => PowerMode::BestEfficiency,
        Some("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c") | Some("e9a42b02-d5df-448d-aa00-03f14749eb61") => PowerMode::BestPerformance,
        _ => PowerMode::Unknown,
    }
}

/// Everything read in one go, before any maths. `None` means "not available".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw {
    /// Set when Windows says there is no battery at all (`BatteryFlag == 128`).
    pub no_battery: bool,
    pub remaining_mwh: Option<u64>,
    pub full_mwh: Option<u64>,
    pub design_mwh: Option<u64>,
    pub charge_rate_mw: Option<u64>,
    pub discharge_rate_mw: Option<u64>,
    pub charging: bool,
    pub discharging: bool,
    pub critical: bool,
    pub voltage_mv: Option<u64>,
    pub cycles: Option<u64>,
    /// The 4 ASCII letters of the chemistry packed in a number ("LION" for lithium-ion).
    pub chemistry_code: Option<u64>,
    /// `Win32_Battery.Chemistry` (6 = lithium-ion), used when the packed code is missing.
    pub chemistry_wmi: Option<u64>,
    pub manufacturer: String,
    pub name: String,
    // GetSystemPowerStatus
    pub sys_percent: Option<u64>,
    pub sys_ac: Option<bool>,
    pub saver: bool,
    pub sys_secs_left: Option<u64>,
    pub power_mode: PowerMode,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Charging,
    Discharging,
    /// On AC power and not charging (full, or held at a limit).
    PluggedIn,
    Full,
    Unknown,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Charging => "Charging",
            State::Discharging => "On battery",
            State::PluggedIn => "Plugged in, not charging",
            State::Full => "Fully charged",
            State::Unknown => "Unknown",
        }
    }

    /// One or two words, for the small label inside the gauge.
    pub fn short(self) -> &'static str {
        match self {
            State::Charging => "charging",
            State::Discharging => "on battery",
            State::PluggedIn => "plugged in",
            State::Full => "full",
            State::Unknown => "charge",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub percent: f32,
    pub state: State,
    pub on_ac: Option<bool>,
    /// Power going into (charging) or out of (discharging) the battery, in watts; 0 when idle.
    pub watts: f32,
    /// Seconds until empty (discharging) or full (charging), when it can be worked out.
    pub secs: Option<u64>,
    pub remaining_wh: Option<f32>,
    pub full_wh: Option<f32>,
    pub design_wh: Option<f32>,
    /// Full-charge capacity as a percent of the design capacity (100 = like new).
    pub health_pct: Option<f32>,
    pub wear_pct: Option<f32>,
    pub cycles: Option<u32>,
    pub voltage_v: Option<f32>,
    pub chemistry: String,
    pub manufacturer: String,
    pub name: String,
    pub saver: bool,
    pub power_mode: PowerMode,
    pub critical: bool,
}

fn wh(mwh: Option<u64>) -> Option<f32> {
    mwh.filter(|v| *v > 0 && *v < 10_000_000).map(|v| v as f32 / 1000.0)
}

/// "LION" packed little-endian in a number, or the WMI chemistry number, as a readable name.
pub fn chemistry_name(code: Option<u64>, wmi: Option<u64>) -> String {
    if let Some(c) = code.and_then(|c| u32::try_from(c).ok()).filter(|c| *c != 0) {
        let b = c.to_le_bytes();
        let s: String = b.iter().take_while(|x| **x != 0).map(|x| *x as char).collect();
        if s.chars().all(|c| c.is_ascii_graphic()) && !s.is_empty() {
            return match s.to_ascii_uppercase().as_str() {
                "LION" | "LI-I" => "Lithium-ion",
                "LIP" | "LIPO" | "LIPOLY" => "Lithium polymer",
                "NIMH" => "Nickel metal hydride",
                "NICD" => "Nickel cadmium",
                "PBAC" => "Lead acid",
                "ZNAR" => "Zinc air",
                _ => return s,
            }
            .to_owned();
        }
    }
    match wmi {
        Some(3) => "Lead acid",
        Some(4) => "Nickel cadmium",
        Some(5) => "Nickel metal hydride",
        Some(6) => "Lithium-ion",
        Some(7) => "Zinc air",
        Some(8) => "Lithium polymer",
        _ => "",
    }
    .to_owned()
}

/// Health and wear from the two capacities. Health is capped at 100 (a new pack can read a
/// little above its label).
pub fn health_wear(full_wh: Option<f32>, design_wh: Option<f32>) -> Option<(f32, f32)> {
    let (f, d) = (full_wh?, design_wh?);
    if d <= 0.0 || f <= 0.0 {
        return None;
    }
    let h = (f / d * 100.0).clamp(0.0, 100.0);
    Some((h, 100.0 - h))
}

/// Builds the reading. `None` is "this PC has no battery".
pub fn reading(raw: &Raw) -> Option<Reading> {
    if raw.no_battery {
        return None;
    }
    let full_wh = wh(raw.full_mwh);
    let design_wh = wh(raw.design_mwh);
    let remaining_wh = raw.remaining_mwh.filter(|v| *v < 10_000_000).map(|v| v as f32 / 1000.0);
    let from_cap = match (remaining_wh, full_wh) {
        (Some(r), Some(f)) => Some((r / f * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };
    let sys = raw.sys_percent.filter(|p| *p <= 100).map(|p| p as f32);
    let percent = from_cap.or(sys)?;

    let charge_w = raw.charge_rate_mw.filter(|v| *v < 1_000_000).map_or(0.0, |v| v as f32 / 1000.0);
    let dis_w = raw.discharge_rate_mw.filter(|v| *v < 1_000_000).map_or(0.0, |v| v as f32 / 1000.0);
    let on_ac = raw.sys_ac;
    let (state, watts) = if raw.charging || (charge_w > 0.0 && on_ac == Some(true)) {
        (State::Charging, charge_w)
    } else if raw.discharging || dis_w > 0.0 || on_ac == Some(false) {
        (State::Discharging, dis_w)
    } else if on_ac == Some(true) {
        (if percent >= 99.0 { State::Full } else { State::PluggedIn }, 0.0)
    } else {
        (State::Unknown, 0.0)
    };

    let secs = match state {
        State::Discharging => {
            let by_rate = (watts >= 0.5).then(|| remaining_wh.map(|r| r / watts * 3600.0)).flatten();
            by_rate.filter(|s| *s <= MAX_SHOWN_SECS).map(|s| s as u64).or_else(|| raw.sys_secs_left.filter(|s| *s < UNKNOWN_U32 && *s > 0))
        }
        State::Charging => match (full_wh, remaining_wh) {
            (Some(f), Some(r)) if watts >= 0.5 && f > r => Some(((f - r) / watts * 3600.0).min(MAX_SHOWN_SECS) as u64),
            _ => None,
        },
        _ => None,
    };

    let (health, wear) = health_wear(full_wh, design_wh).map_or((None, None), |(h, w)| (Some(h), Some(w)));
    Some(Reading {
        percent,
        state,
        on_ac,
        watts,
        secs,
        remaining_wh,
        full_wh,
        design_wh,
        health_pct: health,
        wear_pct: wear,
        cycles: raw.cycles.and_then(|c| u32::try_from(c).ok()).filter(|c| *c < 100_000),
        voltage_v: raw.voltage_mv.filter(|v| (1_000..100_000).contains(v)).map(|v| v as f32 / 1000.0),
        chemistry: chemistry_name(raw.chemistry_code, raw.chemistry_wmi),
        manufacturer: raw.manufacturer.trim().chars().filter(|c| !c.is_control()).take(40).collect(),
        name: raw.name.trim().chars().filter(|c| !c.is_control()).take(40).collect(),
        saver: raw.saver,
        power_mode: raw.power_mode,
        critical: raw.critical,
    })
}

// ---------------------------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------------------------

/// "5 h 20 min", "42 min"
pub fn fmt_hm(secs: u64) -> String {
    let m = (secs + 30) / 60;
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

/// "6.5 h" for typical runtimes.
pub fn fmt_hours(h: f32) -> String {
    format!("{h:.1} h")
}

impl Reading {
    /// "5 h 20 min left" / "1 h 05 min to full" / "" when unknown.
    pub fn time_text(&self) -> String {
        match (self.state, self.secs) {
            (State::Discharging, Some(s)) => format!("{} left", fmt_hm(s)),
            (State::Charging, Some(s)) => format!("{} to full", fmt_hm(s)),
            (State::Discharging, None) => "time left not known yet".to_owned(),
            (State::Charging, None) => "time to full not known yet".to_owned(),
            _ => String::new(),
        }
    }

    /// "Discharging at 7.4 W" / "Charging at 28.0 W" / "Not charging or discharging".
    pub fn rate_text(&self) -> String {
        match self.state {
            State::Charging if self.watts > 0.0 => format!("Charging at {:.1} W", self.watts),
            State::Discharging if self.watts > 0.0 => format!("Using {:.1} W", self.watts),
            State::Charging => "Charging (rate not reported)".to_owned(),
            State::Discharging => "Rate not reported".to_owned(),
            _ => "No charge or discharge right now".to_owned(),
        }
    }

    pub fn discharging(&self) -> bool {
        self.state == State::Discharging
    }
}

/// How long a battery with this many cycles usually lasts: lithium-ion packs are commonly
/// designed to keep about 80% of their capacity after 500 full cycles, which is a drop of about
/// 0.04 points per cycle. This is a rule of thumb, not a guarantee.
pub fn expected_health(cycles: u32) -> f32 {
    (100.0 - 0.04 * cycles as f32).clamp(40.0, 100.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Good,
    Fair,
    Worn,
}

impl Verdict {
    pub fn of(health: f32) -> Verdict {
        if health >= 80.0 {
            Verdict::Good
        } else if health >= HEALTH_WARN_PCT {
            Verdict::Fair
        } else {
            Verdict::Worn
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Verdict::Good => "Good",
            Verdict::Fair => "Fair",
            Verdict::Worn => "Worn",
        }
    }
}

/// "Battery health 87% — normal for 300 cycles."
pub fn health_sentence(health: f32, cycles: Option<u32>) -> String {
    let h = health.round();
    match cycles {
        None => format!("Battery health {h:.0}% of its original capacity (cycle count not reported)."),
        Some(c) => {
            let exp = expected_health(c);
            let how = if health >= exp + 5.0 {
                "better than typical".to_owned()
            } else if health > exp - 5.0 {
                "normal".to_owned()
            } else {
                format!("lower than typical (about {exp:.0}% is usual)")
            };
            format!("Battery health {h:.0}% — {how} for {c} cycles.")
        }
    }
}

// ---------------------------------------------------------------------------------------------
// History: one minute of battery readings
// ---------------------------------------------------------------------------------------------

/// One 10-second reading, as folded into the usage history.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub percent: f32,
    pub on_ac: bool,
    pub charging: bool,
    pub discharging: bool,
    /// Power used while discharging, in watts (0 when not discharging or unknown).
    pub watts: f32,
}

impl Sample {
    pub fn of(r: &Reading) -> Sample {
        Sample {
            percent: r.percent,
            on_ac: r.on_ac == Some(true),
            charging: r.state == State::Charging,
            discharging: r.state == State::Discharging,
            watts: if r.state == State::Discharging { r.watts } else { 0.0 },
        }
    }
}

/// The battery part of one history minute. `n == 0`: no battery readings in that minute.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Agg {
    pub n: u16,
    /// Average charge, percent.
    pub pct: f32,
    pub ac_n: u16,
    pub dis_n: u16,
    /// Average power over the discharging readings, watts.
    pub dis_w: f32,
    pub chg_n: u16,
}

impl Agg {
    pub fn discharging(&self) -> bool {
        self.n > 0 && self.dis_n > 0 && u32::from(self.dis_n) * 2 >= u32::from(self.n)
    }

    pub fn on_ac(&self) -> bool {
        self.n > 0 && u32::from(self.ac_n) * 2 >= u32::from(self.n)
    }

    pub fn charging(&self) -> bool {
        self.chg_n > 0
    }
}

/// Running sums for the minute being collected.
#[derive(Clone, Copy, Debug, Default)]
pub struct Accum {
    n: u16,
    pct: f64,
    ac: u16,
    dis: u16,
    dis_w: f64,
    chg: u16,
}

impl Accum {
    pub fn add(&mut self, s: Sample) {
        if !s.percent.is_finite() {
            return;
        }
        self.n = self.n.saturating_add(1);
        self.pct += f64::from(s.percent.clamp(0.0, 100.0));
        self.ac += u16::from(s.on_ac);
        if s.discharging {
            self.dis = self.dis.saturating_add(1);
            self.dis_w += f64::from(if s.watts.is_finite() { s.watts.clamp(0.0, 500.0) } else { 0.0 });
        }
        self.chg += u16::from(s.charging);
    }

    pub fn done(&self) -> Agg {
        if self.n == 0 {
            return Agg::default();
        }
        Agg {
            n: self.n,
            pct: (self.pct / f64::from(self.n)) as f32,
            ac_n: self.ac,
            dis_n: self.dis,
            dis_w: if self.dis > 0 { (self.dis_w / f64::from(self.dis)) as f32 } else { 0.0 },
            chg_n: self.chg,
        }
    }
}

/// Extra CSV fields for a minute: empty when the minute has no battery data, so a PC without a
/// battery writes exactly the same file as before.
pub fn csv_tail(a: &Agg) -> String {
    if a.n == 0 {
        return String::new();
    }
    format!(
        ",{},{},{},{},{},{}",
        a.n,
        (f64::from(a.pct) * 10.0).round() as i64,
        a.ac_n,
        a.dis_n,
        (f64::from(a.dis_w) * 10.0).round() as i64,
        a.chg_n
    )
}

/// Reads the 6 extra fields. `None` when they do not make sense (the whole line is then refused).
pub fn from_csv_tail(v: &[i64]) -> Option<Agg> {
    let [n, pct, ac, dis, dw, chg] = <[i64; 6]>::try_from(v).ok()?;
    let cnt = |x: i64| (0..=600).contains(&x).then_some(x as u16);
    let (n, ac, dis, chg) = (cnt(n)?, cnt(ac)?, cnt(dis)?, cnt(chg)?);
    if n == 0 || ac > n || dis > n || chg > n || !(0..=1000).contains(&pct) || !(0..=5000).contains(&dw) {
        return None;
    }
    Some(Agg { n, pct: pct as f32 / 10.0, ac_n: ac, dis_n: dis, dis_w: dw as f32 / 10.0, chg_n: chg })
}

// ---------------------------------------------------------------------------------------------
// Statistics over a range of minutes
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Minutes that had a battery reading.
    pub covered: usize,
    pub on_battery_min: usize,
    pub on_ac_min: usize,
    /// Average power while on battery, watts.
    pub avg_drain_w: Option<f32>,
    /// Percent of a full charge lost per hour on battery.
    pub drain_pct_per_hour: Option<f32>,
    /// Hours a full charge lasts at that rate.
    pub typical_runtime_h: Option<f32>,
    pub charge_sessions: usize,
    pub min_pct: Option<f32>,
    pub max_pct: Option<f32>,
}

/// A range needs this many minutes on battery before drain figures are shown.
pub const MIN_DRAIN_MINUTES: usize = 10;

/// `mins` must be sorted oldest first. `full_wh` lets the runtime fall back to capacity ÷ power.
pub fn stats(mins: &[Minute], full_wh: Option<f32>) -> Stats {
    let mut s = Stats::default();
    let (mut w_sum, mut w_n) = (0.0f64, 0u64);
    let (mut drop, mut pair_min) = (0.0f64, 0usize);
    let mut prev: Option<&Minute> = None;
    for m in mins {
        let b = m.batt;
        if b.n == 0 {
            prev = None;
            continue;
        }
        s.covered += 1;
        s.min_pct = Some(s.min_pct.map_or(b.pct, |x| x.min(b.pct)));
        s.max_pct = Some(s.max_pct.map_or(b.pct, |x| x.max(b.pct)));
        if b.discharging() {
            s.on_battery_min += 1;
        }
        if b.on_ac() {
            s.on_ac_min += 1;
        }
        if b.dis_n > 0 && b.dis_w > 0.0 {
            w_sum += f64::from(b.dis_w) * f64::from(b.dis_n);
            w_n += u64::from(b.dis_n);
        }
        let prev_chg = prev.is_some_and(|p| m.t - p.t == 60 && p.batt.charging());
        if b.charging() && !prev_chg {
            s.charge_sessions += 1;
        }
        if let Some(p) = prev {
            if m.t - p.t == 60 && p.batt.discharging() && b.discharging() {
                drop += f64::from((p.batt.pct - b.pct).max(0.0));
                pair_min += 1;
            }
        }
        prev = Some(m);
    }
    if w_n > 0 && s.on_battery_min >= MIN_DRAIN_MINUTES {
        s.avg_drain_w = Some((w_sum / w_n as f64) as f32);
    }
    if pair_min >= MIN_DRAIN_MINUTES {
        let pph = (drop / (pair_min as f64 / 60.0)) as f32;
        if pph >= 0.5 {
            s.drain_pct_per_hour = Some(pph);
            s.typical_runtime_h = Some(100.0 / pph);
        }
    }
    if s.typical_runtime_h.is_none() {
        if let (Some(w), Some(f)) = (s.avg_drain_w.filter(|w| *w >= 0.5), full_wh) {
            s.typical_runtime_h = Some(f / w);
            s.drain_pct_per_hour = Some(w / f * 100.0);
        }
    }
    s
}

/// Average discharge power over the last 10 minutes, when at least 5 of them were on battery.
pub fn recent_drain_w(mins: &[Minute], now: i64) -> Option<f32> {
    let (mut sum, mut n, mut cnt) = (0.0f64, 0u64, 0usize);
    for m in mins.iter().filter(|m| now - m.t <= 600 && m.batt.dis_n > 0 && m.batt.dis_w > 0.0) {
        sum += f64::from(m.batt.dis_w) * f64::from(m.batt.dis_n);
        n += u64::from(m.batt.dis_n);
        cnt += 1;
    }
    (cnt >= 5 && n > 0).then_some((sum / n as f64) as f32)
}

/// A point of the chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub t: i64,
    pub pct: f32,
    pub on_ac: bool,
}

/// Average charge per bucket between `from` and `to`; buckets without readings are left out.
pub fn series(mins: &[Minute], from: i64, to: i64, bucket: i64) -> Vec<Point> {
    if bucket <= 0 || to <= from {
        return Vec::new();
    }
    let count = ((to - from) / bucket + 1) as usize;
    let mut acc: Vec<(f64, u64, u64)> = vec![(0.0, 0, 0); count];
    for m in mins.iter().filter(|m| m.batt.n > 0 && m.t >= from && m.t < to) {
        let i = ((m.t - from) / bucket) as usize;
        if let Some(a) = acc.get_mut(i) {
            a.0 += f64::from(m.batt.pct) * f64::from(m.batt.n);
            a.1 += u64::from(m.batt.n);
            a.2 += u64::from(m.batt.ac_n);
        }
    }
    acc.iter()
        .enumerate()
        .filter(|(_, a)| a.1 > 0)
        .map(|(i, a)| Point { t: from + i as i64 * bucket + bucket / 2, pct: (a.0 / a.1 as f64) as f32, on_ac: a.2 * 2 >= a.1 })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Insights
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Good,
    Warn,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Insight {
    pub level: Level,
    pub text: String,
}

fn ins(level: Level, text: impl Into<String>) -> Insight {
    Insight { level, text: text.into() }
}

/// Plain-language findings. `top_cpu` is (program, CPU %) for the busiest programs right now.
pub fn insights(r: &Reading, st: &Stats, top_cpu: &[(String, f32)]) -> Vec<Insight> {
    let mut v = Vec::new();
    if let Some(h) = r.health_pct {
        let lvl = match Verdict::of(h) {
            Verdict::Good => Level::Good,
            Verdict::Fair => Level::Info,
            Verdict::Worn => Level::Warn,
        };
        let mut t = health_sentence(h, r.cycles);
        if h < HEALTH_WARN_PCT {
            t.push_str(" Runtime is clearly shorter than when new; a battery replacement is worth considering.");
        }
        v.push(ins(lvl, t));
    }
    if let Some(c) = r.cycles.filter(|c| *c >= 1000) {
        v.push(ins(Level::Warn, format!("{c} charge cycles is beyond the roughly 1,000 most laptop batteries are designed for.")));
    }
    if r.state == State::PluggedIn && (60.0..=92.0).contains(&r.percent) {
        v.push(ins(
            Level::Info,
            format!(
                "Plugged in but not charging at {:.0}%. Many laptops can hold the battery near 80% to make it last longer (a battery limit or smart charging); if you did not choose that, check the charger and cable.",
                r.percent
            ),
        ));
    }
    if r.discharging() && r.percent <= LOW_PCT {
        v.push(ins(Level::Warn, format!("Battery is at {:.0}%. Plug in soon.", r.percent)));
    }
    if r.saver && r.discharging() {
        v.push(ins(Level::Info, "Battery saver is on, so Windows limits background work and dims the screen to make the charge last."));
    }
    if r.discharging() && r.power_mode == PowerMode::BestPerformance {
        v.push(ins(
            Level::Info,
            "Power mode is Best performance, which uses more power on battery. Balanced or Best power efficiency lasts longer.",
        ));
    }
    if let (Some(w), Some(rt)) = (st.avg_drain_w, st.typical_runtime_h) {
        let pph = st.drain_pct_per_hour.map_or(String::new(), |p| format!(" (about {p:.0}% an hour)"));
        let mut t = format!(
            "On battery this PC has used about {w:.1} W on average{pph}, so a full charge lasts roughly {} (estimate from {} min on battery in this range).",
            fmt_hours(rt),
            st.on_battery_min
        );
        if r.discharging() && r.watts > 0.0 {
            t.push_str(&format!(" Right now it uses {:.1} W.", r.watts));
        }
        v.push(ins(Level::Info, t));
    } else if r.discharging() && r.watts > 0.0 {
        let pph = r.full_wh.filter(|f| *f > 0.0).map(|f| r.watts / f * 100.0);
        v.push(ins(
            Level::Info,
            match pph {
                Some(p) => format!("Right now it uses {:.1} W, about {p:.0}% of a full charge an hour. Typical figures appear after about {MIN_DRAIN_MINUTES} minutes on battery.", r.watts),
                None => format!("Right now it uses {:.1} W.", r.watts),
            },
        ));
    }
    if st.charge_sessions > 0 {
        v.push(ins(
            Level::Info,
            format!("{} charging session{} in this range.", st.charge_sessions, if st.charge_sessions == 1 { "" } else { "s" }),
        ));
    }
    if r.discharging() && !top_cpu.is_empty() {
        let list: Vec<String> = top_cpu.iter().take(3).map(|(n, c)| format!("{n} {c:.0}%")).collect();
        v.push(ins(
            Level::Info,
            format!(
                "Programs using the most CPU right now: {}. Estimate only: Windows gives no per-program power reading, so CPU use is the best clue to what drains the battery.",
                list.join(", ")
            ),
        ));
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Self-healing (notify only)
// ---------------------------------------------------------------------------------------------

/// What the self-healing checks need to know about the battery.
#[derive(Clone, Debug, PartialEq)]
pub struct Obs {
    pub percent: f32,
    pub discharging: bool,
    pub health_pct: Option<f32>,
    pub cycles: Option<u32>,
    /// Average power over the last 10 minutes on battery, watts.
    pub recent_w: Option<f32>,
    /// Typical power on battery over the history, watts.
    pub typical_w: Option<f32>,
    /// The program using the most CPU right now (a rough clue, not a power reading).
    pub top_cpu: Option<(String, f32)>,
}

/// Power well above this is "abnormal" even without history.
pub const DRAIN_FLOOR_W: f32 = 15.0;

/// True when the last minutes used at least `DRAIN_FLOOR_W` and at least twice the usual power.
pub fn abnormal_drain(recent_w: Option<f32>, typical_w: Option<f32>) -> bool {
    match (recent_w, typical_w) {
        (Some(r), Some(t)) => r >= DRAIN_FLOOR_W && r >= 2.0 * t,
        (Some(r), None) => r >= DRAIN_FLOOR_W * 2.0,
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Settings page actions
// ---------------------------------------------------------------------------------------------

/// The only two pages this app opens for the battery, both Windows' own Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsPage {
    BatterySaver,
    PowerMode,
}

impl SettingsPage {
    pub fn uri(self) -> &'static str {
        match self {
            SettingsPage::BatterySaver => "ms-settings:batterysaver",
            SettingsPage::PowerMode => "ms-settings:powersleep",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::BatterySaver => "Battery saver settings",
            SettingsPage::PowerMode => "Power mode settings",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Demo data (Linux preview and screenshots)
// ---------------------------------------------------------------------------------------------

/// Values of a Surface Laptop Studio's battery, in several situations.
#[cfg(any(not(windows), test))]
pub fn demo_raw(kind: &str) -> Raw {
    let mut r = Raw {
        design_mwh: Some(56_310),
        full_mwh: Some(40_170),
        cycles: Some(663),
        chemistry_code: Some(0x4E4F_494C),
        manufacturer: "SMP".to_owned(),
        name: "SurfaceBattery".to_owned(),
        voltage_mv: Some(12_236),
        sys_ac: Some(false),
        power_mode: PowerMode::Balanced,
        ..Raw::default()
    };
    match kind {
        "none" => r.no_battery = true,
        "ac" => {
            r.remaining_mwh = Some(31_540);
            r.sys_ac = Some(true);
        }
        "charging" => {
            r.remaining_mwh = Some(21_300);
            r.sys_ac = Some(true);
            r.charging = true;
            r.charge_rate_mw = Some(31_400);
            r.voltage_mv = Some(12_850);
        }
        _ => {
            r.remaining_mwh = Some(24_900);
            r.discharging = true;
            r.discharge_rate_mw = Some(7_400);
            r.saver = false;
        }
    }
    r
}

/// A believable week of battery minutes: discharge for ~3.5 h, charge, then sit near 80%.
pub fn demo_agg(t: i64) -> Agg {
    let cyc = (t / 60).rem_euclid(420);
    let wob = ((t / 60) as f32 * 0.7).sin();
    let (pct, ac, dis, chg, w) = match cyc {
        0..=209 => (95.0 - cyc as f32 * 0.25, false, true, false, 6.0 + wob * 1.5 + if cyc % 50 < 8 { 9.0 } else { 0.0 }),
        210..=299 => ((42.0 + (cyc - 210) as f32 * 0.6).min(80.0), true, false, true, 0.0),
        _ => (80.0 + wob * 0.3, true, false, false, 0.0),
    };
    Agg {
        n: 6,
        pct: pct.clamp(0.0, 100.0),
        ac_n: if ac { 6 } else { 0 },
        dis_n: if dis { 6 } else { 0 },
        dis_w: w.max(0.0),
        chg_n: if chg { 6 } else { 0 },
    }
}

#[cfg(test)]
mod tests;
