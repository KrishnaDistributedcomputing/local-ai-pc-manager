import * as fs from "node:fs";
import * as path from "node:path";
import { execFile, spawn } from "node:child_process";
import * as vscode from "vscode";
import { effectiveInterval, findExecutable, isFound, serverArgs, type Found } from "./exe";
import { McpClient } from "./mcpClient";
import {
  batteryNodes,
  healthNodes,
  healthReportMarkdown,
  processDetailsMarkdown,
  processHeader,
  parseSnapshotOutput,
  processNodes,
  rec,
  statusBar,
  str,
  systemNodes,
  ToolError,
  type Node,
  type SortBy
} from "./model";

const CFG = "procwell";

/** A tree whose content is a list of plain nodes. */
class NodeProvider implements vscode.TreeDataProvider<Node> {
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private nodes: Node[] = [];

  set(nodes: Node[]): void {
    this.nodes = nodes;
    this.changed.fire(undefined);
  }

  getChildren(node?: Node): Node[] {
    return node ? (node.children ?? []) : this.nodes;
  }

  getTreeItem(node: Node): vscode.TreeItem {
    const item = new vscode.TreeItem(
      node.label,
      node.children?.length ? (node.expanded ? vscode.TreeItemCollapsibleState.Expanded : vscode.TreeItemCollapsibleState.Collapsed) : vscode.TreeItemCollapsibleState.None
    );
    item.id = node.id;
    item.description = node.description;
    item.tooltip = node.tooltip ? new vscode.MarkdownString().appendText(node.tooltip) : undefined;
    item.contextValue = node.contextValue;
    if (node.icon) item.iconPath = new vscode.ThemeIcon(node.icon);
    return item;
  }
}

class Controller implements vscode.Disposable {
  readonly processes = new NodeProvider();
  readonly system = new NodeProvider();
  readonly battery = new NodeProvider();
  readonly health = new NodeProvider();
  readonly views: vscode.TreeView<Node>[] = [];
  readonly status: vscode.StatusBarItem;
  readonly out: vscode.OutputChannel;
  private client?: McpClient;
  private exe?: Found;
  private timer?: ReturnType<typeof setInterval>;
  private busy = false;
  private ticks = 0;
  private lastError = "";
  private readonly disposables: vscode.Disposable[] = [];
  private readonly mcpChanged = new vscode.EventEmitter<void>();

  constructor(private readonly ctx: vscode.ExtensionContext) {
    this.out = vscode.window.createOutputChannel("Procwell");
    this.status = vscode.window.createStatusBarItem("procwell.status", vscode.StatusBarAlignment.Right, 50);
    this.status.name = "Procwell";
    this.status.command = "workbench.view.extension.procwell";
    const ids: [string, NodeProvider][] = [
      ["procwell.processes", this.processes],
      ["procwell.system", this.system],
      ["procwell.battery", this.battery],
      ["procwell.health", this.health]
    ];
    for (const [id, provider] of ids) {
      const v = vscode.window.createTreeView<Node>(id, { treeDataProvider: provider, showCollapseAll: id !== "procwell.processes" });
      v.onDidChangeVisibility((e) => e.visible && void this.tick(true), undefined, this.disposables);
      this.views.push(v);
      this.disposables.push(v);
    }
    this.disposables.push(this.status, this.out, this.mcpChanged);
  }

  private cfg<T>(key: string, d: T): T {
    return vscode.workspace.getConfiguration(CFG).get<T>(key, d);
  }

  log(line: string): void {
    this.out.appendLine(new Date().toISOString().slice(11, 19) + " " + line);
  }

  private setContext(key: string, value: boolean): void {
    void vscode.commands.executeCommand("setContext", "procwell." + key, value);
  }

  locate(): Found | undefined {
    const r = findExecutable({
      platform: process.platform,
      extensionPath: this.ctx.extensionPath,
      configured: this.cfg("executablePath", ""),
      env: process.env,
      exists: (p) => {
        try {
          return fs.statSync(p).isFile();
        } catch {
          return false;
        }
      }
    });
    this.setContext("checked", true);
    if (isFound(r)) {
      this.setContext("available", true);
      this.exe = r;
      return r;
    }
    this.setContext("available", false);
    this.exe = undefined;
    this.log(r.error + (r.tried.length ? " Looked in: " + r.tried.join("; ") : ""));
    return undefined;
  }

  get allowActions(): boolean {
    return this.cfg("allowActions", false);
  }

  /** Definition for VS Code's MCP support (Copilot agent mode). */
  mcpDefinitions(): vscode.McpServerDefinition[] {
    if (!this.cfg("mcp.enabled", true)) return [];
    const exe = this.exe ?? this.locate();
    if (!exe) return [];
    const version: string = this.ctx.extension.packageJSON.version;
    return [new vscode.McpStdioServerDefinition("Procwell", exe.path, serverArgs(this.allowActions), {}, version)];
  }

  get onDidChangeMcp(): vscode.Event<void> {
    return this.mcpChanged.event;
  }

  private getClient(): McpClient | undefined {
    if (this.client) return this.client;
    const exe = this.exe ?? this.locate();
    if (!exe) return undefined;
    this.client = new McpClient({
      command: exe.path,
      args: serverArgs(this.allowActions),
      log: (l) => this.log(l),
      version: this.ctx.extension.packageJSON.version
    });
    return this.client;
  }

  async call(name: string, args: Record<string, unknown> = {}, timeoutMs?: number): Promise<unknown> {
    const c = this.getClient();
    if (!c) throw new Error("Procwell was not found");
    return c.callTool(name, args, timeoutMs);
  }

  restart(): void {
    this.client?.dispose();
    this.client = undefined;
    this.exe = undefined;
    this.lastError = "";
    this.setContext("failed", false);
    this.schedule();
    this.mcpChanged.fire();
    void this.tick(true);
  }

  schedule(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = undefined;
    this.status.hide();
    const every = effectiveInterval(this.cfg("refreshIntervalSeconds", 5));
    if (every > 0) this.timer = setInterval(() => void this.tick(false), every * 1000);
    if (this.cfg("showStatusBar", true) && (this.exe ?? this.locate())) this.status.show();
  }

  private visibleByIndex(id: string): boolean {
    const order = ["procwell.processes", "procwell.system", "procwell.battery", "procwell.health"];
    const i = order.indexOf(id);
    return i >= 0 && this.views[i]?.visible === true;
  }

  async tick(force: boolean): Promise<void> {
    if (this.busy) return;
    if (!this.exe && !this.locate()) {
      this.status.hide();
      return;
    }
    this.busy = true;
    this.ticks++;
    try {
      if (this.cfg("showStatusBar", true)) {
        const s = statusBar(await this.call("quick_status", {}));
        this.status.text = s.text;
        this.status.tooltip = s.tooltip;
        this.status.backgroundColor = s.warn ? new vscode.ThemeColor("statusBarItem.warningBackground") : undefined;
        this.status.show();
      } else {
        this.status.hide();
      }
      if (this.visibleByIndex("procwell.processes")) {
        const sort = this.cfg<SortBy>("processSort", "cpu");
        const data = await this.call("list_top_processes", { sort_by: sort, limit: this.cfg("processCount", 25), group_by_name: false });
        this.processes.set(processNodes(data, sort));
        this.views[0].description = processHeader(data, sort);
      }
      if (this.visibleByIndex("procwell.system")) this.system.set(systemNodes(await this.call("system_summary")));
      if (this.visibleByIndex("procwell.battery")) {
        const status = await this.call("battery_status");
        const history = this.ticks % 6 === 1 || force ? await this.call("battery_history", { range: "week" }).catch(() => undefined) : undefined;
        this.battery.set(batteryNodes(status, history ?? this.lastHistory));
        if (history) this.lastHistory = history;
      }
      if (this.visibleByIndex("procwell.health") && (force || this.ticks % 12 === 1)) {
        this.health.set(healthNodes(await this.call("recent_health_findings", { limit: 15 })));
      }
      this.lastError = "";
      this.setContext("failed", false);
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      if (msg !== this.lastError) this.log("refresh failed: " + msg);
      this.lastError = msg;
      this.setContext("failed", true);
      this.status.text = "$(warning) Procwell";
      this.status.tooltip = msg;
    } finally {
      this.busy = false;
    }
  }

  private lastHistory: unknown;

  // -- commands ---------------------------------------------------------------------------

  async endProcess(node?: Node): Promise<void> {
    if (!node?.pid || !node.name) return;
    if (!this.allowActions) {
      const pick = await vscode.window.showInformationMessage("Ending processes is switched off. Turn on Procwell: Allow Actions in your user settings first.", "Open Settings");
      if (pick) void vscode.commands.executeCommand("workbench.action.openSettings", "procwell.allowActions");
      return;
    }
    try {
      const preview = rec(await this.call("end_process", { pid: node.pid, name: node.name }));
      if (preview.status !== "confirmation_required") {
        void vscode.window.showInformationMessage(str(preview.message, str(preview.status, "Done")));
        return;
      }
      const ok = await vscode.window.showWarningMessage(
        str(preview.will_do, "End " + node.name + "?"),
        { modal: true, detail: "This cannot be undone. Windows and security programs are always refused. The action is written to the Procwell action log." },
        "End Process"
      );
      if (ok !== "End Process") return;
      const done = rec(await this.call("end_process", { pid: node.pid, name: node.name, confirm_token: preview.confirm_token }));
      this.log("end_process " + node.name + " (" + node.pid + "): " + str(done.status));
      void vscode.window.showInformationMessage(str(done.message, "Done"));
      void this.tick(true);
    } catch (e) {
      const msg = e instanceof ToolError || e instanceof Error ? e.message : String(e);
      this.log("end_process failed: " + msg);
      void vscode.window.showErrorMessage("Procwell: " + msg);
    }
  }

  async showDetails(node?: Node): Promise<void> {
    if (node?.pid === undefined) return;
    try {
      const md = processDetailsMarkdown(await this.call("get_process", { pid: node.pid }));
      const doc = await vscode.workspace.openTextDocument({ language: "markdown", content: md });
      await vscode.window.showTextDocument(doc, { preview: true });
    } catch (e) {
      void vscode.window.showErrorMessage("Procwell: " + (e instanceof Error ? e.message : String(e)));
    }
  }

  async healthReport(): Promise<void> {
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: "Procwell: checking this PC…" }, async () => {
      try {
        const [summary, security, findings] = await Promise.all([
          this.call("system_summary"),
          this.call("security_status", { include_details: false }, 90000),
          this.call("recent_health_findings", { limit: 15 })
        ]);
        const md = healthReportMarkdown({ summary, security, findings, generated: new Date().toLocaleString() });
        const doc = await vscode.workspace.openTextDocument({ language: "markdown", content: md });
        await vscode.window.showTextDocument(doc, { preview: false });
        await vscode.commands.executeCommand("markdown.showPreviewToSide", doc.uri).then(undefined, () => undefined);
      } catch (e) {
        void vscode.window.showErrorMessage("Procwell: " + (e instanceof Error ? e.message : String(e)));
      }
    });
  }

  openApp(): void {
    const exe = this.exe ?? this.locate();
    if (!exe) {
      void vscode.window.showWarningMessage("Procwell was not found.");
      return;
    }
    // The program with no arguments opens its window. Detached, so closing VS Code does not close it.
    const child = spawn(exe.path, [], { detached: true, stdio: "ignore", windowsHide: false });
    child.on("error", (e) => void vscode.window.showErrorMessage("Could not start Procwell: " + e.message));
    child.unref();
  }

  /** Runs "procwell.exe --snapshot --format both" (no window) and offers the two files. */
  async exportSnapshot(): Promise<void> {
    const exe = this.exe ?? this.locate();
    if (!exe) {
      void vscode.window.showWarningMessage("Procwell was not found.");
      return;
    }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: "Procwell: saving a snapshot of all processes…" }, async () => {
      try {
        const stdout = await new Promise<string>((resolve, reject) => {
          execFile(exe.path, ["--snapshot", "--format", "both"], { windowsHide: true, timeout: 60000 }, (err, out, errOut) =>
            err ? reject(new Error((errOut || err.message).trim())) : resolve(out)
          );
        });
        const files = parseSnapshotOutput(stdout);
        this.log("snapshot: " + (files.json ?? "?") + " " + (files.md ?? "?"));
        if (!files.json && !files.md) throw new Error("the program did not say where it saved the snapshot");
        const pick = await vscode.window.showInformationMessage(
          "Procwell saved a snapshot of all running processes (JSON and Markdown).",
          ...(files.md ? ["Open Markdown"] : []),
          ...(files.json ? ["Open JSON"] : []),
          "Show Folder"
        );
        const first = files.json ?? files.md;
        if (pick === "Open Markdown" && files.md) await vscode.window.showTextDocument(vscode.Uri.file(files.md));
        else if (pick === "Open JSON" && files.json) await vscode.window.showTextDocument(vscode.Uri.file(files.json));
        else if (pick === "Show Folder" && first) await vscode.commands.executeCommand("revealFileInOS", vscode.Uri.file(first));
      } catch (e) {
        void vscode.window.showErrorMessage("Procwell: " + (e instanceof Error ? e.message : String(e)));
      }
    });
  }

  async chooseExecutable(): Promise<void> {
    const pick = await vscode.window.showOpenDialog({ canSelectMany: false, filters: { Programs: ["exe"] }, title: "Choose the Procwell program" });
    if (!pick?.[0]) return;
    await vscode.workspace.getConfiguration(CFG).update("executablePath", pick[0].fsPath, vscode.ConfigurationTarget.Global);
  }

  async setSort(): Promise<void> {
    const items = [
      { label: "CPU", value: "cpu" },
      { label: "Memory", value: "memory" },
      { label: "Disk", value: "disk" }
    ];
    const pick = await vscode.window.showQuickPick(items, { title: "Sort processes by" });
    if (pick) await vscode.workspace.getConfiguration(CFG).update("processSort", pick.value, vscode.ConfigurationTarget.Global);
  }

  openActionLog(): void {
    const appData = process.env.APPDATA;
    if (!appData) {
      void vscode.window.showInformationMessage("The action log is on Windows, in %AppData%\\Windows Toolbox\\mcp-actions.log.");
      return;
    }
    const p = path.join(appData, "Windows Toolbox", "mcp-actions.log");
    if (!fs.existsSync(p)) {
      void vscode.window.showInformationMessage("No action has been taken yet, so there is no action log.");
      return;
    }
    void vscode.window.showTextDocument(vscode.Uri.file(p));
  }

  dispose(): void {
    if (this.timer) clearInterval(this.timer);
    this.client?.dispose();
    this.disposables.forEach((d) => d.dispose());
  }
}

export function activate(ctx: vscode.ExtensionContext): void {
  const c = new Controller(ctx);
  ctx.subscriptions.push(c);
  const reg = (id: string, fn: (...a: never[]) => unknown) => ctx.subscriptions.push(vscode.commands.registerCommand("procwell." + id, fn as (...a: unknown[]) => unknown));

  reg("refresh", () => c.tick(true));
  reg("setSort", () => c.setSort());
  reg("endProcess", (n: Node) => c.endProcess(n));
  reg("showProcessDetails", (n: Node) => c.showDetails(n));
  reg("copyPid", (n: Node) => (n?.pid === undefined ? undefined : vscode.env.clipboard.writeText(String(n.pid))));
  reg("openApp", () => c.openApp());
  reg("showHealthReport", () => c.healthReport());
  reg("exportSnapshot", () => c.exportSnapshot());
  reg("showOutput", () => c.out.show());
  reg("openActionLog", () => c.openActionLog());
  reg("chooseExecutable", () => c.chooseExecutable());
  reg("openSettings", () => vscode.commands.executeCommand("workbench.action.openSettings", "@ext:" + ctx.extension.id));
  reg("openDownloads", () => vscode.env.openExternal(vscode.Uri.parse("https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases")));
  reg("restartServer", () => c.restart());

  ctx.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (!e.affectsConfiguration(CFG)) return;
      if (e.affectsConfiguration(CFG + ".executablePath") || e.affectsConfiguration(CFG + ".allowActions") || e.affectsConfiguration(CFG + ".mcp.enabled")) c.restart();
      else {
        c.schedule();
        void c.tick(true);
      }
    })
  );

  // VS Code's MCP support (Copilot agent mode, "MCP: List Servers").
  if (typeof vscode.lm?.registerMcpServerDefinitionProvider === "function") {
    ctx.subscriptions.push(
      vscode.lm.registerMcpServerDefinitionProvider("procwell.mcp", {
        onDidChangeMcpServerDefinitions: c.onDidChangeMcp,
        provideMcpServerDefinitions: () => c.mcpDefinitions(),
        resolveMcpServerDefinition: (server) => server
      })
    );
  } else {
    c.log("This version of VS Code has no MCP server API; the views still work.");
  }

  c.log("Procwell " + ctx.extension.packageJSON.version + " activated on " + process.platform);
  c.locate();
  c.schedule();
  void c.tick(true);
}

export function deactivate(): void {
  /* subscriptions are disposed by VS Code */
}
