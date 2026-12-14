# How to build

This is the short compile guide. It matches what CI runs (`.github/workflows/ci.yml`) and the
release profile in `Cargo.toml` / `.cargo/config.toml`. For signing a published release, packaging,
SmartScreen, GPU setup and troubleshooting, see [BUILD_AND_DEPLOY.md](BUILD_AND_DEPLOY.md).

The program file is still named `windows-toolbox.exe` (the app is now called **Process Manager**; it was Local AI PC Manager and Windows Toolbox before).

## What you need to run the app

- **Windows 10 or 11, 64-bit (x86-64).** Windows on ARM is not a build target.
- **No installer, no administrator rights, no Visual C++ Redistributable.** The C runtime is linked in
  (`+crt-static` in `.cargo/config.toml`). Copy the exe and run it.
- **A GPU is not required** for monitoring, security, management or reports. It only affects how
  smoothly the window draws, and the optional **GPU Trainer** (NVIDIA only).
- **Ollama is optional.** Without it, every page except the AI features works. For Chat, agents and
  Know my PC, install [Ollama](https://ollama.com), then download a small model, for example
  `ollama pull llama3.2:3b` and `ollama pull nomic-embed-text`. The app can also start Ollama and
  download a model from the *AI providers* and *Chat with your PC* pages once Ollama is installed.

## A. Build on Windows (native)

This is what the CI `windows` job does: `cargo build --release --locked` with the stable MSVC toolchain.

### 1. Install the tools (once)

1. **Git:** `winget install Git.Git`
2. **Rust** (MSVC toolchain) from <https://rustup.rs>, or:

   ```powershell
   winget install Rustlang.Rustup
   ```

   Accept the default `stable-x86_64-pc-windows-msvc`.
3. **Microsoft C++ build tools** and a **Windows SDK**. Either:
   - Visual Studio 2022 (Community is free) with the workload *Desktop development with C++*, or
   - Build Tools only:

     ```powershell
     winget install Microsoft.VisualStudio.2022.BuildTools
     ```

     Then in the Visual Studio Installer tick *Desktop development with C++*, including
     *MSVC v143 x64/x86 build tools* and a *Windows 10/11 SDK*.

   The linker is `link.exe`; the SDK supplies import libraries and `rc.exe` (icon and manifest).
   If `rc.exe` is missing the build still succeeds but prints `could not embed Windows resources`
   and the exe has no icon.

Open a **new** terminal so `cargo` is on `PATH`, then check:

```powershell
rustc -V
cargo -V
rustup show   # the active toolchain should end in x86_64-pc-windows-msvc
```

### 2. Build, test and run

```powershell
git clone https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git
cd local-ai-pc-manager

cargo build --release --locked
cargo test --locked
.\target\release\windows-toolbox.exe
```

`--locked` uses the exact versions in `Cargo.lock` (what CI uses). The first build takes several
minutes; later ones are incremental. The release profile (`opt-level = 3`, fat LTO, one codegen unit,
`strip = true`) makes the final link slow and the binary smaller.

**Output:** `target\release\windows-toolbox.exe`

Optional checks (Python 3 and `pip install pefile`):

```powershell
python tools\check_pe.py target\release\windows-toolbox.exe
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

For day-to-day work, `cargo run` (no `--release`) is fine but slower.

## B. Cross-compile from Linux or macOS

This is how the published exe is built: `cargo xwin` targeting `x86_64-pc-windows-msvc`.
No extra environment variables are required; the hardening flags in `.cargo/config.toml`
(`+crt-static`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, `/DEPENDENTLOADFLAG:0x800`)
are applied automatically.

### 1. Install the tools (once)

- **Rust** from <https://rustup.rs>
- **clang**, **lld** and **llvm** (`lld-link` and `llvm-rc`). On Debian/Ubuntu: `sudo apt install clang lld llvm`.
  On macOS: `brew install llvm lld` and put LLVM's `bin` on `PATH`.
- The Windows target and **cargo-xwin**:

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
```

The first `cargo xwin` run downloads the Microsoft CRT and Windows SDK libraries. That is covered
by Microsoft's licence terms; you will be asked to accept them. To skip the prompt after you have
read the licence, set `XWIN_ACCEPT_LICENSE=1`.

### 2. Build

```bash
git clone https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git
cd local-ai-pc-manager

cargo xwin build --release --locked --target x86_64-pc-windows-msvc
```

**Output:** `target/x86_64-pc-windows-msvc/release/windows-toolbox.exe`

Copy that file to a Windows 10/11 PC and run it. Check the PE flags if you have Python 3 and `pefile`:

```bash
python3 tools/check_pe.py target/x86_64-pc-windows-msvc/release/windows-toolbox.exe
```

Lint the Windows-only code from Linux or macOS the same way:

```bash
cargo xwin clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
```

A MinGW fallback (`cargo build --release --target x86_64-pc-windows-gnu`) exists but is **not**
what releases use.

## Tests (Windows, Linux or macOS)

The parsers, validators and decision logic are portable; Windows-only calls are behind `cfg(windows)`.
These are the commands CI runs:

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

On Linux, CI also runs the tests with the simulated-data layer:

```bash
TOOLBOX_DEMO=1 cargo test --locked
```

PowerShell:

```powershell
$env:TOOLBOX_DEMO = 1
cargo test --locked
```

Optional, same as the CI `supply-chain` job:

```bash
cargo install cargo-audit cargo-deny --locked
cargo audit
cargo deny check
```

## Running what you built

Unzip or copy the single exe and double-click it, or run it from a terminal. No installer. Settings
live in `%AppData%\Windows Toolbox\` so existing installs keep their data.

If the window does not open: `windows-toolbox.exe --diag`, then try `--renderer=glow` (old GPUs,
VMs, Remote Desktop). Logs are in `%AppData%\Windows Toolbox\` (`startup.log`, `crash.log`).

## Linux preview and `TOOLBOX_DEMO=1`

On Linux, `cargo build --release` (no Windows target) builds a **design preview** of the same UI
with simulated data. It is not a supported platform.

```bash
cargo build --release
TOOLBOX_DEMO=1 LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s "-screen 0 1600x1000x24" target/release/windows-toolbox
```

`TOOLBOX_DEMO=1` turns on synthetic CPU, process and security data and a **mock language model**
(every answer is labelled "DEMO — mock LLM response"; no model or network is contacted).
`TOOLBOX_DEMO` is **ignored by the Windows build at run time**. Other preview-only variables:
`TOOLBOX_CONFIG_DIR`, `TOOLBOX_SHOT_DIR`, `TOOLBOX_SHOT_HEIGHT`, `TOOLBOX_PPP`, `TOOLBOX_REPORT_DIR`
(see [FEATURES.md](FEATURES.md#preview-on-linux-for-design-review)).

## Optional: sign with your own certificate

Signing is not required to run a build you compiled yourself. CI never signs anything. If you
want an Authenticode signature, use **your own** code-signing certificate. Keep the private key
**outside** the repository and the build folder. Never commit a `.key`, `.pfx` or password.

On Windows, with a certificate in the certificate store (or a hardware token) and `signtool.exe`
from the Windows SDK:

```powershell
.\tools\sign.ps1 -Exe .\target\release\windows-toolbox.exe -Thumbprint <YOUR_THUMBPRINT>
```

On Linux, with `osslsigncode` (`sudo apt install osslsigncode`) and a key and certificate you created:

```bash
# One time, outside the repo: make your own self-signed code-signing certificate
umask 077
mkdir -p ~/signing
openssl req -x509 -newkey rsa:3072 -nodes -keyout ~/signing/codesign.key -out ~/signing/codesign.crt -days 1095 \
  -subj "/CN=My Project Self-Signed Code Signing" \
  -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=codeSigning"

tools/sign-selfsigned.sh \
  target/x86_64-pc-windows-msvc/release/windows-toolbox.exe \
  windows-toolbox.signed.exe \
  ~/signing/codesign.key \
  ~/signing/codesign.crt
```

A self-signed signature proves the file has not been changed since you signed it. It does **not**
remove the Windows SmartScreen warning or make Windows trust the publisher. Do not import a
self-signed certificate into *Trusted Root* or *Trusted Publishers*.
