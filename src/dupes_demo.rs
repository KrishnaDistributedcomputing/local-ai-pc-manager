//! Linux preview data for Duplicate apps: a believable PC, so the page can be reviewed (and
//! screenshotted) without Windows. Nothing is read from the machine and nothing is ever run.

#![forbid(unsafe_code)]
use std::collections::HashMap;
use std::path::PathBuf;

use crate::cmd::now_unix;
use crate::dupes::*;
use crate::safety::UninstallPlan;

pub fn is_admin() -> bool {
    std::env::var_os("TOOLBOX_DEMO_NOT_ADMIN").is_none()
}

pub fn audit_path() -> PathBuf {
    crate::cmd::app_config_dir().join("duplicate-apps-audit.log")
}

#[allow(clippy::too_many_arguments)]
fn reg(machine: bool, wow: bool, name: &str, version: &str, publisher: &str, loc: &str, kb: Option<u64>, installed: &str) -> AppEntry {
    let key = format!(r"SOFTWARE\{}Microsoft\Windows\CurrentVersion\Uninstall\{name} {version}", if wow { "WOW6432Node\\" } else { "" });
    AppEntry {
        id: AppEntry::registry_id(machine, &key),
        name: name.to_owned(),
        version: version.to_owned(),
        publisher: publisher.to_owned(),
        arch: detect_arch(name, wow),
        scope: if machine { Scope::Machine } else { Scope::User },
        source: Source::Registry { machine, key },
        install_location: loc.to_owned(),
        installed: installed.to_owned(),
        size_kb: kb,
        uninstall: Some(format!("\"{loc}\\unins000.exe\" /SILENT")),
        quiet_uninstall: None,
        system_component: false,
        no_remove: false,
    }
}

fn store(display: &str, full: &str, version: &str, publisher: &str, kb: Option<u64>) -> AppEntry {
    AppEntry {
        id: AppEntry::msix_id(full),
        name: display.to_owned(),
        version: version.to_owned(),
        publisher: publisher.to_owned(),
        arch: Arch::X64,
        scope: Scope::Store,
        source: Source::Msix { full_name: full.to_owned() },
        install_location: format!(r"C:\Program Files\WindowsApps\{full}"),
        installed: String::new(),
        size_kb: kb,
        uninstall: None,
        quiet_uninstall: None,
        system_component: false,
        no_remove: false,
    }
}

pub fn demo_entries() -> (Vec<AppEntry>, HashMap<String, Usage>) {
    let now = now_unix();
    let day = 86_400;
    let mut e = vec![
        reg(true, false, "7-Zip 23.01 (x64)", "23.01", "Igor Pavlov", r"C:\Program Files\7-Zip-old", Some(5_600), "2024-02-11"),
        reg(true, false, "7-Zip 24.08 (x64)", "24.08", "Igor Pavlov", r"C:\Program Files\7-Zip", Some(5_900), "2026-03-02"),
        reg(
            true,
            false,
            "Mozilla Firefox (x64 en-US)",
            "133.0.3",
            "Mozilla",
            r"C:\Program Files\Mozilla Firefox",
            Some(268_000),
            "2026-11-20",
        ),
        reg(
            true,
            true,
            "Mozilla Firefox (x86 en-US)",
            "128.0",
            "Mozilla",
            r"C:\Program Files (x86)\Mozilla Firefox",
            Some(232_000),
            "2024-07-10",
        ),
        reg(
            true,
            false,
            "Zoom Workplace (64-bit)",
            "6.2.5",
            "Zoom Communications, Inc.",
            r"C:\Program Files\Zoom",
            Some(371_000),
            "2026-09-14",
        ),
        reg(
            false,
            false,
            "Zoom Workplace",
            "6.2.5",
            "Zoom Communications",
            r"C:\Users\dana\AppData\Roaming\Zoom",
            Some(358_000),
            "2026-10-02",
        ),
        reg(true, false, "Notepad++ (64-bit x64)", "8.6.9", "Notepad++ Team", r"C:\Program Files\Notepad++", Some(14_100), "2025-05-01"),
        reg(
            true,
            false,
            "Notepad++ (64-bit x64)",
            "8.7.4",
            "Notepad++ Team",
            r"C:\Program Files\Notepad++ 8.7",
            Some(14_800),
            "2026-08-19",
        ),
        reg(true, false, "VLC media player", "3.0.20", "VideoLAN", r"C:\Program Files\VideoLAN\VLC", Some(190_000), "2025-01-06"),
        reg(
            false,
            false,
            "VLC media player",
            "3.0.21",
            "VideoLAN",
            r"C:\Users\dana\AppData\Local\Programs\VLC",
            Some(193_000),
            "2026-06-01",
        ),
        reg(
            true,
            false,
            "Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.38.33135",
            "14.38.33135",
            "Microsoft Corporation",
            r"C:\ProgramData\Package Cache\vc",
            Some(20_500),
            "2024-03-01",
        ),
        reg(
            true,
            false,
            "Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.42.34438",
            "14.42.34438",
            "Microsoft Corporation",
            r"C:\ProgramData\Package Cache\vc2",
            Some(20_900),
            "2026-01-15",
        ),
        reg(
            true,
            true,
            "Microsoft Visual C++ 2015-2022 Redistributable (x86) - 14.42.34438",
            "14.42.34438",
            "Microsoft Corporation",
            r"C:\ProgramData\Package Cache\vc3",
            Some(17_900),
            "2026-01-15",
        ),
        reg(
            true,
            false,
            "Microsoft .NET Runtime - 8.0.4 (x64)",
            "8.0.4",
            "Microsoft Corporation",
            r"C:\Program Files\dotnet",
            Some(70_000),
            "2024-04-20",
        ),
        reg(
            true,
            false,
            "Microsoft .NET Runtime - 8.0.11 (x64)",
            "8.0.11",
            "Microsoft Corporation",
            r"C:\Program Files\dotnet",
            Some(71_000),
            "2026-02-02",
        ),
        reg(
            true,
            false,
            "Python 3.11.9 (64-bit)",
            "3.11.9",
            "Python Software Foundation",
            r"C:\Program Files\Python311",
            Some(101_000),
            "2024-05-05",
        ),
        reg(
            true,
            false,
            "Python 3.12.7 (64-bit)",
            "3.12.7",
            "Python Software Foundation",
            r"C:\Program Files\Python312",
            Some(104_000),
            "2025-10-10",
        ),
        reg(
            true,
            false,
            "NVIDIA Graphics Driver 551.23",
            "551.23",
            "NVIDIA Corporation",
            r"C:\Program Files\NVIDIA Corporation",
            Some(900_000),
            "2024-04-02",
        ),
        reg(
            true,
            false,
            "NVIDIA Graphics Driver 566.14",
            "566.14",
            "NVIDIA Corporation",
            r"C:\Program Files\NVIDIA Corporation",
            Some(910_000),
            "2026-11-01",
        ),
        reg(
            true,
            false,
            "Adobe Acrobat Reader (64-bit)",
            "24.002.20933",
            "Adobe",
            r"C:\Program Files\Adobe\Acrobat DC",
            Some(640_000),
            "2024-06-21",
        ),
        reg(
            true,
            true,
            "Adobe Acrobat Reader",
            "11.0.23",
            "Adobe",
            r"C:\Program Files (x86)\Adobe\Reader 11.0",
            Some(310_000),
            "2020-02-02",
        ),
        {
            let mut a = reg(
                true,
                false,
                "Intel Chipset Device Software",
                "10.1.19",
                "Intel Corporation",
                r"C:\Program Files\Intel\Chipset",
                Some(1_200),
                "2024-01-01",
            );
            a.system_component = true;
            a
        },
        reg(
            true,
            false,
            "Microsoft Edge WebView2 Runtime",
            "131.0.2903.70",
            "Microsoft Corporation",
            r"C:\Program Files (x86)\Microsoft\EdgeWebView",
            Some(450_000),
            "2026-11-28",
        ),
        reg(
            true,
            true,
            "Microsoft Edge WebView2 Runtime",
            "130.0.2849.80",
            "Microsoft Corporation",
            r"C:\Program Files (x86)\Microsoft\EdgeWebView130",
            Some(440_000),
            "2026-10-20",
        ),
        reg(true, false, "Legacy Report Tool", "2.1", "Contoso Ltd", r"C:\Program Files\Contoso\Report", Some(8_000), "2023-02-02"),
        reg(true, false, "Legacy Report Tool", "2.0", "Contoso Ltd", r"C:\Program Files\Contoso\Report 2.0", Some(7_700), "2022-02-02"),
    ];
    // This one has no uninstaller registered, so it can never be a candidate.
    if let Some(a) = e.iter_mut().find(|a| a.version == "2.0" && a.name.starts_with("Legacy")) {
        a.uninstall = None;
    }
    // Store + classic: Spotify; Store only older than classic.
    e.push(reg(true, false, "Spotify", "1.2.52", "Spotify AB", r"C:\Program Files\Spotify", Some(210_000), "2026-07-07"));
    e.push(store(
        "Spotify - Music and Podcasts",
        "SpotifyAB.SpotifyMusic_1.2.45.0_x64__zpdnekdrzrea0",
        "1.2.45.0",
        "Spotify AB",
        Some(180_000),
    ));
    let mut u: HashMap<String, Usage> = HashMap::new();
    let mut put = |name: &str, version: &str, usage: Usage| {
        if let Some(a) = e.iter().find(|a| a.name.starts_with(name) && a.version == version) {
            u.insert(a.id.clone(), usage);
        }
    };
    let ran = |days: i64| Usage { last_used: Some(now - days * day), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() };
    put(
        "7-Zip",
        "24.08",
        Usage { association: true, last_used: Some(now - day), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() },
    );
    put("7-Zip", "23.01", ran(240));
    put(
        "Mozilla Firefox (x64",
        "133.0.3",
        Usage { running: true, association: true, last_used: Some(now), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() },
    );
    put("Mozilla Firefox (x86", "128.0", ran(300));
    put(
        "Zoom Workplace (64-bit)",
        "6.2.5",
        Usage { startup: true, last_used: Some(now - 2 * day), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() },
    );
    put("Zoom Workplace", "6.2.5", ran(40));
    put("Notepad++", "8.7.4", ran(3));
    put("Notepad++", "8.6.9", ran(200));
    put(
        "VLC",
        "3.0.20",
        Usage { association: true, last_used: Some(now - 6 * day), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() },
    );
    put("VLC", "3.0.21", ran(20));
    put(
        "Adobe Acrobat Reader (64-bit)",
        "24.002.20933",
        Usage { association: true, last_used: Some(now - 9 * day), last_used_from: Some(UsedFrom::Prefetch), ..Usage::default() },
    );
    put("Adobe Acrobat Reader", "11.0.23", ran(900));
    put("Spotify", "1.2.52", ran(1));
    put(
        "Legacy Report Tool",
        "2.1",
        Usage { last_used: Some(now - 500 * day), last_used_from: Some(UsedFrom::ExeModified), ..Usage::default() },
    );
    (e, u)
}

pub fn scan() -> Result<Scanned, String> {
    let (entries, usage) = demo_entries();
    let count = entries.len();
    let groups =
        build_groups(entries, &usage, &Ctx { toolbox_exe: Some(r"C:\Program Files\Windows Toolbox\windows-toolbox.exe"), now: now_unix() });
    Ok(Scanned { groups, notes: Vec::new(), admin: is_admin(), prefetch: true, entries: count })
}

/// Pretends to be the PC: plans are validated for real (so the review window is truthful),
/// but nothing starts.
pub struct Sys;

impl Backend for Sys {
    fn scan(&self) -> Result<Vec<Group>, String> {
        scan().map(|s| s.groups)
    }
    fn is_admin(&self) -> bool {
        is_admin()
    }
    fn restore_point(&self, _description: &str) -> Result<String, String> {
        Err("Preview build: no restore point is created".to_owned())
    }
    fn plan(&self, e: &AppEntry) -> Result<UninstallPlan, String> {
        plan_for(e, &crate::cmd::trusted_roots(), r"C:\Windows\System32\msiexec.exe", &crate::cmd::trusted_var)
    }
    fn run_uninstaller(&self, _plan: &UninstallPlan) -> Result<u32, String> {
        Err("Preview build: nothing is started".to_owned())
    }
    fn remove_msix(&self, _full_name: &str) -> Result<(), String> {
        Err("Preview build: nothing is removed".to_owned())
    }
    fn gone(&self, _e: &AppEntry) -> bool {
        false
    }
    fn audit(&self, _line: &str) {}
    fn stamp(&self) -> String {
        crate::cmd::local_stamp(now_unix())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_pc_shows_every_kind_of_group() {
        let s = scan().unwrap();
        let by = |n: &str| {
            s.groups
                .iter()
                .find(|g| g.name.starts_with(n))
                .unwrap_or_else(|| panic!("no group {n}: {:?}", s.groups.iter().map(|g| &g.name).collect::<Vec<_>>()))
        };
        assert_eq!(by("7-Zip").confidence, Some(Confidence::High));
        assert!(by("Mozilla Firefox").kinds.contains(&DupKind::Architectures));
        assert!(by("Zoom").kinds.contains(&DupKind::UserAndMachine));
        assert!(by("Spotify").kinds.contains(&DupKind::StoreAndDesktop));
        for fam in ["Microsoft Visual C++", "Microsoft .NET", "Python", "NVIDIA", "Microsoft Edge WebView2"] {
            assert!(by(fam).family.is_some(), "{fam}");
            assert_eq!(by(fam).candidates().count(), 0);
        }
        assert_eq!(by("Legacy Report Tool").candidates().count(), 0, "no uninstaller registered");
        assert!(s.groups.iter().filter(|g| g.candidates().next().is_some()).count() >= 6);
        // Suggestions come before the protected families.
        let first_protected = s.groups.iter().position(|g| g.family.is_some() || g.candidates().next().is_none()).unwrap();
        assert!(s.groups[..first_protected].iter().all(|g| g.candidates().next().is_some()));
    }
}
