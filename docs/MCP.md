# Process Manager as an MCP server

Process Manager can run as a **Model Context Protocol (MCP) server**, so an AI assistant (GitHub Copilot in VS Code, Claude Desktop, Cursor and others) can look at your PC with real, redacted data: *"Why is my PC slow?"*, *"How healthy is my battery?"*, *"What starts with Windows?"*

It is the same program you already have, started with a flag:

```
windows-toolbox.exe --mcp                  (read-only; the default)
windows-toolbox.exe --mcp --allow-actions  (also offers two actions that ask you first)
```

Release assets and the VS Code extension carry the program as `process-manager.exe`; it is the same program. The server talks over standard input and output (stdio), makes **no network connection**, shows no window, and exits when the client closes.

## Install

| Where | How |
| --- | --- |
| **VS Code** | Install the *Process Manager* extension. It registers the server by itself (*MCP: List Servers* shows it). |
| **VS Code, by hand** | In `.vscode/mcp.json` or your user `mcp.json`: `{"servers": {"process-manager": {"type": "stdio", "command": "C:\\Path\\To\\process-manager.exe", "args": ["--mcp"]}}}` |
| **Claude Desktop** | Download `process-manager-<version>.mcpb` from [Releases](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) and open it, or add to `claude_desktop_config.json`: `{"mcpServers": {"process-manager": {"command": "C:\\Path\\To\\process-manager.exe", "args": ["--mcp"]}}}` |
| **Cursor and others** | The same `command` and `args` in the client's MCP settings. |
| **MCP Registry** | `io.github.KrishnaDistributedcomputing/process-manager` once published. |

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

With `--allow-actions` two more tools appear; see [Actions](#actions-and-how-they-are-kept-safe).

### Resources and prompts

- Resources: `process-manager://system/snapshot`, `process-manager://battery/status`, `process-manager://health/findings`.
- Prompts: `why_is_my_pc_slow`, `battery_check`, `security_review`. Each tells the assistant which tools to call and to explain the result in plain words.

## Privacy

Every string in every reply passes through the app's redactor first: your Windows user name, the PC name, profile paths, e-mail addresses, and IPv4, IPv6 and MAC addresses are replaced. Command lines and environment variables are never read. The server only reads what the app already reads for its own pages. **The assistant you connect decides where the answers go**: with a cloud assistant, the redacted text goes to that provider. Connect only assistants you trust with that information.

## Actions and how they are kept safe

Off unless you start the server with `--allow-actions` (in VS Code, the user setting `processManager.allowActions`).

| Tool | What it does |
| --- | --- |
| `end_process` | Ends one program by PID, only if its name still matches (guards against a reused PID). |
| `open_settings_page` | Opens one of 12 fixed Windows Settings pages (Windows Update, Startup apps, Battery, Storage and so on). |

The server enforces these in code, whatever the assistant says:

1. **Confirmation every time.** If the client supports MCP *elicitation*, you get a confirm prompt that says exactly what will happen. Otherwise the first call returns a preview and a one-time token (valid 120 seconds, single use, bound to that exact action); the assistant must show you the preview and call again with the token only after you agree.
2. **Refusals.** Windows and security programs (svchost, lsass, csrss, MsMpEng, the app itself and the app's own protected list) and anything running from the Windows folder are refused, with the reason.
3. **No elevation, no shell.** The program runs as you, never asks for administrator rights and never runs a command line the assistant supplies. Settings pages come from a fixed list and pass the same URI check as the rest of the app.
4. **Everything is logged**, including refusals, to `mcp-actions.log` in the app's data folder (the VS Code command *Process Manager: Open MCP Action Log* opens it). The file rotates at 1 MB.

## Troubleshooting

- *Nothing happens in the client*: run `process-manager.exe --mcp` in a terminal, paste `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}` and press Enter. A JSON reply means the server works.
- *SmartScreen or antivirus warns*: unless you use an official signed release, the program carries a self-signed certificate. Check the SHA-256 on the release page.
- *GPU says unavailable*: no NVIDIA driver (`nvidia-smi`) on this PC.
- *Empty trends*: the app has to run for a while to record history; the server only reads it.

## For maintainers

- Protocol: JSON-RPC 2.0 over newline-delimited stdio; protocol versions 2025-06-18, 2025-03-26 and 2024-11-05. No MCP SDK dependency (hand-rolled, `serde_json` only). Code: `src/mcp/`.
- Tests: `cargo test mcp` (unit tests with a fake host) and `python3 tools/mcp_smoke.py <exe> <transcript>` (a real stdio session: read-only, token flow, elicitation flow, redaction, action log; runs against the Linux demo build with `TOOLBOX_DEMO=1`).
- Packaging: `server.json` (MCP Registry, `mcpb` package), `mcpb/manifest.json` and `.github/workflows/release.yml`.
- Registry rules that matter: the server name starts with `io.github.<github-user>/` (case as on GitHub), the description is at most 100 characters, an `mcpb` package needs the exact SHA-256 of the file at the release URL, and the URL must contain "mcp".
