# Procwell [![Beta](https://img.shields.io/badge/status-beta-orange)](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager)

**Know exactly what's running on your PC, and fix it safely.**

Tell lookalike processes apart, see what's eating your disk, and undo any cleanup.

*Formerly **Process Manager**, **Local AI PC Manager** and, before that, **Windows Toolbox**.*

Procwell is a single-file Windows desktop app (Rust, egui) for **this PC only**. There is no server, no installed service, no driver and no telemetry. Everything is read-only until you click an action and confirm it.

- Tells same-name processes apart by path and signature.
- Keeps cleanup safe and reversible, with a preview and Put back.
- One app for processes, disk usage, startup items, services, scheduled tasks, battery, network and a security score.
- Offers read-only MCP tools for Claude Desktop and VS Code.

**New to Procwell? Read the [Procwell Help Guide](docs/HELP.md)**: download, first run, a tour of every page, common tasks, safety and privacy, troubleshooting.

> [!WARNING]
> **This is beta software in active development.** Features may change. Some Windows-only features have been compiled and unit-tested
> but have **not yet been exercised on a real Windows PC** (see [Testing](#testing)). Expect bugs. Please
> [report issues on GitHub](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/issues/new/choose), or use **Feedback & issues**
> in the app (see [Feedback](#feedback-and-issues)). Do not rely on this app for critical systems. [Back up](#disclaimer) your data before
> uninstalling programs or cleaning files.

<p align="center">
  <img src="docs/images/hero.png" alt="Procwell dashboard on a Windows PC" width="1000"><br>
  <sub>Demo build with simulated data. The names, files and numbers in all screenshots are made up.</sub>
</p>

## Download

Procwell 0.11.0 and later name the files `procwell-<version>-win32-x64.exe`, `.vsix` and `.mcpb`. The links below are the latest **published** GitHub release (**v0.16.1**, a **Preview** pre-release). The source on `main` may already be a newer development version; check `Cargo.toml` for that.

| Get | Download | Size |
| --- | --- | --- |
| **Procwell for Windows 10/11 (64-bit)**, no installer or administrator rights needed | [procwell-0.16.1-win32-x64.exe](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases/download/v0.16.1/procwell-0.16.1-win32-x64.exe) | 28.0 MB |
| **VS Code extension** (Windows x64, includes the app) | [procwell-0.16.1-win32-x64.vsix](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases/download/v0.16.1/procwell-0.16.1-win32-x64.vsix) | 13.3 MB |
| **MCP package for Claude Desktop** (read-only) | [procwell-0.16.1.mcpb](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases/download/v0.16.1/procwell-0.16.1.mcpb) | 11.8 MB |

All files, including the checksums, are on the [v0.16.1 release page](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases/tag/v0.16.1). To run the app, download the exe and double-click it.

**Check the download.** In PowerShell, in the folder with the exe:

```powershell
Get-FileHash .\procwell-0.16.1-win32-x64.exe -Algorithm SHA256
```

The result should be `2c9c7595f0ed71eec4310d8e5a0f41b9eca6b907d927ec544d868dcec930af57`. Do not run a file whose hash is different.

**SmartScreen.** The exe is signed with a self-signed certificate, so Windows SmartScreen may say "Windows protected your PC". After the hash matches, click **More info**, then **Run anyway**.

## What it does

| Area | Pages |
| --- | --- |
| **Monitor** | Dashboard. Processes (priority, end, tree, details, signatures, find DLL, suspend/resume, end tree, live per-process charts). **Network** (TCP/UDP endpoints per process). System Monitor (live charts and per-core heatmap), **Visualize** (process bubble map and CPU core heatmap), **Memory** (breakdown and treemap), **Battery** (charge, health, wear, cycles, rate, time left, 24 h / 7 day chart) |
| **Manage this PC** | Inventory, Software, **Duplicate apps** (safe removal), Patches, Services, Event Logs, Scheduled Tasks, **Startup entries** (read-only, with signatures), **Disk usage** (folder sizes as a treemap), **Find file or window** (who has a file open, which program owns a window) |
| **Security** | Read-only security score (Defender, firewall, updates, start-up items), **Trust check** (unsigned or invalid signatures, optional VirusTotal hash lookup), Reports you can keep or print |
| **Automate** | **Agents** (scheduled checks with a model's summary, actions wait for your approval), **Chat with your PC**, **Know my PC** (private index of folders you choose), **Models**, **How models work**, **Self-healing** |
| **Tools** | Launch (browsers and Microsoft Office with safe mode and recent files), Guide |

### Optional: Chat, models and agents

Chat, **Explain this**, scheduled agents and **Know my PC** knowledge search are optional. They use a model you choose: Ollama on this PC (preferred), GitHub Copilot, or an OpenAI-compatible service. Usernames, paths and secrets are removed before anything is sent. Cloud providers receive that cleaned-up text. Everything else works with no model.

## Screenshots

All of these are from the Linux design preview (`TOOLBOX_DEMO=1`) of v0.9.8. They are not captures from a real PC.

<table>
<tr>
<td width="50%"><img src="docs/images/dashboard.png" alt="Dashboard with CPU, memory, disk, network and GPU gauges and a security score"><br><sub>Dashboard: live gauges, security score and usage averages</sub></td>
<td width="50%"><img src="docs/images/software.png" alt="Software list with an Uninstall button"><br><sub>Software: installed programs, with Uninstall behind a confirm dialog</sub></td>
</tr>
<tr>
<td><img src="docs/images/software-uninstall.png" alt="Uninstall program confirmation dialog showing the exact command"><br><sub>Uninstall confirmation: the exact command is shown before anything starts</sub></td>
<td><img src="docs/images/duplicate-apps.png" alt="Duplicate apps list grouped by family"><br><sub>Duplicate apps: group leftover or overlapping installs</sub></td>
</tr>
<tr>
<td><img src="docs/images/duplicate-apps-review.png" alt="Duplicate apps review window listing exact commands"><br><sub>Duplicate apps review: every command is listed before you confirm</sub></td>
<td><img src="docs/images/agent-chat-start.png" alt="Chat with your PC starter cards"><br><sub>Chat with your PC: starter cards and a readiness check when a model is missing</sub></td>
</tr>
<tr>
<td><img src="docs/images/know-my-pc.png" alt="Know my PC folder picker and index"><br><sub>Know my PC: folders you choose, indexed privately on this PC</sub></td>
<td><img src="docs/images/self-healing.png" alt="Self-healing status, timeline and per-check modes"><br><sub>Self-healing: what it watches, what it fixed, and what needs your OK</sub></td>
</tr>
<tr>
<td><img src="docs/images/battery.png" alt="Battery page: 62% on battery, health 71%, 663 cycles, a 24 hour charge chart and plain-language notes"><br><sub>Battery: charge, health and wear, cycles, watts, time left, a 24 h / 7 day chart and plain-language notes</sub></td>
<td><img src="docs/images/dashboard-battery-tile.png" alt="Dashboard with a slim battery tile under the gauges"><br><sub>Dashboard: a battery tile appears only on a PC that has a battery</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/processes.png" alt="Processes page"><br><sub>Processes</sub></td>
<td><img src="docs/screenshots/security.png" alt="Security checks"><br><sub>Security checks (read-only)</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/agent-run.png" alt="Agents page with an approval queue"><br><sub>Agents: proposals wait for your approval</sub></td>
<td><img src="docs/screenshots/chat-suggested-fixes.png" alt="Chat with suggested fixes that wait in the approval queue"><br><sub>Chat: suggested fixes go to the approval queue, never straight to your PC</sub></td>
</tr>
<tr>
<td><img src="docs/images/chat-cloud-guard.png" alt="Chat warning that files would leave the PC for a cloud model"><br><sub>Chat: a warning before any file passage goes to a cloud model</sub></td>
<td><img src="docs/screenshots/know-chat.png" alt="Answer from your own files with sources"><br><sub>Know my PC: answers cite the file they came from</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/ai-settings.png" alt="Models page"><br><sub>Models: Ollama on this PC or a labelled cloud provider</sub></td>
<td><img src="docs/images/feedback-rating.png" alt="Feedback and issues page with a Feedback report and a 4 of 5 rating"><br><sub>Feedback &amp; issues: type, title, rating, and a preview of exactly what will be sent</sub></td>
</tr>
</table>

## Why Rust

This is a long-running system tool: it samples the PC every couple of seconds, talks to Windows APIs, and may stream a local
model reply on the same process. Rust was chosen for that job, not as a slogan.

- **Memory safety without a garbage collector.** The UI thread stays short; background work (sampler, self-healing, chat streaming) runs on ordinary threads. The type system prevents data races between them. There is no GC pause
  in the middle of a sample or a streamed token.
- **One native exe, no runtime to install.** A release build is a single `procwell.exe`. For a recent size, check the
  published release asset (the signed **v0.16.1** exe was about **28.0 MB** on the release page; an older **v0.9.9**
  measurement was **21.4 MB**). There is no .NET, Python or Node runtime, no bundled Chromium, and no installer. Settings
  live under `%AppData%\Windows Toolbox`.
- **Direct Windows APIs.** Win32, WMI, services, event logs and Credential Manager are called through the typed `windows`
  crate (unsafe is limited to those documented FFI calls). GPU figures come from **`nvidia-smi`**, not from NVML.
- **A type-checked allow-list.** Chat and agents cannot hand the app a shell string. They can only propose a small, fixed set
  of actions (today: lower a process priority, or restart a non-protected service). Those values are parsed into a Rust enum,
  queued, and re-checked against the live PC after you approve them.
- **Supply-chain and linting that match a system tool.** CI runs `cargo fmt`, `clippy` (warnings are errors), the test suite,
  a PE hardening check (`DYNAMICBASE`, `HIGHENTROPYVA`, `NXCOMPAT`, `DEPENDENTLOADFLAG`), `cargo audit` and `cargo deny`.
  Maintainers also run gitleaks before a push; that scan is not part of CI.

Startup time and typical RAM were not measured in a controlled run for this write-up, so they are not quoted here.

| | This app (Rust) | C# / .NET | Electron | Python |
| --- | --- | --- | --- | --- |
| What you install | One native exe, no extra runtime | A .NET runtime, or a larger self-contained publish | Chromium + Node, usually an installer | An interpreter and packages |
| Talking to Windows | Typed FFI via the `windows` crate | Excellent (WinRT, P/Invoke) | Native add-ons | ctypes / pywin32 |
| Concurrency | Threads with compile-time data-race checks | Tasks and threads, GC | Mostly one UI thread plus workers | Threads share a GIL; processes are common |
| Memory | No GC; safety is checked at compile time | Memory-safe with GC | Memory-safe JS, plus a large Chromium surface | Memory-safe with GC; packaging varies |
| Fit for this app | Matches a long-running, local, no-installer tool | A fine Windows choice; the runtime or publish size is the trade-off | Heavier than this project needs | Convenient for scripts; awkward as a single-file desktop tool |

## How it works

These diagrams match the current code. The `.mmd` sources are in [docs/diagrams](docs/diagrams). A longer write-up is in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

**Architecture**

```mermaid
flowchart TB
  subgraph window [Window thread]
    UI["egui App::update<br/>sidebar and the current page"]
  end
  subgraph threads [Background threads]
    S["Sampler ~2s<br/>CPU, RAM, processes, disks, network"]
    J["Page jobs<br/>security, inventory, software, events…"]
    G["GPU sampler<br/>nvidia-smi, only while needed"]
    H["Self-healing ~5 min<br/>while the app is open"]
    A["Agent scheduler"]
  end
  W["Watchdog process<br/>same exe, --watchdog"]
  O["Ollama on localhost<br/>optional, never required to start"]
  UI --- S
  UI --- J
  UI --- G
  UI --- H
  UI --- A
  UI -. optional chat and embed .-> O
  W --- UI
```

**Chat with your PC**

```mermaid
flowchart TD
  Start([Open Chat with your PC]) --> Ready{Is a model ready?}
  Ready -->|No| Fix["One button for the missing step:<br/>Start Ollama, Download llama3.2:3b, or Get Ollama"]
  Fix --> Ready
  Ready -->|Yes| Ask["Starter card or a typed question"]
  Ask --> Collect["Collect read-only data from this PC<br/>allow-listed tools only"]
  Collect --> Files{"Use my files?"}
  Files -->|PC question, switch still automatic| Skip["Skip the file index so Suggest fixes stays available"]
  Files -->|On, and not a PC question| Local{"Cloud model?"}
  Local -->|Yes, not yet allowed this session| Guard["Stop: use a local model, turn files off,<br/>or allow passages to leave this PC for this session"]
  Guard --> Ask
  Local -->|No, or allowed| Search["Search the Know my PC index and attach sources"]
  Skip --> Send
  Search --> Send["Send the prompt"]
  Send --> Stream["Ollama streams words; Stop keeps what was written.<br/>Cloud answers arrive all at once"]
  Stream --> Answer["Answer with Copy, Ask again, sources if any"]
  Answer --> Fixes{"Suggest fixes?"}
  Fixes -->|Answer came from your files| NoFix["No actions: file text is untrusted"]
  Fixes -->|PC data only| Propose["Model may propose only allow-listed actions"]
  Propose --> Queue["Items wait in the approval queue<br/>and are re-checked against the live PC"]
```

**Self-healing**

```mermaid
flowchart TD
  Open([App is open]) --> Tick["Every 5 minutes, collect a real observation"]
  Tick --> Step["Engine.step: decide what to do"]
  Step --> Mode{Check mode}
  Mode -->|Off| Skip[Ignore]
  Mode -->|Notify only| Note["Tell you: GPU temperature, app crash"]
  Mode -->|Ask me| Ask["Show Needs your OK: services, temp cleanup, index restore"]
  Mode -->|Fix automatically| Auto["Start Ollama, lower a process priority,<br/>restore a damaged settings file"]
  Auto --> Gate{Cooldown and try limit}
  Gate -->|Allowed| Run["Run the allow-listed fix as you, never elevated"]
  Gate -->|Exhausted| GiveUp["Stop looping and ask you"]
  Run --> Log["Timeline and self-healing.log"]
  Ask --> You[You approve or dismiss]
  You --> Run
  Crash[App exits unexpectedly] --> WD["Watchdog process"]
  WD -->|Once| Relaunch[Relaunch]
  WD -->|Twice in 5 minutes| Safe["Safe mode: software renderer,<br/>automatic fixes become Ask me"]
  WD -->|Crash in safe mode, or 3 in 30 minutes| Stop[Give up]
```

```mermaid
flowchart TD
  Src["Chat Suggest fixes, or a scheduled agent"] --> Model["The model returns a proposal"]
  Model --> Parse["Parse into a typed action, not a shell string"]
  Parse --> Allow{"Is it on the allow-list?<br/>Lower a process priority, or restart a non-protected service"}
  Allow -->|No| Drop["Discard. The model cannot invent new actions."]
  Allow -->|Yes| Live["Ground it against the live PC"]
  Live --> Queue["Put it in the approval queue. Nothing runs yet."]
  Queue --> You["You review and approve, or dismiss"]
  You -->|Approve| Recheck["Re-check the target just before running"]
  Recheck --> Exec["Start the program by an absolute path and an argument list.<br/>No cmd, no PowerShell string, no elevation."]
  Files["Answers written from your files"] --> Block["Never reach this path: file text is untrusted"]
```

## MCP and assistants

Procwell is also an **MCP server** (`procwell.exe --mcp`), so an assistant or MCP client can look at your PC with real, redacted data: *why is it slow, how is the battery, what starts with Windows, what is running right now*. It is **read-only by default**. It has 24 read tools, including `snapshot_processes` (v0.11.0), which returns every running process as JSON or a Markdown report, and, new in v0.12.0, `process_modules`, `find_dll`, `process_signatures`, `network_endpoints` and `startup_entries`, plus, new in v0.14.0, `memory_breakdown`, `disk_usage`, `who_uses_file` and `trust_check`. See [docs/MCP.md](docs/MCP.md) for the full list.

In the steps below, replace `C:\Tools\procwell.exe` with the place where you saved the program (use the full path; in JSON files double every backslash). New to Procwell? Start with the [Help Guide](docs/HELP.md).

### Claude Desktop

- **Easiest:** download `procwell-<version>.mcpb` from the latest [Releases](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) page (currently `procwell-0.16.1.mcpb`) and **double-click it**. Claude Desktop shows an install box; press **Install**. (This package is read-only and has the program inside.)
- **Or by hand:** in Claude Desktop open *Settings → Developer → Edit Config* (the file is `%APPDATA%\Claude\claude_desktop_config.json`) and add:

```json
{
  "mcpServers": {
    "procwell": {
      "command": "C:\\Tools\\procwell.exe",
      "args": ["--mcp"]
    }
  }
}
```

Restart Claude Desktop. The Procwell tools then appear in the tools list.

### Claude Code

```
claude mcp add procwell -- C:\Tools\procwell.exe --mcp
```

Add `--scope user` after `procwell` to make it available in every project, and check it with `claude mcp list`.

### GitHub Copilot in VS Code

- **The extension (recommended):** install **Procwell** (`krishna-venkataraman.procwell`) from the VS Code Marketplace, or from the `procwell-<version>-win32-x64.vsix` file on [Releases](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) (currently `procwell-0.16.1-win32-x64.vsix`) with `code --install-extension procwell-0.16.1-win32-x64.vsix`. It carries the program and registers the MCP server for you. In Copilot Chat switch to **Agent** mode and open the tools button to see Procwell's tools. It also adds the command **Procwell: Export Snapshot**.
- **By hand, without the extension:** create `.vscode/mcp.json` in a workspace (or run *MCP: Open User Configuration*) with:

```json
{
  "servers": {
    "procwell": {
      "type": "stdio",
      "command": "C:\\Tools\\procwell.exe",
      "args": ["--mcp"]
    }
  }
}
```

- **From the MCP registry (once listed):** the server will be `io.github.KrishnaDistributedcomputing/procwell`. When it is listed you can find it in the VS Code Extensions view by searching `@mcp procwell`, or with the command *MCP: Browse Servers*. It is not listed yet.

### Actions are optional and off by default

By default an assistant can only **read**. If you also want it to be able to *ask* to end a program, suspend or resume one, end a process tree or open a Windows Settings page, add `"--allow-actions"` to `args` (for the extension: the setting `procwell.allowActions`). Every action still shows exactly what it will do and waits for your confirmation, Windows and security programs are always refused, and everything is logged. Leave it off unless you need it.

### What to ask

*"Why is my PC slow?"*, *"How healthy is my battery?"*, *"What starts with Windows?"*, or *"Take a process snapshot and tell me what looks unusual."*

The **VS Code extension** (`vscode-extension/`, in this repository): activity-bar views for processes, system, battery and health findings, a status bar, an *Export Snapshot* command, and the MCP server registered for you.

## Headless process snapshots (v0.11.0)

`procwell.exe --snapshot` captures **every running process** as a JSON file and a Markdown report and exits, with no window. It is made for scripts and agents that monitor a PC without a person at the screen.

```
procwell.exe --snapshot [--format json|md|both] [--out <folder>] [--stdout]
```

- Default: both files, in `%LocalAppData%\Windows Toolbox\snapshots\` (the data folders keep their original name), named like `snapshot-20261214T184005Z.json`. It prints the paths it wrote and exits 0. `--stdout` prints the JSON instead.
- Each process has its PID, parent PID, name, program path, CPU %, memory, start time and status, plus simple flags (`high_cpu`, `high_memory`, `running_from_temp`). The report adds a summary, the top CPU and memory users, a flagged list and the full table. The JSON format is described in [docs/snapshot.schema.json](docs/snapshot.schema.json).
- **Redacted the same way as the MCP server** (user name, PC name, profile paths, e-mail, IP and MAC addresses). **Command lines are never collected.** Since v0.12.0 (schema version 2) each process also has its digital signature, and the snapshot lists network endpoints and startup entries. Details and limits: [docs/MCP.md](docs/MCP.md#process-snapshots-headless-use).
- In the app: **Processes → Export snapshot**. Over MCP: the `snapshot_processes` tool and the resource `procwell://snapshot/latest`.

**Every 15 minutes with Task Scheduler** (adjust the paths):

```
schtasks /Create /TN "Procwell snapshot" /SC MINUTE /MO 15 /TR "\"C:\Tools\procwell.exe\" --snapshot --format both --out D:\Snapshots"
```

**An example prompt for an agent that reads the files:**

> Read the newest file in D:\Snapshots (JSON; the schema is docs/snapshot.schema.json). Tell me if anything looks wrong: processes flagged high_cpu or high_memory, anything running_from_temp, one program appearing many times, or memory use above 85%. Compare with the previous snapshot if there is one. Answer in five lines or fewer, say what to look at first, and do not end any process.

## Privacy and safety in short

- **Local first.** Ollama on `localhost` is the default. Cloud providers are labelled, and the app asks before sending passages of
  your files to one. API keys live in Windows Credential Manager, not in files.
- **Nothing happens behind your back.** Actions (end a process, change a service, remove a duplicate program, suspend a process) show the
  exact command, need your confirmation and are re-checked just before they run. The app deletes no files itself except temp cleanup
  you have allowed (see [Risks](#risks)).
- **Untrusted text stays text.** File contents, process names and model replies are never run as commands. Models can only *propose*
  a small fixed set of actions into an approval queue.
- **Hardened and audited.** Memory-safe Rust, unsafe code limited to documented Win32 calls, `cargo audit` and `cargo deny` clean,
  ASLR/DEP/System32-only DLL loading. See [SECURITY.md](SECURITY.md) and [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) for the
  threat model and an honest list of remaining risks.

## What is using your PC

The Dashboard turns the 7-day usage history into one plain sentence and lists the three programs that use the most CPU and memory right now, with every copy
of a program added together. **Review** opens the Processes page with it selected (ending or lowering a process still asks there); **Explain** asks the AI
chat. Nothing is changed from the card. The screenshot replays a real week-long history file with preview process names.

<img src="docs/images/whats-using-your-pc.png" alt="Dashboard card: CPU was at 90% or more for 19% of the 12 hours on record, busiest around 4 PM, with the top CPU and memory users and Review and Explain buttons" width="720">

The app also keeps itself light: live numbers refresh every 2 seconds only while a page with live numbers is in front and the window is in focus, and every
10 seconds otherwise. On the author's PC an idle open window went from 17-22% of one core (v0.9.6) to 2-4% (v0.9.7). Self-healing ignores services that Windows
starts on demand or after a delay.

## Feedback and issues

This is beta software, so reports are welcome. The app has a **Feedback & issues** page (sidebar, *Help*). A **Report a problem** link sits at the
foot of the sidebar. A **Report this problem** link on error boxes, the Chat problem box, the safe-mode notice and the crash item in
Self-healing (these open the form with the message filled in).

- **Type:** Bug, Idea, Question or Feedback. A title and a description; bugs also take *steps to reproduce*; feedback takes an optional 1-5 rating.
- **Include system details** (off by default, and you can edit the text first): app version, Windows version and build, CPU, RAM, GPU name, VRAM
  and driver, the page you were on, the model provider and model name, and the newest 10 self-healing log lines.
- **Redacted before you see it.** Your Windows user name, PC name, profile paths, e-mail, IPv4 and MAC addresses are replaced (`<user>`, `<pc>`, ...)
  by the same redactor used before anything goes to a cloud model. It is pattern based, so read the preview: reports on GitHub are public.
- **Send (opens GitHub)** opens your browser at this repository's new-issue page with the title, label and text filled in. You press *Submit* there
  (a free GitHub account is needed). If the report is too long for a link (limit 1900 characters), the full text is copied and you paste it.
  **Copy to clipboard** and **Save to file** (`%LocalAppData%\Windows Toolbox\feedback\`) are the other ways out. Your draft is kept on this PC as you type.
- **No network call from the app, no token, no telemetry.** The app never talks to GitHub; your browser does.
- Prefer to write it on GitHub? [Open an issue](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/issues/new/choose): there are
  forms for a [bug report](.github/ISSUE_TEMPLATE/bug_report.yml), an [idea](.github/ISSUE_TEMPLATE/feature_request.yml), a
  [question](.github/ISSUE_TEMPLATE/question.yml) and [feedback](.github/ISSUE_TEMPLATE/feedback.yml), with the same fields and labels
  (`bug`, `enhancement`, `question`, `feedback`). Security problems: follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

<p align="center">
  <img src="docs/images/feedback.png" alt="Feedback and issues page: a bug report with system details and a redacted preview" width="640"><br>
  <sub>A bug report with system details. The preview shows the Windows user name as &lt;user&gt; and the PC name as &lt;pc&gt;. Demo data.</sub>
</p>

```mermaid
flowchart TD
  Entry["Feedback and issues page,<br/>Report a problem link, or Report this problem on an error box"] --> Form["Form: type, title, description,<br/>steps for bugs, rating for feedback"]
  Form --> Det{"Include system details?<br/>off by default"}
  Det -->|Yes| Build["Build from data the app already has:<br/>version, Windows, CPU, RAM, GPU, page, model provider and model,<br/>last 10 self-healing lines. You can edit it."]
  Det -->|No| Red
  Build --> Red["Redactor replaces user name, PC name,<br/>profile paths, e-mail, IPv4 and MAC"]
  Red --> Prev["Preview shows the exact text"]
  Prev --> Out{"You choose"}
  Out -->|Send| Link{"Fits in a 1900-character link?"}
  Link -->|Yes| Browser["Browser opens github.com/.../issues/new<br/>with title, label and body.<br/>You press Submit there."]
  Link -->|No| Clip["Full text copied to the clipboard,<br/>link carries the start. You paste it."]
  Out -->|Copy| Copy[Clipboard]
  Out -->|Save| File["feedback folder under LocalAppData"]
  Form -. autosave .-> Draft["feedback-draft.json on this PC"]
```

## Disclaimer

This software is **beta** and is provided **"AS IS", without warranty of any kind**, express or implied, including the warranties
of merchantability, fitness for a particular purpose and non-infringement. In no event shall the authors or copyright holders be
liable for any claim, damages or other liability arising from use of the software. That is the same terms as the [MIT licence](LICENSE).

It is **not affiliated with, endorsed by, or associated with** Microsoft, NVIDIA, Ollama, or GitHub. Those names appear only
because the app can talk to Windows, read NVIDIA GPU status with `nvidia-smi`, use a local Ollama server, or call an
OpenAI-compatible / GitHub Copilot endpoint you choose.

**Use it at your own risk.** In particular:

- Release builds are signed with a **self-signed** certificate. Windows SmartScreen will warn, and the signature only proves the
  file has not changed since it was signed if you trust that certificate. See [why SmartScreen warns](docs/BUILD_AND_DEPLOY.md#9-smartscreen).
- **Model answers can be wrong.** Read them. Review every proposed action before you approve it. A local or cloud model can
  hallucinate, omit context, or sound confident while being mistaken.
- **Back up your data** before uninstalling programs, removing duplicate apps, or allowing temp cleanup. Some of those steps
  cannot be undone.

- **Feedback reports are public** once you submit them on GitHub. The app redacts your user name, PC name, profile paths, e-mail, IP and MAC addresses, but the match is pattern based: read the preview before you submit.

Do not rely on this app for critical systems while it is in beta.

## Risks

An honest list of things that can go wrong, and what the app already does about them. The longer review is
[docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md).

| Risk | What can happen | Mitigation |
| --- | --- | --- |
| Uninstalling apps or changing services | A program is removed, or a service starts, stops or restarts, and something you needed breaks. | The exact command is shown first. You confirm it. The target is re-checked just before it runs. The app starts an existing uninstaller or `msiexec` by path and argument list (never `cmd` or a PowerShell string) and does not elevate itself. Protected / system components are not offered for duplicate-app removal. |
| Temp cleanup deletes files | Files in your user temp folder are removed and cannot be undeleted by this app. | Only files whose created **and** modified times are older than **7 days** are considered. The folder is the user's `AppData\Local\Temp` from the Windows known-folder API (not a writable `TEMP` variable). Symlinks and junctions are not followed. A **preview** is shown. The default mode is **Ask me**. Depth, file count and size are capped. |
| Large model downloads and disk use | `llama3.2:3b` is about 2 GB; other models and a Know my PC index can use more. A full disk can freeze the PC. | Downloads are opt-in (one-click pull or your own `ollama pull`). The size is shown before a llama3.2:3b download. The index lives under `%LocalAppData%\Windows Toolbox\index`. Self-healing can warn about free space on the system drive. |
| Recycle Bin moves (Disk usage, preview) | A folder or file is moved out of place, or a wrong row is selected. | Confirmation shows the **exact path**. Summary rows ("N files", "Other") cannot be recycled. Links and junctions are refused. Recycling uses Windows APIs that **refuse** when a Recycle Bin is not available instead of permanently deleting. Open in Explorer is always available. |
| Cloud providers send data off this PC | If you choose GitHub Copilot or an OpenAI-compatible endpoint, prompts and (if allowed) file passages leave the PC. | Ollama on localhost is the default for a fresh install. Cloud options are labelled. If **Use my files** is on and the model is not local, the app stops and asks before any passage leaves this PC (a per-session allow). API keys go in Credential Manager, not in files. |
| Local LLM hallucinations | A local model can still invent facts, miss a problem, or suggest a poor fix. | Suggestions are labelled as such. They cannot change anything without your approval. Only allow-listed actions can be proposed. Answers that came from your files never propose actions. You are expected to read the answer before acting. |
| Self-healing automatic fixes | A check set to **Fix automatically** runs without asking that time (start Ollama, lower a process priority, restore a damaged settings file). | The fix set is a short allow-list, run as you, never elevated. Cooldowns and a try limit stop loops. Services, disk cleanup and index restore default to **Ask me**. GPU temperature, battery and crash only notify. After repeated crashes the watchdog switches automatic fixes to Ask me (safe mode). You can set every check to Off or Ask me. |
| Self-signed certificate trust | Anyone could sign a different binary with a different self-signed cert. SmartScreen will warn. Installing the test certificate as trusted is a security decision. | The published hashes and the signature let you check that *this* file matches *this* release, if you trust the project's certificate. Prefer your own certificate for a binary you build. Do not run a build whose hash does not match the release notes. |
| Feedback reports reveal personal data | A bug report can include system details and whatever you type, and a GitHub issue is public. | Details are off by default and editable. A tested redactor replaces your user name, PC name, profile paths, e-mail, IPv4 and MAC addresses in everything shown. The app sends nothing: you review the preview and press Submit on GitHub yourself. Pattern matching can miss a name in an unusual form, so read it first. |
| Features not yet verified on real hardware | A path that only has unit tests may fail, do nothing, or surprise you the first time it runs on a real PC. | Those features are listed under [Testing](#testing). They are compiled and tested for logic; treat the first run on your PC as a test, not a guarantee. |

## Testing

**Automated tests.** Run `cargo test --locked` locally, or open the latest [CI run on `main`](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/actions/workflows/ci.yml) for current pass counts (do not trust an undated number in this README). The same suite is expected with `TOOLBOX_DEMO=1 cargo test --locked` on Linux. The suite covers, among other areas:

- Self-healing (decision engine, cooldowns, operations) and the watchdog
- Duplicate-app grouping and the uninstall / review planner
- Know my PC ingest, index format and search
- Process inspection (tree order, startup command parsing, endpoint filters)
- Chat and LLM: streamed-answer parsing, Stop, readiness, plain errors, the "Use my files" rule, starter questions
- Agents (tool allow-list, runner, scheduling logic)
- Safety: typed actions, approval, untrusted file text
- Usage history, reports, `nvidia-smi` parsing, command helpers
- Parser fuzz tests (event log / task / related text)
- Office launcher and winget helpers (logic only)
- Update pacing (live numbers only while a live page is in front and the window is in focus, 12 fps spinners), the usage-history trend sentences and the grouped top users, the services check (on-demand and delayed services are ignored)
- Feedback & issues: report text, redaction of user name, PC name, profile paths, e-mail, IP and MAC (in the body, the title and the link), link encoding and the length limit, the draft and saved-report files. It also checks that `.github/ISSUE_TEMPLATE` carries the same labels and title prefixes as the app

**Demo mode.** On Linux, `TOOLBOX_DEMO=1` is a design preview with simulated data and a mock model. CI also runs the test suite
with that flag. `TOOLBOX_DEMO` is ignored by the Windows build at run time.

**CI** ([.github/workflows/ci.yml](.github/workflows/ci.yml)) runs three jobs:

- **Windows:** `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, a
  release build, and `tools/check_pe.py` (PE hardening flags).
- **Linux:** the same fmt, clippy and test steps, plus `TOOLBOX_DEMO=1 cargo test --locked`.
- **Supply chain:** `cargo audit` and `cargo deny check`.

gitleaks is **not** a CI job. Maintainers run it from [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) before a push.

**How to run the tests**

```bash
cargo test --locked
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
# Linux only, also run by CI:
TOOLBOX_DEMO=1 cargo test --locked
```

On Windows, `cargo test --locked` after `cargo build --release --locked` is the native equivalent. See [How to build](#how-to-build).

**Manual checklist on a real Windows 10/11 PC** (not a substitute for a full test plan):

1. Start `procwell.exe` (and, for a downloaded build, note the SmartScreen warning and verify the SHA-256).
2. Dashboard: gauges are in the same ballpark as Task Manager; usage cards start collecting.
3. Processes: change priority on a process you own; end a disposable test process.
4. Software: open Uninstall on a program you can afford to remove, read the exact command, cancel unless you mean it.
5. Duplicate apps: review the command list; take a backup before removing anything.
6. Services: list services; if you start one, pick a non-protected service you understand, or cancel.
7. Chat: Start Ollama if needed, download or select a model, ask a question, confirm tokens stream, press Stop.
8. Know my PC: pick a small test folder, wait for the index, ask a question that should cite a file.
9. Models: with a cloud model selected and Use my files on, confirm the app asks before any passage would leave the PC.
10. Processes: switch to Tree, check signatures, open Network and Autoruns; confirm Suspend and End process tree ask first.
11. Self-healing: leave it on Ask me for destructive checks; confirm a preview for temp cleanup; do not turn on Fix automatically for services or disk until you have watched a cycle.
12. After an intentional crash test, confirm the watchdog relaunches once and does not loop.

**Not yet verified on real hardware.** Earlier releases of this app have run on the author's Windows 11 PC. The following were
compiled and covered by unit tests, but have **not yet been fully exercised on a real Windows PC**:

- Duplicate-app removal
- Battery monitor: the Dashboard tile and the history were seen with real values on one Surface Laptop Studio (plugged in). The Battery page on that PC, rates and time left while discharging, battery saver on, and power modes other than Balanced have not been observed yet
- Update pacing with the window in focus (the idle, unfocused case was measured: 2-4% of one core), the trigger and delayed service checks on other Windows versions
- Microsoft Office launcher
- Folder picker (Know my PC)
- In-app winget install
- Self-healing fixes and the watchdog relaunch
- Starting a Windows service from the app
- Temp cleanup against a real `%TEMP%`
- Real Ollama streaming and Stop, Start Ollama, and in-app model pull, including Windows connection-error wording
- Browser icon extraction from installed executables
- Agents on a real Windows schedule
- Feedback & issues on Windows: opening the browser, the clipboard, the draft and `feedback` folder locations, and how GitHub treats the prefilled link in a repository with issue templates (blank issues are enabled for this)
- Media Foundation camera capture for **Silent speak (Preview)** on Chat with your PC (camera frames only; it does not recognise speech; no visual-speech model is bundled)
- Disk usage **Move to Recycle Bin (Preview)** and process **command line** display on real Windows (see `docs/WINDOWS_SMOKE.md`)

Treat those as untested on hardware until you, or a later release note, say otherwise.

## How to build

**To run the app:** Windows 10 or 11, 64-bit. A GPU is **not** required. [Ollama](https://ollama.com) is optional (needed only for
Chat, agents and Know my PC). No installer and no administrator rights: one file, `procwell.exe`. Settings stay in
`%AppData%\Windows Toolbox`. The full compile guide, with checks and signing using **your own** certificate, is in
[docs/BUILDING.md](docs/BUILDING.md).

### On Windows (native)

Install [Rust](https://rustup.rs) (accept the default `stable-x86_64-pc-windows-msvc`), or `winget install Rustlang.Rustup`, plus
the Visual Studio *Desktop development with C++* workload (`winget install Microsoft.VisualStudio.2022.BuildTools`, then tick that
workload in the installer) and Git.

```powershell
git clone https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git
cd local-ai-pc-manager
cargo build --release --locked
cargo test --locked
.\target\release\procwell.exe
```

The exe is `target\release\procwell.exe`. `--locked` uses the versions in `Cargo.lock`, which is what CI builds.

### Cross-compile from Linux or macOS

This is how releases are built. You need Rust, `clang`, `lld` and `llvm`, then:

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
# Debian/Ubuntu: sudo apt install clang lld llvm
# macOS:         brew install llvm lld

cargo xwin build --release --locked --target x86_64-pc-windows-msvc
# -> target/x86_64-pc-windows-msvc/release/procwell.exe
```

The first `cargo xwin` run downloads the Microsoft CRT and Windows SDK (you accept Microsoft's licence). Copy the exe to a
Windows PC to run it. Hardening flags come from `.cargo/config.toml`; no extra environment variables are required.

### Tests, Linux preview, optional signing

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
# Linux only, also run by CI:
TOOLBOX_DEMO=1 cargo test --locked
```

On Linux, `cargo build --release` (no Windows target) plus `TOOLBOX_DEMO=1` opens a **design preview** with simulated data and a
mock model. `TOOLBOX_DEMO` is ignored by the Windows build at run time.

Signing is optional. If you want a signature, use **your own** certificate and keep the private key out of the repository
([docs/BUILDING.md](docs/BUILDING.md#optional-sign-with-your-own-certificate)).

**Or download a release**: see [Download](#download) at the top. Take the exe from the release page, verify the checksum and signature
([how to verify](docs/BUILD_AND_DEPLOY.md#74-verifying-a-download-for-users)). Releases are signed with a self-signed certificate, so
Windows SmartScreen will warn ([why](docs/BUILD_AND_DEPLOY.md#9-smartscreen)).

**If the window does not open:** `procwell.exe --diag`, then `--renderer=glow` (old GPUs, VMs, Remote Desktop). Logs are in
`%AppData%\Windows Toolbox\` (`startup.log`, `crash.log`).

**Models on a PC without a GPU:** install Ollama, then `ollama pull llama3.2:3b` (or `qwen2.5:1.5b`) and `ollama pull nomic-embed-text`,
or use the one-click download on the *Models* or *Chat with your PC* page. Answers are slower on a CPU; they appear as they
are written, and you can press Stop.

## Documentation

| | |
| --- | --- |
| [docs/HELP.md](docs/HELP.md) | **Procwell Help Guide**: plain-language help for everyday users (download, first run, every page, common tasks, snapshots, privacy, troubleshooting, uninstall) |
| [docs/snapshot.schema.json](docs/snapshot.schema.json) | JSON Schema of the process snapshot |
| [docs/BUILDING.md](docs/BUILDING.md) | How to compile: native Windows, cross-build with cargo-xwin, tests, running, optional self-signing with your own certificate |
| [docs/BUILD_AND_DEPLOY.md](docs/BUILD_AND_DEPLOY.md) | Longer guide: signing and packaging a release, install, GPU and no-GPU setup, enterprise deployment, troubleshooting |
| [docs/MCP.md](docs/MCP.md) | The MCP server: install in VS Code, Claude Desktop and Cursor, every tool, privacy, the confirmation rules for actions |
| [docs/PUBLISHING-VSCODE.md](docs/PUBLISHING-VSCODE.md) | Packaging and publishing the VS Code extension to the Marketplace (web upload, Trusted Publishing) |
| [docs/FEATURES.md](docs/FEATURES.md) | Look and feel, every page, agent setup, limitations, the Linux preview |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Threads, data flow, Windows APIs, diagrams |
| [docs/diagrams](docs/diagrams) | Mermaid sources for the diagrams in this README |
| [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) | Threat model, findings, fixes and residual risks per version |
| [docs/CODE_REVIEW.md](docs/CODE_REVIEW.md) | Code review notes and performance work |
| [docs/LEARN.md](docs/LEARN.md) | Walkthroughs and exercises on the engineering behind each feature |
| [CHANGELOG.md](CHANGELOG.md) | Version history |
| [SECURITY.md](SECURITY.md) | How to report a vulnerability, supported versions, threat model summary |
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to contribute |
| [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) | Repository settings and release steps for maintainers |

## Honest limits

- This is **beta** software. The Windows-only app is real; some features are still untested on hardware ([Testing](#testing)).
- The Linux build is a design preview with simulated data.
- Know my PC does not read PDFs yet. Secret scrubbing and "suspicious" flags are pattern based.
- Models can be wrong. Suggestions are labelled as such and cannot change anything without your approval.
- The app was called Process Manager (v0.9.9 to v0.10.0), Local AI PC Manager and, before that, Windows Toolbox; the program file was `windows-toolbox.exe` until v0.11.0. The settings and data folders are still named `Windows Toolbox` (under `%AppData%` and `%LocalAppData%`), so settings from earlier versions carry over. Task Scheduler entries for scheduled agents also stay in the `\Windows Toolbox\` folder.

## Licence

[MIT](LICENSE). Bundled fonts and icons keep their own licences ([docs/licenses](docs/licenses)).
