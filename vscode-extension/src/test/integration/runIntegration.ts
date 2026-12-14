// Starts a real VS Code (downloaded once into .vscode-test), loads this extension from source and runs suite.js inside it.
//   PM_E2E_EXE=/path/to/program npm run test:integration       (a Linux preview build with TOOLBOX_DEMO=1 works)
import { runTests } from "@vscode/test-electron";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

async function main(): Promise<void> {
  const exe = process.env.PM_E2E_EXE;
  if (!exe) {
    console.log("PM_E2E_EXE is not set: skipping the VS Code integration test");
    return;
  }
  const root = path.resolve(__dirname, "..", "..", "..");
  const userData = mkdtempSync(path.join(tmpdir(), "pm-vscode-"));
  mkdirSync(path.join(userData, "User"), { recursive: true });
  writeFileSync(
    path.join(userData, "User", "settings.json"),
    JSON.stringify({ "processManager.executablePath": exe, "processManager.refreshIntervalSeconds": 3, "update.mode": "none", "telemetry.telemetryLevel": "off", "workbench.startupEditor": "none" })
  );
  await runTests({
    extensionDevelopmentPath: root,
    extensionTestsPath: path.resolve(__dirname, "suite"),
    launchArgs: ["--user-data-dir", userData, "--disable-workspace-trust", "--disable-extensions", "--no-sandbox", "--disable-gpu"],
    extensionTestsEnv: { TOOLBOX_DEMO: "1" }
  });
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
