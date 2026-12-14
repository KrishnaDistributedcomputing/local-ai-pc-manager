# Security policy

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Use GitHub's private reporting: on the repository page choose **Security** → **Report a vulnerability**
(<https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/security/advisories/new>). Include the version
(`Cargo.toml` or the sidebar footer), what you did, what you expected, what happened, and a proof of concept if you have one.
Please do not include real personal data or secrets in a report.

What to expect: an acknowledgement as soon as the maintainer can read it (this is a one-person project, so days rather than
hours), a fix or an explanation, and credit in the changelog if you want it. Please give a reasonable time to fix before you
disclose publicly. There is no bug bounty.

## Supported versions

Only the **latest release** (currently 0.9.x) receives security fixes. Older versions are listed in [CHANGELOG.md](CHANGELOG.md)
for history only; v0.8.0 in particular has a start-up crash and should not be used.

## Never commit or post secrets

This repository must never contain a private key, a `.pfx`, a password, an API key or a token. The release signing key lives only on
the maintainer's build machine, outside the repository. If you find a secret in the repository or its history, report it as above.
A signing key or token that was exposed is treated as compromised and replaced, not just deleted.

## Threat model in short

Procwell (formerly Process Manager, Local AI PC Manager and Windows Toolbox) is a **single-user desktop program that manages the PC it runs on**. It is not a
server, installs no service or driver, writes no registry values, has no auto-update and sends no telemetry.

**MCP mode (v0.10.0).** `--mcp` starts the same program as a local, stdio-only Model Context Protocol server: no network socket, no window, replies redacted,
read-only unless started with `--allow-actions`. The two actions (end a process, open a fixed Settings page) need a confirmation every time, refuse Windows
and security programs, never elevate, never run a shell, and are logged to `mcp-actions.log`. What an assistant does with the answers is up to the assistant
you connect. See [docs/MCP.md](docs/MCP.md).

**What it protects**

- The PC and the user's data from *the program's own actions*: everything is read-only until the user clicks an action and confirms
  it (end a process, change a service, disable a task, run a program's uninstaller).
- The user's files and secrets from *the AI features*: Know my PC reads only folders the user adds, never reads credential-like files,
  blanks secret-shaped values before indexing, and sends passages to a cloud model only after an explicit opt-in. API keys and tokens
  are in Windows Credential Manager, not in files.
- The user's account from *content the program reads*: file text, process names, event-log messages, task definitions and model
  output are **untrusted data**. Models can only *propose* a small fixed set of actions, which wait in an approval queue, are
  re-checked, and are never shell commands.

**What it assumes**

- The user account and the PC are not already compromised. Malware running as the same user can read the same files, read the
  index, or talk to the same local model server; that is outside the program's protection.
- Programs the user chooses to run (a training script, an uninstaller) are trusted by that choice.
- The model server the user configures (Ollama, an OpenAI-compatible endpoint, GitHub Copilot CLI) is the user's own.

**Main controls**

- No shell strings: processes are started with an absolute path and an argument list; system tools come from System32.
- Unsafe code is limited to Win32/WinRT/COM calls, every block has a `SAFETY` comment, and CI/clippy deny undocumented unsafe.
- Dependency checks (`cargo audit`, `cargo deny`: advisories, licences, crates.io only) and a hardened MSVC build
  (ASLR, high-entropy ASLR, DEP, System32-only DLL loading, static C runtime).
- Network use is limited to the model endpoints the user configures; plain `http://` only for `localhost`/loopback; the Windows
  certificate store is used for TLS; local Ollama calls ignore `HTTP_PROXY`.

**Known residual risks** (full list in [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md))

- The Windows-only code added in v0.9.2 to v0.9.8 has been compiled and linted but **not yet exercised on a real Windows PC**.
- Secret scrubbing and "suspicious item" detection are pattern-based and best effort.
- The Know my PC index is plaintext in the user's profile.
- Control Flow Guard and CET are not enabled (a real crash with them in v0.8.0).
- Release binaries are self-signed unless stated otherwise: the signature proves integrity, not the publisher, and does not satisfy
  SmartScreen.
- A hostile document can make a local model answer wrongly; it cannot make it act.

## Verifying a release

See [docs/BUILD_AND_DEPLOY.md](docs/BUILD_AND_DEPLOY.md#74-verifying-a-download-for-users): compare the SHA-256 and the signing
certificate thumbprint with the release notes, or build from source yourself.
