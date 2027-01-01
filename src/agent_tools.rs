//! The built-in tools an agent can use. All of them read; none take input from the model.
//! Each returns compact text for the prompt. The two actions (lower a process's priority,
//! restart a service) are only ever run from the approval queue, after the owner clicks
//! Approve, and re-check everything at that moment.

#![forbid(unsafe_code)]
use std::fmt::Write as _;
use std::time::Instant;

use crate::agents::{ActionKind, ProposedAction, Tool, ToolOutput};
use crate::manage::{imp, CrashData, Event, LogName, Range, SvcOp};
use crate::procs::{fmt_bps, fmt_bytes, fmt_uptime, Stats};
use crate::safety::clip_text;
use crate::security::{Check, Status};

/// Data shared between tools in one run (one process snapshot, one security scan).
#[derive(Default)]
pub struct Cache {
    stats: Option<Stats>,
    scan: Option<(Vec<Check>, bool, Option<u32>)>,
}

impl Cache {
    pub fn stats(&mut self) -> &Stats {
        self.stats.get_or_insert_with(crate::procs::snapshot_blocking)
    }

    fn scan(&mut self) -> &(Vec<Check>, bool, Option<u32>) {
        self.scan.get_or_insert_with(crate::security::run_blocking)
    }
}

pub fn collect(tool: Tool, cache: &mut Cache) -> ToolOutput {
    let start = Instant::now();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(tool, cache)))
        .unwrap_or_else(|_| Err("the tool failed unexpectedly".to_owned()));
    let (ok, text) = match r {
        Ok(t) => (true, t),
        Err(e) => (false, clip_text(&e, 500)),
    };
    ToolOutput { tool, ok, text, millis: start.elapsed().as_millis() as u64 }
}

fn run(tool: Tool, cache: &mut Cache) -> Result<String, String> {
    match tool {
        Tool::SystemSnapshot => no_data_check(cache.stats()).map(snapshot_text),
        Tool::TopProcesses => no_data_check(cache.stats()).map(top_text),
        Tool::SecurityScan => Ok(scan_text(cache.scan())),
        Tool::EventErrors => events_text(),
        Tool::Patches => patches_text(),
        Tool::Services => services_text(),
        Tool::FlaggedTasks => tasks_text(),
        Tool::Software => software_text(),
        Tool::HealthReport => health_report(cache),
        Tool::CrashAnalysis => imp::load_crashes().map(|d| crash_text(&d)),
        Tool::Selected => Err("the selected item is supplied by the app, not collected".to_owned()),
        Tool::MyFiles => Err("file passages are supplied by the app, not collected".to_owned()),
    }
}

/// A snapshot with no processes and no memory means Windows returned nothing; say so instead of
/// sending an empty block to the model.
fn no_data_check(s: &Stats) -> Result<&Stats, String> {
    if s.rows.is_empty() && s.mem_total == 0 {
        Err("Windows returned no process or memory data (the system information service did not answer)".to_owned())
    } else {
        Ok(s)
    }
}

fn pct(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 * 100.0 / b as f64
    }
}

pub fn snapshot_text(s: &Stats) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "CPU: {} — {:.0}% busy over {} logical cores", s.cpu_brand, s.total_cpu, s.per_core.len());
    let _ = writeln!(t, "Memory: {} of {} used ({:.0}%)", fmt_bytes(s.mem_used), fmt_bytes(s.mem_total), pct(s.mem_used, s.mem_total));
    if s.swap_total > 0 {
        let _ = writeln!(t, "Page file: {} of {} used", fmt_bytes(s.swap_used), fmt_bytes(s.swap_total));
    }
    let _ = writeln!(t, "Uptime: {}", fmt_uptime(s.uptime_secs));
    for d in &s.disk_rows {
        let _ = writeln!(t, "Drive {}: {} free of {} ({:.0}% used)", d.mount, fmt_bytes(d.free), fmt_bytes(d.total), pct(d.used, d.total));
    }
    let _ = writeln!(t, "Disk I/O: read {}, write {}", fmt_bps(s.disk_read_bps), fmt_bps(s.disk_write_bps));
    let _ = writeln!(t, "Network: down {}, up {}", fmt_bps(s.net_down_bps), fmt_bps(s.net_up_bps));
    t
}

pub fn top_text(s: &Stats) -> String {
    let mut t = String::from("Top processes by CPU (pid, name, cpu %, memory):\n");
    let mut by_cpu: Vec<_> = s.rows.iter().collect();
    by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    for r in by_cpu.iter().take(10) {
        let _ = writeln!(t, "{} {} {:.1}% {}", r.pid, clip_text(&r.name, 64), r.cpu, fmt_bytes(r.mem_bytes));
    }
    t.push_str("Top processes by memory:\n");
    let mut by_mem: Vec<_> = s.rows.iter().collect();
    by_mem.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes));
    for r in by_mem.iter().take(10) {
        let _ = writeln!(t, "{} {} {:.1}% {}", r.pid, clip_text(&r.name, 64), r.cpu, fmt_bytes(r.mem_bytes));
    }
    let _ = writeln!(t, "{} processes in total", s.rows.len());
    t
}

fn scan_text((checks, admin, score): &(Vec<Check>, bool, Option<u32>)) -> String {
    let mut t = String::new();
    if let Some(s) = score {
        let _ = writeln!(t, "Security score: {s}/100 ({})", crate::security::grade(*s));
    }
    if !admin {
        t.push_str("(scan ran without administrator rights; some checks are limited)\n");
    }
    for c in checks {
        let _ = writeln!(t, "[{}] {}: {}", c.status.label(), c.title, clip_text(&c.summary, 200));
        if c.status != Status::Pass {
            for d in c.details.iter().take(5) {
                let _ = writeln!(t, "    - {}", clip_text(&d.text, 200));
            }
        }
    }
    t
}

fn events_text() -> Result<String, String> {
    let mut t = String::new();
    let mut failures = 0;
    for log in [LogName::System, LogName::Application] {
        match imp::load_events(log, Range::Day) {
            Ok(events) => {
                let _ = writeln!(t, "{} log, last 24 hours: {} critical/error/warning events", log.label(), events.len());
                // Group repeats: source + id, newest first.
                let mut groups: Vec<(String, u32, &str, usize, String)> = Vec::new();
                for e in &events {
                    if let Some(g) = groups.iter_mut().find(|g| g.0 == e.source && g.1 == e.id) {
                        g.3 += 1;
                    } else {
                        groups.push((e.source.clone(), e.id, e.level.label(), 1, e.time.clone()));
                    }
                }
                for (src, id, level, n, time) in groups.iter().take(15) {
                    let msg =
                        events.iter().find(|e| &e.source == src && e.id == *id).map(|e| clip_text(&e.message, 220)).unwrap_or_default();
                    let _ = writeln!(t, "  {level} {} id {id} ×{n} (latest {time}): {msg}", clip_text(src, 60));
                }
            }
            Err(e) => {
                failures += 1;
                let _ = writeln!(t, "{} log: could not read ({})", log.label(), clip_text(&e, 150));
            }
        }
    }
    if failures == 2 {
        return Err(t);
    }
    Ok(t)
}

// ---------------------------------------------------------------------------------------------
// Crash and reliability analysis (read-only text for the model)
// ---------------------------------------------------------------------------------------------

/// Well-known bug check codes, so the model does not have to remember them.
fn bugcheck_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x0A => "IRQL_NOT_LESS_OR_EQUAL",
        0x1A => "MEMORY_MANAGEMENT",
        0x1E => "KMODE_EXCEPTION_NOT_HANDLED",
        0x3B => "SYSTEM_SERVICE_EXCEPTION",
        0x50 => "PAGE_FAULT_IN_NONPAGED_AREA",
        0x7A => "KERNEL_DATA_INPAGE_ERROR",
        0x7E => "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED",
        0x9F => "DRIVER_POWER_STATE_FAILURE",
        0xC2 => "BAD_POOL_CALLER",
        0xD1 => "DRIVER_IRQL_NOT_LESS_OR_EQUAL",
        0xEF => "CRITICAL_PROCESS_DIED",
        0x116 => "VIDEO_TDR_FAILURE (graphics driver stopped responding)",
        0x117 => "VIDEO_TDR_TIMEOUT_DETECTED",
        0x124 => "WHEA_UNCORRECTABLE_ERROR (hardware error)",
        0x133 => "DPC_WATCHDOG_VIOLATION",
        0x139 => "KERNEL_SECURITY_CHECK_FAILURE",
        _ => return None,
    })
}

fn exception_name(code: &str) -> Option<&'static str> {
    Some(match code.trim_start_matches("0x").to_ascii_lowercase().as_str() {
        "c0000005" => "ACCESS_VIOLATION",
        "c0000409" => "STACK_BUFFER_OVERRUN / fast fail",
        "c00000fd" => "STACK_OVERFLOW",
        "c0000374" => "HEAP_CORRUPTION",
        "c000001d" => "ILLEGAL_INSTRUCTION",
        "e0434352" => ".NET unhandled exception",
        "80000003" => "BREAKPOINT",
        _ => return None,
    })
}

/// The text between `key` and the next `,` (or end), trimmed.
fn field_after<'a>(msg: &'a str, key: &str) -> Option<&'a str> {
    let i = msg.find(key)? + key.len();
    let rest = msg[i..].trim_start();
    let end = rest.find([',', ';']).unwrap_or(rest.len());
    Some(rest[..end].trim()).filter(|s| !s.is_empty())
}

fn first_word_after<'a>(msg: &'a str, key: &str) -> Option<&'a str> {
    let i = msg.find(key)? + key.len();
    msg[i..].split_whitespace().next().map(|w| w.trim_end_matches(['.', ',', '(']))
}

pub fn crash_text(d: &CrashData) -> String {
    let mut t = String::from("Crash and reliability history, last 14 days (read-only).\n");
    let mut shutdowns: Vec<&Event> =
        d.events.iter().filter(|e| matches!(e.id, 41 | 6008) || (e.id == 1001 && e.source.contains("SystemErrorReporting"))).collect();
    shutdowns.sort_by_key(|e| std::cmp::Reverse(e.ts));
    let _ = writeln!(t, "\nUNEXPECTED SHUTDOWNS AND BLUE SCREENS: {} event(s)", shutdowns.len());
    for e in shutdowns.iter().take(12) {
        if e.id == 1001 {
            let code = first_word_after(&e.message, "bugcheck was:").unwrap_or("?");
            let name = u32::from_str_radix(code.trim_start_matches("0x"), 16).ok().and_then(bugcheck_name);
            let _ =
                writeln!(t, "  {} BLUE SCREEN, bug check {code}{} (event 1001)", e.time, name.map_or(String::new(), |n| format!(" = {n}")));
        } else {
            let _ = writeln!(t, "  {} {} (event {}): {}", e.time, e.source, e.id, clip_text(&e.message, 160));
        }
    }
    // App crashes grouped by application, module and exception.
    let mut groups: Vec<(String, String, String, usize, String)> = Vec::new();
    for e in d.events.iter().filter(|e| e.id == 1000) {
        let app = field_after(&e.message, "Faulting application name:").unwrap_or("?").to_owned();
        let module = field_after(&e.message, "Faulting module name:").unwrap_or("?").to_owned();
        let code = first_word_after(&e.message, "Exception code:").unwrap_or("?").to_owned();
        if let Some(g) = groups.iter_mut().find(|g| g.0 == app && g.1 == module && g.2 == code) {
            g.3 += 1;
        } else {
            groups.push((app, module, code, 1, e.time.clone()));
        }
    }
    let _ = writeln!(t, "\nAPPLICATION CRASHES (event 1000), grouped: {} kind(s)", groups.len());
    for (app, module, code, n, latest) in groups.iter().take(12) {
        let name = exception_name(code).map_or(String::new(), |n| format!(" = {n}"));
        let _ = writeln!(t, "  {} ×{n}: fault module {module}, exception {code}{name}, latest {latest}", clip_text(app, 60));
    }
    let hangs: Vec<&Event> = d.events.iter().filter(|e| e.id == 1002).collect();
    if !hangs.is_empty() {
        let _ = writeln!(t, "\nAPPLICATION HANGS (event 1002): {}", hangs.len());
        for e in hangs.iter().take(6) {
            let _ = writeln!(t, "  {} {}", e.time, clip_text(&e.message, 140));
        }
    }
    let _ = writeln!(t, "\nWINDOWS ERROR REPORTING REPORTS: {}", d.wer.len());
    for r in d.wer.iter().take(10) {
        let when = if r.time > 0 { crate::cmd::local_stamp(r.time) } else { "unknown time".to_owned() };
        let what = if r.module.is_empty() && r.code.is_empty() {
            r.other.clone()
        } else {
            format!(
                "fault module {}, exception {}{}",
                r.module,
                r.code,
                exception_name(&r.code).map_or(String::new(), |n| format!(" = {n}"))
            )
        };
        let _ = writeln!(t, "  {when} {} {} {} {}", r.kind, clip_text(&r.app, 50), r.version, what);
    }
    let _ = writeln!(
        t,
        "\nRELIABILITY HISTORY, newest first (installs are listed so a crash that follows a driver or update shows up): {}",
        d.reliability.len()
    );
    for r in d.reliability.iter().take(25) {
        let _ = writeln!(t, "  {} {} — {}: {}", r.time, clip_text(&r.source, 50), clip_text(&r.product, 60), clip_text(&r.message, 120));
    }
    if shutdowns.is_empty() && groups.is_empty() && d.wer.is_empty() {
        t.push_str("\nNo crashes, blue screens or unexpected shutdowns were found in the sources that could be read.\n");
    }
    for n in &d.notes {
        let _ = writeln!(t, "Note: {}", clip_text(n, 200));
    }
    t
}

fn patches_text() -> Result<String, String> {
    let p = imp::load_patches()?;
    let mut t = String::new();
    let _ = writeln!(t, "Pending reboot: {}", if p.pending_reboot { "YES" } else { "no" });
    let _ = writeln!(t, "Last update installed: {}", p.last_install.as_deref().unwrap_or("unknown"));
    if let Some(last) = &p.last_install {
        if let Some(days) = days_since(last) {
            let _ = writeln!(t, "Days since last update: {days}");
        }
    }
    let _ = writeln!(t, "{} updates recorded; newest:", p.list.len());
    let mut list = p.list.clone();
    list.sort_by(|a, b| b.installed.cmp(&a.installed));
    for x in list.iter().take(8) {
        let _ = writeln!(
            t,
            "  {} {} {}",
            x.kb,
            clip_text(&x.description, 40),
            if x.installed.is_empty() { "date unknown" } else { &x.installed }
        );
    }
    Ok(t)
}

/// Days from `YYYY-MM-DD` to today (local).
fn days_since(date: &str) -> Option<i64> {
    let mut it = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    let then = crate::cmd::days_from_civil(y, m, d);
    let today = (crate::cmd::now_unix() + crate::cmd::local_offset_secs()).div_euclid(86_400);
    Some(today - then)
}

fn services_text() -> Result<String, String> {
    let list = imp::load_services()?;
    let running = list.iter().filter(|s| s.state.eq_ignore_ascii_case("running")).count();
    let mut t = String::new();
    let _ = writeln!(t, "{} services, {running} running", list.len());
    let stopped_auto: Vec<_> =
        list.iter().filter(|s| s.start.to_ascii_lowercase().starts_with("auto") && !s.state.eq_ignore_ascii_case("running")).collect();
    let _ = writeln!(t, "Automatic services that are NOT running ({}):", stopped_auto.len());
    for s in stopped_auto.iter().take(25) {
        let _ = writeln!(
            t,
            "  {} ({}) — {}{}",
            clip_text(&s.name, 60),
            clip_text(&s.display, 60),
            s.state,
            if crate::manage::service_protected(&s.name) { " [protected]" } else { "" }
        );
    }
    Ok(t)
}

/// One flagged-task line for agent prompts: already-sanitized program only.
pub fn format_flagged_task_line(path: &str, flag: &str, program: &crate::autoruns::SanitizedProgram, enabled: bool) -> Option<String> {
    if program.is_empty() {
        return None;
    }
    Some(format!(
        "  {} — {} — program: {} — enabled: {}",
        clip_text(path, 120),
        flag,
        clip_text(program.as_str(), 200),
        if enabled { "yes" } else { "no" }
    ))
}

fn tasks_text() -> Result<String, String> {
    let list = imp::load_tasks()?;
    let flagged: Vec<_> = list.iter().filter(|t| t.flag.is_some()).collect();
    let mut t = String::new();
    let _ = writeln!(t, "{} scheduled tasks, {} flagged (run from Temp, AppData, Downloads or similar)", list.len(), flagged.len());
    for x in flagged.iter().take(20) {
        if let Some(line) = format_flagged_task_line(&x.path, x.flag.unwrap_or(""), &x.action, x.enabled) {
            let _ = writeln!(t, "{line}");
        }
    }
    Ok(t)
}

fn software_text() -> Result<String, String> {
    let mut list = imp::load_software()?;
    list.sort_by(|a, b| b.installed.cmp(&a.installed));
    let mut t = String::new();
    let _ = writeln!(t, "{} programs installed. Newest first (name, version, publisher, date):", list.len());
    for p in list.iter().take(60) {
        let _ =
            writeln!(t, "  {} | {} | {} | {}", clip_text(&p.name, 70), clip_text(&p.version, 30), clip_text(&p.publisher, 40), p.installed);
    }
    Ok(t)
}

fn health_report(cache: &mut Cache) -> Result<String, String> {
    let (y, mo, d, h, mi) = crate::cmd::civil(crate::cmd::now_unix() + crate::cmd::local_offset_secs());
    let stats = cache.stats().clone();
    let (checks, _, score) = cache.scan().clone();
    let mut by_cpu = stats.rows.clone();
    by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    let mut by_mem = stats.rows.clone();
    by_mem.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes));
    let data = crate::report::ReportData {
        generated: format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"),
        file_stamp: format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}"),
        inventory: imp::load_inventory().ok(),
        software: imp::load_software().ok(),
        patches: imp::load_patches().ok(),
        score,
        checks,
        top_cpu: by_cpu.into_iter().take(5).collect(),
        top_mem: by_mem.into_iter().take(5).collect(),
        cpu: stats.total_cpu,
        mem_used: stats.mem_used,
        mem_total: stats.mem_total,
        disks: stats.disk_rows.clone(),
        uptime: fmt_uptime(stats.uptime_secs),
    };
    let dir = imp::documents_dir().join("Windows Toolbox Reports");
    let w = crate::report::write(&data, dir)?;
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!(
        "Health report saved in Documents\\Windows Toolbox Reports as {} and {}.\nSecurity score: {}",
        name(&w.html),
        name(&w.csv),
        score.map_or("n/a".to_owned(), |s| s.to_string())
    ))
}

// ---------------------------------------------------------------------------------------------
// Proposals and approved actions
// ---------------------------------------------------------------------------------------------

/// After the model answered: keeps only proposals whose target is really on this PC right now,
/// and records the process start time so the action can only ever hit that same process.
pub fn ground_proposals(props: Vec<ProposedAction>, cache: &mut Cache, rejected: &mut Vec<String>) -> Vec<ProposedAction> {
    let mut out = Vec::new();
    let mut services: Option<Vec<crate::manage::Service>> = None;
    for mut p in props {
        match p.kind {
            ActionKind::LowerPriority => {
                let Some(pid) = p.pid else { continue };
                let present = cache.stats().rows.iter().any(|r| r.pid == pid && r.name.eq_ignore_ascii_case(&p.target));
                if !present {
                    rejected.push(format!("{} (PID {pid}) is not running; proposal ignored", p.target));
                    continue;
                }
                p.created = crate::procs::creation_time(pid);
                if cfg!(windows) && p.created.is_none() {
                    rejected.push(format!("{} (PID {pid}) could not be identified; proposal ignored", p.target));
                    continue;
                }
                out.push(p);
            }
            ActionKind::RestartService => {
                let list = services.get_or_insert_with(|| imp::load_services().unwrap_or_default());
                match list.iter().find(|s| s.name.eq_ignore_ascii_case(&p.target)) {
                    Some(s) if s.state.eq_ignore_ascii_case("running") || s.state.eq_ignore_ascii_case("stopped") => {
                        p.target = s.name.clone();
                        out.push(p);
                    }
                    Some(_) => rejected.push(format!("{} is changing state; proposal ignored", p.target)),
                    None => rejected.push(format!("there is no service named {}; proposal ignored", p.target)),
                }
            }
        }
    }
    out
}

/// Runs one approved action, after the owner clicked Approve. Re-checks the allow-list, the
/// protection lists and the process identity at this moment.
pub fn execute(a: &ProposedAction, allowed_now: &[ActionKind]) -> Result<String, String> {
    if !allowed_now.contains(&a.kind) {
        return Err("this agent no longer allows that action; nothing was changed".to_owned());
    }
    match a.kind {
        ActionKind::LowerPriority => {
            let pid = a.pid.ok_or("no PID")?;
            if !crate::agents::valid_process_name(&a.target) || crate::procs::protection(pid, &a.target) != crate::procs::Protection::None {
                return Err(format!("{} is protected; nothing was changed", a.target));
            }
            if crate::llm::demo_mode() {
                return Ok(format!("Demo: {} (PID {pid}) would now run at Below normal priority", a.target));
            }
            crate::procs::set_priority(pid, &a.target, a.created, crate::procs::Priority::BelowNormal)?;
            Ok(format!("{} (PID {pid}) now runs at Below normal priority", a.target))
        }
        ActionKind::RestartService => {
            if !crate::safety::valid_service_name(&a.target) || crate::manage::service_protected(&a.target) {
                return Err(format!("{} is a protected service; nothing was changed", a.target));
            }
            imp::service_control(&a.target, SvcOp::Restart)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agent;
    use crate::procs::{DiskRow, ProcRow};

    // Preview-data test: on Windows the loader reads the real machine, so the demo values are not there.
    #[cfg(not(windows))]
    #[test]
    fn crash_text_groups_names_and_stays_read_only() {
        let d = imp::load_crashes().expect("demo data");
        let t = crash_text(&d);
        assert!(t.contains("Teams.exe ×2") && t.contains("ACCESS_VIOLATION"), "{t}");
        assert!(t.contains("bug check 0x00000116 = VIDEO_TDR_FAILURE"), "{t}");
        assert!(t.contains("UNEXPECTED SHUTDOWNS AND BLUE SCREENS: 3"), "{t}");
        assert!(t.contains("RELIABILITY HISTORY") && t.contains("NVIDIA Graphics Driver"), "{t}");
        assert!(t.lines().all(|l| l.chars().count() < 400));
        let empty = crash_text(&CrashData::default());
        assert!(empty.contains("No crashes"), "{empty}");
    }

    #[test]
    fn selected_item_cannot_be_collected_and_crash_tool_is_in_the_list() {
        let o = collect(Tool::Selected, &mut Cache::default());
        assert!(!o.ok);
        assert!(Tool::ALL.contains(&Tool::CrashAnalysis) && !Tool::ALL.contains(&Tool::Selected));
        let a = Agent { id: "x".into(), name: "x".into(), steps: vec![Tool::Selected], ..Agent::default() };
        assert!(a.validate().is_err());
    }

    #[test]
    fn texts_are_compact() {
        let s = Stats {
            rows: (1..30)
                .map(|i| ProcRow { pid: 100 + i, name: format!("p{i}.exe"), cpu: i as f32, mem_bytes: (i as u64) << 20, disk_bps: 0.0 })
                .collect(),
            cpu_brand: "Test CPU".into(),
            mem_used: 4 << 30,
            mem_total: 16 << 30,
            disk_rows: vec![DiskRow { mount: "C:\\".into(), used: 60, free: 40, total: 100 }],
            ..Stats::default()
        };
        let snap = snapshot_text(&s);
        assert!(snap.contains("Memory: 4.0 GB of 16.0 GB used (25%)"), "{snap}");
        let top = top_text(&s);
        assert!(top.contains("129 p29.exe 29.0%"), "{top}");
        assert_eq!(top.lines().count(), 23);
    }

    #[test]
    fn flagged_task_prompt_text_strips_arguments() {
        use crate::autoruns::SanitizedProgram;
        let action = SanitizedProgram::from_command(r#""C:\Users\dana\AppData\Local\Temp\helper.exe" --secret=UNIQUE_ARG_MARKER_42"#);
        let line = format_flagged_task_line(r"\Test\Helper", "Runs from a Temp folder", &action, true).expect("quoted helper");
        // Linux preview: Windows paths do not resolve → placeholder (+ safe basename).
        assert!(line.contains(crate::autoruns::UNRESOLVED_PROGRAM) || line.to_ascii_lowercase().contains("helper.exe"), "{line}");
        assert!(!line.contains("UNIQUE_ARG_MARKER_42"));
        assert!(!line.contains("--secret"));

        let unquoted = SanitizedProgram::from_command(r"cmd /c echo ARG_MARKER C:\Temp\helper.exe");
        let line = format_flagged_task_line(r"\Test\Cmd", "Runs from a Temp folder", &unquoted, true).expect("cmd launcher");
        assert!(!line.contains("ARG_MARKER"), "{line}");
        assert!(!line.to_ascii_lowercase().contains(r"c:\temp\helper.exe"), "{line}");

        let positional = SanitizedProgram::from_command(r"C:\Tools\runner CASE42 C:\Temp\helper.exe");
        let line = format_flagged_task_line(r"\Test\Pos", "flag", &positional, true).expect("unresolved");
        assert!(!line.contains("CASE42"), "{line}");
        assert!(!line.to_ascii_lowercase().contains("helper.exe"), "{line}");
        assert!(line.contains(crate::autoruns::UNRESOLVED_PROGRAM), "{line}");

        let relative = SanitizedProgram::from_command(r"C:\Tools\runner DOMAIN\CASE42 scripts\helper.exe");
        let line = format_flagged_task_line(r"\Test\Rel", "flag", &relative, true).expect("unresolved");
        assert!(!line.contains("CASE42"), "{line}");
        assert!(!line.contains("DOMAIN"), "{line}");
        assert!(!line.to_ascii_lowercase().contains("helper.exe"), "{line}");
        assert!(line.contains(crate::autoruns::UNRESOLVED_PROGRAM), "{line}");
    }

    #[test]
    fn approved_actions_recheck() {
        let a = ProposedAction {
            kind: ActionKind::RestartService,
            target: "WinDefend".into(),
            pid: None,
            reason: String::new(),
            created: None,
        };
        assert!(execute(&a, &[]).unwrap_err().contains("no longer allows"));
        assert!(execute(&a, &[ActionKind::RestartService]).unwrap_err().contains("protected"));
        let p = ProposedAction {
            kind: ActionKind::LowerPriority,
            target: "lsass.exe".into(),
            pid: Some(700),
            reason: String::new(),
            created: None,
        };
        assert!(execute(&p, &[ActionKind::LowerPriority]).unwrap_err().contains("protected"));
    }
}
