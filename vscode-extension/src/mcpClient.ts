// A small MCP client for the stdio transport: it starts the Process Manager program with --mcp,
// does the handshake and calls tools. No "vscode" import (unit-tested against a mock server and,
// with PM_E2E_EXE, against the real program).
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { parseToolResult } from "./model";

export interface ClientOptions {
  command: string;
  args: string[];
  env?: NodeJS.ProcessEnv;
  log?: (line: string) => void;
  timeoutMs?: number;
  version?: string;
}

interface Pending {
  resolve: (v: unknown) => void;
  reject: (e: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export const PROTOCOL_VERSION = "2025-06-18";

export class McpClient {
  private proc?: ChildProcessWithoutNullStreams;
  private buffer = "";
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private ready?: Promise<void>;
  private disposed = false;

  constructor(private readonly opts: ClientOptions) {}

  get running(): boolean {
    return this.proc !== undefined && this.proc.exitCode === null && !this.proc.killed;
  }

  /** Starts the program and does the handshake, once; later calls reuse it (or restart it after it died). */
  ensureStarted(): Promise<void> {
    if (this.disposed) return Promise.reject(new Error("the client was shut down"));
    if (this.ready && this.running) return this.ready;
    this.ready = this.start();
    this.ready.catch(() => {
      this.ready = undefined;
    });
    return this.ready;
  }

  private async start(): Promise<void> {
    const log = this.opts.log ?? (() => undefined);
    this.buffer = "";
    log("starting " + this.opts.command + " " + this.opts.args.join(" "));
    const proc = spawn(this.opts.command, this.opts.args, {
      stdio: ["pipe", "pipe", "pipe"],
      windowsHide: true,
      env: { ...process.env, ...this.opts.env }
    });
    this.proc = proc;
    proc.stdout.setEncoding("utf8");
    proc.stderr.setEncoding("utf8");
    proc.stdout.on("data", (chunk: string) => this.onData(chunk));
    proc.stderr.on("data", (chunk: string) => chunk.split(/\r?\n/).filter(Boolean).forEach((l) => log("[server] " + l)));
    proc.stdin.on("error", () => undefined);
    const spawned = new Promise<void>((resolve, reject) => {
      proc.once("spawn", () => resolve());
      proc.once("error", (e) => reject(new Error("could not start " + this.opts.command + ": " + e.message)));
    });
    proc.once("exit", (code, signal) => {
      log("server exited (" + (code ?? signal) + ")");
      if (this.proc === proc) this.proc = undefined;
      this.failAll(new Error("the Process Manager server stopped (" + (code ?? signal) + ")"));
    });
    await spawned;
    await this.request(
      "initialize",
      { protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: "process-manager-vscode", version: this.opts.version ?? "0" } },
      15000
    );
    this.notify("notifications/initialized");
  }

  private onData(chunk: string): void {
    this.buffer += chunk;
    let i: number;
    while ((i = this.buffer.indexOf("\n")) >= 0) {
      const line = this.buffer.slice(0, i).trim();
      this.buffer = this.buffer.slice(i + 1);
      if (line) this.onLine(line);
    }
    if (this.buffer.length > 8 * 1024 * 1024) {
      this.buffer = "";
      this.failAll(new Error("the server sent a line that is too long"));
    }
  }

  private onLine(line: string): void {
    let msg: { id?: number | string; result?: unknown; error?: { message?: string }; method?: string };
    try {
      msg = JSON.parse(line);
    } catch {
      this.opts.log?.("ignored a line that is not JSON: " + line.slice(0, 80));
      return;
    }
    if (msg.method && msg.id !== undefined) {
      // A request from the server (for example elicitation): this client offers nothing.
      this.send({ jsonrpc: "2.0", id: msg.id, error: { code: -32601, message: "not supported by this client" } });
      return;
    }
    if (typeof msg.id !== "number") return;
    const p = this.pending.get(msg.id);
    if (!p) return;
    this.pending.delete(msg.id);
    clearTimeout(p.timer);
    if (msg.error) p.reject(new Error(msg.error.message ?? "request failed"));
    else p.resolve(msg.result);
  }

  private send(obj: unknown): void {
    if (!this.proc || !this.proc.stdin.writable) return;
    this.proc.stdin.write(JSON.stringify(obj) + "\n");
  }

  private notify(method: string): void {
    this.send({ jsonrpc: "2.0", method });
  }

  private request(method: string, params: unknown, timeoutMs: number): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(method + " timed out after " + Math.round(timeoutMs / 1000) + " s"));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      if (!this.proc) {
        this.pending.delete(id);
        clearTimeout(timer);
        reject(new Error("the server is not running"));
        return;
      }
      this.send({ jsonrpc: "2.0", id, method, params });
    });
  }

  private failAll(e: Error): void {
    for (const [id, p] of this.pending) {
      clearTimeout(p.timer);
      p.reject(e);
      this.pending.delete(id);
    }
  }

  /** Calls a tool and returns its data (parsed JSON). Throws ToolError when the tool reports an error. */
  async callTool(name: string, args: Record<string, unknown> = {}, timeoutMs?: number): Promise<unknown> {
    await this.ensureStarted();
    const result = await this.request("tools/call", { name, arguments: args }, timeoutMs ?? this.opts.timeoutMs ?? 30000);
    return parseToolResult(result);
  }

  dispose(): void {
    this.disposed = true;
    this.failAll(new Error("the client was shut down"));
    const p = this.proc;
    this.proc = undefined;
    if (p) {
      try {
        p.stdin.end();
      } catch {
        /* already closed */
      }
      setTimeout(() => {
        if (p.exitCode === null) p.kill();
      }, 1500).unref();
    }
  }
}
