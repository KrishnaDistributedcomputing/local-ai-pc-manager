// Finds the Procwell program. No "vscode" import (unit-tested).
import * as path from "node:path";

export interface Found {
  path: string;
  source: "setting" | "bundled" | "installed";
}

export interface NotFound {
  error: string;
  tried: string[];
}

export interface Env {
  platform: string;
  extensionPath: string;
  configured: string;
  env: Record<string, string | undefined>;
  exists: (p: string) => boolean;
}

// procwell.exe, then the names used before v0.11.0.
const NAMES = ["procwell.exe", "process-manager.exe", "windows-toolbox.exe"];

export function findExecutable(e: Env): Found | NotFound {
  const tried: string[] = [];
  const configured = e.configured.trim();
  if (configured) {
    // An explicit setting is the only thing tried: a wrong path is reported, not silently replaced.
    if (!path.win32.isAbsolute(configured) && !path.posix.isAbsolute(configured)) {
      return { error: "The setting procwell.executablePath must be a full path: " + configured, tried: [configured] };
    }
    if (e.exists(configured)) return { path: configured, source: "setting" };
    return { error: "The program set in procwell.executablePath was not found: " + configured, tried: [configured] };
  }
  if (e.platform !== "win32") {
    return { error: "Procwell reads a Windows PC. Set procwell.executablePath only if you know what you are doing.", tried };
  }
  const bundled = (e.platform === "win32" ? path.win32 : path).join(e.extensionPath, "bin", "procwell.exe");
  tried.push(bundled);
  if (e.exists(bundled)) return { path: bundled, source: "bundled" };
  const roots: string[] = [];
  const local = e.env.LOCALAPPDATA;
  // Folder names: Procwell, then the names used before v0.11.0.
  const folders = ["Procwell", "Process Manager", "Windows Toolbox"];
  for (const f of folders) {
    if (local) roots.push(path.win32.join(local, "Programs", f), path.win32.join(local, f));
    roots.push(path.win32.join(e.env.ProgramFiles ?? "C:\\Program Files", f));
  }
  for (const r of roots) {
    for (const n of NAMES) {
      const p = path.win32.join(r, n);
      tried.push(p);
      if (e.exists(p)) return { path: p, source: "installed" };
    }
  }
  return { error: "Procwell was not found.", tried };
}

export function isFound(r: Found | NotFound): r is Found {
  return "path" in r;
}

/** The command line for the MCP server. */
export function serverArgs(allowActions: boolean): string[] {
  return allowActions ? ["--mcp", "--allow-actions"] : ["--mcp"];
}

/** The refresh period the extension really uses (0 = manual only). */
export function effectiveInterval(seconds: number): number {
  if (!Number.isFinite(seconds) || seconds <= 0) return 0;
  return Math.min(3600, Math.max(3, Math.round(seconds)));
}
