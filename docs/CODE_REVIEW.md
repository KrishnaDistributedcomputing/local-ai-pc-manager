# Code review: Procwell (then Windows Toolbox) v0.4.0, fixed in v0.5.0 and v0.5.1

> *Procwell* is the current name; it was called *Process Manager*, before that *Local AI PC Manager*, and before that *Windows Toolbox*. The data folders under %AppData% and %LocalAppData% keep the old name "Windows Toolbox", so settings carry over.

**Scope.** I reviewed the whole v0.4.0 codebase (about 3,850 lines of Rust) before adding any v0.5 features. The review covered:

- correctness
- Win32 API safety: handles, `unsafe` blocks, error handling
- threading and performance
- security: process spawning, injection, privileges
- maintainability

**Line numbers.** File:line references point to the current source (v0.5.1). Where a line moved, earlier locations are given too.

**Severity scale**

| Severity | Meaning |
|---|---|
| High | Wrong results or hangs in normal use |
| Medium | A real risk, but it needs an unusual situation |
| Low | Robustness or hygiene |
| Info | Noted; no change needed |

## Summary

| # | Severity | Area | Finding | Status |
|---|---|---|---|---|
| 1 | High | Correctness / hang | Helper programs could stall until timeout when their output filled the pipe | **Fixed** |
| 2 | Medium | Performance | Process / disk / network sampling ran on the UI thread every 2 s | **Fixed** |
| 3 | Medium | Safety | End process / priority acted on a PID that may have been reused | **Fixed** (name in v0.5.0; start time + worker thread in v0.5.1) |
| 4 | Medium | Security | Browser address field allowed argument injection (`--flag=...`) | **Fixed** |
| 5 | Low | Security | `%SystemRoot%` taken from the environment to build system program paths | **Fixed** |
| 6 | Low | Security | `open_action` would run any `*.exe` name under System32 it was given | **Fixed** (allow-list shape check) |
| 7 | Low | Correctness | Registry strings longer than 4 KB were silently treated as missing | **Fixed** |
| 8 | Low | Win32 safety | Registry and process handles were closed by hand on every path | **Fixed** (RAII guards) |
| 9 | Low | Memory safety | TCP table walk trusted `dwNumEntries` without bounding it to the buffer | **Fixed** |
| 10 | Low | Performance | Security scan started 11 threads at once (3-4 PowerShell instances) | **Fixed** (pool of 4) |
| 11 | Low | Correctness | Alerts list could grow without bound | **Fixed** (cap 50) |
| 12 | Low | Defence in depth | End-process confirmation did not re-check protection at click time | **Fixed** |
| 13 | Low | Preview only | Linux preview showed times in UTC | **Fixed** |
| 14 | Low | Performance | Browser icons are extracted on the UI thread the first time Browsers opens | **Fixed** in v0.5.1 |
| 15 | Info | Security | PowerShell runs with `-ExecutionPolicy Bypass` | No change: scripts are constants |
| 16 | Info | Maintainability | Large page files; Windows-only code had no unit tests | Partly addressed |

## Details

### 1. Pipe deadlock in `run_hidden` (High, fixed)
**Where:** `src/cmd.rs:22`. In v0.4.0 it was `src/sec_win.rs:136`.

**Problem:** the helper waited for the child to exit and only *then* read stdout and stderr. Windows anonymous pipes buffer a few KB. A program that prints more than that blocks on write, so it never exits. The check then failed with "timed out" after 20-30 s. The security checks print little, so this rarely showed up. `wevtutil` and `schtasks` print megabytes and would always have hit it.

**Fix:** stdout and stderr are drained on their own threads while the parent waits. After a timeout the child is killed and also reaped. UTF-16 output (with a BOM) is decoded properly. The helper moved to `cmd.rs` and is shared by all pages.

### 2. Sampling on the UI thread (Medium, fixed)
**Where:** `src/procs.rs:228`, `Sampler::spawn`. In v0.4.0 it was `App::refresh` in `main.rs`.

**Problem:** every 2 s, `update()` called sysinfo to refresh all processes (with disk usage), all disks and all network adapters. On a busy PC, or one with a slow or disconnected network drive, this takes tens to hundreds of milliseconds. The window freezes for that long.

**Fix:** a dedicated `sampler` thread owns sysinfo and sends a `Stats` snapshot over a channel. The UI only swaps in the newest snapshot and runs the cheap alert logic. `wake()` asks for an immediate sample, for example after ending a process.

### 3. PID reuse on End process / Set priority (Medium, fixed)
**Where:** `src/procs.rs:488`, `open_checked`.

**Problem:** a PID was chosen in the table and acted on later, after a confirmation dialog. Windows reuses PIDs, so in the meantime the number could belong to a different program.

**Fix (v0.5.0):** after `OpenProcess`, the app reads the image name with `QueryFullProcessImageNameW`. If it no longer matches the selected process name, nothing is done and the user is told. The process handle is now closed by a `Drop` guard.

**Strengthened in v0.5.1:** when you select a process, the app also captures its `GetProcessTimes` creation time (a FILETIME). At action time, `open_checked` compares both the name and that creation time with the just-opened handle (`identity_matches` in `src/procs.rs`, unit-tested). A recycled PID that happens to run a program of the same name is therefore rejected too. End-process and set-priority now run on a worker thread (`Ops`, same pattern as services and tasks), so a slow or stuck kernel call cannot freeze the window; the status bar shows "Ending …" / "Changing priority of …" and is updated when the worker finishes.

### 4. Browser argument injection (Medium, fixed)
**Where:** `src/browsers.rs:34`, `normalize_url`.

**Problem:** the address box text went to the browser as its first argument. Anything containing `://` passed through unchanged, so `--gpu-launcher=calc://x` was accepted. Chromium-based browsers read that as a command-line switch, and some switches run programs.

**Fix:** the address is rejected if it:
- starts with `-` or `/`
- contains whitespace, quotes or control characters
- uses any scheme other than http, https, `file:///` or `about:`

Bare hosts still get `https://`. Unit tests cover these cases.

### 5. `%SystemRoot%` from the environment (Low, fixed)
**Where:** `src/cmd.rs:75`.

**Problem:** paths such as `C:\Windows\System32\manage-bde.exe` were built from the `SystemRoot` environment variable. A parent process can set that variable to anything.

**Fix:** the path now comes from `GetSystemWindowsDirectoryW`, and every helper program is started from that absolute path.

### 6. `open_action` accepted arbitrary names (Low, fixed)
**Where:** `src/sec_win.rs:119`.

**Problem:** only constant URIs reach this function today. Even so, anything ending in `.exe` was run from System32.

**Fix:** input containing `\`, `/`, `"` or `..` is now ignored.

### 7. Long registry strings dropped (Low, fixed)
**Where:** `src/winreg.rs:57`.

**Problem:** values longer than the 2,048-character buffer returned `ERROR_MORE_DATA`, which was treated as "missing". Long Run-key command lines and uninstall strings exist in practice.

**Fix:** the read is retried with the size the API reports.

### 8. Manual handle closing (Low, fixed)
**Where:** `src/winreg.rs:110`, `Key`; `src/procs.rs`, `Proc`; `src/manage_win.rs`, `Sc`.

**Problem:** every path closed its handles explicitly. There were no leaks, but any early `return` or `?` added later would have leaked a handle.

**Fix:** registry keys, process handles and new Service Control Manager handles are wrapped in guards that close them on `Drop`. The value-name buffer is also allocated once per key instead of once per value (32 KB each).

### 9. Unbounded TCP table walk (Low, fixed)
**Where:** `src/sec_win.rs:340`.

**Problem:** rows were read up to `dwNumEntries` with raw pointer arithmetic, and that count was not checked against the buffer.

**Fix:** the count is now limited to what fits in the buffer. The API is trusted, but the `unsafe` read can no longer go out of bounds even if the count is wrong.

### 10. Scan thread burst (Low, fixed)
**Where:** `src/security.rs:103`.

**Problem:** every rescan started 11 threads at once, including 3-4 PowerShell instances. That spikes CPU just when the user is looking at the app.

**Fix:** a worker pool of 4 takes checks from a shared counter. Workers stop early if the window has gone.

### 11. Unbounded alerts list (Low, fixed)
**Where:** `src/procs.rs:151`.

**Problem:** alerts for processes that had exited stayed in the list forever.

**Fix:** the list is capped at the 50 newest alerts.

### 12. Protection re-check (Low, fixed)
**Where:** `src/pages.rs:421`.

**Fix:** the confirmation dialog now re-checks the protected-process list when you click "End process", not only when the dialog opens.

### 13. Linux preview clock (Low, fixed)
**Where:** `src/cmd.rs:166`, `src/procs.rs:543`.

**Problem:** the Linux preview showed times in UTC.

**Fix:** it now uses the local offset from `date +%z`. This affects screenshots only. The Windows build uses `GetLocalTime`.

### 14. Icon extraction on the UI thread (Low, fixed in v0.5.1)
**Where:** `src/browsers.rs::load_icons`, `src/main.rs::start_icon_load` / `poll_icons`.

**Problem:** four `PrivateExtractIconsW` calls ran on the UI thread the first time the Browsers page opened.

**Fix:** icons are extracted on a worker thread at startup and on Rescan. The UI thread only turns the finished pixels into textures when the result arrives. Until then the tiles show the fallback badge.

### 15. PowerShell `-ExecutionPolicy Bypass` (Info)
**Where:** `src/sec_win.rs:143`.

**Assessment:** every script passed to PowerShell is a compile-time constant. No user, registry or process data is put into a script, so there is no injection path. The flag only stops a local policy from blocking the read-only queries.

### 16. Maintainability (Info, partly addressed)
- **Shared helpers:** process spawning and time helpers are now shared in `cmd.rs` instead of being private to `sec_win.rs`.
- **New unit tests:** parsers and validators are pure functions with tests:
  - URL validation
  - date conversion
  - `schtasks` CSV parsing
  - event XML parsing
  - report HTML/CSV escaping
  - MSI uninstall-string parsing
- **Test coverage gap:** the MSI parsing test is Windows-only. Tests cannot run on the Windows target here because there is no Windows or wine in the build environment.
- **Large files:** `pages.rs` and `manage_pages.rs` are long, but each function is one page. A future refactor could split them into one file per page.

## Checked and found OK
- **GDI:** `icon_to_rgba` releases the DC and deletes both icon bitmaps on every path. `DestroyIcon` always runs.
- **`unsafe` blocks:** every `unsafe` block has a `SAFETY` comment. Buffers are sized before Win32 calls. All strings passed to Win32 are NUL-terminated `Vec<u16>` values that outlive the call.
- **Signature checks:** `WinVerifyTrust` always gets its matching `WTD_STATEACTION_CLOSE` call.
- **Panics:**
  - check threads use `catch_unwind`, so one failing check cannot crash the app
  - the new background jobs and actions use `catch_unwind` too
  - `panic = "unwind"` is kept in the release profile so this works
- **Privileges:** the app runs `asInvoker`. It never asks for elevation on its own; only the Windows uninstaller you choose can raise a UAC prompt. Access-denied errors become "run as administrator" messages.

## Rules applied to the new v0.5 code
- **Starting programs:**
  - no shell (`cmd.exe` or PowerShell strings) for anything that includes data
  - programs are started by absolute System32 path, with an argument array, `CREATE_NO_WINDOW`, closed stdin and a timeout
- **Off the UI thread:** every load and every action runs on a worker thread.
- **Uninstall:**
  - MSI entries are rebuilt as `msiexec.exe /x {GUID}` after the GUID's format is checked
  - other entries must name an existing absolute `.exe`
  - the program is launched with `ShellExecuteW`, so there is no shell parsing and Windows shows the normal UAC prompt
- **Services and tasks:**
  - protected services cannot be started, stopped or reconfigured; the UI blocks it and `manage_win.rs` checks again
  - task names are passed to `schtasks` as a separate argument and must start with `\` and contain no quotes
  - the event-log query string contains only constants and numbers
- **Reports:**
  - every HTML value is escaped
  - CSV cells are quoted, and cells starting with `= + - @` get a leading `'` so spreadsheets do not run them as formulas

---

# Review of v0.8.2 (Chat redesign and GPU Idle Trainer), fixed in v0.8.3

**Scope.** A second pair of eyes on what changed in v0.8.2: `agents_page.rs`, `chat_page.rs`, the Ollama and Copilot detection in `llm.rs`
(shim detection, `<think>` stripping, timeouts, Stop), and the GPU Idle Trainer (`gpu.rs`, `trainer.rs`, `trainer_sys.rs`, `trainer_page.rs`):
`nvidia-smi` parsing, the idle / AC / temperature / window logic, the Job object and tree kill, suspend and resume, the elevation refusal, the
Credential Manager fingerprint, config handling and the log tail. I looked for correctness bugs, races, thread leaks, UI-thread blocking,
panics on real input, Windows API misuse, command injection, PATH hijacking of `nvidia-smi` / `wsl` / `ollama` / `copilot`, TOCTOU on the
fingerprint, prompt injection, secrets in logs, and anything that would leave Chat showing nothing. Line numbers are for v0.8.3.

| # | Severity | Where | Finding | Status |
|---|---|---|---|---|
| R1 | Medium | `trainer.rs:770-777` | Pressing **Stop** ended the run but cleared the hold, so the trainer started again the next time you stepped away. Stop did not mean stop. | **Fixed**: a user Stop sets `hold`; only Start now runs it again. |
| R2 | Medium | `trainer.rs:808` | Start checked the cached "confirmed" flag but not the stored fingerprint at that moment, so a command changed after the page loaded (config edit, another instance) could start under an old confirmation. | **Fixed**: `is_confirmed(&cfg)` is evaluated at Start, against the in-memory config that is actually launched. |
| R3 | Medium | `trainer.rs:43, 354, 768` | When `nvidia-smi` failed or timed out under full GPU load (common), the temperature became unknown and the run carried on with the heat limit blind. | **Fixed**: after 60 s without a temperature a run that started with a readable GPU is stopped (pure `temp_blind`, tested). |
| R4 | Medium | `llm.rs:524` | The local-model timeout (180 s) was shorter than a first answer from a 7B model on a CPU-only PC (model load plus generation), which shows up as "no answer". | **Fixed**: at least 300 s. |
| R5 | Low | `chat_page.rs:464` (`chat_poll`) | The answer is collected only while the Chat page is on screen; if you switch pages the result waits (no loss, no spinner on the other page). | Not fixed: by design; the answer appears when you return. |
| R6 | Low | `chat_page.rs:387` | Every frame clones the whole message list (including Details text). Fine at chat sizes (hundreds of KB at most); would matter for very long conversations. | Not fixed. |
| R7 | Low | `chat_page.rs` Stop | Stop drops the job but cannot cancel an in-flight HTTP request or CLI run; a local model keeps working until done. Documented. | Not fixed (no cancel API in the blocking client). |
| R8 | Low | `llm.rs:122` | Any local program can listen on `localhost:11434` and answer as "Ollama". It would only see the (redacted-by-default for cloud, not for local) prompt you asked it. | Not fixed; inherent to a localhost service. The data is shown under Details. |
| R9 | Low | `trainer_sys.rs:193-209` | The Job process-id list is capped at 256, so a training tree with more processes is only partly suspended by Pause (Stop still ends the whole Job). | Not fixed; documented. |
| R10 | Low | `trainer.rs` log | `train.log` stores the program's output as is; a training script that prints secrets writes them to disk (capped at 5 MB, owner-only folder). | Not fixed; noted in the UI help. |
| R11 | Low | `trainer.rs` spawn | A child created in the few ms between `CreateProcess` and assignment to the Job could escape it. | Not fixed; would need `CREATE_SUSPENDED` plus resume (not testable here). |
| R12 | Low | `llm.rs:404` | An unclosed `<think>` leaves an empty answer, which becomes the visible "empty answer" error with Try again. | Not fixed; the failure is visible and recoverable. |
| R13 | Info | all | Checked and fine: worker panics become `Err` (no stuck spinner); `ollama`, `wsl`, `nvidia-smi`, `copilot` are never run from the PATH (absolute, checked locations only); handle and Job drop order; the config lives in memory so file edits cannot change what runs; the fingerprint is compared with the exact command being spawned; the elevation refusal stops a run too; no token or key appears in logs or error text. | n/a |

**Not covered.** Everything Windows-only (Job object, `NtSuspendProcess`, `GetLastInputInfo`, Credential Manager) was reviewed by reading and
compiles for the MSVC target, but has not run on a real PC.

---

# Review notes for the v0.8.3 additions

Written while adding them, not afterwards. One real bug was found by a new test and fixed before release: the **Explain this** question
contained the (clipped) item name in the trusted part of the prompt, which would let a hostile process name carry instructions (now fixed and
asserted in `explain::tests::explained_items_are_fenced_and_redacted_like_any_data`). The approval path for Chat proposals needed one change
(`agents_page.rs`): the Approve button looked the allow-list up from a saved agent, and Chat has none, so the reserved id `@chat` maps to the two
allowed actions (the id cannot be a saved agent id). Known limits: the camera code has not run on real hardware; there is no visual-speech
model; fix suggestions only cover `lower_priority` and `restart_service`.

# Review notes for the v0.9.0 additions (Know my PC)

Written while adding them. Decisions: one flat `index.bin` with brute-force cosine instead of SQLite (no bundled C code, exact results, fine up to the 100,000-passage cap); PDF skipped on purpose with a visible count (the pure-Rust extractors are large and can hang on odd files); `.docx` through a 100-line zip reader plus `miniz_oxide`'s limited inflate; the folder box is a text field, not a native dialog (no new dependency). The test helper that builds .docx fixtures first had a wrong central-directory offset (the reader was right, the fixture was wrong). `gate` (pause, stop, idle) is called inside the folder walk as well as between files, so Stop is quick on huge trees. Known limits: secret scrubbing is best effort; the Windows-only parts have not run on a real PC; `index.bin` is saved whole (fine at this size, not for millions of chunks); an automatic rescan resets the "this run" counters shown on the page.

# Review and speed work for v0.9.1

**Method.** Measure first, then change. `src/bench_tests.rs` holds ignored benchmarks (`cargo test bench_ -- --ignored --nocapture --test-threads=1`). All numbers are from the Linux build on a shared 8-core box (a release-like profile without LTO), with a fake embedder (768-dimension vectors; "simulated" adds 8 ms per call and 0.3 ms per text to imitate a local Ollama). They show the shape of the change, not what a Windows PC will do. Some runs vary by 10 to 30% on a shared box; ranges are given where I saw them.

| What | Before (v0.9.0) | After (v0.9.1) |
|---|---|---|
| Search, 100,000 passages x 768 | 68.2 ms | 12.6 to 13.1 ms (unrolled dot product 39.0 ms, then a scan on up to 4 threads) |
| Search, 20,000 passages | 9.1 ms | 1.6 to 2.0 ms |
| Index 3,000 files / 38 MB, instant embedder | 1,688 ms (3,000 embed calls) | 267 ms (441 calls) |
| Same, simulated embedder | 30,554 ms | 8,431 ms (445 calls) |
| Re-index after 300 of 3,000 files changed, instant | 6,304 ms | 45 ms |
| Same, simulated embedder | 8,577 ms | 966 ms (50 calls) |
| Secret scrubbing, 5 MB of ordinary prose (no `:` or `=`) | 91 ms | 26 ms |
| Scrub stage over the 3,000-file corpus (mixed text and JSON) | 647 ms | 191 ms |
| One 360 KB line of `token ` | 15,946 ms | 1 ms (4 ms when the line has a colon) |
| Index file: serialise / load from disk | 449 / 358 ms | about 290 to 350 / 265 to 297 ms (disk and fsync bound; saving to disk about 500 to 590 ms in both) |
| Chat, per-frame copy of 30 answers | 0.13 ms | removed (small) |

**What changed and why.**
- *Search*: the dot product uses eight independent accumulators (the compiler can then vectorise it); above 20,000 passages the scan is split over up to four threads and the partial top-k lists are merged (exact result, tested against the serial scan). Search is memory-bandwidth bound, which is why the thread gain stops around 4.
- *Indexing*: a pipeline. Three reader threads (below-normal priority, a 192 MiB memory budget) read, check, extract and scrub files while the indexer thread embeds. Passages from several files are pooled into `/api/embed` array requests (up to 64 texts). The old code made one call per file and removed replaced documents one by one (each removal moved the whole vector array); removal is now batched with one remap. Unchanged files are recognised by modified time and size before any read; an unchanged hash only refreshes the record.
- *Scrubbing*: the keyword search is cached per keyword (linear time) and skipped on lines that have no `:`, `=`, `--` or "bearer"; the token-shape pass scans bytes. A first linear-time rewrite was about 25% slower on ordinary text than v0.9.0; the line pre-check removed that and more.
- *Index file*: streamed read and write, no copy of the passage list, no save when nothing changed.
- *Start-up*: browser detection moved to the icon worker thread. Start-up on Linux preview is under 1 ms in `App::new`, so there was nothing to measure there; `--diag` now logs `App::new: <step> N ms` per step in `startup.log` so a Windows start-up can be measured. No Windows gain is claimed.

**Looked at and left alone (measured or reasoned).** Tables already use `body.rows`; Scan, Sampler and Manage are already background or lazy; the sampler stays at 2 s; the release profile already was `opt-level=3`, fat LTO, one codegen unit, `strip`, panic unchanged. A heap for top-k: with k = 24 and a score threshold, insertions are rare, so a heap would not help. f16/i8 vectors, memory mapping: not simple enough for the gain; not done.

**Review notes.** The security findings are in `docs/SECURITY_REVIEW.md` (K1 to K14). A helper that returned early broke the old "embedding errors keep earlier files" test once files were pooled; the test now uses 70 files and a failing second call. A forgotten `hash64` in the first benchmark inflated the "before" numbers; fixed and re-measured before recording any.


# Review notes for the v0.9.2 additions (Duplicate apps, Office launcher, How local AI works)

**Design choice: logic first.** `dupes.rs` holds every decision (grouping, protection, recommendation, selection, plan, re-check, run order) behind a small `Backend` trait. The Windows side (`dupes_win.rs`) and a Linux demo (`dupes_demo.rs`) implement the trait, and the run/review code is tested with a fake backend, so the dangerous flow (restore point, admin gate, stop on first failure, re-check, verify, audit) runs in the test suite on Linux. The same idea was used for `office.rs`: all the rules about what may be launched are pure functions; `native` only reads the registry.

**Reused, not rewritten.** Uninstall command planning, the locked-file launcher and the confirmation pattern come from the Software page. `launch_uninstaller` now wraps `launch_uninstaller_wait`, which also returns the exit code.

**Things found while testing.** `safety::split_program` takes the program up to the first `.exe`, so an *unquoted* `C:\Program Files\A\uninstall.exe:stream.exe` is accepted with the stream text as an argument; the quoted form is refused. This was already how the Software page behaved and is not exploitable there (the file lock and image check run on the real path), but the test now pins the behaviour. Two tests were too lax (an `||` fallback hid a missing restart case) and were tightened. Dead-code and complexity lints on Linux and MSVC were fixed (a type alias for the fake backend's hooks, a C-string literal for `GetProcAddress`).

**Known limits.** The Windows-only parts compile and are clippy-clean for `x86_64-pc-windows-msvc` but have not run on Windows. The Linux preview shows demo data. The how-local-ai page quotes the app's real constants and has a test that fails if they change.

**Checks.** `cargo test`, `cargo test fuzz_` (and 20,000 cases per property in release), `cargo clippy --all-targets -- -D warnings` on Linux and MSVC, `cargo audit`, `cargo deny check`, `tools/check_pe.py` (no CFG, import list reviewed).

# Speed and idle-CPU review (post-0.16.1)

**Method.** Ranked hot-path audit, then safe changes only (no behaviour, privacy or safety edits; no user-facing copy). Measurement on Windows is owner-side via `--diag` / `TOOLBOX_PERF=1` (see `docs/WINDOWS_SMOKE.md` section E). Linux numbers below are compile/test only unless marked.

## Windows PC baseline (v0.16.1, i7-11370H, warm)

| Metric | Value |
| --- | --- |
| First frame (`--diag`) | median 367 ms (219 / 511 / 367) |
| Dashboard process data ready | median 1,258 ms — slowest user-visible step |
| Fresh idle 60 s then settled | ~3.5% avg then ~0.8% CPU; ~403 MiB WS / 313 MiB private |
| Minimised | ~0.78% CPU (barely lower than settled idle) |
| Long-running Dashboard | 0.23% CPU, 219 MiB WS |
| Exe | 26.7 MiB |

## Ranked findings (before this pass)

| Rank | Finding | Expected impact |
| --- | --- | --- |
| 1 | Every sample (including the first) called `creation_time` → `OpenProcess` for every PID | Dominates “dashboard has process data” (~1.3 s) |
| 2 | Minimised window still painted and kept heal/usage timers | Minimised CPU ≈ focused idle |
| 3 | `ui.spinner()` requested ~60 fps while loading | Idle CPU spikes on Processes / Disk / Network loads |
| 4 | Frame-rate Mutex and `diag` stderr ran even without `--diag` | Constant per-frame cost |
| 5 | Deep `Stats` clone; Processes/Software rebuilt views every frame | Alloc churn |
| 6 | `DiskRefreshKind::everything()` every sample; security scan in `App::new` | Extra start-up / sample work |
| 7 | egui `default_fonts` bundled beside Inter/Phosphor | Exe / working-set size |
| — | `panic = "abort"`; `CloseMainWindow` vs Winit helper | abort unsafe; document close hazard |

## What changed

| Change | Expected effect |
| --- | --- |
| Defer creation FILETIMEs until Processes is open; cache survivors; lighter `creation_time` | Much faster first Dashboard snapshot; fewer opens later |
| Skip painting + most timers while minimised; `App::logic` for hidden | Minimised CPU should fall below focused idle |
| `Arc<Stats>` sampler handoff | Less clone traffic |
| Paced `theme::spinner`; gate `--diag` / `TOOLBOX_PERF` | Lower load/idle overhead |
| Lighter disk refresh; defer `Scan::start` to first frame | Less start-up contention |
| Processes/Software view caches | Less per-frame work |
| Drop eframe `default_fonts` | Smaller exe (app fonts remain) |
| Document `CloseMainWindow` / watchdog hazard | Safer before/after scripts |

## Second pass (after PC measure of first head)

PC at `4ffb9a2`: first frame ~203 ms (−5%), idle/minimised better, but Dashboard process data ~936 ms (+10% vs v0.16.1's 851). First sampler refresh itself was only ~150–300 ms and ended near the Dashboard-ready mark, so ~650–750 ms after launch (mostly after first frame) was spent *before* that refresh began.

| Rank | Finding | Fix in this head |
| --- | --- | --- |
| 1 | `Engine::new` built disks (`DiskRefreshKind::everything()`) and networks before the first process list | First snapshot is processes/CPU/memory only; disks/networks init after the first send |
| 2 | Sampler started only after `session_begin` | `spawn_early` runs before session bookkeeping so it races the window |
| 3 | Fixed 300 ms sleep before the second refresh, with no mark for sampler start | Short CPU floor (100 ms, overlapped with IO init); `--diag` marks for thread start, Engine::new, first send, disks/networks init, refresh start |
| 4 | Page art decoded at full 1536×512 (~3 MiB RGBA each) | Downscale on decode to ≤1024×540; still lazy per page |

## Third pass (after PC measure of `f84006f`)

PC at `f84006f`: Dashboard data still ~978 ms. New marks showed `System::new + cpu` ~500–566 ms and the first process refresh ~360–760 ms; disks/networks were only 6–37 ms.

| Rank | Finding | Fix in this head |
| --- | --- | --- |
| 1 | `refresh_cpu_all()` opened PDH / CPU usage before the first send | Empty `System::new()` only; CPU brand via `CpuRefreshKind::nothing()` after the first send; CPU% on the next tick; UI shows "—" until `cpu_ready` |
| 2 | sysinfo's first process pass still `OpenProcess`+`GetProcessTimes` per PID | First snapshot from Toolhelp32 + working-set reads; later refreshes stay memory+CPU only (no exe/cmd/cwd/environ/user) |
| 3 | Coarse refresh timing | `--diag` sub-steps: Toolhelp32, system memory, working sets, refresh processes / cpu usage / memory / disks / networks / build rows |

**Left alone.** Release profile already `opt-level=3`, fat LTO, `codegen-units=1`, `strip`; `panic` unchanged. AI visuals 33 ms only on that page. Signature auto-check on Processes kept. Glow stays the Windows default (wgpu allocation not gated in this pass).

## Fourth pass (after PC measure of `8031fbe`)

PC at `8031fbe`: Dashboard process data median ~189 ms (kept Toolhelp-first). Two regressions fixed on this head:

| Rank | Finding | Fix in this head |
| --- | --- | --- |
| 1 | First sysinfo CPU reading after empty `System::new` could publish 100% with an empty "Most CPU now" | Hold CPU until two `refresh_cpu_usage` samples; UI shows `—` / `Measuring…` (no red bar); unit test for the no-sample state |
| 2 | Processes Signature stayed on "checking…" past 5 s (full `proc_meta` + sequential WinVerifyTrust) | Visible-row-first batches via `QueryFullProcessImageNameW`, path cache, ≤3 workers; must not delay first paint |

## Fifth pass (after PC measure of `8af8586`)

PC at `8af8586`: E1 3/3 (CPU placeholders OK; Dashboard data 209/184/195 ms); E4 signatures OK. Warm-up launches still 825–1,393 ms to Dashboard data.

| Rank | Finding | Fix / note |
| --- | --- | --- |
| 1 | Early frames showed `Unknown CPU`, Disk `0%` / `No disk found`, Network `0 B/s` before sources existed | `cpu_brand_ready` / `disks_ready` / `net_ready`; Dashboard uses `—` + `Measuring…`/`Loading…`; "No disk found" only after empty enum |
| 2 | First snapshot opened every PID for working sets (`OpenProcess`) — cold AV can stall the first send | Toolhelp + system memory first; working sets on the next send (`sampler working sets` mark) |
| — | App::new logo is embedded RGBA; icons/browser scan already off-thread; watchdog already after first frame; session_begin races the sampler but does not run on it | Left as-is; warm-up gap attributed mainly to per-PID opens + cold AV |
