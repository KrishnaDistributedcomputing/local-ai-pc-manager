// The parsing and presentation layer: turns what the Procwell MCP server returns into
// plain "nodes" (for the tree views) and short strings (status bar, report). It does not import
// "vscode", so it is unit-tested with node:test. It reads defensively: a field that is missing or
// has the wrong type becomes a default instead of an error, so a newer or older program still works.

export type SortBy = "cpu" | "memory" | "disk";

export interface Node {
  id: string;
  label: string;
  description?: string;
  tooltip?: string;
  /** A codicon name, without $( ). */
  icon?: string;
  contextValue?: string;
  pid?: number;
  name?: string;
  children?: Node[];
  expanded?: boolean;
}

type Rec = Record<string, unknown>;

export const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
export const num = (v: unknown, d = 0): number => (typeof v === "number" && Number.isFinite(v) ? v : d);
export const str = (v: unknown, d = ""): string => (typeof v === "string" ? v : d);
export const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
export const rec = (v: unknown): Rec => (isRec(v) ? v : {});

/** The text of an MCP tool result as data. Throws with the server's message when it is an error. */
export function parseToolResult(result: unknown): unknown {
  const r = rec(result);
  if (!Array.isArray(r.content)) throw new ToolError("the tool returned no result");
  const first = rec(arr(r.content)[0]);
  const text = str(first.text);
  let data: unknown = text;
  try {
    data = JSON.parse(text);
  } catch {
    /* plain text */
  }
  if (r.isError === true) {
    throw new ToolError(isRec(data) && typeof data.error === "string" ? data.error : text || "the tool failed");
  }
  return data;
}

export class ToolError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ToolError";
  }
}

export function fmtMb(mb: number): string {
  if (mb >= 1024 * 10) return (mb / 1024).toFixed(0) + " GB";
  if (mb >= 1024) return (mb / 1024).toFixed(1) + " GB";
  return Math.round(mb) + " MB";
}

export function fmtGb(gb: number): string {
  return gb >= 100 ? gb.toFixed(0) + " GB" : gb.toFixed(1) + " GB";
}

export function fmtPct(p: number): string {
  return (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + "%";
}

function fmtRate(kb: number): string {
  return kb >= 1024 ? (kb / 1024).toFixed(1) + " MB/s" : Math.round(kb) + " KB/s";
}

// ---------------------------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------------------------

export function processNodes(data: unknown, sort: SortBy): Node[] {
  const d = rec(data);
  const rows = arr(d.processes).map(rec);
  const nodes = rows.map((p): Node => {
    const pid = num(p.pid);
    const name = str(p.name, "?");
    const cpu = num(p.cpu_percent);
    const mem = num(p.memory_mb);
    const disk = num(p.disk_kb_per_s);
    const protectedProc = p.protected === true;
    const parts = {
      cpu: fmtPct(cpu) + " CPU",
      memory: fmtMb(mem),
      disk: fmtRate(disk)
    };
    const order: (keyof typeof parts)[] = sort === "memory" ? ["memory", "cpu"] : sort === "disk" ? ["disk", "cpu", "memory"] : ["cpu", "memory"];
    return {
      id: "p" + pid,
      label: name,
      description: order.map((k) => parts[k]).join(" · "),
      tooltip: [name + "  (PID " + pid + ")", "CPU " + fmtPct(cpu), "Memory " + fmtMb(mem), "Disk " + fmtRate(disk), protectedProc ? "Protected: Procwell never ends this program" : ""]
        .filter(Boolean)
        .join("\n"),
      icon: protectedProc ? "lock" : "server-process",
      contextValue: protectedProc ? "processProtected" : "process",
      pid,
      name
    };
  });
  if (!nodes.length) return [{ id: "none", label: "No processes were returned", icon: "info" }];
  return nodes;
}

export function processHeader(data: unknown, sort: SortBy): string {
  const d = rec(data);
  return "Top " + arr(d.processes).length + " of " + num(d.total_processes) + " by " + sort;
}

export function processDetailsMarkdown(data: unknown): string {
  const d = rec(data);
  const lines = [
    "# " + str(d.name, "process") + " (PID " + num(d.pid) + ")",
    "",
    "- CPU: " + fmtPct(num(d.cpu_percent)),
    "- Memory: " + fmtMb(num(d.memory_mb)),
    "- Disk: " + fmtRate(num(d.disk_kb_per_s)),
    "- Program: " + str(d.program_path, "not available"),
    "- Started: " + str(d.started, "unknown") + " (running " + str(d.running_for, "unknown") + ")"
  ];
  const parent = rec(d.parent);
  if (Object.keys(parent).length) lines.push("- Started by: " + str(parent.name, "?") + " (PID " + num(parent.pid) + ")");
  const kids = arr(d.children).map(rec);
  if (kids.length) lines.push("- Children: " + kids.map((k) => str(k.name, "?") + " (" + num(k.pid) + ")").join(", ") + (num(d.children_total) > kids.length ? ", …" : ""));
  lines.push("- Other programs with the same name: " + Math.max(0, num(d.instances_with_same_name, 1) - 1));
  lines.push("- Protection: " + str(d.protection, "none"));
  if (typeof d.why_not_endable === "string") lines.push("- Why it cannot be ended here: " + d.why_not_endable);
  return lines.join("\n") + "\n";
}

// ---------------------------------------------------------------------------------------------
// System, battery, health
// ---------------------------------------------------------------------------------------------

function groupNodes(prefix: string, list: unknown): Node[] {
  return arr(list)
    .map(rec)
    .map((g, i) => ({
      id: prefix + i,
      label: str(g.name, "?"),
      description: fmtPct(num(g.cpu_percent)) + " CPU · " + fmtMb(num(g.memory_mb)) + (num(g.instances) > 1 ? " · " + num(g.instances) + " processes" : ""),
      icon: "server-process"
    }));
}

export function systemNodes(data: unknown): Node[] {
  const s = rec(data);
  const cpu = rec(s.cpu);
  const mem = rec(s.memory);
  const io = rec(s.disk_io);
  const net = rec(s.network);
  const up = rec(s.uptime);
  const gpu = rec(s.gpu);
  const nodes: Node[] = [
    {
      id: "cpu",
      label: "CPU",
      description: fmtPct(num(cpu.usage_percent)) + " · " + num(cpu.logical_cores) + " threads",
      tooltip: str(cpu.model),
      icon: "pulse"
    },
    {
      id: "mem",
      label: "Memory",
      description: fmtPct(num(mem.used_percent)) + " · " + fmtGb(num(mem.used_gb)) + " of " + fmtGb(num(mem.total_gb)),
      tooltip: "Page file: " + fmtGb(num(mem.page_file_used_gb)) + " of " + fmtGb(num(mem.page_file_total_gb)),
      icon: "server"
    }
  ];
  const disks = arr(s.disks).map(rec);
  if (disks.length) {
    nodes.push({
      id: "disks",
      label: "Drives",
      description: String(disks.length),
      icon: "database",
      expanded: true,
      children: disks.map((d, i) => ({
        id: "disk" + i,
        label: str(d.drive, "?"),
        description: fmtPct(num(d.used_percent)) + " used · " + fmtGb(num(d.free_gb)) + " free of " + fmtGb(num(d.total_gb)),
        icon: "database"
      }))
    });
  }
  nodes.push({
    id: "io",
    label: "Disk activity",
    description: "read " + num(io.read_mb_per_s).toFixed(1) + " MB/s · write " + num(io.write_mb_per_s).toFixed(1) + " MB/s",
    icon: "arrow-swap"
  });
  nodes.push({
    id: "net",
    label: "Network",
    description: "down " + num(net.down_mb_per_s).toFixed(2) + " MB/s · up " + num(net.up_mb_per_s).toFixed(2) + " MB/s",
    icon: "globe"
  });
  nodes.push({ id: "up", label: "Uptime", description: str(up.text, "?"), icon: "clock" });
  if (gpu.available === true) {
    nodes.push({
      id: "gpu",
      label: "GPU",
      icon: "dashboard",
      expanded: true,
      children: arr(gpu.gpus)
        .map(rec)
        .map((g, i) => ({
          id: "gpu" + i,
          label: str(g.name, "GPU"),
          description:
            (g.utilization_percent == null ? "" : fmtPct(num(g.utilization_percent)) + " · ") +
            (g.temperature_c == null ? "" : num(g.temperature_c).toFixed(0) + " °C · ") +
            (g.memory_used_mb == null ? "" : fmtMb(num(g.memory_used_mb)) + " of " + fmtMb(num(g.memory_total_mb))),
          icon: "dashboard"
        }))
    });
  } else {
    nodes.push({ id: "gpu", label: "GPU", description: str(gpu.reason, "not available").slice(0, 80), tooltip: str(gpu.reason), icon: "dashboard" });
  }
  const top = groupNodes("tc", s.top_cpu);
  if (top.length) nodes.push({ id: "topcpu", label: "Most CPU", icon: "flame", children: top });
  const topm = groupNodes("tm", s.top_memory);
  if (topm.length) nodes.push({ id: "topmem", label: "Most memory", icon: "graph", children: topm });
  return nodes;
}

export function batteryNodes(status: unknown, history?: unknown): Node[] {
  const b = rec(status);
  if (b.present !== true) {
    return [{ id: "nob", label: "No battery", description: str(b.note, "This PC has no battery."), icon: "plug" }];
  }
  const nodes: Node[] = [
    { id: "pct", label: "Charge", description: fmtPct(num(b.percent)) + " · " + str(b.state), icon: "zap" },
    { id: "pw", label: "Power", description: str(b.power_text), icon: "plug" }
  ];
  const time = str(b.time);
  if (time) nodes.push({ id: "time", label: "Time", description: time, icon: "clock" });
  if (b.health_percent != null) {
    nodes.push({ id: "health", label: "Health", description: fmtPct(num(b.health_percent)) + " of design capacity", tooltip: str(b.assessment), icon: "heart" });
  }
  if (b.assessment) nodes.push({ id: "assess", label: str(b.assessment), icon: "info" });
  if (b.cycles != null) nodes.push({ id: "cyc", label: "Charge cycles", description: String(num(b.cycles)), icon: "sync" });
  if (b.full_charge_capacity_wh != null) {
    nodes.push({
      id: "cap",
      label: "Capacity",
      description: num(b.full_charge_capacity_wh).toFixed(1) + " Wh now · " + num(b.design_capacity_wh).toFixed(1) + " Wh new",
      icon: "database"
    });
  }
  nodes.push({ id: "mode", label: "Power mode", description: str(b.power_mode) + (b.battery_saver === true ? " · battery saver on" : ""), icon: "settings-gear" });
  const h = rec(history);
  if (num(h.covered_minutes) > 0) {
    const kids: Node[] = [
      { id: "h1", label: "On battery", description: Math.round(num(h.minutes_on_battery) / 60) + " h", icon: "zap" },
      { id: "h2", label: "On AC", description: Math.round(num(h.minutes_on_ac) / 60) + " h", icon: "plug" },
      { id: "h3", label: "Charge sessions", description: String(num(h.charge_sessions)), icon: "sync" }
    ];
    if (h.average_power_on_battery_w != null) kids.push({ id: "h4", label: "Average power", description: num(h.average_power_on_battery_w).toFixed(1) + " W", icon: "pulse" });
    if (h.percent_lost_per_hour_on_battery != null) kids.push({ id: "h5", label: "Lost per hour", description: num(h.percent_lost_per_hour_on_battery).toFixed(1) + "%", icon: "arrow-down" });
    if (h.typical_runtime_hours != null) kids.push({ id: "h6", label: "Typical runtime", description: num(h.typical_runtime_hours).toFixed(1) + " h per charge", icon: "clock" });
    nodes.push({ id: "hist", label: "Last 7 days", icon: "history", expanded: true, children: kids });
  }
  return nodes;
}

export function healthNodes(data: unknown): Node[] {
  const f = rec(data);
  const item = (e: Rec, i: number, prefix: string, icon: string): Node => ({
    id: prefix + i,
    label: str(e.check, "?") + ": " + str(e.text),
    description: str(e.time),
    tooltip: str(e.text) + "\n\n" + str(e.what_it_means) + "\n\nWhat to do: " + str(e.what_to_do),
    icon,
    children: [
      { id: prefix + i + "a", label: str(e.what_it_means), icon: "info" },
      { id: prefix + i + "b", label: "What to do: " + str(e.what_to_do), icon: "lightbulb" }
    ]
  });
  const open = arr(f.open_problems).map(rec);
  const recent = arr(f.recent).map(rec);
  const nodes: Node[] = [];
  if (open.length) {
    nodes.push({ id: "open", label: "Open problems", description: String(open.length), icon: "warning", expanded: true, children: open.map((e, i) => item(e, i, "o", "warning")) });
  } else if (recent.length) {
    nodes.push({ id: "ok", label: "No open problems", icon: "pass" });
  }
  if (recent.length) nodes.push({ id: "recent", label: "Recent", description: String(recent.length), icon: "history", children: recent.map((e, i) => item(e, i, "r", e.kind === "resolved" || e.kind === "fixed" ? "pass" : "circle-small-filled")) });
  if (!nodes.length) nodes.push({ id: "empty", label: str(f.note, "Nothing to report."), icon: "info" });
  return nodes;
}

// ---------------------------------------------------------------------------------------------
// Status bar and report
// ---------------------------------------------------------------------------------------------

export interface StatusBar {
  text: string;
  tooltip: string;
  warn: boolean;
}

export function statusBar(data: unknown): StatusBar {
  const q = rec(data);
  const cpu = num(q.cpu_percent);
  const mem = num(q.memory_percent);
  const b = rec(q.battery);
  let text = "$(pulse) " + Math.round(cpu) + "%  $(server) " + Math.round(mem) + "%";
  let warn = cpu >= 90 || mem >= 90;
  const lines = ["CPU " + fmtPct(cpu), "Memory " + fmtPct(mem) + " (" + fmtGb(num(q.memory_used_gb)) + " of " + fmtGb(num(q.memory_total_gb)) + ")", num(q.process_count) + " processes"];
  if (b.present === true) {
    const pct = num(b.percent);
    const onBattery = b.on_ac === false;
    text += "  $(" + (onBattery ? "zap" : "plug") + ") " + Math.round(pct) + "%";
    lines.push("Battery " + fmtPct(pct) + " · " + str(b.state));
    if (onBattery && pct <= 20) warn = true;
  }
  return { text, tooltip: lines.join("\n") + "\n\nClick to open Procwell", warn };
}

export function healthReportMarkdown(parts: { summary?: unknown; security?: unknown; findings?: unknown; generated: string }): string {
  const lines = ["# Procwell health report", "", "_" + parts.generated + "_", ""];
  const s = rec(parts.summary);
  if (Object.keys(s).length) {
    const cpu = rec(s.cpu);
    const mem = rec(s.memory);
    lines.push("## This PC", "");
    lines.push("- CPU: " + fmtPct(num(cpu.usage_percent)) + " (" + str(cpu.model) + ")");
    lines.push("- Memory: " + fmtPct(num(mem.used_percent)) + " (" + fmtGb(num(mem.used_gb)) + " of " + fmtGb(num(mem.total_gb)) + ")");
    for (const d of arr(s.disks).map(rec)) lines.push("- Drive " + str(d.drive) + ": " + fmtPct(num(d.used_percent)) + " used, " + fmtGb(num(d.free_gb)) + " free");
    lines.push("- Uptime: " + str(rec(s.uptime).text, "?"), "");
  }
  const sec = rec(parts.security);
  if (Object.keys(sec).length) {
    lines.push("## Security", "", "Score " + (sec.score == null ? "n/a" : num(sec.score) + "/100 (" + str(sec.grade) + ")") + " — " + num(sec.passed) + " passed, " + num(sec.warnings) + " warnings, " + num(sec.failed) + " failed", "");
    for (const c of arr(sec.checks).map(rec)) {
      const mark = c.status === "Pass" ? "✅" : c.status === "Warn" ? "⚠️" : "❌";
      lines.push("- " + mark + " **" + str(c.check) + "**: " + str(c.summary));
    }
    lines.push("");
  }
  const f = rec(parts.findings);
  const open = arr(f.open_problems).map(rec);
  lines.push("## Health findings", "");
  if (!open.length) lines.push("No open problems." + (f.note ? " " + str(f.note) : ""), "");
  for (const e of open) {
    lines.push("### " + str(e.check) + " (" + str(e.time) + ")", "", str(e.text), "", str(e.what_it_means), "", "**What to do:** " + str(e.what_to_do), "");
  }
  return lines.join("\n");
}

/** The files that "procwell.exe --snapshot" says it wrote ("Wrote JSON: <path>", "Wrote Markdown: <path>"). */
export function parseSnapshotOutput(stdout: string): { json?: string; md?: string } {
  const out: { json?: string; md?: string } = {};
  for (const line of stdout.split(/\r?\n/)) {
    const m = /^Wrote (JSON|Markdown): (.+?)\s*$/.exec(line);
    if (m) out[m[1] === "JSON" ? "json" : "md"] = m[2];
  }
  return out;
}
