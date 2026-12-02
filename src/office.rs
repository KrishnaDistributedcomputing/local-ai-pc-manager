//! Microsoft Office launcher (v0.9.2): which Office apps are installed, how each one is started,
//! and the recent-files list from Office's own "File MRU" registry keys.
//!
//! Everything that decides what may be started is plain logic in this file and is unit-tested on
//! any platform. The Windows part (`native`) only reads the registry (read-only, HKLM and HKCU)
//! and asks Windows about drives and Store packages; the Linux preview uses `demo`.
//!
//! What can be started, and nothing else:
//! * an installed Office program, by absolute path (found through HKLM "App Paths", accepted only
//!   when it is a plain local path inside Program Files with the expected file name), with no
//!   arguments or with the documented `/safe` switch, or
//! * the same program with ONE existing local document as its argument, where the document is
//!   taken from Office's recent-files list, has a plain local path, an Office document extension
//!   and is not macro-enabled. Network paths, URLs and anything else in that list are ignored.
//!
//! No shell (`cmd.exe`, PowerShell) is ever involved.

#![deny(unsafe_code)]
// The Windows detection uses more of this module than the Linux preview does.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::PathBuf;

use crate::safety;

/// The Office products this page knows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum App {
    Word,
    Excel,
    PowerPoint,
    Outlook,
    OneNote,
    Access,
    Publisher,
    Visio,
    Project,
    Teams,
}

pub const ALL: [App; 10] =
    [App::Word, App::Excel, App::PowerPoint, App::Outlook, App::OneNote, App::Access, App::Publisher, App::Visio, App::Project, App::Teams];

/// How many recent files are offered per app.
pub const MAX_RECENT: usize = 6;
/// Most registry items read for one app (the list itself holds at most 50 per account).
const MAX_ITEMS: usize = 400;

/// The package family of the new Teams (Store / MSIX).
pub const TEAMS_FAMILY: &str = "MSTeams_8wekyb3d8bbwe";
/// `shell:AppsFolder\<family>!<app id>`: how Windows starts a Store app; a constant, not user input.
pub const TEAMS_AUMID: &str = r"shell:AppsFolder\MSTeams_8wekyb3d8bbwe!MSTeams";

impl App {
    pub fn name(self) -> &'static str {
        match self {
            App::Word => "Word",
            App::Excel => "Excel",
            App::PowerPoint => "PowerPoint",
            App::Outlook => "Outlook",
            App::OneNote => "OneNote",
            App::Access => "Access",
            App::Publisher => "Publisher",
            App::Visio => "Visio",
            App::Project => "Project",
            App::Teams => "Teams",
        }
    }

    /// The program's file name (as registered under "App Paths").
    pub fn exe(self) -> &'static str {
        match self {
            App::Word => "WINWORD.EXE",
            App::Excel => "EXCEL.EXE",
            App::PowerPoint => "POWERPNT.EXE",
            App::Outlook => "OUTLOOK.EXE",
            App::OneNote => "ONENOTE.EXE",
            App::Access => "MSACCESS.EXE",
            App::Publisher => "MSPUB.EXE",
            App::Visio => "VISIO.EXE",
            App::Project => "WINPROJ.EXE",
            App::Teams => "Teams.exe",
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            App::Word => "W",
            App::Excel => "X",
            App::PowerPoint => "P",
            App::Outlook => "O",
            App::OneNote => "N",
            App::Access => "A",
            App::Publisher => "P",
            App::Visio => "V",
            App::Project => "P",
            App::Teams => "T",
        }
    }

    /// The colour Microsoft uses for the product.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            App::Word => [43, 87, 154],
            App::Excel => [33, 115, 70],
            App::PowerPoint => [210, 71, 38],
            App::Outlook => [0, 114, 198],
            App::OneNote => [128, 57, 123],
            App::Access => [164, 55, 58],
            App::Publisher => [7, 117, 104],
            App::Visio => [61, 90, 171],
            App::Project => [49, 117, 47],
            App::Teams => [98, 100, 167],
        }
    }

    /// The documented safe-mode switch ("Open Office apps in safe mode on a Windows PC"). Only the
    /// products Microsoft lists get one.
    pub fn safe_switch(self) -> Option<&'static str> {
        match self {
            App::Word | App::Excel | App::PowerPoint | App::Outlook | App::Publisher | App::Visio => Some("/safe"),
            _ => None,
        }
    }

    /// The registry name under `Software\Microsoft\Office\16.0\` for the recent-files list.
    /// Only the document apps have a list that is offered here.
    fn mru_key(self) -> Option<&'static str> {
        match self {
            App::Word => Some("Word"),
            App::Excel => Some("Excel"),
            App::PowerPoint => Some("PowerPoint"),
            _ => None,
        }
    }

    /// Document extensions this app may be asked to open from the recent list. Macro-enabled
    /// formats (`.docm`, `.xlsm`, `.pptm`, add-ins, macro templates) are left out on purpose: open
    /// those from inside the app, where Office's own trust prompts are in front of you.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            App::Word => &["docx", "doc", "dotx", "dot", "rtf", "odt", "txt"],
            App::Excel => &["xlsx", "xls", "xlsb", "xltx", "xlt", "csv", "ods"],
            App::PowerPoint => &["pptx", "ppt", "ppsx", "pps", "potx", "pot", "odp"],
            _ => &[],
        }
    }

    pub fn has_recent(self) -> bool {
        self.mru_key().is_some()
    }
}

/// One installed product.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub app: App,
    /// Absolute path of the program. Empty for the Store version of Teams.
    pub path: PathBuf,
    /// Installed as a Store (MSIX) package, started through `explorer.exe shell:AppsFolder\…`.
    pub store: bool,
}

/// What `HKLM\SOFTWARE\Microsoft\Office\ClickToRun\Configuration` says about the install.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClickToRun {
    pub version: String,
    pub channel: String,
    pub install_path: String,
    pub products: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub path: String,
    /// When it was last opened, seconds since 1970, if the list says.
    pub opened: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct Suite {
    pub apps: Vec<Found>,
    pub c2r: Option<ClickToRun>,
    pub recent: Vec<(App, Vec<Recent>)>,
}

impl Suite {
    #[cfg(all(test, not(windows)))]
    pub fn recent_for(&self, app: App) -> &[Recent] {
        self.recent.iter().find(|(a, _)| *a == app).map_or(&[], |(_, v)| v.as_slice())
    }
    pub fn find(&self, app: App) -> Option<&Found> {
        self.apps.iter().find(|f| f.app == app)
    }
}

// ---------------------------------------------------------------------------------------------
// Click-to-Run
// ---------------------------------------------------------------------------------------------

/// Microsoft's update-channel GUIDs, as they appear at the end of the CDN address.
const CHANNELS: &[(&str, &str)] = &[
    ("492350f6-3a01-4f97-b9c0-c7c6ddf67d60", "Current Channel"),
    ("64256afe-f5d9-4f86-8936-8840a6a4f5be", "Current Channel (Preview)"),
    ("55336b82-a18d-4dd6-b5f6-9e5095c314a6", "Monthly Enterprise Channel"),
    ("7ffbc6bf-bc32-4f92-8982-f9dd17fd3114", "Semi-Annual Enterprise Channel"),
    ("b8f9b850-328d-4355-9145-c59439a0c4cf", "Semi-Annual Enterprise Channel (Preview)"),
    ("5440fd1f-7ecb-4221-8110-145efaa6372f", "Beta Channel"),
];

/// A readable channel name from the CDN / update address, or "another channel" for a GUID this
/// list does not know (the raw address is never shown as if it were a name).
pub fn channel_name(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    CHANNELS
        .iter()
        .find(|(guid, _)| lower.contains(guid))
        .map_or_else(|| if lower.trim().is_empty() { String::new() } else { "another channel".to_owned() }, |(_, name)| (*name).to_owned())
}

/// `16.0.17328.20162` is shown as given when it looks like a version, otherwise not at all.
pub fn clean_version(v: &str) -> String {
    let v = v.trim();
    if !v.is_empty() && v.len() <= 32 && v.chars().all(|c| c.is_ascii_digit() || c == '.') && v.chars().any(|c| c.is_ascii_digit()) {
        v.to_owned()
    } else {
        String::new()
    }
}

/// `O365ProPlusRetail,VisioProRetail` -> kept only when it is a plain list of product ids.
pub fn clean_products(p: &str) -> String {
    let p = p.trim();
    if p.len() <= 200 && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '.' | '_' | '-' | ' ')) {
        p.to_owned()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------------------------
// Recent files (the Office MRU)
// ---------------------------------------------------------------------------------------------

/// Parses one value of `…\User MRU\<account>\File MRU`: `[F00000000][T01D9AE5B4C1F0A00][O00000000]*C:\path\file.docx`.
/// Returns the text after the `*` and the last-opened time when the `[T…]` part is valid.
pub fn parse_mru_item(data: &str) -> Option<(String, Option<i64>)> {
    if !data.starts_with('[') || data.len() > 1_200 {
        return None;
    }
    let star = data.find('*')?;
    let (head, path) = (&data[..star], &data[star + 1..]);
    if path.is_empty() {
        return None;
    }
    // Only the bracketed groups may come before the `*`.
    if !head.split('[').skip(1).all(|g| g.ends_with(']') && g.len() >= 2 && g[..g.len() - 1].chars().all(|c| c.is_ascii_alphanumeric())) {
        return None;
    }
    let time = head.find("[T").and_then(|i| head.get(i + 2..i + 18)).and_then(filetime_hex_to_unix);
    Some((path.to_owned(), time))
}

/// A Windows FILETIME written as 16 hex digits, as seconds since 1970. Years before 1980 and after
/// 2100 are treated as "unknown".
pub fn filetime_hex_to_unix(hex: &str) -> Option<i64> {
    if hex.len() != 16 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let ticks = u64::from_str_radix(hex, 16).ok()?;
    let secs = i64::try_from(ticks / 10_000_000).ok()? - 11_644_473_600;
    (315_532_800..=4_102_444_800).contains(&secs).then_some(secs)
}

/// May this path from the recent list be offered for `app`? Plain local path, Office document
/// extension for that app, not macro-enabled, not absurdly long.
pub fn recent_ok(app: App, path: &str) -> bool {
    if path.len() > 259 || !safety::is_plain_local_path(path) {
        return false;
    }
    let name = safety::file_name(path);
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && app.extensions().iter().any(|e| ext.eq_ignore_ascii_case(e)) && !path.chars().any(safety::is_bidi_control)
}

/// Picks the recent files to offer: valid items only, newest first (items without a time keep
/// their list order after the dated ones), no duplicates, only files `exists` confirms, at most
/// `MAX_RECENT`. `items` is `(value name, value data)` as stored; only `Item <n>` values count.
pub fn pick_recent(app: App, items: &[(String, String)], exists: &dyn Fn(&str) -> bool) -> Vec<Recent> {
    let mut found: Vec<(usize, Recent)> = Vec::new();
    for (order, (name, data)) in items.iter().take(MAX_ITEMS).enumerate() {
        if !name.starts_with("Item ") {
            continue;
        }
        let Some((path, opened)) = parse_mru_item(data) else { continue };
        if !recent_ok(app, &path) || found.iter().any(|(_, r)| r.path.eq_ignore_ascii_case(&path)) {
            continue;
        }
        found.push((order, Recent { path, opened }));
    }
    found.sort_by(|a, b| b.1.opened.is_some().cmp(&a.1.opened.is_some()).then(b.1.opened.cmp(&a.1.opened)).then(a.0.cmp(&b.0)));
    found.into_iter().map(|(_, r)| r).filter(|r| exists(&r.path)).take(MAX_RECENT).collect()
}

// ---------------------------------------------------------------------------------------------
// What gets started
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Starts the app with its documented `/safe` switch.
    Safe,
    /// Starts the app with one recent document.
    Open(String),
}

/// The program and arguments to start, after every rule has been applied again (a stale or
/// tampered `Found` cannot start anything else).
pub fn launch_command(found: &Found, mode: &Mode, system_root: &str) -> Result<(String, Vec<String>), String> {
    let app = found.app;
    if found.store {
        if app != App::Teams {
            return Err(format!("{} is not a Store app here", app.name()));
        }
        return match mode {
            Mode::Normal => Ok((format!(r"{}\explorer.exe", system_root.trim_end_matches('\\')), vec![TEAMS_AUMID.to_owned()])),
            _ => Err("Teams from the Store can only be started normally".to_owned()),
        };
    }
    let path = found.path.display().to_string();
    if !safety::is_plain_local_path(&path) || !safety::file_name(&path).eq_ignore_ascii_case(app.exe()) {
        return Err(format!("The saved path for {} is not a plain local path to {}", app.name(), app.exe()));
    }
    match mode {
        Mode::Normal => Ok((path, Vec::new())),
        Mode::Safe => match app.safe_switch() {
            Some(sw) => Ok((path, vec![sw.to_owned()])),
            None => Err(format!("Microsoft documents no safe mode for {}", app.name())),
        },
        Mode::Open(file) => {
            if !recent_ok(app, file) {
                return Err("That file is not one this page opens (it must be a local, non-macro Office document)".to_owned());
            }
            Ok((path, vec![file.clone()]))
        }
    }
}

/// Starts `found` the way `mode` says. For `Open`, the file must still exist.
pub fn launch(found: &Found, mode: &Mode) -> Result<(), String> {
    let (program, args) = launch_command(found, mode, &crate::cmd::system_root())?;
    if let Mode::Open(file) = mode {
        if !std::path::Path::new(file).is_file() {
            return Err("That file is no longer there".to_owned());
        }
    }
    std::process::Command::new(program).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// Windows detection / Linux demo
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
pub use native::detect;

/// Preview build: a believable Office install so the page can be reviewed on Linux.
#[cfg(not(windows))]
pub fn detect() -> Suite {
    let pf = r"C:\Program Files\Microsoft Office\root\Office16";
    let at = |app: App| Found { app, path: PathBuf::from(format!(r"{pf}\{}", app.exe())), store: false };
    let doc = |p: &str, days_ago: i64| Recent { path: p.to_owned(), opened: Some(crate::cmd::now_unix() - days_ago * 86_400 - 1_800) };
    Suite {
        apps: vec![
            at(App::Word),
            at(App::Excel),
            at(App::PowerPoint),
            at(App::Outlook),
            at(App::OneNote),
            at(App::Access),
            Found { app: App::Teams, path: PathBuf::new(), store: true },
        ],
        c2r: Some(ClickToRun {
            version: "16.0.18623.20156".to_owned(),
            channel: "Current Channel".to_owned(),
            install_path: r"C:\Program Files\Microsoft Office".to_owned(),
            products: "O365HomePremRetail".to_owned(),
        }),
        recent: vec![
            (
                App::Word,
                vec![
                    doc(r"C:\Users\dana\Documents\Quarterly report.docx", 0),
                    doc(r"C:\Users\dana\Documents\Meeting notes.docx", 2),
                    doc(r"D:\Projects\Proposal v3.docx", 6),
                ],
            ),
            (App::Excel, vec![doc(r"C:\Users\dana\Documents\Budget 2026.xlsx", 1), doc(r"C:\Users\dana\Downloads\export.csv", 4)]),
            (App::PowerPoint, vec![doc(r"C:\Users\dana\Documents\Team update.pptx", 3)]),
        ],
    }
}

/// Icons are the programs' own; see `browsers::load_icon`.
pub fn icon_targets(suite: &Suite) -> Vec<crate::browsers::Browser> {
    suite.apps.iter().filter(|f| !f.store).map(|f| crate::browsers::Browser { name: f.app.name(), path: f.path.clone() }).collect()
}

#[cfg(windows)]
#[allow(unsafe_code)] // One Win32 call (GetDriveTypeW) has no safe wrapper.
mod native {
    use std::path::{Path, PathBuf};

    use windows::core::{HSTRING, PCWSTR};
    use windows::Management::Deployment::PackageManager;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;

    use super::{channel_name, clean_products, clean_version, pick_recent, App, ClickToRun, Found, Suite, ALL, TEAMS_FAMILY};
    use crate::cmd::wide;
    use crate::safety;
    use crate::winreg::{self, Root};

    const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    const APP_PATHS_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths";
    const C2R: &str = r"SOFTWARE\Microsoft\Office\ClickToRun\Configuration";
    const C2R_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Office\ClickToRun\Configuration";

    /// A registered path is accepted only if it is a plain local path to the expected file name
    /// inside Program Files (Teams classic: the user's local app folder) and the file exists.
    /// HKCU is deliberately not consulted: any program running as you can write there.
    fn acceptable(p: &Path, exe: &str, allow_local_appdata: bool) -> bool {
        let s = p.display().to_string();
        let mut roots = crate::cmd::trusted_roots();
        if allow_local_appdata {
            roots.extend(crate::cmd::trusted_var("localappdata"));
        }
        safety::is_plain_local_path(&s)
            && safety::file_name(&s).eq_ignore_ascii_case(exe)
            && roots.iter().any(|r| safety::is_under(&s, r))
            && p.is_file()
    }

    fn app_path(app: App) -> Option<PathBuf> {
        let exe = app.exe();
        [APP_PATHS, APP_PATHS_32]
            .iter()
            .filter_map(|base| winreg::read_string(Root::Hklm, &format!(r"{base}\{exe}"), ""))
            .map(|s| PathBuf::from(s.trim().trim_matches('"')))
            .find(|p| acceptable(p, exe, false))
    }

    fn classic_teams() -> Option<PathBuf> {
        let base = crate::cmd::trusted_var("localappdata")?;
        let p = PathBuf::from(base).join(r"Microsoft\Teams\current\Teams.exe");
        acceptable(&p, App::Teams.exe(), true).then_some(p)
    }

    fn store_teams() -> bool {
        crate::dupes_win::init_winrt();
        let Ok(pm) = PackageManager::new() else { return false };
        pm.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(TEAMS_FAMILY))
            .is_ok_and(|list| list.into_iter().next().is_some())
    }

    fn click_to_run() -> Option<ClickToRun> {
        [C2R, C2R_32].iter().find_map(|base| {
            let v = |name: &str| winreg::read_string(Root::Hklm, base, name).unwrap_or_default();
            let version = clean_version(&v("VersionToReport"));
            if version.is_empty() {
                return None;
            }
            let channel = {
                let c = channel_name(&v("UpdateChannel"));
                if c.is_empty() {
                    channel_name(&v("CDNBaseUrl"))
                } else {
                    c
                }
            };
            let install = safety::clip_text(v("InstallationPath").trim(), 200);
            Some(ClickToRun {
                version,
                channel,
                install_path: if safety::is_plain_local_path(&install) { install } else { String::new() },
                products: clean_products(&v("ProductReleaseIds")),
            })
        })
    }

    /// Only fixed and removable drives: a mapped network drive could make the check hang.
    fn local_drive(path: &str) -> bool {
        let root = wide(&format!("{}:\\", path.chars().next().unwrap_or('C')));
        // SAFETY: `root` is NUL-terminated and outlives the call.
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        matches!(kind, 2 | 3)
    }

    fn recent(app: App) -> Vec<super::Recent> {
        let Some(key) = app.mru_key() else { return Vec::new() };
        let base = format!(r"Software\Microsoft\Office\16.0\{key}\User MRU");
        let mut items = Vec::new();
        for account in winreg::enum_subkeys(Root::Hkcu, &base).into_iter().take(12) {
            items.extend(winreg::enum_string_values(Root::Hkcu, &format!(r"{base}\{account}\File MRU")));
        }
        pick_recent(app, &items, &|p| local_drive(p) && Path::new(p).is_file())
    }

    pub fn detect() -> Suite {
        let mut apps = Vec::new();
        for app in ALL {
            if app == App::Teams {
                if store_teams() {
                    apps.push(Found { app, path: PathBuf::new(), store: true });
                } else if let Some(path) = classic_teams() {
                    apps.push(Found { app, path, store: false });
                }
            } else if let Some(path) = app_path(app) {
                apps.push(Found { app, path, store: false });
            }
        }
        let recent = apps.iter().filter(|f| f.app.has_recent()).map(|f| (f.app, recent(f.app))).filter(|(_, v)| !v.is_empty()).collect();
        Suite { apps, c2r: click_to_run(), recent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(app: App, path: &str) -> Found {
        Found { app, path: PathBuf::from(path), store: false }
    }
    const WORD: &str = r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE";

    #[test]
    fn channels_are_named_from_the_known_guids_only() {
        assert_eq!(channel_name("http://officecdn.microsoft.com/pr/492350F6-3A01-4F97-B9C0-C7C6DDF67D60"), "Current Channel");
        assert_eq!(
            channel_name("https://officecdn.microsoft.com/pr/7ffbc6bf-bc32-4f92-8982-f9dd17fd3114"),
            "Semi-Annual Enterprise Channel"
        );
        assert_eq!(channel_name("https://officecdn.microsoft.com/pr/5440fd1f-7ecb-4221-8110-145efaa6372f"), "Beta Channel");
        assert_eq!(channel_name("https://example.com/pr/00000000-0000-0000-0000-000000000000"), "another channel");
        assert_eq!(channel_name(""), "");
        assert_eq!(channel_name("   "), "");
    }

    #[test]
    fn registry_text_is_shown_only_when_it_looks_right() {
        assert_eq!(clean_version(" 16.0.17328.20162 "), "16.0.17328.20162");
        assert_eq!(clean_version("16.0.x; rm"), "");
        assert_eq!(clean_version("...."), "");
        assert_eq!(clean_version(&"1".repeat(40)), "");
        assert_eq!(clean_products("O365ProPlusRetail,VisioProRetail"), "O365ProPlusRetail,VisioProRetail");
        assert_eq!(clean_products("a<script>"), "");
        assert_eq!(clean_products(&"a".repeat(300)), "");
    }

    #[test]
    fn mru_items_are_parsed() {
        let (path, time) = parse_mru_item(r"[F00000000][T01D9AE5B4C1F0A00][O00000000]*C:\Users\me\Documents\a b.docx").unwrap();
        assert_eq!(path, r"C:\Users\me\Documents\a b.docx");
        assert!(time.is_some_and(|t| t > 1_600_000_000));
        // no time group, odd order, extra groups
        assert_eq!(parse_mru_item(r"[F00000000][O00000000]*C:\a.docx").unwrap(), (r"C:\a.docx".to_owned(), None));
        assert_eq!(parse_mru_item(r"[T01D9AE5B4C1F0A00][F00000000]*C:\a.docx").unwrap().0, r"C:\a.docx");
        // not an MRU item
        for bad in
            ["", "*", "C:\\a.docx", r"[F00000000]", r"[F00000000]*", r"junk[F00000000]*C:\a.docx", r"[F0000 0000]*C:\a.docx", r"[F00000000"]
        {
            assert!(parse_mru_item(bad).is_none(), "{bad:?}");
        }
        assert!(parse_mru_item(&format!("[F00000000]*C:\\{}.docx", "a".repeat(2_000))).is_none());
    }

    #[test]
    fn filetimes_are_converted_and_bounded() {
        let t = filetime_hex_to_unix("01D9AE5B4C1F0A00").unwrap();
        assert!((1_680_000_000..1_690_000_000).contains(&t), "{t}");
        assert_eq!(filetime_hex_to_unix("0000000000000000"), None);
        assert_eq!(filetime_hex_to_unix("FFFFFFFFFFFFFFFF"), None);
        assert_eq!(filetime_hex_to_unix("01D9AE5B4C1F0A0"), None);
        assert_eq!(filetime_hex_to_unix("01D9AE5B4C1F0A0G"), None);
        assert_eq!(filetime_hex_to_unix("+1D9AE5B4C1F0A00"), None);
    }

    #[test]
    fn only_plain_local_office_documents_are_offered() {
        assert!(recent_ok(App::Word, r"C:\Users\me\Documents\Report.DOCX"));
        assert!(recent_ok(App::Excel, r"D:\data\book.xlsx"));
        assert!(recent_ok(App::PowerPoint, r"C:\x\deck.pptx"));
        for (app, bad) in [
            (App::Word, r"C:\Users\me\macro.docm"),
            (App::Excel, r"C:\Users\me\macro.xlsm"),
            (App::Excel, r"C:\Users\me\addin.xlam"),
            (App::PowerPoint, r"C:\Users\me\show.pptm"),
            (App::Word, r"C:\Users\me\tool.exe"),
            (App::Word, r"C:\Users\me\tool.docx.exe"),
            (App::Word, r"C:\Users\me\book.xlsx"),
            (App::Word, r"\\server\share\a.docx"),
            (App::Word, r"\\?\C:\a.docx"),
            (App::Word, r"\\.\pipe\a.docx"),
            (App::Word, "https://example.com/a.docx"),
            (App::Word, "file:///C:/a.docx"),
            (App::Word, r"a.docx"),
            (App::Word, r"..\a.docx"),
            (App::Word, r"C:\a\..\b.docx"),
            (App::Word, r"C:\a.docx:stream"),
            (App::Word, r"C:\a.docx "),
            (App::Word, r"C:\.docx"),
            (App::Word, "C:\\a\u{0}.docx"),
            (App::Word, "C:\\a\u{202e}xcod.docx"),
            (App::Word, r"C:\a|b.docx"),
            (App::Word, r"C:\a*.docx"),
            (App::Word, r#"C:\a".docx"#),
            (App::Outlook, r"C:\a.docx"),
            (App::Access, r"C:\a.accdb"),
        ] {
            assert!(!recent_ok(app, bad), "{app:?} {bad:?}");
        }
        assert!(!recent_ok(App::Word, &format!("C:\\{}.docx", "a".repeat(300))));
    }

    fn item(n: usize, time: &str, path: &str) -> (String, String) {
        (format!("Item {n}"), format!("[F00000000][T{time}][O00000000]*{path}"))
    }

    #[test]
    fn recent_files_are_sorted_filtered_and_limited() {
        let items = vec![
            ("Max Display".to_owned(), "50".to_owned()),
            item(1, "01D9AE5B4C1F0A00", r"C:\docs\old.docx"),
            item(2, "01D9B0000C1F0A00", r"C:\docs\new.docx"),
            item(3, "01D9B0000C1F0A00", r"C:\docs\NEW.docx"),  // duplicate, other case
            item(4, "01D9B1000C1F0A00", r"C:\docs\gone.docx"), // does not exist
            item(5, "01D9B2000C1F0A00", r"C:\docs\macro.docm"),
            item(6, "01D9B2000C1F0A00", r"\\server\share\x.docx"),
            ("Item 7".to_owned(), r"[F00000000]*C:\docs\undated.docx".to_owned()),
            ("Place 1".to_owned(), r"[F00000000]*C:\docs\ignored.docx".to_owned()),
        ];
        let exists = |p: &str| !p.ends_with("gone.docx");
        let got = pick_recent(App::Word, &items, &exists);
        let paths: Vec<&str> = got.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, [r"C:\docs\new.docx", r"C:\docs\old.docx", r"C:\docs\undated.docx"]);
        // limit
        let many: Vec<_> = (1..=40).map(|n| item(n, "01D9AE5B4C1F0A00", &format!(r"C:\docs\f{n}.docx"))).collect();
        assert_eq!(pick_recent(App::Word, &many, &|_| true).len(), MAX_RECENT);
        // the same list for the wrong app offers nothing
        assert!(pick_recent(App::Excel, &items, &|_| true).is_empty());
        // hostile volume does not blow up
        let huge: Vec<_> = (0..5_000).map(|n| item(n, "01D9AE5B4C1F0A00", &format!(r"C:\d\{n}.docx"))).collect();
        assert_eq!(pick_recent(App::Word, &huge, &|_| true).len(), MAX_RECENT);
    }

    #[test]
    fn launch_commands() {
        let w = found(App::Word, WORD);
        assert_eq!(launch_command(&w, &Mode::Normal, r"C:\Windows").unwrap(), (WORD.to_owned(), vec![]));
        assert_eq!(launch_command(&w, &Mode::Safe, r"C:\Windows").unwrap().1, ["/safe"]);
        assert_eq!(launch_command(&w, &Mode::Open(r"C:\a b\c.docx".into()), r"C:\Windows").unwrap().1, [r"C:\a b\c.docx"]);
        // no documented safe mode
        let a = found(App::Access, r"C:\Program Files\Microsoft Office\root\Office16\MSACCESS.EXE");
        assert!(launch_command(&a, &Mode::Safe, r"C:\Windows").is_err());
        assert!(launch_command(&a, &Mode::Normal, r"C:\Windows").is_ok());
        // a document that is not allowed is refused even if the caller asks
        for f in [r"C:\a.docm", r"\\h\s\a.docx", "--evil", "/safe", r"C:\a.exe", ""] {
            assert!(launch_command(&w, &Mode::Open(f.into()), r"C:\Windows").is_err(), "{f:?}");
        }
        // a tampered path is refused
        for p in [r"WINWORD.EXE", r"C:\Windows\System32\cmd.exe", r"\\h\s\WINWORD.EXE", r"C:\a\..\WINWORD.EXE", r"C:\x\WINWORD.EXE:s", ""] {
            assert!(launch_command(&found(App::Word, p), &Mode::Normal, r"C:\Windows").is_err(), "{p:?}");
        }
        assert!(launch_command(&found(App::Excel, WORD), &Mode::Normal, r"C:\Windows").is_err());
    }

    #[test]
    fn teams_from_the_store_starts_through_explorer_only() {
        let t = Found { app: App::Teams, path: PathBuf::new(), store: true };
        let (prog, args) = launch_command(&t, &Mode::Normal, r"C:\Windows\").unwrap();
        assert_eq!(prog, r"C:\Windows\explorer.exe");
        assert_eq!(args, [TEAMS_AUMID]);
        assert!(launch_command(&t, &Mode::Safe, r"C:\Windows").is_err());
        assert!(launch_command(&t, &Mode::Open(r"C:\a.docx".into()), r"C:\Windows").is_err());
        // only Teams can be a Store entry
        let w = Found { app: App::Word, path: PathBuf::new(), store: true };
        assert!(launch_command(&w, &Mode::Normal, r"C:\Windows").is_err());
    }

    #[test]
    fn every_app_has_one_exe_and_safe_mode_only_where_documented() {
        let mut names = std::collections::HashSet::new();
        for a in ALL {
            assert!(names.insert(a.exe().to_ascii_lowercase()));
            assert!(a.exe().chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
        }
        assert_eq!(ALL.iter().filter(|a| a.safe_switch().is_some()).count(), 6);
        assert!(App::Teams.safe_switch().is_none() && App::OneNote.safe_switch().is_none() && App::Project.safe_switch().is_none());
        assert!(App::Word.has_recent() && !App::Outlook.has_recent());
    }

    #[cfg(not(windows))]
    #[test]
    fn the_demo_shows_only_what_is_installed() {
        let s = detect();
        assert!(s.find(App::Word).is_some() && s.find(App::Teams).is_some_and(|t| t.store));
        assert!(s.find(App::Visio).is_none() && s.find(App::Publisher).is_none());
        assert_eq!(s.recent_for(App::Word).len(), 3);
        assert!(s.recent_for(App::Outlook).is_empty());
        // everything in the demo passes the same rules as the real thing
        for f in &s.apps {
            assert!(launch_command(f, &Mode::Normal, r"C:\Windows").is_ok(), "{:?}", f.app);
        }
        for (app, list) in &s.recent {
            for r in list {
                assert!(recent_ok(*app, &r.path), "{}", r.path);
            }
        }
    }
}
