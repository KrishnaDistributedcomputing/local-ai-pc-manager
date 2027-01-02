# Changelog

All notable changes, newest first. The project is called **Procwell** since v0.11.0 (formerly **Process Manager**, then **Local AI PC Manager** and, before that, **Windows Toolbox**). Entries below keep the names that were current at the time. Until v0.11.0 the program file was `windows-toolbox.exe`; the data folders are still named `Windows Toolbox`. Version numbers are from the project's own history; the exact dates are on the
GitHub releases page.

## [Unreleased] — v0.16.2 preview

- **Copy reposition:** README, help guide, VS Code extension, MCP package, Cargo metadata and in-app strings lead with outcomes instead of AI branding.
- **In-app labels:** sidebar group **Automate**; pages **Models** and **How models work**; Chat / Explain tooltips and empty states say model, not AI.
- **Docs:** Automate section no longer says AI; **Models** and **How models work** replace **AI providers** and **How local AI works**.
- **MCP and assistants:** registry and extension text describe read-only MCP for Claude Desktop, VS Code and other clients.
- **Removed Silent speak (camera preview).** Procwell no longer uses the camera.
- **PC-check leftovers:** sidebar tagline wraps at Large text; How it works and Guide copy are plain language with no raw Markdown; Guide diagram labels no longer sit on the arrows.


## v0.16.1 preview

- **Fluent colours:** light and dark themes use the Claude Design Fluent palette. Light-mode controls now use that palette too.
- **Typography:** Segoe UI Variable on Windows, with semibold headings and a 28/16/14/12 type scale.
- **Clearer text:** simpler dashboard copy, sentence case labels and a separate **Preview** badge.
- **Dark-mode banners:** the light background of banner illustrations is now transparent in dark mode.
- **Processes:** wider table columns.

## v0.16.0 preview

- **Process command line (local only):** Reveal results are keyed by PID and process start time; a late fetch cannot show under another process. Hide clears the local value. Never exported to MCP, snapshots, agents, reports or logs.
- **Disk usage actions:** path-bound selection stamped with the scan generation; rescans and in-flight scans clear it. Only the inner sunburst ring is actionable. Open in Explorer stays on. **Move to Recycle Bin is off by default** (Settings → Disk actions preview); when on, a modal confirms and Windows file identity is re-checked at execute time.
- **AI and Know my PC:** task and startup program extraction is a whitelist (program path only; ambiguous commands omitted). Existing indexes drop legacy `system://startup` chunks on load.
- **MCP:** path arguments honour maxLength 260 and reject longer input.
- **Docs / CI:** docs drift checker; AccessKit backend deferred (unmaintained zbus on Linux deny graph); Narrator widget labels kept.
- **Lessons register:** `docs/LESSONS.md`. Windows smoke: `docs/WINDOWS_SMOKE.md`. Optional `--smoke-cmdline <pid>`.
- Deferred: AccessKit backend, per-user Startup toggles, tray mode, universal GPU counters, trusted signing / winget, PDF parsing.

## v0.15.0 — Illustrations on every page and a new app icon

- **Page banners**: each page shows a wide illustration at the top, with the page title, subtitle and the page buttons (How it works, Refresh and so on) on the empty left side. The illustrations were generated with ChatGPT (GPT-6.3 Astra).
- The banner keeps the artwork on the right fully visible at every window width: on wide windows the image is aligned to the right, on narrow windows the empty left part is cropped. It is smaller in short windows and turns back into the plain header when the window is very short, so it never hides the page data.
- In the dark theme the banner stays a light card with dark text, so the illustrations look the same in both themes.
- **New app icon** and sidebar logo, also generated with ChatGPT (GPT-6.3 Astra).
- Pages whose illustration has not been made yet keep the plain header.
- The images are stored as compressed WebP inside the exe. Each one is decoded on a background thread the first time its page is opened, then kept ready, so start-up and idle use do not change.
- `tools/import_graphics.py` converts new batches of images into the app.
- **Welcome screen**: shown once on the first start of this version. It can be skipped, and it can be opened again from the Guide page (Show welcome screen).
- **About dialog**: opened from the Guide page (About Procwell). It shows the version and credits the illustrations as generated with ChatGPT (GPT-6.3 Astra).
- **Spot illustrations**: some states show a small illustration when one has been imported. Without it, the text stays as before.
  - Loading cards.
  - Error cards. A permission illustration is used when access is denied or administrator rights are needed.
  - Empty results: Event Logs with no matching events, Agents with no runs, Self-healing with no history, and Know my PC and Find file with no matches.
  - "All clear" states: Security when every check passes, Patches when Windows is up to date, Self-healing when nothing needs fixing, and Duplicate apps when none are found.
- **How it works illustrations**: the How it works panel of Dashboard, Processes, Disk usage, Memory, Startup entries, Security, Services, Event Logs, Scheduled Tasks, Network, Self-healing and Chat with your PC starts with a 16:9 illustration of that page. These illustrations were made with Gemini. They are stored as 960x540 WebP and decoded only when the panel is opened. The help guide shows them too.
- **Review fixes**: the Software, Services, Scheduled Tasks and Startup entries tables no longer cut off their last columns at 1024 pt wide. On Reports, the Ready labels no longer overlap the description text. Page buttons now sit on their own row under the banner, so they no longer cover the artwork on pages with several buttons.
- The changelog's duplicate v0.14.0 section was removed, and the v0.14.0 entries for the view switcher, Disk usage changes and performance work were added.
- **Text style rules.** docs/TEXT_STYLE.md records the text style rules. tools/lint_text.py checks them in CI.
- **Text size.** A Text size choice (Small, Default or Large) is on the Settings page. It is saved between runs.
- **Capitals.** Sidebar group titles, table headers and section labels now use sentence or Title case instead of capitals.
- **Docs.** Long sentences and paragraphs in the guide, README and changelog were split.
- **Crash fix.** Resizing the window to a very large size while the About dialog was open could crash the graphics back end (wgpu). Huge window sizes are now clamped, and minimize and restore are safe.
- **Self-healing.** The all-clear state layout was fixed so its illustration and text line up.
- **Settings page.** A new **Settings** entry with a gear icon sits near the bottom of the sidebar, above Report a problem. It opens a Settings page with the Appearance and Text size choices, which moved there from the sidebar footer. The choices are laid out as a labelled grid and are saved in the same files as before (appearance.txt and text-size.txt). The sidebar footer keeps Report a problem, the Standard user badge and the version.
- **Visualize** (Monitor): a live bubble map of running programs. Bubble size is memory use and colour is CPU use. Hover a bubble for its name, PID, memory and CPU; click it to open that process on the Processes page. Below it, a heatmap with one tile per logical CPU core.
- **Memory** (Monitor), like the summary views of RAMMap: physical memory split into in use, cached and free, the commit charge and limit, kernel paged and nonpaged memory. A table shows memory per process (working set, private bytes, peak working set). A treemap shows the breakdown; click *In use* or *Available* to look inside, and click a process tile to open it. Processes that Windows only shows to administrators are counted as "not readable without admin".
- **Disk usage** (Manage), like DU: choose a folder or drive and see the sizes of its sub-folders and files as a treemap and a list. Click a folder to open it; Back and Top go up. Links and junctions are not followed, folders that cannot be read are counted, and the scan can be stopped. Read-only: nothing is deleted or moved.
- **Find file or window** (Manage): type or pick a file to see which programs have it open, using the Windows Restart Manager (nothing is closed). **Find window's process**, like the Process Explorer target, waits for your next click on any window and shows that window's title, class and owning process; Esc cancels.
- **Trust check** (Security), like the signature checks of Sigcheck and Autoruns: running programs and startup entries whose file is unsigned or whose signature does not verify, with hints for files in Temp, Downloads, AppData, ProgramData or the Public folder.
- **VirusTotal hash lookup** (optional, on Trust check and in the process details): off by default. Save your own VirusTotal API key (kept in Windows Credential Manager) and turn it on. A lookup happens only when you press **Check on VirusTotal** for one file and sends only that file's SHA-256 hash, never the file or its path. AI assistants cannot use it. The process details also show the SHA-256 of the program file.
- **Process details**: live charts of the process's CPU, memory and disk I/O for the last 2 minutes, plus working set, private bytes and peak working set.
- **System Monitor**: a per-core heatmap above the per-core bars.
- **Animations**: the Dashboard progress bars, the core heatmap, the bubble map and treemap drill-in move smoothly to new values and only redraw while something is moving.
- **MCP**: new read-only tools `memory_breakdown`, `disk_usage`, `who_uses_file` and `trust_check` (24 read tools in total). No new action tools; no MCP tool contacts VirusTotal.
- **Snapshots**: a new `memory_breakdown` object (physical memory, cached, commit charge and limit, kernel memory). The schema version stays 2 because the field is added, not changed.
- **Fixes**: the built-in SHA-256 used for VirusTotal lookups looped forever when the input arrived in pieces (it is only used in this unreleased version) and its test had a mistyped expected value for "abc". The SHA-256 in the process details is now calculated on a worker thread.
- Everything works as a standard user, without administrator rights or a driver, for Microsoft Store packaging. Light stays the default.


## v0.14.0 — More Sysinternals-style tools and new graphics

- **Visualize** (Monitor): a live bubble map of running programs. Bubble size is memory use and colour is CPU use. Hover a bubble for its name, PID, memory and CPU; click it to open that process on the Processes page. Below it, a heatmap with one tile per logical CPU core.
- **Memory** (Monitor), like the summary views of RAMMap: physical memory split into in use, cached and free, the commit charge and limit, kernel paged and nonpaged memory. A table shows memory per process (working set, private bytes, peak working set). A treemap shows the breakdown; click *In use* or *Available* to look inside, and click a process tile to open it. Processes that Windows only shows to administrators are counted as "not readable without admin".
- **Disk usage** (Manage), like DU: choose a folder or drive and see the sizes of its sub-folders and files as a treemap and a list. Click a folder to open it; Back and Top go up. Links and junctions are not followed, folders that cannot be read are counted, and the scan can be stopped. Read-only: nothing is deleted or moved.
- **Find file or window** (Manage): type or pick a file to see which programs have it open, using the Windows Restart Manager (nothing is closed). **Find window's process**, like the Process Explorer target, waits for your next click on any window and shows that window's title, class and owning process; Esc cancels.
- **Trust check** (Security), like the signature checks of Sigcheck and Autoruns: running programs and startup entries whose file is unsigned or whose signature does not verify, with hints for files in Temp, Downloads, AppData, ProgramData or the Public folder.
- **VirusTotal hash lookup** (optional, on Trust check and in the process details): off by default. Save your own VirusTotal API key (kept in Windows Credential Manager) and turn it on. A lookup happens only when you press **Check on VirusTotal** for one file and sends only that file's SHA-256 hash, never the file or its path. AI assistants cannot use it. The process details also show the SHA-256 of the program file.
- **Process details**: live charts of the process's CPU, memory and disk I/O for the last 2 minutes, plus working set, private bytes and peak working set.
- **System Monitor**: a per-core heatmap above the per-core bars.
- **Animations**: the Dashboard progress bars, the core heatmap, the bubble map and treemap drill-in move smoothly to new values and only redraw while something is moving.
- **MCP**: new read-only tools `memory_breakdown`, `disk_usage`, `who_uses_file` and `trust_check` (24 read tools in total). No new action tools; no MCP tool contacts VirusTotal.
- **Snapshots**: a new `memory_breakdown` object (physical memory, cached, commit charge and limit, kernel memory). The schema version stays 2 because the field is added, not changed.
- **Fixes**: the built-in SHA-256 used for VirusTotal lookups looped forever when the input arrived in pieces (it is only used in this unreleased version) and its test had a mistyped expected value for "abc". The SHA-256 in the process details is now calculated on a worker thread.
- Everything works as a standard user, without administrator rights or a driver, for Microsoft Store packaging. Light stays the default.
- **View switcher**: Disk usage, Memory and Visualize can show their data as a treemap, sunburst, bar list or table (Visualize also has the bubble map). The choice is remembered for each page. The sunburst and bubble map fit the visible height, so they are no longer cut off at the bottom in small windows.
- **Disk usage**: opening the page no longer starts a scan; a scan starts only when you press Scan. Scans run at low background priority, can be stopped, and stop when you leave the page. Each folder keeps one "N files" entry instead of every file, and the result is freed when you leave the page, so memory after a scan of C: stays under about 400 MB (about 1.2 GB before).
- **Faster start and lower idle use**: the window appears in about 0.3 s (about 3.7 s before) and the Dashboard has process data in about 2.3 s on a cold start (about 5.8 s before). The default renderer on Windows is now OpenGL. The sampler starts before the renderer and takes a light first reading, and the watchdog starts after the first frame.
- **Idle CPU**: the idle Dashboard uses about 3% of one processor core (about 17.5% before). The Know my PC indexer only redraws while its own page is open, the Dashboard meters only animate on whole-percent changes, and Visualize caches its bubble layout.
- **Faster revisits**: Inventory, Software and Startup entries reuse results for 5 minutes, and Duplicate apps, Inventory and Patches share their results instead of copying them every frame.
- **Numbers**: values use tabular digits, consistent units and precision, right-aligned number columns, and blue for levels below 75%.
- `--diag` writes start-up and frame-rate timing marks to startup.log.

## v0.13.0 — Modern, easier-to-use design

- **Look.** A Windows 11 style refresh: a neutral light background, white cards with a hairline border and a soft shadow, slightly smaller corner radius on controls, and one accent blue (#005FB8, the Windows 11 accent). Text is a little larger (body 14.5, headings 26). Light stays the default; Dark and System are unchanged options, and the dark theme keeps its palette.
- **Dashboard.** The four big ring gauges are now simple stat cards: a large number, a thin progress bar, the detail line and a small trend line. A **Quick actions** row puts common tasks one click away: find what is using CPU, see network connections, manage startup entries, check security, create a report.
- **System Monitor.** The CPU, memory and network charts had a dark background even in Light mode. They now use a light background in Light mode.
- **Sidebar.** The selected page has a short accent bar on its left, like Windows 11. The AI, Tools and Help groups start folded to keep the list short; click a group heading to open it, and a group opens by itself when one of its pages is showing.
- **Tables.** A little more padding in cells, so rows are easier to read and click.
- **Dangerous actions.** **End process…** and **End process tree…** are red outlined buttons, clearly different from the other buttons. They still ask for confirmation.
- No new fonts, icons or dependencies: Inter and the Phosphor icon font were already bundled (OFL and MIT).

## v0.12.0 — Process inspection, network endpoints and startup entries; GPU Trainer removed

- **Processes.** A **Tree** view shows which program started which. Selecting a process shows its details: image path, start time, thread count, handle count, integrity level and loaded modules (DLLs). A **Signature** column in the list and tree views shows signed (with signer), signed by a Windows catalog, unsigned or invalid; unsigned and invalid are highlighted. **Find DLL** lists the processes that have a DLL or file loaded.
- **Network** (Monitor): TCP and UDP endpoints (IPv4 and IPv6) with local and remote address and port, state and owning process, with protocol filters and a text filter.
- **Startup entries** (Manage), read-only: Run and RunOnce (HKCU and HKLM), Startup folders, scheduled tasks at logon or boot, and auto-start services, each with its program path (no arguments) and signature.
- **Suspend, Resume and End process tree** on the Processes page, each behind a confirmation dialog. Protected processes are refused, and access denied is reported as "access denied (needs admin)".
- **MCP:** new read tools `process_modules`, `find_dll`, `process_signatures`, `network_endpoints` and `startup_entries`. With `--allow-actions`: `suspend_process`, `resume_process` and `end_process_tree`, each confirmed like `end_process`.
- **Snapshots, schema version 2:** each process has its digital signature; the snapshot also lists network endpoints and startup entries. Still redacted, still no command lines.
- **Removed: the GPU Trainer** (idle-time training supervisor), its one-click setup, the bundled training job, its settings, its Guide entry, screenshots and docs. The GPU usage and temperature readings stay. Old settings files still load; a leftover `trainer` folder is ignored.
- **Fix:** IPv6 addresses were not redacted in MCP output and snapshots; they now become `<ip>` (loopback `::1` and `::` stay).
- **Fix:** the process tree's cycle check was quadratic, so a very deep tree was slow; it is now linear.
- **Appearance:** Light is now the default. Earlier versions were always dark and had no theme setting, so nothing was saved; Dark and the new System option (follows Windows) can be picked under **Appearance** at the bottom of the sidebar. The choice is saved in `%LocalAppData%\Windows Toolbox\appearance.txt`.
- **Fix:** on a PC with many processes, selecting a process left its details panel below all the rows, out of sight. The list and tree now leave room for the details, and the page scrolls.
- **CI:** the CI smoke test still expected 15 read tools and snapshot schema version 1, and Rust 1.101 (released December 22) added clippy checks that flagged four older lines and a test module order in `gpu.rs`. Both are fixed. `mcpb/manifest.json` had a missing comma and a trailing comma, so the registry metadata check failed. Two MCP tests used the CI runner's real Windows processes instead of the made-up test PC. `server.json` still pointed at the v0.11.0 package. All of these are fixed.
- Runs without administrator rights (`asInvoker`), for Microsoft Store packaging later.
- **Docs:** `AGENTS.md` (points to the Grok Bot engineering rules) and `FEATURE_MAP.md`.
- **Fixes after testing on a Windows PC as a standard user:** scheduled tasks at logon or boot were missing because a standard user cannot list the task folder; they are now read with schtasks.exe. Store (MSIX) apps, which are signed as a package rather than per file, are no longer marked unsigned. An MCP snapshot reply that was too long because of hundreds of network endpoints was cut mid-JSON; it is now shortened and stays valid JSON, with a note.

## v0.11.0 — Renamed to Procwell, and process snapshots

- **New name: Procwell** (formerly Process Manager, Local AI PC Manager and Windows Toolbox). The new name is in the window title, the sidebar header, notifications, the program's file properties, the README and every document, the VS Code extension and the MCP server. The program file is now **`procwell.exe`**. Release files are named `procwell-<version>-win32-x64.exe`, `.vsix` and `.mcpb`.
- **Kept for compatibility, as in v0.9.9:** the settings and data folders named `Windows Toolbox` under `%AppData%` and `%LocalAppData%` (including the new `snapshots` folder), the saved-credential names, the Task Scheduler folder `\Windows Toolbox\` and the reports folder `Documents\Windows Toolbox Reports`. The GitHub repository name is unchanged.
- **Renamed for MCP and VS Code clients:** the MCP server is now called `procwell` (`serverInfo.name`, `server.json` name `io.github.KrishnaDistributedcomputing/procwell`, the MCPB manifest). Resources use `procwell://` (the old `process-manager://` spelling is still accepted when reading). The VS Code extension is `krishna-venkataraman.procwell`, with commands and settings under `procwell.`. Settings that were stored under `processManager.` are not carried over: set `procwell.executablePath` and `procwell.allowActions` again if you changed them.
- **Process snapshots.** `procwell.exe --snapshot [--format json|md|both] [--out <folder>] [--stdout]` captures every running process (PID, parent, name, program path, CPU %, memory, start time, status, simple flags `high_cpu`, `high_memory`, `running_from_temp`) plus a host summary and top-N lists, as a JSON file and a Markdown report, with no window. It prints the paths it wrote and exits 0. Default folder: `%LocalAppData%\Windows Toolbox\snapshots\`. The JSON follows [docs/snapshot.schema.json](docs/snapshot.schema.json) (`schema_version` 1).
- **Redacted, no command lines.** Snapshots use the same redaction as the MCP server (user name, PC name, profile paths, e-mail, IP and MAC addresses). Command lines are never collected, and signatures are not checked, so there is no "unsigned" flag.
- **In the app:** *Processes → Export snapshot* and *Open folder*. The Guide page has a *Help guide* link.
- **MCP:** a read tool `snapshot_processes` (`format` json or md, `top_n`) and the resource `procwell://snapshot/latest`. Both are read-only and need no `--allow-actions`. There are now 15 read tools.
- **VS Code extension 0.11.0:** the command *Procwell: Export Snapshot*; the program is also found under its earlier install folders and file names.
- **Docs:** a plain-language **[Procwell Help Guide](docs/HELP.md)**; a README section *Use with AI assistants* (Claude Desktop, Claude Code, GitHub Copilot in VS Code) and one on headless snapshots with a Task Scheduler line and an example agent prompt.

## v0.10.0 — MCP server and VS Code extension

- **MCP server.** `windows-toolbox.exe --mcp` speaks the Model Context Protocol over stdio, so Copilot, Claude Desktop, Cursor and other assistants can read this PC. They can see the system summary, quick status, top processes, process details and tree, GPU, battery and battery history, usage trends, startup apps, services, security checks, installed apps and the self-healing findings, plus three resources and three prompts. Every reply is redacted (user name, PC name, profile paths, e-mail, IP and MAC addresses). No network, no window, no new dependency.
- **Optional actions, off by default** (`--allow-actions`): end a process and open one of 12 Windows Settings pages. Each needs a confirmation (MCP elicitation, or a one-time token the assistant must get from you), Windows and security programs are refused, nothing elevates, nothing runs a shell, and everything is logged to `mcp-actions.log`.
- **VS Code extension** (`vscode-extension/`): Processes, System, Battery and Health views, a status bar, commands, a walkthrough, and the MCP server registered for VS Code. Windows only.
- **Packaging.** `server.json` for the MCP Registry (an `mcpb` package), an MCPB manifest for Claude Desktop, and CI and release workflows. The release workflow attaches the program, the `.vsix` and the `.mcpb` to a GitHub Release; publishing to the Marketplace and the Registry only runs when the maintainer has added the secrets.

## v0.9.9 — Renamed to Process Manager

- The app is now called **Process Manager** (still marked *beta*). The new name is in the sidebar header, the window title, the tray tooltip, the
  AI flow picture, the feedback report text, crash and self-healing messages, the Guide, and the program's file properties.
- Kept for compatibility: the program file `windows-toolbox.exe`, the settings and data folders named `Windows Toolbox`, the saved-credential
  names, the Task Scheduler folder `\Windows Toolbox\`, the reports folder `Documents\Windows Toolbox Reports`, and the GitHub repository name.
- Earlier names: Local AI PC Manager, and before that Windows Toolbox.
- **Dependency fix.** `serde`, `serde_core` and `serde_derive` 1.0.229 → 1.0.230, because 1.0.229 was yanked on crates.io and `cargo deny` failed on it in CI.

## v0.9.8 — Battery monitor

Found while checking what a real Windows 11 laptop (Surface Laptop Studio) reports: its battery holds 40.2 Wh when full against 56.3 Wh when new (**health 71%**,
663 charge cycles), which the app could not show before.

- **New Battery page** (sidebar, group *Monitor*). Charge %, charging / on battery / plugged in, the rate in watts, time left or to full, design and
  full-charge capacity (Wh and mWh), **health %** and **wear %**, charge cycles, chemistry and maker, battery saver on/off and the power mode, plus a chart
  of the charge over the last 24 hours or 7 days (a blue strip marks when it was plugged in) and four averages: power drawn on battery, typical runtime on a
  full charge, charging sessions, and time on battery. Plain-language notes below (for example *Battery health 71% — normal for 663 cycles*;
  *On battery this PC has used about 7.7 W on average, so a full charge lasts roughly 6.7 h*; *Programs using the most CPU right now: …* labelled as an
  estimate, because Windows gives no per-program power reading). A PC without a battery shows **No battery detected**, no Dashboard tile and a *not
  applicable* self-healing row; the check repeats every 10 minutes.
- **Where the numbers come from.** Read-only WMI classes in `ROOT\WMI` (`BatteryStatus`, `BatteryFullChargedCapacity`, `BatteryCycleCount`,
  `BatteryStaticData`; the static class is asked for named properties only, because `SELECT *` fails on some PCs), `GetSystemPowerStatus` and two registry
  values for the power mode. A new battery thread reads every 10 s (3 s while the page or tile is in front), so the window never waits on WMI. Serial
  numbers are not read.
- **Usage history now records the battery.** Each minute line gains six optional fields (readings, average %, plugged-in readings, discharging readings,
  average discharge power, charging readings). Older files and PCs without a battery keep the old 13-field lines; a half-written or out-of-range tail makes
  the whole line be ignored. Readable both ways: a v0.9.7 file loads in v0.9.8 unchanged. A week on a laptop is about 0.8 MB.
- **Dashboard battery tile** (only when there is a battery): charge, state, time left, rate, health, cycles and a *Battery details* button.
- **Self-healing: a Battery check, notify only.** Tells you when the charge is below 15% and the PC is on battery, when health is below 70%, and when the
  last 10 minutes used at least 15 W and twice the usual power. It never has a fix and cannot be set to fix automatically.
- **GPU Trainer.** *Why it is waiting* now has an *On AC power* line (plugged in / on battery at N% / not required). The rule itself is unchanged:
  an automatic start needs AC power while *Only on AC power* is ticked (it is, by default), a run started automatically stops when you unplug, and a
  manual *Start now* is still your call. Both are now tested.
- **Optional settings buttons** *Battery saver settings* and *Power mode settings* open Windows' own pages (`ms-settings:batterysaver`,
  `ms-settings:powersleep`) after a confirm line. The app never changes a power plan, power mode or any other setting; there is no `powercfg` call.
- Tests: 411 on Linux (370 in v0.9.7), including parsing of the real Surface values, health and wear maths, insights, the no-battery state, the CSV
  format both ways, and the trainer's AC rule. Preview data for screenshots: `TOOLBOX_DEMO=1` (and `TOOLBOX_BATTERY=none|ac|charging`).

## v0.9.7 — Quieter app, fewer false alarms, "What is using your PC"

Found by reading the app's own usage history from a real Windows 11 PC (i7-11370H, 8 threads, 32 GB): CPU averaged 60% over 12 recorded hours and sat at 100%
for 93 minutes in one evening. Memory sat at 80-84%. Self-healing raised the same *service stopped* alarm every few minutes.

- **Self-healing: no more false "service stopped" alarms.** The services check now watches only services that should run all the time: Automatic, not
  *Delayed Start* and not started on demand by a trigger. On the real PC every alarm (AppX Deployment Service, Windows Biometric Service, WAP Push, Edge
  Update; 104 of 153 rounds were marked "problem") was one of these. The app reads the service's `TriggerInfo` and `DelayedAutostart` registry values
  (read-only). New tests use those four services.
- **The app itself costs far less when idle.** Measured on that PC with the window open and idle: about **17-22% of one core before, 2-4% after** (and the
  first 3.5 minutes after launch used **59 CPU-seconds before, 17 after**). Cause: the window was redrawn many times a second (spinners, 0.6 s gauge
  animations, a trainer timer) and every process on the PC was re-read every 2 seconds, even when minimized. Now live numbers refresh every 2 s only while a
  page with live numbers (Dashboard, Processes, System Monitor, GPU Trainer) is in front and the window is visible and in focus; otherwise there is one
  reading every 10 s, which the usage history and the self-healing checks need. Spinners redraw 12 times a second instead of 60, gauges move in whole
  percents, per-process disk counters are read only on the Processes page, the GPU is read every 10 s unless a GPU page is open or a run is going,
  and the trainer timer wakes the window every second only when the Trainer page is open or a run is going.
- **Dashboard: "What is using your PC".** A plain sentence from the 7-day history (for example *CPU was at 90% or more for 19% of the 12 h on record;
  the busiest hour is around 4 PM*), then the three programs using the most CPU and the most memory right now, with all copies of a program added together
  (Edge is one line, not 39). **Review** opens the Processes page with it selected (ending or lowering a process still asks there) and **Explain** asks the
  AI chat. Nothing is ended or changed from the card.
- **GPU Trainer: the idle rule is user idle + GPU free.** It never looked at CPU load (kept, and now stated and tested). New: an automatic start also waits
  while another program keeps the GPU at 40% load or more. When the trainer is waiting, a **Why it is waiting** box lists each condition with the live value
  (away for 2 of 10 min, GPU load 55%, GPU 50 °C).
- **CI fix.** v0.9.6's first CI run on Windows failed in four tests that assume Unix paths or the preview data; they now run on Linux only. Windows reports
  366 tests, Linux and the preview report 370.
- **Dependency fix.** `serde_json` 1.0.154 → 1.0.157 (three new RustSec advisories published on Dec 6; `cargo audit` and `cargo deny` are clean again).
- Preview-only: `TOOLBOX_SHOT_USAGE` replays a history file for screenshots (ignored by the Windows build).

## v0.9.6 — Feedback and issue capture, and a Beta label

- **Feedback & issues page** (sidebar group *Help*). Choose *Bug / Idea / Question / Feedback*, write a title and description (bugs also get *steps to
  reproduce*, feedback an optional 1-5 rating) and see the finished report before anything leaves the app. **Include system details** (off by default,
  editable) adds the app version, Windows version and build, CPU, RAM, GPU and VRAM, the page you were on, the AI provider and model name, and the newest
  self-healing log lines.
- **Redacted by the existing Redactor**: your Windows user name, PC name, profile paths, e-mail, IPv4 and MAC addresses are replaced, in every part of the
  report and in the link. New tests cover this.
- **Send, Copy, Save.** *Send (opens GitHub)* opens your browser at the repository's new-issue page with title, label and body in the link (limited to
  1900 characters; a longer report is copied in full and you paste it). *Copy to clipboard* and *Save to file* (`%LocalAppData%\Windows Toolbox\feedback\`)
  are the other ways out. The draft is saved on this PC as you type. **No network call from the app, no token, no telemetry**: you press Submit on GitHub.
- **Report a problem** link in the sidebar footer, and a *Report this problem* link on error boxes, the Chat problem box, the safe-mode notice and the crash
  item in Self-healing, which opens the form with the message filled in as context.
- **Issue templates** in `.github/ISSUE_TEMPLATE` (bug report, idea, question, feedback, and a chooser) with the same fields, titles and labels.
- **Beta chip** in the sidebar header. The README says the app is beta software in active development.
- Tests: counts are in the README's Testing section (new: report text, redaction of user, PC, paths, e-mail, IP and MAC, link encoding and length limit, draft
  and saved-report files, and a check that the issue templates carry the same labels as the app).

## v0.9.5 — AI features that are easy to use

- **One place to start.** The sidebar group is now **AI**, with **Chat with your PC** first, then Know my PC, Agents, Self-healing, AI providers
  and GPU Trainer. The sidebar shows the published name, Local AI PC Manager.
- **Readiness check with one button.** Chat and AI providers show what is missing, with one button for it: **Start Ollama** (the copy installed in
  its usual folder, as you, the same fix Self-healing uses), **Download llama3.2:3b (2.0 GB)** with a progress bar (asks the Ollama on this PC,
  like `ollama pull`), or **Get Ollama** (opens ollama.com). No more copying commands into a terminal. Nothing is installed or elevated.
- **Answers stream in, with Stop.** Local (Ollama) answers appear word by word. The progress line says what is happening: looking at this PC,
  searching your files, loading the model (with a note that the first answer after a restart can take a minute), writing. **Stop** cancels
  the request and keeps what was already written.
- **Starter cards.** An empty chat shows six cards (slow PC, security, restart needed, today's errors, crashes, suspicious tasks; "find something
  in my files" when an index exists). After the first question they become a short row of chips.
- **Plain errors with a fix button.** "Ollama isn't running" -> **Start Ollama and ask again**; "The model isn't downloaded yet" -> **Download
  llama3.2:3b and ask again** or use another installed model; "The model took too long" -> **Ask again** or a smaller model. The raw error is under
  **Technical details**. Only the newest problem keeps its buttons; older ones shrink to one line.
- **Copy, Ask again, Suggest fixes** under each answer, and **New chat** in the header (also stops a running answer). Suggested fixes still go
  only through the allow-list and the approval queue; answers from your files still never propose actions.
- **Know my PC stays out of PC questions unless you say so.** While "Use my files" is on by itself, questions about the PC (slow, secure,
  crashes…) use live PC data only, so they keep their Suggest fixes button; other questions use your files and show their sources. Ticking or
  unticking the box decides for every question. Search results say strong / good / weak match instead of a raw score.
- **A fresh install defaults to the model on this PC** (Ollama) instead of GitHub Copilot. Saved settings are not changed.
- **Docs.** A Beta badge and a warning that this is software in active development. It adds a Why Rust section and new screenshots of Software, uninstall confirmation, Duplicate apps and the GPU Trainer. It adds mermaid diagrams of the architecture, chat, self-healing, trainer and approval flow. It also adds Disclaimer, Risks and Testing sections (including what CI actually runs).
- Tests: 343 pass (new: streamed-answer parsing, Stop, readiness states, plain error mapping, the files rule, starter questions).
- **How to compile.** [docs/BUILDING.md](docs/BUILDING.md) and a *How to build* section in the README: native Windows (`cargo build --release --locked`),
  cross-compile from Linux/macOS with `cargo xwin` targeting `x86_64-pc-windows-msvc`, tests, running, and optional signing with your own certificate.


## v0.9.4 — Self-healing, and usage history

- **Self-healing page (Automate).** A status card at the top says **All good**, **Fixed 2 things today** or **Needs your OK: 1**. Every 5 minutes
  (while the app is open) it checks, with real data only: auto-start services that are stopped (never protected ones, never ones you set to
  Disabled or told it to ignore, and only after it saw them running), Ollama not answering on `127.0.0.1:11434`, low free space on the system drive,
  a process using a lot of CPU or memory for more than N minutes, a GPU over its temperature limit, the Know my PC index or a settings file that is
  damaged, and the app's own crash. Each shows in plain words with a **What happened** timeline (`11:02 Ollama stopped -> restarted, OK`) that is also
  written to `%LocalAppData%\Windows Toolbox\self-healing.log`.
- **A short allow-list of fixes, all as you, never elevated:** start Ollama; lower a process to Below normal priority; start a stopped service
  (when Windows allows it without admin, otherwise plain steps and an **Open Services** button, because the app never raises UAC itself);
  clear the app's own leftovers and your `%TEMP%` files older than 7 days (with a preview first); restore a damaged settings file or the Know my PC
  index from the last good backup (the damaged copy is kept next to it). Each check is **Off / Ask me / Fix automatically**. Automatic by default:
  Ollama, priority, settings file. Ask me by default: services, disk, index. GPU temperature and crash only tell you.
- **It never loops.** Every fix has a cooldown and a maximum number of tries per window; once it gives up it says so and asks you.
- **Rotating backups.** Settings files are copied (only when valid JSON) to `backups\` and the last 5 are kept; the index gets a last-good copy at most once a day after a quick integrity check.
- **App watchdog and safe mode.** A tiny helper (the same exe, `--watchdog`) waits for the app. After a crash it relaunches it once; if it crashed
  twice within 5 minutes it starts in **safe mode** (software renderer, trainer / Know my PC auto-scan / scheduler off, automatic fixes become Ask me).
  It stops after a crash in safe mode or 3 relaunches in 30 minutes. A log-off or shutdown is not treated as a crash.
- **Explain** button sends the current findings to your local model, fenced as untrusted data like the other explain features.
- **Usage history (Dashboard and GPU Trainer).** The app samples CPU %, RAM %, GPU load and video memory every 10 seconds and keeps one line per
  minute for 7 days in `%LocalAppData%\Windows Toolbox\usage-history\minutes.csv` (about 1 MB at most). Cards show the **average and peak** for **Last hour /
  Today / Last 7 days** with a small chart each; until 5 minutes are recorded it says "collecting… (n minutes so far)". Gaps are times the app was
  closed. Nothing is invented: a PC with no readable GPU simply has no GPU cards.
- Dependency: `pin-project-lite` 0.2.18 (yanked) -> 0.2.19. Tests: 335 pass (34 for the check logic, cooldowns, allow-list and backups; 13 for the file/temp/session code; 13 for usage aggregation and rollover; the watchdog decision table).

## v0.9.3 — One-click GPU Trainer, a 1-2-3 Know my PC, seamless AI providers, a visual guide

- **GPU Trainer, one click.** The idle trainer card now starts with **Set up and start (one click)**. It looks at this PC (a WSL2 distro with
  python3 and CUDA, otherwise a Windows Python), shows a checklist of what it found and what is missing, and for each missing item gives
  plain steps and a command to copy (it never runs an installer, never elevates). When everything is there it writes a small bundled QLoRA job
  (Qwen2.5-0.5B, 16 sample examples, batch 1, checkpoints and resume) to `%LocalAppData%\Windows Toolbox\trainer\default-job`, fills in
  Program / Arguments / Working folder, saves the confirmation fingerprint to Credential Manager, turns on **Run by itself when I am away**
  and starts (or waits for idle). The first run creates a Python virtual environment as you and installs the requirements. The job files are
  checked against their SHA-256 before every start. The existing safety stays: Job object, temperature limit, AC power, no elevation, fingerprint.
  The old manual fields are now under a collapsed **Advanced**.
- **Honest numbers on the Trainer page.** Video memory free/total and whether the default job fits (a 4 GB card fits only a 0.5B QLoRA job); a one-line
  status with a single next action; the idle wait reads "Active now; trains after 10 min away"; step, loss, seconds per step and time left come
  only from the job's own log lines, and the page says so when there are none yet.
- **Know my PC, in three steps.** 1 Get the search model (one button runs `ollama pull nomic-embed-text` as you, with a progress bar; a missing
  Ollama is detected and explained), 2 Choose folders (a native folder picker, Documents and Desktop chips, removable list), 3 Build the index
  (progress, then "Searched 1,234 files; Chat can now answer from them"). File types, include/exclude patterns, size limit and the embedding model are
  under a collapsed **Advanced**. System facts are on and the 15-minute change check is the default.
- **AI providers, nothing to save.** A top card says "You're set up: Chat and agents use Ollama · model", with a model picker that shows each
  model's size and "Recommended for this PC" from your video memory and RAM. Choosing saves at once ("Saved"). A default that cannot answer
  (for example Copilot with only the VS Code helper) moves to the first provider that is ready, also for existing settings. Copilot and
  OpenAI-compatible are under **Optional: add another provider** with one action each (Install Copilot CLI through winget as you, then Sign in;
  endpoint + key stored in Credential Manager, then Test connection). Long paths are under **Details**.
- **How local AI works, as pictures.** A moving diagram of You → app → Ollama → GPU with this PC's real model and video memory, tokens as colour blocks,
  next-token bars, a context-window bar (12,288 tokens), a files → pieces → numbers → nearest match → answer picture, and a training loop with the
  loss going down and what fits on 4 GB. Each section keeps its text under **Show more details**.
- **Readable everywhere.** Text colours of the shared theme were raised (labels, headers, disabled states and checkbox text were too grey), disabled
  controls say why, and the grey fade at the bottom of scrolling pages (egui's scroll-edge fade) is switched off so the last card is never cut off.
- Technical: new `rfd` dependency (Windows only, the native folder dialog), `winget.rs` (installs only the fixed package `GitHub.Copilot`),
  `trainer_setup.rs`, `providers_page.rs`, `ai_visuals.rs`, `assets/trainer-job/`. The Python job and the WSL and winget probes have been unit-tested
  only for their pure parts; they have not yet run on real hardware.

## v0.9.2 — Duplicate apps, a Microsoft Office launcher, and a beginner's guide to local AI

- **Duplicate apps** (Manage): finds programs installed more than once (several versions, 32-bit and 64-bit side by side, a Store copy next to a
  classic one, a per-user copy next to an all-users one) from the three Uninstall registry views and the Store packages of the current user.
  It recommends which copy to keep and why (the one in use, else the newest), with a confidence label, and lets you remove the extras safely.
  Visual C++ redistributables, .NET, Windows SDKs, Python, Java, WebView2, drivers, Office components, system components and anything the running
  Toolbox needs are shown as "kept on purpose" and can never be ticked. Nothing is pre-ticked. A review window lists the exact commands; a
  System Restore point is created first (without one, nothing runs unless you tick an extra box); the program's own uninstaller (or the package
  manager for a Store app) runs one at a time; each item is re-checked right before it runs, its exit code is read, the entry is checked to be gone,
  and an audit log is written to `%LocalAppData%\Windows Toolbox\duplicate-apps-audit.log`. This app deletes no files itself. All-users copies
  need administrator rights, and the page says so before anything starts.
- **Launch** (was Browsers): the browsers plus a Microsoft Office card. It shows only the Office programs that are installed (Word, Excel, PowerPoint,
  Outlook, OneNote, Access, Publisher, Visio, Project, Teams) with the program's own icon, and the Click-to-Run version and update channel. Click to
  launch; a **Safe mode** row uses Microsoft's documented `/safe` switch (only for the programs Microsoft lists); **Recent files** come from Office's own
  recent lists and open only existing local documents.
- **How local AI works** (Automate): a beginner's guide with diagrams and a small "will this model fit in video memory?" calculator, using the models
  on this PC as examples (gemma4, llama3.2:3b, nomic-embed-text, an NVIDIA RTX A2000 Laptop GPU). Chat, Know my PC and the GPU Trainer each have a
  **How this works** button that opens it at the right section. The same text is in `docs/LEARN.md` (2.19).

## v0.9.1 — security review and speed of Know my PC

Fixes: local Ollama calls no longer go through an `HTTP_PROXY` setting. A hostile
line can no longer hang the secret scrubber. Files are re-checked at read time, so a link swapped in after the scan is not followed. `.docx` XML and
entry limits are enforced. File text can no longer leak through a panic message. Earlier file-based answers are not sent to a cloud model without the opt-in.

Suggest fixes is off after file-based answers. *Open* from a citation no longer allows `.csv`, `.tsv` or `.pdf`; more secret shapes and history
files are skipped. Faster: searching 100,000 passages 68 ms to about 13 ms, indexing 3,000 files about 4 to 6 times faster with batched embeddings,
re-indexing changed files much faster (Linux benchmark numbers; details in `docs/CODE_REVIEW.md`).

## v0.9.0 — Know my PC: ask Chat about your own files

A local retrieval index (RAG: retrieval-augmented generation). The facts live in an index next to the model, not inside it.
Nothing is read until you add a folder.

- **Know my PC page**: choose folders (suggestions: Documents, Desktop, Developer; none by default), optional include and
  exclude patterns (`*.md`, `projects/**`), the file types and a size limit. Progress, **Pause / Resume / Stop**,
  "only while I am away", and a scan for changed files every 15 minutes (modified time and size; unchanged files are never
  read or embedded again). The indexer runs at below-normal priority.
- **What is read**: text, Markdown, code, CSV, JSON, logs, HTML (tags removed) and Word `.docx`. **PDF files are
  listed but their text is not read yet** (no pure-Rust PDF reader was small and safe enough; they appear under "left out").
- **Also indexed, as system documents**: this PC's hardware (including the GPU), installed software, services, startup items
  and scheduled tasks, and a CPU/memory/drive overview.
- **Never read, whatever you choose**: `.env`, `*.pem`, `*.key`, `*.pfx`, `id_rsa*`, anything named like a password, secret or
  credential, `.ssh`, browser profiles, `AppData`, password databases, `node_modules`, `.git` and build folders. Links are
  never followed. Files that contain a private key block are skipped, and values after `password` / `token` / `api_key` /
  `secret` (and common token shapes) are blanked *before* anything is chunked or embedded. This is best effort.
- **Embeddings** come from your local Ollama (`/api/embed`, default `nomic-embed-text`). If the model is missing the page
  says so and offers **Download nomic-embed-text** (one click: Ollama's own pull request) or **Copy: ollama pull ...**.
  Nothing is indexed to a cloud service; a non-local Ollama address is refused.
- **Chat: "Use my files"** (switches on once an index exists). The best 6 passages go to the model as fenced, untrusted data
  and it answers with numbered citations `[1]`, `[2]`. Under each answer, **Sources** lists the cited files with **Open**
  (only indexed files of non-executable types such as .md, .txt, .docx, .json) and **Show folder**. A citation number the
  model made up is flagged. With a **cloud** model you are asked first, for this session only, and passages are always redacted.
- The index is one file, `%LocalAppData%\Windows Toolbox\index\index.bin`; **Delete index** removes it (your files are never
  touched). Retrieval is behind `src/knowledge.rs` so later apps can use it (see `docs/ARCHITECTURE.md`); there is no local API yet.
- Limits: at most 100,000 passages and 12 folders; files up to 50 MB (default 5 MB); brute-force search (fast at that size);
  requires Ollama on this PC with an embedding model; the Windows-only parts (folder walk on NTFS, idle detection, thread
  priority, Ollama calls) have not been run on a real Windows PC by the author.

The download package is `WindowsToolbox-v0.9.1-x64.zip`.

## v0.8.3 — review fixes, three Chat helpers, camera preview

- **Explain this** (Processes, Event Logs, Services, Security cards and lines, including startup items): opens Chat
  and answers in plain English what the item is, whether it looks safe and whether to worry. The item's facts are
  sent as fenced, redacted data; local Ollama is the default model.
- **Suggest fixes** (button under an answer): the model may propose only the two allow-listed actions (lower a
  process's priority, restart a non-protected service). Each is checked against the live PC, shown with the model's
  reasoning and added to the approval queue; nothing runs until you approve. Free-form commands never run. (Ending
  a process or disabling a startup item is *not* on the allow-list; that list was deliberately not widened.)
- **Analyze crashes** (Event Logs button and a chat chip): reads 14 days of app crashes (event 1000), hangs (1002),
  blue screens (1001) and unexpected shutdowns (41, 6008), Windows Error Reporting files and the Reliability Monitor
  history, then asks for the likely root cause and next steps. Read-only.
- **Silent speak (Preview)**: an opt-in camera panel in Chat (off by default, red "camera on" indicator, Stop).
  **Nothing is recognised yet**: no visual-speech model is included. Frames stay in memory and never leave the PC.
- Code-review fixes to the v0.8.2 chat and trainer, listed in [`docs/CODE_REVIEW.md`](docs/CODE_REVIEW.md): a user
  Stop no longer auto-restarts, the confirmation is re-verified at Start, a run stops after 60 s without a GPU
  temperature, and local models get 300 s.


## v0.8.2 — friendlier Chat, and the GPU Trainer

Two separate changes.

*Chat with your PC was redesigned and the "no data / no answer" problem was fixed.* In v0.8.1 the page showed a
raw system prompt and, with GitHub Copilot as the default model, often produced no answer at all. On a PC where
`copilot` on the PATH is only the VS Code helper (`...\copilot-shim\copilot.exe`) nothing could answer.

- One simple chat: pick a model from a drop-down (every model that is *ready* is listed, found automatically:
  Ollama models from `/api/tags`, GitHub Copilot if the official CLI is installed, an OpenAI-compatible service if
  configured; each marked **On this PC** or **Cloud**), type a question, press **Ask** (or Enter).
- The app picks the data by keyword (slow → snapshot and top processes, secure → security scan,
  restart/updates → patches, errors → event logs, tasks → scheduled tasks) and shows the answer as a chat bubble
  with a "Thinking…" timer and **Stop**. Follow-up questions keep the conversation. Data choice, the exact text
  sent and redaction live in a collapsed **Details: what data was used** under each answer; the system prompt is
  never shown by default.
- Every failure is a plain-language bubble with a button (**Use local model …**, **Open AI providers**,
  **Copy install command**, **Try again**). The VS Code Copilot helper is detected (never started) and explained:
  `winget install GitHub.Copilot`, restart the app, **Sign in with GitHub**.
- The default model is the first one that is ready (a local Ollama model if Copilot is not). Ollama works with the
  models you really have (`gemma4:latest`, `llama3.2:3b`): the configured name is matched against `/api/tags`, a
  larger context window is requested, thinking is switched off and `<think>…</think>` text is removed.
- **AI providers** starts with **What is ready on this PC** and a one-click **Use this model**; the Agents page
  shows a Ready / Not ready badge for its default model.

*GPU Trainer (new page under Automate).* Live NVIDIA GPU load, temperature, video memory and power (from the
driver's `nvidia-smi.exe`). An **idle trainer** starts a training program you chose when the PC has had no
keyboard or mouse use for N minutes, is on AC power, the GPU is cool and (optionally) the time is inside your hours.
It stops or pauses it when you come back, when the GPU gets too hot, on battery, or outside the hours. It keeps a
log tail and counts GPU hours. A status card also appears on the Agents page. Safety: no shell, shells refused as
the program, you confirm the exact command (tied to a fingerprint in Credential Manager), never runs while the app
is elevated, below-normal priority, a Job object kills the whole process tree.

See
[`docs/SECURITY_REVIEW.md`](docs/SECURITY_REVIEW.md) and `docs/LEARN.md` section 2.14. Limits: the app must be
open (it can be minimised). GPU numbers need an NVIDIA driver. Pausing a program inside WSL only freezes the
Windows side, so use Stop with checkpoints for WSL. "GPU hours" is the wall-clock time the program ran.

The download package is `WindowsToolbox-v0.8.2-x64.zip`.

## v0.8.1 — start-up fix

v0.8.0 crashed the instant it was started on a real Windows 11 PC
(WER exception `0xC0000409` in `ntdll.dll`, fast-fail `FAST_FAIL_GUARD_ICALL_CHECK_FAILURE`).
Control Flow Guard refused an indirect call — almost certainly a function pointer from the OpenGL
driver or a delay-load helper — that was not in the CFG bitmap. Rust's prebuilt standard library
and most third-party crates are not CFG-instrumented, so those checks were not safe to ship.
### What changed in v0.8.1

- Drops `/GUARD:CF`, rustc's `control-flow-guard`, `/CETCOMPAT` and the `/DELAYLOAD` list.
  **ASLR, high-entropy ASLR, DEP, `/GS` and `DependentLoadFlags = 0x800` (this exe's imports come
  from System32 only) stay.** `SetDefaultDllDirectories(System32)` still runs at start-up.
- Opens the window with the **wgpu** renderer (**Direct3D 12 or Vulkan**), not OpenGL. If that
  fails, the app starts a second process with the OpenGL (glow) renderer. Either failure shows a
  message box instead of exiting silently, and writes `%AppData%\Windows Toolbox\crash.log`.
- `--diag` appends start-up steps to `%AppData%\Windows Toolbox\startup.log`.
  `--renderer=glow` or `--renderer=wgpu` forces one backend.

The features in v0.8.0 were unchanged by v0.8.1.

## v0.8.0 — Agents

A new **Automate** group in the sidebar:

- **Agents** – named, scheduled checks (every N minutes, hourly, daily, weekly or manual). Each agent runs
  read-only built-in tools (system snapshot, top processes, security scan, event-log errors of the last 24 h,
  patches and pending reboot, services, flagged scheduled tasks, installed software, health report), sends
  the results with your instructions to a language model, and shows a **summary, severity, recommendations**
  and, only if you allowed it for that agent, **proposed actions** (lower a process's priority, restart a
  non-protected service) that wait in an **approval queue**. Nothing is ever done without your click; there
  is no shell or command tool. Five templates: Daily health check, Weekly security review, High CPU
  investigator, Event log triage, Patch status reminder. Run history with tool outputs, the exact text sent
  and the raw answer; an in-app badge and optional Windows notifications; optional **Run when the app is
  closed** through a user-level Windows scheduled task (`--run-agent <id> --headless`), created only after
  you confirm and removed when you switch it off.
- **Chat with your PC** – ask a question, pick a model; the app picks read-only data and a model answers in a
  chat bubble (what was sent is under *Details*). Redesigned in v0.8.2, see above.
- **AI providers** – **GitHub Copilot** (default, through the official GitHub Copilot CLI and your Copilot
  subscription), **Ollama** (local) or any **OpenAI-compatible** endpoint (OpenAI, Azure OpenAI, Groq,
  LM Studio), with Test connection. Keys and tokens are kept in **Windows Credential Manager**, never in a
  file, a log or a command line. HTTPS is required for anything that is not this PC. Redaction of user and
  PC names, profile paths, e-mail, IP and MAC addresses is on by default for cloud providers.
- See "AI agents: setup" below, `docs/LEARN.md` section 2.13 and the Agents section of
  `docs/SECURITY_REVIEW.md` (threat model: prompt injection, data leaving the PC, secrets, scheduling).

## v0.7.0 — hardening release

Closes most of the risks the v0.6.1 review left open:

- **Signed exe.** Authenticode SHA-256 signature with a trusted timestamp, the public certificate
  (`WindowsToolbox-codesign.cer`) and `SHA256SUMS` in the zip. The certificate is **self-signed**: see
  `docs/BUILD_AND_DEPLOY.md` (signing and SmartScreen) for what that proves and what it does not.
- **No DLL planting at start-up.** Built with MSVC: the loader takes the exe's DLLs from System32 only
  (`DependentLoadFlags`), and every DLL that is not a Windows "known DLL" is loaded on first use, after the
  app has locked its DLL search to System32. ASLR, DEP, and (until v0.8.1) Control Flow Guard and CET.
- **Safer uninstall.** The uninstaller file is locked from the final check until it is running; its real
  path (links and junctions resolved) and its digital signature are checked again on the locked file and
  must match what the dialog showed; a file with an invalid signature is refused. The dialog shows the
  signature status.
- **Current dependencies**: egui 0.38, egui_plot 0.39, sysinfo 0.40, windows 0.62. `cargo audit` is clean
  (no vulnerabilities, no unmaintained crates). The look is unchanged.
- **Fuzz tests** for the event-log, scheduled-task, uninstall-string and URL parsers (220,000 random cases
  per release run). A security-check bug was fixed on the way: a signed program that had been modified
  was reported as "could not check" instead of "invalid signature".

## v0.6.1 — security release

A full security review of the code (`docs/SECURITY_REVIEW.md`: method, findings
table, `cargo audit` / `cargo deny` results, and the risks that remain). Fixes include the following. The browser launcher no
longer trusts HKCU. Uninstall commands are parsed, refused if they point at a shell or network path, and shown in
full (with a warning outside Program Files) before they run. Only http, https and ms-settings addresses can be
opened. Reports carry a Content-Security-Policy and neutralise CSV formulas; the process "same program?" check fails
closed; the security checks never touch network paths; DLL search and heap hardening at start-up.

## v0.6.0

Every page has a **How it works** button (info icon) in its header. It opens a side panel that
explains, in plain English, what the page does, how it talks to Windows, which thread it uses, what needs
admin, and a short engineering concept. A **Guide** entry under Tools shows the architecture, the app
lifecycle, and jumps to each page's explanation, plus a button that opens the full learning page in your
browser. On first launch a small tip points you at the button.

v0.5.1 added the process start-time check, moved process actions and browser icons off the UI thread.
The download package is `WindowsToolbox-v0.9.1-x64.zip`. Font and icon licences are in `LICENSE` and `docs/licenses/`.
