//! Memory breakdown (v0.14.0), inspired by the summary views of Sysinternals RAMMap: physical
//! memory (in use, cached, free), the commit charge, kernel pools, and how much each process
//! uses (working set and private bytes). No driver and no admin: `GetPerformanceInfo` and
//! `GlobalMemoryStatusEx` work for every user; processes that cannot be opened are counted.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemMemory {
    pub physical_total: u64,
    pub physical_available: u64,
    pub cached: u64,
    pub commit_total: u64,
    pub commit_limit: u64,
    pub commit_peak: u64,
    pub kernel_paged: u64,
    pub kernel_nonpaged: u64,
    pub handles: u32,
    pub processes: u32,
    pub threads: u32,
}

impl SystemMemory {
    pub fn in_use(&self) -> u64 {
        self.physical_total.saturating_sub(self.physical_available)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcMemory {
    pub pid: u32,
    pub name: String,
    pub working_set: u64,
    pub private_bytes: u64,
    pub peak_working_set: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Breakdown {
    pub system: SystemMemory,
    pub procs: Vec<ProcMemory>,
    /// Processes whose memory Windows would only show to an administrator.
    pub not_readable: usize,
}

pub fn breakdown() -> Result<Breakdown, String> {
    #[cfg(windows)]
    {
        crate::meminfo_win::breakdown()
    }
    #[cfg(not(windows))]
    {
        Ok(demo())
    }
}

/// Per-process memory detail for the details panel of one process.
pub fn process_memory(pid: u32) -> Option<ProcMemory> {
    breakdown().ok()?.procs.into_iter().find(|p| p.pid == pid)
}

#[cfg(not(windows))]
fn demo() -> Breakdown {
    let gb = 1_073_741_824u64;
    let mb = 1_048_576u64;
    let names: [(&str, u32, u64, u64); 14] = [
        ("chrome.exe", 14212, 1420, 1180),
        ("MsMpEng.exe", 3120, 610, 560),
        ("Code.exe", 9880, 540, 470),
        ("explorer.exe", 4310, 380, 250),
        ("Teams.exe", 12044, 520, 460),
        ("dwm.exe", 1204, 210, 90),
        ("SearchHost.exe", 7012, 180, 140),
        ("svchost.exe", 1560, 150, 60),
        ("ollama.exe", 15002, 1340, 1290),
        ("firefox.exe", 8820, 460, 400),
        ("OneDrive.exe", 6650, 120, 80),
        ("procwell.exe", 16900, 95, 60),
        ("RuntimeBroker.exe", 5240, 60, 30),
        ("notepad.exe", 13100, 40, 18),
    ];
    let mut procs: Vec<ProcMemory> = names
        .iter()
        .map(|(n, p, ws, pv)| ProcMemory {
            pid: *p,
            name: (*n).into(),
            working_set: ws * mb,
            private_bytes: pv * mb,
            peak_working_set: ws * mb * 6 / 5,
        })
        .collect();
    procs.sort_by_key(|p| std::cmp::Reverse(p.private_bytes));
    Breakdown {
        system: SystemMemory {
            physical_total: 16 * gb,
            physical_available: 6 * gb + 300 * mb,
            cached: 3 * gb + 100 * mb,
            commit_total: 14 * gb,
            commit_limit: 24 * gb,
            commit_peak: 17 * gb,
            kernel_paged: 720 * mb,
            kernel_nonpaged: 410 * mb,
            handles: 98_432,
            processes: 241,
            threads: 3_120,
        },
        procs,
        not_readable: 4,
    }
}
