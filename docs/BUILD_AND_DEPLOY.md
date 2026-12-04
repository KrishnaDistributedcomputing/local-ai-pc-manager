# Build, sign, install and run (with or without a GPU)

This guide takes a Windows 10 or 11 PC, or a Linux/macOS machine you want to build on, from nothing to a running
**Local AI PC Manager** (formerly Windows Toolbox). It covers PCs **with and without a GPU**. For a short "just compile it"
walkthrough (native Windows and `cargo-xwin` on Linux/macOS), start with [BUILDING.md](BUILDING.md).

> **Honesty note.** Earlier releases (up to v0.9.1) were run on the author's Windows 11 PC. The Windows-only code added in v0.9.2
> (duplicate-app removal, the Office launcher) has been compiled and checked, but has **not yet been exercised on a real Windows PC**.
> The CI workflow (`.github/workflows/ci.yml`) runs the tests on Windows for the first time when the repository is published.
> Where this guide says "not tested", it means it.

Contents

1. [What you get and what you need](#1-what-you-get-and-what-you-need)
2. [Prerequisites for building](#2-prerequisites-for-building)
3. [Build natively on Windows](#3-build-natively-on-windows)
4. [Cross-build from Linux or macOS](#4-cross-build-from-linux-or-macos)
5. [The release profile and hardening flags](#5-the-release-profile-and-hardening-flags)
6. [Running the tests and checks](#6-running-the-tests-and-checks)
7. [Signing](#7-signing)
8. [Packaging a release](#8-packaging-a-release)
9. [SmartScreen](#9-smartscreen)
10. [Installing and first run](#10-installing-and-first-run)
11. [Diagnostics: `--diag`, renderers, logs](#11-diagnostics---diag-renderers-logs)
12. [Running without a GPU](#12-running-without-a-gpu)
13. [Running with an NVIDIA GPU](#13-running-with-an-nvidia-gpu)
14. [AMD and Intel GPUs](#14-amd-and-intel-gpus)
15. [Enterprise deployment](#15-enterprise-deployment)
16. [Where the app keeps its data, and uninstalling](#16-where-the-app-keeps-its-data-and-uninstalling)
17. [Troubleshooting](#17-troubleshooting)

---

## 1. What you get and what you need

The build produces **one file**, `windows-toolbox.exe` (the crate and binary keep the old name; see the note in the README). It is
a 64-bit (x86-64) Windows program with the C runtime linked in statically, so no Visual C++ Redistributable is needed. There is
no installer, no service and no driver. It manages **the PC it runs on** only.

To *run* it: Windows 10 or 11, 64-bit. A GPU is **not required** for the monitoring, security, management and reporting pages.
A GPU matters only for (a) how smoothly the window renders (any GPU with a Direct3D 12 or Vulkan driver is fine; see
[section 12](#12-running-without-a-gpu)) and (b) the optional AI features: a local model server (Ollama) runs on a CPU or a GPU, and
the **GPU Trainer** needs an NVIDIA GPU.

Windows on ARM is not a build target (x86-64 only; running under emulation has not been tested).

## 2. Prerequisites for building

### Windows 10/11 (native build)

1. **Rust** with the MSVC toolchain, from <https://rustup.rs> (`rustup-init.exe`, accept the default `stable-x86_64-pc-windows-msvc`).
   Or: `winget install Rustlang.Rustup`.
2. **Microsoft C++ build tools** and the **Windows SDK**. Either
   - Visual Studio 2022 (any edition, Community is free) with the workload *Desktop development with C++*, or
   - *Build Tools for Visual Studio 2022* (`winget install Microsoft.VisualStudio.2022.BuildTools`), then in the installer select
     *Desktop development with C++*. Make sure *MSVC v143 x64/x86 build tools* and a *Windows 10/11 SDK* are ticked.

   The linker (`link.exe`) comes from the C++ tools; the SDK supplies the import libraries and `rc.exe`, which embeds the icon and the
   manifest. If `rc.exe` is missing the build still succeeds but prints `could not embed Windows resources` and the exe has no icon.
3. **Git**: `winget install Git.Git`.
4. Optional, for signing: the SDK component *Windows SDK Signing Tools for Desktop Apps* (`signtool.exe`).
5. Optional, for `tools/check_pe.py`: Python 3 and `pip install pefile`.

Open a new terminal afterwards so `cargo` is on `PATH`, and check:

```powershell
rustc -V
cargo -V
rustup show   # the active toolchain should end in x86_64-pc-windows-msvc
```

### Linux or macOS (cross-build)

Rust (rustup), `clang`, `lld` and `llvm` (for `lld-link` and `llvm-rc`), and **cargo-xwin**, which downloads the Microsoft CRT and Windows
SDK libraries on first use (you accept Microsoft's licence terms for those downloads; see the cargo-xwin documentation).
See [section 4](#4-cross-build-from-linux-or-macos).

## 3. Build natively on Windows

```powershell
git clone https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git
cd local-ai-pc-manager

cargo build --release --locked
.\target\release\windows-toolbox.exe
```

`--locked` makes cargo use the exact dependency versions in `Cargo.lock` (what CI uses, and what has been audited). The first
build downloads and compiles the dependencies and takes several minutes; later builds are incremental. The release profile uses
fat LTO and one codegen unit, which makes the final link slow but the binary smaller and faster.

Check the result (needs Python and `pefile`):

```powershell
python tools\check_pe.py target\release\windows-toolbox.exe
```

`check_pe.py` verifies ASLR, high-entropy ASLR, DEP, `DependentLoadFlags`, that every import is a Windows system DLL, and reports the
signature state. It exits non-zero if a required flag is missing. On an unsigned build the signature line is informational.

### Debug build

`cargo run` (no `--release`) is fine for development but noticeably slower, particularly the file indexer and the parsers.

## 4. Cross-build from Linux or macOS

This is how releases are built.

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
sudo apt install clang lld llvm          # Debian/Ubuntu; on macOS: brew install llvm lld

cargo xwin build --release --locked --target x86_64-pc-windows-msvc
# -> target/x86_64-pc-windows-msvc/release/windows-toolbox.exe

pip install pefile                       # or: apt install python3-pefile
python3 tools/check_pe.py target/x86_64-pc-windows-msvc/release/windows-toolbox.exe
```

`build.rs` runs `llvm-rc` on non-Windows hosts to embed the icon and manifest. You can lint the Windows code from Linux the same way:

```bash
cargo xwin clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings
```

A MinGW fallback build exists (`cargo build --release --target x86_64-pc-windows-gnu` with `mingw-w64` installed, checked with
`tools/check-pe.sh`); it has fewer protections and is not what releases use.

The Linux build (`cargo run`, no target) is a **design preview only**: it opens the same UI with simulated data. See
[FEATURES.md](FEATURES.md#preview-on-linux-for-design-review).

## 5. The release profile and hardening flags

`Cargo.toml`:

```toml
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
strip = true
```

`.cargo/config.toml` adds these linker flags for `x86_64-pc-windows-msvc` (they apply to native builds too):

| Flag | Effect |
| --- | --- |
| `+crt-static` | The C runtime is linked in; no `vcruntime140.dll` needed. |
| `/DYNAMICBASE`, `/HIGHENTROPYVA` | ASLR, including 64-bit high-entropy ASLR. |
| `/NXCOMPAT` | DEP. |
| `/DEPENDENTLOADFLAG:0x800` | The loader resolves the exe's own imports from System32 only (blocks DLL planting next to the exe). |
| `/PDBALTPATH:%_PDB%` | Stores only the PDB file name, not the build machine's directory (no usernames or paths in the binary). |
| `/IGNORE:4099` | Silences a harmless missing-PDB linker notice. |

At start-up the program also calls `SetDefaultDllDirectories(System32)`.

**Control Flow Guard and CET are deliberately not enabled.** An early build with CFG crashed on a real Windows 11 PC with
`0xC0000409` (`FAST_FAIL_GUARD_ICALL_CHECK_FAILURE`), because indirect calls through graphics-driver function pointers were not in
the CFG bitmap, and Rust's prebuilt standard library is not CFG-instrumented. This is documented as a residual risk in
[SECURITY_REVIEW.md](SECURITY_REVIEW.md).

Source-level policy: `#![deny(unsafe_code)]` in `main.rs`; modules without Win32 calls use `#![forbid(unsafe_code)]`; every `unsafe`
block needs a `// SAFETY:` comment (`clippy::undocumented_unsafe_blocks` is denied). Details in [SECURITY_REVIEW.md](SECURITY_REVIEW.md).

## 6. Running the tests and checks

These run on Linux, macOS or Windows (the parsers, validators, scrubbers and decision logic are portable; Windows-only calls are
behind `cfg(windows)`).

```bash
cargo fmt --all -- --check                       # formatting (rustfmt.toml: 140 columns)
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked                              # unit tests and the fuzz-style property tests
TOOLBOX_DEMO=1 cargo test --locked               # the same with the simulated-data layer on (bash)
# PowerShell:  $env:TOOLBOX_DEMO = 1; cargo test --locked

# More fuzz cases (property tests with proptest; failing inputs are saved in proptest-regressions/):
PROPTEST_CASES=20000 cargo test --release fuzz_

# Supply chain
cargo install cargo-audit cargo-deny --locked
cargo audit                                      # RustSec advisories for Cargo.lock
cargo deny check                                 # advisories, licences, bans, sources (deny.toml; crates.io only)

# Windows target lint from Linux
cargo xwin clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings
```

`TOOLBOX_DEMO=1` is only for tests and screenshots; it is ignored by the Windows build at run time.

## 7. Signing

Signing is **optional for running** the app and is done **after** the build, **outside the repository**. Never commit a private key,
a `.pfx`, or a password. `.gitignore` blocks the usual file types, and CI runs no signing step.

### 7.1 What a signature does and does not do

An Authenticode signature proves the exe has not been changed since it was signed (if you check *who* signed it). A **self-signed**
certificate does **not** prove who made the file (anyone can create a certificate with any name), and it does **not** remove the
SmartScreen warning or the "Unknown publisher" label in UAC prompts. To remove those you need a certificate that Windows already
trusts: an OV or EV code-signing certificate from a public CA, or Azure Trusted Signing (Artifact Signing). Do **not** import a
self-signed certificate into *Trusted Root* or *Trusted Publishers*: that makes Windows trust anything signed with that key.

### 7.2 Real certificate (recommended for distribution)

`tools/sign.ps1` wraps `signtool`: SHA-256, an RFC 3161 timestamp (the signature stays valid after the certificate expires), then
verification with `signtool verify /pa` and `Get-AuthenticodeSignature`.

```powershell
# Certificate in the Windows store (or on a hardware token / cloud HSM): select it by thumbprint
.\tools\sign.ps1 -Exe .\windows-toolbox.exe -Thumbprint 0123456789ABCDEF0123456789ABCDEF01234567

# Azure Trusted Signing / Artifact Signing
.\tools\sign.ps1 -Exe .\windows-toolbox.exe -AzureMetadata .\metadata.json -AzureDlib C:\tools\Azure.CodeSigning.Dlib.dll

# A .pfx file: for testing only (the script prompts for the password; signtool takes it on its command line)
.\tools\sign.ps1 -Exe .\windows-toolbox.exe -PfxPath C:\secure\test.pfx
```

Keep keys on a hardware token or in a cloud signing service where you can. If you must use a file, keep it **outside** the repository
and the build folder, restrict its permissions, and never put the password in a script or a CI variable that forks can read.

### 7.3 Self-signed (what the published releases use)

On Linux with `osslsigncode` (`sudo apt install osslsigncode`):

```bash
# One time: create a key and a 3-year self-signed code-signing certificate. Keep both OUTSIDE the repository.
umask 077
mkdir -p ~/signing && cd ~/signing
openssl req -x509 -newkey rsa:3072 -nodes -keyout codesign.key -out codesign.crt -days 1095 \
  -subj "/CN=My Project Self-Signed Code Signing" \
  -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=codeSigning"
openssl x509 -in codesign.crt -outform der -out MyProject-codesign.cer      # the public part, safe to publish

# Sign (SHA-256, RFC 3161 timestamp from $TSA_URL, default https://timestamp.sectigo.com)
tools/sign-selfsigned.sh windows-toolbox.exe windows-toolbox.signed.exe ~/signing/codesign.key ~/signing/codesign.crt
```

On Windows without a certificate in a store you can make one with `New-SelfSignedCertificate -Type CodeSigningCert` and sign with
`signtool` or `tools/sign.ps1 -Thumbprint`.

### 7.4 Verifying a download (for users)

The release zip contains `windows-toolbox.exe`, the public certificate (`.cer`) and `SHA256SUMS`. In PowerShell:

```powershell
Get-FileHash .\windows-toolbox.exe -Algorithm SHA256        # compare with SHA256SUMS and the release notes
Get-AuthenticodeSignature .\windows-toolbox.exe | Format-List
```

For the releases published by this project, the signer is *Windows Toolbox Self-Signed Code Signing* with SHA-1 thumbprint
`A5BE33532661FDA9DD904AD4A5CEBE777E695819` (certificate SHA-256 `9F30D5ABBADF8CB474802470891AA494213229BB8ACD721EDC732A16DDD7CB30`).
Windows reports the chain as not trusted for a self-signed certificate; that is expected. Compare the thumbprint, and the checksum
against the value in the GitHub release notes. If you built the exe yourself, none of this applies: you know where it came from.

## 8. Packaging a release

A release is a zip of the signed exe, the public certificate and the checksums, uploaded as a **GitHub Release asset** (binaries and
zips are never committed; `.gitignore` excludes them).

```powershell
$v = '0.9.6'
$d = "LocalAIPCManager-v$v-x64"
New-Item -ItemType Directory $d | Out-Null
Copy-Item .\windows-toolbox.exe $d\
Copy-Item .\MyProject-codesign.cer $d\          # only if self-signed; omit for a CA-signed build
Copy-Item .\README.md, .\LICENSE $d\
Push-Location $d
Get-ChildItem -File | Where-Object Name -ne 'SHA256SUMS' | ForEach-Object {
    "$((Get-FileHash $_ -Algorithm SHA256).Hash.ToLower())  $($_.Name)"
} | Out-File -Encoding ascii SHA256SUMS
Pop-Location
Compress-Archive -Path $d -DestinationPath "$d.zip"
Get-FileHash "$d.zip" -Algorithm SHA256
```

Checklist before uploading: the exe passes `tools/check_pe.py`; `Get-AuthenticodeSignature` shows the expected thumbprint; the version in
`Cargo.toml`, `CHANGELOG.md` and the release tag match; the SHA-256 of the zip is in the release notes.

CI uploads an **unsigned** build as a workflow artifact for 14 days. It is for testing only; do not distribute it as a release.

## 9. SmartScreen

SmartScreen judges files by reputation. A new, self-signed or unsigned exe downloaded from the internet will usually show
*"Windows protected your PC"*. Facts:

- The warning is attached to the **downloaded** file (the Mark of the Web). A file you built yourself has no such mark.
- A self-signed signature does not change it. An OV certificate builds reputation over time; an EV certificate or Azure Trusted
  Signing usually gets reputation faster. There is no setting in this app that can bypass SmartScreen, and none should be added.
- To run a download you trust: verify the checksum and signature (section 7.4), then *More info*, then *Run anyway*. Or unblock it
  deliberately after verifying: `Unblock-File .\windows-toolbox.exe`.
- Microsoft Defender or another antivirus may flag a new, unsigned program that reads system information and can start programs
  you approve. If your product flags a file, compare the hash with the release notes and report a false positive to the vendor.

## 10. Installing and first run

There is no installer.

1. Create a folder you own and that other users cannot write to, for example `C:\Program Files\LocalAIPCManager\` (needs an
   administrator once), or `%LocalAppData%\Programs\LocalAIPCManager\` for one user. Avoid running it from `Downloads` or a
   folder that standard users can write to on a shared PC.
2. Unzip the release, verify it (section 7.4), and copy `windows-toolbox.exe` there.
3. Double-click it. It starts as the current user (it does **not** ask for administrator rights). Actions that need administrator rights
   (for example removing an all-users program) say so before anything starts; start the app with *Run as administrator* for those.
4. Optional Start-menu shortcut:

```powershell
$exe = "$env:LocalAppData\Programs\LocalAIPCManager\windows-toolbox.exe"
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Local AI PC Manager.lnk'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = Split-Path $exe
$s.Description = 'Local AI PC Manager (Windows Toolbox)'
$s.Save()
```

First run needs nothing else. Monitoring, security checks, inventory, services, scheduled tasks and reports work immediately.
AI features need a model provider that you set up on the **AI providers** page (section 12/13).

Command-line options (all optional):

| Option | Meaning |
| --- | --- |
| `--diag` | Write a step-by-step start-up log to `startup.log` (also printed on stderr if there is a console). |
| `--renderer=wgpu` / `--renderer=glow` | Force Direct3D 12/Vulkan (`wgpu`, the default) or OpenGL (`glow`). |
| `--run-agent <id> --headless` | Run one AI agent without a window. Used by the scheduled tasks the app creates for agents. |

## 11. Diagnostics: `--diag`, renderers, logs

If the window does not appear, or is blank, or the app closes at start-up:

```powershell
.\windows-toolbox.exe --diag
notepad "$env:AppData\Windows Toolbox\startup.log"
```

How start-up works: the app first tries the **wgpu** renderer (Direct3D 12 or Vulkan; OpenGL is not used unless asked). If that
fails to create the window, it records the error in `crash.log` and starts **one** new copy with `--renderer=glow` (OpenGL). If that
also fails, you get a message box that names the log files.

| File (in `%AppData%\Windows Toolbox\`) | Content |
| --- | --- |
| `startup.log` | Timestamps of each start-up step. Only written when you pass `--diag`. |
| `crash.log` | The error when the window could not be created, and the details of a panic (a crash in the program). |

Use `--renderer=glow` first on: remote desktop sessions, virtual machines without a virtual GPU driver, very old GPUs or drivers
without Direct3D 12 or Vulkan, and PCs where `startup.log` shows the wgpu step failing. Use `--renderer=wgpu` to force the default
if the OpenGL driver is the problem. Before reporting a bug, attach `startup.log` and `crash.log` (they contain paths and error text, not
file contents or secrets; read them before sharing).

## 12. Running without a GPU

Everything except the GPU Trainer's automatic mode works on a PC without a discrete GPU. What differs:

### 12.1 The window (rendering)

The UI is drawn by egui through a GPU API. On a PC with an integrated GPU (Intel UHD/Iris, AMD Radeon graphics) nothing special is
needed. If there is no usable GPU at all (for example a VM or a Remote Desktop session):

- Start with `--renderer=glow`. This needs a real OpenGL driver. The generic OpenGL 1.1 that Windows provides when no graphics
  driver is installed ("GDI Generic") is too old for this program. In a VM, install the hypervisor's guest display driver (Hyper-V
  enhanced session / GPU-PV, VMware Tools, VirtualBox Guest Additions with 3D, or a vendor vGPU driver).
- The wgpu renderer uses Direct3D 12. Windows has a software Direct3D adapter, WARP (the "Microsoft Basic Render Driver"), and
  the graphics library can select a software adapter when no hardware adapter is present. **This has not been tested with this app**;
  if it works on your machine, it will be slower than a GPU.
- The program ships no bundled software OpenGL (Mesa). Do not copy an `opengl32.dll` next to the exe: the exe loads its imports from
  System32 only (section 5), and placing DLLs beside a program is exactly what that protection prevents.

### 12.2 Local AI on a CPU (Ollama)

Chat, Know my PC and the agents talk to a model server over HTTP; the default is **Ollama** at `http://localhost:11434`. Ollama runs
models on the CPU when no supported GPU is found. Install it from <https://ollama.com/download> (or `winget install Ollama.Ollama`),
then in a terminal:

```powershell
ollama pull llama3.2:3b          # small general model; a download of roughly 2 GB
# even smaller, for 8 GB machines or old CPUs:
ollama pull qwen2.5:1.5b         # roughly 1 GB
# the embedding model used by "Know my PC" (small; runs fine on a CPU):
ollama pull nomic-embed-text     # roughly 270 MB
ollama list
```

Then open **AI providers** in the app, click *Check again*, and choose the model with *Use this model*.

What to expect without a GPU (no benchmark numbers are given because they depend entirely on your CPU, RAM and the model):

- Answers are generated **noticeably more slowly** than on a GPU, and slow down further with long questions and with "Use my files",
  which adds passages to the prompt. Smaller models (1.5B to 3B parameters) are the practical choice; 7B and larger models can be very
  slow and need much more RAM. Memory use is roughly the model file size plus working memory, so close other large programs.
- The app calls Ollama with `/api/chat`, `stream: false` (it waits for the whole answer), a context of 12,288 tokens and temperature
  0.2. A slow CPU therefore means a longer wait with no partial text. Be patient the first time: Ollama loads the model into memory on
  the first request.
- **Know my PC** indexing embeds your files in chunks (about 3,200 characters, 480 overlap) with `nomic-embed-text`. On a CPU the
  first index of a large folder is slow. It runs at below-normal priority, can be paused, can be set to run only while you are away,
  and later scans only embed changed files. Start with one small folder to see how long it takes on your PC.
- Prefer **local** models for private questions. If you use a cloud provider instead, the AI providers page labels it as cloud and
  the app asks before sending passages of your files to it (see [SECURITY.md](../SECURITY.md)).

### 12.3 The GPU Trainer without an NVIDIA GPU

The GPU page reads the NVIDIA System Management Interface (`nvidia-smi.exe`, installed with the NVIDIA driver). Without it the page
shows that it needs an NVIDIA GPU with its driver, and the automatic "train while I'm away" decision stays at *Wait: no NVIDIA GPU
detected*, so the supervisor never starts anything by itself. The page's *Start now* still runs the program you configured (it is
just a supervised command), but the training itself needs your own tools and, in practice, a GPU. Everything else in the app is
unaffected.

## 13. Running with an NVIDIA GPU

1. **Driver.** Install the current NVIDIA driver for your GPU from <https://www.nvidia.com/drivers> (or through GeForce Experience /
   the NVIDIA app). In a terminal, `nvidia-smi` should print your GPU, driver version, memory and temperature. If it says the command is
   not found, the driver is missing or `C:\Windows\System32` is not on `PATH`.
2. **Ollama.** Ollama uses a supported NVIDIA GPU automatically (it needs a recent driver and enough video memory; see Ollama's
   documentation for the current minimum compute capability and driver version). Check where a model runs with `ollama ps`
   (the `PROCESSOR` column shows `100% GPU`, a CPU/GPU split, or `100% CPU`). A model that does not fit in video memory is split between GPU
   and CPU and is slower; pick a smaller or more quantised model (the *How local AI works* page has a "will it fit?" calculator).
3. **GPU Trainer.** The page shows load, temperature, video memory and power from `nvidia-smi`. It is only a **supervisor**: it starts
   *your* training program when the PC has been idle, is on AC power, the GPU is cool and it is inside your allowed hours; it
   lowers the priority and stops the program when you return. It does not contain machine-learning code. Presets are starting points:
   - **WSL2 + QLoRA**: training inside Linux on the same NVIDIA GPU. Install the *Windows* NVIDIA driver only (it includes WSL CUDA
     support; do **not** install a Linux GPU driver inside WSL), run `wsl --install` in an administrator terminal, reboot, then in the
     distribution run `nvidia-smi` to confirm the GPU is visible. Install Python, PyTorch with CUDA and your training library inside WSL.
   - **LLaMA-Factory** (started through WSL2) and **Windows Python** presets for the same idea.
   A confirmation step shows the exact command and fingerprints it; if the command text is later changed in the settings file, the app
   asks again.
4. **Turning a trained adapter into an Ollama model** is covered by *How local AI works* (merge, convert to GGUF, quantise, write a
   `Modelfile`, `ollama create`).

## 14. AMD and Intel GPUs

- **Windows rendering** works on AMD and Intel GPUs that have Direct3D 12 or Vulkan drivers (the common case). Keep the vendor driver up to date.
- **Ollama GPU acceleration** on AMD and Intel is more limited than on NVIDIA and changes between Ollama releases: some Radeon
  cards are supported through ROCm, some GPUs through an experimental Vulkan path, and other cards fall back to the CPU. Check
  Ollama's current GPU documentation for your exact card. If your GPU is not supported, models run on the CPU as in section 12.2. The
  app works the same either way.
- **GPU Trainer** needs `nvidia-smi`, so it is NVIDIA-only. On AMD or Intel, train with your own tools and use the app only for chat, files
  and agents.

## 15. Enterprise deployment

The app is a single, per-user, unsigned-by-default executable. There is no management server, no auto-update and no telemetry.

**Distribution.** Copy the verified exe to a read-only location (for example `C:\Program Files\LocalAIPCManager\`) with Group Policy
Preferences, Intune (Win32 app or a PowerShell script), SCCM/Configuration Manager, or a plain file copy. Use a CA-signed build
(section 7.2) so AppLocker / WDAC publisher rules can allow it by signer; with a self-signed build, allow it by **file hash** or
path instead. Do not allow-list the `.cer` as a trusted publisher.

**Per-user data.** Every setting lives under the user's profile (section 16). Nothing is written to `Program Files`, the registry (the app
writes no registry values) or `ProgramData`. Secrets (API keys, a Copilot token, the trainer confirmation fingerprint) are in the user's
Windows Credential Manager.

**Agents on a schedule.** When a user schedules an agent, the app creates a *user-level* scheduled task named
`\Windows Toolbox\Agent <id>` (using `schtasks.exe` from System32) that runs `windows-toolbox.exe --run-agent <id> --headless`
as that user. It does not need administrator rights and does not run when the user is logged off. To list or remove them:

```powershell
schtasks /Query /TN "\Windows Toolbox\" /FO LIST     # list (the folder name is kept from the original name)
schtasks /Delete /TN "\Windows Toolbox\Agent <id>" /F
```

Moving the exe after scheduling breaks those tasks: re-save the agent's schedule from its new location.

**Model server.** Install Ollama per machine or per user according to your own policy; the app only needs the endpoint. Only
`localhost`, `127.0.0.1` and `[::1]` are treated as **local** (plain `http://` is accepted for those only). Any other endpoint must be
`https://`, is labelled cloud, and needs the user's opt-in before passages of their files are sent; a model server on another PC on
the LAN therefore needs TLS in front of it. Do not expose Ollama's port to the network without authentication.

**Controls you can apply.** AppLocker/WDAC allow-list by hash or signer; Windows Firewall outbound rules (the app itself only contacts
the model endpoints the user configures); restrict write access to the install folder; remove the exe from standard users' writable
paths; monitor the `Agent` scheduled-task folder.

**Uninstall / cleanup** is in section 16.

## 16. Where the app keeps its data, and uninstalling

| What | Location |
| --- | --- |
| Start-up and crash logs | `%AppData%\Windows Toolbox\startup.log`, `crash.log` |
| Agents, run history, approvals, provider list | `%AppData%\Windows Toolbox\agents\` (`agents.json`, `approvals.json`, `providers.json`, `runs\`) |
| Know my PC settings | `%AppData%\Windows Toolbox\know.json` |
| Know my PC index | `%LocalAppData%\Windows Toolbox\index\index.bin` (deleted by the *Delete the index* button) |
| GPU Trainer settings, stats, log | `%AppData%\Windows Toolbox\trainer\` |
| Duplicate-apps audit log | `%LocalAppData%\Windows Toolbox\duplicate-apps-audit.log` |
| Saved reports | `Documents\Windows Toolbox Reports\` |
| API keys and tokens | Windows Credential Manager, entries beginning `WindowsToolbox/` |
| Scheduled agent tasks | Task Scheduler folder `\Windows Toolbox\` |

The data folder keeps the original name "Windows Toolbox" so existing installs keep their settings after the rename.

**To uninstall** (there is no uninstaller):

```powershell
# 1. Remove scheduled agent tasks (also available per agent in the app)
Get-ScheduledTask -TaskPath '\Windows Toolbox\*' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
# 2. Remove saved credentials
cmdkey /list | Select-String 'WindowsToolbox/' | ForEach-Object { ($_ -split 'Target:\s*')[1].Trim() } | ForEach-Object { cmdkey /delete:$_ }
# 3. Delete the program and (optionally) the data
Remove-Item "$env:AppData\Windows Toolbox" -Recurse
Remove-Item "$env:LocalAppData\Windows Toolbox" -Recurse
# 4. Delete the exe, the shortcut, and (if you want) Documents\Windows Toolbox Reports
```

Review each path before deleting; the commands remove whatever is there.

## 17. Troubleshooting

| Symptom | Likely cause | What to do |
| --- | --- | --- |
| `error: linker 'link.exe' not found` | MSVC build tools not installed or not on `PATH` | Install the *Desktop development with C++* workload; open a new terminal (or a *x64 Native Tools* prompt). |
| `LNK1181: cannot open input file 'kernel32.lib'` | No Windows SDK | Add a Windows 10/11 SDK in the Visual Studio Installer. |
| Build prints `could not embed Windows resources` | `rc.exe` (Windows SDK) not found | Install the SDK; the exe works but has no icon. |
| `cargo xwin` cannot download the SDK | Offline or proxy | Set `HTTPS_PROXY`, or pre-populate the cache (`XWIN_CACHE_DIR`). |
| Long first build / LTO link takes minutes | Fat LTO, one codegen unit | Expected. For quick local builds use `cargo build` (debug). |
| `cargo test` fails to compile on Linux with missing X11/GL libs | Preview libraries | The libraries are loaded at run time; install `libxkbcommon-dev libwayland-dev` if the linker asks. |
| SmartScreen "Windows protected your PC" | New or self-signed download | Section 9. Verify, then *More info* → *Run anyway*. |
| Nothing appears when you start it | Renderer failed | Run with `--diag`, read `startup.log` and `crash.log`; try `--renderer=glow`. |
| Blank or black window, over Remote Desktop or in a VM | No GPU API in the session | `--renderer=glow` with a guest display driver; see section 12.1. |
| Message "could not open its window" | Both renderers failed | Update the GPU driver; check `crash.log`; in a VM install the guest display driver. |
| Crash with `0xC0000409` in Event Viewer | Old build with Control Flow Guard (v0.8.0) | Use v0.8.1 or later. |
| *Chat* says it cannot reach the model | Ollama not running, or a different port | Start Ollama (`ollama serve` or the tray app), check `http://localhost:11434` in a browser, press *Check again* on AI providers. |
| Model not listed | Not pulled | `ollama pull <name>`, then *Check again*. |
| Answers are very slow | CPU-only, model too large, long context | Use a smaller model (`llama3.2:3b`, `qwen2.5:1.5b`), turn off *Use my files* for simple questions, close other programs. Check `ollama ps` for CPU/GPU split. |
| Ollama uses the CPU although you have a GPU | Unsupported card or old driver, model too big for video memory | Update the driver, check Ollama's GPU docs for your card, try a smaller model. |
| Know my PC finds nothing | No folder added, files excluded, PDF | Add a folder; PDFs are listed but their text is not read yet; secrets/credential-like files are never read. |
| Embedding step fails | `nomic-embed-text` not pulled | `ollama pull nomic-embed-text`. |
| GPU page: "nvidia-smi was not found" | No NVIDIA driver, or no NVIDIA GPU | Install the NVIDIA driver; AMD/Intel are not supported by the trainer. |
| Trainer says *Wait* | A condition is not met (idle time, AC power, GPU temperature, allowed hours, GPU present) | The page shows which one. |
| Scheduled agent does not run | Task not created, exe moved, user logged off, task disabled | Re-save the schedule in the app; check Task Scheduler's `\Windows Toolbox\` folder. |
| Duplicate-apps removal says it needs administrator | Copy installed for all users | Start the app with *Run as administrator* for that action. |
| `cargo audit` reports an advisory | A dependency has a new RustSec notice | Read the advisory; update with `cargo update -p <crate>`; if there is no fix, document it in `SECURITY_REVIEW.md` before ignoring it. |
| CI fails on `cargo fmt --check` | Unformatted code | Run `cargo fmt --all`. |
