// Runs the real program (PM_E2E_EXE) in demo mode and checks the whole path: server -> client -> view model.
import { test } from "node:test";
import * as assert from "node:assert/strict";
import { McpClient } from "../mcpClient";
import { batteryNodes, healthNodes, processNodes, statusBar, systemNodes, rec, arr, str } from "../model";

const exe = process.env.PM_E2E_EXE;

test("real server, demo data", { skip: exe ? false : "set PM_E2E_EXE to run" }, async () => {
  const c = new McpClient({ command: exe as string, args: ["--mcp"], env: { TOOLBOX_DEMO: "1", USER: "dana", HOSTNAME: "DANA-LAPTOP" }, timeoutMs: 60000 });
  try {
    const q = statusBar(await c.callTool("quick_status"));
    assert.match(q.text, /^\$\(pulse\) \d+% {2}\$\(server\) \d+%/);

    const list = await c.callTool("list_top_processes", { sort_by: "memory", limit: 10, group_by_name: false });
    const nodes = processNodes(list, "memory");
    assert.equal(nodes.length, 10);
    assert.ok(nodes.every((n) => n.pid !== undefined && n.label));
    assert.ok(nodes.some((n) => n.contextValue === "process"));

    const sys = systemNodes(await c.callTool("system_summary"));
    assert.ok(sys.find((n) => n.id === "cpu") && sys.find((n) => n.id === "mem") && sys.find((n) => n.id === "disks"));

    const b = batteryNodes(await c.callTool("battery_status"), await c.callTool("battery_history", { range: "week" }));
    assert.ok(b.find((n) => n.id === "pct") && b.find((n) => n.id === "hist"));

    assert.ok(healthNodes(await c.callTool("recent_health_findings", { limit: 5 })).length >= 1);

    const detail = rec(await c.callTool("get_process", { pid: 6208 }));
    assert.equal(str(detail.name), "OneDrive.exe");
    assert.ok(!JSON.stringify(detail).toLowerCase().includes("dana"), "the user name must be redacted");

    // Actions do not exist unless the server was started with --allow-actions.
    await assert.rejects(c.callTool("end_process", { pid: 14212, name: "chrome.exe" }), /Unknown tool/);
    assert.ok(arr(rec(await c.callTool("process_tree", { max_nodes: 5 })).roots).length > 0);
  } finally {
    c.dispose();
  }
});

test("real server with --allow-actions: preview first, nothing is ended", { skip: exe ? false : "set PM_E2E_EXE to run" }, async () => {
  const c = new McpClient({ command: exe as string, args: ["--mcp", "--allow-actions"], env: { TOOLBOX_DEMO: "1" }, timeoutMs: 60000 });
  try {
    const preview = rec(await c.callTool("end_process", { pid: 14212, name: "chrome.exe" }));
    assert.equal(preview.status, "confirmation_required");
    assert.match(str(preview.confirm_token), /^[0-9a-f]{16}$/);
    await assert.rejects(c.callTool("end_process", { pid: 4, name: "System" }), /protected/);
  } finally {
    c.dispose();
  }
});
