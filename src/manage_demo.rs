//! Canned data for the Linux preview build, so the IT-management pages can be reviewed and
//! screenshotted without Windows. Actions only report what they would do.

#![forbid(unsafe_code)]
use std::path::PathBuf;
use std::time::Duration;

use crate::manage::*;

const GB: u64 = 1_073_741_824;

fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

fn pause() {
    std::thread::sleep(Duration::from_millis(250));
}

pub fn load_inventory() -> Result<Inventory, String> {
    pause();
    Ok(Inventory {
        system: kv(&[
            ("Computer name", "DANA-LAPTOP"),
            ("Workgroup", "WORKGROUP"),
            ("Manufacturer", "Dell Inc."),
            ("Model", "XPS 15 9520"),
            ("System type", "x64-based PC"),
            ("Serial number", "7H2KQ53"),
        ]),
        os: kv(&[
            ("Edition", "Microsoft Windows 11 Pro"),
            ("Version", "24H2"),
            ("Build", "26100.2314"),
            ("Architecture", "64-bit"),
            ("Installed", "2024-03-18"),
            ("Last boot", "2026-11-28 08:42"),
        ]),
        cpu: kv(&[
            ("Model", "12th Gen Intel(R) Core(TM) i7-12700H"),
            ("Cores / threads", "14 / 20"),
            ("Base clock", "2.30 GHz"),
            ("L3 cache", "24 MB"),
        ]),
        firmware: kv(&[
            ("BIOS vendor", "Dell Inc."),
            ("BIOS version", "1.21.0"),
            ("BIOS date", "2024-07-09"),
            ("Motherboard", "Dell Inc. 0RH1JY"),
            ("Board serial", "/7H2KQ53/CNCMK0024T01AD/"),
            ("Secure Boot", "On"),
        ]),
        mem_total: 32 * GB,
        mem_slots: Some(2),
        memory: vec![
            MemModule {
                slot: "DIMM A".into(),
                capacity: 16 * GB,
                speed_mhz: Some(4800),
                manufacturer: "SK Hynix".into(),
                part: "HMCG78AGBSA092N".into(),
            },
            MemModule {
                slot: "DIMM B".into(),
                capacity: 16 * GB,
                speed_mhz: Some(4800),
                manufacturer: "SK Hynix".into(),
                part: "HMCG78AGBSA092N".into(),
            },
        ],
        disks: vec![
            DiskInfo {
                model: "Samsung SSD 980 PRO 1TB".into(),
                size: 1_000_204_886_016,
                media: "SSD".into(),
                bus: "NVMe".into(),
                health: "Healthy".into(),
            },
            DiskInfo {
                model: "WDC WD20EZBX-00AYRA0".into(),
                size: 2_000_398_934_016,
                media: "HDD".into(),
                bus: "SATA".into(),
                health: "Warning".into(),
            },
        ],
        gpus: vec![
            Gpu {
                name: "NVIDIA GeForce RTX 3050 Ti Laptop GPU".into(),
                vram: None,
                driver: "32.0.15.6094".into(),
                resolution: String::new(),
            },
            Gpu {
                name: "Intel(R) Iris(R) Xe Graphics".into(),
                vram: Some(GB),
                driver: "31.0.101.5186".into(),
                resolution: "3456 x 2160".into(),
            },
        ],
        nics: vec![
            Nic {
                name: "Intel(R) Wi-Fi 6E AX211 160MHz".into(),
                mac: "A4:C3:F0:8B:21:5E".into(),
                ips: vec!["192.168.1.42".into(), "fe80::9c1d:4b2a:77e1:2f10".into()],
                gateway: vec!["192.168.1.1".into()],
                dns: vec!["192.168.1.1".into(), "1.1.1.1".into()],
                dhcp: true,
            },
            Nic {
                name: "Realtek USB GbE Family Controller".into(),
                mac: "00:E0:4C:68:02:9A".into(),
                ips: vec!["10.0.0.25".into()],
                gateway: vec!["10.0.0.1".into()],
                dns: vec!["10.0.0.1".into()],
                dhcp: false,
            },
        ],
        notes: Vec::new(),
    })
}

pub fn load_software() -> Result<Vec<Program>, String> {
    pause();
    let rows: &[(&str, &str, &str, &str, u64)] = &[
        ("7-Zip 24.08 (x64)", "24.08", "Igor Pavlov", "2024-09-12", 5_900),
        ("Adobe Acrobat (64-bit)", "24.004.20219", "Adobe", "2026-10-30", 1_420_000),
        ("Docker Desktop", "4.36.0", "Docker Inc.", "2026-11-14", 2_310_000),
        ("Git", "2.47.1", "The Git Development Community", "2026-11-26", 330_000),
        ("Google Chrome", "131.0.6778.86", "Google LLC", "2026-11-27", 612_000),
        ("Microsoft 365 Apps for enterprise - en-us", "16.0.18129.20158", "Microsoft Corporation", "2026-11-20", 4_100_000),
        ("Microsoft Edge", "131.0.2903.70", "Microsoft Corporation", "2026-11-29", 720_000),
        ("Microsoft Teams", "24295.605.3225.8804", "Microsoft Corporation", "2026-11-02", 410_000),
        ("Microsoft Visual C++ 2015-2022 Redistributable (x64)", "14.42.34433", "Microsoft Corporation", "2026-11-12", 20_400),
        ("Microsoft Visual Studio Code", "1.95.3", "Microsoft Corporation", "2026-11-22", 402_000),
        ("Mozilla Firefox (x64 en-US)", "133.0", "Mozilla", "2026-11-26", 248_000),
        ("Node.js", "22.11.0", "Node.js Foundation", "2026-10-29", 105_000),
        ("NVIDIA Graphics Driver 560.94", "560.94", "NVIDIA Corporation", "2026-08-20", 0),
        ("Python 3.12.7 (64-bit)", "3.12.7", "Python Software Foundation", "2026-10-02", 104_000),
        ("Slack", "4.41.105", "Slack Technologies Inc.", "2026-11-18", 380_000),
        ("Spotify", "1.2.52.442", "Spotify AB", "2026-11-24", 312_000),
        ("TeamViewer", "15.59.3", "TeamViewer", "2025-02-11", 172_000),
        ("VLC media player", "3.0.21", "VideoLAN", "2024-06-10", 168_000),
        ("Zoom Workplace", "6.2.11", "Zoom Video Communications, Inc.", "2026-11-05", 296_000),
        ("WinRAR 6.02 (64-bit)", "6.02.0", "win.rar GmbH", "2021-07-15", 9_800),
    ];
    Ok(rows
        .iter()
        .enumerate()
        .map(|(i, &(name, version, publisher, installed, kb))| Program {
            name: name.into(),
            version: version.into(),
            publisher: publisher.into(),
            installed: installed.into(),
            size_kb: (kb > 0).then_some(kb),
            uninstall: Some(format!("\"C:\\Program Files\\{name}\\uninstall.exe\"")),
            scope: if i % 7 == 3 {
                "Current user"
            } else if i % 5 == 2 {
                "Machine (32-bit)"
            } else {
                "Machine (64-bit)"
            },
        })
        .collect())
}

/// Same validation as the Windows build (without checking that the file exists).
pub fn plan_uninstall(p: &Program) -> Result<crate::safety::UninstallPlan, String> {
    let raw = p.uninstall.as_deref().ok_or("this program has no uninstaller registered")?;
    crate::safety::plan_uninstall(raw, &crate::cmd::trusted_roots(), r"C:\Windows\System32\msiexec.exe", &crate::cmd::trusted_var)
}

pub fn uninstall(plan: &crate::safety::UninstallPlan, name: &str) -> Result<String, String> {
    Err(format!("Preview build: would start {} for {name}", plan.command_line()))
}

pub fn open_programs_and_features() -> Result<String, String> {
    Err("Preview build: would open Programs and Features".to_owned())
}

pub fn load_patches() -> Result<Patches, String> {
    pause();
    let rows: &[(&str, &str, &str)] = &[
        ("KB5046617", "Security Update", "2026-11-13"),
        ("KB5046543", "Update", "2026-11-13"),
        ("KB5044284", "Security Update", "2026-10-09"),
        ("KB5043080", "Security Update", "2026-09-11"),
        ("KB5043937", "Update", "2026-09-11"),
        ("KB5042352", "Update", "2026-08-14"),
        ("KB5041585", "Security Update", "2026-08-14"),
        ("KB5039338", "Update", "2026-06-12"),
        ("KB5037853", "Update", "2026-05-29"),
        ("KB5036980", "Update", "2026-04-23"),
        ("KB5034467", "Update", "2026-01-10"),
        ("KB5031274", "Update", "2025-10-11"),
    ];
    Ok(Patches {
        list: rows
            .iter()
            .map(|&(kb, d, date)| Patch {
                kb: kb.into(),
                description: d.into(),
                installed: date.into(),
                installed_by: "NT AUTHORITY\\SYSTEM".into(),
            })
            .collect(),
        last_install: Some("2026-11-13".into()),
        pending_reboot: true,
    })
}

pub fn load_services() -> Result<Vec<Service>, String> {
    pause();
    let rows: &[(&str, &str, &str, &str)] = &[
        ("AdobeARMservice", "Adobe Acrobat Update Service", "Running", "Auto"),
        ("Appinfo", "Application Information", "Running", "Manual"),
        ("AudioSrv", "Windows Audio", "Running", "Auto"),
        ("BITS", "Background Intelligent Transfer Service", "Running", "Manual"),
        ("BthServ", "Bluetooth Support Service", "Running", "Manual"),
        ("com.docker.service", "Docker Desktop Service", "Stopped", "Manual"),
        ("DiagTrack", "Connected User Experiences and Telemetry", "Running", "Auto"),
        ("Dnscache", "DNS Client", "Running", "Auto"),
        ("gupdate", "Google Update Service (gupdate)", "Stopped", "Auto"),
        ("MpsSvc", "Windows Defender Firewall", "Running", "Auto"),
        ("Spooler", "Print Spooler", "Running", "Auto"),
        ("RemoteRegistry", "Remote Registry", "Stopped", "Disabled"),
        ("SysMain", "SysMain", "Running", "Auto"),
        ("TeamViewer", "TeamViewer", "Running", "Auto"),
        ("TermService", "Remote Desktop Services", "Stopped", "Manual"),
        ("WSearch", "Windows Search", "Running", "Auto"),
        ("wuauserv", "Windows Update", "Running", "Manual"),
        ("XblAuthManager", "Xbox Live Auth Manager", "Stopped", "Manual"),
        ("WinDefend", "Microsoft Defender Antivirus Service", "Running", "Auto"),
        ("Fax", "Fax", "Stopped", "Manual"),
    ];
    Ok(rows
        .iter()
        .map(|&(name, display, state, start)| Service {
            name: name.into(),
            display: display.into(),
            state: state.into(),
            start: start.into(),
            account: "LocalSystem".into(),
            path: format!("C:\\Windows\\System32\\svchost.exe -k {name}"),
            description: format!("{display} (preview data)."),
            ..Service::default()
        })
        .collect::<Vec<_>>())
    .map(|mut v| {
        v.sort_by_key(|s| s.display.to_lowercase());
        v
    })
}

pub fn service_control(name: &str, op: SvcOp) -> Result<String, String> {
    Err(format!("Preview build: would {} {name}", op.label().to_lowercase()))
}

pub fn service_set_start(name: &str, t: StartType) -> Result<String, String> {
    Err(format!("Preview build: would set {name} to {}", t.label()))
}

pub fn load_events(log: LogName, range: Range) -> Result<Vec<Event>, String> {
    pause();
    if log == LogName::Security {
        return Err(
            "Reading the Security log needs administrator rights. Right-click Procwell and choose \"Run as administrator\".".to_owned()
        );
    }
    let now = crate::cmd::now_unix();
    let rows: &[(Level, &str, u32, &str)] = &[
        (Level::Error, "Microsoft-Windows-DistributedCOM", 10016, "The application-specific permission settings do not grant Local Activation permission for the COM Server application with CLSID {2593F8B9-4EAF-457C-B68A-50F6B8EA6B54} to the user DANA-LAPTOP\\dana."),
        (Level::Warning, "Microsoft-Windows-Time-Service", 129, "NtpClient was unable to set a domain peer to use as a time source because of discovery error."),
        (Level::Critical, "Microsoft-Windows-Kernel-Power", 41, "The system has rebooted without cleanly shutting down first. This error could be caused if the system stopped responding, crashed, or lost power unexpectedly."),
        (Level::Error, "Service Control Manager", 7031, "The Docker Desktop Service service terminated unexpectedly. It has done this 1 time(s)."),
        (Level::Warning, "disk", 153, "The IO operation at logical block address 0x1a2b3c for Disk 1 (PDO name: \\Device\\0000004a) was retried."),
        (Level::Warning, "Microsoft-Windows-WLAN-AutoConfig", 4001, "WLAN AutoConfig service has successfully stopped."),
        (Level::Error, "Microsoft-Windows-WindowsUpdateClient", 20, "Installation Failure: Windows failed to install the following update with error 0x800F0922: 2026-11 Cumulative Update for Windows 11 Version 24H2 (KB5046617)."),
        (Level::Warning, "Microsoft-Windows-DNS-Client", 1014, "Name resolution for the name wpad timed out after none of the configured DNS servers responded."),
        (Level::Error, "Application Error", 1000, "Faulting application name: Teams.exe, version: 24295.605.3225.8804, faulting module name: ntdll.dll."),
        (Level::Warning, "Microsoft-Windows-User Profiles Service", 1530, "Windows detected your registry file is still in use by other applications or services."),
        (Level::Error, "Microsoft-Windows-Kernel-PnP", 219, "The driver \\Driver\\WUDFRd failed to load for the device SWD\\WPDBUSENUM."),
        (Level::Warning, "Microsoft-Windows-Kernel-Boot", 124, "The virtualization-based security enablement policy check at phase 6 failed with status: Unknown."),
    ];
    let span = if range == Range::Day { 86_400 } else { 7 * 86_400 };
    let n = if range == Range::Day { 7 } else { rows.len() };
    let mut out: Vec<Event> = rows
        .iter()
        .take(n)
        .enumerate()
        .map(|(i, &(level, source, id, msg))| {
            let ts = now - (span / (n as i64 + 1)) * i as i64 - 600;
            let source = if log == LogName::Application && i % 3 == 0 { "Application Error" } else { source };
            Event { ts, time: crate::cmd::local_stamp(ts), level, source: source.into(), id, message: msg.into() }
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.ts));
    Ok(out)
}

pub fn load_crashes() -> Result<CrashData, String> {
    pause();
    let now = crate::cmd::now_unix();
    let ev = |days: i64, level: Level, source: &str, id: u32, msg: &str| {
        let ts = now - days * 86_400 - 1_800;
        Event { ts, time: crate::cmd::local_stamp(ts), level, source: source.into(), id, message: msg.into() }
    };
    let events = vec![
        ev(0, Level::Error, "Application Error", 1000, "Faulting application name: Teams.exe, version: 24295.605.3225.8804, time stamp: 0x66f1a2b3 Faulting module name: ntdll.dll, version: 10.0.26100.2314, time stamp: 0x6c8e1a2f Exception code: 0xc0000005 Fault offset: 0x0000000000124ad0"),
        ev(1, Level::Error, "Application Error", 1000, "Faulting application name: Teams.exe, version: 24295.605.3225.8804, time stamp: 0x66f1a2b3 Faulting module name: ntdll.dll, version: 10.0.26100.2314, time stamp: 0x6c8e1a2f Exception code: 0xc0000005 Fault offset: 0x0000000000124ad0"),
        ev(1, Level::Error, "Application Error", 1000, "Faulting application name: chrome.exe, version: 131.0.6778.86 Faulting module name: nvwgf2umx.dll, version: 32.0.15.6636 Exception code: 0xc0000005"),
        ev(2, Level::Critical, "Microsoft-Windows-Kernel-Power", 41, "The system has rebooted without cleanly shutting down first. This error could be caused if the system stopped responding, crashed, or lost power unexpectedly."),
        ev(2, Level::Error, "EventLog", 6008, "The previous system shutdown at 11:42:07 PM on 11/29/2026 was unexpected."),
        ev(2, Level::Error, "Microsoft-Windows-WER-SystemErrorReporting", 1001, "The computer has rebooted from a bugcheck. The bugcheck was: 0x00000116 (0xffffa40a2b1c4010, 0xfffff8021a3b4f20, 0x0000000000000000, 0x0000000000000004). A dump was saved in: C:\\Windows\\MEMORY.DMP."),
        ev(5, Level::Warning, "Windows Error Reporting", 1001, "Fault bucket 1234567890, type 5 Event Name: AppHangB1 Response: Not available Report Id: 7f1c Problem signature P1: OUTLOOK.EXE"),
    ];
    let wer = vec![
        WerReport {
            time: now - 3_600,
            kind: "APPCRASH".into(),
            app: "Teams.exe".into(),
            version: "24295.605.3225.8804".into(),
            module: "ntdll.dll".into(),
            code: "c0000005".into(),
            other: String::new(),
        },
        WerReport {
            time: now - 2 * 86_400,
            kind: "LiveKernelEvent".into(),
            app: String::new(),
            version: String::new(),
            module: String::new(),
            code: String::new(),
            other: "Code=141 P1=ffffa40a2b1c4010 (nvlddmkm)".into(),
        },
    ];
    let rel = |days: i64, source: &str, product: &str, msg: &str| Reliability {
        time: crate::cmd::local_stamp(now - days * 86_400 - 900),
        source: source.into(),
        product: product.into(),
        message: msg.into(),
    };
    let reliability = vec![
        rel(0, "Application Error", "Microsoft Teams", "Microsoft Teams stopped working and was closed"),
        rel(2, "Microsoft-Windows-WER-SystemErrorReporting", "Windows", "Windows was not properly shut down"),
        rel(2, "Microsoft-Windows-WindowsUpdateClient", "NVIDIA Graphics Driver 566.36", "Successful driver install"),
        rel(
            4,
            "Microsoft-Windows-WindowsUpdateClient",
            "2026-11 Cumulative Update for Windows 11 (KB5046617)",
            "Successful Windows Update",
        ),
    ];
    Ok(CrashData { events, wer, reliability, notes: vec!["Preview build: sample data.".to_owned()] })
}

pub fn load_tasks() -> Result<Vec<Task>, String> {
    pause();
    let rows: &[(&str, &str, &str, &str, &str, bool)] = &[
        (
            "\\GoogleUpdateTaskMachineUA",
            "Ready",
            "12/1/2026 5:13:00 PM",
            "Google LLC",
            "C:\\Program Files (x86)\\Google\\Update\\GoogleUpdate.exe /ua /installsource scheduler",
            true,
        ),
        (
            "\\MicrosoftEdgeUpdateTaskMachineCore",
            "Ready",
            "12/2/2026 9:20:00 AM",
            "Microsoft Corporation",
            "C:\\Program Files (x86)\\Microsoft\\EdgeUpdate\\MicrosoftEdgeUpdate.exe /c",
            true,
        ),
        (
            "\\OneDrive Standalone Update Task-S-1-5-21",
            "Ready",
            "12/2/2026 1:04:00 PM",
            "Microsoft Corporation",
            "%localappdata%\\Microsoft\\OneDrive\\OneDriveStandaloneUpdater.exe",
            true,
        ),
        (
            "\\SysHelperUpdate",
            "Ready",
            "12/1/2026 4:30:00 PM",
            "N/A",
            "C:\\Users\\dana\\AppData\\Local\\Temp\\syshelper\\svc.exe --silent",
            true,
        ),
        (
            "\\Adobe Acrobat Update Task",
            "Ready",
            "12/1/2026 6:00:00 PM",
            "Adobe Systems Incorporated",
            "C:\\Program Files (x86)\\Common Files\\Adobe\\ARM\\1.0\\AdobeARM.exe",
            true,
        ),
        (
            "\\Microsoft\\Windows\\Defrag\\ScheduledDefrag",
            "Ready",
            "N/A",
            "Microsoft Corporation",
            "%windir%\\system32\\defrag.exe -c -h -o -$",
            true,
        ),
        ("\\Microsoft\\Windows\\Diagnosis\\Scheduled", "Ready", "12/7/2026 1:00:00 AM", "Microsoft Corporation", "COM handler", true),
        (
            "\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Scan",
            "Ready",
            "12/1/2026 11:47:00 PM",
            "Microsoft Corporation",
            "%systemroot%\\system32\\usoclient.exe StartScan",
            true,
        ),
        (
            "\\Microsoft\\Windows\\Application Experience\\ProgramDataUpdater",
            "Disabled",
            "N/A",
            "Microsoft Corporation",
            "%windir%\\system32\\compattelrunner.exe -maintenance",
            false,
        ),
        (
            "\\Microsoft\\XblGameSave\\XblGameSaveTask",
            "Disabled",
            "N/A",
            "Microsoft",
            "%windir%\\System32\\XblGameSaveTask.exe standbytask",
            false,
        ),
        (
            "\\Dropbox Updater",
            "Ready",
            "12/1/2026 7:00:00 PM",
            "Dropbox, Inc.",
            "C:\\Users\\dana\\AppData\\Roaming\\Dropbox\\bin\\DropboxUpdate.exe /ua",
            true,
        ),
    ];
    let mut out: Vec<Task> = rows
        .iter()
        .map(|&(path, status, next, author, action, enabled)| Task {
            path: path.into(),
            status: status.into(),
            next_run: next.into(),
            last_run: "12/1/2026 9:00:00 AM".into(),
            last_result: "0".into(),
            author: author.into(),
            // Same sanitizer as Windows CSV parsing: program path only.
            action: crate::autoruns::SanitizedProgram::from_command(action),
            run_as: if path.starts_with("\\Microsoft") { "SYSTEM".into() } else { "dana".into() },
            enabled,
            flag: task_flag(action),
        })
        .collect();
    out.sort_by(|a, b| b.flag.is_some().cmp(&a.flag.is_some()).then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase())));
    Ok(out)
}

pub fn task_set_enabled(path: &str, enable: bool) -> Result<String, String> {
    Err(format!("Preview build: would {} {path}", if enable { "enable" } else { "disable" }))
}

pub fn documents_dir() -> PathBuf {
    std::env::var_os("TOOLBOX_REPORT_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn open_path(_p: &std::path::Path) -> Result<(), String> {
    Ok(())
}
