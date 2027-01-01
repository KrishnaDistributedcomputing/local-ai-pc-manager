//! A point-in-time capture of every running process, as one JSON document and one Markdown
//! report, for people and for AI agents (headless monitoring, MCP). Pure: it reads a [Host],
//! redacts with the same [Redactor] the MCP server uses, and renders text. The command line
//! lives in `snapshot_cli`.
//!
//! Schema version 2 (v0.12.0) adds the digital signature of each process, the TCP/UDP endpoints
//! with their owning process, and the startup entries, each with its signature.
//!
//! Not collected, on purpose: command lines (they often hold passwords and tokens), environment
//! variables and open files. Startup entries list the program path without its arguments.

#![forbid(unsafe_code)]
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::agents::Redactor;
use crate::mcp::host::Host;
use crate::procs::fmt_uptime;

/// Bumped only when a field is removed or changes meaning (adding fields does not bump it).
pub const SCHEMA_VERSION: u32 = 2;
/// How many entries the top lists hold unless the caller asks for another number.
pub const DEFAULT_TOP_N: usize = 10;
pub const MAX_TOP_N: usize = 50;

/// The flag thresholds. They are written into every snapshot so a reader knows what `high_cpu` means.
const HIGH_CPU_PERCENT: f64 = 25.0;
const HIGH_MEMORY_MB: u64 = 2048;
const HIGH_MEMORY_PERCENT_OF_RAM: f64 = 10.0;

#[derive(Clone, Debug, Serialize)]
pub struct MemoryBreakdown {
    pub physical_total_mb: f64,
    pub physical_in_use_mb: f64,
    pub physical_available_mb: f64,
    pub cached_mb: f64,
    pub commit_total_mb: f64,
    pub commit_limit_mb: f64,
    pub kernel_paged_mb: f64,
    pub kernel_nonpaged_mb: f64,
}

impl From<&crate::meminfo::SystemMemory> for MemoryBreakdown {
    fn from(s: &crate::meminfo::SystemMemory) -> Self {
        let mb = |b: u64| (b as f64 / 1_048_576.0 * 10.0).round() / 10.0;
        Self {
            physical_total_mb: mb(s.physical_total),
            physical_in_use_mb: mb(s.in_use()),
            physical_available_mb: mb(s.physical_available),
            cached_mb: mb(s.cached),
            commit_total_mb: mb(s.commit_total),
            commit_limit_mb: mb(s.commit_limit),
            kernel_paged_mb: mb(s.kernel_paged),
            kernel_nonpaged_mb: mb(s.kernel_nonpaged),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub generator: String,
    /// ISO 8601, UTC.
    pub timestamp: String,
    pub timestamp_unix: i64,
    pub host: HostInfo,
    pub flag_rules: FlagRules,
    pub summary: Summary,
    pub processes: Vec<Proc>,
    /// TCP and UDP endpoints (schema version 2).
    pub network_endpoints: Vec<NetEndpoint>,
    /// Set when the endpoint tables could not be read.
    pub network_note: Option<String>,
    /// What starts automatically (schema version 2).
    pub startup_entries: Vec<StartupEntry>,
    /// Physical memory and commit charge (v0.14.0). Missing when Windows did not report it.
    pub memory_breakdown: Option<MemoryBreakdown>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Signature {
    /// signed, signed_catalog, unsigned, invalid or unavailable.
    pub status: String,
    /// The signer's name, when the file carries an embedded signature.
    pub signer: Option<String>,
}

impl From<&crate::inspect::SigInfo> for Signature {
    fn from(s: &crate::inspect::SigInfo) -> Self {
        use crate::inspect::Sig;
        let status = match s.status {
            Sig::NotChecked => "not_checked",
            Sig::Signed => "signed",
            Sig::SignedCatalog => "signed_catalog",
            Sig::Unsigned => "unsigned",
            Sig::Invalid => "invalid",
            Sig::Unavailable => "unavailable",
        };
        Signature { status: status.to_owned(), signer: s.signer.clone() }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct NetEndpoint {
    pub protocol: String,
    pub local_address: String,
    pub local_port: u16,
    pub remote_address: Option<String>,
    pub remote_port: Option<u16>,
    pub state: String,
    pub pid: u32,
    pub process: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StartupEntry {
    pub kind: String,
    pub location: String,
    pub name: String,
    /// Program path without arguments; empty when it could not be worked out.
    pub program: String,
    pub enabled: bool,
    pub signature: Signature,
}

#[derive(Clone, Debug, Serialize)]
pub struct HostInfo {
    pub os: String,
    pub cpu_model: String,
    pub cpu_logical_cores: usize,
    pub cpu_usage_percent: f64,
    pub memory_total_mb: f64,
    pub memory_used_mb: f64,
    pub memory_used_percent: f64,
    pub uptime_seconds: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct FlagRules {
    pub high_cpu_percent: f64,
    pub high_memory_mb: u64,
    pub high_memory_percent_of_ram: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    /// Every process that was running (the list below can be shorter, see `processes_omitted`).
    pub process_count: usize,
    pub processes_omitted: usize,
    pub flagged_count: usize,
    pub top_n: usize,
    pub top_cpu: Vec<TopCpu>,
    pub top_memory: Vec<TopMemory>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TopCpu {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct TopMemory {
    pub pid: u32,
    pub name: String,
    pub memory_mb: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Proc {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe_path: Option<String>,
    /// Share of the whole CPU (all cores), 0 to 100.
    pub cpu_percent: f64,
    pub memory_mb: f64,
    /// ISO 8601, UTC; null when Windows does not say.
    pub start_time: Option<String>,
    pub status: String,
    pub flags: Vec<String>,
    /// Digital signature of the program file (schema version 2).
    pub signature: Signature,
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn mb(bytes: u64) -> f64 {
    r1(bytes as f64 / 1_048_576.0)
}

/// `2026-12-14T18:40:05Z`.
pub fn iso_utc(ts: i64) -> String {
    let (y, mo, d, h, mi) = crate::cmd::civil(ts.clamp(-62_135_596_800, 253_402_300_799));
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{:02}Z", ts.rem_euclid(60))
}

fn in_temp_folder(exe: &str) -> bool {
    let p = exe.replace('/', "\\").to_ascii_lowercase();
    p.contains("\\temp\\") || p.contains("\\tmp\\")
}

/// The simple, cheap rules. `exe` is the real (not yet redacted) path.
pub fn flags_for(pid: u32, cpu_percent: f64, mem_bytes: u64, mem_total: u64, exe: Option<&str>) -> Vec<String> {
    let mut f = Vec::new();
    if pid == 0 {
        return f; // the idle "process" is not a program
    }
    if cpu_percent >= HIGH_CPU_PERCENT {
        f.push("high_cpu".to_owned());
    }
    let pct = if mem_total == 0 { 0.0 } else { mem_bytes as f64 * 100.0 / mem_total as f64 };
    if mem_bytes >= HIGH_MEMORY_MB << 20 || pct >= HIGH_MEMORY_PERCENT_OF_RAM {
        f.push("high_memory".to_owned());
    }
    if exe.is_some_and(in_temp_folder) {
        f.push("running_from_temp".to_owned());
    }
    f
}

/// Captures every process now (about a second: CPU use needs two readings). Every string in the
/// result has been through `red`.
pub fn build(h: &dyn Host, red: &Redactor, top_n: usize) -> Snapshot {
    let top_n = top_n.clamp(1, MAX_TOP_N);
    let now = h.now();
    let s = h.stats();
    let meta: HashMap<u32, crate::mcp::host::ProcMeta> = h.proc_meta().into_iter().map(|m| (m.pid, m)).collect();
    let clean = |x: &str| red.apply(x);
    let exe_paths: Vec<String> = meta.values().filter_map(|m| m.exe.clone()).collect();
    let sigs = h.signatures(&exe_paths);
    let no_sig = crate::inspect::SigInfo { status: crate::inspect::Sig::Unavailable, signer: None };

    let mut processes: Vec<Proc> = s
        .rows
        .iter()
        .map(|r| {
            let m = meta.get(&r.pid);
            let cpu = r1(f64::from(r.cpu.max(0.0)));
            let exe = m.and_then(|m| m.exe.as_deref());
            Proc {
                pid: r.pid,
                parent_pid: m.and_then(|m| m.parent),
                name: clean(&r.name),
                exe_path: exe.map(clean),
                cpu_percent: cpu,
                memory_mb: mb(r.mem_bytes),
                start_time: m.filter(|m| m.start_unix > 0).map(|m| iso_utc(m.start_unix as i64)),
                status: m.map_or_else(|| "unknown".to_owned(), |m| clean(&m.status)),
                flags: flags_for(r.pid, cpu, r.mem_bytes, s.mem_total, exe),
                signature: Signature::from(exe.and_then(|e| sigs.get(e)).unwrap_or(&no_sig)),
            }
        })
        .collect();
    processes.sort_by_key(|p| p.pid);

    let mut by_cpu: Vec<&Proc> = processes.iter().collect();
    by_cpu.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent).then(a.pid.cmp(&b.pid)));
    let top_cpu = by_cpu.iter().take(top_n).map(|p| TopCpu { pid: p.pid, name: p.name.clone(), cpu_percent: p.cpu_percent }).collect();
    let mut by_mem: Vec<&Proc> = processes.iter().collect();
    by_mem.sort_by(|a, b| b.memory_mb.total_cmp(&a.memory_mb).then(a.pid.cmp(&b.pid)));
    let top_memory = by_mem.iter().take(top_n).map(|p| TopMemory { pid: p.pid, name: p.name.clone(), memory_mb: p.memory_mb }).collect();

    let (network_endpoints, network_note) = match h.endpoints() {
        Ok(list) => (
            list.iter()
                .map(|e| {
                    let remote = !e.remote().is_empty();
                    NetEndpoint {
                        protocol: e.proto.label().to_owned(),
                        local_address: clean(&e.local_addr),
                        local_port: e.local_port,
                        remote_address: remote.then(|| clean(&e.remote_addr)),
                        remote_port: if remote { e.remote_port } else { None },
                        state: clean(&e.state),
                        pid: e.pid,
                        process: clean(&e.process),
                    }
                })
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(clean(&e))),
    };
    let startup_entries: Vec<StartupEntry> = h
        .autoruns()
        .iter()
        .map(|e| StartupEntry {
            kind: e.kind.label().to_owned(),
            location: clean(&e.location),
            name: clean(&e.name),
            program: clean(e.program.as_str()),
            enabled: e.enabled,
            signature: Signature { signer: e.signature.signer.as_deref().map(clean), ..Signature::from(&e.signature) },
        })
        .collect();

    let used_pct = if s.mem_total == 0 { 0.0 } else { s.mem_used as f64 * 100.0 / s.mem_total as f64 };
    Snapshot {
        schema_version: SCHEMA_VERSION,
        generator: format!("Procwell {}", env!("CARGO_PKG_VERSION")),
        timestamp: iso_utc(now),
        timestamp_unix: now,
        host: HostInfo {
            os: clean(&h.os_name()),
            cpu_model: clean(s.cpu_brand.trim()),
            cpu_logical_cores: s.per_core.len(),
            cpu_usage_percent: r1(f64::from(s.total_cpu)),
            memory_total_mb: mb(s.mem_total),
            memory_used_mb: mb(s.mem_used),
            memory_used_percent: r1(used_pct),
            uptime_seconds: s.uptime_secs,
        },
        flag_rules: FlagRules {
            high_cpu_percent: HIGH_CPU_PERCENT,
            high_memory_mb: HIGH_MEMORY_MB,
            high_memory_percent_of_ram: HIGH_MEMORY_PERCENT_OF_RAM,
        },
        summary: Summary {
            process_count: processes.len(),
            processes_omitted: 0,
            flagged_count: processes.iter().filter(|p| !p.flags.is_empty()).count(),
            top_n,
            top_cpu,
            top_memory,
        },
        processes,
        network_endpoints,
        network_note,
        startup_entries,
        memory_breakdown: crate::meminfo::breakdown().ok().map(|b| MemoryBreakdown::from(&b.system)),
        notes: vec![
            "Command lines, environment variables and open files are not collected; startup entries list program paths without arguments.".to_owned(),
            "signature.status: signed (embedded signature, with signer), signed_catalog (signed through a Windows catalog), unsigned, invalid, or unavailable (file missing or not readable).".to_owned(),
            "cpu_percent is the share of the whole CPU (all cores) over about one second; a flag is a hint to look closer, not a verdict."
                .to_owned(),
            "User name, PC name, profile folders, e-mail, IP and MAC addresses are replaced (for example <user>, <pc>).".to_owned(),
        ],
    }
}

impl Snapshot {
    /// Drops the least interesting processes until `size` says the document fits in `max`
    /// characters (flagged and top-list processes are kept as long as possible). For clients that
    /// cut long replies; files are never trimmed.
    pub fn fit(mut self, max: usize, size: impl Fn(&Snapshot) -> usize) -> Snapshot {
        let keep: HashSet<u32> = self
            .summary
            .top_cpu
            .iter()
            .map(|t| t.pid)
            .chain(self.summary.top_memory.iter().map(|t| t.pid))
            .chain(self.processes.iter().filter(|p| !p.flags.is_empty()).map(|p| p.pid))
            .collect();
        for _ in 0..8 {
            let n = size(&self);
            if n <= max || self.processes.is_empty() {
                break;
            }
            let per = n / self.processes.len() + 1;
            let cut = ((n - max) / per + 1).min(self.processes.len());
            self.processes.sort_by(|a, b| {
                keep.contains(&a.pid)
                    .cmp(&keep.contains(&b.pid))
                    .then(a.cpu_percent.total_cmp(&b.cpu_percent))
                    .then(a.memory_mb.total_cmp(&b.memory_mb))
            });
            self.processes.drain(..cut);
            self.processes.sort_by_key(|p| p.pid);
        }
        // Schema version 2 lists can be large too (hundreds of endpoints). If dropping processes is
        // not enough, shorten them so the reply stays valid JSON instead of being cut by the server.
        let mut endpoints_omitted = 0;
        let mut startup_omitted = 0;
        while size(&self) > max && !self.network_endpoints.is_empty() {
            let over = size(&self) - max;
            let per = size(&self) / (self.processes.len() + self.network_endpoints.len() + self.startup_entries.len()).max(1) + 1;
            let cut = (over / per + 1).min(self.network_endpoints.len());
            self.network_endpoints.truncate(self.network_endpoints.len() - cut);
            endpoints_omitted += cut;
        }
        while size(&self) > max && !self.startup_entries.is_empty() {
            self.startup_entries.pop();
            startup_omitted += 1;
        }
        // The notes themselves take room, so trim a little more if they pushed it over.
        while size(&self) + 400 > max && !self.network_endpoints.is_empty() && endpoints_omitted > 0 {
            self.network_endpoints.pop();
            endpoints_omitted += 1;
        }
        if endpoints_omitted > 0 {
            self.notes.push(format!(
                "{endpoints_omitted} network endpoints were left out so this reply fits the size limit. Use the network_endpoints tool or procwell.exe --snapshot for the complete list."
            ));
        }
        if startup_omitted > 0 {
            self.notes.push(format!(
                "{startup_omitted} startup entries were left out so this reply fits the size limit. Use the startup_entries tool or procwell.exe --snapshot for the complete list."
            ));
        }
        self.summary.processes_omitted = self.summary.process_count.saturating_sub(self.processes.len());
        if self.summary.processes_omitted > 0 {
            self.notes.push(format!(
                "{} lower-usage, unflagged processes were left out so this reply fits the size limit; summary.process_count is the real total. Run procwell.exe --snapshot for the complete list.",
                self.summary.processes_omitted
            ));
        }
        self
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn to_json_compact(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn to_markdown(&self) -> String {
        let mut o = String::new();
        let h = &self.host;
        let _ = writeln!(o, "# Process snapshot, {}\n", self.timestamp);
        let _ = writeln!(o, "Made by {} (schema version {}). All times are UTC.\n", self.generator, self.schema_version);
        let _ = writeln!(o, "## Summary\n");
        let _ = writeln!(o, "- OS: {}", code(&h.os));
        let _ = writeln!(o, "- CPU: {}, {} logical cores, {}% in use", code(&h.cpu_model), h.cpu_logical_cores, h.cpu_usage_percent);
        let _ = writeln!(
            o,
            "- Memory: {:.1} GB used of {:.1} GB ({}%)",
            h.memory_used_mb / 1024.0,
            h.memory_total_mb / 1024.0,
            h.memory_used_percent
        );
        let _ = writeln!(o, "- Uptime: {}", fmt_uptime(h.uptime_seconds));
        let _ = writeln!(o, "- Processes: {} running, {} flagged", self.summary.process_count, self.summary.flagged_count);
        let f = &self.flag_rules;
        let _ = writeln!(
            o,
            "- Flag rules: high_cpu is {}% or more of the whole CPU; high_memory is {} MB or more, or {}% or more of RAM; running_from_temp is a program started from a Temp folder.\n",
            f.high_cpu_percent, f.high_memory_mb, f.high_memory_percent_of_ram
        );

        let _ = writeln!(o, "## Top {} by CPU\n", self.summary.top_cpu.len());
        let _ = writeln!(o, "| PID | Process | CPU % |\n|---:|---|---:|");
        for t in &self.summary.top_cpu {
            let _ = writeln!(o, "| {} | {} | {} |", t.pid, code(&t.name), t.cpu_percent);
        }
        let _ = writeln!(o, "\n## Top {} by memory\n", self.summary.top_memory.len());
        let _ = writeln!(o, "| PID | Process | Memory MB |\n|---:|---|---:|");
        for t in &self.summary.top_memory {
            let _ = writeln!(o, "| {} | {} | {} |", t.pid, code(&t.name), t.memory_mb);
        }

        let _ = writeln!(o, "\n## Flagged processes\n");
        let flagged: Vec<&Proc> = self.processes.iter().filter(|p| !p.flags.is_empty()).collect();
        if flagged.is_empty() {
            let _ = writeln!(o, "None.");
        } else {
            let _ = writeln!(o, "| PID | Process | CPU % | Memory MB | Flags | Path |\n|---:|---|---:|---:|---|---|");
            for p in flagged {
                let _ = writeln!(
                    o,
                    "| {} | {} | {} | {} | {} | {} |",
                    p.pid,
                    code(&p.name),
                    p.cpu_percent,
                    p.memory_mb,
                    p.flags.join(", "),
                    p.exe_path.as_deref().map_or_else(|| "-".to_owned(), code)
                );
            }
        }

        let _ = writeln!(o, "\n## All processes ({})\n", self.processes.len());
        let _ = writeln!(o, "| PID | Parent | Process | CPU % | Memory MB | Started (UTC) | Status | Flags | Path |\n|---:|---:|---|---:|---:|---|---|---|---|");
        for p in &self.processes {
            let _ = writeln!(
                o,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                p.pid,
                p.parent_pid.map_or_else(|| "-".to_owned(), |x| x.to_string()),
                code(&p.name),
                p.cpu_percent,
                p.memory_mb,
                p.start_time.as_deref().unwrap_or("-"),
                cell(&p.status),
                if p.flags.is_empty() { "-".to_owned() } else { p.flags.join(", ") },
                p.exe_path.as_deref().map_or_else(|| "-".to_owned(), code)
            );
        }
        let bad: Vec<&Proc> =
            self.processes.iter().filter(|p| p.signature.status == "unsigned" || p.signature.status == "invalid").collect();
        let _ = writeln!(o, "\n## Unsigned or invalid signatures\\n");
        if bad.is_empty() {
            let _ = writeln!(o, "None.");
        } else {
            let _ = writeln!(o, "| PID | Process | Signature | Path |\n|---:|---|---|---|");
            for p in bad {
                let _ = writeln!(
                    o,
                    "| {} | {} | {} | {} |",
                    p.pid,
                    code(&p.name),
                    p.signature.status,
                    p.exe_path.as_deref().map_or_else(|| "-".to_owned(), code)
                );
            }
        }
        let _ = writeln!(o, "\n## Network endpoints ({})\n", self.network_endpoints.len());
        if let Some(n) = &self.network_note {
            let _ = writeln!(o, "Could not be read: {}", cell(n));
        } else {
            let _ = writeln!(o, "| Protocol | Local | Remote | State | PID | Process |\n|---|---|---|---|---:|---|");
            for e in &self.network_endpoints {
                let local = if e.local_address.contains(':') {
                    format!("[{}]:{}", e.local_address, e.local_port)
                } else {
                    format!("{}:{}", e.local_address, e.local_port)
                };
                let remote = match (&e.remote_address, e.remote_port) {
                    (Some(a), Some(p)) if a.contains(':') => format!("[{a}]:{p}"),
                    (Some(a), Some(p)) => format!("{a}:{p}"),
                    _ => "-".to_owned(),
                };
                let _ = writeln!(
                    o,
                    "| {} | {} | {} | {} | {} | {} |",
                    e.protocol,
                    code(&local),
                    code(&remote),
                    cell(&e.state),
                    e.pid,
                    code(&e.process)
                );
            }
        }
        let _ = writeln!(o, "\n## Startup entries ({})\n", self.startup_entries.len());
        let _ = writeln!(o, "| Kind | Location | Name | Program | Enabled | Signature |\n|---|---|---|---|---|---|");
        for e in &self.startup_entries {
            let sig = match &e.signature.signer {
                Some(sg) => format!("{} ({})", e.signature.status, sg),
                None => e.signature.status.clone(),
            };
            let _ = writeln!(
                o,
                "| {} | {} | {} | {} | {} | {} |",
                e.kind,
                cell(&e.location),
                cell(&e.name),
                code(&e.program),
                if e.enabled { "yes" } else { "no" },
                cell(&sig)
            );
        }
        let _ = writeln!(o, "\n## Notes\n");
        for n in &self.notes {
            let _ = writeln!(o, "- {n}");
        }
        o
    }
}

/// Plain text for a table cell: no pipes, no line breaks.
fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\r', '\n'], " ")
}

/// Text as an inline code span in a table cell, so names such as <user> are shown as written.
fn code(s: &str) -> String {
    format!("`{}`", cell(&s.replace('`', "'")))
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Md,
    Both,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s.to_ascii_lowercase().as_str() {
            "json" => Some(Format::Json),
            "md" | "markdown" => Some(Format::Md),
            "both" => Some(Format::Both),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub json: Option<PathBuf>,
    pub md: Option<PathBuf>,
}

/// `%LocalAppData%\Windows Toolbox\snapshots` (the Linux preview uses the config folder).
pub fn default_dir() -> PathBuf {
    crate::knowledge::index_dir().parent().map_or_else(crate::cmd::app_config_dir, Path::to_path_buf).join("snapshots")
}

/// `snapshot-20261214T184005Z`: sorts by time and has no characters Windows refuses.
pub fn file_stem(ts: i64) -> String {
    let iso = iso_utc(ts);
    format!("snapshot-{}", iso.replace(['-', ':'], ""))
}

/// Writes the chosen files into `dir` (created if missing). An existing file is never replaced:
/// a second snapshot in the same second gets `-1`, `-2` and so on.
pub fn write_files(snap: &Snapshot, dir: &Path, format: Format) -> Result<Written, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let base = file_stem(snap.timestamp_unix);
    let want_json = matches!(format, Format::Json | Format::Both);
    let want_md = matches!(format, Format::Md | Format::Both);
    let stem = (0..1000)
        .map(|n| if n == 0 { base.clone() } else { format!("{base}-{n}") })
        .find(|s| (!want_json || !dir.join(format!("{s}.json")).exists()) && (!want_md || !dir.join(format!("{s}.md")).exists()))
        .ok_or("too many snapshots with the same timestamp")?;
    let mut out = Written::default();
    if want_json {
        let p = dir.join(format!("{stem}.json"));
        std::fs::write(&p, snap.to_json_pretty()).map_err(|e| format!("could not write {}: {e}", p.display()))?;
        out.json = Some(p);
    }
    if want_md {
        let p = dir.join(format!("{stem}.md"));
        std::fs::write(&p, snap.to_markdown()).map_err(|e| format!("could not write {}: {e}", p.display()))?;
        out.md = Some(p);
    }
    Ok(out)
}

/// What the app's button does: a snapshot of this PC, both files, in the default folder.
pub fn export_default() -> Result<(Written, PathBuf), String> {
    let snap = build(&crate::mcp::host::RealHost, &Redactor::for_this_pc(), DEFAULT_TOP_N);
    let dir = default_dir();
    write_files(&snap, &dir, Format::Both).map(|w| (w, dir))
}
