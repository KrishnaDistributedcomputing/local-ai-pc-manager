# Local AI PC Manager

*Formerly **Windows Toolbox**.* A single-file Windows desktop app (Rust, egui) that watches, checks and explains **your own PC**,
and can use **local AI models** (Ollama) to do it privately: chat about your PC, ask questions of your own files, run scheduled
AI "agents", and supervise a GPU training job while you are away.

It manages **this PC only**: no server, no installed service, no driver, no telemetry. Everything is read-only until you click an
action and confirm it.

> **Status: v0.9.5, early software.** Earlier releases ran on the author's Windows 11 PC. The Windows-only code added in v0.9.2 to v0.9.5
> (duplicate-app removal, Office launcher, one-click trainer setup, folder picker, winget install, self-healing and its watchdog) is compiled and tested for logic but **has not yet been exercised on a real Windows PC**.
> Back up before removing programs, and read [what it can't do](docs/FEATURES.md#notes-and-limitations).

<p align="center">
  <img src="docs/screenshots/dashboard.png" alt="Dashboard with CPU, memory, disk and network gauges and a security score" width="820"><br>
  <sub>Demo build with simulated data. The names, files and numbers in all screenshots are made up.</sub>
</p>

## What it does

| Area | Pages |
| --- | --- |
| **Monitor** | Dashboard, Processes (priority, end), System Monitor (live charts) |
| **Manage this PC** | Inventory, Software, **Duplicate apps** (safe removal), Patches, Services, Event Logs, Scheduled Tasks |
| **Security** | Read-only security score (Defender, firewall, updates, start-up items), Reports you can keep or print |
| **Automate (AI)** | **Agents** (scheduled checks with a model's summary, actions wait for your approval), **Chat with your PC**, **Know my PC** (private index of folders you choose), **AI providers**, **GPU Trainer**, **How local AI works**, **Self-healing** |
| **Tools** | Launch (browsers and Microsoft Office with safe mode and recent files), Guide |

<table>
<tr>
<td width="50%"><img src="docs/screenshots/processes.png" alt="Processes page"><br><sub>Processes</sub></td>
<td width="50%"><img src="docs/screenshots/security.png" alt="Security checks"><br><sub>Security checks (read-only)</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/duplicate-apps-review.png" alt="Duplicate apps review window listing exact commands"><br><sub>Duplicate apps: review the exact commands first</sub></td>
<td><img src="docs/screenshots/agent-run.png" alt="Agents page with an approval queue"><br><sub>Agents: proposals wait for your approval</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/self-healing.png" alt="Self-healing page with a status card and a timeline"><br><sub>Self-healing: what it watches, what it fixed, what needs your OK</sub></td>
<td><img src="docs/screenshots/local-ai-training.png" alt="GPU Trainer with usage averages for the last hour, today and 7 days"><br><sub>GPU Trainer: live gauges and usage averages</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/chat-suggested-fixes.png" alt="Chat with suggested fixes and a warning before files leave the PC"><br><sub>Chat: suggestions, and a warning before anything goes to the cloud</sub></td>
<td><img src="docs/screenshots/know-chat.png" alt="Answer from your own files with sources"><br><sub>Know my PC: answers cite the file they came from</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/ai-settings.png" alt="AI providers page"><br><sub>AI providers: local (Ollama) or cloud, labelled</sub></td>
<td><img src="docs/screenshots/local-ai-training.png" alt="How local AI works: training section"><br><sub>How local AI works: a beginner's guide</sub></td>
</tr>
</table>

## Privacy and safety in short

- **Local first.** Ollama on `localhost` is the default. Cloud providers are labelled, and the app asks before sending passages of
  your files to one. API keys live in Windows Credential Manager, not in files.
- **Nothing happens behind your back.** Actions (end a process, change a service, remove a duplicate program, run a trainer) show the
  exact command, need your confirmation and are re-checked just before they run. The app deletes no files itself.
- **Untrusted text stays text.** File contents, process names and model replies are never run as commands. Models can only *propose*
  a small fixed set of actions into an approval queue.
- **Hardened and audited.** Memory-safe Rust, unsafe code limited to documented Win32 calls, `cargo audit` and `cargo deny` clean,
  ASLR/DEP/System32-only DLL loading. See [SECURITY.md](SECURITY.md) and [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) for the
  threat model and an honest list of remaining risks.

## How to build

**To run the app:** Windows 10 or 11, 64-bit. A GPU is **not** required. [Ollama](https://ollama.com) is optional (needed only for
Chat, agents and Know my PC). No installer and no administrator rights: one file, `windows-toolbox.exe`. Settings stay in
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
.\target\release\windows-toolbox.exe
```

The exe is `target\release\windows-toolbox.exe`. `--locked` uses the versions in `Cargo.lock`, which is what CI builds.

### Cross-compile from Linux or macOS

This is how releases are built. You need Rust, `clang`, `lld` and `llvm`, then:

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
# Debian/Ubuntu: sudo apt install clang lld llvm
# macOS:         brew install llvm lld

cargo xwin build --release --locked --target x86_64-pc-windows-msvc
# -> target/x86_64-pc-windows-msvc/release/windows-toolbox.exe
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

**Or download a release** from the GitHub Releases page, verify the checksum and signature, and unzip it
([how to verify](docs/BUILD_AND_DEPLOY.md#74-verifying-a-download-for-users)). Releases are signed with a self-signed certificate, so
Windows SmartScreen will warn ([why](docs/BUILD_AND_DEPLOY.md#9-smartscreen)).

**If the window does not open:** `windows-toolbox.exe --diag`, then `--renderer=glow` (old GPUs, VMs, Remote Desktop). Logs are in
`%AppData%\Windows Toolbox\` (`startup.log`, `crash.log`).

**AI on a PC without a GPU:** install Ollama, then `ollama pull llama3.2:3b` (or `qwen2.5:1.5b`) and `ollama pull nomic-embed-text`,
or use the one-click download on the *AI providers* or *Chat with your PC* page. Answers are slower on a CPU; they appear as they
are written, and you can press Stop.

## Documentation

| | |
| --- | --- |
| [docs/BUILDING.md](docs/BUILDING.md) | How to compile: native Windows, cross-build with cargo-xwin, tests, running, optional self-signing with your own certificate |
| [docs/BUILD_AND_DEPLOY.md](docs/BUILD_AND_DEPLOY.md) | Longer guide: signing and packaging a release, install, GPU and no-GPU setup, enterprise deployment, troubleshooting |
| [docs/FEATURES.md](docs/FEATURES.md) | Look and feel, every page, AI agent setup, limitations, the Linux preview |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Threads, data flow, Windows APIs, diagrams |
| [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) | Threat model, findings, fixes and residual risks per version |
| [docs/CODE_REVIEW.md](docs/CODE_REVIEW.md) | Code review notes and performance work |
| [docs/LEARN.md](docs/LEARN.md) | Walkthroughs and exercises on the engineering behind each feature |
| [CHANGELOG.md](CHANGELOG.md) | Version history |
| [SECURITY.md](SECURITY.md) | How to report a vulnerability, supported versions, threat model summary |
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to contribute |
| [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) | Repository settings and release steps for maintainers |

## Honest limits

- Windows-only app; the Linux build is a design preview with simulated data.
- The GPU Trainer needs an NVIDIA GPU (`nvidia-smi`); it supervises *your* training program and contains no machine-learning code.
- Know my PC does not read PDFs yet. Secret scrubbing and "suspicious" flags are pattern based.
- Models can be wrong. Suggestions are labelled as such and cannot change anything without your approval.
- The window title and some screens still say "Windows Toolbox" (the former name).

## Licence

[MIT](LICENSE). Bundled fonts and icons keep their own licences ([docs/licenses](docs/licenses)).
