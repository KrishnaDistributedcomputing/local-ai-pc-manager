//! Windows calls for the memory breakdown (v0.14.0). No driver, no admin.

// Unsafe is needed here: these Win32 calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::ProcessStatus::{
    GetPerformanceInfo, GetProcessMemoryInfo, K32GetPerformanceInfo, PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS,
    PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::meminfo::{Breakdown, ProcMemory, SystemMemory};

fn perf() -> Option<PERFORMANCE_INFORMATION> {
    let mut p = PERFORMANCE_INFORMATION { cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    let cb = p.cb;
    // SAFETY: `p` is a valid PERFORMANCE_INFORMATION with cb set as the API requires.
    if unsafe { GetPerformanceInfo(&mut p, cb) }.is_ok() {
        return Some(p);
    }
    // SAFETY: same.
    if !unsafe { K32GetPerformanceInfo(&mut p, cb) }.as_bool() {
        return None;
    }
    Some(p)
}

fn proc_mem(pid: u32, name: &str) -> Option<ProcMemory> {
    // SAFETY: plain OpenProcess; the handle is closed below.
    let h: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    let cb = c.cb;
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX starts with a PROCESS_MEMORY_COUNTERS and cb gives its size.
    let r = unsafe { GetProcessMemoryInfo(h, (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(), cb) };
    // SAFETY: the handle came from OpenProcess and is closed exactly once.
    unsafe {
        let _ = CloseHandle(h);
    }
    r.ok()?;
    Some(ProcMemory {
        pid,
        name: name.to_owned(),
        working_set: c.WorkingSetSize as u64,
        private_bytes: c.PrivateUsage as u64,
        peak_working_set: c.PeakWorkingSetSize as u64,
    })
}

pub fn breakdown() -> Result<Breakdown, String> {
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `ms` is a valid MEMORYSTATUSEX with dwLength set.
    unsafe { GlobalMemoryStatusEx(&mut ms) }.map_err(|e| format!("could not read memory status: {e}"))?;
    let p = perf();
    let page = p.as_ref().map_or(4096, |p| p.PageSize as u64).max(1);
    let pages = |n: usize| n as u64 * page;
    let mut system = SystemMemory { physical_total: ms.ullTotalPhys, physical_available: ms.ullAvailPhys, ..Default::default() };
    if let Some(p) = &p {
        system.physical_total = pages(p.PhysicalTotal);
        system.physical_available = pages(p.PhysicalAvailable);
        system.cached = pages(p.SystemCache);
        system.commit_total = pages(p.CommitTotal);
        system.commit_limit = pages(p.CommitLimit);
        system.commit_peak = pages(p.CommitPeak);
        system.kernel_paged = pages(p.KernelPaged);
        system.kernel_nonpaged = pages(p.KernelNonpaged);
        system.handles = p.HandleCount;
        system.processes = p.ProcessCount;
        system.threads = p.ThreadCount;
    }
    if system.commit_limit == 0 {
        system.commit_total = ms.ullTotalPageFile.saturating_sub(ms.ullAvailPageFile);
        system.commit_limit = ms.ullTotalPageFile;
    }
    let Ok(mut sys) = sysinfo::System::new() else { return Ok(Breakdown { system, procs: Vec::new(), not_readable: 0 }) };
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    let mut procs = Vec::new();
    let mut not_readable = 0;
    for (pid, proc_) in sys.processes() {
        let pid = pid.as_u32();
        if pid == 0 {
            continue;
        }
        match proc_mem(pid, &proc_.name().to_string_lossy()) {
            Some(m) => procs.push(m),
            None => not_readable += 1,
        }
    }
    procs.sort_by_key(|p| std::cmp::Reverse(p.private_bytes));
    Ok(Breakdown { system, procs, not_readable })
}
