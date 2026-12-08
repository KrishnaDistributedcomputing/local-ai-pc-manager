//! Windows implementations for the IT-management pages. Everything here runs on worker threads.
//!
//! Sources: WMI (via the `wmi` crate) for hardware, hotfixes and services; the registry for
//! installed programs and OS version; the Service Control Manager API for service actions;
//! `wevtutil.exe` and `schtasks.exe` (absolute System32 paths, argument arrays, no console window)
//! for event logs and scheduled tasks.

// Unsafe is needed here: Win32 Service Control Manager and COM calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus, StartServiceW,
    ENUM_SERVICE_TYPE, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONTROL_STOP,
    SERVICE_DEMAND_START, SERVICE_DISABLED, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP, SERVICE_STOPPED,
};
use wmi::{Variant, WMIConnection};

use crate::cmd::{run_hidden, system_exe, wide};
use crate::manage::*;
use crate::safety::{self, clip_text, UninstallPlan};
use crate::winreg::{self, Root};

type Row = HashMap<String, Variant>;

fn query(con: &WMIConnection, q: &str) -> Result<Vec<Row>, String> {
    con.raw_query::<Row>(q).map_err(|e| e.to_string())
}

fn vs(r: &Row, k: &str) -> String {
    match r.get(k) {
        Some(Variant::String(s)) => clip_text(s.trim(), 1000),
        Some(Variant::I1(v)) => v.to_string(),
        Some(Variant::I2(v)) => v.to_string(),
        Some(Variant::I4(v)) => v.to_string(),
        Some(Variant::I8(v)) => v.to_string(),
        Some(Variant::UI1(v)) => v.to_string(),
        Some(Variant::UI2(v)) => v.to_string(),
        Some(Variant::UI4(v)) => v.to_string(),
        Some(Variant::UI8(v)) => v.to_string(),
        Some(Variant::R4(v)) => v.to_string(),
        Some(Variant::R8(v)) => v.to_string(),
        Some(Variant::Bool(v)) => v.to_string(),
        _ => String::new(),
    }
}

/// WMI returns uint64 properties as strings, so numbers are parsed from either form.
fn vu(r: &Row, k: &str) -> Option<u64> {
    match r.get(k) {
        Some(Variant::String(s)) => s.trim().parse().ok(),
        Some(Variant::UI1(v)) => Some(u64::from(*v)),
        Some(Variant::UI2(v)) => Some(u64::from(*v)),
        Some(Variant::UI4(v)) => Some(u64::from(*v)),
        Some(Variant::UI8(v)) => Some(*v),
        Some(Variant::I2(v)) => u64::try_from(*v).ok(),
        Some(Variant::I4(v)) => u64::try_from(*v).ok(),
        Some(Variant::I8(v)) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn vb(r: &Row, k: &str) -> bool {
    matches!(r.get(k), Some(Variant::Bool(true)))
}

fn varr(r: &Row, k: &str) -> Vec<String> {
    match r.get(k) {
        Some(Variant::Array(a)) => a
            .iter()
            .filter_map(|v| match v {
                Variant::String(s) if !s.trim().is_empty() => Some(clip_text(s.trim(), 200)),
                _ => None,
            })
            .take(64)
            .collect(),
        Some(Variant::String(s)) if !s.is_empty() => vec![clip_text(s, 200)],
        _ => Vec::new(),
    }
}

/// CIM datetime `20261201134502.000000-300` -> `2026-12-01 13:45` (already local time).
fn cim_datetime(s: &str, with_time: bool) -> String {
    let b = s.as_bytes();
    if b.len() < 12 || !b[..12].iter().all(u8::is_ascii_digit) {
        return s.to_owned();
    }
    if with_time {
        format!("{}-{}-{} {}:{}", &s[0..4], &s[4..6], &s[6..8], &s[8..10], &s[10..12])
    } else {
        format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8])
    }
}

fn push(v: &mut Vec<(String, String)>, k: &str, val: impl Into<String>) {
    let val = val.into();
    if !val.trim().is_empty() {
        v.push((k.to_owned(), val));
    }
}

// ---------------------------------------------------------------------------------------------
// Inventory
// ---------------------------------------------------------------------------------------------

pub fn load_inventory() -> Result<Inventory, String> {
    let mut inv = Inventory::default();
    let con = match WMIConnection::new() {
        Ok(c) => Some(c),
        Err(e) => {
            inv.notes.push(format!("WMI is unavailable ({e}); showing the basics from the registry and system APIs."));
            None
        }
    };
    let q = |sql: &str| con.as_ref().map_or_else(|| Err("WMI unavailable".to_owned()), |c| query(c, sql));
    let mut notes = Vec::new();
    let mut note = |what: &str, r: &Result<Vec<Row>, String>| {
        if let Err(e) = r {
            if con.is_some() {
                notes.push(format!("{what}: {e}"));
            }
        }
    };

    // System
    let cs =
        q("SELECT Name, Domain, Workgroup, PartOfDomain, Manufacturer, Model, SystemType, TotalPhysicalMemory FROM Win32_ComputerSystem");
    note("Computer system", &cs);
    let bios = q("SELECT Manufacturer, SMBIOSBIOSVersion, ReleaseDate, SerialNumber FROM Win32_BIOS");
    note("BIOS", &bios);
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    match cs.as_ref().ok().and_then(|v| v.first()) {
        Some(r) => {
            push(&mut inv.system, "Computer name", vs(r, "Name"));
            if vb(r, "PartOfDomain") {
                push(&mut inv.system, "Domain", vs(r, "Domain"));
            } else {
                push(&mut inv.system, "Workgroup", vs(r, "Workgroup"));
            }
            push(&mut inv.system, "Manufacturer", vs(r, "Manufacturer"));
            push(&mut inv.system, "Model", vs(r, "Model"));
            push(&mut inv.system, "System type", vs(r, "SystemType"));
            inv.mem_total = vu(r, "TotalPhysicalMemory").unwrap_or(0);
        }
        None => push(&mut inv.system, "Computer name", host),
    }
    if let Some(r) = bios.as_ref().ok().and_then(|v| v.first()) {
        push(&mut inv.system, "Serial number", vs(r, "SerialNumber"));
        push(&mut inv.firmware, "BIOS vendor", vs(r, "Manufacturer"));
        push(&mut inv.firmware, "BIOS version", vs(r, "SMBIOSBIOSVersion"));
        push(&mut inv.firmware, "BIOS date", cim_datetime(&vs(r, "ReleaseDate"), false));
    }
    let board = q("SELECT Manufacturer, Product, SerialNumber FROM Win32_BaseBoard");
    note("Motherboard", &board);
    if let Some(r) = board.as_ref().ok().and_then(|v| v.first()) {
        push(&mut inv.firmware, "Motherboard", format!("{} {}", vs(r, "Manufacturer"), vs(r, "Product")).trim().to_owned());
        push(&mut inv.firmware, "Board serial", vs(r, "SerialNumber"));
    }
    let secure_boot = winreg::read_dword(Root::Hklm, r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled");
    push(
        &mut inv.firmware,
        "Secure Boot",
        match secure_boot {
            Some(1) => "On",
            Some(_) => "Off",
            None => "Not supported / legacy BIOS",
        },
    );

    // Operating system: registry first (always readable), WMI for caption and boot time.
    let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = winreg::read_string(Root::Hklm, nt, "CurrentBuild").unwrap_or_default();
    let ubr = winreg::read_dword(Root::Hklm, nt, "UBR");
    let os = q("SELECT Caption, OSArchitecture, LastBootUpTime, InstallDate FROM Win32_OperatingSystem");
    note("Operating system", &os);
    let os_row = os.as_ref().ok().and_then(|v| v.first());
    let mut product = os_row
        .map(|r| vs(r, "Caption"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| winreg::read_string(Root::Hklm, nt, "ProductName").unwrap_or_else(|| "Windows".to_owned()));
    // ProductName still says "Windows 10" on Windows 11.
    if build.parse::<u32>().unwrap_or(0) >= 22_000 {
        product = product.replace("Windows 10", "Windows 11");
    }
    push(&mut inv.os, "Edition", product);
    push(&mut inv.os, "Version", winreg::read_string(Root::Hklm, nt, "DisplayVersion").unwrap_or_default());
    push(
        &mut inv.os,
        "Build",
        match ubr {
            Some(u) => format!("{build}.{u}"),
            None => build.clone(),
        },
    );
    if let Some(r) = os_row {
        push(&mut inv.os, "Architecture", vs(r, "OSArchitecture"));
        push(&mut inv.os, "Installed", cim_datetime(&vs(r, "InstallDate"), false));
        push(&mut inv.os, "Last boot", cim_datetime(&vs(r, "LastBootUpTime"), true));
    }

    // CPU
    let cpu = q("SELECT Name, NumberOfCores, NumberOfLogicalProcessors, MaxClockSpeed, L2CacheSize, L3CacheSize, SocketDesignation FROM Win32_Processor");
    note("Processor", &cpu);
    match cpu.as_ref().ok().filter(|v| !v.is_empty()) {
        Some(rows) => {
            let r = &rows[0];
            push(&mut inv.cpu, "Model", vs(r, "Name"));
            let cores: u64 = rows.iter().filter_map(|r| vu(r, "NumberOfCores")).sum();
            let threads: u64 = rows.iter().filter_map(|r| vu(r, "NumberOfLogicalProcessors")).sum();
            push(&mut inv.cpu, "Cores / threads", format!("{cores} / {threads}"));
            if let Some(mhz) = vu(r, "MaxClockSpeed") {
                push(&mut inv.cpu, "Base clock", format!("{:.2} GHz", mhz as f64 / 1000.0));
            }
            if let Some(l3) = vu(r, "L3CacheSize").filter(|v| *v > 0) {
                push(&mut inv.cpu, "L3 cache", format!("{} MB", l3 / 1024));
            }
            if rows.len() > 1 {
                push(&mut inv.cpu, "Sockets", rows.len().to_string());
            }
        }
        None => {
            if let Ok(mut sys) = sysinfo::System::new() {
                sys.refresh_cpu_all();
                if let Some(c) = sys.cpus().first() {
                    push(&mut inv.cpu, "Model", c.brand().trim());
                }
                push(&mut inv.cpu, "Logical processors", sys.cpus().len().to_string());
            }
        }
    }

    // Memory
    let mem =
        q("SELECT DeviceLocator, BankLabel, Capacity, Speed, ConfiguredClockSpeed, Manufacturer, PartNumber FROM Win32_PhysicalMemory");
    note("Memory modules", &mem);
    if let Ok(rows) = &mem {
        inv.memory = rows
            .iter()
            .map(|r| MemModule {
                slot: [vs(r, "DeviceLocator"), vs(r, "BankLabel")].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "Slot".to_owned()),
                capacity: vu(r, "Capacity").unwrap_or(0),
                speed_mhz: vu(r, "ConfiguredClockSpeed").filter(|v| *v > 0).or_else(|| vu(r, "Speed")).map(|v| v as u32),
                manufacturer: vs(r, "Manufacturer"),
                part: vs(r, "PartNumber"),
            })
            .collect();
    }
    if let Ok(arr) = q("SELECT MemoryDevices FROM Win32_PhysicalMemoryArray") {
        let slots: u64 = arr.iter().filter_map(|r| vu(r, "MemoryDevices")).sum();
        inv.mem_slots = (slots > 0).then_some(slots as u32);
    }
    if inv.mem_total == 0 {
        if let Ok(mut sys) = sysinfo::System::new() {
            sys.refresh_memory();
            inv.mem_total = sys.total_memory();
        }
    }

    // Disks: Storage-management health when available (Windows 8+), else Win32_DiskDrive.
    let storage = WMIConnection::with_namespace_path(r"ROOT\Microsoft\Windows\Storage")
        .map_err(|e| e.to_string())
        .and_then(|c| query(&c, "SELECT FriendlyName, MediaType, BusType, HealthStatus, Size FROM MSFT_PhysicalDisk"));
    match storage {
        Ok(rows) if !rows.is_empty() => {
            inv.disks = rows
                .iter()
                .map(|r| DiskInfo {
                    model: vs(r, "FriendlyName"),
                    size: vu(r, "Size").unwrap_or(0),
                    media: match vu(r, "MediaType") {
                        Some(3) => "HDD",
                        Some(4) => "SSD",
                        Some(5) => "SCM",
                        _ => "Unknown",
                    }
                    .to_owned(),
                    bus: match vu(r, "BusType") {
                        Some(1) => "SCSI",
                        Some(3) => "ATA",
                        Some(7) => "USB",
                        Some(8) => "RAID",
                        Some(10) => "SAS",
                        Some(11) => "SATA",
                        Some(12) => "SD",
                        Some(17) => "NVMe",
                        Some(15) => "Virtual",
                        _ => "Other",
                    }
                    .to_owned(),
                    health: match vu(r, "HealthStatus") {
                        Some(0) => "Healthy",
                        Some(1) => "Warning",
                        Some(2) => "Unhealthy",
                        _ => "Unknown",
                    }
                    .to_owned(),
                })
                .collect();
        }
        _ => {
            let dd = q("SELECT Model, Size, InterfaceType, MediaType, Status FROM Win32_DiskDrive");
            note("Disks", &dd);
            if let Ok(rows) = dd {
                inv.disks = rows
                    .iter()
                    .map(|r| {
                        let status = vs(r, "Status");
                        DiskInfo {
                            model: vs(r, "Model"),
                            size: vu(r, "Size").unwrap_or(0),
                            media: "Unknown".to_owned(),
                            bus: vs(r, "InterfaceType"),
                            // "Pred Fail" is the drive's own SMART failure prediction.
                            health: match status.as_str() {
                                "OK" => "Healthy",
                                "Pred Fail" => "Unhealthy",
                                "" => "Unknown",
                                _ => "Warning",
                            }
                            .to_owned(),
                        }
                    })
                    .collect();
            }
        }
    }

    // GPU
    let gpu =
        q("SELECT Name, AdapterRAM, DriverVersion, CurrentHorizontalResolution, CurrentVerticalResolution FROM Win32_VideoController");
    note("Graphics", &gpu);
    if let Ok(rows) = gpu {
        inv.gpus = rows
            .iter()
            .map(|r| Gpu {
                name: vs(r, "Name"),
                // AdapterRAM is a 32-bit field: 4 GB and larger cards report a wrong value.
                vram: vu(r, "AdapterRAM").filter(|v| *v > 0 && *v < 0xFFF0_0000),
                driver: vs(r, "DriverVersion"),
                resolution: match (vu(r, "CurrentHorizontalResolution"), vu(r, "CurrentVerticalResolution")) {
                    (Some(w), Some(h)) => format!("{w} x {h}"),
                    _ => String::new(),
                },
            })
            .collect();
    }

    // Network adapters
    let nics = q("SELECT Description, MACAddress, IPAddress, DefaultIPGateway, DNSServerSearchOrder, DHCPEnabled FROM Win32_NetworkAdapterConfiguration WHERE IPEnabled = TRUE");
    note("Network adapters", &nics);
    match nics {
        Ok(rows) => {
            inv.nics = rows
                .iter()
                .map(|r| Nic {
                    name: vs(r, "Description"),
                    mac: vs(r, "MACAddress"),
                    ips: varr(r, "IPAddress"),
                    gateway: varr(r, "DefaultIPGateway"),
                    dns: varr(r, "DNSServerSearchOrder"),
                    dhcp: vb(r, "DHCPEnabled"),
                })
                .collect();
        }
        Err(_) => {
            let nets = sysinfo::Networks::new_with_refreshed_list().ok();
            inv.nics = nets
                .iter()
                .flat_map(|n| n.iter())
                .map(|(name, d)| Nic {
                    name: crate::safety::clip_text(&name.to_string_lossy(), 128),
                    mac: d.mac_address().to_string(),
                    ips: d.ip_networks().iter().map(|ip| ip.addr.to_string()).collect(),
                    ..Nic::default()
                })
                .collect();
        }
    }
    inv.notes.extend(notes);
    Ok(inv)
}

// ---------------------------------------------------------------------------------------------
// Software
// ---------------------------------------------------------------------------------------------

pub fn load_software() -> Result<Vec<Program>, String> {
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (root, base, scope) in [
        (Root::Hklm, UNINSTALL, "Machine (64-bit)"),
        (Root::Hklm, UNINSTALL32, "Machine (32-bit)"),
        (Root::Hkcu, UNINSTALL, "Current user"),
    ] {
        for sub in winreg::enum_subkeys(root, base) {
            let key = format!(r"{base}\{sub}");
            let s = |v: &str| clip_text(winreg::read_string(root, &key, v).unwrap_or_default().trim(), 300);
            let name = s("DisplayName");
            if name.is_empty()
                || winreg::read_dword(root, &key, "SystemComponent") == Some(1)
                || !s("ParentKeyName").is_empty()
                || matches!(s("ReleaseType").as_str(), "Update" | "Hotfix" | "Security Update" | "Service Pack")
            {
                continue;
            }
            let version = s("DisplayVersion");
            if !seen.insert((name.to_lowercase(), version.clone())) {
                continue;
            }
            let date = s("InstallDate");
            let installed = if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
                format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8])
            } else {
                String::new()
            };
            // The command is kept exactly as written (cleaned of NULs and control characters, never
            // shortened: a clipped command would be a different command) and is validated again
            // by `plan_uninstall` before it is shown or run.
            let uninstall = winreg::read_string(root, &key, "UninstallString")
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty() && u.len() <= safety::MAX_URL);
            out.push(Program {
                name,
                version,
                publisher: s("Publisher"),
                installed,
                size_kb: winreg::read_dword(root, &key, "EstimatedSize").map(u64::from).filter(|v| *v > 0),
                uninstall,
                scope,
            });
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    Ok(out)
}

/// Turns a program's registry `UninstallString` into a validated plan (see `safety::plan_uninstall`)
/// and checks that the program exists. The confirmation dialog shows `plan.command_line()`.
pub fn plan_uninstall(p: &Program) -> Result<UninstallPlan, String> {
    let raw = p.uninstall.as_deref().ok_or("this program has no uninstaller registered")?;
    let replan =
        |cmd: &str| safety::plan_uninstall(cmd, &crate::cmd::trusted_roots(), &system_exe("msiexec.exe"), &crate::cmd::trusted_var);
    let first = replan(raw)?;
    // Open the file the way the launch will, and judge the file it really is: a link, junction or
    // 8.3 name is replaced by the real path, which then goes through every check again (so a link
    // named uninstall.exe that points at cmd.exe is refused).
    let file = crate::launch_win::open_locked(&first.exe)?;
    let mut plan = if safety::same_local_path(&file.final_path, &first.exe) {
        first
    } else {
        let real = UninstallPlan { exe: file.final_path.clone(), ..first.clone() };
        let mut again = replan(&real.command_line())?;
        again.warnings.insert(
            0,
            format!("The registered path {} really points to {}. The real path is shown and will be used.", first.exe, file.final_path),
        );
        again
    };
    let sig = crate::launch_win::signature(&file);
    if let Some(w) = safety::signature_policy(sig)? {
        plan.warnings.push(w);
    }
    plan.signature = sig;
    Ok(plan)
}

/// Runs the plan the user confirmed. It is validated once more (the plan must come out
/// identical), then launched by `launch_win`, which locks the file and re-checks its real path
/// and signature until the process has started.
pub fn uninstall(plan: &UninstallPlan, name: &str) -> Result<String, String> {
    let again =
        safety::plan_uninstall(&plan.command_line(), &crate::cmd::trusted_roots(), &system_exe("msiexec.exe"), &crate::cmd::trusted_var)?;
    if again.exe != plan.exe || again.args != plan.args || again.trust != plan.trust {
        return Err("the uninstall command changed after it was shown; nothing was started".to_owned());
    }
    crate::launch_win::launch_uninstaller(plan)?;
    Ok(format!("Started the uninstaller for {name}. Follow its window to finish."))
}

pub fn open_programs_and_features() -> Result<String, String> {
    crate::cmd::open_programs_and_features()?;
    Ok("Opened Programs and Features".to_owned())
}

// ---------------------------------------------------------------------------------------------
// Patches
// ---------------------------------------------------------------------------------------------

/// `M/D/YYYY` (WMI's usual format) or `YYYYMMDD` -> `YYYY-MM-DD`.
fn norm_date(s: &str) -> String {
    let s = s.trim();
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 3 {
        if let (Ok(m), Ok(d), Ok(y)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
            return format!("{y:04}-{m:02}-{d:02}");
        }
    }
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]);
    }
    String::new()
}

pub fn load_patches() -> Result<Patches, String> {
    let con = WMIConnection::new().map_err(|e| format!("WMI is unavailable: {e}"))?;
    let rows = query(&con, "SELECT HotFixID, Description, InstalledOn, InstalledBy FROM Win32_QuickFixEngineering")?;
    let mut list: Vec<Patch> = rows
        .iter()
        .map(|r| Patch {
            kb: vs(r, "HotFixID"),
            description: vs(r, "Description"),
            installed: norm_date(&vs(r, "InstalledOn")),
            installed_by: vs(r, "InstalledBy"),
        })
        .filter(|p| !p.kb.is_empty())
        .collect();
    list.sort_by(|a, b| b.installed.cmp(&a.installed).then_with(|| b.kb.cmp(&a.kb)));
    let last_install = list.iter().map(|p| p.installed.clone()).filter(|d| !d.is_empty()).max();
    let pending_reboot =
        winreg::key_exists(Root::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired")
            || winreg::key_exists(Root::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending");
    Ok(Patches { list, last_install, pending_reboot })
}

// ---------------------------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------------------------

/// (starts on demand, delayed start) from the service's registry key. `name` has already passed
/// `valid_service_name`, so it cannot climb out of the Services key.
fn start_details(name: &str) -> (bool, bool) {
    let key = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
    let trigger = winreg::key_exists(Root::Hklm, &format!(r"{key}\TriggerInfo"));
    let delayed = winreg::read_dword(Root::Hklm, &key, "DelayedAutostart") == Some(1);
    (trigger, delayed)
}

pub fn load_services() -> Result<Vec<Service>, String> {
    let con = WMIConnection::new().map_err(|e| format!("WMI is unavailable: {e}"))?;
    let rows = query(&con, "SELECT Name, DisplayName, State, StartMode, StartName, PathName, Description FROM Win32_Service")?;
    // A name with control characters or path separators cannot be a real service name; it is
    // skipped so nothing shown in the list can later be misread by a Windows API.
    let mut out: Vec<Service> = rows
        .iter()
        .filter(|r| matches!(r.get("Name"), Some(Variant::String(n)) if safety::valid_service_name(n)))
        .map(|r| {
            let name = vs(r, "Name");
            let start = vs(r, "StartMode");
            let (trigger_start, delayed) = if start.eq_ignore_ascii_case("auto") { start_details(&name) } else { (false, false) };
            Service {
                name,
                display: vs(r, "DisplayName"),
                state: vs(r, "State"),
                start,
                account: vs(r, "StartName"),
                path: vs(r, "PathName"),
                description: vs(r, "Description"),
                trigger_start,
                delayed,
            }
        })
        .collect();
    out.sort_by_key(|s| s.display.to_lowercase());
    Ok(out)
}

/// Closes a Service Control Manager handle when dropped.
struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenSCManagerW / OpenServiceW and is closed once.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

fn svc_err(what: &str, e: &windows::core::Error) -> String {
    match win32_code(e) {
        5 => format!("{what}: access denied - run Windows Toolbox as administrator"),
        1051 => format!("{what}: other running services depend on it"),
        1058 => format!("{what}: the service is disabled"),
        1060 => format!("{what}: the service does not exist"),
        1062 => format!("{what}: the service is not running"),
        _ => format!("{what}: {}", e.message()),
    }
}

fn open_service(name: &str, access: u32) -> Result<(Sc, Sc), String> {
    let n = wide(name);
    // SAFETY: plain SCM calls; both handles are owned by guards.
    unsafe {
        let scm = Sc(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).map_err(|e| svc_err("Service manager", &e))?);
        let svc = Sc(OpenServiceW(scm.0, PCWSTR(n.as_ptr()), access).map_err(|e| svc_err(name, &e))?);
        Ok((scm, svc))
    }
}

fn wait_for(svc: &Sc, want: SERVICE_STATUS_CURRENT_STATE, secs: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        let mut st = SERVICE_STATUS::default();
        // SAFETY: `svc.0` is an open service handle with SERVICE_QUERY_STATUS.
        if unsafe { QueryServiceStatus(svc.0, &mut st) }.is_ok() && st.dwCurrentState == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

fn stop(svc: &Sc, name: &str) -> Result<(), String> {
    let mut st = SERVICE_STATUS::default();
    // SAFETY: valid handle with SERVICE_STOP; `st` is writable.
    match unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st) } {
        Ok(()) => {}
        Err(e) if win32_code(&e) == 1062 => return Ok(()), // already stopped
        Err(e) => return Err(svc_err(&format!("Stop {name}"), &e)),
    }
    if wait_for(svc, SERVICE_STOPPED, 30) {
        Ok(())
    } else {
        Err(format!("{name} did not stop within 30 seconds"))
    }
}

fn start(svc: &Sc, name: &str) -> Result<(), String> {
    // SAFETY: valid handle with SERVICE_START; no arguments are passed.
    match unsafe { StartServiceW(svc.0, None) } {
        Ok(()) => {}
        Err(e) if win32_code(&e) == 1056 => return Ok(()), // already running
        Err(e) => return Err(svc_err(&format!("Start {name}"), &e)),
    }
    if wait_for(svc, SERVICE_RUNNING, 30) {
        Ok(())
    } else {
        Err(format!("{name} did not report Running within 30 seconds"))
    }
}

pub fn service_control(name: &str, op: SvcOp) -> Result<String, String> {
    if !safety::valid_service_name(name) {
        return Err("invalid service name - not changed".to_owned());
    }
    if service_protected(name) {
        return Err(format!("{name} is a protected Windows service - not changed"));
    }
    let (_scm, svc) = open_service(name, SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    match op {
        SvcOp::Start => start(&svc, name).map(|()| format!("Started {name}")),
        SvcOp::Stop => stop(&svc, name).map(|()| format!("Stopped {name}")),
        SvcOp::Restart => {
            stop(&svc, name)?;
            start(&svc, name).map(|()| format!("Restarted {name}"))
        }
    }
}

pub fn service_set_start(name: &str, t: StartType) -> Result<String, String> {
    if !safety::valid_service_name(name) {
        return Err("invalid service name - not changed".to_owned());
    }
    if service_protected(name) {
        return Err(format!("{name} is a protected Windows service - not changed"));
    }
    let (_scm, svc) = open_service(name, SERVICE_CHANGE_CONFIG)?;
    let st: SERVICE_START_TYPE = match t {
        StartType::Automatic => SERVICE_AUTO_START,
        StartType::Manual => SERVICE_DEMAND_START,
        StartType::Disabled => SERVICE_DISABLED,
    };
    // SAFETY: valid handle with SERVICE_CHANGE_CONFIG; every other setting is left unchanged.
    unsafe {
        ChangeServiceConfigW(
            svc.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            st,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
    }
    .map_err(|e| svc_err(&format!("Change {name}"), &e))?;
    Ok(format!("{name} start type set to {}", t.label()))
}

// ---------------------------------------------------------------------------------------------
// Event logs
// ---------------------------------------------------------------------------------------------

pub fn load_events(log: LogName, range: Range) -> Result<Vec<Event>, String> {
    let ms = range.millis();
    // The query is built only from fixed text and numbers, never from user input.
    let xpath = match log {
        LogName::Security => format!("*[System[band(Keywords,4503599627370496) and TimeCreated[timediff(@SystemTime) <= {ms}]]]"),
        _ => format!("*[System[(Level=1 or Level=2 or Level=3) and TimeCreated[timediff(@SystemTime) <= {ms}]]]"),
    };
    let q = format!("/q:{xpath}");
    let count = format!("/c:{MAX_EVENTS}");
    let (out, code) =
        run_hidden(&system_exe("wevtutil.exe"), &["qe", log.label(), &q, "/f:RenderedXml", &count, "/rd:true"], Duration::from_secs(90))?;
    if code != 0 {
        let msg = out.lines().find(|l| !l.trim().is_empty()).unwrap_or("wevtutil failed").trim().to_owned();
        if code == 5 || msg.to_ascii_lowercase().contains("access is denied") {
            return Err(format!(
                "Reading the {} log needs administrator rights. Right-click Windows Toolbox and choose \"Run as administrator\".",
                log.label()
            ));
        }
        return Err(msg);
    }
    parse_events(&out, log == LogName::Security)
}

// ---------------------------------------------------------------------------------------------
// Crashes and reliability (read-only)
// ---------------------------------------------------------------------------------------------

const CRASH_DAYS: i64 = 14;
const MAX_WER_REPORTS: usize = 25;
const MAX_WER_BYTES: u64 = 256 * 1024;

fn crash_events(log: &str, xpath: &str) -> Result<Vec<Event>, String> {
    // Fixed text and numbers only, never user input.
    let q = format!("/q:{xpath}");
    let (out, code) =
        run_hidden(&system_exe("wevtutil.exe"), &["qe", log, &q, "/f:RenderedXml", "/c:200", "/rd:true"], Duration::from_secs(60))?;
    if code != 0 {
        let msg = out.lines().find(|l| !l.trim().is_empty()).unwrap_or("wevtutil failed").trim().to_owned();
        return Err(clip_text(&msg, 200));
    }
    parse_events(&out, false)
}

/// `20261117123000.000000+000` for a Unix time (UTC), for a WMI `TimeGenerated >=` filter.
fn wmi_utc(ts: i64) -> String {
    let (y, mo, d, h, mi) = crate::cmd::civil(ts);
    format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}00.000000+000")
}

fn wer_reports(notes: &mut Vec<String>) -> Vec<WerReport> {
    use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramData};
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut denied = false;
    let cutoff = crate::cmd::now_unix() - CRASH_DAYS * 86_400;
    for (id, rel) in [(&FOLDERID_LocalAppData, r"Microsoft\Windows\WER"), (&FOLDERID_ProgramData, r"Microsoft\Windows\WER")] {
        let Some(base) = crate::cmd::known_folder(id) else { continue };
        for sub in ["ReportArchive", "ReportQueue"] {
            let dir = PathBuf::from(&base).join(rel).join(sub);
            match std::fs::read_dir(&dir) {
                Ok(rd) => {
                    for e in rd.flatten().take(2_000) {
                        let Ok(md) = e.metadata() else { continue };
                        if md.is_dir() {
                            if let Ok(t) = md.modified() {
                                dirs.push((t, e.path()));
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => denied = true,
                Err(_) => {}
            }
        }
    }
    if denied {
        notes.push("Some Windows Error Reporting folders need administrator rights and were skipped.".to_owned());
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.0));
    let mut out = Vec::new();
    for (_, d) in dirs.into_iter().take(MAX_WER_REPORTS * 3) {
        let f = d.join("Report.wer");
        // Plain files only, small, never followed through a link.
        let Ok(md) = std::fs::symlink_metadata(&f) else { continue };
        if !md.is_file() || md.len() > MAX_WER_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&f) else { continue };
        if let Some(r) = parse_wer(&decode_wer(&bytes)) {
            if r.time == 0 || r.time >= cutoff {
                out.push(r);
            }
        }
        if out.len() >= MAX_WER_REPORTS {
            break;
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.time));
    out
}

pub fn load_crashes() -> Result<CrashData, String> {
    let ms = CRASH_DAYS as u64 * 86_400_000;
    let mut data = CrashData::default();
    let mut failed = 0;
    let queries = [
        (
            "Application",
            format!("*[System[(EventID=1000 or EventID=1002 or (EventID=1001 and Provider[@Name='Windows Error Reporting'])) and TimeCreated[timediff(@SystemTime) <= {ms}]]]"),
        ),
        (
            "System",
            format!(
                "*[System[(EventID=41 or EventID=6008 or (EventID=1001 and Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'])) and TimeCreated[timediff(@SystemTime) <= {ms}]]]"
            ),
        ),
    ];
    for (log, xpath) in &queries {
        match crash_events(log, xpath) {
            Ok(mut e) => data.events.append(&mut e),
            Err(e) => {
                failed += 1;
                data.notes.push(format!("{log} log: {e}"));
            }
        }
    }
    data.events.sort_by_key(|e| std::cmp::Reverse(e.ts));
    data.wer = wer_reports(&mut data.notes);
    let since = wmi_utc(crate::cmd::now_unix() - CRASH_DAYS * 86_400);
    match WMIConnection::new().map_err(|e| e.to_string()).and_then(|con| {
        query(
            &con,
            &format!(
                "SELECT TimeGenerated, SourceName, ProductName, Message FROM Win32_ReliabilityRecords WHERE TimeGenerated >= '{since}'"
            ),
        )
    }) {
        Ok(rows) => {
            data.reliability = rows
                .iter()
                .map(|r| Reliability {
                    time: cim_datetime(&vs(r, "TimeGenerated"), true),
                    source: clip_text(&vs(r, "SourceName"), 80),
                    product: clip_text(&vs(r, "ProductName"), 80),
                    message: clip_text(&vs(r, "Message"), 300),
                })
                .collect();
            data.reliability.sort_by(|a, b| b.time.cmp(&a.time));
            data.reliability.truncate(60);
        }
        Err(e) => data.notes.push(format!("Reliability history: {}", clip_text(&e, 150))),
    }
    if failed == 2 && data.wer.is_empty() && data.reliability.is_empty() {
        return Err(data.notes.join("; "));
    }
    Ok(data)
}

// ---------------------------------------------------------------------------------------------
// Scheduled tasks
// ---------------------------------------------------------------------------------------------

pub fn load_tasks() -> Result<Vec<Task>, String> {
    let (out, code) = run_hidden(&system_exe("schtasks.exe"), &["/query", "/fo", "csv", "/v"], Duration::from_secs(90))?;
    if code != 0 {
        return Err(out.lines().next().unwrap_or("schtasks failed").trim().to_owned());
    }
    Ok(parse_schtasks_csv(&out))
}

pub fn task_set_enabled(path: &str, enable: bool) -> Result<String, String> {
    if !safety::valid_task_path(path) {
        return Err("invalid task name".to_owned());
    }
    if !enable && task_protected(path) {
        return Err(format!("{path} keeps updates or security protection working - not disabled"));
    }
    let (out, code) = run_hidden(
        &system_exe("schtasks.exe"),
        &["/change", "/tn", path, if enable { "/enable" } else { "/disable" }],
        Duration::from_secs(30),
    )?;
    if code == 0 {
        Ok(format!("{} {path}", if enable { "Enabled" } else { "Disabled" }))
    } else {
        let msg = out.lines().find(|l| !l.trim().is_empty()).unwrap_or("schtasks failed").trim().to_owned();
        if msg.to_ascii_lowercase().contains("access is denied") {
            Err(format!("Changing {path} needs administrator rights"))
        } else {
            Err(msg)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

/// The user's Documents folder (honours folder redirection, e.g. OneDrive).
pub fn documents_dir() -> PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_Documents;
    if let Some(s) = crate::cmd::known_folder(&FOLDERID_Documents) {
        return PathBuf::from(s);
    }
    // Last resort only: the profile folder from the OS-provided variable.
    std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from("."), |h| PathBuf::from(h).join("Documents"))
}

pub fn open_path(p: &std::path::Path) -> Result<(), String> {
    crate::cmd::open_report_path(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(norm_date("12/1/2026"), "2026-12-01");
        assert_eq!(norm_date("20250102"), "2025-01-02");
        assert_eq!(cim_datetime("20261201134502.000000-300", true), "2026-12-01 13:45");
    }

    #[test]
    fn wmi_text_is_clipped() {
        let mut row = Row::new();
        row.insert("A".into(), Variant::String(format!("x\u{0}y{}", "z".repeat(5000))));
        assert!(vs(&row, "A").len() <= 1000);
        assert!(!vs(&row, "A").contains('\u{0}'));
    }
}
