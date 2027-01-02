# Windows smoke checklist (v0.16.2 preview)

Owner-run verification on a real Windows 10/11 PC. Linux CI and `cargo-xwin` cannot close these items. Record build SHA, account type (standard / admin), and pass/fail with a short note.

Build under test: unsigned `procwell.exe` from the PR artifact (verify SHA-256 before running).

Backend harness results (same functions the UI calls) may supplement this list. **GUI steps remain manual for the owner** (chart clicks, Reveal, confirmation focus, Narrator).

## Prep

1. Copy the unsigned exe to a working folder.
2. Confirm SHA-256 matches the PR note.
3. Start as a **standard user** first: `.\procwell.exe`
4. Optional: `.\procwell.exe --diag` and keep `startup.log` if anything fails. For speed marks without a log file, `$env:TOOLBOX_PERF=1; .\procwell.exe` prints the same timing lines on stderr (first frame, sampler refresh, frames per 5 s).
5. Optional local helper (never MCP): `.\procwell.exe --smoke-cmdline <pid>` prints one process command line to stdout and exits.

## A. Process command line (local only)

| # | Steps | Expected |
| --- | --- | --- |
| A1 | Start two copies of the same program with different args, for example `powershell -NoProfile -Command "Start-Sleep 300"` and another with a unique marker in the arguments | Both appear under Processes |
| A2 | Select each process → details → Reveal command line | Markers differ; access-denied text for protected processes such as `csrss` |
| A2b | Start Reveal on A, quickly select B before A finishes | B never shows A's command line |
| A3 | Processes → Export snapshot; open the JSON and Markdown | No command-line fields; markers absent |
| A4 | If MCP is configured, call `snapshot_processes` / process detail tools | Markers absent |
| A5 | Chat or Agents → Preview what will be sent (with a flagged-task fixture if you have one) | No raw task arguments |
| A6 | Optional: `--smoke-cmdline <pid>` for a live and an ended PID | Live prints the line; ended prints `the process has ended` |

## B. Disk usage Open in Explorer

| # | Steps | Expected |
| --- | --- | --- |
| B1 | Disk usage → scan your user folder → select a normal subfolder (or **This folder**) → Open in Explorer | Explorer opens that folder |
| B2 | In sunburst view, click the **second** large segment | Breadcrumb matches that folder, not the first |
| B3 | Select an "N files" or "Other (N items)" row or outer-ring folder segment | No parent folder becomes the action target |
| B4 | Open folder B that has children, then check the action bar | Selection is cleared after drill-in; **This folder** selects B's path (not a child such as B\\Y). Back/Top clear selection |
| B5 | Start a rescan, try to select while it runs, then wait for it to finish | Actions stay disabled while scanning; old selection is not actionable on the new tree |
| B6 | File reveal: real scans aggregate files into "N files" rows. Use a disposable **folder** for Open tests, or a demo build that still shows a file node | Explorer opens/selects the confirmed path (`%WINDIR%\explorer.exe`) |

## C. Move to Recycle Bin (Preview)

Recycle is **off by default**. Enable **Settings → Disk actions → Move to Recycle Bin (Preview)** before this section.

| # | Steps | Expected |
| --- | --- | --- |
| C0 | With Preview off, open Disk usage action bar | No Recycle button (or a note that Preview is off) |
| C1 | Enable Preview; create a disposable folder; scan; select it (or This folder); Move to Recycle Bin (Preview) | Modal confirmation shows the **exact** path; Cancel is available; background clicks do not change the target |
| C2 | Confirm the move | Status says Windows confirmed Recycle Bin placement; folder restores from Explorer |
| C3 | Cancel a confirmation | Nothing moves |
| C4 | Point at a junction or link if you have one | Refused with a clear message (scanner skips junctions; use a path that later becomes a junction if testing identity change) |
| C5 | If available, try a network or removable path | Refused; original untouched |
| C6 | Locked file / oversized item if you can arrange one | Failure or unconfirmed status; no claim of success without Recycle Bin proof |

## D. Nearby unaffected flows

| # | Steps | Expected |
| --- | --- | --- |
| D1 | Dashboard and Memory page still load | No crash |
| D2 | Trust check still lists unsigned items | Unchanged |
| D3 | End a non-critical test process with confirmation | Still works |

## Owner smoke log (fold into PR notes)

### `2f0f25e` — automated checks passed (owner PC)

Real-Windows smoke on head `2f0f25e70b716f8073a86dae86a17b1f8f68e2c6` passed its automated checks: recycle off by default; recycle confirmed by Windows; TOCTOU swap and junction refusals; snapshot and MCP privacy; startup and task argument scans; Explorer for files; MCP long paths; scan-generation selection and outer rings.

Notes from that run (fixed after `2f0f25e`): refusal text said "Disk actions preview" while Settings uses "Move to Recycle Bin (Preview)"; `--smoke-cmdline` without a PID opened the GUI.

### Earlier

Recorded on Windows 11 Enterprise build 26300 (standard user, self-signed build of `4ce9fe9`): backend harness passed command-line isolation (including protected processes), snapshot/MCP absence of 262 real command lines, recycle of a dummy folder into Recycle Bin namespace, junction/UNC/missing/summary refusals, confirmation path, and basic perf. Failures from that run (stale disk index selection, explorer.exe under System32, MCP path truncate at 64, terminating-process status text) were fixed in later heads.

**Heads after `2f0f25e` still need a re-smoke** on the exact SHA before preview approval.

## E. Speed / idle CPU (before–after helper)

Use a release build. Capture stderr or `startup.log`. Baseline on an i7-11370H (v0.16.1 warm): first frame ~367 ms median, dashboard process data ~1,258 ms median, settled idle ~0.8% CPU / ~400 MiB WS, minimised ~0.78% (barely lower — this pass aims to cut that).

| # | Steps | Record |
| --- | --- | --- |
| E1 | `$env:TOOLBOX_PERF='1'; .\procwell.exe` (or `--diag`) | `perf: sampler thread started`, `sampler System::new`, `sampler Toolhelp32`, `sampler system memory`, `sampler sent first snapshot` (before working sets), then `sampler working sets`, `first frame`, `dashboard has process data` (pass 3–4 ~189–209 ms warm; keep under 500 ms); CPU / Disk / Network show `—` with `Measuring…`/`Loading…` until each source is ready (never `Unknown CPU`, Disk `0%`/`No disk found`, or Network `0 B/s` before data); later lines include `sampler refresh processes` / `cpu usage` / `memory` sub-steps |
| E2 | Leave Dashboard focused, idle 30 s | `N frames in 5.0 s` lines — expect a low count (not ~300) |
| E3 | Minimise for 30 s | Frames should nearly stop; sampler ~10 s; CPU below the focused idle figure |
| E4 | Open Processes, wait for signatures | Visible rows leave "checking…" first (well under 5 s); UI stays responsive; full list may fill in batches |
| E5 | Task Manager: Procwell CPU / WS while idle on Dashboard and while minimised | Compare to the previous build on the same PC |

### Testing hazard: closing the process

`Process.CloseMainWindow()` can hit a Winit helper window instead of the egui root viewport; force-killing the process is treated as a crash by the optional watchdog (safe-mode relaunch). Prefer Alt+F4, the window Close button, or ending the task only after the main window has closed. Do not use `CloseMainWindow` alone in automated before/after scripts.

## Sign-off

- Build SHA:
- Windows edition / build:
- Account:
- Result: pass / fail
- Notes / screenshots:

Return this table to the engineering lead before the PR is marked ready for review merge.
