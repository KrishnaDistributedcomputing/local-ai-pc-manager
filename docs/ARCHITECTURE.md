# How Procwell works

> *Procwell* is the current name; it was called *Process Manager*, before that *Local AI PC Manager*, and before that *Windows Toolbox*. The data folders under %AppData% and %LocalAppData% keep the old name "Windows Toolbox", so settings carry over.

Procwell is one `.exe` built in Rust with the `eframe`/`egui` UI library. There is no installer, service, driver or network component: it runs as you, on your PC only.

## The short version

1. **Drawing the window.** About 60 times a second while something changes (much less when idle), egui calls `App::update`. That redraws the sidebar and the current page from data already in memory.
2. **Live numbers.** A **sampler thread** wakes every 2 seconds. It reads CPU, memory, processes, disks and network through the `sysinfo` library, and posts a snapshot to the window.
3. **Slow information** comes from **background jobs**: security checks, inventory, software, patches, services, event logs and scheduled tasks. Each job runs once on its own thread when you first open its page. It runs again only when you press Refresh or after an action.
4. **Changing something.** Ending a process, stopping a service, disabling a task or starting an uninstaller only happens after a confirmation dialog, and then on a worker thread. The page reloads afterwards.
5. **Windows APIs.** The app calls Windows directly through the official `windows` crate: Win32 APIs and WMI. When it must use a Windows tool (`wevtutil`, `schtasks`, `manage-bde`, PowerShell for two read-only checks), it starts it by full System32 path, with separate arguments, hidden, and with a timeout.

So the window never waits on anything slow; it only reads finished results.

## Module layout

| File | What it does |
|---|---|
| `main.rs` | `App` state, sidebar, page routing, window setup (1280x820, icon) |
| `theme.rs` | Fonts (Inter, JetBrains Mono, Phosphor icons), colours, cards, gauges, charts, bars, pills, tiles |
| `procs.rs` | Sampler thread (`Sampler`, `Stats`), alerts, protected-process list, end process / set priority |
| `pages.rs` | Dashboard, Browsers, Processes, System Monitor pages |
| `security.rs` | Scan runner (worker pool), score and grade |
| `sec_win.rs` | The 11 read-only security checks (Windows) |
| `security_page.rs` | Security page UI |
| `manage.rs` | Types for the IT pages, the `Job` and `Ops` background helpers, CSV/XML parsers, protected-service list |
| `manage_win.rs` | Windows implementations: WMI queries, registry, Service Control Manager, `wevtutil`, `schtasks`, uninstall planning |
| `launch_win.rs` | Uninstall launcher: locks the file, re-checks its real path and signature (embedded or catalog) on the handle, starts it suspended and verifies the image |
| `icons.rs` | Phosphor icon code points (font vendored in `assets/fonts`) |
| `fuzz_tests.rs` | Property-based fuzz tests (proptest) for the parsers and validators |
| `manage_pages.rs` | Inventory, Software, Patches, Services, Event Logs, Scheduled Tasks, Reports pages + confirmation dialog |
| `report.rs` | Builds the HTML and CSV health report |
| `cmd.rs` | Safe program runner (absolute paths, output cap), System32 path, checked `ShellExecuteW` wrappers, known folders, process hardening, time helpers |
| `safety.rs` | Pure security rules (URL allowlist, uninstall-string parser, path / name validation); unit-tested on every platform |
| `winreg.rs` | Small read-only registry helpers |
| `browsers.rs` | Browser detection, icon extraction, safe launch |
| `agents.rs` | Agent model, schedules, redaction, prompt building and fencing, answer parsing, proposal checks, file store (config, runs, approvals, locks) |
| `agent_tools.rs` | The read-only tools agents use (text formatters over the same data as the pages), grounding of proposals against the live PC, execution of approved actions |
| `agent_runner.rs` | One run end to end, the scheduler thread, headless mode (`--run-agent <id> --headless`), Task Scheduler registration, notifications |
| `agents_page.rs` | Agents and AI providers pages (with the *What is ready on this PC* card), approval queue, confirmation dialogs |
| `chat_page.rs` | Chat with your PC: model drop-down, conversation, answer bubbles, friendly error bubbles with fix buttons, Markdown-ish renderer, *Details* expander |
| `gpu.rs` | `nvidia-smi` sampler thread and parser (utilization, temperature, memory, power, clocks), history for the charts |
| `trainer.rs` | GPU Idle Trainer: config, validation, confirmation fingerprint, pure `decide()` state machine, line assembler, supervisor thread, stats |
| `trainer_sys.rs` | Windows side of the trainer: `GetLastInputInfo`, `GetSystemPowerStatus`, Job object, `NtSuspendProcess`, process start; fake process in the Linux preview |
| `trainer_page.rs` | GPU Trainer page, settings, confirmation dialog, and the status card on the Agents page |
| `knowledge.rs` | Know my PC, retrieval side: `Index` (documents, chunks, unit vectors, brute-force cosine `top_k`, save/load of `index.bin`), `Hit`, `passages_text`, `cited_numbers`, the shared `Knowledge` handle and `Knowledge::search`. The module other apps build on |
| `know_ingest.rs` | Know my PC, indexing side: `KnowConfig` and folder validation, globs, the never-read lists, the folder walk, text/HTML/docx extractors (own zip reader + `miniz_oxide` with a size limit), secret scrubbing, the chunker, `sync_files` / `sync_system`, system documents and the indexer thread |
| `know_page.rs` | Know my PC page, and the open-a-citation helper |
| `llm.rs` | Provider settings, base-URL rules, Ollama and OpenAI-compatible HTTP clients (`ureq` + rustls), the GitHub Copilot CLI runner (VS Code shim detection), provider detection (`detect`, `best`, `problem`) |
| `secrets.rs` | Windows Credential Manager wrapper for the API key and Copilot token |
| `dupes.rs` | Duplicate apps logic: name/publisher normalisation, grouping, protected families, recommendation and confidence, selection rules, uninstall planning, re-check, the review and run flow behind a `Backend` trait; unit- and property-tested on every platform |
| `dupes_win.rs` | Duplicate apps on Windows: the three Uninstall views, Store packages (WinRT `PackageManager`), usage evidence (processes, Run keys, default apps, Prefetch), running uninstallers, removing Store packages, System Restore (`SRSetRestorePoint`), the audit log |
| `dupes_demo.rs`, `dupes_page.rs` | Linux demo PC for the page; the page itself (group cards, review window, progress) |
| `office.rs` | Office launcher logic: the ten products, Click-to-Run channel names, Office MRU parsing, what may be launched (pure functions) and Windows detection |
| `office_page.rs` | The Microsoft Office card on the Launch page |
| `ai_learn.rs` | "How local AI works": the page, its diagrams and the fit calculator |
| `heal.rs` | Self-healing logic (pure): checks and evaluators, the `Fix` allow-list, `Mode`, cooldown/try `Gate`, the `Engine` state machine (`step(observation, now)` gives orders and events), rotating settings backups, the log |
| `heal_ops.rs` | Self-healing operations: Ollama probe and start, temp cleaning, index/settings backup and restore, session marker and crash evidence, observation collection, `run_fix` |
| `heal_page.rs` | Self-healing page and the timer that runs a round on a background thread |
| `watchdog.rs` | Helper process (`--watchdog=<pid>`): waits for the app, `decide()` relaunch / safe mode / give up |
| `usage.rs`, `usage_ui.rs` | Usage history: 10 s samples folded into minute lines (`usage-history/minutes.csv`, 7 days), averages and peaks per range; the cards and charts on the Dashboard and Trainer pages |
| `battery.rs`, `battery_sys.rs`, `battery_page.rs` | Battery monitor (v0.9.8): `battery.rs` is pure logic (raw WMI values to a reading, health/wear, time left, minute aggregation, statistics, chart series, insights, the notify-only self-healing figures); `battery_sys.rs` is the battery thread (WMI `ROOT\WMI` plus `GetSystemPowerStatus` plus two registry values on Windows, demo data in the preview); `battery_page.rs` is the page and the Dashboard tile. Readings go into `usage.rs` minute lines as six optional fields. |
| `pace.rs` | How often the app wakes up: a few atomics published by the UI thread each frame (live page, minimized, focused) that the sampler, GPU and trainer threads read to choose 2 s or 10 s periods; the 12 fps spinner step. No I/O |
| `insight.rs` | "What is using your PC" on the Dashboard: grouping of processes by name, top CPU and memory users and the plain-language sentences from `usage::History::busy` / `busiest_hour` (pure, tested), plus the card |
| `feedback.rs`, `feedback_page.rs` | Feedback & issues: the form (`Draft`), the redacted report text, the length-limited GitHub new-issue link, the draft file and saved reports (pure, tested), and the page plus the "Report a problem" request from error boxes. No network code |
| `*_demo.rs`, `shot.rs` | Linux preview only: synthetic data and the screenshot harness |

## Startup

```mermaid
flowchart TD
    A0["main(): --run-agent id --headless? run one agent, exit"] -->|"no"| A
    A["main(): window 1280x820, icon, DPI-aware manifest"] --> B["App::new"]
    B --> C["apply_theme: fonts, colours, spacing"]
    B --> D["browsers::detect: registry App Paths (HKLM only) + install folders"]
    B --> E["Sampler::spawn - sampler thread starts"]
    B --> F["Scan::start - security scan thread + 4 workers"]
    B --> G["Mgmt::new - jobs empty, nothing loaded yet"]
    B --> K["AgentsState::new - load agents, Scheduler::spawn"]
    C --> H["egui event loop calls App::update"]
    D --> H
    E --> H
    F --> H
    G --> H
    K --> H
```

## Runtime: threads and data flow

```mermaid
flowchart LR
    subgraph UI["UI thread (App::update, every frame)"]
        U1["take newest Stats snapshot"] --> U2["alerts.update + selection check"]
        U3["scan.poll / jobs.poll / ops.poll"]
        U4["draw sidebar + current page"]
        U5["confirmation dialogs"]
    end

    subgraph S["sampler thread (every 2 s)"]
        S1["sysinfo: processes, CPU, memory, disks, network"] --> S2["build Stats + 60 s history"]
    end

    subgraph SC["security scan (pool of 4)"]
        C1["registry, WinVerifyTrust, GetExtendedTcpTable, PowerShell, manage-bde"]
    end

    subgraph J["background jobs (one thread each, on demand)"]
        J1["Inventory: WMI + registry"]
        J2["Software: Uninstall registry keys"]
        J3["Patches: WMI Win32_QuickFixEngineering"]
        J4["Services: WMI Win32_Service"]
        J5["Event logs: wevtutil qe"]
        J6["Tasks: schtasks /query"]
        J7["Report: write HTML + CSV"]
        J8["Duplicate apps: scan; later the removal run"]
    end

    subgraph AG["agent scheduler thread (20 s tick)"]
        A1["due agent? run tools -> redact -> prompt -> provider -> parse -> ground -> save run + approvals"]
    end

    subgraph O["actions (after confirmation)"]
        O1["TerminateProcess / SetPriorityClass"]
        O2["Service Control Manager: start / stop / config"]
        O3["schtasks /change"]
        O4["uninstaller: locked file, re-checked, CreateProcessW suspended (ShellExecuteExW for UAC)"]
    end

    S2 -- "channel: Stats" --> U1
    C1 -- "channel: (index, Check)" --> U3
    J -- "channel: Result" --> U3
    O -- "channel: OpDone + reload" --> U3
    A1 -- "channel: Done" --> U3
    U5 --> O
```

### The 2-second sampling loop
- `Sampler::spawn` creates a thread that owns the `sysinfo` objects. Each round, it:
  1. refreshes processes (CPU, memory, disk I/O), CPU per core, memory and pagefile, disks and network
  2. converts the raw counters into rates (bytes per second)
  3. appends a point to the 60-second history used by the charts
- It sends a cloned `Stats` over a channel and calls `ctx.request_repaint()` to wake the UI.
- It then waits up to 2 s on a "wake" channel. `wake()`, for example after ending a process, triggers an immediate sample.
- CPU % per process is divided by the number of logical CPUs, so 100% means the whole machine, as in Task Manager.

### How each page gets its data
| Page | Source | Refresh |
|---|---|---|
| Dashboard, Processes, System Monitor | latest `Stats` snapshot (+ alerts computed on the UI thread) | every 2 s |
| Browsers | detected once at startup; icons extracted on first view | Rescan button |
| Security | `Scan` results, filled in check by check | at startup, on Rescan, or when opened after 2 min |
| Inventory, Software, Patches, Services, Scheduled Tasks | a `Job` started the first time the page opens | Refresh button / after an action |
| Event Logs | a `Job` per (log, range) selection | when log or range changes, or Refresh |
| Reports | copies the loaded data + scan + live stats; loads anything missing first | Export button |

A `Job<T>` is a small wrapper: `start()` spawns a thread that runs one function and sends `Result<T, String>` back. The page shows a spinner until `poll()` receives it. A panic inside the job becomes an error message instead of a crash.

### How agents run
1. `Scheduler::spawn` starts one thread. Every 20 s (or when woken by Run now / a saved change) it reloads `agents.json`, finds the first due agent (`agents::is_due`) and runs it. Runs are serial; agents marked "run when closed" are left to their scheduled task so they do not run twice.
2. `agent_runner::run_agent` takes a per-agent lock file, runs the agent's read-only tools (`agent_tools::collect`), redacts the text if the provider needs it, builds the fenced prompt (`agents::build_prompt`) and calls `llm::complete`.
3. `llm::complete` goes to the configured provider: the Copilot CLI (`copilot` with the prompt on stdin, no tools, token in the environment), Ollama (`/api/chat`) or an OpenAI-compatible `/chat/completions`.
4. The answer is parsed as JSON (`parse_result`), proposals are checked (`check_proposal`) and grounded against the live PC (`ground_proposals`), the run is saved (capped, rotated) and proposals go to `approvals.json`.
5. The UI polls `Done` messages, updates the unread badge and the approval queue. An approved action runs on its own worker thread through `agent_tools::execute`, which re-checks everything.
6. The scheduled-task route runs the same `run_agent` from `main()` before any window is created, then shows a toast if asked and exits with a status code.

### How Chat answers (v0.8.2)

1. On start-up and when the page opens, a `Job` runs `llm::detect`: Ollama `GET /api/tags`, `copilot --version` on the WinGet CLI (the VS Code `copilot-shim` is recognised and never started), and the OpenAI-compatible settings. `Detected::options` feeds the model drop-down and `best` the default.
2. **Ask** pushes the question to one worker `Job`. The job picks tools by keyword (`tools_for_question_opt`; a follow-up with no keyword reuses the last outputs if they are under five minutes old), collects them, builds the fenced, redacted prompt with the history as context only, and calls `llm::complete`.
3. The job always returns the tool outputs *and* `Ok(answer)` or `Err(message)`. `chat_poll` turns that into an answer bubble or a problem bubble with fix buttons (`Fix::UseModel`, `Fix::OpenProviders`, `Fix::CopyInstall`, `Fix::Retry`). Stop drops the pending job and ignores its result.

### How the v0.8.3 Chat helpers work

1. **Explain this.** A page builds a `Facts` (`explain.rs`: process, event, finding, finding line, service) and calls `App::explain`, which switches to Chat and queues it. When a model is ready, `chat_ask_with` runs the normal chat job with `Tool::Selected` as the only data: the facts become one `ToolOutput`, so redaction, fencing, Details, follow-ups and Retry all work unchanged. The question is fixed wording that never contains the item's name.
2. **Suggest fixes.** `chat_suggest_fixes` starts a second worker (`Chat::fixing`). `agent_runner::suggest_fixes` collects fresh processes and services, builds the *agent* prompt with `fix_task(question)` and both allowed actions, calls `llm::complete` in JSON mode, parses with `parse_result`, grounds each proposal against the live PC and writes the survivors to `approvals.json` (agent id `@chat`, duplicates skipped). The card shows summary, reasoning, proposals and refused ideas. Approving goes through the same `execute` as agent proposals.
3. **Crash analyzer.** `Tool::CrashAnalysis` (chosen by words such as crash, blue screen, froze) runs `manage::imp::load_crashes`: two fixed-XPath `wevtutil` queries (Application: 1000, 1002, WER 1001; System: 41, 6008, bugcheck 1001), `Report.wer` files (UTF-16, parsed by `parse_wer`) and `Win32_ReliabilityRecords` over WMI. `crash_text` groups crashes by app, module and exception, names well-known bug checks and exception codes, and lists installs next to crashes.
4. **Silent speak (Preview).** `silent::Silent` owns an optional capture thread. On Windows `silent_win::run` loads Media Foundation at run time, opens the first camera, asks the source reader for RGB32, shrinks each frame to a 128 px copy and sends it over a channel; the UI draws it. A `Recognizer` trait is the plug-in point for a visual-speech model; the only implementation, `NoModel`, recognises nothing. Stop sets a flag and the state stays "Stopping" until the thread confirms the camera is released; leaving the Chat tab turns it off.

### How Know my PC works (v0.9.0, pipeline and storage changed in v0.9.1)

1. **Index.** `know_ingest::spawn` starts one indexer thread (below-normal priority) that loads `index.bin` and then waits for `Cmd`s. `Run` resolves the embedding model with Ollama (`/api/tags`; a missing model becomes `RunState::NeedModel`), walks the chosen folders (`walk`: never-read names and folders, extension list, size limit, include/exclude globs, no links) and calls `sync_files`. For every file whose modified time or size differs from the stored record it extracts text (`extract_file`), blanks secrets (`scrub_secrets`), hashes the text (an unchanged hash only refreshes the record), cuts chunks (`chunk_text`: 3,200 characters, 480 overlap, cut at paragraph, line, sentence or word boundaries), embeds them in batches of 16 (`llm::ollama_embed`, with the `search_document:` prefix for nomic) and replaces the document in the index. Vanished files are removed first. Between files `gate` reads pause/stop/run commands, "only when idle" and pause, so the run can be stopped at any file. The index is saved to disk every 90 s and at the end (temporary file, then rename). `collect_system` turns hardware, software, services, startup items and the system overview into five documents (`system://...`), refreshed when they are older than six hours or on Index now.
2. **Ask.** With "Use my files" on, the chat worker calls `Knowledge::search`: embed the question with the index's own model (`search_query:` prefix), take the 24 best chunks by dot product of unit vectors, keep at most two per document and six in all, drop weak scores. `passages_text` numbers them `[n] title | path | modified`, and they join the other data as a `Tool::MyFiles` output, so the usual fence (random per-run tag, `<<<`/`>>>` neutralised), redaction, size limits and *Details* apply. Chat adds the citation rules to the system prompt only when that output exists. The bubble shows `Msg::sources`; `cited_numbers` finds the `[n]` the model used and flags numbers that were never given to it.
3. **Cloud models.** If the chosen model is a cloud one, `chat_ask_with` stops with a Problem bubble (use a local model / answer without files / allow for this session). Allowing sets `files_cloud_ok` in memory only; `redact_for_files` then forces redaction on whatever the privacy setting says. The embedding call itself only ever goes to an Ollama on this PC.
4. **Opening a source.** `App::open_source` checks the path is a document in the index, then `cmd::open_indexed_file`: a plain local path, and for *Open* only a type in `SAFE_OPEN_EXTS` (no scripts, programs, HTML or source files); otherwise *Show folder* opens the parent folder.

**v0.9.1 changes to this flow.** `sync_files` is a pipeline: three `know-read-N` threads (below-normal priority, 192 MiB memory budget) call `extract_checked` (open without following links, handle checks, real path under the root, never-read rules again, capped streaming read, extract, scrub, hash) and send results over a bounded channel; the indexer thread pools chunks from several files into `/api/embed` array requests (`embed_texts`, up to 64 texts), adds documents, and removes replaced ones in groups of 64 (`Index::remove_docs`, one remap). `index.bin` is written and read as a stream (`write_to`, `read_from` with a size cap and unit-length check), saved only when the dirty flag is set, then `sync_all` and an atomic rename. `Index::top_k` scans in up to four threads above 20,000 passages. Local Ollama requests ignore proxy settings. The index and logs live in `%LocalAppData%\WindowsToolbox`, whose default access list is you, SYSTEM and administrators.

#### Building an app on the index

`knowledge.rs` is the whole interface; nothing else needs to know how files are read or vectors are stored.

```rust
use crate::knowledge::{self, Knowledge};

let know: Knowledge = app.know.know.clone();             // cheap handle: Arc<RwLock<Index>> + channel
if know.has_index() {                                    // false until something is indexed
    // Blocking (one local HTTP call): call from a worker thread, never the UI thread.
    let hits = know.search(&settings.ollama, "when is my passport valid until?", 6)?;
    for h in &hits {                                     // best first; h.n is the citation number
        println!("[{}] {} ({:.2}) {}", h.n, h.title, h.score, h.path);
    }
    let block = knowledge::passages_text(&hits);         // numbered text for a prompt
}
```

- **Everything in a `Hit` is untrusted** (it came from files). Put `passages_text` in a fenced data block, as `Tool::MyFiles` does, never in the instructions. Reuse `agents::build_chat_prompt_with_history` and the redactor, or build on `data_blocks`.
- **Read-only for callers.** The index changes only through the indexer thread (`Knowledge::send(Cmd::Run(..))`, `Pause`, `Resume`, `Stop`, `DeleteAll`). `Knowledge::progress()` and `stats()` are for status displays.
- **Opening files**: use `App::open_source(path, reveal)`; it only opens indexed paths of safe types.
- **New kinds of documents** (calendar, mail export, app data) are added by producing `SysDoc`s (path such as `app://notes`, title, text) and calling `know_ingest::sync_system`; unchanged text is not embedded again. Extend `DocKind` if the page should treat them differently.
- **Swapping the store** (SQLite, an ANN index) only needs `Index::{add_doc, remove_paths, top_k, search_vec, save, load}` re-implemented; brute force is exact and fast enough up to the 100,000-passage limit.
- **A local API** is deliberately not included. If an app outside this process needs one, put a loopback-only server in front of `Knowledge::search`, with a per-session token, and keep the same untrusted-data rules.

### How the GPU Trainer runs (v0.8.2)

1. `Gpu::spawn` starts a sampler thread that runs `nvidia-smi --query-gpu=... --format=csv,noheader,nounits` every 3 s, only while something called `want()` in the last few seconds (the page is open, or the trainer is armed or running).
2. `Trainer::spawn` starts a supervisor thread. Every second it reads idle time, power, elevation, GPU temperature and the local clock into `Conditions`, checks whether the process ended, applies button commands, and asks the pure `decide()` for a `Decision`.
3. Start requires a valid config *and* a confirmation whose fingerprint matches the one in Credential Manager. The process starts through `CreateProcess` (no shell), below-normal priority, inside a kill-on-close Job; two reader threads feed the output through `LineAsm` into a 400-line ring and a capped log file.
4. Stop kills the Job; Pause suspends every process in it. A run that ends by itself puts the trainer on hold. Run time is added to `stats.json` (GPU hours).

### How the security checks run
1. `Scan::start` checks whether the app is elevated (`GetTokenInformation`). It then builds a shared context once: the process list with executable paths, plus a signature cache.
2. Four worker threads take checks one at a time from a shared counter. Each check returns Pass / Warn / Fail with a summary and details.
3. Results stream to the UI as they finish. The score is weighted: Pass counts in full, Warn counts half, Fail counts nothing.
4. Checks only *read*. Buttons open the matching Windows Settings page (`ms-settings:` URIs); the app never changes a setting itself.

### How Windows APIs are called
- **Direct Win32 through the `windows` crate:**
  - processes: `OpenProcess`, `QueryFullProcessImageNameW`, `GetProcessTimes` (creation time at selection vs at action), `SetPriorityClass`, `TerminateProcess`
  - registry: `RegGetValueW`, `RegEnumKeyExW`, `RegEnumValueW`
  - signatures: `WinVerifyTrust` (file and catalog), `CryptCATAdmin*` catalog lookup
  - uninstall launch: `CreateFileW` (share-read only), `GetFinalPathNameByHandleW`, `CreateProcessW` (suspended), `ShellExecuteExW`
  - ports: `GetExtendedTcpTable`
  - services: `OpenSCManagerW`, `OpenServiceW`, `StartServiceW`, `ControlService`, `ChangeServiceConfigW`
  - icons: `PrivateExtractIconsW` + GDI
  - opening files and URIs: `ShellExecuteW`
  - Documents folder: `SHGetKnownFolderPath`
  - Every handle is owned by a small guard that closes it when it goes out of scope.
- **WMI through the `wmi` crate:** hardware inventory, hotfixes and the service list. COM is set up per worker thread by the crate. If WMI fails, the page shows what it could read from the registry and `sysinfo`, with a note.
- **Windows tools:** each tool is started through `cmd::run_hidden` by absolute System32 path, with an argument array (never a shell string), `CREATE_NO_WINDOW`, closed stdin, a timeout and concurrent output draining.

| Tool | Used for |
|---|---|
| `wevtutil qe` | event logs |
| `schtasks` | listing and enabling/disabling tasks |
| `manage-bde` | BitLocker status |
| `powershell -Command <constant script>` | Defender status, guest account |
| `msiexec /x {GUID}` | MSI uninstalls |

### Privileges
The app runs as a normal user (`asInvoker`). Everything can be viewed without admin except:
- the Security event log
- BitLocker status
- the executable paths of elevated processes

Actions that need admin show "run as administrator" instead of failing silently:
- stopping or starting services
- changing service start types
- changing system tasks
- ending elevated processes

### Linux preview
The same UI also builds on Linux, for design review only. Windows-only modules are swapped for `*_demo.rs` files with synthetic data. `shot.rs` saves a PNG of every page, which is how `screenshots/` was made.

## Duplicate apps: the removal flow (v0.9.2)

```mermaid
flowchart TD
    A["Scan job: Uninstall keys (3 views) + Store packages + usage evidence"] --> B["build_groups: normalise names, group, protect families, recommend"]
    B --> C["You tick extra copies (nothing pre-ticked; the last copy can never be ticked)"]
    C --> D["prepare(): check_selection, plan_for each item (same rules as the Software page), review window"]
    D -->|"I have read the commands"| E["run(): System Restore point, confirmed through WMI"]
    E -->|"no point and no extra confirmation"| X["Nothing runs"]
    E --> F["for each item, one at a time"]
    F --> G["fresh scan + recheck + identical command line, trust and signature?"]
    G -->|"no"| S["Stop; the rest are Not run"]
    G -->|"yes"| H["launch_uninstaller_wait: locked file, suspended start, image check, exit code"]
    H --> I["poll the registry / package list until the entry is gone"]
    I --> J["audit log line"]
    J --> F
```

The decisions are in `dupes.rs` and are tested with a fake `Backend`; `dupes_win.rs` supplies the real calls. No step deletes a file: the program's own uninstaller (or `PackageManager.RemovePackageAsync` for a Store app) does the removal.

## Launch page and Office (v0.9.2)

`office::detect()` runs on the same worker thread as browser detection (`LaunchScan`: browsers, Office suite and icons arrive in one message). `office::launch_command` is the only place that decides what is started, and `launch` calls it again at click time.
