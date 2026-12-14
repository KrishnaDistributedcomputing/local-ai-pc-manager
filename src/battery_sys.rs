//! Reads the battery (v0.9.8) on its own thread, so a slow WMI call can never freeze the window.
//!
//! Windows: one cheap `GetSystemPowerStatus` call per reading, plus one WMI query on
//! `ROOT\WMI` (`BatteryStatus`: charge, voltage, charge/discharge rate). Capacity, cycle count,
//! chemistry and maker (`BatteryStaticData`, `BatteryFullChargedCapacity`, `BatteryCycleCount`)
//! change slowly and are read every 30 minutes. Power mode is two registry values. Everything is
//! read-only; a PC without a battery is detected from `GetSystemPowerStatus` alone and never
//! touches WMI. Serial numbers are not read.
//!
//! The Linux preview returns demo values (`TOOLBOX_DEMO`; `TOOLBOX_BATTERY=none|ac|charging`).

// Unsafe is needed here: GetSystemPowerStatus has no safe wrapper. The block has a SAFETY comment.
#![allow(unsafe_code)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::battery::{self, Raw, Reading};

/// Reading period while nobody is looking (the usage history wants one every 10 s).
const SLOW: Duration = Duration::from_secs(10);
/// Reading period while the Battery page or the Dashboard tile is in front.
const FAST: Duration = Duration::from_secs(3);
/// A PC without a battery is looked at again this rarely.
const NO_BATTERY_RECHECK: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The first look has finished.
    pub checked: bool,
    /// None: no battery in this PC (or not looked at yet; see `checked`).
    pub reading: Option<Reading>,
    pub updated: Option<Instant>,
    /// Plain-language note when part of the data could not be read.
    pub note: Option<String>,
}

impl Snapshot {
    /// The reading, only when it is recent enough to put in the history.
    pub fn fresh(&self) -> Option<&Reading> {
        self.reading.as_ref().filter(|_| self.updated.is_some_and(|t| t.elapsed() < Duration::from_secs(40)))
    }
}

pub struct Battery {
    shared: Mutex<Snapshot>,
    epoch: Instant,
    want_until_ms: AtomicU64,
}

impl Battery {
    pub fn spawn(ctx: eframe::egui::Context) -> Arc<Battery> {
        let b = Arc::new(Battery { shared: Mutex::new(Snapshot::default()), epoch: Instant::now(), want_until_ms: AtomicU64::new(0) });
        let t = Arc::clone(&b);
        let _ = std::thread::Builder::new().name("battery".to_owned()).spawn(move || worker(&t, &ctx));
        b
    }

    /// "Someone is looking": read every few seconds for `d` from now.
    pub fn want(&self, d: Duration) {
        let until = (self.epoch.elapsed() + d).as_millis() as u64;
        self.want_until_ms.fetch_max(until, Ordering::Relaxed);
    }

    fn wanted(&self) -> bool {
        (self.epoch.elapsed().as_millis() as u64) < self.want_until_ms.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.shared.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// One reading on the calling thread (the MCP server).
pub fn read_blocking() -> (Option<Reading>, Option<String>) {
    let (raw, note) = imp::Reader::new().read();
    (battery::reading(&raw), note)
}

fn worker(b: &Battery, ctx: &eframe::egui::Context) {
    let mut reader = imp::Reader::new();
    let mut last: Option<Instant> = None;
    let mut none_since: Option<Instant> = None;
    loop {
        let gap = if none_since.is_some() {
            NO_BATTERY_RECHECK
        } else if b.wanted() {
            FAST
        } else {
            SLOW
        };
        if last.is_none_or(|t| t.elapsed() >= gap) {
            last = Some(Instant::now());
            let (raw, note) = reader.read();
            let reading = battery::reading(&raw);
            none_since = if reading.is_none() { Some(none_since.unwrap_or_else(Instant::now)) } else { None };
            if let Ok(mut g) = b.shared.lock() {
                let changed = g.reading != reading || !g.checked;
                *g = Snapshot { checked: true, reading, updated: Some(Instant::now()), note };
                if changed && b.wanted() {
                    ctx.request_repaint();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

// ---------------------------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;

    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use wmi::{Variant, WMIConnection};

    use super::{battery, Duration, Instant, Raw};
    use crate::winreg::{self, Root};

    type Row = HashMap<String, Variant>;

    const FIXED_EVERY: Duration = Duration::from_secs(30 * 60);
    const POWER_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";

    /// Values that change slowly, read every 30 minutes.
    #[derive(Default, Clone)]
    struct Fixed {
        design_mwh: Option<u64>,
        full_mwh: Option<u64>,
        cycles: Option<u64>,
        chemistry_code: Option<u64>,
        manufacturer: String,
        name: String,
    }

    #[derive(Default)]
    pub struct Reader {
        con: Option<WMIConnection>,
        fixed: Fixed,
        fixed_at: Option<Instant>,
    }

    fn num(r: &Row, k: &str) -> Option<u64> {
        match r.get(k)? {
            Variant::String(s) => s.trim().parse().ok(),
            Variant::UI1(v) => Some(u64::from(*v)),
            Variant::UI2(v) => Some(u64::from(*v)),
            Variant::UI4(v) => Some(u64::from(*v)),
            Variant::UI8(v) => Some(*v),
            Variant::I2(v) => u64::try_from(*v).ok(),
            Variant::I4(v) => u64::try_from(*v).ok(),
            Variant::I8(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    fn flag(r: &Row, k: &str) -> bool {
        matches!(r.get(k), Some(Variant::Bool(true)))
    }

    fn text(r: &Row, k: &str) -> String {
        match r.get(k) {
            Some(Variant::String(s)) => crate::safety::clip_text(s.trim(), 60),
            _ => String::new(),
        }
    }

    fn query(con: &WMIConnection, q: &str) -> Result<Vec<Row>, String> {
        con.raw_query::<Row>(q).map_err(|e| e.to_string())
    }

    /// Sums a property over all batteries (some laptops have two).
    fn sum(rows: &[Row], k: &str) -> Option<u64> {
        let v: Vec<u64> = rows.iter().filter_map(|r| num(r, k)).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    }

    impl Reader {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn read(&mut self) -> (Raw, Option<String>) {
            let mut raw = Raw::default();
            let mut st = SYSTEM_POWER_STATUS::default();
            // SAFETY: `st` is a valid, writable SYSTEM_POWER_STATUS.
            let ok = unsafe { GetSystemPowerStatus(&mut st).is_ok() };
            if ok {
                // 128: no system battery. 255: Windows cannot tell.
                raw.no_battery = st.BatteryFlag == 128;
                raw.sys_ac = match st.ACLineStatus {
                    1 => Some(true),
                    0 => Some(false),
                    _ => None,
                };
                raw.sys_percent = (st.BatteryLifePercent <= 100).then_some(u64::from(st.BatteryLifePercent));
                raw.saver = st.SystemStatusFlag == 1;
                raw.sys_secs_left = (st.BatteryLifeTime != u32::MAX).then_some(u64::from(st.BatteryLifeTime));
            }
            if raw.no_battery {
                return (raw, None);
            }
            raw.power_mode = battery::power_mode_from(
                winreg::read_string(Root::Hklm, POWER_KEY, "ActiveOverlayAcPowerScheme")
                    .filter(|_| raw.sys_ac == Some(true))
                    .or_else(|| {
                        winreg::read_string(Root::Hklm, POWER_KEY, "ActiveOverlayDcPowerScheme").filter(|_| raw.sys_ac != Some(true))
                    })
                    .as_deref(),
                winreg::read_string(Root::Hklm, POWER_KEY, "ActivePowerScheme").as_deref(),
            );
            let note = self.read_wmi(&mut raw).err();
            raw.design_mwh = self.fixed.design_mwh;
            raw.full_mwh = self.fixed.full_mwh;
            raw.cycles = self.fixed.cycles;
            raw.chemistry_code = self.fixed.chemistry_code;
            raw.manufacturer = self.fixed.manufacturer.clone();
            raw.name = self.fixed.name.clone();
            (raw, note.map(|e| format!("Some battery details could not be read: {}", crate::safety::clip_text(&e, 120))))
        }

        fn read_wmi(&mut self, raw: &mut Raw) -> Result<(), String> {
            if self.con.is_none() {
                self.con = Some(WMIConnection::with_namespace_path(r"ROOT\WMI").map_err(|e| e.to_string())?);
            }
            let Some(con) = self.con.as_ref() else { return Ok(()) };
            let rows = match query(
                con,
                "SELECT RemainingCapacity, Voltage, ChargeRate, DischargeRate, Charging, Discharging, PowerOnline, Critical FROM BatteryStatus",
            ) {
                Ok(r) => r,
                Err(e) => {
                    self.con = None; // reconnect next time
                    return Err(e);
                }
            };
            raw.remaining_mwh = sum(&rows, "RemainingCapacity");
            raw.voltage_mv = rows.iter().filter_map(|r| num(r, "Voltage")).max();
            raw.charge_rate_mw = sum(&rows, "ChargeRate");
            raw.discharge_rate_mw = sum(&rows, "DischargeRate");
            raw.charging = rows.iter().any(|r| flag(r, "Charging"));
            raw.discharging = rows.iter().any(|r| flag(r, "Discharging"));
            raw.critical = rows.iter().any(|r| flag(r, "Critical"));

            if self.fixed_at.is_none_or(|t| t.elapsed() >= FIXED_EVERY) {
                self.fixed_at = Some(Instant::now());
                let mut f = Fixed::default();
                let mut err = None;
                // explicit property names: `SELECT *` on BatteryStaticData fails on some PCs (a bad manufacture date)
                match query(con, "SELECT DesignedCapacity, ManufactureName, DeviceName, Chemistry FROM BatteryStaticData") {
                    Ok(r) => {
                        f.design_mwh = sum(&r, "DesignedCapacity");
                        f.chemistry_code = r.first().and_then(|x| num(x, "Chemistry"));
                        f.manufacturer = r.first().map(|x| text(x, "ManufactureName")).unwrap_or_default();
                        f.name = r.first().map(|x| text(x, "DeviceName")).unwrap_or_default();
                    }
                    Err(e) => err = Some(e),
                }
                match query(con, "SELECT FullChargedCapacity FROM BatteryFullChargedCapacity") {
                    Ok(r) => f.full_mwh = sum(&r, "FullChargedCapacity"),
                    Err(e) => err = Some(e),
                }
                if let Ok(r) = query(con, "SELECT CycleCount FROM BatteryCycleCount") {
                    f.cycles = r.iter().filter_map(|x| num(x, "CycleCount")).max();
                }
                self.fixed = f;
                if let Some(e) = err {
                    return Err(e);
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Linux preview
// ---------------------------------------------------------------------------------------------

#[cfg(not(windows))]
mod imp {
    use super::{battery, Raw};

    #[derive(Default)]
    pub struct Reader;

    impl Reader {
        pub fn new() -> Self {
            Reader
        }

        pub fn read(&mut self) -> (Raw, Option<String>) {
            if !crate::llm::demo_mode() {
                return (Raw { no_battery: true, ..Raw::default() }, None);
            }
            let kind = std::env::var("TOOLBOX_BATTERY").unwrap_or_default();
            let mut raw = battery::demo_raw(kind.trim());
            raw.sys_percent = raw.remaining_mwh.zip(raw.full_mwh).map(|(r, f)| r * 100 / f.max(1));
            (raw, None)
        }
    }
}
