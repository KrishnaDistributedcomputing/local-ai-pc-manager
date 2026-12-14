# Changelog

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
