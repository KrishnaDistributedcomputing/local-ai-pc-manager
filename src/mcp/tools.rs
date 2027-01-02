//! The tools. Every read tool only reads; the two action tools live in `actions`. Each builder
//! returns plain JSON; the server redacts every string in it before it leaves.

#![forbid(unsafe_code)]
use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::actions;
use super::host::{Host, ProcMeta};
use super::io::Io;
use super::Server;
use crate::battery::{self, Reading};
use crate::heal::{Check as HealCheck, EventKind};
use crate::insight;
use crate::procs::{self, fmt_uptime, ProcRow, Protection, Stats};
use crate::safety::clip_text;
use crate::security::Status;
use crate::usage::{History, Metric, Range};

/// A result longer than this many characters is cut (the builders also cap their own lists).
pub const MAX_TEXT: usize = 100_000;

// ---------------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------------

struct Def {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    schema: Value,
    /// Changes something (only listed with `--allow-actions`).
    action: bool,
    destructive: bool,
}

fn schema(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

fn range_prop() -> Value {
    json!({ "type": "string", "enum": ["last_hour", "today", "week"], "default": "week", "description": "Period to look at (the app keeps 7 days)." })
}

fn limit_prop(default: u32, max: u32) -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": max, "default": default, "description": "How many items to return." })
}

fn defs() -> Vec<Def> {
    let read = |name, title, description, schema| Def { name, title, description, schema, action: false, destructive: false };
    vec![
        read(
            "system_summary",
            "System summary",
            "One-screen overview of this PC: CPU, memory, disks, network, uptime, GPU, battery and the programs using the most CPU and memory. Start here.",
            schema(json!({}), &[]),
        ),
        read(
            "snapshot_processes",
            "Process snapshot",
            "Captures every running process (PID, parent, name, program path, CPU %, memory, start time, status, simple flags such as high_cpu, high_memory, running_from_temp) plus a host summary and top-N lists, as JSON or as a Markdown report. Command lines are never included. Very long lists are trimmed to the most interesting processes.",
            schema(
                json!({
                    "format": { "type": "string", "enum": ["json", "md"], "default": "json", "description": "json (structured, docs/snapshot.schema.json) or md (a readable report)." },
                    "top_n": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10, "description": "How many entries the top-CPU and top-memory lists hold." }
                }),
                &[],
            ),
        ),
        read(
            "quick_status",
            "Quick status",
            "Just the numbers a status bar needs: CPU %, memory %, process count and battery percent. Cheaper than system_summary; safe to poll every few seconds.",
            schema(json!({ "include_battery": { "type": "boolean", "default": true } }), &[]),
        ),
        read(
            "list_top_processes",
            "Top processes",
            "The programs using the most CPU, memory or disk right now. Same-name processes are added together by default (a browser is one line). \
Per-process GPU use is not available on Windows without admin tools; use gpu_status for the GPU as a whole.",
            schema(
                json!({
                    "sort_by": { "type": "string", "enum": ["cpu", "memory", "disk"], "default": "cpu" },
                    "limit": limit_prop(10, 50),
                    "group_by_name": { "type": "boolean", "default": true, "description": "Add up all processes with the same program name." }
                }),
                &[],
            ),
        ),
        read(
            "get_process",
            "Process details",
            "Details of one process by PID: CPU, memory, disk, program path, parent, children, start time and whether Procwell protects it.",
            schema(json!({ "pid": { "type": "integer", "minimum": 0, "description": "Process id from list_top_processes." } }), &["pid"]),
        ),
        read(
            "process_tree",
            "Process tree",
            "Parent and child processes with CPU and memory added up per branch. Use root_pid to look at one program's tree.",
            schema(
                json!({
                    "root_pid": { "type": "integer", "minimum": 0, "description": "Start at this process instead of the top of the tree." },
                    "max_depth": { "type": "integer", "minimum": 1, "maximum": 6, "default": 3 },
                    "max_nodes": { "type": "integer", "minimum": 1, "maximum": 200, "default": 60 }
                }),
                &[],
            ),
        ),
        read(
            "gpu_status",
            "GPU status",
            "NVIDIA GPU load, temperature, video memory, power and clocks (needs the NVIDIA driver; says so when it is not there).",
            schema(json!({}), &[]),
        ),
        read(
            "battery_status",
            "Battery status",
            "Charge, charging state, power draw, time left, health (full-charge capacity versus design), cycle count and power mode. Says so on a PC with no battery.",
            schema(json!({}), &[]),
        ),
        read(
            "battery_history",
            "Battery history",
            "How the battery behaved over the saved history: time on battery and on AC, average power, percent lost per hour, typical runtime, charge sessions.",
            schema(json!({ "range": range_prop() }), &[]),
        ),
        read(
            "usage_trends",
            "Usage trends",
            "CPU, memory, GPU and video-memory averages and peaks over the saved usage history, the busiest hour, the share of time CPU was above 80%, and a short chart series.",
            schema(json!({ "range": range_prop() }), &[]),
        ),
        read(
            "startup_apps",
            "Startup apps",
            "Programs that start with Windows (Run keys and Startup folders): where, name and program path. Arguments are left out.",
            schema(json!({}), &[]),
        ),
        read(
            "services_summary",
            "Windows services",
            "Counts of Windows services and a filtered list. By default only automatic services that should be running but are stopped.",
            schema(
                json!({
                    "filter": { "type": "string", "enum": ["problems", "running", "stopped", "all"], "default": "problems" },
                    "query": { "type": "string", "maxLength": 64, "description": "Part of the service name or display name." },
                    "limit": limit_prop(25, 100)
                }),
                &[],
            ),
        ),
        read(
            "security_status",
            "Security status",
            "Runs Procwell's security checks (Defender, firewall, UAC, Windows Update, BitLocker, Remote Desktop, SMBv1, Guest account, startup programs, suspicious processes, listening ports) and returns the score and each result. Takes a few seconds.",
            schema(json!({ "include_details": { "type": "boolean", "default": false, "description": "Add the detail lines of each check." } }), &[]),
        ),
        read(
            "installed_apps",
            "Installed apps",
            "Installed programs: name, version, publisher, install date and size. No uninstall commands.",
            schema(
                json!({
                    "query": { "type": "string", "maxLength": 64, "description": "Part of the name or publisher." },
                    "sort_by": { "type": "string", "enum": ["name", "installed", "size"], "default": "name" },
                    "limit": limit_prop(50, 200)
                }),
                &[],
            ),
        ),
        read(
            "recent_health_findings",
            "Health findings",
            "What the app's self-healing checks found recently (stopped services, low disk, a program hogging the PC, GPU heat, battery, crashes), with a plain explanation and what to do. Open problems come first.",
            schema(json!({ "limit": limit_prop(15, 50) }), &[]),
        ),
        read(
            "process_modules",
            "Process details and modules",
            "Per-process detail: image path, start time, thread count, handle count, integrity level, digital signature (signed and signer, signed by Windows catalog, unsigned, invalid) and the loaded modules (DLLs). Fields Windows only gives to administrators say 'access denied (needs admin)'.",
            schema(
                json!({
                    "pid": { "type": "integer", "minimum": 0 },
                    "limit": limit_prop(200, 1000)
                }),
                &["pid"],
            ),
        ),
        read(
            "find_dll",
            "Find which process has a DLL or file loaded",
            "Lists the processes that have a loaded module whose name or path contains the text, for example version.dll. Protected processes that cannot be read without administrator rights are counted separately.",
            schema(
                json!({
                    "query": { "type": "string", "minLength": 2, "maxLength": 64, "description": "Part of a DLL or file name or path." },
                    "limit": limit_prop(50, 200)
                }),
                &["query"],
            ),
        ),
        read(
            "process_signatures",
            "Process signatures",
            "Digital signature of each running program: signed (with signer), signed through a Windows catalog, unsigned, invalid or not available. Unsigned programs are highlighted in the app; use only_unsigned to list them.",
            schema(
                json!({
                    "only_unsigned": { "type": "boolean", "default": false },
                    "query": { "type": "string", "maxLength": 64, "description": "Part of the program name." },
                    "limit": limit_prop(100, 500)
                }),
                &[],
            ),
        ),
        read(
            "network_endpoints",
            "Network endpoints",
            "TCP and UDP endpoints (IPv4 and IPv6) with local and remote address and port, TCP state and the owning process. Filter by protocol, by process id, or by text (process name, address, port, state). IP addresses that identify this PC or its network are redacted.",
            schema(
                json!({
                    "protocol": { "type": "string", "enum": ["all", "tcp", "udp", "listening"], "default": "all" },
                    "pid": { "type": "integer", "minimum": 0 },
                    "query": { "type": "string", "maxLength": 64 },
                    "limit": limit_prop(100, 500)
                }),
                &[],
            ),
        ),
        read(
            "startup_entries",
            "Startup entries",
            "Read-only list of what starts automatically: Run and RunOnce keys (HKCU and HKLM), Startup folders, scheduled tasks that run at logon or boot, and auto-start services, each with its program path (no arguments) and digital signature.",
            schema(
                json!({
                    "query": { "type": "string", "maxLength": 64 },
                    "only_unsigned": { "type": "boolean", "default": false },
                    "limit": limit_prop(100, 500)
                }),
                &[],
            ),
        ),
        read(
            "memory_breakdown",
            "Memory breakdown",
            "Physical memory (total, in use, available, cached, free), commit charge and limit, kernel paged and nonpaged memory, and the processes using the most private bytes with working set and peak working set. Processes Windows only shows to administrators are counted.",
            schema(json!({ "limit": limit_prop(20, 200) }), &[]),
        ),
        read(
            "disk_usage",
            "Disk usage of a folder",
            "Sizes of a local folder and its largest sub-folders and files (read-only). Links and junctions are not followed. depth 0 to 3 controls how many levels are listed. Personal profile folder names are replaced with placeholders.",
            schema(
                json!({
                    "path": { "type": "string", "maxLength": 260, "description": "Full path of a local folder, for example C:\\Users." },
                    "depth": { "type": "integer", "minimum": 0, "maximum": 3, "default": 1 },
                    "limit": limit_prop(20, 60)
                }),
                &["path"],
            ),
        ),
        read(
            "who_uses_file",
            "Which program has a file open",
            "Lists the programs that have a file open or loaded, using the Windows Restart Manager (read-only; nothing is closed).",
            schema(json!({ "path": { "type": "string", "maxLength": 260, "description": "Full path of a local file." } }), &["path"]),
        ),
        read(
            "trust_check",
            "Trust check",
            "Running programs and startup entries whose file is unsigned or has a signature that does not verify, with a location hint (Temp, Downloads, AppData). Offline; nothing is sent to VirusTotal.",
            schema(json!({ "limit": limit_prop(50, 500) }), &[]),
        ),
        Def {
            name: "end_process",
            title: "End a process",
            description: "ENDS a running program (unsaved work in it is lost). Needs the person's confirmation every time; Windows and security programs are refused. \
Give the PID and the exact program name. Without confirmation support in the client, the first call returns a preview and a confirm_token; repeat the call with the token only after the person agrees.",
            schema: schema(
                json!({
                    "pid": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "description": "Program name exactly as listed, for example chrome.exe." },
                    "confirm_token": { "type": "string", "description": "Only from the preview of this same action." }
                }),
                &["pid", "name"],
            ),
            action: true,
            destructive: true,
        },
        Def {
            name: "suspend_process",
            title: "Suspend a process",
            description: "PAUSES every thread of a running program until it is resumed. Needs the person's confirmation every time; Windows and security programs are refused. Give the PID and the exact program name. Without confirmation support in the client, the first call returns a preview and a confirm_token; repeat the call with the token only after the person agrees.",
            schema: schema(
                json!({
                    "pid": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "description": "Program name exactly as listed." },
                    "confirm_token": { "type": "string", "description": "Only from the preview of this same action." }
                }),
                &["pid", "name"],
            ),
            action: true,
            destructive: false,
        },
        Def {
            name: "resume_process",
            title: "Resume a process",
            description: "Lets a suspended program run again. Needs the person's confirmation every time. Same confirmation rules as suspend_process.",
            schema: schema(
                json!({
                    "pid": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "description": "Program name exactly as listed." },
                    "confirm_token": { "type": "string", "description": "Only from the preview of this same action." }
                }),
                &["pid", "name"],
            ),
            action: true,
            destructive: false,
        },
        Def {
            name: "end_process_tree",
            title: "End a process tree",
            description: "ENDS a running program and every process it started (unsaved work in them is lost). Needs the person's confirmation every time; Windows and security programs are refused, and protected child processes are skipped. Give the PID and the exact program name. Without confirmation support in the client, the first call returns a preview and a confirm_token; repeat the call with the token only after the person agrees.",
            schema: schema(
                json!({
                    "pid": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "description": "Program name exactly as listed." },
                    "confirm_token": { "type": "string", "description": "Only from the preview of this same action." }
                }),
                &["pid", "name"],
            ),
            action: true,
            destructive: true,
        },
        Def {
            name: "open_settings_page",
            title: "Open a Windows Settings page",
            description: "Opens one of a fixed list of Windows Settings pages on the person's screen (needs their confirmation).",
            schema: schema(
                json!({
                    "page": { "type": "string", "enum": actions::page_names() },
                    "confirm_token": { "type": "string", "description": "Only from the preview of this same action." }
                }),
                &["page"],
            ),
            action: true,
            destructive: false,
        },
    ]
}

pub fn exists(name: &str, allow_actions: bool) -> bool {
    defs().iter().any(|d| d.name == name && (allow_actions || !d.action))
}

pub fn list(allow_actions: bool) -> Vec<Value> {
    defs()
        .into_iter()
        .filter(|d| allow_actions || !d.action)
        .map(|d| {
            json!({
                "name": d.name,
                "title": d.title,
                "description": d.description,
                "inputSchema": d.schema,
                "annotations": {
                    "title": d.title,
                    "readOnlyHint": !d.action,
                    "destructiveHint": d.destructive,
                    "idempotentHint": !d.action,
                    "openWorldHint": false
                }
            })
        })
        .collect()
}

pub fn call(srv: &mut Server, io: &mut dyn Io, name: &str, args: &Value) -> Result<Value, String> {
    let h: &dyn Host = srv.host.as_ref();
    match name {
        "system_summary" => Ok(system_summary(h)),
        "snapshot_processes" => snapshot_processes(h, &srv.red, args),
        "quick_status" => quick_status(h, args),
        "list_top_processes" => list_top_processes(h, args),
        "get_process" => get_process(h, args, srv.allow_actions),
        "process_tree" => process_tree(h, args),
        "gpu_status" => Ok(gpu_status(h)),
        "battery_status" => Ok(battery_status(h)),
        "battery_history" => battery_history(h, args),
        "usage_trends" => usage_trends(h, args),
        "startup_apps" => Ok(startup_apps(h)),
        "services_summary" => services_summary(h, args),
        "security_status" => Ok(security_status(h, args)),
        "installed_apps" => installed_apps(h, args),
        "recent_health_findings" => recent_health_findings(h, args),
        "process_modules" => super::inspect_tools::process_modules(h, args),
        "find_dll" => super::inspect_tools::find_dll(h, args),
        "process_signatures" => super::inspect_tools::process_signatures(h, args),
        "network_endpoints" => super::inspect_tools::network_endpoints(h, args),
        "startup_entries" => super::inspect_tools::autoruns(h, args),
        "memory_breakdown" => super::sysx_tools::memory_breakdown(h, args),
        "disk_usage" => super::sysx_tools::disk_usage(h, args),
        "who_uses_file" => super::sysx_tools::who_uses_file(h, args),
        "trust_check" => super::sysx_tools::trust_check(h, args),
        "end_process" => actions::end_process(srv, io, args),
        "open_settings_page" => actions::open_settings_page(srv, io, args),
        "suspend_process" => actions::process_action(srv, io, args, actions::ProcAction::Suspend),
        "resume_process" => actions::process_action(srv, io, args, actions::ProcAction::Resume),
        "end_process_tree" => actions::process_action(srv, io, args, actions::ProcAction::EndTree),
        _ => Err(format!("unknown tool {name}")),
    }
}

// ---------------------------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------------------------

pub(super) fn int_arg(a: &Value, key: &str, default: u32, min: u32, max: u32) -> Result<u32, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .map(|n| n.clamp(u64::from(min), u64::from(max)) as u32)
            .ok_or_else(|| format!("{key} must be a whole number from {min} to {max}")),
    }
}

pub(super) fn opt_pid(a: &Value, key: &str) -> Result<Option<u32>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| format!("{key} must be a process id (a whole number)"))
        }
    }
}

pub(super) fn enum_arg(a: &Value, key: &str, allowed: &[&'static str], default: &'static str) -> Result<&'static str, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_str()
            .and_then(|s| allowed.iter().find(|x| x.eq_ignore_ascii_case(s)).copied())
            .ok_or_else(|| format!("{key} must be one of: {}", allowed.join(", "))),
    }
}

pub(super) fn bool_arg(a: &Value, key: &str, default: bool) -> Result<bool, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

pub(super) fn text_arg(a: &Value, key: &str) -> Result<Option<String>, String> {
    text_arg_max(a, key, 64)
}

/// Path arguments (`disk_usage`, `who_uses_file`) honour the schema maxLength of 260.
/// Over-length values are rejected instead of silently truncated.
pub(super) fn path_arg(a: &Value, key: &str) -> Result<Option<String>, String> {
    text_arg_max(a, key, 260)
}

pub(super) fn text_arg_max(a: &Value, key: &str, max_chars: usize) -> Result<Option<String>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let s = v.as_str().ok_or_else(|| format!("{key} must be text"))?;
            let trimmed = s.trim();
            if trimmed.chars().count() > max_chars {
                return Err(format!("{key} is too long (max {max_chars} characters)"));
            }
            Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
        }
    }
}

fn range_arg(a: &Value) -> Result<(Range, &'static str), String> {
    Ok(match enum_arg(a, "range", &["last_hour", "today", "week"], "week")? {
        "last_hour" => (Range::LastHour, "last_hour"),
        "today" => (Range::Today, "today"),
        _ => (Range::Week, "week"),
    })
}

fn r1(x: f32) -> f64 {
    (f64::from(x) * 10.0).round() / 10.0
}

fn r2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn opt(x: Option<f32>) -> Value {
    x.map_or(Value::Null, |v| json!(r1(v)))
}

fn mb(bytes: u64) -> u64 {
    bytes / 1_048_576
}

fn gb(bytes: u64) -> f64 {
    r2(bytes as f64 / 1_073_741_824.0)
}

fn stamp(ts: i64) -> String {
    crate::cmd::local_stamp(ts)
}

fn percent(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        r1((a as f64 * 100.0 / b as f64) as f32)
    }
}

// ---------------------------------------------------------------------------------------------
// System, processes, GPU
// ---------------------------------------------------------------------------------------------

fn group_json(g: &insight::Group) -> Value {
    json!({ "name": g.name, "instances": g.count, "cpu_percent": r1(g.cpu), "memory_mb": mb(g.mem_bytes) })
}

pub fn gpu_json(g: &crate::gpu::GpuSample) -> Value {
    json!({
        "index": g.index,
        "name": g.name,
        "driver": g.driver,
        "utilization_percent": opt(g.util),
        "temperature_c": opt(g.temp),
        "memory_used_mb": opt(g.mem_used_mb),
        "memory_total_mb": opt(g.mem_total_mb),
        "power_w": opt(g.power_w),
        "power_limit_w": opt(g.power_limit_w),
        "core_clock_mhz": opt(g.sm_mhz),
        "memory_clock_mhz": opt(g.mem_mhz),
        "fan_percent": opt(g.fan_pct)
    })
}

pub fn gpu_status(h: &dyn Host) -> Value {
    match h.gpus() {
        Ok(list) if !list.is_empty() => json!({ "available": true, "gpus": list.iter().map(gpu_json).collect::<Vec<_>>() }),
        Ok(_) => json!({ "available": false, "reason": "no GPU was listed" }),
        Err(e) => json!({ "available": false, "reason": clip_text(&e, 200) }),
    }
}

pub fn system_summary(h: &dyn Host) -> Value {
    let s = h.stats();
    let groups = insight::groups(&s.rows, std::process::id());
    let (batt, _) = h.battery();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "cpu": { "model": s.cpu_brand, "logical_cores": s.per_core.len(), "usage_percent": r1(s.total_cpu) },
        "memory": {
            "used_gb": gb(s.mem_used), "total_gb": gb(s.mem_total), "used_percent": percent(s.mem_used, s.mem_total),
            "page_file_used_gb": gb(s.swap_used), "page_file_total_gb": gb(s.swap_total)
        },
        "disks": s.disk_rows.iter().map(|d| json!({
            "drive": d.mount, "total_gb": gb(d.total), "free_gb": gb(d.free), "used_percent": percent(d.used, d.total)
        })).collect::<Vec<_>>(),
        "disk_io": { "read_mb_per_s": r2(s.disk_read_bps / 1_048_576.0), "write_mb_per_s": r2(s.disk_write_bps / 1_048_576.0) },
        "network": { "down_mb_per_s": r2(s.net_down_bps / 1_048_576.0), "up_mb_per_s": r2(s.net_up_bps / 1_048_576.0) },
        "uptime": { "seconds": s.uptime_secs, "text": fmt_uptime(s.uptime_secs) },
        "process_count": s.rows.len(),
        "top_cpu": insight::top_cpu(&groups, 3).iter().map(group_json).collect::<Vec<_>>(),
        "top_memory": insight::top_mem(&groups, 3).iter().map(group_json).collect::<Vec<_>>(),
        "gpu": gpu_status(h),
        "battery": match batt {
            Some(r) => json!({ "present": true, "percent": r1(r.percent), "state": r.state.label(), "on_ac": r.on_ac, "time": r.time_text() }),
            None => json!({ "present": false }),
        }
    })
}

pub fn quick_status(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let with_battery = bool_arg(a, "include_battery", true)?;
    let s = h.stats();
    let battery = if with_battery {
        match h.battery().0 {
            Some(r) => json!({ "present": true, "percent": r1(r.percent), "state": r.state.label(), "on_ac": r.on_ac }),
            None => json!({ "present": false }),
        }
    } else {
        Value::Null
    };
    Ok(json!({
        "cpu_percent": r1(s.total_cpu),
        "memory_percent": percent(s.mem_used, s.mem_total),
        "memory_used_gb": gb(s.mem_used),
        "memory_total_gb": gb(s.mem_total),
        "process_count": s.rows.len(),
        "battery": battery
    }))
}

#[derive(Default)]
struct Agg {
    name: String,
    count: usize,
    cpu: f32,
    mem: u64,
    disk: f64,
    pid: u32,
    best: f64,
}

fn metric(r: &ProcRow, sort: &str) -> f64 {
    match sort {
        "memory" => r.mem_bytes as f64,
        "disk" => r.disk_bps,
        _ => f64::from(r.cpu),
    }
}

fn row_json(r: &ProcRow) -> Value {
    json!({
        "pid": r.pid,
        "name": clip_text(&r.name, 64),
        "cpu_percent": r1(r.cpu),
        "memory_mb": mb(r.mem_bytes),
        "disk_kb_per_s": r1((r.disk_bps / 1024.0) as f32),
        "protected": procs::protection(r.pid, &r.name) != Protection::None
    })
}

/// Room for the answer inside MAX_TEXT (the server cuts anything longer, which would break the JSON).
const SNAPSHOT_BUDGET: usize = 90_000;

/// The snapshot as a client gets it: JSON (an object) or the Markdown report (plain text).
pub fn snapshot_processes(h: &dyn Host, red: &crate::agents::Redactor, a: &Value) -> Result<Value, String> {
    let format = enum_arg(a, "format", &["json", "md"], "json")?;
    let top_n = int_arg(a, "top_n", crate::snapshot::DEFAULT_TOP_N as u32, 1, crate::snapshot::MAX_TOP_N as u32)? as usize;
    let snap = crate::snapshot::build(h, red, top_n);
    if snap.processes.is_empty() {
        return Err("Windows returned no process data".to_owned());
    }
    if format == "md" {
        let snap = snap.fit(SNAPSHOT_BUDGET, |s| s.to_markdown().chars().count());
        Ok(Value::String(snap.to_markdown()))
    } else {
        let snap = snap.fit(SNAPSHOT_BUDGET, |s| s.to_json_compact().chars().count());
        serde_json::to_value(&snap).map_err(|e| e.to_string())
    }
}

pub fn list_top_processes(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let sort = enum_arg(a, "sort_by", &["cpu", "memory", "disk"], "cpu")?;
    let limit = int_arg(a, "limit", 10, 1, 50)? as usize;
    let grouped = bool_arg(a, "group_by_name", true)?;
    let s = h.stats();
    if s.rows.is_empty() {
        return Err("Windows returned no process data".to_owned());
    }
    let list: Vec<Value> = if grouped {
        let mut map: HashMap<String, Agg> = HashMap::new();
        for r in &s.rows {
            let g = map.entry(r.name.to_ascii_lowercase()).or_default();
            if g.count == 0 {
                g.name = clip_text(&r.name, 64);
                g.best = -1.0;
            }
            g.count += 1;
            g.cpu += r.cpu.max(0.0);
            g.mem += r.mem_bytes;
            g.disk += r.disk_bps;
            if metric(r, sort) > g.best {
                g.best = metric(r, sort);
                g.pid = r.pid;
            }
        }
        let mut v: Vec<Agg> = map.into_values().collect();
        let key = |g: &Agg| match sort {
            "memory" => g.mem as f64,
            "disk" => g.disk,
            _ => f64::from(g.cpu),
        };
        v.sort_by(|a, b| key(b).total_cmp(&key(a)).then_with(|| a.name.cmp(&b.name)));
        v.iter()
            .take(limit)
            .map(|g| {
                json!({
                    "name": g.name, "instances": g.count, "cpu_percent": r1(g.cpu), "memory_mb": mb(g.mem),
                    "disk_kb_per_s": r1((g.disk / 1024.0) as f32), "largest_instance_pid": g.pid
                })
            })
            .collect()
    } else {
        let mut v: Vec<&ProcRow> = s.rows.iter().collect();
        v.sort_by(|a, b| metric(b, sort).total_cmp(&metric(a, sort)).then_with(|| a.pid.cmp(&b.pid)));
        v.into_iter().take(limit).map(row_json).collect()
    };
    Ok(json!({ "sort_by": sort, "grouped": grouped, "total_processes": s.rows.len(), "processes": list }))
}

fn name_of(s: &Stats, pid: u32) -> Option<String> {
    s.rows.iter().find(|r| r.pid == pid).map(|r| clip_text(&r.name, 64))
}

pub fn get_process(h: &dyn Host, a: &Value, allow_actions: bool) -> Result<Value, String> {
    let pid = opt_pid(a, "pid")?.ok_or("pid is required")?;
    let s = h.stats();
    let Some(row) = s.rows.iter().find(|r| r.pid == pid) else {
        return Err(format!("no program with PID {pid} is running"));
    };
    let meta = h.proc_meta();
    let me = meta.iter().find(|m| m.pid == pid);
    let kids: Vec<Value> =
        meta.iter().filter(|m| m.parent == Some(pid)).take(25).map(|m| json!({ "pid": m.pid, "name": name_of(&s, m.pid) })).collect();
    let kids_total = meta.iter().filter(|m| m.parent == Some(pid)).count();
    let parent = me.and_then(|m| m.parent).map(|p| json!({ "pid": p, "name": name_of(&s, p) }));
    let prot = match procs::protection(pid, &row.name) {
        Protection::None => "none",
        Protection::Warn => "warn (ending it would disrupt the desktop)",
        Protection::Critical => "critical (Windows needs it; never ended)",
    };
    let refusal = actions::refusal(pid, &row.name, me.and_then(|m| m.exe.as_deref()), h.windows_dir().as_deref());
    let same = s.rows.iter().filter(|r| r.name.eq_ignore_ascii_case(&row.name)).count();
    let mut v = row_json(row);
    v["program_path"] = json!(me.and_then(|m| m.exe.clone()));
    v["parent"] = json!(parent);
    v["children"] = json!(kids);
    v["children_total"] = json!(kids_total);
    v["instances_with_same_name"] = json!(same);
    v["started"] = me.filter(|m| m.start_unix > 0).map_or(Value::Null, |m| json!(stamp(m.start_unix as i64)));
    v["running_for"] = me.map_or(Value::Null, |m| json!(fmt_uptime(m.run_secs)));
    v["protection"] = json!(prot);
    v["can_be_ended_via_mcp"] = json!(allow_actions && refusal.is_none());
    if let Some(r) = refusal {
        v["why_not_endable"] = json!(r);
    }
    Ok(v)
}

struct Tree<'a> {
    rows: HashMap<u32, &'a ProcRow>,
    kids: HashMap<u32, Vec<u32>>,
    totals: HashMap<u32, (f32, u64, usize)>,
    max_depth: usize,
    budget: usize,
}

impl Tree<'_> {
    fn total(&mut self, pid: u32, visiting: &mut HashSet<u32>) -> (f32, u64, usize) {
        if let Some(t) = self.totals.get(&pid) {
            return *t;
        }
        if !visiting.insert(pid) {
            return (0.0, 0, 0);
        }
        let r = self.rows.get(&pid).copied();
        let mut t = (r.map_or(0.0, |r| r.cpu.max(0.0)), r.map_or(0, |r| r.mem_bytes), 1usize);
        for k in self.kids.get(&pid).cloned().unwrap_or_default() {
            let c = self.total(k, visiting);
            t = (t.0 + c.0, t.1 + c.1, t.2 + c.2);
        }
        visiting.remove(&pid);
        self.totals.insert(pid, t);
        t
    }

    fn node(&mut self, pid: u32, depth: usize, seen: &mut HashSet<u32>) -> Value {
        seen.insert(pid);
        self.budget = self.budget.saturating_sub(1);
        let t = self.total(pid, &mut HashSet::new());
        let r = self.rows.get(&pid).copied();
        let mut kids: Vec<u32> = self.kids.get(&pid).cloned().unwrap_or_default().into_iter().filter(|k| !seen.contains(k)).collect();
        let mem_of = |s: &mut Self, k: u32| s.total(k, &mut HashSet::new()).1;
        kids.sort_by_key(|k| std::cmp::Reverse(mem_of(self, *k)));
        let total_kids = kids.len();
        let mut shown = Vec::new();
        if depth < self.max_depth {
            for k in kids {
                if self.budget == 0 {
                    break;
                }
                shown.push(self.node(k, depth + 1, seen));
            }
        }
        let hidden = total_kids - shown.len();
        json!({
            "pid": pid,
            "name": r.map_or_else(|| "(exited)".to_owned(), |r| clip_text(&r.name, 64)),
            "cpu_percent": r.map_or(0.0, |r| r1(r.cpu)),
            "memory_mb": r.map_or(0, |r| mb(r.mem_bytes)),
            "branch": { "processes": t.2, "cpu_percent": r1(t.0), "memory_mb": mb(t.1) },
            "children": shown,
            "children_not_shown": hidden
        })
    }
}

/// Builds the tree from the process list and the parent links.
pub fn build_tree(s: &Stats, meta: &[ProcMeta], root: Option<u32>, max_depth: usize, max_nodes: usize) -> Result<Value, String> {
    let rows: HashMap<u32, &ProcRow> = s.rows.iter().map(|r| (r.pid, r)).collect();
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut has_parent: HashSet<u32> = HashSet::new();
    for m in meta {
        if let Some(p) = m.parent {
            if p != m.pid && rows.contains_key(&p) && rows.contains_key(&m.pid) {
                kids.entry(p).or_default().push(m.pid);
                has_parent.insert(m.pid);
            }
        }
    }
    let mut t = Tree { rows, kids, totals: HashMap::new(), max_depth, budget: max_nodes };
    let mut seen = HashSet::new();
    if let Some(root) = root {
        if !t.rows.contains_key(&root) {
            return Err(format!("no program with PID {root} is running"));
        }
        return Ok(json!({ "roots": [t.node(root, 1, &mut seen)] }));
    }
    let mut roots: Vec<u32> = t.rows.keys().copied().filter(|p| !has_parent.contains(p)).collect();
    roots.sort_by_key(|p| (std::cmp::Reverse(t.total(*p, &mut HashSet::new()).1), *p));
    // Programs only reachable through a parent loop (a reused PID) would vanish: add them as roots too.
    let mut rest: Vec<u32> = t.rows.keys().copied().filter(|p| has_parent.contains(p)).collect();
    rest.sort_by_key(|p| (std::cmp::Reverse(t.rows.get(p).map_or(0, |r| r.mem_bytes)), *p));
    let total_roots = roots.len();
    let mut out = Vec::new();
    for r in roots {
        if t.budget == 0 {
            break;
        }
        out.push(t.node(r, 1, &mut seen));
    }
    let mut hidden = total_roots.saturating_sub(out.len());
    for r in rest {
        if seen.contains(&r) {
            continue;
        }
        if t.budget == 0 {
            hidden += 1;
            continue;
        }
        out.push(t.node(r, 1, &mut seen));
    }
    Ok(json!({ "roots": out, "roots_not_shown": hidden }))
}

pub fn process_tree(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let root = opt_pid(a, "root_pid")?;
    let depth = int_arg(a, "max_depth", 3, 1, 6)? as usize;
    let nodes = int_arg(a, "max_nodes", 60, 1, 200)? as usize;
    let s = h.stats();
    let meta = h.proc_meta();
    build_tree(&s, &meta, root, depth, nodes)
}

// ---------------------------------------------------------------------------------------------
// Battery and usage
// ---------------------------------------------------------------------------------------------

pub fn reading_json(r: &Reading) -> Value {
    json!({
        "present": true,
        "percent": r1(r.percent),
        "state": r.state.label(),
        "on_ac": r.on_ac,
        "power_w": r1(r.watts),
        "power_text": r.rate_text(),
        "time": r.time_text(),
        "health_percent": opt(r.health_pct),
        "wear_percent": opt(r.wear_pct),
        "cycles": r.cycles,
        "design_capacity_wh": opt(r.design_wh),
        "full_charge_capacity_wh": opt(r.full_wh),
        "remaining_wh": opt(r.remaining_wh),
        "voltage_v": opt(r.voltage_v),
        "chemistry": r.chemistry,
        "power_mode": r.power_mode.label(),
        "battery_saver": r.saver,
        "critical": r.critical,
        "assessment": r.health_pct.map(|hp| battery::health_sentence(hp, r.cycles))
    })
}

pub fn battery_status(h: &dyn Host) -> Value {
    match h.battery() {
        (Some(r), note) => {
            let mut v = reading_json(&r);
            if let Some(n) = note {
                v["note"] = json!(clip_text(&n, 200));
            }
            v
        }
        (None, note) => {
            json!({ "present": false, "note": note.map_or_else(|| "This PC has no battery.".to_owned(), |n| clip_text(&n, 200)) })
        }
    }
}

pub fn battery_stats_json(hist: &History, now: i64, range: Range, full_wh: Option<f32>) -> Value {
    let from = range.start(now, crate::cmd::local_offset_secs());
    let mins = hist.minutes_since(from, now);
    let st = battery::stats(&mins, full_wh);
    if st.covered == 0 {
        return json!({ "covered_minutes": 0, "note": "No battery readings were saved for this period (a desktop PC, or the app has not been running)." });
    }
    json!({
        "covered_minutes": st.covered,
        "minutes_on_battery": st.on_battery_min,
        "minutes_on_ac": st.on_ac_min,
        "average_power_on_battery_w": opt(st.avg_drain_w),
        "percent_lost_per_hour_on_battery": opt(st.drain_pct_per_hour),
        "typical_runtime_hours": opt(st.typical_runtime_h),
        "charge_sessions": st.charge_sessions,
        "lowest_percent": opt(st.min_pct),
        "highest_percent": opt(st.max_pct),
        "note": if st.on_battery_min < battery::MIN_DRAIN_MINUTES { "Too little time on battery in this period for drain figures." } else { "" }
    })
}

pub fn battery_history(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let (range, label) = range_arg(a)?;
    let now = h.now();
    let hist = h.history(now);
    let full = h.battery().0.and_then(|r| r.full_wh);
    let mut v = battery_stats_json(&hist, now, range, full);
    v["range"] = json!(label);
    Ok(v)
}

fn stat_json(s: Option<crate::usage::Stat>) -> Value {
    s.map_or(Value::Null, |s| json!({ "average_percent": r1(s.avg), "peak_percent": r1(s.peak), "minutes_with_data": s.minutes }))
}

pub fn usage_json(hist: &History, now: i64, range: Range) -> Value {
    let off = crate::cmd::local_offset_secs();
    let st = hist.stats(now, range, off);
    let busy = hist.busy(now, range, off, Metric::Cpu, 80.0);
    let hour =
        |m| hist.busiest_hour(now, range, off, m).map(|(hr, avg)| json!({ "hour": insight::hour_text(hr), "average_percent": r1(avg) }));
    let series = hist.series(now, range, off);
    let step = series.len().div_ceil(24).max(1);
    let points: Vec<Value> = series
        .iter()
        .step_by(step)
        .map(|p| json!({ "time": stamp(p.t), "cpu": opt(p.cpu), "memory": opt(p.ram), "gpu": opt(p.gpu) }))
        .collect();
    json!({
        "minutes_with_data": st.covered,
        "enough_data": st.ready(),
        "cpu": stat_json(st.cpu),
        "memory": stat_json(st.ram),
        "gpu": stat_json(st.gpu),
        "video_memory": stat_json(st.vram),
        "video_memory_total_mb": st.vram_total_mb,
        "cpu_above_80_percent": { "minutes": busy.over, "of_minutes": busy.covered },
        "busiest_hour_cpu": hour(Metric::Cpu),
        "busiest_hour_memory": hour(Metric::Ram),
        "series": points
    })
}

pub fn usage_trends(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let (range, label) = range_arg(a)?;
    let now = h.now();
    let mut v = usage_json(&h.history(now), now, range);
    v["range"] = json!(label);
    Ok(v)
}

// ---------------------------------------------------------------------------------------------
// Startup, services, security, apps
// ---------------------------------------------------------------------------------------------

pub fn startup_apps(h: &dyn Host) -> Value {
    let items = h.startup_items();
    json!({
        "count": items.len(),
        "items": items.iter().take(100).map(|i| json!({ "where": i.source, "name": clip_text(&i.name, 80), "program": clip_text(i.program.as_str(), 260) })).collect::<Vec<_>>()
    })
}

pub fn services_summary(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let filter = enum_arg(a, "filter", &["problems", "running", "stopped", "all"], "problems")?;
    let query = text_arg(a, "query")?.map(|q| q.to_ascii_lowercase());
    let limit = int_arg(a, "limit", 25, 1, 100)? as usize;
    let list = h.services()?;
    let running = |s: &crate::manage::Service| s.state.eq_ignore_ascii_case("running");
    let problem = |s: &crate::manage::Service| s.should_be_running() && !running(s);
    let shown: Vec<&crate::manage::Service> = list
        .iter()
        .filter(|s| match filter {
            "problems" => problem(s),
            "running" => running(s),
            "stopped" => !running(s),
            _ => true,
        })
        .filter(|s| query.as_ref().is_none_or(|q| s.name.to_ascii_lowercase().contains(q) || s.display.to_ascii_lowercase().contains(q)))
        .collect();
    Ok(json!({
        "total": list.len(),
        "running": list.iter().filter(|s| running(s)).count(),
        "stopped": list.iter().filter(|s| !running(s)).count(),
        "automatic": list.iter().filter(|s| s.start.eq_ignore_ascii_case("auto")).count(),
        "automatic_but_stopped_should_be_running": list.iter().filter(|s| problem(s)).count(),
        "filter": filter,
        "matching": shown.len(),
        "services": shown.iter().take(limit).map(|s| json!({
            "name": s.name, "display_name": clip_text(&s.display, 80), "state": s.state, "start_type": s.start,
            "delayed_start": s.delayed, "starts_on_demand": s.trigger_start,
            "critical_for_windows": crate::manage::service_protected(&s.name)
        })).collect::<Vec<_>>()
    }))
}

pub fn security_status(h: &dyn Host, a: &Value) -> Value {
    let details = a.get("include_details").and_then(Value::as_bool).unwrap_or(false);
    let (checks, admin, score) = h.security();
    let sev = |s: crate::security::Sev| match s {
        crate::security::Sev::Info => "info",
        crate::security::Sev::Warn => "warning",
        crate::security::Sev::Bad => "problem",
    };
    let list: Vec<Value> = checks
        .iter()
        .map(|c| {
            let mut v = json!({ "check": c.title, "status": c.status.label(), "summary": clip_text(&c.summary, 300) });
            if details {
                v["details"] = json!(c
                    .details
                    .iter()
                    .take(8)
                    .map(|d| json!({ "severity": sev(d.sev), "text": clip_text(&d.text, 240) }))
                    .collect::<Vec<_>>());
            }
            v
        })
        .collect();
    let defender = checks
        .iter()
        .find(|c| c.title.contains("Defender"))
        .map(|c| json!({ "status": c.status.label(), "summary": clip_text(&c.summary, 300) }));
    let count = |st: Status| checks.iter().filter(|c| c.status == st).count();
    json!({
        "score": score,
        "grade": score.map(crate::security::grade),
        "running_as_administrator": admin,
        "passed": count(Status::Pass),
        "warnings": count(Status::Warn),
        "failed": count(Status::Fail),
        "defender": defender,
        "checks": list,
        "note": if admin { "" } else { "Not elevated: some checks (BitLocker, parts of the process inspection) are less complete. Procwell never elevates itself." }
    })
}

pub fn installed_apps(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let query = text_arg(a, "query")?.map(|q| q.to_ascii_lowercase());
    let sort = enum_arg(a, "sort_by", &["name", "installed", "size"], "name")?;
    let limit = int_arg(a, "limit", 50, 1, 200)? as usize;
    let mut list = h.software()?;
    let total = list.len();
    if let Some(q) = &query {
        list.retain(|p| p.name.to_ascii_lowercase().contains(q) || p.publisher.to_ascii_lowercase().contains(q));
    }
    match sort {
        "installed" => list.sort_by(|a, b| b.installed.cmp(&a.installed).then_with(|| a.name.cmp(&b.name))),
        "size" => list.sort_by(|a, b| b.size_kb.cmp(&a.size_kb).then_with(|| a.name.cmp(&b.name))),
        _ => list.sort_by_key(|p| p.name.to_ascii_lowercase()),
    }
    Ok(json!({
        "total_installed": total,
        "matching": list.len(),
        "apps": list.iter().take(limit).map(|p| json!({
            "name": clip_text(&p.name, 100), "version": clip_text(&p.version, 40), "publisher": clip_text(&p.publisher, 80),
            "installed": p.installed, "size_mb": p.size_kb.map(|k| k / 1024), "scope": p.scope
        })).collect::<Vec<_>>()
    }))
}

// ---------------------------------------------------------------------------------------------
// Health findings
// ---------------------------------------------------------------------------------------------

/// What each self-healing check means and what to do, in plain words.
pub fn explain(c: HealCheck) -> (&'static str, &'static str) {
    match c {
        HealCheck::Services => (
            "A Windows service that normally runs all the time stopped. Most stop on purpose; one that keeps stopping can break networking, updates or sound.",
            "Look at it with services_summary. Start it from Procwell's Services page (it may need administrator rights). If it stops again, check the Windows event log.",
        ),
        HealCheck::Ollama => (
            "The local model runtime (Ollama) is installed but is not answering, so local-model features in the app will fail.",
            "Start Ollama again (the app can restart it). If it keeps failing, check for a port clash or a model that does not fit in memory.",
        ),
        HealCheck::Disk => (
            "The system drive is running low on free space. Windows slows down, updates fail and programs crash when it gets very low.",
            "Clear temporary files, empty the Recycle Bin, uninstall unused apps (installed_apps sorted by size) or move large files to another drive.",
        ),
        HealCheck::Hog => (
            "One program has used a large share of CPU or memory for several minutes, which can make the whole PC feel slow.",
            "Look at it with list_top_processes and get_process. Save your work and close it normally; lowering its priority is a gentler option.",
        ),
        HealCheck::GpuTemp => (
            "The GPU ran hotter than the safety limit, usually during long GPU work such as training or gaming.",
            "Check airflow and fans, let it cool, lower the workload or power limit.",
        ),
        HealCheck::Config => (
            "One of the app's settings files was unreadable or damaged. The damaged copy is kept and a good one restored.",
            "Nothing needed. If settings look reset, set them again in the app.",
        ),
        HealCheck::Index => (
            "The 'Know my PC' search index had a problem (missing or out of date).",
            "Rebuild it from the Know my PC page.",
        ),
        HealCheck::Crash => (
            "The app itself did not close cleanly last time.",
            "Use Report a problem in the app so the cause can be found; the crash log stays on this PC.",
        ),
        HealCheck::Battery => (
            "The battery is low, wearing out, or draining faster than usual.",
            "See battery_status and battery_history. Check what is using power (list_top_processes), use the Recommended power mode, and replace a battery below about 70% health.",
        ),
    }
}

pub fn findings_json(h: &dyn Host, limit: usize) -> Value {
    let events = h.heal_events(2000);
    if events.is_empty() {
        return json!({
            "open_problems": [], "recent": [],
            "note": "The self-healing log is empty. Turn on Self-healing in Procwell and leave it running; findings appear here."
        });
    }
    // The newest event per check says whether a problem is still open.
    let mut last: HashMap<&'static str, &crate::heal::Event> = HashMap::new();
    for e in &events {
        if e.kind != EventKind::Check && e.kind != EventKind::Note {
            last.insert(e.check.id(), e);
        }
    }
    let item = |e: &crate::heal::Event| {
        let (what, todo) = explain(e.check);
        json!({
            "time": stamp(e.at),
            "kind": e.kind.id(),
            "check": e.check.title(),
            "text": clip_text(&e.text, 300),
            "what_it_means": what,
            "what_to_do": todo
        })
    };
    let mut open: Vec<&crate::heal::Event> =
        last.values().copied().filter(|e| matches!(e.kind, EventKind::Problem | EventKind::Ask | EventKind::FixFailed)).collect();
    open.sort_by_key(|e| std::cmp::Reverse(e.at));
    let recent: Vec<Value> = events.iter().rev().filter(|e| e.kind.headline()).take(limit).map(item).collect();
    json!({ "open_problems": open.into_iter().map(item).collect::<Vec<_>>(), "recent": recent })
}

pub fn recent_health_findings(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let limit = int_arg(a, "limit", 15, 1, 50)? as usize;
    Ok(findings_json(h, limit))
}

#[cfg(test)]
mod arg_tests {
    use super::{path_arg, text_arg, text_arg_max};
    use serde_json::json;

    #[test]
    fn path_arg_honours_260_and_rejects_longer() {
        let long_ok = "C:\\Users\\dana\\Documents\\".to_owned() + &"a".repeat(200);
        assert!(long_ok.chars().count() <= 260);
        let got = path_arg(&json!({ "path": long_ok }), "path").unwrap().unwrap();
        assert!(got.starts_with(r"C:\Users\dana\Documents\"));

        let too_long = "C:\\".to_owned() + &"b".repeat(260);
        let err = path_arg(&json!({ "path": too_long }), "path").unwrap_err();
        assert!(err.contains("too long"), "{err}");
        assert!(err.contains("260"), "{err}");
    }

    #[test]
    fn text_arg_still_caps_queries_at_64_by_rejecting() {
        let q = "x".repeat(65);
        let err = text_arg(&json!({ "query": q }), "query").unwrap_err();
        assert!(err.contains("too long"), "{err}");
        assert_eq!(text_arg_max(&json!({ "query": "ok" }), "query", 64).unwrap().as_deref(), Some("ok"));
    }

    #[test]
    fn path_arg_does_not_silently_truncate_a_realistic_user_path() {
        let path = r"C:\Users\dana\AppData\Local\Programs\Some Vendor Product\subdir\file with spaces.txt";
        assert!(path.chars().count() > 64);
        assert_eq!(path_arg(&json!({ "path": path }), "path").unwrap().as_deref(), Some(path));
    }
}
