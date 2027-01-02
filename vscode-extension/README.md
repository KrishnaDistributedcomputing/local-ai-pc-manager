# Procwell for VS Code

Know what's running on your Windows PC without leaving the editor. Optional MCP tools let assistants such as Copilot read redacted live data from Procwell on your machine.

**New to Procwell? Read the [Procwell Help Guide](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/blob/main/docs/HELP.md).** *Formerly Process Manager.*

![Procwell dashboard](media/dashboard.png)

This extension is a companion to **Procwell**, a free Windows app that watches your PC: processes, CPU, memory, disk, GPU, battery, security checks and self-healing findings. Everything stays on your PC. The extension talks to the program locally and sends nothing elsewhere.

## What you get

- **Activity-bar views**: *Processes* (top programs by CPU, memory or disk), *System* (CPU, memory, disks, network, GPU, uptime), *Battery* (charge, health, cycles, typical runtime) and *Health* (what the self-healing checks found, with what it means and what to do).
- **Status bar**: CPU, memory and battery at a glance. It turns amber when CPU or memory is above 90%, or the battery is under 20% and unplugged.
- **Commands** (Ctrl+Shift+P, type *Procwell*): refresh, sort, show process details, copy a PID, open the full app, show a health report, export a snapshot of all processes (JSON and Markdown, no command lines), open the action log.
- **MCP server**: the extension registers Procwell as an MCP server, so Copilot's agent mode (and other MCP clients inside VS Code) can answer *"why is my PC slow?"*, *"how is my battery?"* or *"what starts with Windows?"* from real data. See [the MCP guide](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/blob/main/docs/MCP.md).
- **A guided walkthrough**: *Get Started with Procwell* on the Welcome page.

![Self-healing findings](media/self-healing.png)

## Requirements

- Windows 10 or 11 (64-bit). The extension does nothing useful on macOS or Linux, and says so.
- The Procwell program. The Windows build of this extension carries a copy of it; if you installed the extension from a source without it, install Procwell from [GitHub Releases](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) or set `procwell.executablePath`.

## Safe by default

- Everything the views and MCP clients can read is **redacted** first: your Windows user name, the PC name, profile paths, e-mail, IP and MAC addresses.
- **Nothing can be changed unless you turn on `procwell.allowActions`** (off by default; user settings only, not a workspace). Even then every change asks you first in a dialog that names exactly what will happen, Windows and security programs are always refused, there is no admin elevation, no shell, and every action and refusal is written to a log you can open with *Procwell: Open MCP Action Log*.
- Unless you installed an official signed release, the program is not signed by a public certificate authority. Check the SHA-256 on the release page against the file.

## Settings

| Setting | Default | What it does |
| --- | --- | --- |
| `procwell.executablePath` | empty | Full path to the program. Empty means: the bundled copy, then the installed one. |
| `procwell.refreshIntervalSeconds` | 5 | How often the views and status bar refresh (3 to 3600; 0 turns refreshing off). |
| `procwell.showStatusBar` | true | Show CPU, memory and battery in the status bar. |
| `procwell.processCount` | 15 | Programs shown in the Processes view. |
| `procwell.processSort` | cpu | cpu, memory or disk. |
| `procwell.allowActions` | false | Allow *End Process* from the view and MCP clients (always with a confirmation). |
| `procwell.mcp.enabled` | true | Register Procwell as an MCP server in VS Code. |

## Known limits

- Windows only. GPU details need an NVIDIA driver. A PC without a battery shows *No battery*.
- Per-program GPU use is not available from Windows without elevation, so it is not shown.

## Privacy

No telemetry, no network access from the extension. Process data is requested from the local program over standard input and output and kept in memory.

[Source and issues](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager) · [MCP guide](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/blob/main/docs/MCP.md) · MIT licence