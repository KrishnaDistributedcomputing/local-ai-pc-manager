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
            windows: "Windows read-only counters for running programs, CPU, memory, disks and network.",
            flow: "Procwell checks your PC every few seconds in the background and keeps the latest numbers ready. This page shows that snapshot and fills in the security score as checks finish.",
            thread: "Background checks. The window never waits on Windows; it only shows what was already read.",
            refresh: "Every 2 seconds while this page is in front and the window is visible and in focus; every 10 seconds otherwise (that keeps the usage history and the self-healing checks going while using almost no CPU).",
            admin: "Nothing. A few process details may be hidden if you are not an administrator.",
            safety: "Read-only. The dashboard never changes a setting or ends a process. Review only opens the Processes page with that program selected, and Explain opens Chat; ending or lowering a process happens on the Processes page and asks first.",
            concept: "Fast drawing and background sampling",
            concept_body: "The window redraws often, so drawing must stay quick. Reading Windows happens in the background; the page only ever shows a finished snapshot.",
        },
        Tab::Processes => PageGuide {
            title: "Processes",
            what: "Every running program, sorted by CPU, memory or disk I/O. You can lower a process's priority or end it, after you confirm.",
            windows: "Windows lists of running programs. To lower priority or end a program, Procwell talks to Windows directly after you confirm — never through a command shell.",
            flow: "The list is the latest background reading. When you click a row, the app remembers the process ID, name and when that program started. After you confirm, a background task opens the process, checks that it is still the same program, then acts.",
            thread: "List: background reading. End process and set priority: a separate background task (same pattern as Services). The status bar updates when the task finishes.",
            refresh: "Automatic, every 2 seconds. A successful action also refreshes the list immediately.",
            admin: "Not for your own processes. Elevated processes return “access denied” unless you run Procwell as administrator.",
            safety: "Protected system processes (PID 0–4, this app, csrss.exe and similar) cannot be ended. Windows recycles PIDs: if the name or start time no longer matches, nothing is changed. Ending a process loses unsaved data in it.",
            concept: "Process IDs can be reused",
            concept_body: "A process ID is only a number, and Windows reuses numbers. Between your click and the action, that ID could belong to a different program, even one with the same name. The app compares the executable name and the start time captured when you selected the row, and always closes its connection to the process.",
        },
        Tab::System => PageGuide {
            title: "System Monitor",
            what: "A 60-second history of CPU (including per core), memory and pagefile, disks and network throughput, plus heavy-usage alerts.",
            windows: "The same live Windows counters as the Dashboard, kept for the last 60 seconds.",
            flow: "Each sample stores a point (CPU, memory, network, disk I/O). Speeds are deltas: (bytes now − bytes then) ÷ real elapsed seconds. Points older than 60 seconds are dropped, so memory use stays constant.",
            thread: "Background reading every 2 seconds. Alerts are calculated in the window when a new snapshot arrives.",
            refresh: "Automatic, every 2 seconds.",
            admin: "Nothing. Some process names or paths may be hidden without administrator rights.",
            safety: "Read-only. Alerts only appear after a process stays over the threshold for the hold time (default 10 seconds), so a brief spike is ignored.",
            concept: "Deltas, rates and a ring buffer",
            concept_body: "Most OS numbers are cumulative counters (“bytes received since boot”). A rate needs two readings and the time between them, measured rather than assumed. The chart is a ring buffer: push at the back, drop from the front, never grow forever.",
        },
        Tab::Battery => PageGuide {
            title: "Battery",
            what: "This page shows how full the battery is and whether it is charging. It shows how fast it charges or drains (in watts) and the time left or to full. It also shows how worn the battery is (full-charge capacity against the capacity it had when new, plus charge cycles). It also shows battery saver, the power mode, a 24 hour / 7 day charge chart and plain-language notes. A PC without a battery says so and shows nothing else.",
            windows: "Windows battery reporting (charge, health, cycles), whether the PC is plugged in, and your selected power mode from the registry.",
            flow: "A background reader checks the battery every 10 seconds (every 3 seconds while this page or the Dashboard tile is in front) and keeps the latest reading. Each reading feeds the usage history averages (charge, plugged in, charging, watts) used by the chart.",
            thread: "Background battery reader. The window only shows the last reading.",
            refresh: "Every 3 seconds while this page is in front; every 10 seconds otherwise. A PC without a battery is looked at again every 10 minutes.",
            admin: "Nothing.",
            safety: "Read-only. The two buttons only open Windows' own battery saver or power mode settings page after you confirm; this app never changes a power plan, a power mode or any other setting. Time left is an estimate (capacity divided by the present rate); \"programs using the most power\" is a CPU-based estimate because Windows gives no per-program power reading. Self-healing watches the battery but only tells you.",
            concept: "Capacity, health and wear",
            concept_body: "A battery's health is what it holds when full now compared with what it held when new; wear is the rest. Lithium-ion batteries lose capacity with every charge cycle and with heat, so the figure falls slowly over years. Rates come from voltage times current, so they change with what the PC is doing; that is why the time left jumps around.",
        },
        Tab::Browsers => PageGuide {
            title: "Launch",
            what: "Finds Edge, Chrome, Firefox and Brave, and the Microsoft Office programs (Word, Excel, PowerPoint, Outlook, OneNote, Access, Publisher, Visio, Project and Teams) that are installed, and starts one with a click. Browsers can open an address you type; Office programs can start in safe mode or open a recent document.",
            windows: "Official registry install paths and standard Program Files folders; Office version info, the Store Teams app and your Office recent-document lists. Programs start by full path only. Icons are read from each program's file in the background. Nothing uses cmd, PowerShell or a pasted command string.",
            flow: "Everything is detected once at startup (and again on Rescan). A browser address is checked, then handed to the browser as one safe argument. Office starts from its executable path, in Microsoft's safe mode, or with one local document you pick — never as text pasted into a shell command.",
            thread: "Detection at startup. Icons load in the background; the window shows them when ready. Launch returns immediately.",
            refresh: "The Rescan button. Icons reload in the background afterwards.",
            admin: "Nothing.",
            safety: "Browser addresses starting with “-” or “/”, or containing spaces, quotes or unusual schemes, are rejected, and only http and https are allowed. Recent Office files are offered only when they are plain local paths to existing Word, Excel or PowerPoint documents; macro-enabled files, network paths, web addresses and anything else in those lists are ignored. The checks run again when you click. Teams opens through Windows' Store app launcher with a fixed app id.",
            concept: "Safe program startup",
            concept_body: "Browsers treat some characters as switches. Procwell checks addresses and paths first and passes each one as a single, separate argument to the real program — never as one string run through cmd or PowerShell.",
        },
        Tab::Security => PageGuide {
            title: "Security",
            what: "Eleven read-only checks (Defender, firewall, UAC, updates, BitLocker, RDP, SMBv1, guest account, startup programs, suspicious processes, listening ports) and a weighted score.",
            windows: "The registry, whether Procwell is running as administrator, digital signatures, programs listening on the network, BitLocker status, and Windows Defender status using a fixed built-in script (not text you type).",
            flow: "At scan time, up to four checks run in parallel in the background. Results appear on the page as each check finishes. Buttons only open the matching Windows Settings page.",
            thread: "Background scan with up to four workers at once. The window never runs a check itself.",
            refresh: "Automatically at startup, when you press Rescan, or when you open this tab and the last scan is more than two minutes old.",
            admin: "The page works without administrator rights. BitLocker status, some process paths and some port owners need admin. The badge in the sidebar shows which you are.",
            safety: "Nothing here changes a setting. Defender and other scripts are fixed in the app, not built from your input. Network port lists are read with strict size limits.",
            concept: "Least privilege and parallel checks",
            concept_body: "Procwell runs as your user unless you started it as administrator, and only asks Windows for the access each check needs. Up to four checks run at once so the scan finishes sooner. One failed check shows a warning instead of stopping the whole page.",
        },
        Tab::Inventory => PageGuide {
            title: "Inventory",
            what: "Hardware, firmware and operating system of this PC: model, serial, CPU, memory modules, disk health, GPUs, BIOS and motherboard, Secure Boot, and network adapters.",
            windows: "Windows' hardware inventory service for model, CPU, memory, disks, graphics and similar facts; the registry and other readers when a query is missing or fails.",
            flow: "The first time you open this page, a background job runs the queries. Each query is independent: one failure is noted and the rest still render.",
            thread: "One background job. Windows management queries can take seconds, so they never run on the window thread.",
            refresh: "The Refresh button, or the first time the page is opened.",
            admin: "Nothing.",
            safety: "Read-only. No firmware or hardware settings are changed.",
            concept: "Windows management queries",
            concept_body: "Windows keeps a hardware and software inventory database. Queries can fail on some PCs; when they do, the page still shows what it can from the registry and other readers, with a note.",
        },
        Tab::Software => PageGuide {
            title: "Software",
            what: "Installed programs, with version, publisher, install date and size. You can search, sort, open Programs and Features, or start a program's own uninstaller after you confirm.",
            windows: "The official Installed programs lists in the registry (all-users 32-bit and 64-bit, and per-user). Uninstall starts each program's own uninstaller or Windows Installer with a checked product code; Windows may show UAC. Nothing uses cmd or a pasted uninstall string.",
            flow: "A background job reads those lists, skips hidden updates and system components, and de-duplicates by name and version. Before uninstall, the command is checked and rebuilt from safe parts — the raw registry text is never run through a shell.",
            thread: "Background job for the list. Another background task for uninstall, after confirmation.",
            refresh: "The Refresh button, or automatically after a started uninstall.",
            admin: "Listing needs no admin. Machine-wide uninstalls may prompt through UAC.",
            safety: "Uninstall commands were written by another vendor's installer and could be edited on your PC. The confirmation shows exactly what will run. Only a real local uninstall program or a rebuilt Windows Installer command with a validated product code is started; programs outside Program Files and Windows get a warning.",
            concept: "32-bit and 64-bit install lists",
            concept_body: "64-bit Windows keeps separate install lists for 32-bit and 64-bit programs. Procwell reads all of them. Because uninstall strings can be unsafe, each one is checked and rebuilt before anything runs.",
        },
        Tab::Duplicates => PageGuide {
            title: "Duplicate apps",
            what: "Finds programs that are installed more than once (several versions, 32-bit and 64-bit copies, a Store copy next to a classic one, a per-user copy next to an all-users one), It recommends which copy to keep and why. You can then remove the extra ones safely. Nothing is ticked for you.",
            windows: "The same installed-program registry lists as Software, Microsoft Store apps for your account, running programs, startup registry entries, your default apps per file type and, as administrator, recent program-run dates. Removal uses each program's uninstaller, Store uninstall, or a system restore point — not manual file deletion by Procwell.",
            flow: "A scan builds a name from each entry (version, 32/64-bit, locale and Preview removed), groups the same name and publisher, protects side-by-side families, and picks the copy to keep (the one in use, else the newest). Review lists the exact commands. The run then creates a restore point and, for each item in turn, re-reads everything, refuses if anything changed, runs the uninstaller, waits for its exit code and checks that the entry is gone. It stops at the first problem and writes an audit log.",
            thread: "Background job for the scan and review. A separate background task for the run, which reports progress to the page.",
            refresh: "Scan again, or automatically after a run.",
            admin: "Listing needs none. Removing all-users copies, creating a restore point and reading Prefetch need administrator rights; without them the page says so and refuses instead of half-working.",
            safety: "No file is deleted by this app. Only a real local uninstall program or a rebuilt Windows Installer command is started, and the review shows it exactly. Runtime libraries, drivers, Office parts, system components and Procwell itself are never offered for removal. Every item is re-checked right before it runs.",
            concept: "Grouping by a normalised key, and re-checking before acting",
            concept_body: "Two names are the same app when they match after removing what changes between builds. The list you reviewed can be stale by the time you click, so the run re-reads the machine before every uninstaller and refuses anything that differs from what you saw.",
        },
        Tab::LocalAi => PageGuide {
            title: "How models work",
            what: "A beginner's guide to the models behind Chat and Know my PC. It covers tokens, Ollama, how Chat uses PC facts, retrieval (RAG), fine-tuning, and bringing a trained model back into Ollama.",
            windows: "Nothing beyond the page itself. The only live value is your graphics card name and video memory, read the same way as on the Dashboard.",
            flow: "Mostly static text, with a small calculator that estimates whether a model fits in your graphics memory. The sizes and settings it quotes match what Chat and Know my PC use.",
            thread: "The window thread only; the page does no heavy work.",
            refresh: "Not needed.",
            admin: "Nothing.",
            safety: "Read-only. The page does not start Ollama, download a model or change a setting.",
            concept: "Retrieval versus training",
            concept_body: "A model's knowledge is fixed when it is trained. Retrieval adds knowledge at question time by handing the right passages to the model, which is why it can cite and update instantly. Fine-tuning changes behaviour, not facts you can later look up.",
        },
        Tab::Patches => PageGuide {
            title: "Patches",
            what: "Installed Windows updates (hotfixes), when the last one was installed, whether a restart is pending, and buttons that open Windows Update — nothing is installed from here.",
            windows: "Windows' official list of installed updates; registry flags when a restart is pending. Buttons open the Windows Update settings page only.",
            flow: "A background job lists hotfixes, sorts the newest first, and checks the reboot-pending keys. This page never calls Windows Update to install anything.",
            thread: "One background job.",
            refresh: "The Refresh button, or the first time the page is opened.",
            admin: "Nothing to view the list.",
            safety: "Read-only. “Open Windows Update” only opens Settings. You decide what to install there.",
            concept: "Reading versus changing the system",
            concept_body: "Listing installed updates is safe. Installing them is your choice in Windows. This list covers Windows servicing updates; Store apps and some drivers or features are tracked elsewhere.",
        },
        Tab::Services => PageGuide {
            title: "Services",
            what: "Windows services: status, start type and account. You can start, stop or restart a service, or change its start type, after you confirm.",
            windows: "Windows' built-in service list and Service Control Manager. Start, stop and configuration changes go through Windows only, after you confirm.",
            flow: "A background job loads the list. After confirmation, a background task asks Windows to change the service, with only the rights needed, and waits up to 30 seconds for the new state.",
            thread: "Background job for the list. A separate task for actions; stopping a service can take a while, so it never blocks the window.",
            refresh: "The Refresh button, and automatically after a successful action.",
            admin: "Viewing works without administrator rights. Starting, stopping or changing the start type needs admin. The yellow notice on the page says so.",
            safety: "About 40 critical services (RPC, LSA, event log, firewall, Defender, Windows Update, and others) are protected and cannot be changed, even if a UI bug tried. Dependents, a missing service, or access denied are turned into plain sentences.",
            concept: "Windows service connections",
            concept_body: "The app opens a connection to the Service Control Manager only for as long as needed and always closes it, even on errors. Stopping is asynchronous: Windows accepts the request first; the app waits until the service has actually stopped, up to a timeout.",
        },
        Tab::Events => PageGuide {
            title: "Event Logs",
            what: "Recent Critical, Error and Warning events from System or Application, and audit failures from the Security log, for the last 24 hours or 7 days.",
            windows: "The official Windows Event Log query tool from System32, called with fixed arguments only — not a command shell or text you type.",
            flow: "The filter is built from fixed rules plus how far back you chose — never from free text you typed. The Security log uses audit-failure events. At most the newest 500 events are shown.",
            thread: "A background job for each log and time range you pick.",
            refresh: "When you change the log or the range, or press Refresh.",
            admin: "System and Application: no. The Security log needs administrator rights; without them the page says so.",
            safety: "Read-only. The query uses only built-in log names and a time range you chose from buttons — never free text run as part of a shell command.",
            concept: "Fixed queries, not pasted commands",
            concept_body: "Procwell calls the log tool by full path with separate, fixed arguments and a time limit. The log name and range come from choices you already made on the page, not from a box whose contents could change the command.",
        },
        Tab::Tasks => PageGuide {
            title: "Scheduled Tasks",
            what: "Every Task Scheduler job, with status, next run, author and action. Tasks that run from Temp, AppData or Downloads are flagged. You can enable or disable a task after you confirm.",
            windows: "The official Task Scheduler tools from System32 to list tasks and to enable or disable them — fixed arguments only, never cmd or a pasted command line.",
            flow: "A background job parses the CSV. Header text is localised, so columns are read by position. Repeated headers and tasks with several triggers are de-duplicated. Flagged tasks are sorted first.",
            thread: "Background job for the list. Another task to enable or disable, after confirmation.",
            refresh: "The Refresh button, and automatically after a successful change.",
            admin: "Listing needs no admin. Changing system tasks usually does; access denied is explained in the status bar.",
            safety: "The task path is checked before Windows is asked (it must look like a real task path and must not contain a quote). Built-in Windows tasks get an extra warning. Flagged does not mean malicious — it means “worth a look”.",
            concept: "Separate arguments and stable columns",
            concept_body: "Task names stay separate from command switches so a name cannot hijack the tool. Columns are read by position so the list still works when Windows shows headers in another language.",
        },
        Tab::Reports => PageGuide {
            title: "Reports",
            what: "A self-contained HTML health report (inventory, security, top consumers, drives, patches, software) plus a CSV with the same data, saved under Documents\\Windows Toolbox Reports and opened for you. Nothing is uploaded.",
            windows: "Your Documents folder (including OneDrive if you use it). The HTML report opens in your default browser. New report files get unique names so nothing existing is overwritten.",
            flow: "Export first makes sure inventory, software, patches and the security scan are loaded. When they are ready, a background task writes both files and opens the HTML. The status bar shows the path.",
            thread: "Data is collected in the background like on those pages. Writing and opening also run in the background so the window does not freeze.",
            refresh: "The Export report button.",
            admin: "Nothing. The report includes whatever this account could already read.",
            safety: "Names and messages from your PC are escaped in the HTML, and the report cannot run scripts. Spreadsheet cells that could be mistaken for formulas are neutralised for Excel. Files are created new and the report never leaves this PC.",
            concept: "Safe report formatting",
            concept_body: "Process names, log lines and publishers are treated as untrusted. Procwell escapes them for web and spreadsheet formats so they cannot run code or break the layout when you open the files.",
        },
        Tab::Agents => PageGuide {
            title: "Agents",
            what: "Agents run regular checks for you. Each one has a schedule, a list of read-only tools (snapshot, top processes, security scan, event errors, patches, services, flagged tasks, software, health report) and instructions. The app collects the data, a model explains it, and you get a summary, a severity, recommendations and, if you allowed it, proposed actions waiting for approval.",
            windows: "The same read-only Windows sources as Events, Tasks, Security and the rest (live PC stats, logs, registry, inventory). Approved actions only lower a program's priority or restart a service through Windows. Running when the app is closed uses a per-user scheduled task; notifications use the system tray.",
            flow: "Each run collects read-only PC data, asks the model, checks the answer, and waits for your approval.\n\nOn schedule, the app notices an agent is due. It gathers the data itself; the model never runs tools. It sends fixed safety rules, your instructions, and the data, kept separate.\n\nOne request goes to your chosen provider. The answer is checked against the allow-list and the live PC. The run is saved and proposals wait for you.",
            thread: "A background scheduler checks every 20 seconds and runs one agent at a time. Gathering data, calling the model and running approved actions never block the window.",
            refresh: "Automatic. History and approvals are re-read every 30 seconds, so runs from the scheduled task appear too.",
            admin: "No. Lowering the priority of an elevated process or restarting a service may need administrator rights; the action then fails and nothing changes.",
            safety: "Data from your PC can contain misleading text (for example in an event message). The app keeps that text clearly marked as data, not instructions, and never lets the model run commands. Actions are off by default; each proposal needs your click after the app re-checks it.",
            concept: "Untrusted data and limited actions",
            concept_body: "A model cannot reliably tell instructions from data, so the safe design assumes misleading text may appear sometimes. The defence is to limit what the model can do: read-only data chosen by the app, only two narrow actions behind an allow-list, protection lists and identity checks, and your approval every time.",
        },
        Tab::AgentChat => PageGuide {
            title: "Chat with your PC",
            what: "Ask a question in plain words and pick a model from the list (models on this PC are marked “On this PC”, online ones “Cloud”). The app chooses the read-only data that fits the question, a model explains it, and the answer appears as a chat bubble. Follow-up questions keep the conversation.\n\nThree helpers use the same chat. Explain this buttons (Processes, Event Logs, Services, Security) ask what an item is and whether to worry. Suggest fixes under an answer asks for fixes limited to two allowed actions, which wait for your approval. Analyze crashes reads recent crashes, blue screens and reliability history. With Use my files on, answers come from your indexed files (see Know my PC) and cite them as [1], [2].",
            windows: "The same read-only PC data as Agents: live stats, top programs, security scan, recent errors, updates, scheduled tasks, and crash and reliability history from Windows' logs and reporting folders. Chat changes nothing. Suggest fixes can only propose lowering priority or restarting a service for your approval. Local models come from Ollama on this PC; cloud Copilot is used only when Microsoft's official Copilot command-line tool is installed.",
            flow: "You ask a question → the app picks matching read-only data → a background task gathers it and prepares the request with fixed safety rules and earlier turns for context only. PC data is kept separate from your words and redacted when that setting is on. The model answers and the reply appears in a bubble. “Details: what data was used” under each answer shows the data, what was sent and whether redaction was on.",
            thread: "Slow work runs in the background. Stop cancels the pending answer; if a model is already generating, it finishes in the background and that result is ignored.",
            refresh: "Each new question collects fresh data, except a follow-up with no new topic, which reuses the last data for up to five minutes.",
            admin: "No.",
            safety: "Cloud models get redacted data by default (user names, computer names, addresses and paths are replaced); local models do not need it. An item you explain is sent as separate, untrusted data like everything else, never as part of your question. Fix suggestions are checked against the allow-list and the live PC, and each waits in the approval queue. Every failure becomes a plain-language message with a fix button.",
            concept: "Retrieval before generation",
            concept_body: "The model knows nothing about this PC. The app retrieves facts first and the model only reasons over them, which keeps answers grounded and lets you see the evidence.",
        },
        Tab::AgentSettings => PageGuide {
            title: "Models",
            what: "See what is ready on this PC (GitHub Copilot CLI, Ollama and its models, an OpenAI-compatible service) and pick a model with one click. Below that you can fine-tune each provider. Test connection sends a tiny request.",
            windows: "API keys and tokens in Windows Credential Manager, encrypted for your Windows account. HTTPS to cloud services uses Windows' trusted certificate list.",
            flow: "Non-secret settings are saved to a local providers file. For Copilot, Procwell finds Microsoft's signed tool, checks its signature, and talks to it with add-on actions turned off. For web providers it sends one small test request with a time and size limit.",
            thread: "Tests and model lists run in the background.",
            refresh: "“Check again” re-detects providers and refreshes the list of models installed in Ollama on this PC.",
            admin: "No.",
            safety: "HTTPS is required for anything that is not this PC; unsafe URLs are refused and redirects are not followed. Secrets stay in Credential Manager and never appear in settings files, logs or on-screen error text.",
            concept: "Where secrets live",
            concept_body: "A config file is easy to copy, sync or attach to a bug report. Credential Manager keeps the key encrypted with your Windows login, so another account on the PC cannot read it and it never ends up in a backup of the settings.",
        },
        Tab::Knowledge => PageGuide {
            title: "Know my PC",
            what: "Builds a private, searchable index of the folders you choose (documents, notes, code, web pages, Word files) plus facts about this PC (hardware including the GPU, installed software, services, startup items). Chat can then answer from your own files with numbered citations, and clicking a citation opens the file or its folder. Three steps: get the search model, choose folders (native folder picker), build the index. Nothing is read until you add a folder. PDF files are listed but their text is not read yet.",
            windows: "Only folders you pick, read file by file (shortcuts to other locations are not followed). Text and HTML files, simplified web pages and Word documents are read on the PC. Search vectors are built by Ollama on this PC. The index is one file in Procwell's local data folder. Indexing runs at low priority and can pause until you are away from the keyboard.",
            flow: "Walk the folders → skip what is excluded, too big or the wrong type → for new or changed files only: extract text, blank out secrets, cut into chunks of about 800 tokens with overlap → embed each chunk → store text and vector. A question is embedded the same way; the closest matching chunks are sent as separate, untrusted excerpts to the chat model, which cites them as [1], [2].",
            thread: "One background indexer (pause, resume, stop). Searches run in the background. The window only shows progress.",
            refresh: "A quick scan for changed files (modified time and size) every 15 minutes by default, and on Index now. Unchanged files are never read or embedded again.",
            admin: "No.",
            safety: "Credential-like files and folders (.env, keys, certificates, .ssh, browser profiles, AppData, password databases) are never read, and this list cannot be switched off. Files with a private key are skipped and values after password, token or key names are blanked before anything is indexed (best effort). Embedding needs an Ollama server on this PC. File passages are treated as untrusted data, kept separate from your question. With a cloud model, passages leave this PC only after you agree for this session, and are redacted. Only indexed paths of safe types can be opened from a citation.",
            concept: "Search your files at question time",
            concept_body: "A model is bad at remembering your facts and cannot know a file you changed an hour ago. So the facts go into an index next to the model: the app finds the few passages that match the question by meaning, the model answers from them, and you can see the exact file. Fine-tuning is kept for behaviour (tone, tool use), never for facts.",
        },
        Tab::Heal => PageGuide {
            title: "Self-healing",
            what: "Every few minutes (5 by default) this page checks the things that most often go wrong on a PC. It looks for an always-on automatic service that stopped. Services that Windows starts on demand or after a delay are ignored. It also checks for Ollama not answering and the system drive filling up. Other checks cover one program using most of the CPU for many minutes, a hot GPU, and a damaged settings file or Know my PC index. It also watches for this app\'s own crashes.\n\nSmall safe problems are fixed for you; anything else waits for your OK. Every check and fix is written to a log and shown as a timeline.",
            windows: "Windows services, a local check that Ollama on this PC is responding, disk space and programs from the same live readings as the Dashboard, and NVIDIA graphics status when available. Fixes use Windows to lower priority or start services — not a shell. A small second copy of Procwell watches for crashes and reads the exit code.",
            flow: "On a timer, a background task runs a round of checks. The app turns what it saw into findings, applies each check's mode (Off, Ask me, Fix automatically), cooldown and retry limit, and lists fixes to run. Each fix is one of six allowed actions and runs on its own background task. Results go to the timeline and to self-healing.log.",
            thread: "The window only draws and updates status. Checks and fixes run in the background; a slow check cannot freeze the window.",
            refresh: "Every 5 minutes by default (1 to 60), plus Check now. Only while the app is open.",
            admin: "No. Everything runs as you. A fix that Windows only allows administrators to do (starting most services) is shown as Needs your OK with plain steps; the app never raises its own rights.",
            safety: "Only six fixes exist and each is tied to its own check; the list is checked again where the fix runs. Protected Windows services and processes are never touched, no program is ever closed, nothing runs through a command shell. Automatic is on only for the clearly safe ones (restart Ollama, lower a priority, restore a damaged settings file from a backup). Deleting old temp files and starting services default to Ask me. Each fix has a cooldown and a retry limit, so it never loops. Text from the PC (process names, log lines) is kept as separate data and redacted before Chat sees it.",
            concept: "Self-healing needs limits",
            concept_body: "A fix that runs automatically can also run wrongly, again and again. So every fix here is small, undoable or asks first, is tried a few times at most with a wait in between, and gives up out loud (a line in the timeline) instead of looping. After a crash the app comes back once; after two crashes in 5 minutes it comes back in safe mode with the risky parts switched off.",
        },
        Tab::Visualize => PageGuide {
            title: "Visualize",
            what: "A live bubble map of processes (bubble size is memory, colour is CPU) and a heatmap with one tile per CPU core.",
            windows: "Standard Windows read-only queries about running programs and hardware; no extra driver.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "Background task.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. Clicking a bubble only opens that process on the Processes page.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows exposes a lot of process and file information to a normal user account. Procwell reads only what your account allows and tells you when administrator rights would be needed.",
        },
        Tab::Memory => PageGuide {
            title: "Memory",
            what: "Physical memory split into in use, cached and free, the commit charge, kernel memory, and memory per process, with a treemap you can click into.",
            windows: "Standard Windows read-only memory and process information; no extra driver.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "Background task.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows exposes a lot of process and file information to a normal user account. Procwell reads only what your account allows and tells you when administrator rights would be needed.",
        },
        Tab::DiskUsage => PageGuide {
            title: "Disk usage",
            what: "Sizes of a folder and its sub-folders, as a list and a treemap.",
            windows: "Standard Windows folder size queries; no extra driver.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "Background task.",
            refresh: "Only when you press Scan. The last result stays on screen; leaving the page stops a running scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Sizes are read-only. Open in Explorer and Move to Recycle Bin (Preview) act only on a path you confirm; summaries and junctions are refused.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows exposes a lot of process and file information to a normal user account. Procwell reads only what your account allows and tells you when administrator rights would be needed.",
        },
        Tab::Find => PageGuide {
            title: "Find file or window",
            what: "Which programs have a file open, and which program owns a window you click.",
            windows: "Standard Windows queries for open files and which program owns a window; no extra driver.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "Background task.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. No file or program is closed.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows exposes a lot of process and file information to a normal user account. Procwell reads only what your account allows and tells you when administrator rights would be needed.",
        },
        Tab::Trust => PageGuide {
            title: "Trust check",
            what: "Running programs and startup entries that are unsigned or whose signature is invalid, plus an optional VirusTotal hash lookup.",
            windows: "Standard Windows signature checks on programs and startup entries; optional online lookup sends only a file fingerprint, not the file itself.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "Background task.",
            refresh: "When you open the page or press Refresh / Scan.",
            admin: "Works as a standard user. Items Windows only shows to administrators are counted as not readable.",
            safety: "Read-only. A VirusTotal lookup sends only the SHA-256 hash of the file you choose, and only after you turn the feature on.",
            concept: "Inspection without administrator rights",
            concept_body: "Windows exposes a lot of process and file information to a normal user account. Procwell reads only what your account allows and tells you when administrator rights would be needed.",
        },
        Tab::Settings => PageGuide {
            title: "Settings",
            what: "Appearance (Light, Dark or Same as Windows) and Text size (Small, Default or Large). Both used to be at the bottom of the sidebar.",
            windows: "Nothing special: the page is drawn by the app. The choices are small text files in the app's settings folder.",
            flow: "Picking a choice applies it at once and saves it to appearance.txt or text-size.txt. The saved choice is read again at the next start.",
            thread: "The window thread only. Saving is a small file write.",
            refresh: "Nothing to refresh.",
            admin: "Nothing.",
            safety: "Only the chosen appearance and text size are written. Nothing is sent anywhere.",
            concept: "Saved preferences",
            concept_body: "A preference is useful only if it survives a restart. Procwell writes each choice to a small file and reads it back when it starts.",
        },
        Tab::Feedback => PageGuide {
            title: "Feedback & issues",
            what: "A form to report a bug, suggest an idea, ask a question or give feedback. You read the finished text, then open it as a GitHub issue in your browser, copy it, or save it to a file.",
            windows: "The form is drawn by the app. Send opens your browser to one fixed GitHub new-issue address. Optional PC details come from the same read-only inventory as the Inventory page.",
            flow: "Form fields become one text. The Redactor replaces your Windows user name, PC name, profile paths, e-mail, IP and MAC addresses. The text becomes a percent-encoded github.com/.../issues/new link with the title, a label and the body. If it is too long for a link, the full text is copied to the clipboard and you paste it.",
            thread: "The window thread only. Saving the draft is a small file write about a second after you stop typing. Reading system details for the form runs in the background.",
            refresh: "The system details are built when you tick the box or press Rebuild, and are never rebuilt after you edit them by hand.",
            admin: "Nothing.",
            safety: "No network call, no token, no telemetry: the app never contacts GitHub, you submit the issue in your browser. The address is a constant in the source. System details are off until you tick the box and you can edit them first.",
            concept: "Data minimisation",
            concept_body: "The safest data is the data never collected. Details are opt-in, shown before anything leaves the app, redacted by a tested function, and only ever leave through a page you submit yourself.",
        },
        Tab::Guide => PageGuide {
            title: "Guide",
            what: "A map of Procwell: how the parts fit together, how the app starts and runs, and a shortcut to each page's explanation. A button opens the full online learning page in your browser.",
            windows: "Drawn by the app. The learning-page button opens a fixed https address in your default browser.",
            flow: "The diagram matches how the program is built: a responsive window, readings every 2 seconds, security scans in parallel, and heavier tasks on demand, all talking to Windows.",
            thread: "The window thread only. Opening the learning page returns immediately.",
            refresh: "Nothing to refresh — the picture is the design of the program.",
            admin: "Nothing.",
            safety: "The learning-page address is a constant in the source, not something you type, so it cannot be pointed at a different site from inside the app.",
            concept: "One local program",
            concept_body: "Procwell is a single .exe. There is no installer service and no network deployment. It runs as you, on this PC, and asks before it changes anything. Optional Agents are part of the same program: they only send data to the model provider you choose, and their scheduled task (if you create one) just starts this .exe.",
        },
        Tab::Network => PageGuide {
            title: "Network",
            what: "TCP and UDP endpoints with local and remote address, port, state and owning process. Filter by protocol or search.",
            windows: "Windows' official tables of active TCP and UDP connections, including which program owns each, for IPv4 and IPv6.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "One background task per load.",
            refresh: "When you open the page or press Refresh.",
            admin: "No. Nothing here needs administrator rights; values Windows will not give are marked as not available.",
            safety: "Read-only. Nothing is changed, ended, enabled or disabled.",
            concept: "Least privilege",
            concept_body: "The app reads only what a normal user may read and says so when something needs more rights.",
        },
        Tab::Autoruns => PageGuide {
            title: "Autoruns",
            what: "Startup entries: Run and RunOnce keys, Startup folders, tasks that run at logon or boot, and auto-start services, each with its signature status.",
            windows: "Registry startup entries, Startup folder shortcuts, scheduled task definitions Windows keeps under System32, and services set to start automatically.",
            flow: "Reading runs in the background; the page updates when results arrive.",
            thread: "One background task per load.",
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
                            RichText::new(how_it_works_heading(g.title))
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
            ui.label("The window stays responsive. Live numbers are read every 2 seconds in the background. Heavier work such as security scans, inventory and logs runs separately. Ending a process, changing a service or starting an uninstaller only happens after you confirm.");
        });

        card(ui, |ui| {
            ui.label(h2("Architecture"));
            ui.add_space(4.0);
            ui.label(muted("How information moves from Windows to what you see, and back when you confirm an action."));
            ui.add_space(10.0);
            architecture_diagram(ui);
        });

        card(ui, |ui| {
            ui.label(h2("App lifecycle"));
            ui.add_space(8.0);
            for (n, title, body) in [
                ("1", "Start", "Windows starts Procwell as your user (it does not ask for administrator rights automatically) and scales the window for your display."),
                ("2", "Setup", "The app loads fonts and colours, finds installed browsers, starts reading live PC numbers every 2 seconds, and begins the security scan. Icons load in the background."),
                ("3", "While open", "The window redraws when something changes, shows the sidebar and current page, and handles your clicks. Slow work always runs in the background."),
                ("4", "Close", "Closing the window tells background tasks to stop. They finish cleanly without a separate shutdown button."),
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

/// Panel heading for the How it works strip. Titles that already start with "How "
/// (for example "How models work") are used as-is so they are not doubled.
fn how_it_works_heading(title: &str) -> String {
    let t = title.trim();
    if t.to_ascii_lowercase().starts_with("how ") {
        t.to_owned()
    } else {
        format!("How {t} works")
    }
}

/// Relative layout used by the Guide architecture diagram (width and height of the canvas).
fn architecture_layout(origin: Pos2, w: f32, h: f32) -> ArchitectureLayout {
    let rel =
        |x: f32, y: f32, bw: f32, bh: f32| Rect::from_min_size(Pos2::new(origin.x + w * x, origin.y + h * y), Vec2::new(w * bw, h * bh));
    let sampler = rel(0.00, 0.00, 0.31, 0.20);
    let scan = rel(0.345, 0.00, 0.31, 0.20);
    let jobs = rel(0.69, 0.00, 0.31, 0.20);
    // Extra vertical room so arrow labels clear the node borders.
    let ui_box = rel(0.145, 0.42, 0.71, 0.20);
    let win = rel(0.145, 0.80, 0.71, 0.20);
    ArchitectureLayout {
        sampler,
        scan,
        jobs,
        ui_box,
        win,
        arrows: [
            ArrowSpec {
                from: mid_bottom(sampler) + Vec2::new(0.0, 2.0),
                to: Pos2::new(ui_box.left() + ui_box.width() * 0.22, ui_box.top() - 2.0),
                color: ACCENT(),
                label: "numbers",
                along: 0.55,
                side: 16.0,
            },
            ArrowSpec {
                from: mid_bottom(scan) + Vec2::new(0.0, 2.0),
                to: Pos2::new(ui_box.left() + ui_box.width() * 0.42, ui_box.top() - 2.0),
                color: VIOLET(),
                label: "checks",
                along: 0.42,
                side: -20.0,
            },
            ArrowSpec {
                from: mid_bottom(jobs) + Vec2::new(0.0, 2.0),
                to: Pos2::new(ui_box.right() - ui_box.width() * 0.22, ui_box.top() - 2.0),
                color: GREEN(),
                label: "loads",
                along: 0.58,
                side: 18.0,
            },
            ArrowSpec {
                from: mid_bottom(ui_box) + Vec2::new(0.0, 2.0),
                to: mid_top(win) - Vec2::new(0.0, 2.0),
                color: MUTED(),
                label: "confirmed actions",
                along: 0.55,
                // Fully clear of the vertical shaft (half the label width + padding).
                side: 78.0,
            },
        ],
    }
}

struct ArrowSpec {
    from: Pos2,
    to: Pos2,
    color: Color32,
    label: &'static str,
    along: f32,
    side: f32,
}

struct ArchitectureLayout {
    sampler: Rect,
    scan: Rect,
    jobs: Rect,
    ui_box: Rect,
    win: Rect,
    arrows: [ArrowSpec; 4],
}

fn architecture_diagram(ui: &mut Ui) {
    let w = ui.available_width();
    let h = 288.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    let layout = architecture_layout(rect.min, w, h);

    draw_node(&p, layout.sampler, ACCENT(), "Live readings", "every 2 seconds");
    draw_node(&p, layout.scan, VIOLET(), "Security scan", "up to 4 at once");
    draw_node(&p, layout.jobs, GREEN(), "Page loads", "when you open");
    draw_node(&p, layout.ui_box, ACCENT(), "Window", "draw and handle clicks");
    draw_node(&p, layout.win, MUTED(), "Windows", "registry, logs, services");

    for a in &layout.arrows {
        arrow(&p, a.from, a.to, a.color, a.label, a.along, a.side);
    }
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

const ARROW_LABEL_SIZE: f32 = 11.0;

/// Approximate painted size of an arrow label (proportional font, no wrap).
fn approx_arrow_label_size(label: &str) -> Vec2 {
    Vec2::new(label.chars().count() as f32 * ARROW_LABEL_SIZE * 0.55, ARROW_LABEL_SIZE * 1.25)
}

/// Side offset large enough that a centre-aligned label clears the shaft by `pad` pixels.
fn cleared_label_side(from: Pos2, to: Pos2, label: &str, requested: f32, pad: f32) -> f32 {
    let delta = to - from;
    let len = delta.length().max(1.0);
    let dir = delta / len;
    let size = approx_arrow_label_size(label);
    // Extent of a centre-aligned box along the shaft normal.
    let half_along_normal = (size.x * 0.5) * dir.y.abs() + (size.y * 0.5) * dir.x.abs();
    let min_clear = half_along_normal + pad;
    let sign = if requested < 0.0 { -1.0 } else { 1.0 };
    sign * requested.abs().max(min_clear)
}

fn arrow_label_center(from: Pos2, to: Pos2, label_along: f32, label_side: f32) -> Pos2 {
    let along = from + (to - from) * label_along.clamp(0.15, 0.85);
    let dir = (to - from).normalized();
    along + Vec2::new(-dir.y, dir.x) * label_side
}

#[cfg(test)]
fn arrow_label_rect(from: Pos2, to: Pos2, label: &str, label_along: f32, label_side: f32) -> Rect {
    let side = cleared_label_side(from, to, label, label_side, 8.0);
    Rect::from_center_size(arrow_label_center(from, to, label_along, side), approx_arrow_label_size(label))
}

/// True when the open segment from→to comes within `pad` of `r` (sample-based).
#[cfg(test)]
fn segment_near_rect(from: Pos2, to: Pos2, r: Rect, pad: f32) -> bool {
    let expanded = r.expand(pad);
    let n = 24;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let p = from + (to - from) * t;
        if expanded.contains(p) {
            return true;
        }
    }
    false
}

fn arrow(p: &egui::Painter, from: Pos2, to: Pos2, color: Color32, label: &str, label_along: f32, label_side: f32) {
    let stroke = Stroke::new(1.4_f32, color.gamma_multiply(0.85));
    p.line_segment([from, to], stroke);
    let dir = (to - from).normalized();
    let tip = to;
    let back = tip - dir * 8.0;
    let left = Vec2::new(-dir.y, dir.x) * 4.5;
    p.add(egui::Shape::convex_polygon(vec![tip, back + left, back - left], color.gamma_multiply(0.9), Stroke::NONE));
    if !label.is_empty() {
        let side = cleared_label_side(from, to, label, label_side, 8.0);
        let pos = arrow_label_center(from, to, label_along, side);
        p.text(pos, Align2::CENTER_CENTER, label, FontId::proportional(ARROW_LABEL_SIZE), color);
    }
}

#[cfg(test)]
mod tests {
    use crate::Tab;

    fn all_guide_tabs() -> [Tab; 30] {
        [
            Tab::Dashboard,
            Tab::Browsers,
            Tab::Processes,
            Tab::System,
            Tab::Battery,
            Tab::Security,
            Tab::Inventory,
            Tab::Software,
            Tab::Duplicates,
            Tab::Patches,
            Tab::Services,
            Tab::Events,
            Tab::Tasks,
            Tab::Reports,
            Tab::Agents,
            Tab::AgentChat,
            Tab::AgentSettings,
            Tab::Knowledge,
            Tab::Heal,
            Tab::Network,
            Tab::Autoruns,
            Tab::LocalAi,
            Tab::Guide,
            Tab::Feedback,
            Tab::Settings,
            Tab::Visualize,
            Tab::Memory,
            Tab::DiskUsage,
            Tab::Find,
            Tab::Trust,
        ]
    }

    #[test]
    fn page_guide_user_visible_fields_have_no_markdown() {
        for tab in all_guide_tabs() {
            let g = super::for_tab(tab);
            let fields = [
                ("title", g.title),
                ("what", g.what),
                ("windows", g.windows),
                ("flow", g.flow),
                ("thread", g.thread),
                ("refresh", g.refresh),
                ("admin", g.admin),
                ("safety", g.safety),
                ("concept", g.concept),
                ("concept_body", g.concept_body),
            ];
            for (name, value) in fields {
                assert!(!value.contains("**"), "Tab::{tab:?} field {name} must not contain '**': {value}");
                assert!(!value.contains('`'), "Tab::{tab:?} field {name} must not contain backticks: {value}");
            }
        }
    }

    #[test]
    fn how_it_works_heading_avoids_doubling_how() {
        assert_eq!(super::how_it_works_heading("Dashboard"), "How Dashboard works");
        assert_eq!(super::how_it_works_heading("How models work"), "How models work");
        assert_eq!(super::how_it_works_heading("How Chat works"), "How Chat works");
    }

    #[test]
    fn architecture_arrow_labels_clear_their_shafts() {
        use eframe::egui::Pos2;
        let layout = super::architecture_layout(Pos2::new(0.0, 0.0), 720.0, 288.0);
        for a in &layout.arrows {
            let side = super::cleared_label_side(a.from, a.to, a.label, a.side, 8.0);
            let rect = super::arrow_label_rect(a.from, a.to, a.label, a.along, a.side);
            assert!(
                !super::segment_near_rect(a.from, a.to, rect, 1.0),
                "label {:?} (side {side}) intersects shaft from {:?} to {:?}",
                a.label,
                a.from,
                a.to
            );
            // Labels that leave a top-row node must sit clear of that node's bottom edge.
            if a.label == "loads" {
                assert!(
                    rect.top() >= layout.jobs.bottom() + 4.0,
                    "loads label too close to Page loads bottom: label top {}, node bottom {}",
                    rect.top(),
                    layout.jobs.bottom()
                );
            }
        }
    }

    #[test]
    fn the_learning_page_address_is_a_plain_web_address_when_set() {
        if let Some(u) = super::learn_page_url() {
            assert_eq!(crate::safety::check_open_uri(&u), Ok(crate::safety::OpenKind::Web));
        }
    }
}
