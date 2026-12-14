# Features and pages

A page-by-page description of Procwell (formerly Process Manager, Local AI PC Manager and Windows Toolbox). Build, signing and deployment are in [BUILD_AND_DEPLOY.md](BUILD_AND_DEPLOY.md); version history in [../CHANGELOG.md](../CHANGELOG.md).

## Look and feel

- **Fonts**: Inter (Regular + SemiBold) for text and JetBrains Mono for numbers, PIDs and rates, both bundled
  (SIL Open Font License, see `docs/licenses/` and `LICENSE`) and subsetted. Type scale: page titles 24 px
  semibold, section headers 16 px semibold, body 14 px, captions 12 px muted. Icons come from the
  Phosphor icon font (MIT, `assets/fonts/Phosphor.ttf`; the code points used are in `src/icons.rs`).
- **Crisp on any display**: the app is Per-Monitor-V2 DPI aware (manifest embedded by `build.rs`) and uses
  the native scale factor, so text and icons are rendered at the real pixel size.
- **Palette**: near-black background `#0f1115`, cards `#171a21` with subtle borders and soft shadows,
  blue accent, green / amber / red status colours, 8 px spacing grid, 12 px rounded cards.
- **Gauges** are anti-aliased gradient arcs with round caps, animated; charts use `egui_plot` with soft filled
  areas; bars are slim and rounded and change colour green -> amber -> red; tables have zebra rows, hover
  and selection highlight and right-aligned monospace numbers.
- **Browser tiles** show the browser's own icon (extracted from its .exe at runtime with `PrivateExtractIconsW`);
  if extraction fails a brand-coloured letter badge is used.
- Default window 1280 x 820 (minimum 1000 x 640) with an app icon (`assets/icon.*`).

## Pages

1. **Dashboard** – arc gauges (green / amber / red) with mini sparklines for CPU, Memory, the
   system drive, and Network; top 5 processes by CPU and by memory as bar charts; and a
   security score badge that links to the Security page.
   - Disk gauge = space used on the system drive (its sparkline shows disk I/O).
   - Network gauge = current throughput relative to the busiest moment of the last 60 s.
2. **Launch** (was Browsers; Office added in v0.9.2) – large tiles for Edge, Chrome, Firefox and Brave, plus a Microsoft Office card with tiles for the installed Office programs, safe-mode buttons and recent files. Browsers are detected from the registry
   ("App Paths", HKLM only) and common install folders inside Program Files. An optional address opens in the chosen browser
   (`example.com` becomes `https://example.com`).
3. **Processes** – live table (2 s refresh) sorted by CPU, Memory or Disk I/O with inline usage bars; **Export snapshot** (v0.11.0) saves every process as JSON and Markdown (see [MCP.md](MCP.md#process-snapshots-headless-use)), and **Open folder** shows them;
   the top 3 are highlighted. For the selected process: set priority to Below normal, Idle or
   Normal (`SetPriorityClass`), or **End process** (always confirmed).
   Protected and never touched: System, Registry, smss, csrss, wininit, services, lsass, winlogon,
   fontdrvhost, dwm, and this app. `explorer.exe` needs an extra warning.
4. **System Monitor** – CPU (model, uptime, 60 s graph, per-core bars), memory and pagefile graph,
   each drive's used/free/total plus disk read/write rates, per-interface and total network
   rates with graph, top 5 CPU / memory consumers (Show / Lower priority), and heavy-usage alerts
   (default: CPU >= 50% or memory >= 2 GB for 10 s; adjustable; Lower priority / Show / Dismiss).
5. **Security** – read-only checks, run when the app starts, when you open the page after 2 minutes,
   and on **Rescan**. Each shows Pass / Warn / Fail, an explanation, and (where useful) a button that
   opens the matching Windows Settings page (`ms-settings:` etc.). The app never changes a setting.

   | Check | How it is read |
   |---|---|
   | Microsoft Defender | `Get-MpComputerStatus` (hidden PowerShell): real-time protection, signature age |
   | Windows Firewall | Registry `EnableFirewall` for Domain / Private / Public |
   | User Account Control | `EnableLUA`, `ConsentPromptBehaviorAdmin`, `PromptOnSecureDesktop` |
   | Windows Update | Last successful install (registry, falling back to update history) and pending reboot |
   | BitLocker | `manage-bde -status` on the system drive (needs admin) |
   | Remote Desktop | `fDenyTSConnections` and Network Level Authentication |
   | SMBv1 | `LanmanServer\Parameters\SMB1` and the `mrxsmb10` driver |
   | Guest account | WMI `Win32_UserAccount` (SID ending -501) |
   | Startup programs | HKCU/HKLM `Run` and `RunOnce`, 32-bit `Run`, both Startup folders; file exists, Authenticode signature (`WinVerifyTrust`), Temp/Downloads/AppData location |
   | Suspicious processes | Running from Temp/Downloads, unsigned in AppData, system names (svchost, lsass, …) outside System32, look-alike names |
   | Listening ports | `GetExtendedTcpTable` (TCP v4/v6) with owning process; flags suspicious owners and commonly attacked services reachable on all interfaces |

   The overall score weights each check (Pass = full, Warn = half, Fail = none): 85+ Good, 65-84 Fair,
   below 65 At risk. Checks that cannot run (for example BitLocker without admin) report **Warn** and say why.

6. **Inventory** – device model, serial, OS edition / version / build, last boot, CPU, memory modules
   (slot, size, speed, part), physical disks with health (Storage `MSFT_PhysicalDisk` health, falling back to
   `Win32_DiskDrive` status incl. SMART "Pred Fail"), GPUs, BIOS / motherboard / Secure Boot, network adapters
   (IP, MAC, gateway, DNS, DHCP). WMI with registry / sysinfo fallbacks.
7. **Software** – installed programs from the Uninstall keys (HKLM 64-bit, HKLM 32-bit, HKCU) with version,
   publisher, install date and size; search and sort. **Uninstall…** asks first, then starts the program's own
   uninstaller (MSI entries via `msiexec /x {GUID}`); **Programs and Features** opens `appwiz.cpl`.
8. **Patches** – installed updates (`Win32_QuickFixEngineering`): KB, type, date, installed by; patch status from
   the newest install, pending-restart detection, buttons for Windows Update and update history. Nothing is
   installed automatically.
9. **Services** – all services with status, start type and account; search and Running / Stopped filter.
   Start / Stop / Restart and start type (Automatic / Manual / Disabled), each confirmed, through the Service
   Control Manager. About 40 critical services (RPC, DCOM, LSA, event log, firewall, Defender, Windows Update, ...)
   are protected and cannot be changed. Needs admin for changes.
10. **Event Logs** – recent Critical / Error / Warning events from System or Application (and audit failures from
    Security, which needs admin) for the last 24 h or 7 days, via `wevtutil` (newest 500); level chips, source filter
    and a detail view.
11. **Scheduled Tasks** – every task (`schtasks /query /fo csv /v`) with status, next run, author and action;
    tasks that run from Temp, AppData or Downloads are flagged; filters for flagged-only and hiding Microsoft tasks;
    Enable / Disable with confirmation (extra warning for Windows tasks).
12. **Reports** – **Export report** writes a self-contained HTML health report (inventory, security score and
    checks, top consumers, drive space, patches, software) plus a CSV with the same data to
    `Documents\Windows Toolbox Reports\` and opens the HTML. Nothing is uploaded.

13. **Agents** – see v0.8.0 above. The page lists agents with schedule, next run and last result; the right side
    shows the latest result, the editor (schedule, tools, instructions, provider, redaction, allowed actions,
    notifications, history size, run-when-closed) with **Preview what will be sent**, and the run history.
    Proposed actions appear at the top in **Waiting for your approval**.
14. **Chat with your PC** – model drop-down, question box and **Ask**, answer bubbles, suggestion chips, **Details: what data was used**.
15. **Know my PC** (v0.9.3: 1-2-3 flow) – *1 Get the search model* (one button runs `ollama pull nomic-embed-text` as you, progress bar, auto-recheck, says how to get Ollama if it is missing), *2 Choose folders* (native folder picker, Documents / Desktop chips, removable list), *3 Build the index* (progress and a plain result), a plain-language status line, a *Try a search* box and Delete index. File types, patterns, size limit and the embedding model are under a collapsed **Advanced**. Chat's **Use my files** switch uses it.
16. **AI providers** (v0.9.3: no Save button) – a "You're set up" card and a model picker with each model's size and "Recommended for this PC" (from video memory and RAM); choosing saves immediately. A default provider that is not ready is moved to the first ready one (existing settings too). **Optional: add another provider** holds GitHub Copilot (Install Copilot CLI through winget as you, Sign in) and OpenAI-compatible (address + key in Credential Manager, Test connection). Paths and rarely used fields are under **Details** / **More settings**; privacy settings stay.
17. **Duplicate apps** (v0.9.2, under Manage) – groups of the same program installed more than once, a recommendation per group, the review window and the one-at-a-time safe removal described above.
18. **How local AI works** (v0.9.2, under Automate; picture-first since v0.9.3) – animated flow of a question through the app, Ollama and the GPU with this PC's real model and video memory, tokens, next-token bars, the 12,288-token context window, the Know my PC retrieval picture and a training loop; each section's text is under **Read more**; plus the will-it-fit calculator.
19. **GPU Trainer** (v0.9.3: one click) – GPU gauges and history and the idle trainer. **Set up and start (one click)** detects WSL2 + CUDA (else Windows Python), shows a found/missing checklist with plain fixes (never an installer run by the app, never elevated), writes the bundled tiny QLoRA job to `%LocalAppData%\Windows Toolbox\trainer\default-job`, fills in and confirms the command, turns on *Run by itself when I am away* and starts. Honest numbers only: video memory and whether the job fits, step/loss/time from the job's log. Pause / Stop, GPU hours and the log are as before; the manual program fields are under a collapsed **Advanced**.
20. **Self-healing** (v0.9.4, under Automate) – a status card (*All good* / *Fixed 2 things today* / *Needs your OK: 1*), a plain list of what needs a look, a *What happened* timeline (also in `%LocalAppData%\Windows Toolbox\self-healing.log`) and *What it watches*, where each check is **Off / Ask me / Fix automatically**. Checks (every 5 minutes, real data): stopped auto-start services, Ollama on loopback, free space on the system drive, a process hogging CPU or memory for N minutes, GPU temperature, a damaged Know my PC index or settings file, and a crash of the app itself. Fixes (allow-list, as you, never elevated): start Ollama, lower a process's priority, start a stopped service (or show steps and open Services when admin is needed), clear app leftovers and `%TEMP%` files older than 7 days, restore settings or the index from the last good backup. Defaults: automatic for Ollama, priority and the settings file; Ask me for services, disk and index; GPU temperature and crash only inform. Cooldowns and a try limit stop loops. **Explain** asks the local model about the findings. Limits are under *Fine-tune limits*.
21. **Watchdog and safe mode** (v0.9.4) – a helper copy of the exe waits for the app; after a crash it relaunches it once, and in safe mode (software renderer; trainer, Know my PC auto-scan and scheduler off; automatic fixes ask first) when it crashed twice within 5 minutes. It gives up after a crash in safe mode or 3 relaunches in 30 minutes. Switch it off under *Fine-tune limits*.
22. **Usage history** (v0.9.4, Dashboard and GPU Trainer) – average and peak CPU, RAM, GPU load and video memory for *Last hour / Today / Last 7 days* with small charts, from a sample every 10 seconds kept as one line per minute for 7 days (`%LocalAppData%\Windows Toolbox\usage-history\minutes.csv`). It says "collecting… (n minutes so far)" until there are 5 minutes, and only counts times the app was open.
23. **Feedback & issues** (v0.9.6, sidebar group *Help*, plus a *Report a problem* link at the foot of the sidebar and on error boxes, the safe-mode notice and the crash item in Self-healing) – a form with a type (*Bug / Idea / Question / Feedback*), a title, a description, steps to reproduce (bugs) and an optional 1–5 rating (feedback). The optional **Include system details** box (off by default) adds the app version, Windows edition/version/build, CPU, RAM, GPU name, VRAM and driver, the page you came from, the AI provider and model name, and the newest 10 self-healing log lines, in a box you can edit. The text is shown exactly as it will be sent, with your Windows user name, PC name, profile paths, e-mail, IPv4 and MAC addresses replaced (`<user>`, `<pc>`, …). **Send (opens GitHub)** opens your browser at `…/issues/new` with the title, label and body in the link (if the report is too long for a link, the full text is copied and you paste it); **Copy to clipboard** and **Save to file** (`%LocalAppData%\Windows Toolbox\feedback\`) are the other ways out. The draft is saved on this PC about a second after you stop typing (`%AppData%\Windows Toolbox\feedback-draft.json`). The app makes no network call, holds no token and sends no telemetry: you press *Submit* on GitHub. The same fields and labels are in `.github/ISSUE_TEMPLATE`.
24. **What is using your PC** (v0.9.7, Dashboard) – one sentence from the 7-day usage history (how often CPU was at 90% or more and the busiest hour, memory average and peak) and the top three CPU and memory users right now with every copy of a program added together. *Review* opens the Processes page with it selected (ending or lowering still asks there); *Explain* asks the AI chat. Read-only.
26. **Battery** (v0.9.8, sidebar group *Monitor*, Dashboard tile, Self-healing check) – charge, state, rate in watts, time left or to full, design and full-charge capacity, health and wear, cycles, chemistry, maker, battery saver and power mode, a 24 h / 7 day charge chart, averages (drain, typical runtime, charging sessions) and plain-language notes, from read-only WMI (`ROOT\WMI` battery classes) and `GetSystemPowerStatus` on a battery thread, with the readings added to the usage history. *No battery detected* on a desktop. Self-healing tells you about low charge, health below 70% and abnormal drain, never fixes anything; the GPU Trainer's *Why it is waiting* box shows whether the PC is plugged in; two buttons open Windows' battery saver and power mode settings after a confirm.
25. **Update pacing** (v0.9.7) – live numbers refresh every 2 seconds only while Dashboard, Processes, System Monitor, Battery or GPU Trainer is in front and the window is visible and in focus, otherwise every 10 seconds; spinners redraw 12 times a second. An idle open window costs about 2-4% of one core instead of 17-22%.

All loads and actions run on background threads; helper programs are started by absolute System32 path with an
argument array, hidden, with a timeout (never through a shell). Without admin, the pages still load and actions that
need admin explain why they failed.

CPU % is relative to total CPU capacity (like Task Manager). Rates use 1024-based KB/s and MB/s.

## AI agents: setup

Agents and Chat need one model provider. Pick it on **AI providers**, press **Test connection**, then
**Save settings**. Settings are in `%AppData%\Windows Toolbox\agents\providers.json` (no secrets in it).

**GitHub Copilot (default).** Needs a GitHub Copilot plan that includes the Copilot CLI (for Copilot
Business or Enterprise, the organisation must allow the CLI).

1. Install the official Copilot CLI: `winget install GitHub.Copilot` (or `npm install -g @github/copilot`).
   The `copilot` that VS Code puts on the PATH (`...\Microsoft VS Code\bin\copilot-shim\copilot.exe`) is a helper for the editor, not
   this CLI; the app recognises it, never starts it, and tells you to install the real one.
   The app finds the WinGet install in `%LOCALAPPDATA%\Microsoft\WinGet\Links\copilot.exe`; otherwise enter
   the full path to `copilot.exe` (an npm `.cmd` shim is not accepted, because it would run through cmd.exe).
2. Sign in: press **Sign in with GitHub**. It opens Copilot's own `copilot login` (GitHub OAuth, in your
   browser or with a device code) in a console window; Copilot stores its token in Windows Credential
   Manager. Or create a **fine-grained personal access token** with the **Copilot Requests** permission and
   paste it into **Or a token** (classic `ghp_` tokens are not supported by Copilot; `gho_` OAuth tokens from the GitHub CLI also work). The token is saved in
   Credential Manager and given to the CLI only as the `COPILOT_GITHUB_TOKEN` environment variable.
3. Model: `auto` (Copilot chooses) or a model id your plan offers, for example `gpt-5.4`,
   `claude-sonnet-4.6` or `claude-haiku-4.5`. Premium requests count against your Copilot plan.

How it is called: `copilot -s --no-color --stream=off --excluded-tools=<every built-in tool>
--deny-tool=shell --deny-tool=write --deny-tool=read --deny-tool=url --deny-tool=memory --disable-builtin-mcps
--disable-mcp-server=computer-use --no-custom-instructions --no-ask-user --no-auto-update --disallow-temp-dir
--sync-session=off --log-level=none --model=<model>`, with the prompt on standard input (never on the command
line), in an empty working folder, after checking `copilot.exe`'s digital signature on a locked file handle.
The app uses only this official, documented interface. It does not use Copilot's private chat endpoint or
tokens taken from editor extensions. *GitHub Models* (`models.github.ai`) was retired by GitHub on
30 July 2026, so it is not offered.

**Ollama (local, nothing leaves the PC).** Install from <https://ollama.com>, run `ollama pull llama3.2`
(or another model), keep the base URL `http://localhost:11434`. Installed models are listed on **What is ready on this PC**
and in Chat's model drop-down; there is nothing to type. Embedding-only models are not offered for chat.

**OpenAI-compatible.** Choose the service, check the base URL and model, paste the API key and press **Save**:

| Service | Base URL | Key sent as |
|---|---|---|
| OpenAI | `https://api.openai.com/v1` | `Authorization: Bearer` |
| Azure OpenAI | `https://<resource>.openai.azure.com/openai/v1` (model = deployment name) | `api-key` header |
| Groq | `https://api.groq.com/openai/v1` | `Authorization: Bearer` |
| LM Studio | `http://localhost:1234/v1` | no key |

Files: agents `agents.json`, run history `runs\<agent>\*.json` (newest 50 per agent by default, at most
200, 50 MB in total), approvals `approvals.json`, all under `%AppData%\Windows Toolbox\agents\`.

## MCP server and VS Code extension

`procwell.exe --mcp` runs the program as a Model Context Protocol server over stdio (no window, no network) so AI assistants can read processes, system, GPU, battery, trends, startup apps, services, security checks, installed apps and self-healing findings, all redacted. `--allow-actions` adds two actions that always ask first. The VS Code extension in `vscode-extension/` shows the same data in the activity bar and status bar. Both are described in [MCP.md](MCP.md). The Linux preview (`TOOLBOX_DEMO=1`) serves demo data over the same protocol, which is how the tests run.

## Notes and limitations

- Changing priority of, or ending, processes owned by other users or elevated processes needs
  **Run as administrator**. Without it the status bar shows "access denied".
- Without admin, some security data is hidden: BitLocker status, executable paths of elevated
  processes, and owners of some ports. The Security page shows a banner and the affected checks say so.
- The Security page's signature checks use embedded Authenticode only and skip `%SystemRoot%`, so
  catalog-signed Windows files are treated as Windows components. The uninstall dialog also looks the
  file up in the Windows catalogs (so `msiexec.exe` shows "signed by a Windows catalog"). `.lnk` startup shortcuts are listed but not resolved.
- Only TCP listeners are listed (no UDP). "Reachable" means bound to a non-loopback address; the
  firewall may still block it.
- Detection is heuristic: unsigned or AppData programs are common among legitimate software, so
  Warn means "worth a look", not "malware". This is not a replacement for antivirus.
- Browser icons are read from each browser's executable at runtime; this path was compiled but not run on
  Windows by the author, and falls back to coloured letter tiles if it fails.
- The GUI was built and linted on Linux; it has not been run on Windows by the author. The Windows-only code
  (WMI, Service Control Manager, wevtutil / schtasks parsing, the uninstall launcher) compiles for both
  Windows targets and its parsers are unit- and fuzz-tested, but it has not been exercised against a real
  Windows PC. Under Wine the v0.7.0 exe loads and starts (imports, CRT, hardening, delay-loading) and then
  stops at an API Wine does not implement.
- `schtasks` prints in the console code page and localised dates; non-English task names may show replacement
  characters. Columns are read by position so localised headers are fine.
- GPU memory from WMI is a 32-bit field; cards with 4 GB or more show no VRAM figure.
- Event Logs shows at most the newest 500 events per query.

- **Agents:** the model's answers are suggestions and can be wrong. Prompt-injection text in event messages or
  task names can mislead the model; the design limits what that can do (read-only tools, two narrow actions
  behind an allow-list and your approval) but cannot stop a misleading summary. Schedules use the PC's current
  UTC offset, so a run may be an hour off on the day daylight saving time changes. Notifications are tray
  balloons (Windows 10/11 show them as toasts). The Copilot CLI's start-up adds a few seconds per request.
  The agents code was not run on a real Windows PC by the author (Linux tests and the mock model only).

## Preview on Linux (for design review)

Windows-only code (registry, process actions, security checks, icon extraction) is `cfg(windows)`-gated, so the
same UI also builds natively on Linux with synthetic data. This is only a design preview; it is not a
supported platform.

```
cargo build --release
TOOLBOX_DEMO=1 LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s "-screen 0 1600x1000x24" target/release/procwell
```

Extra environment variables (Linux preview only): `TOOLBOX_DEMO=1` synthetic CPU/process/security data and a
**mock language model** (every answer is labelled "DEMO — mock LLM response"), `TOOLBOX_CONFIG_DIR=<dir>` settings and agents folder,
`TOOLBOX_SHOT_DIR=<dir>` saves PNGs of every page then exits, `TOOLBOX_SHOT_HEIGHT=<px>` makes the
window taller for full-page shots, `TOOLBOX_PPP=<n>` forces pixels-per-point, `TOOLBOX_REPORT_DIR=<dir>` is where the preview writes reports. Screenshots in
`docs/screenshots/` were produced this way (demo data, not real measurements).
