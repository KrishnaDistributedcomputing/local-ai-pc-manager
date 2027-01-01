//! What the MCP server can read or do on this PC, behind one trait so the protocol and the tools
//! are tested with a fake PC. `RealHost` calls the same modules the app's pages use; in the
//! Linux preview build with `TOOLBOX_DEMO=1` those return sample data.

#![forbid(unsafe_code)]
use std::io::Write as _;

use crate::battery::Reading;
use crate::gpu::GpuSample;
use crate::heal;
use crate::manage::{Program, Service};
use crate::procs::Stats;
use crate::security::{Check, StartupItem};
use crate::usage::History;

/// What the process list does not carry: parent, program path and start time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcMeta {
    pub pid: u32,
    pub parent: Option<u32>,
    pub exe: Option<String>,
    pub start_unix: u64,
    pub run_secs: u64,
    /// As sysinfo reports it ("Run", "Sleep", ...; Windows mostly says "Run").
    pub status: String,
}

pub trait Host {
    /// Process list, CPU, memory, disks and network (about one second: CPU use needs two reads).
    fn stats(&self) -> Stats;
    fn proc_meta(&self) -> Vec<ProcMeta>;
    fn gpus(&self) -> Result<Vec<GpuSample>, String>;
    fn battery(&self) -> (Option<Reading>, Option<String>);
    fn history(&self, now: i64) -> History;
    /// The newest self-healing events, oldest first.
    fn heal_events(&self, max: usize) -> Vec<heal::Event>;
    fn services(&self) -> Result<Vec<Service>, String>;
    fn software(&self) -> Result<Vec<Program>, String>;
    fn security(&self) -> (Vec<Check>, bool, Option<u32>);
    fn startup_items(&self) -> Vec<StartupItem>;
    fn creation_time(&self, pid: u32) -> Option<u64>;
    /// Image file name and FILETIME creation from one open (end-tree snapshot). Default falls back
    /// to `creation_time` plus the process list name — prefer an override that reads both once.
    fn process_identity(&self, pid: u32) -> Option<(String, Option<u64>)> {
        let created = self.creation_time(pid);
        let name = self.stats().rows.iter().find(|r| r.pid == pid).map(|r| r.name.clone()).unwrap_or_default();
        if name.is_empty() && created.is_none() {
            None
        } else {
            Some((name, created))
        }
    }
    /// One point-in-time process enumeration for end-tree membership (pid + ppid + image).
    fn process_tree_entries(&self) -> Vec<crate::procs::TreeSnapEntry> {
        crate::procs::process_tree_entries()
    }
    fn terminate(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String>;
    fn open_uri(&self, uri: &str) -> Result<(), String>;
    /// One line in the MCP action log (the app's config folder, `mcp-actions.log`).
    fn log_action(&self, line: &str);
    fn now(&self) -> i64;
    /// Windows edition and build, for the process snapshot.
    fn os_name(&self) -> String;
    /// The Windows folder (programs under it are never ended through MCP).
    fn windows_dir(&self) -> Option<String>;
    // v0.12.0 inspection data. The defaults call the same modules as the app's pages.
    /// Details of one process: path, start time, threads, handles, integrity, signature, modules.
    fn proc_detail(&self, pid: u32, name: &str) -> crate::inspect::Detail {
        crate::inspect::detail(pid, name)
    }
    /// Signature of each program path.
    fn signatures(&self, paths: &[String]) -> std::collections::HashMap<String, crate::inspect::SigInfo> {
        crate::inspect::signatures(paths)
    }
    /// Processes that have a module matching the query, and how many processes could not be read.
    fn find_module(&self, query: &str, pids: &[u32]) -> (Vec<(u32, Vec<String>)>, usize) {
        crate::inspect::find_module(query, pids)
    }
    fn endpoints(&self) -> Result<Vec<crate::netconn::Endpoint>, String> {
        crate::netconn::endpoints()
    }
    fn autoruns(&self) -> Vec<crate::autoruns::Entry> {
        crate::autoruns::collect()
    }
    fn suspend(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
        crate::procs::suspend(pid, name, created)
    }
    fn resume(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
        crate::procs::resume(pid, name, created)
    }
}

pub struct RealHost;

impl Host for RealHost {
    fn stats(&self) -> Stats {
        crate::procs::snapshot_blocking()
    }

    fn proc_meta(&self) -> Vec<ProcMeta> {
        if crate::llm::demo_mode() {
            return demo_meta(self.now());
        }
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
        let Ok(mut sys) = System::new() else { return Vec::new() };
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet));
        sys.processes()
            .iter()
            .map(|(pid, p)| ProcMeta {
                pid: pid.as_u32(),
                parent: p.parent().map(|x| x.as_u32()),
                exe: p.exe().map(|e| e.display().to_string()),
                start_unix: p.start_time(),
                run_secs: p.run_time(),
                status: p.status().to_string(),
            })
            .collect()
    }

    fn gpus(&self) -> Result<Vec<GpuSample>, String> {
        crate::gpu::read_blocking()
    }

    fn battery(&self) -> (Option<Reading>, Option<String>) {
        crate::battery_sys::read_blocking()
    }

    fn history(&self, now: i64) -> History {
        crate::usage::load_readonly(now)
    }

    fn heal_events(&self, max: usize) -> Vec<heal::Event> {
        heal::read_log(&heal::log_path(), max).into_iter().collect()
    }

    fn services(&self) -> Result<Vec<Service>, String> {
        crate::manage::imp::load_services()
    }

    fn software(&self) -> Result<Vec<Program>, String> {
        crate::manage::imp::load_software()
    }

    fn security(&self) -> (Vec<Check>, bool, Option<u32>) {
        crate::security::run_blocking()
    }

    fn startup_items(&self) -> Vec<StartupItem> {
        crate::security::startup_items()
    }

    fn creation_time(&self, pid: u32) -> Option<u64> {
        crate::procs::creation_time(pid)
    }

    fn process_identity(&self, pid: u32) -> Option<(String, Option<u64>)> {
        crate::procs::process_identity(pid)
    }

    fn process_tree_entries(&self) -> Vec<crate::procs::TreeSnapEntry> {
        crate::procs::process_tree_entries()
    }

    fn terminate(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
        crate::procs::terminate(pid, name, created)
    }

    fn open_uri(&self, uri: &str) -> Result<(), String> {
        crate::cmd::open_uri(uri)
    }

    fn log_action(&self, line: &str) {
        let dir = crate::cmd::app_config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("mcp-actions.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{}\t{}", crate::cmd::local_stamp(crate::cmd::now_unix()), line);
        }
    }

    fn now(&self) -> i64 {
        crate::cmd::now_unix()
    }

    fn windows_dir(&self) -> Option<String> {
        cfg!(windows).then(crate::cmd::system_root)
    }

    fn os_name(&self) -> String {
        if crate::llm::demo_mode() {
            return "Windows 11 Pro 24H2 (sample data)".to_owned();
        }
        let name = sysinfo::System::long_os_version().unwrap_or_else(|_| "Windows".to_owned());
        match sysinfo::System::kernel_version() {
            Ok(b) => format!("{name} (build {b})"),
            Err(_) => name,
        }
    }
}

/// Preview build: parents and paths for the demo process list (see `procs_demo`).
fn demo_meta(now: i64) -> Vec<ProcMeta> {
    // (pid, parent, program)
    const T: &[(u32, Option<u32>, &str)] = &[
        (4, None, ""),
        (880, None, r"C:\Windows\System32\csrss.exe"),
        (960, None, r"C:\Windows\System32\winlogon.exe"),
        (996, None, r"C:\Windows\System32\services.exe"),
        (1012, Some(996), r"C:\Windows\System32\lsass.exe"),
        (1204, Some(960), r"C:\Windows\System32\dwm.exe"),
        (1560, Some(996), r"C:\Windows\System32\svchost.exe"),
        (2620, Some(996), r"C:\Windows\System32\spoolsv.exe"),
        (3012, Some(996), r"C:\ProgramData\Microsoft\Windows Defender\Platform\MsMpEng.exe"),
        (3712, Some(1560), r"C:\Windows\System32\sihost.exe"),
        (3920, Some(1560), r"C:\Windows\System32\taskhostw.exe"),
        (4120, Some(960), r"C:\Windows\explorer.exe"),
        (5420, Some(1560), r"C:\Windows\SystemApps\SearchHost.exe"),
        (6020, Some(1560), r"C:\Windows\System32\ctfmon.exe"),
        (6208, Some(4120), r"C:\Users\dana\AppData\Local\Microsoft\OneDrive\OneDrive.exe"),
        (6644, Some(1560), r"C:\Windows\System32\RuntimeBroker.exe"),
        (7120, Some(4120), r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        (7704, Some(4120), r"C:\Program Files\Dropbox\Client\Dropbox.exe"),
        (8864, Some(4120), r"C:\Users\dana\AppData\Roaming\Spotify\Spotify.exe"),
        (9832, Some(4120), r"C:\Users\dana\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
        (10056, Some(4120), r"C:\Users\dana\AppData\Local\Discord\app-1.0.9\Discord.exe"),
        (11344, Some(4120), r"C:\Users\dana\AppData\Local\Microsoft\Teams\current\Teams.exe"),
        (12480, Some(4120), r"C:\Users\dana\AppData\Local\slack\slack.exe"),
        (13320, Some(4120), r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe"),
        (13988, Some(13320), r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
        (14004, Some(13988), r"C:\Windows\System32\conhost.exe"),
        (14212, Some(4120), r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        (15240, Some(9832), r"C:\Program Files\nodejs\node.exe"),
    ];
    let now = now.max(0) as u64;
    T.iter()
        .map(|&(pid, parent, exe)| {
            let run_secs = 600 + u64::from(pid) * 7 % 90_000;
            ProcMeta {
                pid,
                parent,
                exe: (!exe.is_empty()).then(|| exe.to_owned()),
                start_unix: now.saturating_sub(run_secs),
                run_secs,
                status: "Run".to_owned(),
            }
        })
        .collect()
}
