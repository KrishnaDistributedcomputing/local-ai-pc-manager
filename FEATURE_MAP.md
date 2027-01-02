# Procwell feature map

Authoritative inventory of user-facing features (engineering rules, section 8). Update it whenever a feature is
added, removed or materially changed. Current version: 0.16.2.

## Copy reposition, v0.16.2

- User-facing docs and registry text lead with outcomes (what is running, safe cleanup, signatures) instead of AI branding.
- Optional Chat, **Explain this**, agents and **Know my PC** are described once as model-backed features; **AI providers** and **How local AI works** are renamed to **Models** and **How models work** in docs (in-app labels match in the same release).
- Packaging versions bump to 0.16.2.

## Removed Silent speak (camera preview), v0.16.2

- Feature name: Silent speak (Preview).
- Status: removed. The Chat camera panel, `silent.rs` / `silent_win.rs`, Media Foundation capture and related screenshot hooks are gone. Procwell no longer accesses the camera.
- Verification: `python3 tools/check_no_camera.py` and `python3 tools/test_check_no_camera.py` fail if Media Foundation or camera-capture APIs return under `src/`, or if user-visible strings mention the camera again.

## PC-check leftovers, v0.16.2

- Sidebar tagline **Know what's running** wraps on its own row under the Preview pill, with a hover tip for the full wording.
- How it works / Guide panel text is plain language for PC users; `**` and backticks are banned in PageGuide fields (`guide.rs` unit test).
- Guide architecture diagram offsets arrow labels so “checks” and “confirmed actions” do not sit on the lines.
- Narrow windows: sidebar collapses to an icon rail below 900 logical px (tooltips and accessible labels); prose pages scroll vertically only; minimum inner size is 720×520; remembered window sizes are clamped to that minimum.

## Microsoft Store packaging (MSIX), v0.16.2

- Feature name: Microsoft Store / MSIX packaging.
- Purpose: produce an unsigned Store package and `.msixupload` for Partner Center, with Store-safe app gates.
- Entry point: `.github/workflows/msix.yml` (pull requests and manual dispatch only); `tools/build_msix.ps1`; guide in `docs/MICROSOFT_STORE.md`.
- Expected behavior: identity comes from `packaging/msix/identity.json` (PLACEHOLDER until Product identity is pasted). Version is `Cargo.toml` as `x.y.z.0` (0.16.2.0 on this branch). Assets are generated from `assets/icon.png` by `tools/make_msix_assets.py` and committed under `packaging/msix/Assets/`. The AppxManifest targets `Windows.Desktop` (MinVersion 10.0.17763.0), `runFullTrust`, `Executable=procwell.exe`, `EntryPoint=Windows.FullTrustApplication`. CI builds with `--features store`, packs with `makeappx`, uploads `.msix` / `.msixupload` artifacts, and never publishes. Optional test-PFX signing yields a sideload copy only. App data stays under `%AppData%` / `%LocalAppData%\Windows Toolbox` (including `window.txt` from `winplace.rs`). Packaged / `store` builds refuse in-app winget installs of other exes and Task Scheduler registration that pins this exe; crash watchdog defaults off and does not spawn when packaged. No self-updater; exe manifest stays `asInvoker`.
- Acceptance criteria: `makeappx pack` succeeds; `tools/check_signing_hygiene.py` fails if a `.pfx` / `.key` is tracked; `cargo test --features store` covers package-identity gates; WACK absence on hosted runners is documented.
- Verification: `python3 tools/make_msix_assets.py --check`; `python3 tools/check_signing_hygiene.py`; MSIX workflow artifact `procwell-msix-<sha>`.

## Changes in 0.16.0

### Local-only process command line
- Feature name: Process command line (local only).
- Purpose: tell identical process names apart in the Processes details panel without exporting arguments.
- Entry point: Processes → select a process → details panel → Command line (Reveal).
- Expected behavior: fetch on Reveal only into a `LocalCommandLine` value that is never stored on `inspect::Detail`. The worker opens the process, reads `GetProcessTimes` on that same handle, and returns Gone when the creation time is missing or does not match the selection. Access denied, gone, empty and truncated states are explicit. Hide discards the local value. Never present in MCP tools, snapshots, agent/cloud prompts, reports or logs. Startup, scheduled-task and service exporters (security scanner, autoruns, tasks, services Explain this, Know my PC, MCP, snapshot, agent prompts, legacy index) all use one fail-closed sanitizer that returns the private-field newtype `SanitizedProgram`: a full path only when an injectable `ProgramResolver` returns a canonical/normalized existing local file at scan time (env vars expanded first; access-denied still counts; PATH / App Paths only for bare names; WOW64 System32/SysWOW64 and Program Files/(x86) pairs tried). Candidates with `.` / `..` segments or a whitespace-then-argument pattern are redacted even if a lookup would succeed. Startup-folder `.lnk` entries export the shortcut's resolved target through the same canonical resolver (the `.lnk` file name, including spaces and ` - `, is never treated as a command with arguments; shortcut arguments stay local-only). COM handlers stay the `COM` label and are not resolved as commands. A clean single path that is not on disk becomes `<missing program>` plus a safe basename; traversal and other failures are `<unresolved program>` — never raw unresolved text. Prompt/MCP/Know-my-PC builders take `&SanitizedProgram`, not raw command `&str`. Separators are every Unicode whitespace/control (tab, CR/LF, NBSP, U+2000–U+200B, U+3000, bidi marks, …) and must never be deleted during normalisation (`clip_text` / `clean_registry_text` map them to spaces).
- Acceptance criteria: two processes with the same image name and different harmless markers are distinguishable locally after Reveal; a PID reused between selection and read yields Gone; argument markers — including relative backslash and path-shaped ones — are absent from snapshot JSON/Markdown, MCP tool output, agent prompts and Know my PC task lines; `Detail` has no command-line field.
- Verification: unit tests in `cmdline.rs`, `autoruns.rs`, `know_ingest.rs`; MCP/snapshot absence tests; Windows smoke checklist `docs/WINDOWS_SMOKE.md`.

### Disk usage actions
- Feature name: Open in Explorer; Move to Recycle Bin (Preview).
- Purpose: act on a disk finding without leaving Procwell for the first step.
- Entry point: Manage → Disk usage → select a concrete folder (or file node) → action buttons.
- Expected behavior: Selection is path-bound and stamped with the scan generation (rescans and in-flight scans clear it). Drill-in / Back / Top clear selection; **This folder** selects the breadcrumb path. Only the inner sunburst ring is actionable; outer-ring folders and summary rows are not. Open in Explorer opens the confirmed path (`%WINDIR%\explorer.exe` for file reveal) after identity re-check. **Move to Recycle Bin is off by default** (Settings → Move to Recycle Bin (Preview)); when enabled, a modal confirms the exact path. Folder identity (volume serial + file index) is captured during the scan and stored on the node; selection reuses that scan-time identity, and execute re-checks it (plus ancestor reparse points). Recycle uses `IFileOperation` with `FOF_ALLOWUNDO` + `FOFX_RECYCLEONDELETE` + `FOF_NO_CONNECTED_ELEMENTS` from the windows crate / `shellapi.h` (never `FOF_NOCONFIRMATION` / `FOF_NO_UI`); `SHQueryRecycleBinW` / drive-type pre-check refuses before `PerformOperations`; `PreDeleteItem` aborts without `TSF_DELETE_RECYCLE_IF_POSSIBLE` (`0x80`, never the historic wrong `0x1000`); success requires `PostDeleteItem` completed `SUCCEEDED(hrDelete)` (including live folder `COPYENGINE_S_DONT_PROCESS_CHILDREN` `0x00270008`) with a non-null recycled item **and** the same `0x80` bit in `dwFlags` (and a Recycle Bin path when Windows provides one; there is no `COPYENGINE_S_RECYCLED` in the SDK). Missing or mismatched identity fails closed. Junctions, network and removable volumes are refused.
- Acceptance criteria: after opening B, selection is cleared and This folder targets B, not B\\Y; outer-ring "N files" does not select the parent; recycle without scan-time identity is refused; a replaced folder fails identity re-check; recycle success text requires progress-sink confirmation; flag builder keeps recycle-only and connected-elements off.
- Verification: `disk_actions` tests; Windows smoke checklist.

### Documentation drift checks
- Feature name: `tools/check_docs.py`.
- Purpose: fail CI when README/HELP advertise removed features or FEATURE_MAP disk caps disagree with `diskuse.rs`.
- Verification: `python3 tools/check_docs.py` and `python3 tools/test_check_docs.py`.

Deferred in 0.16.0: per-user Startup enable/disable (separate PR); system tray; vendor-agnostic GPU; trusted code signing / winget; PDF text extraction; open-handle enumeration.

## Performance pass (post-0.16.1, draft)

### Idle CPU, sampler cost and first-frame work
- Feature name: Speed and idle-CPU pass.
- Purpose: lower time to first frame, time until Dashboard process data is ready (v0.16.1 PC baseline median ~1.3 s), idle CPU while open or minimised (baseline ~0.8% / barely lower when minimised), working set / exe size, and Processes refresh cost — without changing behaviour, privacy redaction or safety checks.
- Entry point: every page; measurement with `procwell.exe --diag` or `TOOLBOX_PERF=1` (see `docs/WINDOWS_SMOKE.md` section E).
- Expected behavior: the sampler thread starts before session bookkeeping and window creation; the first Windows snapshot is a Toolhelp32 list plus system memory only (no per-PID `OpenProcess` working sets, no PDH CPU init, no sysinfo full process open) — working sets fill on the next send so cold AV scanning cannot delay Dashboard process data; CPU brand, disks and network stay on `—` / `Measuring…` / `Loading…` (neutral bars) until each source has been read (disk "No disk found" only after a completed empty enumeration; network after the first byte delta); CPU% and "Most CPU now" stay off until two `refresh_cpu_usage` samples exist; disks/networks load after the first send; per-PID creation FILETIMEs stay deferred until the Processes page is open (and cached across samples); later process refreshes use memory+CPU only (exe/cmd/cwd/environ/user stay off until a page needs richer fields via existing paths); sampler snapshots are shared with `Arc`; disk kind is not re-queried every sample; page-art textures are decoded lazily per page and downscaled to display size; egui's 60 fps spinner is not used (12 fps paced spinner); while minimised or hidden the UI is not painted and only usage-history work runs on a 10 s wake; `--diag` / `TOOLBOX_PERF` timing is off unless requested; security scan workers start after the first frame; egui `default_fonts` are not bundled (app fonts only); Processes and Software avoid per-frame clone/sort of the full list when data is unchanged; Processes signature checks run off the UI thread in small batches, visible rows first, cached by image path, with bounded parallelism (they must not delay first paint); SanitizedProgram / process-identity fail-closed checks are unchanged (they still run when an action needs them).
- Acceptance criteria: no change to process-identity fail-closed rules, MCP/snapshot redaction, or user-visible copy; unit tests cover creation-stamp merge, disk refresh kind, pace flags, the no-CPU-sample-yet gate, brand/disk/network not-ready placeholders, and visible-first signature ordering; CI green on Linux and Windows; on the measuring PC, Dashboard process data targets under 500 ms (warm median; pass 3–4 measured ~189–209 ms).
- Verification: `cargo test --locked`; on the PC, compare E1–E5 to the v0.16.1 baseline (first frame ~367 ms, dashboard data ~1,258 ms, settled idle ~0.8% CPU / ~400 MiB WS, exe ~26.7 MiB). Watch `--diag` for `sampler thread started`, `sampler System::new`, `sampler sent first snapshot`, `sampler working sets`, `sampler disks/networks init`, and `dashboard has process data`.

## Visual refresh (Fluent palette), v0.16.1

### Windows 11 Fluent colour and density refresh
- Feature name: Fluent theme palette (light / dark).
- Purpose: a calm, dense Windows 11 look from the Claude Design prototype Krishna liked — visual only; no feature or behaviour changes.
- Entry point: every page; Settings → Appearance (Light, Dark, Same as Windows).
- Expected behavior: window background with white or dark cards (~8 px corner radius, 1 px line borders, no heavy shadows). Sidebar on soft with a pick-coloured selected pill and a small accent bar. Slim status bar. Tables with soft headers, line separators, pick selection, hover and right-aligned numbers. Status chips use good / warn / bad on tinted backgrounds (red means danger only). Charts and bars use accent on track. Primary buttons are accent with on-accent text; secondary are card with a ctl border. Appearance keeps Light as the default; Same as Windows follows the host app colour mode.
- Acceptance criteria: colours come from `src/theme.rs` only; `tools/lint_colors.py` fails on new hard-coded `Color32` literals outside that module; WCAG AA contrast tests assert text, mute, status and accent pairs ≥ 4.5 in both themes; checkbox/control borders ≥ 3:1 on card; egui light and dark styles both receive Fluent widget visuals (buttons, ComboBox, checkbox, selection) so light mode does not fall back to stock greys.
- Verification: `cargo test` contrast and widget-visuals tests; `python3 tools/lint_colors.py` and `python3 tools/test_lint_colors.py`; Linux demo screenshots when renderable.
- Typography polish: Segoe UI on Windows when installed (Inter fallback elsewhere); shared type scale (page title, section, body, caption); dashboard subtitle (CPU brand, clock, friendly uptime); insight card copy as short labelled lines; `tools/lint_fonts.py` blocks new hard-coded font sizes outside `src/theme.rs`.

## Changes in 0.15.0

### Page header illustrations and new app icon
- Feature name: Page banners.
- Purpose: make the app rich in graphics, with an illustration for each page and service.
- Entry point: the top of every page that has an illustration; the exe icon and the sidebar logo.
- User journey: open a page from the sidebar; the banner appears above the page content.
- Expected behavior: the banner shows the page illustration with the title, subtitle and page buttons on its empty left side. It scales with the width and keeps the artwork on the right visible. It is 84 pt tall when the visible page height is under 560 pt, 112 pt under 760 pt, and 140 pt otherwise. When the visible height is under 400 pt or the width under 420 pt, the plain header is shown instead. Pages without an imported illustration show the plain header. In light mode the banner uses the illustration card (light fill, dark text); in dark mode it uses a card/soft fill with normal theme text, and the baked `#f3f3f3` illustration background is keyed out to transparency so no bright rectangle or hard edge remains.
- Dependencies: images in `assets/graphics/*.webp`, embedded through the generated `src/graphics_assets.rs`; `tools/import_graphics.py` creates them from the raw PNG files. The illustrations and icon were generated with ChatGPT (GPT-6.3 Astra).
- State transitions: not loaded -> decoding on the background thread -> texture cached. A failed decode falls back to the plain header.
- Error conditions: a corrupt image shows the plain header; an unknown file name in the raw folder is skipped by the import script.
- Acceptance criteria: no decoding at start-up; no extra repaints when idle; banner never covers data in short windows; light and dark themes readable.
- Verification procedure: `cargo test graphics`; Linux preview screenshots (`TOOLBOX_SHOT_DIR`) at 1024x650, 1600x1000 and 1024x380, light and dark; on the PC, `--diag` start-up marks and idle CPU on the Dashboard, screenshots at 1024x650 and maximised.

### Welcome screen, About dialog and spot illustrations
- Feature name: Welcome screen, About dialog, state illustrations.
- Purpose: a friendly first run and clearer empty, loading, error and all-clear states.
- Entry point: welcome screen on first start, and Guide > Show welcome screen; Guide > About Procwell; state cards on the pages listed below.
- Expected behavior: the welcome screen shows once (welcome.txt in the app config folder records that it was closed with Get started or Skip), can be skipped, and closes with Esc. Screenshots skip it unless TOOLBOX_WELCOME=1. The About dialog shows the About illustration when imported, otherwise text only. Spot illustrations appear only when imported; otherwise the previous text-only state is shown.
- Dependencies: welcome-hero, about, empty-search, empty-results, all-clear, loading, error, offline and permission images, imported by `tools/import_graphics.py` into `assets/graphics` and embedded through `EXTRA_ART`.
- Acceptance criteria: missing images never remove existing text; no decoding at start-up.
- Verification procedure: Linux preview with TOOLBOX_WELCOME=1 and TOOLBOX_ABOUT=1; screenshots of loading and empty states.

### How it works illustrations
- Feature name: How it works illustrations.
- Purpose: show what a page does with a picture inside its How it works panel.
- Entry point: How it works button on Dashboard, Processes, Disk usage, Memory, Startup entries, Security, Services, Event Logs, Scheduled Tasks, Network, Self-healing and Chat with your PC; docs/HELP.md section "Pictures in How it works".
- Expected behavior: a 16:9 illustration across the panel width above "What it does". Pages without one show the panel as before. Decoded lazily on the art thread when the panel opens, then cached.
- Dependencies: howto-<page>.png files made with Gemini, imported by `tools/import_graphics.py` to `assets/graphics/howto-<page>.webp` (960x540) and `docs/images/`.
- Acceptance criteria: no decoding at start-up; missing image leaves the panel unchanged.
- Verification procedure: Linux preview screenshot `how-it-works` and panels of the listed pages.

### Review fixes (0.15.0)
- Software, Services, Scheduled Tasks, Startup entries: table minimum column widths reduced so all columns fit at 1024 pt wide.
- Reports: status pills are laid out before the description, so long descriptions wrap instead of running under the pill.
- Page banners: page buttons are on their own row under the banner.
- Resize crash: window sizes reported by the OS are clamped to a safe maximum, so resizing with the About dialog open no longer crashes wgpu; minimize and restore are safe.
- Self-healing: the all-clear state lays out its illustration and text without overlap.

### Settings page
- Feature name: Settings.
- Purpose: one place for Appearance and Text size, which were in the sidebar footer.
- Entry point: Settings (gear icon) near the bottom of the sidebar, above Report a problem.
- Expected behavior: a header banner (reuses the Services illustration, since there is no Settings art yet) and a card with a labelled grid: Appearance (Light, Dark, Same as Windows) and Text size (Small, Default, Large), labels on the left and controls beside them, left-aligned. Choices apply at once and are saved in appearance.txt and text-size.txt, as before. The sidebar footer keeps Report a problem, the Standard user badge and the version.
- Acceptance criteria: a choice saved by an earlier version is shown; changing a choice writes the same file as before.
- Verification procedure: screenshot step "settings" (TOOLBOX_SHOT_ONLY=settings); cargo clippy, cargo test, tools/lint_text.py.

## Changes in 0.14.0

All new pages are read-only and work as a standard user (no admin, no driver).

### Visualize (process bubble map and CPU core heatmap)
- Purpose: see at a glance which programs use memory and CPU.
- Entry point: Sidebar > Monitor > Visualize.
- Expected behavior: one bubble per process for the top 20, 40 or 80 by memory; area grows with memory; colour from blue (idle) through amber to red (busy). Hover shows a tooltip; click opens the process on Processes. Below, one tile per logical core coloured by load, with the percentage.
- State: bubble positions and sizes ease towards new values between samples.
- Errors: "Waiting for process data…" before the first sample.
- Acceptance: bubbles do not overlap; tooltips and clicks work; Light and Dark both readable.
- Verification: viz.rs unit tests (packing, treemap); screenshots on Windows.

### Memory (breakdown and treemap)
- Entry point: Sidebar > Monitor > Memory.
- Expected behavior: stat cards for physical memory, available (cached and free), commit charge and kernel memory; a treemap (physical = in use + available; available = cached + free; in use = top processes by working set + other processes + kernel/shared); a table per process.
- Dependencies: GetPerformanceInfo, GlobalMemoryStatusEx, GetProcessMemoryInfo.
- Errors: processes that cannot be opened are counted as not readable without admin.
- Verification: runtime check on Windows; MCP memory_breakdown.

### Disk usage
- Entry point: Sidebar > Manage > Disk usage. Type a path, Browse, or pick a drive, then Scan.
- Expected behavior: treemap and list of children by size; click a folder to drill in; Back/Top; progress with Stop scan.
- Rules: only plain local folders; links and junctions are never entered; at most 3,000,000 entries; at most 30 children per folder (rest as "Other"); 6 levels kept. The page shows real folder names locally. MCP `disk_usage` redacts personal profile-folder names.
- Errors: missing or non-folder path, link as root.
- Verification: diskuse.rs tests.

### Find file or window
- Entry point: Sidebar > Manage > Find file or window.
- Expected behavior: Restart Manager lists programs using a file; the window picker waits for the next click (the starting click is ignored), ignores clicks on Procwell, Esc cancels.
- Limits: without admin, programs of other users or some services may not be listed for a file.
- Verification: winfind.rs tests; runtime check on Windows.

### Trust check and VirusTotal
- Entry point: Sidebar > Security > Trust check.
- Expected behavior: running programs and startup entries with unsigned or invalid signatures, sorted by concern, with location hints.
- VirusTotal: opt-in; key in Credential Manager (Procwell/virustotal-api-key); sends only the SHA-256 on button press; privacy note shown; turning off deletes the key after confirmation (danger styling).
- Verification: vt.rs and trust.rs tests.

### Live per-process graphs
- Entry point: select a process on Processes; the details panel shows CPU, memory and disk I/O for the last 2 minutes, memory counters and the file SHA-256.

### MCP tools in 0.14.0
- Read-only: memory_breakdown, disk_usage, who_uses_file, trust_check (24 read tools). Action tools unchanged and only with --allow-actions.
- `disk_usage` exports (and every other path-bearing MCP / snapshot / AI rewrite) redact personal profile folders as the **union** of (1) the generic `\Users\` / `\Documents and Settings\` segment rule on every drive and prefix (including `Windows.old`, UNC and `\\?\`) and (2) one catalog from ProfileList `ProfilesDirectory`, every `ProfileImagePath`, `%USERPROFILE%`, and every direct child of each profiles root whether registered or not. Paths are canonicalized once at the redaction entry (`/` and `\` as separators, collapsed repeats, `\\?\` / `\\?\UNC\` kept); then one segment-classification pass protects marker segments (`Users` / `Documents and Settings`) and applies the generic first-non-marker-after-marker-run rule together with the catalog — no string replacement before classification. Personal folders become `<current profile>`, `<profile-1>`, `<profile-2>`, and so on (AI/Redactor free text still uses `<user>`). Public, Default, All Users and Default User stay. Relocated roots such as `D:\Profiles\<name>` are rewritten too. Every exported node **name** is taken from the last segment of that node's already-redacted path (names are never redacted separately). The Disk usage page still shows real names on this PC. Under Linux `TOOLBOX_DEMO=1`, MCP `disk_usage` returns only the simulated sample tree and never scans the real filesystem.
- Snapshot: `memory_breakdown` object, listed in the schema's required fields (may be null).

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
- Appearance: Light is the default (first run, and when nothing is saved). Dark and Same as Windows (follows the Windows app colour mode) can be picked with the Appearance menu on the Settings page (gear icon near the bottom of the sidebar); the choice is saved in %LocalAppData%\Windows Toolbox\appearance.txt.
- Text size: Small (90%), Default (100%) or Large (125%) can be picked with the Text size menu on the Settings page. It zooms the whole UI with egui zoom and is saved in %LocalAppData%\Windows Toolbox\text-size.txt. Ctrl+plus, Ctrl+minus and Ctrl+0 also zoom.
- Text style: labels, headings, table headers and docs follow docs/TEXT_STYLE.md. Sidebar group titles and table headers use sentence or Title case, not capitals. tools/lint_text.py checks this in CI.
- Fix: on a PC with many processes, selecting a process pushed its details below all rows; the list and tree now leave room for the details panel.

Removed:
- GPU Trainer (idle-time training supervisor), its one-click setup, the bundled training job (assets/trainer-job), its page, settings, confirmation secret, Guide entry, screenshots and docs. The GPU usage and temperature readings on the Dashboard and in gpu_status stay.

## Existing features

| Feature | Entry point | Purpose |
| --- | --- | --- |
| Dashboard | Sidebar > Monitor > Dashboard | Live CPU, memory, disk, network and GPU overview, security score, usage note. |
| Processes | Sidebar > Monitor > Processes | Running programs; priority, end, explain, local command line, snapshot export. |
| System Monitor | Sidebar > Monitor > System Monitor | 60-second charts and alerts. |
| Battery | Sidebar > Monitor > Battery | Charge, health, wear, cycles, history. |
| Inventory, Software, Duplicate apps, Patches, Services, Event Logs, Scheduled Tasks | Sidebar > Manage | Inspect and manage the PC; changes ask first. |
| Security, Reports | Sidebar > Security | Read-only security score and saved reports. |
| Agents, Chat with your PC, Know my PC, Models, Self-healing, How models work | Sidebar > Automate | Optional Chat and models; actions wait for approval. |
| Launch | Sidebar > Tools | Start browsers and Office, including safe mode. |
| Guide, Help guide, Feedback | Sidebar | In-app help and feedback. |
| Watchdog and safe mode | Automatic | Relaunch once after a crash; safe mode after repeated crashes. |
| Headless snapshot | procwell.exe --snapshot | JSON and Markdown capture for scripts and agents. |
| MCP server | procwell.exe --mcp | Read-only tools for assistants; actions only with --allow-actions. |
| VS Code extension | vscode-extension/ | Views in VS Code and MCP registration. |
| Appearance | Settings page: Appearance | Light (default), Dark, or Same as Windows (follows Windows). |
| Text size | Settings page: Text size | Small, Default or Large. Saved between runs. |

## New features in detail

### Process tree
- Purpose: see which process started which.
- Entry point: Processes > Tree (List/Tree switch).
- Journey: open Processes, choose Tree, optionally type a filter.
- Expected behavior: parents followed by children, indented; a filter keeps matching processes and their ancestors; cycles and reused parent PIDs are shown as roots. Parent links require full-precision FILETIME creation stamps (child >= parent); missing stamps fail closed.
- Dependencies: parent PIDs from sysinfo; creation times from `GetProcessTimes` (FILETIME) on Windows.
- Errors: none specific; an empty list shows nothing.
- Acceptance: tree order matches parent links; filtering keeps ancestors; same-second-but-earlier children and missing stamps are excluded.
- Verification: unit tests in inspect.rs (build_tree, descendants, 100-ns / missing-stamp cases); runtime check on Windows.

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
- Expected behavior (end tree): the root identity is the user's original selection (pid + image + FILETIME) and is never refreshed. Membership uses one process enumeration (pid + ppid + image together; Toolhelp on Windows). The root is opened to verify the selection; each child is opened once for creation and included only when its snapshot ppid equals a verified member, the open image matches the snapshot image, and creation >= parent creation. On mismatch of the root it aborts with "the process has ended" and lists nothing. Confirm list and execute use that immutable snapshot. On execute, each member is reopened by pid and terminated only when the fresh handle matches the stored record. New children after dialog open are never auto-included; mismatches are skipped and reported.
- Errors: protected processes are refused; access denied shows "access denied (needs admin)"; a PID reused by another program is refused by the identity check; protected children in a tree are skipped.
- MCP: suspend_process, resume_process, end_process_tree only with --allow-actions and confirmation; end_process_tree freezes the same identity snapshot on the confirmation token.
- Verification: MCP tests v012_process_actions_*; `end_tree_skips_pid_reuse`, `end_tree_skips_mismatched_image`, `end_tree_never_auto_includes_a_new_child`, `end_tree_aborts_when_root_pid_reused_between_selection_and_dialog`, `end_tree_excludes_child_when_pid_reused_between_enumeration_and_open`; runtime check on Windows.

### Snapshot schema version 2
- Entry point: Processes > Export snapshot, procwell.exe --snapshot, MCP snapshot_processes.
- Expected behavior: schema_version 2; each process has signature; network_endpoints and startup_entries are included; redacted; no command lines.
- Verification: snapshot tests against docs/snapshot.schema.json.

## Design (Fluent refresh)

- Windows 11 Fluent light theme (default): window bg #eff2f6, white cards (#ffffff) with 1 px #dde2e8 borders and ~8 px corners, no heavy shadows; accent #005fb8 with on-accent #ffffff. Dark and Same as Windows remain options (dark tokens in `src/theme.rs`).
- Soft fills (#f6f8fa / dark #232629) for sidebar and table headers; selected rows and nav use pick (#dfecf9 / #1f4058).
- Status chips: good #0b6a3c on tinted good bg, warn #8a4b00 on #fff1d6, bad #b3261e on #fdeaea (red = danger only).
- Dashboard stat cards (big number, progress bar, trend line) and a Quick actions row linking to Processes, Network, Startup entries, Security and Reports.
- Sidebar: pick-coloured selected pill plus a small accent bar; AI, Tools and Help groups fold (click the heading); a group opens when one of its pages is shown.
- End process and End process tree are red outlined danger buttons and still ask for confirmation.
- Fonts and icons unchanged: Inter (OFL), JetBrains Mono (OFL), Phosphor (MIT). Text stays sans-serif 14–16 px, left-aligned, no ALL CAPS (docs/TEXT_STYLE.md).
