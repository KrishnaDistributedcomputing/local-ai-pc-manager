//! Sample security results for the Linux preview build. The real checks live in `sec_win`.

#![forbid(unsafe_code)]
use crate::security::{Check, Detail, Sev, Status};

pub struct Ctx;

pub fn build_ctx(_admin: bool) -> Ctx {
    Ctx
}

pub fn is_admin() -> bool {
    false
}

pub fn open_action(_uri: &str) {}

pub fn startup_items() -> Vec<crate::security::StartupItem> {
    let item = |source: &str, name: &str, program: &str| crate::security::StartupItem {
        source: source.to_owned(),
        name: name.to_owned(),
        program: crate::autoruns::SanitizedProgram::from_existing_file(program),
    };
    vec![
        item("HKCU Run", "Updater", r"C:\Users\dana\AppData\Local\Temp\upd.exe"),
        item("HKCU Run", "OneDrive", r"C:\Program Files\Microsoft OneDrive\OneDrive.exe"),
        item("HKCU Run", "Discord", r"C:\Users\dana\AppData\Local\Discord\Update.exe"),
        item("HKLM Run", "SecurityHealth", r"C:\Windows\System32\SecurityHealthSystray.exe"),
        item("User Startup folder", "Slack.lnk", r"C:\Users\dana\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Slack.lnk"),
    ]
}

fn d(sev: Sev, text: &str, pid: Option<u32>) -> Detail {
    Detail { text: text.to_owned(), sev, pid }
}

type CheckFn = fn(&Ctx) -> Check;

pub const CHECKS: &[(&str, f32, CheckFn)] = &[
    ("Microsoft Defender", 2.0, |_| {
        Check::new(Status::Pass, "Real-time protection is on; signatures are 1 day(s) old.")
            .detail(Sev::Info, "Real-time protection: on")
            .detail(Sev::Info, "Signature age: 1 day(s) old")
            .action("Open Windows Security", "ms-settings:windowsdefender")
    }),
    ("Windows Firewall", 2.0, |_| {
        Check::new(Status::Fail, "Firewall is off for: Public.")
            .detail(Sev::Info, "Domain profile: on")
            .detail(Sev::Info, "Private profile: on")
            .detail(Sev::Bad, "Public profile: OFF")
            .action("Open Firewall settings", "windowsdefender://network/")
    }),
    ("User Account Control", 1.0, |_| {
        Check::new(Status::Pass, "UAC is on: notify when apps change the PC (default level).")
            .action("Open UAC settings", "UserAccountControlSettings.exe")
    }),
    ("Windows Update", 1.5, |_| {
        Check::new(Status::Warn, "Last successful update install was 12 day(s) ago. A restart is pending.")
            .detail(Sev::Info, "Last install (UTC, from registry): 2026-11-19 09:41:07")
            .detail(Sev::Warn, "Restart required to finish installing updates.")
            .action("Open Windows Update", "ms-settings:windowsupdate")
    }),
    ("BitLocker (system drive)", 1.0, |_| {
        Check::new(Status::Warn, "Could not read BitLocker status. Run Procwell as administrator to check it.")
            .action("Open device encryption", "ms-settings:deviceencryption")
    }),
    ("Remote Desktop", 1.0, |_| {
        Check::new(Status::Pass, "Remote Desktop connections are disabled.")
            .action("Open Remote Desktop settings", "ms-settings:remotedesktop")
    }),
    ("SMBv1", 1.0, |_| {
        Check::new(Status::Pass, "SMBv1 server is disabled.").action("Open optional features", "ms-settings:optionalfeatures")
    }),
    ("Guest account", 0.5, |_| {
        Check::new(Status::Pass, "The built-in Guest account is disabled.").action("Open other users", "ms-settings:otherusers")
    }),
    ("Startup programs", 1.0, |_| {
        let mut c = Check::new(Status::Warn, "9 startup item(s); 2 need attention (missing, unsigned, or in Temp/AppData).");
        c.details = vec![
            d(Sev::Warn, r"[HKCU Run] Updater - C:\Users\dana\AppData\Local\Temp\upd.exe (unsigned, runs from a Temp folder)", None),
            d(Sev::Warn, r"[HKCU Run] OldTool - C:\Tools\old\tool.exe (file not found)", None),
            d(Sev::Info, r"[HKCU Run] OneDrive - C:\Program Files\Microsoft OneDrive\OneDrive.exe (signed)", None),
            d(Sev::Info, r"[HKLM Run] SecurityHealth - C:\Windows\System32\SecurityHealthSystray.exe (Windows component)", None),
            d(Sev::Info, r"[HKCU Run] Discord - C:\Users\dana\AppData\Local\Discord\Update.exe (signed)", None),
        ];
        c.action("Open startup apps", "ms-settings:startupapps")
    }),
    ("Suspicious processes", 2.0, |_| {
        let mut c = Check::new(
            Status::Fail,
            "Inspected 212 running programs; 2 look suspicious. 9 could not be inspected (run as administrator for full coverage).",
        );
        c.details = vec![
            d(
                Sev::Bad,
                r"svchost.exe is running from C:\Users\dana\Downloads\svchost.exe, not its Windows folder (possible impersonation)",
                Some(14004),
            ),
            d(Sev::Warn, r"tool.exe runs from a Temp folder (unsigned): C:\Users\dana\AppData\Local\Temp\tool.exe", Some(13988)),
            d(Sev::Info, r"node.exe is unsigned: C:\Tools\node\node.exe", Some(15240)),
        ];
        c
    }),
    ("Listening ports", 1.5, |_| {
        let mut c = Check::new(Status::Warn, "42 listening TCP port(s); 11 bound to non-loopback addresses (reachable from other devices if the firewall allows). 1 look unusual.");
        c.details = vec![
            d(Sev::Warn, "TCP 0.0.0.0:5900  tvnserver.exe (PID 7704) - commonly attacked service, reachable on all interfaces", Some(7704)),
            d(Sev::Info, "TCP 0.0.0.0:135  svchost.exe (PID 1560)", Some(1560)),
            d(Sev::Info, "TCP 0.0.0.0:445  System (PID 4)", Some(4)),
            d(Sev::Info, "TCP 127.0.0.1:9229  node.exe (PID 15240)  [local only]", Some(15240)),
        ];
        c.action("Open Firewall settings", "windowsdefender://network/")
    }),
];
