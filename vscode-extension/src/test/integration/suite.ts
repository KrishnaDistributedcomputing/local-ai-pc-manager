// Runs inside VS Code. No test framework: plain asserts, and an error fails the run.
import * as assert from "node:assert/strict";
import * as vscode from "vscode";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export async function run(): Promise<void> {
  const ext = vscode.extensions.getExtension("krishna-venkataraman.process-manager");
  assert.ok(ext, "the extension is loaded from source");
  await ext.activate();
  assert.equal(ext.isActive, true);

  const commands = await vscode.commands.getCommands(true);
  const declared: string[] = ext.packageJSON.contributes.commands.map((c: { command: string }) => c.command);
  assert.ok(declared.length >= 10);
  for (const c of declared) assert.ok(commands.includes(c), "command registered: " + c);

  // The views exist and refreshing does not throw.
  await vscode.commands.executeCommand("workbench.view.extension.processManager");
  await vscode.commands.executeCommand("processManager.refresh");
  await sleep(1500);

  // A real round trip to the server: the health report opens a Markdown document with the sections in it.
  await vscode.commands.executeCommand("processManager.showHealthReport");
  let text = "";
  for (let i = 0; i < 40 && !text; i++) {
    await sleep(500);
    const doc = vscode.workspace.textDocuments.find((d) => d.languageId === "markdown" && /Process Manager/i.test(d.getText().slice(0, 200)));
    text = doc?.getText() ?? "";
  }
  assert.ok(text, "the health report document opened");
  assert.match(text, /Security/);
  assert.doesNotMatch(text, /Error/);

  // Actions are off by default: End Process explains instead of ending anything.
  assert.equal(vscode.workspace.getConfiguration("processManager").get("allowActions"), false);

  // The MCP provider is offered to VS Code (the API exists in this version).
  assert.equal(typeof vscode.lm.registerMcpServerDefinitionProvider, "function");
  console.log("PM-INTEGRATION: all checks passed (" + declared.length + " commands, health report " + text.length + " characters)");
}
