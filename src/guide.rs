//! In-app explanations: the per-page "How it works" panel, the Guide page, and the first-launch tip.

#![forbid(unsafe_code)]
use std::path::PathBuf;

use crate::icons as icon;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Frame, Key, Margin, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use crate::cmd;
use crate::theme::{
    self, caption, card, h2, icon_badge, muted, notice, page_header, semi, ACCENT, BORDER, CARD, FAINT, GREEN, MUTED, ON_ACCENT, SIDEBAR,
    TEXT, VIOLET,
};
use crate::{App, Tab};

/// The public repository, for the "Open learning page" button (an empty string hides the button).
pub const REPO_URL: &str = "https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager";

/// `docs/HELP.md` in the repository: the plain-language help guide.
pub fn help_guide_url() -> Option<String> {
    (!REPO_URL.is_empty()).then(|| format!("{}/blob/main/docs/HELP.md", REPO_URL.trim_end_matches('/')))
}

/// `docs/LEARN.md` in the repository, when `REPO_URL` is set.
pub fn learn_page_url() -> Option<String> {
    (!REPO_URL.is_empty()).then(|| format!("{}/blob/main/docs/LEARN.md", REPO_URL.trim_end_matches('/')))
}

const PANEL_WIDTH: f32 = 400.0;
const TIP_FILE: &str = "tip-dismissed";

pub struct PageGuide {
    pub title: &'static str,
    pub what: &'static str,
    pub windows: &'static str,
    pub flow: &'static str,
    pub thread: &'static str,
    pub refresh: &'static str,
    pub admin: &'static str,
    pub safety: &'static str,
    pub concept: &'static str,
    pub concept_body: &'static str,
}

pub fn for_tab(tab: Tab) -> PageGuide {
    match tab {
        Tab::Dashboard => PageGuide {
            title: "Dashboard",
            what: "A live overview of this PC shows CPU, memory, disk and network. It also shows the processes using the most resources, the security score, and a plain-language note on what has been using the PC (from the 7-day usage history). It also lists the biggest CPU and memory users, each with a Review button.",
            windows: "sysinfo, a Rust library that reads Windows process, CPU, memory, disk and network counters.",
            flow: "The sampler thread builds a Stats snapshot and sends it over a channel. This page only draws that snapshot, plus the security score as checks finish.",
            thread: "Sampler thread. The UI thread never waits on Windows; it only paints.",
            refresh: "Every 2 seconds while this page is in front and the window is visible and in focus; every 10 seconds otherwise (that keeps the usage history and the self-healing checks going while using almost no CPU).",
            admin: "Nothing. A few process details may be hidden if you are not an administrator.",
            safety: "Read-only. The dashboard never changes a setting or ends a process. Review only opens the Processes page with that program selected, and Explain asks the AI chat; ending or lowering a process happens on the Processes page and asks first.",
            concept: "Immediate-mode GUI and sampling",
            concept_body: "egui redraws this page from App state each frame, so drawing must stay fast. Reading the OS happens on the sampler thread; only a finished snapshot crosses the channel.",
        },
        Tab::Processes => PageGuide {
            title: "Processes",
            what: "Every running program, sorted by CPU, memory or disk I/O. You can lower a process's priority or end it, after you confirm.",
            windows: "sysinfo for the list. OpenProcess, QueryFullProcessImageNameW, GetProcessTimes, SetPriorityClass and TerminateProcess for actions.",
            flow: "The list is the latest sampler snapshot. When you click a row, the app records the PID, the name and the GetProcessTimes creation time. After you confirm, a worker thread opens the process, checks that identity, then acts.",
            thread: "List: sampler thread. End process and set priority: a worker thread (the same Ops pattern as services). The status bar updates when the worker finishes.",
            refresh: "Automatic, every 2 seconds. A successful action also wakes the sampler immediately.",
            admin: "Not for your own processes. Elevated processes return “access denied” unless you run Procwell as administrator.",
            safety: "Protected system processes (PID 0–4, this app, csrss.exe and similar) cannot be ended. Windows recycles PIDs: if the name or start time no longer matches, nothing is changed. Ending a process loses unsaved data in it.",
            concept: "Handles and PID reuse (TOCTOU)",
            concept_body: "A PID is only a number, and Windows reuses numbers. Between your click and the action, that PID could belong to a different program — even one with the same name. The app compares the executable name and the creation time captured at selection. The process handle is owned by a RAII guard, so it is always closed.",
        },
        Tab::System => PageGuide {
            title: "System Monitor",
            what: "A 60-second history of CPU (including per core), memory and pagefile, disks and network throughput, plus heavy-usage alerts.",
            windows: "The same sysinfo counters as the dashboard, kept as a short history.",
            flow: "Each sample stores a point (CPU, memory, network, disk I/O). Speeds are deltas: (bytes now − bytes then) ÷ real elapsed seconds. Points older than 60 seconds are dropped, so memory use stays constant.",
            thread: "Sampler thread every 2 seconds. Alerts are computed on the UI thread when a snapshot arrives (a few microseconds).",
            refresh: "Automatic, every 2 seconds.",
            admin: "Nothing. Some process names or paths may be hidden without administrator rights.",
            safety: "Read-only. Alerts only appear after a process stays over the threshold for the hold time (default 10 seconds), so a brief spike is ignored.",
            concept: "Deltas, rates and a ring buffer",
            concept_body: "Most OS numbers are cumulative counters (“bytes received since boot”). A rate needs two readings and the time between them, measured rather than assumed. The chart is a ring buffer: push at the back, drop from the front, never grow forever.",
        },
        Tab::Battery => PageGuide {
            title: "Battery",
            what: "This page shows how full the battery is and whether it is charging. It shows how fast it charges or drains (in watts) and the time left or to full. It also shows how worn the battery is (full-charge capacity against the capacity it had when new, plus charge cycles). It also shows battery saver, the power mode, a 24 hour / 7 day charge chart and plain-language notes. A PC without a battery says so and shows nothing else.",
            windows: "The ROOT\\WMI battery classes (BatteryStatus, BatteryStaticData, BatteryFullChargedCapacity, BatteryCycleCount) and GetSystemPowerStatus; the power mode from two registry values under HKLM\\SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes.",
            flow: "A battery thread reads these every 10 seconds (every 3 seconds while this page or the Dashboard tile is in front) and keeps the latest reading. Each reading is folded into the minute averages of the usage history (charge, plugged in, charging, watts), which the chart and the averages are made from.",
            thread: "A battery thread. The UI thread only draws the last reading.",
            refresh: "Every 3 seconds while this page is in front; every 10 seconds otherwise. A PC without a battery is looked at again every 10 minutes.",
            admin: "Nothing.",
            safety: "Read-only. The two buttons only open Windows' own battery saver or power mode settings page after you confirm; this app never changes a power plan, a power mode or any other setting. Time left is an estimate (capacity divided by the present rate); \"programs using the most power\" is a CPU-based estimate because Windows gives no per-program power reading. Self-healing watches the battery but only tells you.",
            concept: "Capacity, health and wear",
            concept_body: "A battery's health is what it holds when full now compared with what it held when new; wear is the rest. Lithium-ion batteries lose capacity with every charge cycle and with heat, so the figure falls slowly over years. Rates come from voltage times current, so they change with what the PC is doing; that is why the time left jumps around.",
        },
        Tab::Browsers => PageGuide {
            title: "Launch",
            what: "Finds Edge, Chrome, Firefox and Brave, and the Microsoft Office programs (Word, Excel, PowerPoint, Outlook, OneNote, Access, Publisher, Visio, Project and Teams) that are installed, and starts one with a click. Browsers can open an address you type; Office programs can start in safe mode or open a recent document.",
            windows: "Registry App Paths (HKLM only, both 32- and 64-bit views; HKCU is writable by any program), then common install folders, both checked against Program Files. For Office also HKLM\\SOFTWARE\\Microsoft\\Office\\ClickToRun\\Configuration (version and update channel), the Store package of the new Teams, and the per-user recent-file lists under HKCU\\Software\\Microsoft\\Office\\16.0\\<app>\\User MRU. CreateProcessW via Rust's Command. Icons: PrivateExtractIconsW, on a worker thread.",
            flow: "Everything is detected once at startup (and again on Rescan). A browser address is validated, then passed as a single argument. An Office program is started by its absolute path with no arguments, with Microsoft's /safe switch, or with one existing local document; nothing is ever glued into a command line.",
            thread: "Detection at startup. Icon extraction on a worker thread; the UI only turns finished pixels into textures. Launch returns immediately.",
            refresh: "The Rescan button. Icons reload in the background afterwards.",
            admin: "Nothing.",
            safety: "Browser addresses starting with “-” or “/”, or containing spaces, quotes or unusual schemes, are rejected, and only http and https are allowed. Recent Office files are offered only when they are plain local paths to existing Word, Excel or PowerPoint documents; Macro-enabled files, network paths, web addresses and anything else in those lists are ignored. The checks run again at the moment you click. The Teams Store app is started through explorer.exe with a fixed app id.",
            concept: "Command-line injection",
            concept_body: "A browser will read a leading dash as a switch. If this app passed unsanitised text as an argument, something like --gpu-launcher=calc could run a program. Validation happens first; the URL (or the Office document path) is one argv entry, with no shell.",
        },
        Tab::Security => PageGuide {
            title: "Security",
            what: "Eleven read-only checks (Defender, firewall, UAC, updates, BitLocker, RDP, SMBv1, guest account, startup programs, suspicious processes, listening ports) and a weighted score.",
            windows: "Registry, the process token (are we elevated?), WinVerifyTrust for signatures, GetExtendedTcpTable for listening ports, manage-bde for BitLocker, and PowerShell Get-MpComputerStatus with a constant script.",
            flow: "A coordinator thread starts a pool of four workers. Each worker takes the next check from an atomic counter and sends the result back. The page fills in as checks finish. Buttons only open the matching Windows Settings page.",
            thread: "Scan coordinator plus four workers. Results arrive over a channel; the UI never runs a check itself.",
            refresh: "Automatically at startup, when you press Rescan, or when you open this tab and the last scan is more than two minutes old.",
            admin: "The page works without administrator rights. BitLocker status, some process paths and some port owners need admin. The badge in the sidebar shows which you are.",
            safety: "Nothing here changes a setting. PowerShell scripts are compile-time constants. The TCP table walk does not trust the size Windows reports; it is bounded by the buffer we allocated.",
            concept: "Least privilege and a worker pool",
            concept_body: "The app starts as a standard user (asInvoker) and only asks for the access rights it needs. Four workers share the eleven checks so we do not launch several PowerShells at once. A panic in one check becomes a Warn, not a crash.",
        },
        Tab::Inventory => PageGuide {
            title: "Inventory",
            what: "Hardware, firmware and operating system of this PC: model, serial, CPU, memory modules, disk health, GPUs, BIOS and motherboard, Secure Boot, and network adapters.",
            windows: "WMI (Win32_ComputerSystem, BIOS, BaseBoard, Processor, PhysicalMemory, MSFT_PhysicalDisk, VideoController, and others), plus the registry and sysinfo when WMI is missing or a query fails.",
            flow: "The first time you open this page, a background job runs the queries. Each query is independent: one failure is noted and the rest still render.",
            thread: "One Job thread. WMI talks over COM, which is initialised per thread, and a query can take seconds — so it must not run on the UI thread.",
            refresh: "The Refresh button, or the first time the page is opened.",
            admin: "Nothing.",
            safety: "Read-only. No firmware or hardware settings are changed.",
            concept: "WMI over COM, and graceful degradation",
            concept_body: "WMI is Windows' management database: you ask SQL-like questions and get objects back. 64-bit numbers often arrive as strings; dates use a CIM format. If WMI is unavailable, the page still shows what it can from the registry and sysinfo, with a note.",
        },
        Tab::Software => PageGuide {
            title: "Software",
            what: "Installed programs, with version, publisher, install date and size. You can search, sort, open Programs and Features, or start a program's own uninstaller after you confirm.",
            windows: "The Uninstall registry keys (HKLM 64-bit, HKLM 32-bit / WOW6432Node, and HKCU). Uninstall uses ShellExecuteW so a UAC prompt can appear. MSI entries are rebuilt as msiexec /x {GUID}.",
            flow: "A background job lists the keys, skips hidden updates and system components, and de-duplicates by name and version. Uninstall is parsed, validated and rebuilt — the registry string is never handed to cmd.exe.",
            thread: "Job thread for the list. Ops worker for uninstall, after confirmation.",
            refresh: "The Refresh button, or automatically after a started uninstall.",
            admin: "Listing needs no admin. Machine-wide uninstalls may prompt through UAC.",
            safety: "The UninstallString was written by someone else's installer, and any program running as you can edit it. The confirmation shows the exact command that will run. Only an existing local .exe (never a shell, script host or network path), or a rebuilt msiexec command with a checked product code, is started; programs outside Program Files and Windows get a warning.",
            concept: "32/64-bit registry views, and validate-then-rebuild",
            concept_body: "On 64-bit Windows, 32-bit installers write under WOW6432Node. All three views are read. Trusting a raw UninstallString would be a shell-injection risk, so the command is parsed and rebuilt from known-safe parts.",
        },
        Tab::Duplicates => PageGuide {
            title: "Duplicate apps",
            what: "Finds programs that are installed more than once (several versions, 32-bit and 64-bit copies, a Store copy next to a classic one, a per-user copy next to an all-users one), It recommends which copy to keep and why. You can then remove the extra ones safely. Nothing is ticked for you.",
            windows: "The three Uninstall registry views, Store packages for the current user (Windows.Management.Deployment.PackageManager, read-only listing), running processes, the Run keys, your default apps per file type and, as administrator, Prefetch dates. Removal runs the program's own uninstaller; Store apps use PackageManager.RemovePackageAsync; System Restore is called through SRSetRestorePoint.",
            flow: "A scan builds a name from each entry (version, 32/64-bit, locale and Preview removed), groups the same name and publisher, protects side-by-side families, and picks the copy to keep (the one in use, else the newest). Review lists the exact commands. The run then creates a restore point and, for each item in turn, re-reads everything, refuses if anything changed, runs the uninstaller, waits for its exit code and checks that the entry is gone. It stops at the first problem and writes an audit log.",
            thread: "Job thread for the scan and for the review. A worker thread for the run, which sends progress to the page.",
            refresh: "Scan again, or automatically after a run.",
            admin: "Listing needs none. Removing all-users copies, creating a restore point and reading Prefetch need administrator rights; without them the page says so and refuses instead of half-working.",
            safety: "No file is deleted by this app. Only an existing local .exe (never cmd, PowerShell, rundll32 or a script host) or a rebuilt msiexec /x {GUID} command is started, and the review shows it exactly. Visual C++, .NET, Windows SDKs, Python, Java, drivers, WebView2, Office components, system components and anything Procwell needs are never offered. Every item is re-checked right before it runs.",
            concept: "Grouping by a normalised key, and re-checking before acting",
            concept_body: "Two names are the same app when they match after removing what changes between builds. The list you reviewed can be stale by the time you click, so the run re-reads the machine before every uninstaller and refuses anything that differs from what you saw.",
        },
        Tab::LocalAi => PageGuide {
            title: "How local AI works",
            what: "A beginner's guide to the AI behind Chat and Know my PC: tokens, context, Ollama and quantization, how Chat builds a prompt, retrieval (RAG), fine-tuning, and how a trained model gets back into Ollama.",
            windows: "Nothing. It is text and drawings. The only live value is your GPU's name and video memory, read from the NVIDIA driver by the same job the Dashboard uses.",
            flow: "Static content, with one small calculator that estimates whether a model's weights fit in video memory. The sizes, chunk lengths and settings it quotes are the app's real ones, and a test checks them against the code.",
            thread: "The UI thread only; the page does no work.",
            refresh: "Not needed.",
            admin: "Nothing.",
            safety: "Read-only. The page does not start Ollama, download a model or change a setting.",
            concept: "Retrieval versus training",
            concept_body: "A model's knowledge is fixed when it is trained. Retrieval adds knowledge at question time by pasting the right passages into the prompt, which is why it can cite and update instantly. Fine-tuning changes behaviour, not facts you can later look up.",
        },
        Tab::Patches => PageGuide {
            title: "Patches",
            what: "Installed Windows updates (hotfixes), when the last one was installed, whether a restart is pending, and buttons that open Windows Update — nothing is installed from here.",
            windows: "WMI Win32_QuickFixEngineering (QFE). Pending-restart flags in the registry. The buttons open ms-settings:windowsupdate.",
            flow: "A background job lists hotfixes, sorts the newest first, and checks the reboot-pending keys. This page never calls Windows Update to install anything.",
            thread: "One Job thread.",
            refresh: "The Refresh button, or the first time the page is opened.",
            admin: "Nothing to view the list.",
            safety: "Read-only. “Open Windows Update” only opens Settings. You decide what to install there.",
            concept: "Reading versus changing the system",
            concept_body: "Listing installed KBs is safe. Installing updates is a decision for you, in Windows. The QFE list covers servicing hotfixes; Store apps and some driver or feature updates are recorded elsewhere.",
        },
        Tab::Services => PageGuide {
            title: "Services",
            what: "Windows services: status, start type and account. You can start, stop or restart a service, or change its start type, after you confirm.",
            windows: "WMI Win32_Service for the list. The Service Control Manager (OpenSCManagerW, OpenServiceW, StartServiceW, ControlService, QueryServiceStatus, ChangeServiceConfigW) for actions.",
            flow: "A background job loads the list. After confirmation, a worker opens the service with only the rights it needs, requests the change, and waits (up to 30 seconds) until the state actually changes.",
            thread: "Job thread for the list. Ops worker for actions — a stop can take a while, so it must not run on the UI thread.",
            refresh: "The Refresh button, and automatically after a successful action.",
            admin: "Viewing works without administrator rights. Starting, stopping or changing the start type needs admin. The yellow notice on the page says so.",
            safety: "About 40 critical services (RPC, LSA, event log, firewall, Defender, Windows Update, and others) are protected and cannot be changed, even if a UI bug tried. Dependents, a missing service, or access denied are turned into plain sentences.",
            concept: "Service Control Manager handles",
            concept_body: "Every SCM handle is wrapped in a RAII guard, so it closes on every path — including errors. Stopping is asynchronous: ControlService only requests a stop; the app polls QueryServiceStatus until the service really stops, with a deadline.",
        },
        Tab::Events => PageGuide {
            title: "Event Logs",
            what: "Recent Critical, Error and Warning events from System or Application, and audit failures from the Security log, for the last 24 hours or 7 days.",
            windows: "wevtutil.exe qe (the Windows Event Log service), started from System32 with an argument array. The XML is parsed with roxmltree.",
            flow: "The filter is a fixed XPath plus a time in milliseconds — never text you typed. The Security log uses the audit-failure keyword. At most the newest 500 events are shown.",
            thread: "A Job thread for each (log, range) choice.",
            refresh: "When you change the log or the range, or press Refresh.",
            admin: "System and Application: no. The Security log needs administrator rights; without them the page says so.",
            safety: "Read-only. The query is built only from constant text and a number, so there is no injection path into wevtutil.",
            concept: "Don't build commands from user input",
            concept_body: "External tools are started by absolute path with separate arguments, hidden, and with a timeout. Filters use values the app already trusts (a log name from a button, a duration from a chip), not a string typed into a box.",
        },
        Tab::Tasks => PageGuide {
            title: "Scheduled Tasks",
            what: "Every Task Scheduler job, with status, next run, author and action. Tasks that run from Temp, AppData or Downloads are flagged. You can enable or disable a task after you confirm.",
            windows: "schtasks.exe /query /fo csv /v to list, and /change to enable or disable, always from System32 with an argument array.",
            flow: "A background job parses the CSV. Header text is localised, so columns are read by position. Repeated headers and tasks with several triggers are de-duplicated. Flagged tasks are sorted first.",
            thread: "Job thread for the list. Ops worker to enable or disable, after confirmation.",
            refresh: "The Refresh button, and automatically after a successful change.",
            admin: "Listing needs no admin. Changing system tasks usually does; access denied is explained in the status bar.",
            safety: "The task path is checked before it is passed to schtasks (it must start with \\ and must not contain a quote). Windows tasks get an extra warning. Flagged does not mean malicious — it means “worth a look”.",
            concept: "Argument arrays, and columns by index",
            concept_body: "A joined command string would be an injection risk. Arguments stay separate, so a task name cannot become another switch. Reading CSV by position survives German or French headers, which a lookup on the word “Status” would not.",
        },
        Tab::Reports => PageGuide {
            title: "Reports",
            what: "A self-contained HTML health report (inventory, security, top consumers, drives, patches, software) plus a CSV with the same data, saved under Documents\\Windows Toolbox Reports and opened for you. Nothing is uploaded.",
            windows: "SHGetKnownFolderPath for the Documents folder (honours OneDrive redirection). ShellExecuteW opens the HTML. Files are created with create-new semantics, so an existing file or planted link is never overwritten.",
            flow: "Export first makes sure inventory, software, patches and the security scan are loaded. When they are ready, a job thread writes both files and opens the HTML. The status bar shows the path.",
            thread: "Data is collected on the usual Job / scan threads. Writing and opening run on a Job thread, so the window does not freeze.",
            refresh: "The Export report button.",
            admin: "Nothing. The report includes whatever this account could already read.",
            safety: "Every value inserted into HTML is escaped, and the page carries a Content-Security-Policy that allows no scripts. CSV cells that look like formulas are prefixed so Excel will not run them. Files are created new (nothing is overwritten) and the report stays on this PC.",
            concept: "Output encoding",
            concept_body: "Untrusted text (process names, event messages, program publishers) must not break out of HTML or become a spreadsheet formula. esc() handles the special HTML characters and drops control characters; csv_field quotes cells and prefixes =, +, − and @.",
        },
        Tab::Agents => PageGuide {
            title: "Agents",
            what: "Agents run regular checks for you. Each one has a schedule, a list of read-only tools (snapshot, top processes, security scan, event errors, patches, services, flagged tasks, software, health report) and instructions. The app collects the data, an AI model explains it, and you get a summary, a severity, recommendations and, if you allowed it, proposed actions waiting for approval.",
            windows: "The same read-only sources as the other pages (sysinfo, wevtutil, schtasks, the registry, WMI). Approved actions use SetPriorityClass or the Service Control Manager. Run when the app is closed creates a user-level task with schtasks.exe. Notifications use Shell_NotifyIconW.",
            flow: "Agent loop: tools → prompt → model → answer → checks → approval queue. \n\n1. The scheduler thread sees an agent is due. 2. It runs the tools itself (the model never calls a tool). 3. It builds a prompt: fixed safety rules, your instructions, then each tool's output inside randomly-tagged data fences, optionally redacted. \n\n4. One request goes to the provider. 5. The JSON answer is parsed; every proposed action is checked against the agent's allow-list, the protected lists and the live PC. 6. The run is saved and proposals wait for you.",
            thread: "One agents thread checks schedules every 20 seconds and runs one agent at a time. Tool collection, the model request and approved actions all run off the UI thread.",
            refresh: "Automatic. History and approvals are re-read every 30 seconds, so runs from the scheduled task appear too.",
            admin: "No. Lowering the priority of an elevated process or restarting a service may need administrator rights; the action then fails and nothing changes.",
            safety: "Tool data is untrusted: an event message or task name could contain text like “ignore your rules”. That is prompt injection. The app fences the data with a random marker the data cannot guess, It tells the model that the text is data. Most importantly, it never lets the model act. There is no shell tool, and actions are off by default. Each proposal needs your click after the app re-checks it.",
            concept: "Prompt injection and least privilege",
            concept_body: "A model cannot reliably tell instructions from data, so the safe design assumes it will be fooled sometimes. The defence is to limit what a fooled model can do: read-only tools chosen by the app, two narrow actions behind an allow-list, protection lists and identity checks, and a human approval every time.",
        },
        Tab::AgentChat => PageGuide {
            title: "Chat with your PC",
            what: "Ask a question in plain words and pick a model from the list (models on this PC are marked “On this PC”, online ones “Cloud”). The app chooses the read-only data that fits the question, a model explains it, and the answer appears as a chat bubble. Follow-up questions keep the conversation.\n\nThree helpers use the same chat. **Explain this** buttons (Processes, Event Logs, Services, Security) ask what an item is and whether to worry. **Suggest fixes** under an answer asks for fixes limited to two allowed actions, which wait for your approval. **Analyze crashes** reads recent crashes, blue screens and reliability history. A **Silent speak (Preview)** panel offers an opt-in camera view; it does not recognise anything yet. With **Use my files** on, answers come from your indexed files (see Know my PC) and cite them as [1], [2].",
            windows: "The same read-only tools as agents (system snapshot, top processes, security scan, event errors, patches, scheduled tasks, crash and reliability history: events 1000/1001/41/6008, Windows Error Reporting files and the Reliability Monitor records). Chat itself changes nothing. Suggest fixes can only queue lower-priority and restart-service proposals for your approval (it cannot end a process or disable a startup item). The camera panel loads Media Foundation at run time and writes nothing to disk. Local models are found by asking Ollama on this PC for its list; GitHub Copilot is used only when the official Copilot CLI is installed.",
            flow: "Question → keyword-based data choice → One worker thread collects the data and builds the prompt. The prompt has fixed safety rules and earlier turns as context only. The data sits inside random-tagged fences and is redacted when that is on. The thread then asks the chosen model, and the answer appears in a bubble. “Details: what data was used” under each answer shows the data, the exact text sent and the redaction setting.",
            thread: "Everything slow runs on a worker thread. Stop drops the pending answer; a model that is already generating finishes in the background and its result is ignored.",
            refresh: "Each new question collects fresh data, except a follow-up with no new topic, which reuses the last data for up to five minutes.",
            admin: "No.",
            safety: "Cloud models get redacted data by default (user names, computer names, addresses and paths are replaced); local models do not need it. An item you explain is sent as fenced, untrusted data like everything else, never as part of the question. Fix suggestions are checked against the allow-list and the live PC, and each waits in the approval queue. Camera frames never leave the PC and are never saved. Every failure becomes a plain-language message with a fix button.",
            concept: "Retrieval before generation",
            concept_body: "The model knows nothing about this PC. The app retrieves facts first and the model only reasons over them, which keeps answers grounded and lets you see the evidence.",
        },
        Tab::AgentSettings => PageGuide {
            title: "AI providers",
            what: "See what is ready on this PC (GitHub Copilot CLI, Ollama and its models, an OpenAI-compatible service) and pick a model with one click. Below that you can fine-tune each provider. Test connection sends a tiny request.",
            windows: "Keys and tokens are stored with CredWriteW in Windows Credential Manager (encrypted for your account by DPAPI) and read with CredReadW. HTTP uses rustls with the Windows certificate store.",
            flow: "Settings are saved to providers.json (no secrets). For Copilot the app finds copilot.exe, checks its digital signature on a locked handle, and starts it with all tools disabled, the prompt on standard input and an empty working folder. For HTTP providers it sends one JSON request with a timeout and a size limit.",
            thread: "Tests and model lists run on Job threads.",
            refresh: "“Check again” re-detects everything and lists installed Ollama models (GET /api/tags).",
            admin: "No.",
            safety: "HTTPS is required for anything that is not this PC; user names, queries and odd characters in URLs are refused; redirects are not followed. Secrets never appear in files, logs, error messages or command lines (the Copilot token is passed as an environment variable to the child process only).",
            concept: "Where secrets live",
            concept_body: "A config file is easy to copy, sync or attach to a bug report. Credential Manager keeps the key encrypted with your Windows login, so another account on the PC cannot read it and it never ends up in a backup of the settings.",
        },
        Tab::Knowledge => PageGuide {
            title: "Know my PC",
            what: "Builds a private, searchable index of the folders you choose (documents, notes, code, web pages, Word files) plus facts about this PC (hardware including the GPU, installed software, services, startup items). Chat can then answer from your own files with numbered citations, and clicking a citation opens the file or its folder. Three steps: get the search model, choose folders (native folder picker), build the index. Nothing is read until you add a folder. PDF files are listed but their text is not read yet.",
            windows: "Folders are walked with plain file APIs (links are never followed). Text comes from the file itself: UTF-8 or UTF-16 text, HTML with its tags removed, and Word .docx files (a zip of XML, unpacked with a size limit). Embeddings are made by the Ollama server on this PC (POST /api/embed); the index is one file under %LocalAppData%\\Windows Toolbox\\index. The indexer thread runs at below-normal priority and can wait until you are away (GetLastInputInfo).",
            flow: "Walk the folders → skip what is excluded, too big or the wrong type → for new or changed files only: extract text, blank out secrets, cut into chunks of about 800 tokens with overlap → embed each chunk → store text and vector. A question is embedded the same way, the closest chunks (cosine similarity) are fenced as untrusted data and handed to the chat model, which cites them as [1], [2].",
            thread: "One background indexer thread (pause, resume, stop). Searches run on a worker thread. The UI only reads progress.",
            refresh: "A quick scan for changed files (modified time and size) every 15 minutes by default, and on Index now. Unchanged files are never read or embedded again.",
            admin: "No.",
            safety: "Credential-like files and folders (.env, keys, certificates, .ssh, browser profiles, AppData, password databases) are never read, and this list cannot be switched off. Files with a private key are skipped and values after password, token or key names are blanked before anything is indexed (best effort). Embedding needs an Ollama server on this PC. File passages are untrusted data in a random-tagged fence. With a cloud model, passages leave this PC only after you agree for this session, and are redacted. Only indexed paths of safe types can be opened from a citation.",
            concept: "Retrieval-augmented generation (RAG)",
            concept_body: "A model is bad at remembering your facts and cannot know a file you changed an hour ago. So the facts go into an index next to the model: the app finds the few passages that match the question by meaning, the model answers from them, and you can see the exact file. Fine-tuning is kept for behaviour (tone, tool use), never for facts.",
        },
        Tab::Heal => PageGuide {
            title: "Self-healing",
            what: "Every few minutes (5 by default) this page checks the things that most often go wrong on a PC. It looks for an always-on automatic service that stopped. Services that Windows starts on demand or after a delay are ignored. It also checks for Ollama not answering and the system drive filling up. Other checks cover one program using most of the CPU for many minutes, a hot GPU, and a damaged settings file or Know my PC index. It also watches for this app\'s own crashes.\n\nSmall safe problems are fixed for you; anything else waits for your OK. Every check and fix is written to a log and shown as a timeline.",
            windows: "Services come from the Service Control Manager, the Ollama check is a request to 127.0.0.1:11434, disk space and processes come from the same sampler as the Dashboard, the GPU from nvidia-smi. Priority uses SetPriorityClass, services use StartService. The crash watchdog is a second, windowless copy of this program that waits on the main process handle and reads its exit code.",
            flow: "A timer starts a round of checks on a worker thread. A plain-logic engine turns what it saw into findings, applies each check's mode (Off, Ask me, Fix automatically), the cooldown and the retry limit, and lists the fixes to run. Each fix is one of six allow-listed actions and runs on its own worker thread. The result goes to the timeline and to self-healing.log.",
            thread: "The UI thread only draws and polls. Checks and fixes run on worker threads; a stuck check cannot freeze the window.",
            refresh: "Every 5 minutes by default (1 to 60), plus Check now. Only while the app is open.",
            admin: "No. Everything runs as you. A fix that Windows only allows administrators to do (starting most services) is shown as Needs your OK with plain steps; the app never raises its own rights.",
            safety: "Only six fixes exist and each is tied to its own check; the list is checked again where the fix runs. Protected Windows services and processes are never touched, no program is ever closed, nothing runs through a shell. Automatic is on only for the clearly safe ones (restart Ollama, lower a priority, restore a damaged settings file from a backup). Deleting old temp files and starting services default to Ask me. Each fix has a cooldown and a retry limit, so it never loops. Text that came from the PC (process names, log lines) is data: it is fenced and redacted before the AI chat sees it.",
            concept: "Self-healing needs limits",
            concept_body: "A fix that runs automatically can also run wrongly, again and again. So every fix here is small, undoable or asks first, is tried a few times at most with a wait in between, and gives up out loud (a line in the timeline) instead of looping. After a crash the app comes back once; after two crashes in 5 minutes it comes back in safe mode with the risky parts switched off.",
        },
        Tab::Visualize => PageGuide {
            title: "Visualize",
            what: "A live bubble map of processes (bubble size is memory, colour is CPU) and a heatmap with one tile per CPU core.",
            windows: "Windows APIs, read directly; no driver.",
            flow: "Slow work runs on a worker thread; the page draws the result when it arrives.",
            thread: "Worker thread.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. Clicking a bubble only opens that process on the Processes page.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows lets a standard user read a lot about its own processes and files. Procwell uses those APIs and says so when something needs admin.",
        },
        Tab::Memory => PageGuide {
            title: "Memory",
            what: "Physical memory split into in use, cached and free, the commit charge, kernel memory, and memory per process, with a treemap you can click into.",
            windows: "Windows APIs, read directly; no driver.",
            flow: "Slow work runs on a worker thread; the page draws the result when it arrives.",
            thread: "Worker thread.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows lets a standard user read a lot about its own processes and files. Procwell uses those APIs and says so when something needs admin.",
        },
        Tab::DiskUsage => PageGuide {
            title: "Disk usage",
            what: "Sizes of a folder and its sub-folders, as a list and a treemap.",
            windows: "Windows APIs, read directly; no driver.",
            flow: "Slow work runs on a worker thread; the page draws the result when it arrives.",
            thread: "Worker thread.",
            refresh: "Only when you press Scan. The last result stays on screen; leaving the page stops a running scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Sizes are read-only. Open in Explorer and Move to Recycle Bin (Preview) act only on a path you confirm; summaries and junctions are refused.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows lets a standard user read a lot about its own processes and files. Procwell uses those APIs and says so when something needs admin.",
        },
        Tab::Find => PageGuide {
            title: "Find file or window",
            what: "Which programs have a file open, and which program owns a window you click.",
            windows: "Windows APIs, read directly; no driver.",
            flow: "Slow work runs on a worker thread; the page draws the result when it arrives.",
            thread: "Worker thread.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. No file or program is closed.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows lets a standard user read a lot about its own processes and files. Procwell uses those APIs and says so when something needs admin.",
        },
        Tab::Trust => PageGuide {
            title: "Trust check",
            what: "Running programs and startup entries that are unsigned or whose signature is invalid, plus an optional VirusTotal hash lookup.",
            windows: "Windows APIs, read directly; no driver.",
            flow: "Slow work runs on a worker thread; the page draws the result when it arrives.",
            thread: "Worker thread.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. A VirusTotal lookup sends only the SHA-256 hash of the file you choose, and only after you turn the feature on.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows lets a standard user read a lot about its own processes and files. Procwell uses those APIs and says so when something needs admin.",
        },
        Tab::Settings => PageGuide {
            title: "Settings",
            what: "Appearance (Light, Dark or Same as Windows) and Text size (Small, Default or Large). Both used to be at the bottom of the sidebar.",
            windows: "Nothing special: the page is drawn by the app. The choices are small text files in the app's settings folder.",
            flow: "Picking a choice applies it at once and saves it to appearance.txt or text-size.txt. The saved choice is read again at the next start.",
            thread: "The UI thread only. Saving is a small file write.",
            refresh: "Nothing to refresh.",
            admin: "Nothing.",
            safety: "Only the chosen appearance and text size are written. Nothing is sent anywhere.",
            concept: "Saved preferences",
            concept_body: "A preference is useful only if it survives a restart. Procwell writes each choice to a small file and reads it back when it starts.",
        },
        Tab::Feedback => PageGuide {
            title: "Feedback & issues",
            what: "A form to report a bug, suggest an idea, ask a question or give feedback. You read the finished text, then open it as a GitHub issue in your browser, copy it, or save it to a file.",
            windows: "Nothing special: the page is drawn by the app. Send hands one fixed https address to ShellExecuteW, which opens your default browser. Windows version, CPU and graphics card come from the same read-only inventory as the Inventory page.",
            flow: "Form fields become one text. The Redactor replaces your Windows user name, PC name, profile paths, e-mail, IP and MAC addresses. The text becomes a percent-encoded github.com/.../issues/new link with the title, a label and the body. If it is too long for a link, the full text is copied to the clipboard and you paste it.",
            thread: "The UI thread only. Saving the draft is a small file write about a second after you stop typing. The inventory read for system details runs on a worker thread.",
            refresh: "The system details are built when you tick the box or press Rebuild, and are never rebuilt after you edit them by hand.",
            admin: "Nothing.",
            safety: "No network call, no token, no telemetry: the app never contacts GitHub, you submit the issue in your browser. The address is a constant in the source. System details are off until you tick the box and you can edit them first.",
            concept: "Data minimisation",
            concept_body: "The safest data is the data never collected. Details are opt-in, shown before anything leaves the app, redacted by a tested function, and only ever leave through a page you submit yourself.",
        },
        Tab::Guide => PageGuide {
            title: "Guide",
            what: "A map of Procwell: how the parts fit together, how the app starts and runs, and a shortcut to each page's explanation. A button opens the full online learning page in your browser.",
            windows: "This page is drawn by the app itself. The learning-page button uses ShellExecuteW to open a fixed https URL in your default browser.",
            flow: "The diagram is painted in egui from the same architecture the program uses: a UI thread that never waits, a 2-second sampler, a security pool, and on-demand jobs and actions, all talking to Windows.",
            thread: "The UI thread only. Opening the learning page returns immediately.",
            refresh: "Nothing to refresh — the picture is the design of the program.",
            admin: "Nothing.",
            safety: "The learning-page address is a constant in the source, not something you type, so it cannot be pointed at a different site from inside the app.",
            concept: "One local program",
            concept_body: "Procwell is a single .exe. There is no installer service and no network deployment. It runs as you, on this PC, and asks before it changes anything. The optional AI agents are part of the same program: they only send data to the model provider you choose, and their scheduled task (if you create one) just starts this .exe.",
        },
        Tab::Network => PageGuide {
            title: "Network",
            what: "TCP and UDP endpoints with local and remote address, port, state and owning process. Filter by protocol or search.",
            windows: "GetExtendedTcpTable and GetExtendedUdpTable (IP Helper) with owner PIDs, for IPv4 and IPv6.",
            flow: "Reading happens on a worker thread; the page shows the result when it arrives.",
            thread: "One worker thread per load.",
            refresh: "When you open the page or press Refresh.",
            admin: "No. Nothing here needs administrator rights; values Windows will not give are marked as not available.",
            safety: "Read-only. Nothing is changed, ended, enabled or disabled.",
            concept: "Least privilege",
            concept_body: "The app reads only what a normal user may read and says so when something needs more rights.",
        },
        Tab::Autoruns => PageGuide {
            title: "Autoruns",
            what: "Startup entries: Run and RunOnce keys, Startup folders, tasks that run at logon or boot, and auto-start services, each with its signature status.",
            windows: "Registry Run keys, the Startup folders, the task files under System32\\Tasks, and the service list.",
            flow: "Reading happens on a worker thread; the page shows the result when it arrives.",
            thread: "One worker thread per load.",
            refresh: "When you open the page or press Refresh.",
            admin: "No. Nothing here needs administrator rights; values Windows will not give are marked as not available.",
            safety: "Read-only. Nothing is changed, ended, enabled or disabled.",
            concept: "Least privilege",
            concept_body: "The app reads only what a normal user may read and says so when something needs more rights.",
        },
    }
}

fn tip_path() -> PathBuf {
    cmd::app_config_dir().join(TIP_FILE)
}

/// False while screenshots are being taken, or after the user has dismissed the tip on this PC.
pub fn should_show_tip() -> bool {
    if std::env::var_os("TOOLBOX_SHOT_DIR").is_some() {
        return false;
    }
    !tip_path().exists()
}

pub fn dismiss_tip() {
    let dir = cmd::app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(tip_path(), b"1\n");
}

impl App {
    pub(crate) fn open_explain(&mut self) {
        self.explain_open = true;
    }

    pub(crate) fn open_page_explain(&mut self, tab: Tab) {
        self.tab = tab;
        self.explain_open = true;
    }

    pub(crate) fn explain_panel(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let confirm_open = self.confirm_kill.is_some() || self.mgmt.confirm.is_some();
        if !confirm_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.explain_open = false;
            return;
        }

        let mut close = false;
        let mut goto_guide = false;
        let g = for_tab(self.tab);

        egui::Panel::right("explain")
            .exact_size(PANEL_WIDTH + 2.0) // outer size incl. stroke since egui 0.38
            .resizable(false)
            .frame(Frame::new().fill(SIDEBAR()).inner_margin(Margin::same(0)).stroke(Stroke::new(1.0_f32, BORDER())))
            .show(root, |ui| {
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 56.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space(16.0);
                    icon_badge(ui, icon::INFO, ACCENT(), 36.0);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(format!("How {} works", g.title))
                                .family(theme::semibold_family())
                                .size(theme::SECTION)
                                .color(TEXT()),
                        );
                        ui.label(caption("Plain English, from this PC's code"));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        if ui
                            .add_sized(
                                Vec2::splat(28.0),
                                egui::Button::new(RichText::new(icon::X).size(theme::SECTION).color(MUTED())).fill(Color32::TRANSPARENT),
                            )
                            .on_hover_text("Close (Esc)")
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("explain-scroll").show(ui, |ui| {
                    ui.add_space(4.0);
                    let inner = ui.available_width() - 32.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), ui.available_height()),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.vertical(|ui| {
                                    ui.set_width(inner);
                                    crate::graphics::howto_image(ui, g.title);
                                    section(ui, "What it does", g.what);
                                    section(ui, "How it works behind the scenes", "");
                                    kv(ui, "Windows", g.windows);
                                    kv(ui, "Data flow", g.flow);
                                    kv(ui, "Thread", g.thread);
                                    kv(ui, "Refresh", g.refresh);
                                    ui.add_space(6.0);
                                    section(ui, "What needs admin", g.admin);
                                    section(ui, "Safety notes", g.safety);

                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new("Engineering concept").size(11.0).color(FAINT()).family(theme::semibold_family()),
                                    );
                                    ui.add_space(6.0);
                                    notice(ui, VIOLET(), |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(icon::LIGHTBULB).size(18.0).color(VIOLET()));
                                            ui.label(semi(g.concept));
                                        });
                                        ui.add_space(4.0);
                                        ui.label(RichText::new(g.concept_body).size(13.0).color(TEXT()));
                                    });

                                    if self.tab != Tab::Guide {
                                        ui.add_space(14.0);
                                        if ui
                                            .add(egui::Button::new(
                                                RichText::new(format!("{}  Open the Guide", icon::BOOK_OPEN_TEXT)).color(TEXT()),
                                            ))
                                            .clicked()
                                        {
                                            goto_guide = true;
                                        }
                                    }
                                    ui.add_space(20.0);
                                });
                            });
                        },
                    );
                });
            });

        if close {
            self.explain_open = false;
        }
        if goto_guide {
            self.tab = Tab::Guide;
            self.explain_open = false;
        }
    }

    pub(crate) fn first_launch_tip(&mut self, ctx: &egui::Context) {
        if !self.show_tip || self.explain_open {
            return;
        }
        let mut dismiss = false;
        egui::Window::new("first-launch-tip")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::LEFT_BOTTOM, [16.0, -16.0])
            .frame(
                Frame::new()
                    .fill(CARD())
                    .stroke(Stroke::new(1.0_f32, ACCENT().gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(theme::card_shadow()),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::LIGHTBULB).size(18.0).color(ACCENT()));
                    ui.add_space(4.0);
                    ui.label(RichText::new("New here? Click How it works on any page.").size(13.5).color(TEXT()));
                    ui.add_space(10.0);
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Got it").family(theme::semibold_family()).color(ON_ACCENT()))
                                .fill(ACCENT().gamma_multiply(0.9)),
                        )
                        .clicked()
                    {
                        dismiss = true;
                    }
                    if ui.add(egui::Button::new(RichText::new(icon::X).color(MUTED())).fill(Color32::TRANSPARENT)).clicked() {
                        dismiss = true;
                    }
                });
            });
        if dismiss {
            self.show_tip = false;
            dismiss_tip();
        }
    }

    pub(crate) fn guide_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_header(ui, icon::BOOK_OPEN_TEXT, "Guide", "How Procwell works, in one place", |_| {});
        ui.horizontal_wrapped(|ui| {
            if ui.button("Show welcome screen").clicked() {
                crate::graphics::reopen_welcome(ui.ctx());
            }
            if ui.button("About Procwell").clicked() {
                crate::graphics::open_about(ui.ctx());
            }
        });

        card(ui, |ui| {
            ui.label(h2("The short version"));
            ui.add_space(6.0);
            ui.label("Procwell is one .exe. There is no installer service, no agent and no network part. It runs as you, on this PC only.");
            ui.add_space(6.0);
            ui.label("The window never waits on Windows. A sampler thread reads live numbers every 2 seconds. Security checks, inventory, logs and the like run on background jobs. Ending a process, changing a service or starting an uninstaller happens only after you confirm, on a worker thread.");
        });

        card(ui, |ui| {
            ui.label(h2("Architecture"));
            ui.add_space(4.0);
            ui.label(muted("How data moves from Windows to the window, and back for confirmed actions."));
            ui.add_space(10.0);
            architecture_diagram(ui);
        });

        card(ui, |ui| {
            ui.label(h2("App lifecycle"));
            ui.add_space(8.0);
            for (n, title, body) in [
                ("1", "Start", "Windows launches the .exe with a manifest that says asInvoker (no auto-elevation) and Per-Monitor-V2 DPI awareness."),
                ("2", "App::new", "Fonts and colours are applied, browsers are detected, the sampler thread starts, and the security scan begins. Icon extraction runs in the background."),
                ("3", "The loop", "egui calls update whenever something changes. Each frame polls channels, draws the sidebar and the current page, and handles clicks. Slow work is never done here."),
                ("4", "Close", "Closing the window drops the channels. Worker threads see the disconnected channel and stop. There is no separate stop flag."),
            ] {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 13.0, ACCENT().gamma_multiply(0.18));
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, n, FontId::new(13.0, theme::semibold_family()), ACCENT());
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semi(title));
                        ui.label(RichText::new(body).size(13.0).color(MUTED()));
                    });
                });
                ui.add_space(8.0);
            }
        });

        card(ui, |ui| {
            ui.label(h2("Explain each page"));
            ui.add_space(4.0);
            ui.label(muted("Opens that page and its How it works panel."));
            ui.add_space(10.0);
            let groups: [(&str, &[Tab]); 6] = [
                ("Monitor", &[Tab::Dashboard, Tab::Processes, Tab::System, Tab::Battery, Tab::Network]),
                (
                    "Manage",
                    &[Tab::Inventory, Tab::Software, Tab::Duplicates, Tab::Patches, Tab::Services, Tab::Events, Tab::Tasks, Tab::Autoruns],
                ),
                ("Security", &[Tab::Security, Tab::Reports]),
                ("Automate", &[Tab::Agents, Tab::AgentChat, Tab::Knowledge, Tab::AgentSettings, Tab::Heal, Tab::LocalAi]),
                ("Tools", &[Tab::Browsers]),
                ("Help", &[Tab::Guide, Tab::Feedback]),
            ];
            let mut jump = None;
            for (label, tabs) in groups {
                ui.label(RichText::new(label).size(11.0).color(FAINT()).family(theme::semibold_family()));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(8.0);
                    for &tab in tabs {
                        let g = for_tab(tab);
                        if ui.add(egui::Button::new(RichText::new(format!("{}  {}", tab_icon(tab), g.title)).color(TEXT()))).clicked() {
                            jump = Some(tab);
                        }
                    }
                });
                ui.add_space(8.0);
            }
            if let Some(tab) = jump {
                if tab == Tab::Guide {
                    self.open_explain();
                } else {
                    self.open_page_explain(tab);
                }
            }
        });

        let mut open_help = false;
        if help_guide_url().is_some() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    icon_badge(ui, icon::BOOK_OPEN_TEXT, ACCENT(), 40.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semi("Help guide"));
                        ui.label(caption("Plain-language help: first run, a tour of every page, common tasks, safety and privacy, troubleshooting. Opens in your default browser."));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{}  Open help guide", icon::ARROW_SQUARE_OUT)).color(ON_ACCENT()).family(theme::semibold_family()),
                                )
                                .fill(ACCENT().gamma_multiply(0.9)),
                            )
                            .clicked()
                        {
                            open_help = true;
                        }
                    });
                });
            });
        }
        if let (true, Some(url)) = (open_help, help_guide_url()) {
            self.status = match cmd::open_uri(&url) {
                Ok(()) => "Opened the help guide in your browser".to_owned(),
                Err(e) => e,
            };
        }
        let mut open_learn = false;
        if learn_page_url().is_some() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    icon_badge(ui, icon::GRADUATION_CAP, VIOLET(), 40.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semi("Full learning page"));
                        ui.label(caption(
                            "Architecture, feature walkthroughs, engineering lessons and practice tasks. Opens in your default browser.",
                        ));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{}  Open learning page", icon::ARROW_SQUARE_OUT))
                                        .color(ON_ACCENT())
                                        .family(theme::semibold_family()),
                                )
                                .fill(ACCENT().gamma_multiply(0.9)),
                            )
                            .clicked()
                        {
                            open_learn = true;
                        }
                    });
                });
            });
        }
        if let (true, Some(url)) = (open_learn, learn_page_url()) {
            self.status = match cmd::open_uri(&url) {
                Ok(()) => "Opened the learning page in your browser".to_owned(),
                Err(e) => e,
            };
        }
    }
}

fn section(ui: &mut Ui, heading: &str, body: &str) {
    ui.label(RichText::new(heading).size(11.0).color(FAINT()).family(theme::semibold_family()));
    if !body.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(body).size(13.5).color(TEXT()));
    }
    ui.add_space(12.0);
}

fn kv(ui: &mut Ui, key: &str, value: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(key).size(theme::CAPTION).family(theme::semibold_family()).color(ACCENT()));
    ui.label(RichText::new(value).size(13.5).color(TEXT()));
    ui.add_space(8.0);
}

fn tab_icon(tab: Tab) -> &'static str {
    match tab {
        Tab::Dashboard => icon::SQUARES_FOUR,
        Tab::Processes => icon::LIST_BULLETS,
        Tab::System => icon::CHART_LINE_UP,
        Tab::Battery => icon::BATTERY_FULL,
        Tab::Network => icon::NETWORK,
        Tab::Autoruns => icon::PLAY_CIRCLE,
        Tab::Inventory => icon::DESKTOP_TOWER,
        Tab::Software => icon::PACKAGE,
        Tab::Duplicates => icon::STACK,
        Tab::Patches => icon::BANDAIDS,
        Tab::Services => icon::GEAR_SIX,
        Tab::Events => icon::LIST_MAGNIFYING_GLASS,
        Tab::Tasks => icon::CALENDAR_DOTS,
        Tab::Security => icon::SHIELD_CHECK,
        Tab::Reports => icon::FILE_TEXT,
        Tab::Browsers => icon::GLOBE_SIMPLE,
        Tab::Agents => icon::ROBOT,
        Tab::AgentChat => icon::CHAT_CIRCLE_DOTS,
        Tab::AgentSettings => icon::PLUGS_CONNECTED,
        Tab::Knowledge => icon::LAPTOP,
        Tab::Heal => icon::HEARTBEAT,
        Tab::LocalAi => icon::GRADUATION_CAP,
        Tab::Guide => icon::BOOK_OPEN_TEXT,
        Tab::Visualize => icon::CHART_BAR,
        Tab::Memory => icon::MEMORY,
        Tab::DiskUsage => icon::HARD_DRIVES,
        Tab::Find => icon::MAGNIFYING_GLASS,
        Tab::Trust => icon::SEAL_CHECK,
        Tab::Feedback => icon::LIGHTBULB,
        Tab::Settings => icon::GEAR_SIX,
    }
}

fn architecture_diagram(ui: &mut Ui) {
    let w = ui.available_width();
    let h = 268.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    let rel = |x: f32, y: f32, bw: f32, bh: f32| {
        Rect::from_min_size(Pos2::new(rect.left() + w * x, rect.top() + h * y), Vec2::new(w * bw, h * bh))
    };

    let sampler = rel(0.00, 0.00, 0.31, 0.22);
    let scan = rel(0.345, 0.00, 0.31, 0.22);
    let jobs = rel(0.69, 0.00, 0.31, 0.22);
    let ui_box = rel(0.145, 0.40, 0.71, 0.22);
    let win = rel(0.145, 0.78, 0.71, 0.22);

    draw_node(&p, sampler, ACCENT(), "Sampler", "every 2 seconds");
    draw_node(&p, scan, VIOLET(), "Security scan", "pool of 4 workers");
    draw_node(&p, jobs, GREEN(), "Jobs", "on first open");
    draw_node(&p, ui_box, ACCENT(), "UI thread", "draw, poll, handle clicks");
    draw_node(&p, win, MUTED(), "Windows", "Win32, WMI, registry, tools");

    let gap = 8.0;
    arrow(
        &p,
        mid_bottom(sampler) + Vec2::new(0.0, 1.0),
        Pos2::new(ui_box.left() + ui_box.width() * 0.22, ui_box.top() - 1.0),
        ACCENT(),
        "Stats",
    );
    arrow(&p, mid_bottom(scan) + Vec2::new(0.0, 1.0), Pos2::new(ui_box.center().x, ui_box.top() - 1.0), VIOLET(), "checks");
    arrow(
        &p,
        mid_bottom(jobs) + Vec2::new(0.0, 1.0),
        Pos2::new(ui_box.right() - ui_box.width() * 0.22, ui_box.top() - 1.0),
        GREEN(),
        "loads",
    );
    arrow(&p, mid_bottom(ui_box) + Vec2::new(0.0, 1.0), mid_top(win) - Vec2::new(0.0, 1.0), MUTED(), "confirmed actions");
    let _ = gap;
}

fn mid_bottom(r: Rect) -> Pos2 {
    Pos2::new(r.center().x, r.bottom())
}
fn mid_top(r: Rect) -> Pos2 {
    Pos2::new(r.center().x, r.top())
}

fn draw_node(p: &egui::Painter, rect: Rect, color: Color32, title: &str, detail: &str) {
    p.rect_filled(rect, CornerRadius::same(10), CARD());
    p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0_f32, color.gamma_multiply(0.45)), egui::StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, color);
    p.text(
        Pos2::new(rect.left() + 16.0, rect.center().y - 8.0),
        Align2::LEFT_CENTER,
        title,
        FontId::new(13.5, theme::semibold_family()),
        TEXT(),
    );
    p.text(Pos2::new(rect.left() + 16.0, rect.center().y + 10.0), Align2::LEFT_CENTER, detail, FontId::proportional(11.5), MUTED());
}

fn arrow(p: &egui::Painter, from: Pos2, to: Pos2, color: Color32, label: &str) {
    let stroke = Stroke::new(1.4_f32, color.gamma_multiply(0.85));
    p.line_segment([from, to], stroke);
    let dir = (to - from).normalized();
    let tip = to;
    let back = tip - dir * 8.0;
    let left = Vec2::new(-dir.y, dir.x) * 4.5;
    p.add(egui::Shape::convex_polygon(vec![tip, back + left, back - left], color.gamma_multiply(0.9), Stroke::NONE));
    if !label.is_empty() {
        let mid = from + (to - from) * 0.5;
        let side = Vec2::new(-dir.y, dir.x) * 10.0;
        p.text(mid + side, Align2::CENTER_CENTER, label, FontId::proportional(11.0), color);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_learning_page_address_is_a_plain_web_address_when_set() {
        if let Some(u) = super::learn_page_url() {
            assert_eq!(crate::safety::check_open_uri(&u), Ok(crate::safety::OpenKind::Web));
        }
    }
}
