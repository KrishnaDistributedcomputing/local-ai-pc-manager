// Compiles the pure parts (model, exe lookup, MCP client) and runs the node:test suites.
// --e2e also runs the end-to-end suite against a real server: set PM_E2E_EXE to the program
// (a Linux preview build works with TOOLBOX_DEMO=1; see ../tools/mcp_smoke.py).
import { spawnSync } from "node:child_process";
import { readdirSync, rmSync } from "node:fs";
import { join } from "node:path";

const noRun = process.argv.includes("--no-run");
const run = (cmd, args, env = {}) => {
  const r = spawnSync(cmd, args, { stdio: "inherit", shell: process.platform === "win32", env: { ...process.env, ...env } });
  if (r.status !== 0) process.exit(r.status ?? 1);
};

rmSync("out-test", { recursive: true, force: true });
run("npx", ["tsc", "-p", "tsconfig.test.json"]);
const dir = join("out-test", "test");
const files = readdirSync(dir)
  .filter((f) => f.endsWith(".test.js") && (process.argv.includes("--e2e") || !f.startsWith("e2e")))
  .map((f) => join(dir, f));
if (!noRun) run(process.execPath, ["--test", ...files]);
