//! Read-only Windows security checks. Nothing here changes system settings.

// Unsafe is needed here: Win32 security-check calls (WinVerifyTrust, token and TCP table queries) have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::Security::WinTrust::{
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::cmd::{checked_unix, run_hidden, run_hidden_env, system_exe, CREATE_NO_WINDOW};
use crate::safety;
use crate::security::{Check, Detail, Sev, Status};
use crate::winreg::{self, wide, Root};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sig {
    Signed,
    Unsigned,
    Invalid,
    Unknown,
}

struct ProcInfo {
    pid: u32,
    name: String,
    path: Option<String>,
}

pub struct Ctx {
    procs: Vec<ProcInfo>,
    sigs: Mutex<HashMap<String, Sig>>,
    admin: bool,
    /// Lower-case `C:\Windows\` (with trailing backslash).
    win_dir: String,
    own_pid: u32,
}

impl Ctx {
    fn sig(&self, path: &str) -> Sig {
        // UNC and device paths are never opened: touching `\\server\share\x.exe` would send
        // the user's credentials to whoever controls that server.
        if !safety::is_plain_local_path(path) {
            return Sig::Unknown;
        }
        let key = path.to_ascii_lowercase();
        if let Ok(map) = self.sigs.lock() {
            if let Some(s) = map.get(&key) {
                return *s;
            }
        }
        let s = verify_signature(path);
        if let Ok(mut map) = self.sigs.lock() {
            map.insert(key, s);
        }
        s
    }
    /// Under `C:\Windows` as a whole-folder test (no `..` escapes), and not in Windows' own Temp.
    fn in_windows(&self, path_lower: &str) -> bool {
        safety::is_under(path_lower, &self.win_dir) && risky_location(path_lower).is_none()
    }
}

type CheckFn = fn(&Ctx) -> Check;

pub const CHECKS: &[(&str, f32, CheckFn)] = &[
    ("Microsoft Defender", 2.0, check_defender),
    ("Windows Firewall", 2.0, check_firewall),
    ("User Account Control", 1.0, check_uac),
    ("Windows Update", 1.5, check_updates),
    ("BitLocker (system drive)", 1.0, check_bitlocker),
    ("Remote Desktop", 1.0, check_rdp),
    ("SMBv1", 1.0, check_smb1),
    ("Guest account", 0.5, check_guest),
    ("Startup programs", 1.0, check_startup),
    ("Suspicious processes", 2.0, check_processes),
    ("Listening ports", 1.5, check_ports),
];

pub fn build_ctx(admin: bool) -> Ctx {
    let mut sys = System::new().ok();
    if let Some(sys) = sys.as_mut() {
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet));
    }
    let procs = sys
        .iter()
        .flat_map(|s| s.processes().iter())
        .map(|(pid, p)| ProcInfo {
            pid: pid.as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            path: p.exe().map(|e| e.display().to_string()),
        })
        .collect();
    let root = crate::cmd::system_root();
    Ctx {
        procs,
        sigs: Mutex::new(HashMap::new()),
        admin,
        win_dir: format!("{}\\", root.trim_end_matches('\\').to_ascii_lowercase()),
        own_pid: std::process::id(),
    }
}

/// Opens a Settings page (`ms-settings:` / `windowsdefender:` URI) or one fixed system dialog.
/// The user changes anything themselves; this app never alters settings. Only addresses that
/// pass `safety::check_open_uri` as Settings, or a program on the short allowlist below, are run.
pub fn open_action(uri: &str) {
    const ALLOWED_DIALOGS: &[&str] = &["UserAccountControlSettings.exe"];
    let root = crate::cmd::system_root();
    let mut cmd = if ALLOWED_DIALOGS.contains(&uri) {
        Command::new(format!(r"{root}\System32\{uri}"))
    } else if safety::check_open_uri(uri) == Ok(safety::OpenKind::Settings) {
        let mut c = Command::new(format!(r"{root}\explorer.exe"));
        c.arg(uri);
        c
    } else {
        return;
    };
    let _ = cmd.creation_flags(CREATE_NO_WINDOW).spawn();
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Runs one of this file's fixed scripts. `-Command` text is not a script *file*, so the execution
/// policy does not apply and no bypass flag is needed. `PSModulePath` is pinned to the system
/// module folder so a poisoned environment cannot make PowerShell import someone else's
/// `Defender` module (which matters most when the app runs elevated).
fn powershell(script: &str, secs: u64) -> Result<String, String> {
    let exe = system_exe(r"WindowsPowerShell\v1.0\powershell.exe");
    let modules = system_exe(r"WindowsPowerShell\v1.0\Modules");
    let (out, code) = run_hidden_env(
        &exe,
        &["-NoProfile", "-NonInteractive", "-Command", script],
        &[("PSModulePath", modules.as_str())],
        Duration::from_secs(secs),
    )?;
    if code == 0 {
        Ok(out)
    } else {
        Err(out.lines().next().unwrap_or("PowerShell failed").trim().to_owned())
    }
}

fn kv(out: &str) -> HashMap<String, String> {
    out.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect()
}

/// Parses `YYYY-MM-DD HH:MM:SS` (UTC) to Unix seconds; out-of-range values give `None`.
fn parse_utc(s: &str) -> Option<i64> {
    let (date, time) = s.trim().split_once(' ')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next()??);
    checked_unix(y, mo, da, h, mi, se)
}

fn days_since(ts: i64) -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    (now - ts).div_euclid(86_400)
}

/// `%NAME%` expansion limited to variables answered from the shell's known folders (so an
/// environment inherited from a parent process cannot redirect a path).
fn expand_env(s: &str) -> String {
    safety::expand_vars(s, &crate::cmd::trusted_var)
}

/// Extracts the executable path from a Run-key command line (program only, never arguments).
fn command_exe(cmd: &str) -> crate::autoruns::SanitizedProgram {
    crate::autoruns::SanitizedProgram::from_command(&expand_env(cmd.trim()))
}

fn risky_location(pl: &str) -> Option<&'static str> {
    if pl.contains(r"\downloads\") {
        Some("Downloads folder")
    } else if pl.contains(r"\temp\") || pl.contains(r"\appdata\local\temp") {
        Some("a Temp folder")
    } else {
        None
    }
}

fn in_appdata(pl: &str) -> bool {
    pl.contains(r"\appdata\")
}

fn sig_word(s: Sig) -> &'static str {
    match s {
        Sig::Signed => "signed",
        Sig::Unsigned => "unsigned",
        Sig::Invalid => "signature not trusted",
        Sig::Unknown => "signature not checked",
    }
}

// ---------------------------------------------------------------------------------------------
// Win32 wrappers
// ---------------------------------------------------------------------------------------------

pub fn is_admin() -> bool {
    // SAFETY: standard token query; the handle is closed before returning.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast::<c_void>()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

fn verify_signature(path: &str) -> Sig {
    if !safety::is_plain_local_path(path) || !std::path::Path::new(path).is_file() {
        return Sig::Unknown;
    }
    let w = wide(path);
    // SAFETY: the structs are zero-initialised then filled as WinVerifyTrust documents;
    // `w` and `file` outlive both calls; the state is closed afterwards.
    unsafe {
        let mut file: WINTRUST_FILE_INFO = std::mem::zeroed();
        file.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = PCWSTR(w.as_ptr());
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let hwnd = HWND::default();
        let r = WinVerifyTrust(hwnd, &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(hwnd, &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        // 0x80096010 (TRUST_E_BAD_DIGEST: file changed after signing) used to be reported as
        // "unknown"; the shared classifier treats it as invalid.
        match safety::classify_wintrust(r as u32) {
            safety::FileSig::Signed | safety::FileSig::SignedCatalog => Sig::Signed,
            safety::FileSig::Unsigned => Sig::Unsigned,
            safety::FileSig::Invalid => Sig::Invalid,
            safety::FileSig::Unknown | safety::FileSig::NotChecked => Sig::Unknown,
        }
    }
}

struct Listener {
    proto: &'static str,
    addr: String,
    port: u16,
    pid: u32,
    external: bool,
}

fn port_of(raw: u32) -> u16 {
    u16::from_be((raw & 0xFFFF) as u16)
}

fn tcp_listeners() -> Vec<Listener> {
    let mut out = Vec::new();
    for family in [AF_INET.0 as u32, AF_INET6.0 as u32] {
        let mut size = 0u32;
        // SAFETY: a null buffer only asks for the required size.
        unsafe {
            let _ = GetExtendedTcpTable(None, &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0);
        }
        for _ in 0..3 {
            let mut buf = vec![0u32; (size as usize).div_ceil(4) + 64];
            let mut sz = (buf.len() * 4) as u32;
            // SAFETY: `buf` is valid for `sz` bytes.
            let r = unsafe { GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut sz, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) };
            if r == 0 {
                // SAFETY: the API filled `buf` with a table of the requested family.
                unsafe {
                    if family == AF_INET.0 as u32 {
                        let t = buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
                        let rows = std::ptr::addr_of!((*t).table).cast::<MIB_TCPROW_OWNER_PID>();
                        // Never read past the buffer, whatever the header claims.
                        let cap = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
                        for i in 0..((*t).dwNumEntries as usize).min(cap) {
                            let row = rows.add(i).read_unaligned();
                            let b = row.dwLocalAddr.to_ne_bytes();
                            out.push(Listener {
                                proto: "TCP",
                                addr: format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]),
                                port: port_of(row.dwLocalPort),
                                pid: row.dwOwningPid,
                                external: b[0] != 127,
                            });
                        }
                    } else {
                        let t = buf.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
                        let rows = std::ptr::addr_of!((*t).table).cast::<MIB_TCP6ROW_OWNER_PID>();
                        let cap = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
                        for i in 0..((*t).dwNumEntries as usize).min(cap) {
                            let row = rows.add(i).read_unaligned();
                            let a = row.ucLocalAddr;
                            let any = a.iter().all(|&x| x == 0);
                            let loopback = a[..15].iter().all(|&x| x == 0) && a[15] == 1;
                            out.push(Listener {
                                proto: "TCP6",
                                addr: if any {
                                    "::".to_owned()
                                } else if loopback {
                                    "::1".to_owned()
                                } else {
                                    std::net::Ipv6Addr::from(a).to_string()
                                },
                                port: port_of(row.dwLocalPort),
                                pid: row.dwOwningPid,
                                external: !loopback,
                            });
                        }
                    }
                }
                break;
            } else if r == 122 {
                size = sz;
            } else {
                break;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Individual checks
// ---------------------------------------------------------------------------------------------

fn check_defender(_: &Ctx) -> Check {
    let script = "$ErrorActionPreference='Stop'; $s=Get-MpComputerStatus; \
        'RTP='+$s.RealTimeProtectionEnabled; 'AV='+$s.AntivirusEnabled; \
        'AGE='+$s.AntivirusSignatureAge; 'TAMPER='+$s.IsTamperProtected";
    let uri = "ms-settings:windowsdefender";
    match powershell(script, 30) {
        Err(e) => Check::new(
            Status::Warn,
            "Could not read Microsoft Defender status. Another antivirus may be managing protection, \
             or Defender is unavailable to this account.",
        )
        .detail(Sev::Info, e)
        .action("Open Windows Security", uri),
        Ok(out) => {
            let m = kv(&out);
            let on = |k: &str| m.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
            let age: Option<u32> = m.get("AGE").and_then(|v| v.parse().ok());
            let age_txt = age.map_or("unknown".to_owned(), |a| format!("{a} day(s) old"));
            let mut c = if !on("AV") || !on("RTP") {
                Check::new(Status::Fail, "Real-time protection is OFF. Turn it on in Windows Security.")
            } else {
                match age {
                    Some(a) if a <= 3 => Check::new(Status::Pass, format!("Real-time protection is on; signatures are {age_txt}.")),
                    Some(a) if a <= 7 => Check::new(
                        Status::Warn,
                        format!("Real-time protection is on, but signatures are {age_txt}. Run a definition update."),
                    ),
                    Some(_) => Check::new(Status::Fail, format!("Signatures are {age_txt}. Update Defender definitions.")),
                    None => Check::new(Status::Warn, "Real-time protection is on; signature age could not be read."),
                }
            };
            c = c
                .detail(Sev::Info, format!("Antivirus enabled: {}", if on("AV") { "yes" } else { "no" }))
                .detail(Sev::Info, format!("Real-time protection: {}", if on("RTP") { "on" } else { "off" }))
                .detail(Sev::Info, format!("Signature age: {age_txt}"));
            if let Some(t) = m.get("TAMPER") {
                c = c.detail(Sev::Info, format!("Tamper protection: {}", if t.eq_ignore_ascii_case("true") { "on" } else { "off" }));
            }
            c.action("Open Windows Security", uri)
        }
    }
}

fn check_firewall(_: &Ctx) -> Check {
    let profiles = [("Domain", "DomainProfile"), ("Private", "StandardProfile"), ("Public", "PublicProfile")];
    let mut c = Check::new(Status::Pass, "");
    let (mut off, mut unknown) = (Vec::new(), 0);
    for (label, key) in profiles {
        let path = format!(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\{key}");
        match winreg::read_dword(Root::Hklm, &path, "EnableFirewall") {
            Some(1) => c = c.detail(Sev::Info, format!("{label} profile: on")),
            Some(_) => {
                off.push(label);
                c = c.detail(Sev::Bad, format!("{label} profile: OFF"));
            }
            None => {
                unknown += 1;
                c = c.detail(Sev::Warn, format!("{label} profile: unknown"));
            }
        }
    }
    if !off.is_empty() {
        c.status = Status::Fail;
        c.summary = format!("Firewall is off for: {}.", off.join(", "));
    } else if unknown > 0 {
        c.status = Status::Warn;
        c.summary = "Some firewall profiles could not be read.".to_owned();
    } else {
        c.summary = "Firewall is on for Domain, Private and Public profiles.".to_owned();
    }
    c.action("Open Firewall settings", "windowsdefender://network/")
}

fn check_uac(_: &Ctx) -> Check {
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
    let lua = winreg::read_dword(Root::Hklm, key, "EnableLUA");
    let consent = winreg::read_dword(Root::Hklm, key, "ConsentPromptBehaviorAdmin");
    let secure = winreg::read_dword(Root::Hklm, key, "PromptOnSecureDesktop");
    let action = ("Open UAC settings", "UserAccountControlSettings.exe");
    let c = match (lua, consent, secure) {
        (Some(0), ..) => Check::new(Status::Fail, "UAC is disabled. Programs can run with admin rights without a prompt."),
        (None, ..) => Check::new(Status::Warn, "UAC state could not be read."),
        (Some(_), Some(0), _) => Check::new(Status::Fail, "UAC is on but set to never notify (admin actions are not prompted)."),
        (Some(_), Some(2), _) => Check::new(Status::Pass, "UAC is on: always notify (highest level)."),
        (Some(_), Some(5) | None, Some(0)) => Check::new(Status::Warn, "UAC is on, but prompts do not dim the secure desktop."),
        (Some(_), Some(5) | None, _) => Check::new(Status::Pass, "UAC is on: notify when apps change the PC (default level)."),
        (Some(_), Some(n), _) => Check::new(Status::Warn, format!("UAC is on with a non-default prompt behaviour ({n}).")),
    };
    c.detail(Sev::Info, format!("EnableLUA = {}", lua.map_or("n/a".into(), |v| v.to_string())))
        .detail(Sev::Info, format!("ConsentPromptBehaviorAdmin = {}", consent.map_or("n/a".into(), |v| v.to_string())))
        .detail(Sev::Info, format!("PromptOnSecureDesktop = {}", secure.map_or("n/a".into(), |v| v.to_string())))
        .action(action.0, action.1)
}

fn check_updates(_: &Ctx) -> Check {
    let uri = "ms-settings:windowsupdate";
    let au = r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update";
    let mut last = winreg::read_string(Root::Hklm, &format!(r"{au}\Results\Install"), "LastSuccessTime");
    let mut source = "registry";
    if last.as_deref().and_then(parse_utc).is_none() {
        let script = "$s=New-Object -ComObject Microsoft.Update.Session; \
            $h=$s.CreateUpdateSearcher().QueryHistory(0,50) | Where-Object { $_.ResultCode -eq 2 } | Select-Object -First 1; \
            if($h){ 'LAST='+$h.Date.ToUniversalTime().ToString('yyyy-MM-dd HH:mm:ss',[Globalization.CultureInfo]::InvariantCulture) } else { 'LAST=none' }";
        last = powershell(script, 30).ok().and_then(|o| kv(&o).get("LAST").cloned());
        source = "update history";
    }
    let reboot = winreg::key_exists(Root::Hklm, &format!(r"{au}\RebootRequired"))
        || winreg::key_exists(Root::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending");
    let age = last.as_deref().and_then(parse_utc).map(days_since);
    let mut c = match age {
        Some(d) if d <= 30 => Check::new(Status::Pass, format!("Last successful update install was {d} day(s) ago.")),
        Some(d) if d <= 90 => Check::new(Status::Warn, format!("Last successful update install was {d} days ago. Check for updates.")),
        Some(d) => {
            Check::new(Status::Fail, format!("Last successful update install was {d} days ago. The PC is likely missing security fixes."))
        }
        None => Check::new(Status::Warn, "Could not determine when updates were last installed."),
    };
    if let Some(l) = &last {
        c = c.detail(Sev::Info, format!("Last install (UTC, from {source}): {l}"));
    }
    if reboot {
        c.summary.push_str(" A restart is pending.");
        if c.status == Status::Pass {
            c.status = Status::Warn;
        }
        c = c.detail(Sev::Warn, "Restart required to finish installing updates.");
    } else {
        c = c.detail(Sev::Info, "No pending restart detected.");
    }
    c.action("Open Windows Update", uri)
}

fn check_bitlocker(ctx: &Ctx) -> Check {
    // The system drive comes from the Windows directory, not from an environment variable.
    let root = crate::cmd::system_root();
    let drive = root.get(..2).filter(|d| safety::valid_drive(d)).unwrap_or("C:").to_owned();
    let uri = "ms-settings:deviceencryption";
    let need_admin = "Could not read BitLocker status. Run Procwell as administrator to check it.";
    match run_hidden(&system_exe("manage-bde.exe"), &["-status", &drive], Duration::from_secs(20)) {
        Err(e) => {
            let mut c = Check::new(
                Status::Warn,
                if ctx.admin { "BitLocker status is unavailable on this edition or could not be run." } else { need_admin },
            );
            c = c.detail(Sev::Info, e);
            c.action("Open device encryption", uri)
        }
        Ok((out, _)) => {
            let l = out.to_ascii_lowercase();
            let c = if l.contains("protection on") {
                Check::new(Status::Pass, format!("BitLocker protection is on for {drive}."))
            } else if l.contains("protection off") {
                Check::new(Status::Warn, format!("{drive} is not protected by BitLocker. Lost or stolen devices expose its data."))
            } else {
                Check::new(
                    Status::Warn,
                    if ctx.admin {
                        "BitLocker status could not be determined (unsupported edition or non-English output)."
                    } else {
                        need_admin
                    },
                )
            };
            let c = out
                .lines()
                .map(str::trim)
                .filter(|l| {
                    let l = l.to_ascii_lowercase();
                    l.starts_with("conversion status") || l.starts_with("protection status") || l.starts_with("percentage encrypted")
                })
                .fold(c, |c, l| c.detail(Sev::Info, l));
            c.action("Open device encryption", uri)
        }
    }
}

fn check_rdp(_: &Ctx) -> Check {
    let ts = r"SYSTEM\CurrentControlSet\Control\Terminal Server";
    let deny = winreg::read_dword(Root::Hklm, ts, "fDenyTSConnections");
    let nla = winreg::read_dword(Root::Hklm, &format!(r"{ts}\WinStations\RDP-Tcp"), "UserAuthentication");
    let c = match deny {
        Some(1) => Check::new(Status::Pass, "Remote Desktop connections are disabled."),
        Some(0) if nla == Some(0) => Check::new(Status::Fail, "Remote Desktop is enabled WITHOUT Network Level Authentication."),
        Some(0) => Check::new(Status::Warn, "Remote Desktop is enabled. Disable it if you do not use it."),
        _ => Check::new(Status::Warn, "Remote Desktop state could not be read."),
    };
    c.detail(
        Sev::Info,
        format!(
            "Network Level Authentication: {}",
            match nla {
                Some(1) => "required",
                Some(0) => "NOT required",
                _ => "unknown",
            }
        ),
    )
    .action("Open Remote Desktop settings", "ms-settings:remotedesktop")
}

fn check_smb1(_: &Ctx) -> Check {
    let smb1 = winreg::read_dword(Root::Hklm, r"SYSTEM\CurrentControlSet\Services\LanmanServer\Parameters", "SMB1");
    let drv = r"SYSTEM\CurrentControlSet\Services\mrxsmb10";
    let c = match smb1 {
        Some(1) => Check::new(Status::Fail, "SMBv1 server is enabled. This legacy protocol is exploitable (e.g. WannaCry)."),
        Some(0) => Check::new(Status::Pass, "SMBv1 server is disabled."),
        _ if !winreg::key_exists(Root::Hklm, drv) => Check::new(Status::Pass, "The SMBv1 driver is not installed."),
        _ if winreg::read_dword(Root::Hklm, drv, "Start") == Some(4) => Check::new(Status::Pass, "The SMBv1 client driver is disabled."),
        _ => Check::new(Status::Warn, "SMBv1 is not explicitly disabled. Check Windows Features."),
    };
    c.action("Open optional features", "ms-settings:optionalfeatures")
}

fn check_guest(_: &Ctx) -> Check {
    let script = "$a=Get-CimInstance Win32_UserAccount -Filter 'LocalAccount=True' | Where-Object { $_.SID -like '*-501' }; \
        if($a){ 'DISABLED='+$a.Disabled } else { 'DISABLED=missing' }";
    let uri = "ms-settings:otherusers";
    match powershell(script, 30).map(|o| kv(&o)) {
        Ok(m) => match m.get("DISABLED").map(String::as_str) {
            Some(v) if v.eq_ignore_ascii_case("true") => Check::new(Status::Pass, "The built-in Guest account is disabled."),
            Some(v) if v.eq_ignore_ascii_case("false") => Check::new(Status::Fail, "The built-in Guest account is ENABLED."),
            Some("missing") => Check::new(Status::Pass, "No built-in Guest account was found."),
            _ => Check::new(Status::Warn, "Guest account state could not be read."),
        },
        Err(e) => Check::new(Status::Warn, "Guest account state could not be read.").detail(Sev::Info, e),
    }
    .action("Open other users", uri)
}

struct RawItem {
    source: String,
    name: String,
    command: String,
}

fn raw_startup_items() -> Vec<RawItem> {
    let mut items = Vec::new();
    let run = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let once = r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce";
    let wow = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    for (root, key, label) in [
        (Root::Hkcu, run, "Run"),
        (Root::Hkcu, once, "RunOnce"),
        (Root::Hklm, run, "Run"),
        (Root::Hklm, once, "RunOnce"),
        (Root::Hklm, wow, "Run (32-bit)"),
    ] {
        for (name, command) in winreg::enum_string_values(root, key) {
            items.push(RawItem { source: format!("{} {label}", root.label()), name, command });
        }
    }
    let folders = [
        ("User Startup folder", crate::cmd::trusted_var("appdata").map(|p| format!(r"{p}\Microsoft\Windows\Start Menu\Programs\Startup"))),
        (
            "All-users Startup folder",
            crate::cmd::trusted_var("programdata").map(|p| format!(r"{p}\Microsoft\Windows\Start Menu\Programs\StartUp")),
        ),
    ];
    for (label, dir) in folders {
        let Some(dir) = dir else { continue };
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                items.push(RawItem { source: label.to_owned(), name, command: e.path().display().to_string() });
            }
        }
    }

    items
}

/// The startup programs for the MCP server: where they start from and the program path.
pub fn startup_items() -> Vec<crate::security::StartupItem> {
    raw_startup_items()
        .into_iter()
        .map(|i| crate::security::StartupItem { source: i.source, name: i.name, program: command_exe(&i.command) })
        .collect()
}

fn check_startup(ctx: &Ctx) -> Check {
    let items = raw_startup_items();
    let mut c = Check::new(Status::Pass, "");
    let (mut warn, mut bad) = (0, 0);
    for it in &items {
        // Always the shared sanitizer — never copy the raw Run command (arguments / .lnk extras).
        let mut exe = command_exe(&it.command);
        if !exe.contains('\\') && !exe.contains(':') {
            let cand = format!("{}system32\\{exe}", ctx.win_dir);
            if safety::is_plain_local_path(&cand) && std::path::Path::new(&cand).is_file() {
                exe = crate::autoruns::SanitizedProgram::from_existing_file(cand);
            }
        }
        let pl = exe.to_ascii_lowercase();
        // Only plain local paths are ever touched; a UNC path would contact a remote server.
        let plain = safety::is_plain_local_path(exe.as_str());
        let exists = plain && std::path::Path::new(exe.as_str()).exists();
        let (sev, note) = if exe.is_empty() || exe.as_str() == crate::autoruns::UNRESOLVED_PROGRAM {
            (Sev::Warn, "could not parse command".to_owned())
        } else if exe.as_str().starts_with(crate::autoruns::MISSING_PROGRAM) {
            (Sev::Warn, "file not found".to_owned())
        } else if !plain {
            (Sev::Warn, "not a plain local path (network, relative or special path); not checked".to_owned())
        } else if !exists {
            (Sev::Warn, "file not found".to_owned())
        } else if ctx.in_windows(&pl) {
            (Sev::Info, "Windows component".to_owned())
        } else {
            let s = ctx.sig(exe.as_str());
            let loc = risky_location(&pl);
            match (loc, s) {
                (Some(l), Sig::Unsigned | Sig::Invalid) => (Sev::Bad, format!("{}, runs from {l}", sig_word(s))),
                (Some(l), _) => (Sev::Warn, format!("{}, runs from {l}", sig_word(s))),
                (None, Sig::Unsigned | Sig::Invalid) if in_appdata(&pl) => (Sev::Warn, format!("{}, in AppData", sig_word(s))),
                (None, s) => (Sev::Info, sig_word(s).to_owned()),
            }
        };
        match sev {
            Sev::Warn => warn += 1,
            Sev::Bad => bad += 1,
            Sev::Info => {}
        }
        // Never fall back to the raw command (arguments). Empty program → show the entry name only.
        let shown = if exe.is_empty() { it.name.as_str() } else { exe.as_str() };
        c = c.detail(sev, format!("[{}] {} - {} ({note})", it.source, it.name, shown));
    }
    c.details.sort_by_key(|d| std::cmp::Reverse(d.sev as u8));
    if bad > 0 {
        c.status = Status::Fail;
    } else if warn > 0 {
        c.status = Status::Warn;
    }
    c.summary = if items.is_empty() {
        "No startup programs found in the Run keys or Startup folders.".to_owned()
    } else if bad + warn == 0 {
        format!("{} startup item(s); none look suspicious.", items.len())
    } else {
        format!("{} startup item(s); {} need attention (missing, unsigned, or in Temp/AppData).", items.len(), bad + warn)
    };
    c.action("Open startup apps", "ms-settings:startupapps")
}

const SYSTEM_NAMES: &[&str] = &[
    "svchost",
    "csrss",
    "lsass",
    "services",
    "smss",
    "wininit",
    "winlogon",
    "spoolsv",
    "taskhostw",
    "conhost",
    "dllhost",
    "runtimebroker",
    "sihost",
    "ctfmon",
    "searchindexer",
    "explorer",
];

fn lookalike(stem: &str) -> Option<&'static str> {
    SYSTEM_NAMES.iter().copied().find(|&known| {
        if stem == known || stem.len() < 5 {
            return false;
        }
        let (mut a, mut b): (Vec<char>, Vec<char>) = (stem.chars().collect(), known.chars().collect());
        let one_edit = a.len().abs_diff(b.len()) <= 1 && {
            let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
            (0..long.len()).any(|skip| {
                let l: Vec<char> = long.iter().enumerate().filter(|(i, _)| *i != skip).map(|(_, c)| *c).collect();
                if short.len() == long.len() {
                    short.iter().zip(long.iter()).filter(|(x, y)| x != y).count() == 1
                } else {
                    l == *short
                }
            })
        };
        a.sort_unstable();
        b.sort_unstable();
        one_edit || a == b
    })
}

/// Returns a finding for a running program, if it looks suspicious.
fn classify(ctx: &Ctx, p: &ProcInfo) -> Option<(Sev, String)> {
    let path = p.path.as_deref()?;
    let pl = path.to_ascii_lowercase();
    let lname = p.name.to_ascii_lowercase();
    let stem = lname.trim_end_matches(".exe");
    if SYSTEM_NAMES.contains(&stem) {
        let ok = if stem == "explorer" {
            pl == format!("{}explorer.exe", ctx.win_dir)
        } else {
            safety::is_under(&pl, &format!("{}system32", ctx.win_dir)) || safety::is_under(&pl, &format!("{}syswow64", ctx.win_dir))
        };
        return (!ok).then(|| (Sev::Bad, format!("{} is running from {path}, not its Windows folder (possible impersonation)", p.name)));
    }
    if ctx.in_windows(&pl) {
        return None;
    }
    if let Some(known) = lookalike(stem) {
        return Some((Sev::Warn, format!("{} resembles the Windows process {known}.exe: {path}", p.name)));
    }
    let loc = risky_location(&pl);
    let sig = ctx.sig(path);
    let bad_sig = matches!(sig, Sig::Unsigned | Sig::Invalid);
    match loc {
        Some(l) if bad_sig => Some((Sev::Bad, format!("{} runs from {l} and is {}: {path}", p.name, sig_word(sig)))),
        Some(l) => Some((Sev::Warn, format!("{} runs from {l} ({}): {path}", p.name, sig_word(sig)))),
        None if bad_sig && in_appdata(&pl) => Some((Sev::Warn, format!("{} is {} and runs from AppData: {path}", p.name, sig_word(sig)))),
        None if bad_sig => Some((Sev::Info, format!("{} is {}: {path}", p.name, sig_word(sig)))),
        None => None,
    }
}

fn check_processes(ctx: &Ctx) -> Check {
    let mut groups: HashMap<String, (usize, usize)> = HashMap::new(); // path -> (first index, count)
    let (mut inspected, mut unknown) = (0, 0);
    for (i, p) in ctx.procs.iter().enumerate() {
        if p.pid == ctx.own_pid {
            continue;
        }
        match &p.path {
            Some(path) => {
                inspected += 1;
                groups.entry(path.to_ascii_lowercase()).or_insert((i, 0)).1 += 1;
            }
            None if p.pid > 4 => unknown += 1,
            None => {}
        }
    }
    let mut found = Vec::new();
    for &(i, n) in groups.values() {
        let p = &ctx.procs[i];
        if let Some((sev, text)) = classify(ctx, p) {
            found.push(Detail { text: if n > 1 { format!("{text} (x{n})") } else { text }, sev, pid: Some(p.pid) });
        }
    }
    found.sort_by(|a, b| (b.sev as u8).cmp(&(a.sev as u8)).then_with(|| a.text.cmp(&b.text)));
    let flagged = found.iter().filter(|d| d.sev != Sev::Info).count();
    let status = if found.iter().any(|d| d.sev == Sev::Bad) {
        Status::Fail
    } else if flagged > 0 {
        Status::Warn
    } else {
        Status::Pass
    };
    let mut summary = if flagged == 0 {
        format!("Inspected {inspected} running programs; nothing suspicious found.")
    } else {
        format!("Inspected {inspected} running programs; {flagged} look suspicious.")
    };
    if unknown > 0 {
        summary.push_str(&format!(
            " {unknown} could not be inspected{}.",
            if ctx.admin { "" } else { " (run as administrator for full coverage)" }
        ));
    }
    let mut c = Check::new(status, summary);
    c.details = found;
    c
}

const RISKY_PORTS: &[u16] = &[21, 23, 69, 513, 514, 1433, 3306, 3389, 5432, 5800, 5900, 5985, 5986, 6379, 9200, 27017];

fn check_ports(ctx: &Ctx) -> Check {
    let mut ls = tcp_listeners();
    ls.sort_by_key(|l| (std::cmp::Reverse(l.external), l.port, l.pid));
    ls.dedup_by(|a, b| a.port == b.port && a.pid == b.pid && a.proto == b.proto && a.addr == b.addr);
    if ls.is_empty() {
        return Check::new(Status::Warn, "Could not list listening ports.");
    }
    let by_pid: HashMap<u32, &ProcInfo> = ctx.procs.iter().map(|p| (p.pid, p)).collect();
    let external = ls.iter().filter(|l| l.external).count();
    let mut details = Vec::new();
    let (mut warn, mut bad) = (0, 0);
    for l in &ls {
        let owner = by_pid.get(&l.pid).copied();
        let who = owner.map_or(format!("PID {} (owner unknown)", l.pid), |p| format!("{} (PID {})", p.name, p.pid));
        let finding = owner.and_then(|p| classify(ctx, p)).filter(|f| f.0 != Sev::Info);
        let mut sev = Sev::Info;
        let mut why = String::new();
        if l.external {
            if finding.is_some() {
                sev = Sev::Bad;
                why = " - suspicious program listening for outside connections".to_owned();
            } else if RISKY_PORTS.contains(&l.port) {
                sev = Sev::Warn;
                why = " - commonly attacked service, reachable on all interfaces".to_owned();
            } else if let Some(p) = owner {
                if let Some(path) = &p.path {
                    let pl = path.to_ascii_lowercase();
                    if !ctx.in_windows(&pl) && ctx.sig(path) == Sig::Unsigned {
                        sev = Sev::Warn;
                        why = " - unsigned program reachable on all interfaces".to_owned();
                    }
                }
            }
        } else if finding.is_some() {
            sev = Sev::Warn;
            why = " - suspicious program (local only)".to_owned();
        }
        match sev {
            Sev::Bad => bad += 1,
            Sev::Warn => warn += 1,
            Sev::Info => {}
        }
        details.push(Detail {
            text: format!("{} {}:{}  {}{}{}", l.proto, l.addr, l.port, who, if l.external { "" } else { "  [local only]" }, why),
            sev,
            pid: owner.map(|p| p.pid),
        });
    }
    details.sort_by_key(|d| std::cmp::Reverse(d.sev as u8));
    details.truncate(120);
    let status = if bad > 0 {
        Status::Fail
    } else if warn > 0 {
        Status::Warn
    } else {
        Status::Pass
    };
    let mut summary = format!(
        "{} listening TCP port(s); {} bound to non-loopback addresses (reachable from other devices if the firewall allows).",
        ls.len(),
        external
    );
    if bad + warn > 0 {
        summary.push_str(&format!(" {} look unusual.", bad + warn));
    }
    if !ctx.admin {
        summary.push_str(" Some owners may be hidden without administrator rights.");
    }
    let mut c = Check::new(status, summary);
    c.details = details;
    c.action("Open Firewall settings", "windowsdefender://network/")
}
