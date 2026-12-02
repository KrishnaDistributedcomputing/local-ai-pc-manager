# Contributing

Thanks for looking. This is a small project; clear, small pull requests are easiest to review.

## Before you start

- Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (threads, data flow, Windows APIs) and the security rules below.
- For a security problem do **not** open an issue; follow [SECURITY.md](SECURITY.md).
- For a larger change, open an issue first so we can agree on the approach.

## Set up

The short compile guide is [docs/BUILDING.md](docs/BUILDING.md) (also summarised in the README). The longer release guide is [docs/BUILD_AND_DEPLOY.md](docs/BUILD_AND_DEPLOY.md). In short:

```bash
git clone https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git
cd local-ai-pc-manager
cargo fmt --all
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

On Linux `cargo run` opens a **preview** with simulated data (set `TOOLBOX_DEMO=1` for the simulated layer); the real app is Windows-only.
If you can, also run `cargo xwin clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings` so the Windows code is linted.

## Pull request checklist

- [ ] `cargo fmt --all -- --check`, `cargo clippy ... -D warnings` and `cargo test` pass.
- [ ] New parsers, validators and decision logic have unit tests; anything that takes outside text has a property test in
      `src/fuzz_tests.rs` where practical.
- [ ] `cargo deny check` and `cargo audit` pass; a new dependency has a reason in the PR (size, maintenance, licence) and only uses crates.io.
- [ ] `CHANGELOG.md` has an entry; user-visible behaviour is documented.
- [ ] No secrets, keys, personal data, real machine or user names, or binaries in the diff. Demo data uses made-up names.
- [ ] Screenshots, if any, are of the demo build, compressed, and labelled as demo data.

## Security rules for code

1. **Untrusted data stays data.** File text, process names, event messages, task XML and model output never become a command,
   a path to delete, or an instruction to the model.
2. **No shell.** Start programs with an absolute path and an argument vector (`std::process::Command`), never through `cmd /c`,
   PowerShell strings or `ShellExecute` with built strings. Use `cmd::system_exe` for System32 tools.
3. **Unsafe code** is allowed only in modules that call Win32/WinRT/COM, behind `#![allow(unsafe_code)]` with a one-line reason;
   every block gets a `// SAFETY:` comment saying why it is sound. Modules without such calls use `#![forbid(unsafe_code)]`.
4. **Destructive actions** need a visible confirmation, a re-check of the target right before running, and an audit trail. The app
   deletes no user files; do not add code that does.
5. **No registry writes, no network calls** other than to the model endpoints the user configures. No telemetry.
6. **Secrets** go to Windows Credential Manager through `secrets.rs`, never to a file, a log or an error message.
7. **Bound everything**: file sizes, entry counts, recursion depth, line lengths, time.

## Style

`cargo fmt` (see `rustfmt.toml`, 140 columns), no warnings, comments that say *why*. Keep UI text plain and honest about what a
feature cannot do.

## Licence

By contributing you agree that your contribution is licensed under the [MIT licence](LICENSE).
