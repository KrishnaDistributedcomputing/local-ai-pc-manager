# Changelog

## 0.16.2

- Outcome-first extension copy. MCP setting text refers to Copilot and MCP clients, not generic AI branding.

## 0.16.1

- Works with Procwell 0.16.1, which refreshes the app's colours and typography.

## 0.16.0

- Works with Procwell 0.16.0, which adds a local process command line and Disk usage actions.

## 0.15.0

- Works with Procwell 0.15.0, which adds page illustrations, a welcome screen, an About dialog and a Text size setting.

## 0.14.0

- Works with Procwell 0.14.0. The MCP server it registers has the new read-only tools `memory_breakdown`, `disk_usage`, `who_uses_file` and `trust_check`, and snapshots include a `memory_breakdown`.


## 0.13.0

- Works with Procwell 0.13.0 (visual redesign of the app; the MCP tools are unchanged).

## 0.12.0

- Works with Procwell 0.12.0. The MCP server it registers has the new read tools `process_modules`, `find_dll`, `process_signatures`, `network_endpoints` and `startup_entries`, and snapshots use schema version 2. With actions allowed, `suspend_process`, `resume_process` and `end_process_tree` are also available, each with confirmation.

## 0.11.0

- **Renamed to Procwell** (formerly Process Manager). The extension ID is now `krishna-venkataraman.procwell`; commands are *Procwell: …* and settings are under `procwell.`. If you had changed `processManager.executablePath` or `processManager.allowActions`, set the new `procwell.` settings again.
- New command **Procwell: Export Snapshot**: saves every running process as JSON and Markdown (no command lines, redacted) and offers to open them.
- The MCP server it registers is now `procwell` and has the new read tool `snapshot_processes`.
- The program is also found under its earlier folder and file names (`Process Manager`, `windows-toolbox.exe`).
- New: a link to the [Procwell Help Guide](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/blob/main/docs/HELP.md).

## 0.10.0

First release.

- Activity-bar views: Processes, System, Battery, Health.
- Status bar with CPU, memory and battery.
- Commands: refresh, sort, details, copy PID, open the app, health report, action log, choose program, restart server.
- Optional *End Process* (setting `procwell.allowActions`, off by default) with a modal confirmation and a log.
- Registers Procwell as an MCP server for VS Code.
- Get Started walkthrough.
