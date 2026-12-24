# Procwell feature map

Authoritative inventory of user-facing features (engineering rules, section 8). Update it whenever a feature is
added, removed or materially changed. Current version: 0.12.0.

## Changes in 0.12.0

Added:
- Process tree view on the Processes page.
- Per-process details: image path, start time, threads, handle count, integrity level, loaded modules (DLLs).
- Digital signature status per process (signed with signer, signed by Windows catalog, unsigned, invalid), with unsigned and invalid highlighted.
- Find which process has a DLL or file loaded.
- Network page: TCP and UDP endpoints per process.
- Startup entries page (read-only): Run/RunOnce, Startup folders, logon and boot tasks, auto-start services, with signatures.
- Suspend, resume and end process tree, each behind a confirmation dialog.
- MCP read tools: process_modules, find_dll, process_signatures, network_endpoints, startup_entries.
- MCP action tools (only with --allow-actions, confirmed): suspend_process, resume_process, end_process_tree.
- Snapshot schema version 2: per-process signature, network endpoints, startup entries.
- IPv6 address redaction.
- Appearance: Light is the default (first run, and when nothing is saved). Dark and System (follows Windows) can be picked with the Appearance menu at the bottom of the sidebar; the choice is saved in %LocalAppData%\Windows Toolbox\appearance.txt.
- Fix: on a PC with many processes, selecting a process pushed its details below all rows; the list and tree now leave room for the details panel.

Removed:
- GPU Trainer (idle-time training supervisor), its one-click setup, the bundled training job (assets/trainer-job), its page, settings, confirmation secret, Guide entry, screenshots and docs. The GPU usage and temperature readings on the Dashboard and in gpu_status stay.

## Existing features

| Feature | Entry point | Purpose |
| --- | --- | --- |
| Dashboard | Sidebar > Monitor > Dashboard | Live CPU, memory, disk, network and GPU overview, security score, usage note. |
| Processes | Sidebar > Monitor > Processes | Running programs; priority, end, explain, snapshot export. |
| System Monitor | Sidebar > Monitor > System Monitor | 60-second charts and alerts. |
| Battery | Sidebar > Monitor > Battery | Charge, health, wear, cycles, history. |
| Inventory, Software, Duplicate apps, Patches, Services, Event Logs, Scheduled Tasks | Sidebar > Manage | Inspect and manage the PC; changes ask first. |
| Security, Reports | Sidebar > Security | Read-only security score and saved reports. |
| Agents, Chat with your PC, Know my PC, AI providers, Self-healing, How local AI works | Sidebar > Automate | Optional local or cloud AI help; actions wait for approval. |
| Launch | Sidebar > Tools | Start browsers and Office, including safe mode. |
| Guide, Help guide, Feedback | Sidebar | In-app help and feedback. |
| Watchdog and safe mode | Automatic | Relaunch once after a crash; safe mode after repeated crashes. |
| Headless snapshot | procwell.exe --snapshot | JSON and Markdown capture for scripts and agents. |
| MCP server | procwell.exe --mcp | Read-only tools for AI assistants; actions only with --allow-actions. |
| VS Code extension | vscode-extension/ | Views in VS Code and MCP registration. |
| Appearance | Sidebar, bottom: Appearance | Light (default), Dark, or System (follows Windows). |

## New features in detail

### Process tree
- Purpose: see which process started which.
- Entry point: Processes > Tree (List/Tree switch).
- Journey: open Processes, choose Tree, optionally type a filter.
- Expected behavior: parents followed by children, indented; a filter keeps matching processes and their ancestors; cycles and reused parent PIDs are shown as roots.
- Dependencies: parent PIDs from sysinfo.
- Errors: none specific; an empty list shows nothing.
- Acceptance: tree order matches parent links; filtering keeps ancestors.
- Verification: unit tests in inspect.rs (build_tree, descendants); runtime check on Windows.

### Process details and modules
- Purpose: inspect one process like a process explorer.
- Entry point: select a process on Processes; the detail panel opens below the list.
- Expected behavior: image path, start time, thread count, handle count, integrity level, signature, loaded modules.
- Errors: protected or elevated processes show "access denied (needs admin)" for fields Windows will not give; an ended process is reported as ended.
- Acceptance: details load in the background without freezing the UI; denials never crash.
- Verification: runtime check on Windows with a normal and a protected process.

### Digital signatures
- Purpose: spot unsigned or tampered programs.
- Entry point: Signature column in the list and tree views; Check signatures in the toolbar.
- Expected behavior: Signed (with signer), Signed (Windows catalog), Unsigned, Invalid signature, Not available. Unsigned and invalid are highlighted.
- Dependencies: WinVerifyTrust, catalog verification, CryptoAPI for the signer name. Results are cached per path, size and time.
- Verification: runtime check on Windows.

### Find DLL or file
- Entry point: Processes > Find DLL.
- Journey: type part of a DLL or file name; matching processes are listed; click one to select it.
- Errors: processes whose modules cannot be read are counted as not readable.
- Verification: runtime check on Windows; MCP tool find_dll.

### Network endpoints
- Entry point: Sidebar > Monitor > Network.
- Expected behavior: TCP, TCP6, UDP and UDP6 endpoints with local and remote address and port, state and owning process; filters All, TCP, UDP, Listening and a text filter.
- Dependencies: GetExtendedTcpTable, GetExtendedUdpTable.
- Verification: unit tests in netconn.rs; runtime check on Windows.

### Startup entries
- Entry point: Sidebar > Manage > Startup entries.
- Expected behavior: read-only list of Run/RunOnce (HKCU, HKLM, 32-bit view), Startup folders, scheduled tasks at logon or boot, and auto-start services, with program path (no arguments), enabled state and signature. Tasks come from the task files, or from schtasks.exe when a standard user cannot list that folder. Store apps signed only as a package show "Not available" rather than unsigned.
- Verification: unit tests in autoruns.rs; runtime check on Windows.

### Suspend, resume, end process tree
- Entry point: Processes, with a process selected: Suspend, Resume, End process tree.
- State: button > confirmation dialog > action on a worker thread > status message.
- Errors: protected processes are refused; access denied shows "access denied (needs admin)"; a PID reused by another program is refused by the identity check; protected children in a tree are skipped.
- MCP: suspend_process, resume_process, end_process_tree only with --allow-actions and confirmation.
- Verification: MCP tests v012_process_actions_*; runtime check on Windows.

### Snapshot schema version 2
- Entry point: Processes > Export snapshot, procwell.exe --snapshot, MCP snapshot_processes.
- Expected behavior: schema_version 2; each process has signature; network_endpoints and startup_entries are included; redacted; no command lines.
- Verification: snapshot tests against docs/snapshot.schema.json.

## Design (v0.13.0)

- Windows 11 style light theme (default): neutral background, white cards with hairline border and soft shadow, single accent #005FB8. Dark and System remain options.
- Dashboard stat cards (big number, progress bar, trend line) and a Quick actions row linking to Processes, Network, Startup entries, Security and Reports.
- Sidebar: accent bar on the selected item; AI, Tools and Help groups fold (click the heading); a group opens when one of its pages is shown.
- End process and End process tree are red outlined buttons and still ask for confirmation.
- Fonts and icons unchanged: Inter (OFL), JetBrains Mono (OFL), Phosphor (MIT).
