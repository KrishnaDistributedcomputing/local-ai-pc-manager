# Procwell as an MCP server

Procwell can run as a **Model Context Protocol (MCP) server**, so an assistant or MCP client (GitHub Copilot in VS Code, Claude Desktop, Cursor and others) can look at your PC with real, redacted data: *"Why is my PC slow?"*, *"How healthy is my battery?"*, *"What starts with Windows?"*

It is the same program you already have, started with a flag:

```
procwell.exe --mcp                  (read-only; the default)
procwell.exe --mcp --allow-actions  (also offers two actions that ask you first)
```

Release assets and the VS Code extension carry the program as `procwell.exe`; it is the same program. The server talks over standard input and output (stdio), makes **no network connection**, shows no window, and exits when the client closes.

## Install

| Where | How |
| --- | --- |
| **VS Code** | Install the *Procwell* extension. It registers the server by itself (*MCP: List Servers* shows it). |
| **VS Code, by hand** | In `.vscode/mcp.json` or your user `mcp.json`: `{"servers": {"procwell": {"type": "stdio", "command": "C:\\Path\\To\\procwell.exe", "args": ["--mcp"]}}}` |
| **Claude Desktop** | Download `procwell-<version>.mcpb` from [Releases](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) and open it, or add to `claude_desktop_config.json`: `{"mcpServers": {"procwell": {"command": "C:\\Path\\To\\procwell.exe", "args": ["--mcp"]}}}` |
| **Cursor and others** | The same `command` and `args` in the client's MCP settings. |
| **MCP Registry** | `io.github.KrishnaDistributedcomputing/procwell` once published. |

Use the full path, with doubled backslashes in JSON.

## Tools

All read tools are marked `readOnlyHint`: they never change anything. A reply is capped at 100,000 characters.

| Tool | What it returns |
| --- | --- |
| `system_summary` | CPU, memory, disks, network, uptime, GPU, battery and the top programs. Start here. |
| `quick_status` | CPU %, memory %, process count, battery %. Cheap; the status bar uses it. |
| `list_top_processes` | Top programs by cpu, memory or disk (`sort_by`, `limit`, `group_by_name`). |
| `get_process` | One process by PID: usage, path, parent, children, start time, protection status. |
| `process_tree` | Parents and children with totals per branch (`root_pid`, `max_depth`, `max_nodes`). |
| `gpu_status` | NVIDIA load, temperature, video memory, power, clocks (needs the driver). |
| `battery_status` | Charge, state, draw, time left, health, cycles, power mode. |
| `battery_history` | Time on battery, drain per hour, typical runtime over a `range`. |
| `usage_trends` | CPU, memory and GPU averages and peaks, busiest hour. |
| `startup_apps` | What starts with Windows (Run keys and Startup folders), without arguments. |
| `services_summary` | Service counts and a filtered list (`filter`, `query`, `limit`). |
| `security_status` | The app's read-only security checks and score. |
| `installed_apps` | Installed programs (`query`, `sort_by`, `limit`); no uninstall commands. |
| `recent_health_findings` | Self-healing findings with *what it means* and *what to do*. |
| `snapshot_processes` | **New in v0.11.0.** Every running process (PID, parent, name, program path, CPU %, memory, start time, status, flags) plus a host summary and top-N lists, as JSON or a Markdown report (`format`: json or md, `top_n`). See [Process snapshots](#process-snapshots-headless-use). |
| `process_modules` | **New in v0.12.0.** One process by PID: image path, start time, threads, handles, integrity level, signature and loaded modules (DLLs). Fields that need administrator rights say "access denied (needs admin)". |
| `find_dll` | **New in v0.12.0.** Which processes have a DLL or file loaded (`query`, `limit`). |
| `process_signatures` | **New in v0.12.0.** Signature of each running program (`only_unsigned`, `query`, `limit`). |
| `network_endpoints` | **New in v0.12.0.** TCP and UDP endpoints with addresses, ports, state and owning process (`protocol`, `pid`, `query`, `limit`). |
| `startup_entries` | **New in v0.12.0.** Run/RunOnce keys, Startup folders, logon and boot tasks and auto-start services, with signatures (`query`, `only_unsigned`, `limit`). |
| `memory_breakdown` | **New in v0.14.0.** Physical memory (total, in use, available, cached, free), commit charge and limit, kernel paged and nonpaged memory, and the processes using the most private bytes (`limit`). |
| `disk_usage` | **New in v0.14.0.** Sizes of a local folder and its largest sub-folders and files, read-only; links and junctions are not followed (`path`, `depth` 0 to 3, `limit`). Personal profile folder names under Users, a relocated ProfilesDirectory, or any other ProfileList root (registered or not) are replaced with `<current profile>` or `<profile-N>`. |
| `who_uses_file` | **New in v0.14.0.** Which programs have a file open or loaded, from the Windows Restart Manager; nothing is closed (`path`). |
| `trust_check` | **New in v0.14.0.** Running programs and startup entries whose file is unsigned or has an invalid signature, with a location hint. Offline; nothing is sent to VirusTotal (`limit`). |

With `--allow-actions` five more tools appear (`end_process`, `suspend_process`, `resume_process`, `end_process_tree`, `open_settings_page`); see [Actions](#actions-and-how-they-are-kept-safe).

### Resources and prompts

- Resources: `procwell://system/snapshot`, `procwell://battery/status`, `procwell://health/findings` and `procwell://snapshot/latest` (a fresh process snapshot, taken when it is read). Before v0.11.0 the scheme was `process-manager://`; that spelling, and `processmanager://snapshot/latest`, are still accepted when reading.
- Prompts: `why_is_my_pc_slow`, `battery_check`, `security_review`. Each tells the assistant which tools to call and to explain the result in plain words.

## Process snapshots (headless use)

A snapshot is one document that records **every running process** at one moment, built for people and for scripts or assistants that watch a PC without anyone at the screen. There are three ways to get it, all read-only and all redacted the same way:

| How | What |
| --- | --- |
| MCP tool `snapshot_processes` | Arguments `format` (`json` by default, or `md` for a Markdown report) and `top_n` (1 to 50, default 10). No `--allow-actions` needed. A reply is capped at 100,000 characters: on a PC with very many processes the least interesting, unflagged ones are left out of the list and `summary.processes_omitted` says how many (flagged and top-N processes are always kept). |
| MCP resource `procwell://snapshot/latest` | The same JSON, taken fresh when the resource is read. |
| Command line `procwell.exe --snapshot [--format json\|md\|both] [--out <folder>] [--stdout]` | Writes `snapshot-<UTC time>.json` and/or `.md` to `%LocalAppData%\Windows Toolbox\snapshots\` (or `--out`), prints the paths and exits 0. No window. `--stdout` prints the JSON (or the Markdown with `--format md`) instead of writing files. Also in the app: *Processes → Export snapshot*, and in VS Code: *Procwell: Export Snapshot*. |

**What is in it** (schema: [snapshot.schema.json](snapshot.schema.json), `schema_version` 2 since v0.12.0): a timestamp (UTC), a host summary (OS, CPU, memory, uptime), a summary with the top CPU and memory users, and every process with PID, parent PID, name, program path, CPU % (of the whole CPU), memory MB, start time and status. The Markdown report has the summary, top CPU, top memory, flagged processes and the full table.

**Flags** are simple hints, with the thresholds written into each snapshot: `high_cpu` (25% or more of the whole CPU), `high_memory` (2 GB or more, or 10% or more of RAM) and `running_from_temp` (the program file is in a Temp folder).

**Privacy.** Every string passes through the same redactor as the other tools (user name, PC name, profile paths, e-mail, IP and MAC addresses). **Command lines are not collected at all**, nor environment variables or open files. Since schema version 2 (v0.12.0) the snapshot includes each process's digital signature, the network endpoints and the startup entries; IPv4 and IPv6 addresses are redacted. Redaction matches your own user and PC name and common patterns; a program or folder named after a customer or a project is shown as it is.

**Example: every 15 minutes with Task Scheduler**

```
schtasks /Create /TN "Procwell snapshot" /SC MINUTE /MO 15 /TR "\"C:\Tools\procwell.exe\" --snapshot --format both --out D:\Snapshots"
```

**Example: a prompt for an agent that reads the files**

> Read the newest file in D:\Snapshots (JSON; schema in docs/snapshot.schema.json). Tell me if anything looks wrong: processes flagged high_cpu or high_memory, anything running_from_temp, one program appearing many times, or memory use above 85%. Compare with the previous snapshot if there is one. Answer in five lines or fewer, say what to look at first, and do not end any process.

Procwell never deletes old snapshots (a pair is roughly 150 KB). Delete them yourself, for example with `forfiles /P D:\Snapshots /M snapshot-*.* /D -7 /C "cmd /c del @path"`.

## Privacy

Every string in every reply passes through the app's redactor first: your Windows user name, the PC name, profile paths, e-mail addresses, and IPv4, IPv6 and MAC addresses are replaced. Command lines and environment variables are never read. The server only reads what the app already reads for its own pages. **The assistant you connect decides where the answers go**: with a cloud assistant, the redacted text goes to that provider. Connect only assistants you trust with that information.

## Actions and how they are kept safe

Off unless you start the server with `--allow-actions` (in VS Code, the user setting `procwell.allowActions`).

| Tool | What it does |
| --- | --- |
| `end_process` | Ends one program by PID, only if its name still matches (guards against a reused PID). |
| `open_settings_page` | Opens one of 12 fixed Windows Settings pages (Windows Update, Startup apps, Battery, Storage and so on). |

The server enforces these in code, whatever the assistant says:

1. **Confirmation every time.** If the client supports MCP *elicitation*, you get a confirm prompt that says exactly what will happen. Otherwise the first call returns a preview and a one-time token (valid 120 seconds, single use, bound to that exact action); the assistant must show you the preview and call again with the token only after you agree.
2. **Refusals.** Windows and security programs (svchost, lsass, csrss, MsMpEng, the app itself and the app's own protected list) and anything running from the Windows folder are refused, with the reason.
3. **No elevation, no shell.** The program runs as you, never asks for administrator rights and never runs a command line the assistant supplies. Settings pages come from a fixed list and pass the same URI check as the rest of the app.
4. **Everything is logged**, including refusals, to `mcp-actions.log` in the app's data folder (the VS Code command *Procwell: Open MCP Action Log* opens it). The file rotates at 1 MB.

## Troubleshooting

- *Nothing happens in the client*: run `procwell.exe --mcp` in a terminal, paste `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}` and press Enter. A JSON reply means the server works.
- *SmartScreen or antivirus warns*: unless you use an official signed release, the program carries a self-signed certificate. Check the SHA-256 on the release page.
- *GPU says unavailable*: no NVIDIA driver (`nvidia-smi`) on this PC.
- *Empty trends*: the app has to run for a while to record history; the server only reads it.

## For maintainers

- Protocol: JSON-RPC 2.0 over newline-delimited stdio; protocol versions 2025-06-18, 2025-03-26 and 2024-11-05. No MCP SDK dependency (hand-rolled, `serde_json` only). Code: `src/mcp/`.
- Tests: `cargo test mcp` (unit tests with a fake host) and `python3 tools/mcp_smoke.py <exe> <transcript>` (a real stdio session: read-only, token flow, elicitation flow, redaction, action log; runs against the Linux demo build with `TOOLBOX_DEMO=1`).
- Packaging: `server.json` (MCP Registry, `mcpb` package), `mcpb/manifest.json` and `.github/workflows/release.yml`.
- Registry rules that matter: the server name starts with `io.github.<github-user>/` (case as on GitHub), the description is at most 100 characters, an `mcpb` package needs the exact SHA-256 of the file at the release URL, and the URL must contain "mcp".
