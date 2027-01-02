# Procwell Help Guide

Procwell is a free Windows program that shows what your PC is doing, explains it in plain words, and helps you fix things safely. It runs only on your own PC, it is one file with no installer, and it never changes anything unless you click a button and confirm.

*Formerly Process Manager, Local AI PC Manager and Windows Toolbox.* This guide matches the development app described in `FEATURE_MAP.md` (currently 0.16.1). Published downloads on GitHub may still be an older release such as 0.14.0.

**On this page**

1. [Download and start Procwell](#1-download-and-start-procwell)
2. [Your first run](#2-your-first-run)
3. [A tour of the app](#3-a-tour-of-the-app)
4. [Common tasks](#4-common-tasks)
5. [Headless snapshots (for scripts and AI agents)](#5-headless-snapshots-for-scripts-and-ai-agents)
6. [Using Procwell with Claude, Copilot and VS Code](#6-using-procwell-with-claude-copilot-and-vs-code)
7. [Safety and privacy](#7-safety-and-privacy)
8. [Where Procwell keeps its data](#8-where-procwell-keeps-its-data)
9. [Troubleshooting and FAQ](#9-troubleshooting-and-faq)
10. [Uninstall](#10-uninstall)

---

## 1. Download and start Procwell

1. Open the [Releases page](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases) and download the newest **procwell-…-win32-x64.exe**. (Releases before 0.11.0 call the file *process-manager-…*; it is the same program.)
2. Put it in a folder you own, for example `C:\Tools\`. Avoid running it straight from *Downloads*.
3. Double-click it. You do not need administrator rights and nothing is installed.

### The SmartScreen warning

Windows may show a blue box, **"Windows protected your PC"**. That happens because the file is signed with a self-signed certificate, not one from a paid authority, and the file is new to Windows. It does not mean the file is bad, but check before you continue:

1. In PowerShell, in the folder with the file, run `Get-FileHash .\procwell-0.14.0-win32-x64.exe -Algorithm SHA256` (or the matching name from the release you downloaded).
2. Compare the result with the SHA-256 written on the release page. If it is different, **do not run the file**.
3. If it matches, click **More info**, then **Run anyway**.

If a browser or antivirus held the file back, right-click the file, choose **Properties**, tick **Unblock** and press OK (only after the hash matched).

---

## 2. Your first run

- The Procwell window opens on the **Dashboard**. The left side is a menu of pages, grouped as Monitor, Manage, Security, Automate, Tools and Help.
- A short tip appears once. You can close it.
- Everything you see is **read-only** until you click a button such as *End process* or *Stop service*. Those buttons always show what will happen and ask you to confirm first.
- Some pages (starting or stopping services, removing programs for all users) need administrator rights. Procwell does not ask for them by itself. If you need them, close it, right-click the file and choose **Run as administrator**.
- Press the **How it works** button at the top of a page, or open **Guide** in the menu, to read what the page does and how it stays safe.

![Dashboard](screenshots/dashboard.png)

*The pictures in this guide come from the demo build with made-up data.*

---

## 3. A tour of the app

### Monitor

| Page | What it is for |
| --- | --- |
| **Dashboard** | ![How Dashboard works](images/howto-dashboard.webp) A live overview: CPU, memory, disk and network, the programs using the most, your security score, and a plain-language note on what has been using your PC over the last 7 days, with a **Review** button for the biggest users. |
| **Processes** | ![How Processes works](images/howto-processes.webp) Every running program, sorted by CPU, memory or disk activity, with a **Signature** column (signed, signed by a Windows catalog, unsigned, invalid). Switch to **Tree** to see which program started which. Select a program to see its details: image path, start time, threads, handles, integrity level, loaded DLLs and a **Command line** that stays on this PC only (press **Reveal**; it is never put in snapshots, MCP or AI prompts). **Find DLL** lists the programs that have a given DLL or file loaded. **Suspend**, **Resume** and **End process tree** each ask you to confirm first. Fields that Windows only shows to administrators say *access denied (needs admin)*. Select one to lower its priority (so it slows down less important work), end it, or press **Explain this** to ask the AI chat what it is. **Export snapshot** saves the whole list as files (see [section 5](#5-headless-snapshots-for-scripts-and-ai-agents)). |
| **Network** | ![How Network works](images/howto-network.webp) TCP and UDP connections and listening ports, with the local and remote address and port, the state and the program that owns each one. Filter by TCP, UDP or listening, or search by program, address or port. |
| **System Monitor** | The last 60 seconds of CPU (also per core), memory, disks and network as charts, with alerts for heavy use. |
| **Visualize** | A live bubble map of running programs: bigger bubbles use more memory, and the colour goes from blue (idle) to red (busy). Hover a bubble for details and click it to open the program. Below it, a heatmap with one tile per CPU core. |
| **Memory** | ![How Memory works](images/howto-memory.webp) Where your memory goes: in use, cached and free, the commit charge, kernel memory and memory per program, with a treemap you can click into. |
| **Battery** | Charge, charging or draining speed in watts, time left, how worn the battery is (compared with when it was new) and charge cycles, plus a 24-hour and 7-day chart. |

![Processes](screenshots/processes.png)

### Manage

| Page | What it is for |
| --- | --- |
| **Inventory** | Your hardware and Windows: model, serial number, processor, memory, disk health, graphics, BIOS, Secure Boot and network adapters. |
| **Software** | Installed programs with version, publisher, date and size. Search, sort, open *Programs and Features*, or start a program's own uninstaller after you confirm. |
| **Duplicate apps** | Finds programs installed twice (different versions, 32-bit and 64-bit, Store and classic) and recommends which copy to keep. Removal is careful: it shows the exact command, tries to create a restore point and keeps an audit log. |
| **Patches** | Installed Windows updates, when the last one was installed, whether a restart is waiting, and buttons that open Windows Update. Nothing is installed from here. |
| **Services** | ![How Services works](images/howto-services.webp) Windows services with status, start type and account. You can start, stop, restart or change the start type after you confirm. About 40 critical services are protected and cannot be changed. |
| **Event Logs** | ![How Event Logs works](images/howto-event-logs.webp) Recent critical, error and warning events from the System and Application logs, and failed sign-ins from the Security log (last 24 hours or 7 days). |
| **Scheduled Tasks** | ![How Scheduled Tasks works](images/howto-scheduled-tasks.webp) Every Task Scheduler job with status, next run and what it runs. Jobs that start from Temp, AppData or Downloads are flagged. You can enable or disable one after you confirm. |
| **Startup entries** | ![How Startup entries works](images/howto-startup.webp) Read-only list of what starts automatically: Run and RunOnce entries, Startup folders, scheduled tasks that run at logon or boot, and services that start automatically, each with its program and signature status. Unsigned entries are highlighted. Scheduled tasks are read from the task files when Windows allows it, otherwise with schtasks.exe, which works without administrator rights. |
| **Disk usage** | ![How Disk usage works](images/howto-disk-usage.webp) Choose a folder or drive and press **Scan** to see which sub-folders and files use the space, as a treemap and a list. Click a folder to open it; **Back** goes up. Select an item to **Open in Explorer**, or **Move to Recycle Bin (Preview)** after you confirm the exact path. Summary rows and links cannot be recycled; if Windows has no Recycle Bin for that drive, the move is refused instead of permanently deleting. |
| **Find file or window** | If Windows says a file is in use, choose the file and press **Find** to see which programs have it open. Or press **Find window's process** and click any window to see which program owns it (Esc cancels). |

### Security

| Page | What it is for |
| --- | --- |
| **Trust check** | Running programs and startup entries that are unsigned or have a signature that does not verify, with a hint when they live in Temp, Downloads or AppData. Unsigned does not mean harmful. Optionally, check a file's SHA-256 hash on VirusTotal (see below). |
| **Security** | ![How Security works](images/howto-security.webp) Eleven read-only checks (Defender, firewall, UAC, updates, BitLocker, Remote Desktop, SMBv1, guest account, startup programs, suspicious processes, listening ports) and a score out of 100. Each warning says what it means and how to fix it. |
| **Reports** | A health report as a web page plus a spreadsheet (CSV), saved in *Documents\Windows Toolbox Reports* and opened for you. Nothing is uploaded. |

![Security](screenshots/security.png)

### Automate (AI, optional)

These pages use an AI model. You do not need them to use the rest of Procwell. By default they use **Ollama** on your own PC, so your questions stay on the PC. Cloud models are labelled and Procwell asks before it sends anything from your files to one.

| Page | What it is for |
| --- | --- |
| **Chat with your PC** | ![How Chat with your PC works](images/howto-chat-with-pc.webp) Ask a question in plain words ("why is my PC slow?"). Procwell picks the read-only data that fits, and the model explains it. |
| **Know my PC** | A private, searchable index of folders you choose, so Chat can answer from your own documents and show you the file name. You can delete the index at any time. |
| **Agents** | Scheduled checks (for example a daily health check) that write a summary. Anything they suggest waits in an approval queue for you. |
| **Self-healing** | ![How Self-healing works](images/howto-self-healing.webp) Every few minutes it checks the things that often go wrong (a stopped service, a nearly full system drive, Ollama not answering) and explains each finding: what it means and what to do. Safe fixes ask first. |
| **AI providers** | Shows which AI tools are ready on this PC (Ollama, GitHub Copilot CLI, an OpenAI-compatible service) and lets you pick a model. API keys are kept in Windows Credential Manager. |
| **How local AI works** | A beginner's guide to tokens, context, Ollama, retrieval and fine-tuning. |

![Self-healing](screenshots/self-healing.png)

### Tools and Help

| Page | What it is for |
| --- | --- |
| **Launch** | Starts Edge, Chrome, Firefox, Brave and the installed Microsoft Office programs, with safe mode and recent files. |
| **Guide** | A map of how Procwell works, a shortcut to every page's explanation, and a link to this help guide. |
| **Feedback & issues** | A form to report a bug or an idea. You read the finished text, then open it as a GitHub issue, copy it or save it to a file. Nothing is sent without you pressing a button. |

---

### Finding things quickly (v0.13.0)

- The **Dashboard** has a **Quick actions** row: *Find what is using CPU*, *See network connections*, *Manage startup entries*, *Check security* and *Create a report*.
- In the sidebar, the **AI**, **Tools** and **Help** groups start folded. Click a group name to show or hide its pages.
- Buttons with a red outline, such as **End process…**, stop or remove something. Procwell always asks before doing it.

### Appearance

Procwell starts in **Light** mode. To change it, open **Settings** (the gear near the bottom of the sidebar) and use **Appearance**: **Light**, **Dark**, or **Same as Windows**, which follows the Windows app colour mode. Your choice is remembered. If you never picked one, Procwell uses Light.

### Pictures at the top of each page

From version 0.15.0, most pages start with a wide illustration, and the page title and its buttons sit on the left side of it. The illustrations and the app icon were generated with ChatGPT (GPT-6.3 Astra). In a short window the illustration gets smaller, and in a very short window it is hidden so the page data stays visible. A page without an illustration yet shows the normal title. The pictures look the same in Light and Dark mode.

### Pictures in How it works

From version 0.15.0, the **How it works** panel of these pages starts with an illustration of what the page does. The illustrations were made with Gemini. They are:

| Page | Illustration |
| --- | --- |
| **Dashboard** | ![How Dashboard works](images/howto-dashboard.webp) |
| **Processes** | ![How Processes works](images/howto-processes.webp) |
| **Network** | ![How Network works](images/howto-network.webp) |
| **Memory** | ![How Memory works](images/howto-memory.webp) |
| **Services** | ![How Services works](images/howto-services.webp) |
| **Event Logs** | ![How Event Logs works](images/howto-event-logs.webp) |
| **Scheduled Tasks** | ![How Scheduled Tasks works](images/howto-scheduled-tasks.webp) |
| **Startup entries** | ![How Startup entries works](images/howto-startup.webp) |
| **Disk usage** | ![How Disk usage works](images/howto-disk-usage.webp) |
| **Security** | ![How Security works](images/howto-security.webp) |
| **Chat with your PC** | ![How Chat with your PC works](images/howto-chat-with-pc.webp) |
| **Self-healing** | ![How Self-healing works](images/howto-self-healing.webp) |

### Welcome screen and About

The first time you start this version, a welcome screen introduces Procwell. Press **Get started** or **Skip** to close it; it is shown only once. To see it again, open **Guide** and press **Show welcome screen**. **About Procwell** on the same page shows the version and credits.

Some pages show a small illustration when there is nothing to show, while data is loading, when something could not be read, or when everything is fine (for example Security when every check passes).

To make text larger or smaller, use **Text size** under Settings: **Small**, **Default** or **Large**. Your choice is remembered. You can also press Ctrl+plus or Ctrl+minus to zoom, and Ctrl+0 to go back to 100%.

## 4. Common tasks

### Find out what is slowing the PC

1. Open the **Dashboard**. The "What is using your PC" note names the biggest users over the last 7 days.
2. Open **Processes** and click **CPU** or **Memory** in *Sort by*. The programs at the top are the busiest right now. A browser often appears many times because every tab is a process.
3. Select a program and press **Explain this** to see what it is and whether to worry.
4. Check **System Monitor** to see whether the load is steady or comes in bursts, and **Security → startup programs** for things that start with Windows.
5. If you want help, open **Chat with your PC** and ask "why is my PC slow?".

### End a process safely

1. Open **Processes** and select the program. Lower its priority first (**Set Below normal** or **Set Idle (lowest)**): it keeps running but gets out of the way.
2. To stop it, press **End process…** and read the box. Unsaved work in that program is lost.
3. Windows and security programs (for example *lsass*, *csrss*, *svchost* and Defender) are marked **Protected** and cannot be ended from Procwell. Procwell also checks that the program is still the same one right before it ends it, because Windows reuses process numbers.

### Check battery health

Open **Battery**. *Health* compares what the battery holds when full today with what it held when new. A value below about 80% means it is noticeably worn. *Cycles* is how many full charges it has had. The chart shows how fast it drains.

### See and manage startup apps

Programs that start with Windows are listed under **Security** (the *startup programs* check) and, for jobs scheduled by Windows, under **Scheduled Tasks**. To turn an app off, use Windows *Settings → Apps → Startup*. Procwell can open that page for an AI assistant on request, but it never changes startup settings on its own.

### Export a snapshot of all processes

1. Open **Processes** and press **Export snapshot**.
2. Procwell writes two files, one JSON file (for programs and AI) and one Markdown report (for people and AI), in `%LocalAppData%\Windows Toolbox\snapshots\`.
3. Press **Open folder** to see them.

The snapshot (schema version 2 since v0.12.0) has the host (Windows version, CPU, memory, uptime) and every process: PID, parent, name, program path, CPU %, memory, start time, status and digital signature, plus simple flags (*high_cpu*, *high_memory*, *running_from_temp*). It also lists the network endpoints and the startup entries, with signatures. It never contains command lines.

---

## 5. Headless snapshots (for scripts and AI agents)

Procwell can take a snapshot with no window at all, from a terminal, a script or Task Scheduler:

```
procwell.exe --snapshot                       (JSON and Markdown, default folder)
procwell.exe --snapshot --format json         (only JSON; md and both also work)
procwell.exe --snapshot --out D:\Snapshots    (another folder)
procwell.exe --snapshot --stdout              (print the JSON, write no files)
```

It prints the paths it wrote and exits with code 0. File names look like `snapshot-20261214T184005Z.json` (UTC time). Nothing is overwritten.

**Every 15 minutes with Task Scheduler** (the standard `schtasks` form; adjust the path):

```
schtasks /Create /TN "Procwell snapshot" /SC MINUTE /MO 15 /TR "\"C:\Tools\procwell.exe\" --snapshot --format both --out D:\Snapshots"
```

Old files are not deleted for you (each pair is about 150 KB, so 15-minute snapshots use about 15 MB a day). To keep a week:

```
forfiles /P "D:\Snapshots" /M snapshot-*.* /D -7 /C "cmd /c del @path"
```

**A prompt for an AI agent:**

> Read the newest file in D:\Snapshots (JSON, schema in docs/snapshot.schema.json). Tell me if anything is wrong: processes flagged high_cpu or high_memory, anything running_from_temp, a process that appears many times, or memory use above 85%. Compare with the previous snapshot if there is one. Answer in five lines or fewer and suggest what to look at first. Do not end any process.

The format is documented in [snapshot.schema.json](snapshot.schema.json). More on the AI side is in [MCP.md](MCP.md).

---

## 6. Using Procwell with Claude, Copilot and VS Code

Procwell can act as an **MCP server**, which is how AI assistants ask it about your PC. It is read-only by default. Step-by-step setup for each assistant is in the README: [Use with AI assistants](../README.md#use-with-ai-assistants). In short:

- **Claude Desktop:** double-click the `procwell-<version>.mcpb` from the latest Releases page (for example `procwell-0.14.0.mcpb`), or add Procwell to `claude_desktop_config.json`.
- **Claude Code:** `claude mcp add procwell -- C:\Tools\procwell.exe --mcp`.
- **GitHub Copilot in VS Code:** install the **Procwell** extension (it registers the server for you), or add `.vscode/mcp.json`.
- **The VS Code extension** also adds views for processes, system, battery and health, a status bar, and the command **Procwell: Export Snapshot**.

Try asking: *"Why is my PC slow?"*, *"How is my battery?"*, *"What starts with Windows?"* or *"Take a process snapshot and tell me what looks odd."*

`--allow-actions` is **optional and off by default**. Without it, assistants can only read. With it they can ask to end a program or open a Windows Settings page, and you must confirm each one.

---

## 7. Safety and privacy

- **Local first.** Procwell has no account, no telemetry and no server of its own. The AI pages use Ollama on your PC by default.
- **What is hidden from AI assistants.** Everything the MCP server and snapshots return passes through a redactor first. It replaces your Windows user name (with `<user>`), the PC name (`<pc>`), profile folder paths, e-mail addresses and IP and MAC addresses. Disk usage answers also replace other people's profile folder names with placeholders such as `<profile-1>` and `<current profile>`. **Command lines and environment variables are never read**, because they often hold passwords.
- **What redaction cannot do.** It matches your own user and PC name and common patterns. A program called after a project, customer or person's name, or a file path that holds a secret of another kind, is shown as it is. Look at a snapshot before sharing it outside your PC.
- **Actions always ask.** Ending a process, changing a service, removing an app and the optional AI actions show the exact thing they will do and wait for your confirmation. Windows and security programs are refused. Nothing runs with extra rights and no shell command typed by an AI is ever run.
- **Logs.** Actions requested through MCP, and refusals, are written to `%AppData%\Windows Toolbox\mcp-actions.log` (the VS Code command *Procwell: Open MCP Action Log* opens it). The duplicate-apps tool keeps an audit log (see section 8).
- **VirusTotal (optional).** VirusTotal lookups are off until you save your own VirusTotal API key on the Trust check page and turn them on. The key is kept in Windows Credential Manager. A lookup happens only when you press **Check on VirusTotal** for one file, and it sends only the SHA-256 fingerprint of that file, never the file or its path. VirusTotal shows fingerprints to its users. **Turn off and delete key** removes the key after you confirm. AI assistants cannot use VirusTotal through Procwell.
- **Signature.** Unless you use an official signed release, the program is signed with a self-signed certificate. Check the SHA-256 on the release page.

More detail: [SECURITY.md](../SECURITY.md) and [SECURITY_REVIEW.md](SECURITY_REVIEW.md).

---

## 8. Where Procwell keeps its data

The folders are still called **Windows Toolbox** (the app's first name), so settings from earlier versions carry over. Open them by pasting the path into the File Explorer address bar.

| What | Where |
| --- | --- |
| Settings, agents, AI provider list, start-up and crash logs, MCP action log | `%AppData%\Windows Toolbox\` |
| Appearance (Light, Dark or Same as Windows) | `%LocalAppData%\Windows Toolbox\appearance.txt` |
| Text size (Small, Default or Large) | `%LocalAppData%\Windows Toolbox\text-size.txt` |
| **Snapshots** | `%LocalAppData%\Windows Toolbox\snapshots\` |
| Know my PC index | `%LocalAppData%\Windows Toolbox\index\` |
| Usage history (7 days) | `%LocalAppData%\Windows Toolbox\usage-history\` |
| Self-healing log | `%LocalAppData%\Windows Toolbox\self-healing.log` |
| Duplicate-apps audit log | `%LocalAppData%\Windows Toolbox\duplicate-apps-audit.log` |
| Feedback reports you saved | `%LocalAppData%\Windows Toolbox\feedback\` |
| Reports (HTML and CSV) | `Documents\Windows Toolbox Reports\` |
| API keys and tokens | Windows Credential Manager: LLM keys use names that begin with `WindowsToolbox/`; the optional VirusTotal key is `Procwell/virustotal-api-key` |
| Scheduled agent tasks | Task Scheduler, folder `\Windows Toolbox\` |

---

## 9. Troubleshooting and FAQ

**Nothing appears when I start it.** Run `procwell.exe --diag` from a terminal, then read `startup.log` and `crash.log` in `%AppData%\Windows Toolbox\`. On old graphics drivers, virtual machines or Remote Desktop try `procwell.exe --renderer=glow`.

**SmartScreen blocks it.** See [section 1](#the-smartscreen-warning). Check the hash, then *More info → Run anyway*.

**Some buttons are greyed out or say they need administrator rights.** Services and some removals need it. Close Procwell, right-click it and choose *Run as administrator*.

**Can I end any process?** No. Windows and security programs are protected.

**Does it send my data anywhere?** No, unless you pick a cloud AI model yourself, and then it asks before sending your own file text. See [section 7](#7-safety-and-privacy).

**Does it need the internet?** No. Only the optional AI features that use an online service, and the buttons that open web pages (such as the help guide), do.

**Chat says it cannot reach the model.** Start Ollama, check that `http://localhost:11434` opens in a browser, and press *Check again* on **AI providers**. A missing model is added with `ollama pull <name>`.

**Know my PC finds nothing.** Add a folder first. PDFs are listed but their text is not read yet, and files that look like credentials are never read.

**GPU page says nvidia-smi was not found.** You need an NVIDIA graphics card and driver. The GPU reading needs an NVIDIA driver; the rest of the app works without it.

**The snapshot has no command lines.** On purpose.

**`--snapshot` prints nothing in my terminal.** Procwell is a window program, so some terminals return to the prompt before it prints. Use `--stdout > file.json` in PowerShell (`.\procwell.exe --snapshot --stdout | Out-File snap.json`), or read the files in the snapshots folder.

**An AI assistant does not see Procwell.** Restart the assistant after adding it, use the full path to `procwell.exe`, and test by running `procwell.exe --mcp` in a terminal (it should wait for input; press Ctrl+C to stop). See [MCP.md](MCP.md).

**I found a bug or have an idea.** Open **Feedback & issues** in the menu, or [open an issue](https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/issues).

---

## 10. Uninstall

There is no installer, so there is nothing to uninstall in *Settings → Apps*.

1. Close Procwell and delete `procwell.exe` (and any shortcut you made).
2. **Scheduled agents and snapshots:** open Task Scheduler and delete the `Windows Toolbox` folder's tasks and any task you made for `--snapshot`. Or in PowerShell: `Get-ScheduledTask -TaskPath '\Windows Toolbox\*' | Unregister-ScheduledTask -Confirm:$false`.
3. **Saved keys:** in PowerShell run `cmdkey /list` and delete entries that begin with `WindowsToolbox/` or the VirusTotal entry `Procwell/virustotal-api-key` with `cmdkey /delete:<name>`. You can also use **Turn off and delete key** on the Trust check page for VirusTotal.
4. **Data (optional):** delete `%AppData%\Windows Toolbox`, `%LocalAppData%\Windows Toolbox` (this includes the snapshots) and, if you want, `Documents\Windows Toolbox Reports`.
5. **Claude Desktop:** *Settings → Extensions*, remove Procwell; or delete its entry from `claude_desktop_config.json`. **Claude Code:** `claude mcp remove procwell`.
6. **VS Code:** uninstall the *Procwell* extension, and delete `.vscode/mcp.json` entries you added.

Check each path before you delete it.

---

[Back to the README](../README.md) · [MCP guide](MCP.md) · [Snapshot format](snapshot.schema.json) · [Security](../SECURITY.md)
