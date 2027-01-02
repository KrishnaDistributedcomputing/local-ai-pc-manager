# AGENTS.md

Instructions for AI agents and people working on Procwell.

## Engineering rules

Follow the Grok Bot engineering rules kept in the common library:
/workspace/common-library/standards/GROKBOT-ENGINEERING-RULES.md (on Krishna's machines, the copy in the
common-library folder). They cover project setup, hygiene, verification, security, the feature map and the
completion report. Where this file and those rules differ, the stricter one applies.

Text style: follow [docs/TEXT_STYLE.md](docs/TEXT_STYLE.md) (Krishna's text style rules). Run `python3 tools/lint_text.py` before a commit; CI runs it too.

## Project facts

- Rust + egui desktop app for Windows, one exe (procwell.exe). The Linux build is a design preview with
  made-up data (TOOLBOX_DEMO=1).
- FEATURE_MAP.md is the inventory of user-facing features. Update it whenever a feature is added, removed or changed.
- Most modules use #![forbid(unsafe_code)]. Code that calls Windows APIs lives in top-level *_win.rs modules
  with a // SAFETY: comment on every unsafe block. Child modules inherit the forbid, so a Windows module cannot
  be a child of a forbid module.

## Checks before a commit

    python3 tools/lint_text.py
    python3 tools/test_lint_text.py
    python3 tools/lint_colors.py
    python3 tools/test_lint_colors.py
    python3 tools/lint_fonts.py
    python3 tools/test_lint_fonts.py
    python3 tools/check_docs.py
    python3 tools/test_check_docs.py
    python3 tools/check_registry_files.py
    python3 tools/check_no_camera.py
    python3 tools/test_check_no_camera.py
    python3 tools/check_signing_hygiene.py
    python3 tools/test_check_signing_hygiene.py
    python3 tools/make_msix_assets.py --check
    cargo fmt --all -- --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
    # Windows target (CI runs clippy with -D warnings there too)
    cargo xwin clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo xwin build --locked --release --target x86_64-pc-windows-msvc

## Rules for this product

- Never commit signing keys (codesign.key) or put them in any zip, vsix, mcpb or bundle.
- Microsoft Store / MSIX compatibility: no elevation requirement (manifest stays asInvoker), no self-updater,
  no downloading executables, no driver installs. Settings and data go under the app's data folders, never next
  to the exe. When Windows refuses access to a protected or elevated process, show
  "access denied (needs admin)" and keep working.
- MCP: read tools never change anything; action tools exist only with --allow-actions and need the person's
  confirmation. Process command lines may be shown in the local Processes details panel only (fetched on Reveal);
  they are never exported to MCP, snapshots, agent or cloud prompts, reports, logs or crash data. Scheduled-task
  arguments are stripped before any AI prompt and before Know my PC system index text (program path only).
  Output is redacted.
- Process inspection features are inspired by well-known Windows tools and implemented independently with
  Windows APIs. Do not copy third-party code or bundle third-party binaries.
