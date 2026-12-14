import { test } from "node:test";
import * as assert from "node:assert/strict";
import {
  batteryNodes,
  fmtMb,
  fmtPct,
  healthNodes,
  healthReportMarkdown,
  parseToolResult,
  processDetailsMarkdown,
  processNodes,
  statusBar,
  systemNodes,
  ToolError
} from "../model";

const result = (v: unknown, isError = false) => ({ content: [{ type: "text", text: typeof v === "string" ? v : JSON.stringify(v) }], isError });

test("parseToolResult returns the data, or throws the server's message", () => {
  assert.deepEqual(parseToolResult(result({ a: 1 })), { a: 1 });
  assert.equal(parseToolResult(result("just words")), "just words");
  assert.throws(() => parseToolResult(result({ error: "nope" }, true)), (e: unknown) => e instanceof ToolError && e.message === "nope");
  assert.throws(() => parseToolResult(result("plain failure", true)), /plain failure/);
  assert.throws(() => parseToolResult(undefined), /failed|tool/);
});

test("number formats", () => {
  assert.equal(fmtMb(512), "512 MB");
  assert.equal(fmtMb(1536), "1.5 GB");
  assert.equal(fmtMb(20480), "20 GB");
  assert.equal(fmtPct(3.456), "3.5%");
  assert.equal(fmtPct(57.2), "57%");
});

const procs = {
  sort_by: "cpu",
  total_processes: 120,
  processes: [
    { pid: 14212, name: "chrome.exe", cpu_percent: 52.04, memory_mb: 2981, disk_kb_per_s: 513.2, protected: false },
    { pid: 4, name: "System", cpu_percent: 0.3, memory_mb: 14, disk_kb_per_s: 0, protected: true }
  ]
};

test("process nodes follow the sort and mark protected programs", () => {
  const cpu = processNodes(procs, "cpu");
  assert.equal(cpu.length, 2);
  assert.equal(cpu[0].label, "chrome.exe");
  assert.equal(cpu[0].description, "52% CPU · 2.9 GB");
  assert.equal(cpu[0].contextValue, "process");
  assert.equal(cpu[0].pid, 14212);
  assert.equal(cpu[1].contextValue, "processProtected");
  assert.equal(cpu[1].icon, "lock");
  assert.equal(processNodes(procs, "memory")[0].description, "2.9 GB · 52% CPU");
  assert.match(processNodes(procs, "disk")[0].description ?? "", /^513 KB\/s/);
});

test("process nodes survive junk", () => {
  assert.equal(processNodes({}, "cpu")[0].id, "none");
  assert.equal(processNodes(null, "cpu").length, 1);
  const odd = processNodes({ processes: [{ pid: "x", name: 5, cpu_percent: "high" }, 7, null] }, "cpu");
  assert.equal(odd.length, 3);
  assert.equal(odd[0].label, "?");
});

test("process details markdown", () => {
  const md = processDetailsMarkdown({
    pid: 14212, name: "chrome.exe", cpu_percent: 5, memory_mb: 100, disk_kb_per_s: 2, program_path: "C:\\Program Files\\x.exe",
    parent: { pid: 4120, name: "explorer.exe" }, children: [{ pid: 1, name: "a.exe" }], children_total: 3, instances_with_same_name: 4, protection: "none",
    why_not_endable: "no"
  });
  assert.match(md, /^# chrome.exe \(PID 14212\)/);
  assert.match(md, /Started by: explorer.exe \(PID 4120\)/);
  assert.match(md, /Children: a.exe \(1\), …/);
  assert.match(md, /same name: 3/);
  assert.match(md, /Why it cannot be ended here: no/);
});

test("system nodes", () => {
  const nodes = systemNodes({
    cpu: { model: "Test CPU", logical_cores: 8, usage_percent: 33 },
    memory: { used_percent: 50, used_gb: 8, total_gb: 16, page_file_used_gb: 1, page_file_total_gb: 2 },
    disks: [{ drive: "C:\\", used_percent: 71, free_gb: 276.37, total_gb: 953 }],
    disk_io: { read_mb_per_s: 1.234, write_mb_per_s: 0.5 },
    network: { down_mb_per_s: 0.1, up_mb_per_s: 0.02 },
    uptime: { text: "3d 4h" },
    gpu: { available: false, reason: "nvidia-smi was not found" },
    top_cpu: [{ name: "chrome.exe", cpu_percent: 40, memory_mb: 2000, instances: 12 }],
    top_memory: []
  });
  const by = Object.fromEntries(nodes.map((n) => [n.id, n]));
  assert.equal(by.cpu.description, "33% · 8 threads");
  assert.equal(by.mem.description, "50% · 8.0 GB of 16.0 GB");
  assert.equal(by.disks.children?.[0].description, "71% used · 276 GB free of 953 GB");
  assert.match(by.gpu.description ?? "", /nvidia-smi/);
  assert.equal(by.topcpu.children?.[0].description, "40% CPU · 2.0 GB · 12 processes");
  assert.equal(by.topmem, undefined);
});

test("battery nodes: none, present, with history", () => {
  assert.equal(batteryNodes({ present: false, note: "This PC has no battery." })[0].id, "nob");
  const nodes = batteryNodes(
    { present: true, percent: 62, state: "On battery", power_text: "Using 7.4 W", time: "3 h 22 min left", health_percent: 71.3, assessment: "Battery health 71%", cycles: 663, full_charge_capacity_wh: 40.2, design_capacity_wh: 56.3, power_mode: "Balanced", battery_saver: false },
    { covered_minutes: 6539, minutes_on_battery: 3239, minutes_on_ac: 3300, charge_sessions: 18, average_power_on_battery_w: 7.7, percent_lost_per_hour_on_battery: 15, typical_runtime_hours: 6.7 }
  );
  const ids = nodes.map((n) => n.id);
  assert.deepEqual(ids.slice(0, 3), ["pct", "pw", "time"]);
  assert.ok(ids.includes("hist"));
  assert.equal(nodes.find((n) => n.id === "hist")?.children?.[0].description, "54 h");
  assert.equal(nodes.find((n) => n.id === "pct")?.description, "62% · On battery");
});

test("health nodes: open problems first, with explanations", () => {
  const f = {
    open_problems: [{ check: "Free space", kind: "problem", text: "C: 9 GB free", time: "2026-12-14 11:00", what_it_means: "Low space.", what_to_do: "Clean up." }],
    recent: [{ check: "Services", kind: "fixed", text: "restarted", time: "t", what_it_means: "m", what_to_do: "d" }]
  };
  const nodes = healthNodes(f);
  assert.equal(nodes[0].id, "open");
  assert.equal(nodes[0].children?.[0].children?.[1].label, "What to do: Clean up.");
  assert.equal(nodes[1].children?.[0].icon, "pass");
  assert.equal(healthNodes({ open_problems: [], recent: [], note: "log is empty" })[0].label, "log is empty");
});

test("status bar text and warning", () => {
  const ok = statusBar({ cpu_percent: 23.4, memory_percent: 61.2, memory_used_gb: 9.8, memory_total_gb: 16, process_count: 200, battery: { present: true, percent: 62, state: "On battery", on_ac: false } });
  assert.equal(ok.text, "$(pulse) 23%  $(server) 61%  $(zap) 62%");
  assert.equal(ok.warn, false);
  assert.match(ok.tooltip, /Battery 62% · On battery/);
  assert.equal(statusBar({ cpu_percent: 95, memory_percent: 10, battery: { present: false } }).warn, true);
  assert.equal(statusBar({ cpu_percent: 5, memory_percent: 10, battery: { present: true, percent: 15, on_ac: false, state: "On battery" } }).warn, true);
  assert.equal(statusBar({ cpu_percent: 5, memory_percent: 10, battery: { present: true, percent: 15, on_ac: true, state: "Charging" } }).warn, false);
  assert.equal(statusBar({ cpu_percent: 5, memory_percent: 10, battery: { present: true, percent: 80, on_ac: true } }).text.includes("$(plug) 80%"), true);
  assert.equal(statusBar(null).text, "$(pulse) 0%  $(server) 0%");
});

test("health report markdown", () => {
  const md = healthReportMarkdown({
    generated: "now",
    summary: { cpu: { usage_percent: 10, model: "X" }, memory: { used_percent: 50, used_gb: 8, total_gb: 16 }, disks: [{ drive: "C:\\", used_percent: 70, free_gb: 100 }], uptime: { text: "1d" } },
    security: { score: 80, grade: "Good", passed: 8, warnings: 2, failed: 1, checks: [{ check: "Firewall", status: "Fail", summary: "off" }, { check: "UAC", status: "Pass", summary: "on" }] },
    findings: { open_problems: [{ check: "Disk", time: "t", text: "low", what_it_means: "m", what_to_do: "d" }] }
  });
  assert.match(md, /Score 80\/100 \(Good\)/);
  assert.match(md, /❌ \*\*Firewall\*\*: off/);
  assert.match(md, /### Disk \(t\)/);
  assert.match(healthReportMarkdown({ generated: "n" }), /No open problems/);
});

test("the files a snapshot wrote are read from the program's output", async () => {
  const { parseSnapshotOutput } = await import("../model");
  const out = "Wrote JSON: C:\\Users\\x\\AppData\\Local\\Windows Toolbox\\snapshots\\snapshot-20261214T184005Z.json\r\nWrote Markdown: C:\\s\\snapshot-20261214T184005Z.md\r\n";
  const r = parseSnapshotOutput(out);
  assert.equal(r.json, "C:\\Users\\x\\AppData\\Local\\Windows Toolbox\\snapshots\\snapshot-20261214T184005Z.json");
  assert.equal(r.md, "C:\\s\\snapshot-20261214T184005Z.md");
  assert.deepEqual(parseSnapshotOutput("nothing useful"), {});
});
