//! Windows side of Duplicate apps (v0.9.2). Everything here runs on worker threads and only reads,
//! except `run_uninstaller` (the program's own uninstaller), `remove_msix` (the package manager)
//! and `restore_point` (System Restore). No file is ever deleted by this app.
//!
//! Sources: the three `Uninstall` registry views (HKLM 64-bit, HKLM WOW6432Node, HKCU), Store
//! packages for the current user from `Windows.Management.Deployment.PackageManager` (read-only
//! listing), and, as usage evidence, running processes, `Run` keys, the user's default apps per
//! file type, and Prefetch file dates (administrator only).

// Unsafe is needed here: WinRT/COM initialisation and loading SRSetRestorePointW from srclient.dll have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PCSTR};
use windows::ApplicationModel::PackageSignatureKind;
use windows::Management::Deployment::PackageManager;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use crate::cmd::{now_unix, system_exe, system_root};
use crate::dupes::*;
use crate::safety::{self, clip_text, UninstallPlan};
use crate::winreg::{self, Root};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
/// How long one uninstaller may run before the app stops waiting for it.
const UNINSTALL_WAIT: Duration = Duration::from_secs(30 * 60);
/// How long the entry may take to disappear after the uninstaller exits (helpers, installers that hand over).
const GONE_WAIT: Duration = Duration::from_secs(90);

pub fn is_admin() -> bool {
    crate::sec_win::is_admin()
}

/// `%LocalAppData%\Windows Toolbox\duplicate-apps-audit.log`.
pub fn audit_path() -> std::path::PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
    match crate::cmd::known_folder(&FOLDERID_LocalAppData) {
        Some(s) => std::path::PathBuf::from(s).join("Windows Toolbox").join("duplicate-apps-audit.log"),
        None => crate::cmd::app_config_dir().join("duplicate-apps-audit.log"),
    }
}

// ---------------------------------------------------------------------------------------------
// Reading installed apps
// ---------------------------------------------------------------------------------------------

struct Raw {
    entries: Vec<AppEntry>,
    /// Entry id -> the program named by `DisplayIcon` (the best hint for "which exe is this app").
    icons: HashMap<String, String>,
}

fn read_registry() -> Raw {
    let mut entries = Vec::new();
    let mut icons = HashMap::new();
    for (machine, wow, base) in [(true, false, UNINSTALL), (true, true, UNINSTALL32), (false, false, UNINSTALL), (false, true, UNINSTALL32)]
    {
        let root = if machine { Root::Hklm } else { Root::Hkcu };
        for sub in winreg::enum_subkeys(root, base) {
            if entries.len() >= MAX_ENTRIES {
                break;
            }
            let key = format!(r"{base}\{sub}");
            let s = |v: &str| clip_text(winreg::read_string(root, &key, v).unwrap_or_default().trim(), 300);
            let name = s("DisplayName");
            if name.is_empty()
                || !s("ParentKeyName").is_empty()
                || matches!(s("ReleaseType").as_str(), "Update" | "Hotfix" | "Security Update" | "Service Pack")
            {
                continue;
            }
            let cmd = |v: &str| {
                winreg::read_string(root, &key, v).map(|u| u.trim().to_owned()).filter(|u| !u.is_empty() && u.len() <= safety::MAX_URL)
            };
            let date = s("InstallDate");
            let id = AppEntry::registry_id(machine, &key);
            if let Some(icon) = winreg::read_string(root, &key, "DisplayIcon") {
                // `"C:\path\app.exe",0` or `C:\path\app.exe,-3`
                let path = icon.trim().trim_start_matches('"');
                let path = path.split(['"', ',']).next().unwrap_or("").trim().to_owned();
                if safety::is_plain_local_path(&path) && path.to_ascii_lowercase().ends_with(".exe") {
                    icons.insert(id.clone(), path);
                }
            }
            entries.push(AppEntry {
                arch: detect_arch(&name, wow),
                scope: if machine { Scope::Machine } else { Scope::User },
                source: Source::Registry { machine, key: key.clone() },
                install_location: s("InstallLocation").trim_matches('"').to_owned(),
                installed: if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
                    format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8])
                } else {
                    String::new()
                },
                size_kb: winreg::read_dword(root, &key, "EstimatedSize").map(u64::from).filter(|v| *v > 0),
                uninstall: cmd("UninstallString"),
                quiet_uninstall: cmd("QuietUninstallString"),
                system_component: winreg::read_dword(root, &key, "SystemComponent") == Some(1),
                no_remove: winreg::read_dword(root, &key, "NoRemove") == Some(1),
                version: s("DisplayVersion"),
                publisher: s("Publisher"),
                name,
                id,
            });
        }
    }
    Raw { entries, icons }
}

pub(crate) fn init_winrt() {
    // SAFETY: plain COM initialisation for this worker thread; "already initialised in another
    // mode" is fine, the calls below work in either apartment.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Store / MSIX packages installed for the current user (read-only).
fn read_store() -> Result<Vec<AppEntry>, String> {
    init_winrt();
    let pm = PackageManager::new().map_err(|e| e.message())?;
    let list = pm.FindPackagesByUserSecurityId(&HSTRING::new()).map_err(|e| e.message())?;
    let mut out = Vec::new();
    for pkg in list {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        if pkg.IsFramework().unwrap_or(false) || pkg.IsResourcePackage().unwrap_or(false) {
            continue;
        }
        let Ok(id) = pkg.Id() else { continue };
        let (Ok(full), Ok(name)) = (id.FullName(), id.Name()) else { continue };
        let (full, name) = (full.to_string(), name.to_string());
        let lname = name.to_ascii_lowercase();
        if lname.starts_with("microsoft.vclibs")
            || lname.starts_with("microsoft.net.")
            || lname.starts_with("microsoft.ui.xaml")
            || lname.starts_with("microsoft.windows.")
            || lname.starts_with("windows.")
        {
            continue;
        }
        let display = pkg
            .DisplayName()
            .map(|h| h.to_string())
            .ok()
            .filter(|d| !d.trim().is_empty() && !d.starts_with("ms-resource:"))
            .unwrap_or_else(|| name.clone());
        let publisher = pkg
            .PublisherDisplayName()
            .map(|h| h.to_string())
            .ok()
            .filter(|p| !p.trim().is_empty() && !p.starts_with("ms-resource:"))
            .or_else(|| id.Publisher().ok().map(|h| h.to_string()))
            .unwrap_or_default();
        let v = id.Version().map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision)).unwrap_or_default();
        let arch = id.Architecture().map_or(Arch::Unknown, |a| match a.0 {
            0 | 14 => Arch::X86,
            12 => Arch::Arm64,
            9 => Arch::X64,
            11 => Arch::Neutral,
            _ => Arch::Unknown,
        });
        out.push(AppEntry {
            id: AppEntry::msix_id(&full),
            name: clip_text(&display, 300),
            version: v,
            publisher: clip_text(&publisher, 300),
            arch,
            scope: Scope::Store,
            source: Source::Msix { full_name: full },
            install_location: pkg.InstalledPath().map(|h| h.to_string()).unwrap_or_default(),
            installed: String::new(),
            size_kb: None,
            uninstall: None,
            quiet_uninstall: None,
            system_component: pkg.SignatureKind().is_ok_and(|k| k == PackageSignatureKind::System),
            no_remove: false,
        });
    }
    Ok(out)
}

fn store_has(full_name: &str) -> bool {
    read_store().map(|v| v.iter().any(|e| e.id == AppEntry::msix_id(full_name))).unwrap_or(true)
}

// ---------------------------------------------------------------------------------------------
// Usage evidence
// ---------------------------------------------------------------------------------------------

fn lower_dir(loc: &str) -> Option<String> {
    let l = loc.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    (safety::is_plain_local_path(l) && l.len() > 6).then(|| format!("{}\\", l.replace('/', "\\").to_ascii_lowercase()))
}

fn running_images() -> Vec<String> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut sys) = System::new() else { return Vec::new() };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet));
    sys.processes().values().filter_map(|p| p.exe().map(|e| e.display().to_string().to_ascii_lowercase())).collect()
}

fn startup_commands() -> Vec<String> {
    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const RUN32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    let mut v = Vec::new();
    for (root, key) in [(Root::Hklm, RUN), (Root::Hklm, RUN32), (Root::Hkcu, RUN)] {
        v.extend(winreg::enum_string_values(root, key).into_iter().map(|(_, d)| d.to_ascii_lowercase()));
    }
    v
}

/// The programs the current user's default apps point at (one per file type they have chosen).
fn association_commands() -> Vec<String> {
    const EXTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
    let mut v = Vec::new();
    for ext in winreg::enum_subkeys(Root::Hkcu, EXTS).into_iter().take(1_000) {
        let Some(prog) = winreg::read_string(Root::Hkcu, &format!(r"{EXTS}\{ext}\UserChoice"), "ProgId") else { continue };
        if prog.is_empty() || prog.len() > 200 || prog.contains(['\\', '/']) {
            continue;
        }
        let sub = format!(r"{prog}\shell\open\command");
        let cmd = winreg::read_string(Root::Hkcu, &format!(r"Software\Classes\{sub}"), "")
            .or_else(|| winreg::read_string(Root::Hklm, &format!(r"SOFTWARE\Classes\{sub}"), ""));
        if let Some(c) = cmd {
            v.push(c.to_ascii_lowercase());
        }
    }
    v
}

fn unix_of(t: SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Newest Prefetch file per program name (`NAME.EXE-1A2B3C4D.pf`). Only readable as administrator.
fn prefetch() -> Option<HashMap<String, i64>> {
    let dir = Path::new(&system_root()).join("Prefetch");
    let rd = std::fs::read_dir(dir).ok()?;
    let mut map: HashMap<String, i64> = HashMap::new();
    for e in rd.flatten().take(10_000) {
        let name = e.file_name().to_string_lossy().to_ascii_uppercase();
        let Some(stem) = name.strip_suffix(".PF") else { continue };
        let Some((exe, _hash)) = stem.rsplit_once('-') else { continue };
        let Some(t) = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(unix_of) else { continue };
        let slot = map.entry(exe.to_owned()).or_insert(t);
        *slot = (*slot).max(t);
    }
    Some(map)
}

/// File names of the app's own programs: the `DisplayIcon` exe and the top-level exes of its folder.
fn program_names(dir: &str, icon: Option<&String>) -> Vec<(String, Option<i64>)> {
    let mut out = Vec::new();
    if let Some(i) = icon {
        let m = std::fs::metadata(i).ok().and_then(|m| m.modified().ok()).and_then(unix_of);
        out.push((safety::file_name(i).to_ascii_uppercase(), m));
    }
    let dir = dir.trim_end_matches('\\');
    if safety::is_plain_local_path(dir) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten().take(300) {
                let n = e.file_name().to_string_lossy().to_ascii_uppercase();
                let skip = n.starts_with("UNINS") || n.starts_with("UNINSTALL") || n.contains("CRASH") || n.contains("SETUP");
                if n.ends_with(".EXE") && !skip && e.file_type().is_ok_and(|t| t.is_file()) {
                    out.push((n, e.metadata().ok().and_then(|m| m.modified().ok()).and_then(unix_of)));
                }
            }
        }
    }
    out
}

fn collect_usage(entries: &[AppEntry], icons: &HashMap<String, String>, notes: &mut Vec<String>) -> (HashMap<String, Usage>, bool) {
    let running = running_images();
    let startup = startup_commands();
    let assoc = association_commands();
    let pf = prefetch();
    if pf.is_none() {
        notes.push("Last-run dates are not available: Windows only lets administrators read the Prefetch folder. Choices rest on versions, running programs, startup entries and default apps. Restart Windows Toolbox as administrator for dates.".to_owned());
    }
    let mut map = HashMap::new();
    for e in entries {
        let dir = if e.install_location.trim().is_empty() {
            icons.get(&e.id).and_then(|i| Path::new(i).parent().map(|p| p.display().to_string())).unwrap_or_default()
        } else {
            e.install_location.clone()
        };
        let Some(d) = lower_dir(&dir) else { continue };
        let mut u = Usage {
            running: running.iter().any(|p| p.starts_with(&d)),
            startup: startup.iter().any(|c| c.contains(&d)),
            association: assoc.iter().any(|c| c.contains(&d)),
            ..Usage::default()
        };
        let programs = program_names(&dir, icons.get(&e.id));
        if let Some(pf) = &pf {
            if let Some(t) = programs.iter().filter_map(|(n, _)| pf.get(n)).max() {
                u.last_used = Some(*t);
                u.last_used_from = Some(UsedFrom::Prefetch);
            }
        }
        if u.last_used.is_none() {
            if let Some(t) = programs.iter().filter_map(|(_, m)| *m).max() {
                u.last_used = Some(t);
                u.last_used_from = Some(UsedFrom::ExeModified);
            }
        }
        map.insert(e.id.clone(), u);
    }
    (map, pf.is_some())
}

/// Bounded folder size in KB (no links followed, at most 20,000 files).
fn folder_kb(dir: &str) -> Option<u64> {
    if !safety::is_plain_local_path(dir) {
        return None;
    }
    let (mut bytes, mut files) = (0u64, 0usize);
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            files += 1;
            if files > 20_000 {
                return Some(bytes / 1024);
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                bytes += m.len();
            }
        }
    }
    Some(bytes / 1024)
}

// ---------------------------------------------------------------------------------------------
// Scan
// ---------------------------------------------------------------------------------------------

pub fn scan() -> Result<Scanned, String> {
    let mut notes = Vec::new();
    let Raw { mut entries, icons } = read_registry();
    match read_store() {
        Ok(v) => entries.extend(v),
        Err(e) => notes.push(format!("Store apps could not be listed ({e}); only classic installs are compared.")),
    }
    // Sizes for entries that have a twin but no recorded size.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for e in &entries {
        *seen.entry(normalize_name(&e.name)).or_default() += 1;
    }
    let mut measured = 0;
    for e in entries.iter_mut() {
        if e.size_kb.is_none()
            && measured < 60
            && seen.get(&normalize_name(&e.name)).is_some_and(|n| *n > 1)
            && !e.install_location.is_empty()
        {
            e.size_kb = folder_kb(e.install_location.trim_matches('"'));
            measured += 1;
        }
    }
    let (usage, prefetch) = collect_usage(&entries, &icons, &mut notes);
    let exe = std::env::current_exe().ok().map(|p| p.display().to_string());
    let count = entries.len();
    let groups = build_groups(entries, &usage, &Ctx { toolbox_exe: exe.as_deref(), now: now_unix() });
    Ok(Scanned { groups, notes, admin: is_admin(), prefetch, entries: count })
}

// ---------------------------------------------------------------------------------------------
// The Backend
// ---------------------------------------------------------------------------------------------

pub struct Sys;

impl Backend for Sys {
    fn scan(&self) -> Result<Vec<Group>, String> {
        scan().map(|s| s.groups)
    }

    fn is_admin(&self) -> bool {
        is_admin()
    }

    fn restore_point(&self, description: &str) -> Result<String, String> {
        restore_point(description)
    }

    fn plan(&self, e: &AppEntry) -> Result<UninstallPlan, String> {
        let replan =
            |cmd: &str| safety::plan_uninstall(cmd, &crate::cmd::trusted_roots(), &system_exe("msiexec.exe"), &crate::cmd::trusted_var);
        let first = plan_for(e, &crate::cmd::trusted_roots(), &system_exe("msiexec.exe"), &crate::cmd::trusted_var)?;
        // Open the program the way the launch will and judge the file it really is (links,
        // junctions and 8.3 names are resolved, then every check runs again).
        let file = crate::launch_win::open_locked(&first.exe)?;
        let mut plan = if safety::same_local_path(&file.final_path, &first.exe) {
            first
        } else {
            let real = UninstallPlan { exe: file.final_path.clone(), ..first.clone() };
            let mut again = replan(&real.command_line())?;
            again.args = first.args.clone();
            again.warnings.extend(first.warnings.iter().cloned());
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

    fn run_uninstaller(&self, plan: &UninstallPlan) -> Result<u32, String> {
        crate::launch_win::launch_uninstaller_wait(plan, Some(UNINSTALL_WAIT))?
            .ok_or_else(|| "the uninstaller started but its result could not be read".to_owned())
    }

    fn remove_msix(&self, full_name: &str) -> Result<(), String> {
        init_winrt();
        // Only a package that is installed for this user and has exactly this full name.
        if !store_has(full_name) {
            return Err("the package is not installed for this user".to_owned());
        }
        let pm = PackageManager::new().map_err(|e| e.message())?;
        let op = pm.RemovePackageAsync(&HSTRING::from(full_name)).map_err(|e| e.message())?;
        let result = op.join().map_err(|e| e.message())?;
        let code = result.ExtendedErrorCode().map(|c| c.0).unwrap_or(0);
        if code != 0 {
            let text = result.ErrorText().map(|t| t.to_string()).unwrap_or_default();
            return Err(format!("Windows could not remove the package (0x{:08X}) {}", code as u32, clip_text(&text, 300)));
        }
        Ok(())
    }

    fn gone(&self, e: &AppEntry) -> bool {
        let t0 = std::time::Instant::now();
        loop {
            let present = match &e.source {
                Source::Registry { machine, key } => winreg::key_exists(if *machine { Root::Hklm } else { Root::Hkcu }, key),
                Source::Msix { full_name } => store_has(full_name),
            };
            if !present {
                return true;
            }
            if t0.elapsed() >= GONE_WAIT {
                return false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn audit(&self, line: &str) {
        use std::io::Write;
        let path = audit_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line}");
        }
    }

    fn stamp(&self) -> String {
        crate::cmd::local_stamp(now_unix())
    }
}

// ---------------------------------------------------------------------------------------------
// System Restore
// ---------------------------------------------------------------------------------------------

/// `RESTOREPOINTINFOW` and `STATEMGRSTATUS` are declared with 1-byte packing in `srrestoreptapi.h`.
#[repr(C, packed(1))]
struct RestorePointInfoW {
    event_type: u32,
    point_type: u32,
    sequence: i64,
    description: [u16; 256],
}

#[repr(C, packed(1))]
struct StateMgrStatus {
    status: u32,
    sequence: i64,
}

type SrSetRestorePointW = unsafe extern "system" fn(*const RestorePointInfoW, *mut StateMgrStatus) -> i32;

const BEGIN_SYSTEM_CHANGE: u32 = 100;
const END_SYSTEM_CHANGE: u32 = 101;
const APPLICATION_UNINSTALL: u32 = 1;

fn sr_call(f: SrSetRestorePointW, event: u32, sequence: i64, text: &str) -> Result<i64, String> {
    let mut description = [0u16; 256];
    for (i, u) in text.encode_utf16().take(255).enumerate() {
        description[i] = u;
    }
    let info = RestorePointInfoW { event_type: event, point_type: APPLICATION_UNINSTALL, sequence, description };
    let mut st = StateMgrStatus { status: 0, sequence: 0 };
    // SAFETY: both structs have the documented layout (packed, sizes 528 and 12) and live for
    // the call; the function pointer was resolved from srclient.dll with this signature.
    let ok = unsafe { f(&info, &mut st) };
    let (status, seq) = (st.status, st.sequence);
    if ok == 0 {
        return Err(match status {
            1058 => "System Restore is turned off for this drive (Windows reported the service is disabled)".to_owned(),
            5 => "access denied: run Windows Toolbox as administrator to create restore points".to_owned(),
            s => format!("System Restore refused (error {s})"),
        });
    }
    Ok(seq)
}

fn restore_point(description: &str) -> Result<String, String> {
    if !is_admin() {
        return Err("creating a restore point needs administrator rights".to_owned());
    }
    // SAFETY: constant NUL-terminated names; System32 only.
    let module = unsafe { LoadLibraryExW(windows::core::w!("srclient.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|_| "System Restore is not available on this Windows edition".to_owned())?;
    // SAFETY: NUL-terminated constant name.
    let p = unsafe { GetProcAddress(module, PCSTR(c"SRSetRestorePointW".as_ptr().cast::<u8>())) }
        .ok_or("System Restore is not available on this Windows edition")?;
    // SAFETY: pointer-sized function pointer with the documented signature.
    let f = unsafe { std::mem::transmute_copy::<_, SrSetRestorePointW>(&p) };
    let seq = sr_call(f, BEGIN_SYSTEM_CHANGE, 0, description)?;
    let _ = sr_call(f, END_SYSTEM_CHANGE, seq, description);
    // Windows silently skips a new restore point when one was made in the last 24 hours (by
    // default), so look for ours before saying it exists.
    match restore_point_exists(seq) {
        Some(true) => Ok(format!("Restore point {seq} created")),
        Some(false) => Err("Windows did not create a new restore point (by default it creates at most one every 24 hours)".to_owned()),
        None => Ok(format!("Restore point {seq} requested (it could not be double-checked)")),
    }
}

fn restore_point_exists(seq: i64) -> Option<bool> {
    use wmi::{Variant, WMIConnection};
    let con = WMIConnection::with_namespace_path(r"ROOT\DEFAULT").ok()?;
    let rows: Vec<HashMap<String, Variant>> = con.raw_query("SELECT SequenceNumber FROM SystemRestore").ok()?;
    let ids: HashSet<i64> = rows
        .iter()
        .filter_map(|r| match r.get("SequenceNumber") {
            Some(Variant::UI4(v)) => Some(i64::from(*v)),
            Some(Variant::I4(v)) => Some(i64::from(*v)),
            Some(Variant::UI8(v)) => i64::try_from(*v).ok(),
            Some(Variant::I8(v)) => Some(*v),
            _ => None,
        })
        .collect();
    Some(ids.contains(&seq))
}
