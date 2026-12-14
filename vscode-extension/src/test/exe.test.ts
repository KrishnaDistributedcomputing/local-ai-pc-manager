import { test } from "node:test";
import * as assert from "node:assert/strict";
import { effectiveInterval, findExecutable, isFound, serverArgs, type Env } from "../exe";

const base = (over: Partial<Env>, present: string[] = []): Env => ({
  platform: "win32",
  extensionPath: "C:\\Users\\x\\.vscode\\extensions\\krishna-venkataraman.process-manager-0.10.0-win32-x64",
  configured: "",
  env: { LOCALAPPDATA: "C:\\Users\\x\\AppData\\Local", ProgramFiles: "C:\\Program Files" },
  exists: (p) => present.includes(p),
  ...over
});

test("the setting wins and a wrong setting is reported, not replaced", () => {
  const p = "D:\\tools\\process-manager.exe";
  const r = findExecutable(base({ configured: p }, [p]));
  assert.ok(isFound(r) && r.path === p && r.source === "setting");
  const missing = findExecutable(base({ configured: p }, ["C:\\Program Files\\Process Manager\\process-manager.exe"]));
  assert.ok(!isFound(missing) && /not found/.test(missing.error));
  const relative = findExecutable(base({ configured: "process-manager.exe" }));
  assert.ok(!isFound(relative) && /full path/.test(relative.error));
});

test("the bundled program is used before installed copies", () => {
  const ext = "C:\\ext";
  const bundled = ext + "\\bin\\process-manager.exe";
  const installed = "C:\\Program Files\\Process Manager\\process-manager.exe";
  const r = findExecutable(base({ extensionPath: ext }, [installed, bundled]));
  assert.ok(isFound(r) && r.source === "bundled");
  const r2 = findExecutable(base({ extensionPath: ext }, [installed]));
  assert.ok(isFound(r2) && r2.source === "installed" && r2.path === installed);
});

test("installed places, including the old program name", () => {
  const old = "C:\\Users\\x\\AppData\\Local\\Programs\\Process Manager\\windows-toolbox.exe";
  const r = findExecutable(base({}, [old]));
  assert.ok(isFound(r) && r.path === old);
  const none = findExecutable(base({}));
  assert.ok(!isFound(none) && none.tried.length >= 4);
});

test("not Windows: nothing is guessed", () => {
  const r = findExecutable(base({ platform: "linux" }, ["C:\\ext\\bin\\process-manager.exe"]));
  assert.ok(!isFound(r) && /Windows/.test(r.error));
  const set = findExecutable(base({ platform: "linux", configured: "/opt/pm" }, ["/opt/pm"]));
  assert.ok(isFound(set));
});

test("server arguments and refresh interval", () => {
  assert.deepEqual(serverArgs(false), ["--mcp"]);
  assert.deepEqual(serverArgs(true), ["--mcp", "--allow-actions"]);
  assert.equal(effectiveInterval(0), 0);
  assert.equal(effectiveInterval(-5), 0);
  assert.equal(effectiveInterval(1), 3);
  assert.equal(effectiveInterval(5.4), 5);
  assert.equal(effectiveInterval(99999), 3600);
  assert.equal(effectiveInterval(NaN), 0);
});
