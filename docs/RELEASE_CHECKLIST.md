# Maintainer checklist: publishing and releasing

## One-time repository setup (GitHub)

- [ ] Repository `KrishnaDistributedcomputing/local-ai-pc-manager`, public, **empty** (no README/licence/.gitignore created on GitHub).
- [ ] `git remote add origin https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager.git` then `git push -u origin main`.
- [ ] Settings → Code security: enable **Private vulnerability reporting**, **Dependabot alerts**, **Dependabot security updates**, **Secret scanning** and **Push protection**.
- [ ] Settings → Actions → General: workflow permissions **Read repository contents**; require approval for first-time contributors' workflows;
      allow only GitHub-owned and verified actions (the workflow uses `actions/checkout`, `actions/cache`, `actions/upload-artifact`, all pinned by SHA).
- [ ] Settings → Branches: protect `main` (pull request required, status checks `windows`, `linux-logic`, `supply-chain` required, no force pushes).
- [ ] Add a description and topics (`windows`, `rust`, `egui`, `ollama`, `local-llm`, `system-tools`).
- [ ] Check the first CI run. The Windows tests and `tools/check_pe.py` run on a real Windows machine for the first time here.

## Each release

1. Update the version in `Cargo.toml`, `CHANGELOG.md` and (if shown) the guide; commit; `git tag -s vX.Y.Z` (or `-a`).
2. On the maintainer's build machine (outside the repository): `cargo xwin build --release --locked --target x86_64-pc-windows-msvc`,
   `python3 tools/check_pe.py ...`, sign (docs/BUILD_AND_DEPLOY.md §7), build the zip and `SHA256SUMS` (§8).
3. Create the GitHub Release for the tag; attach the zip, `windows-toolbox.exe`, `SHA256SUMS`, and the public `.cer` if self-signed.
   Put the SHA-256 values and the signer thumbprint in the release notes.
4. Never attach or commit a private key, `.pfx` or password. Re-run `gitleaks git .` before pushing.

## Before every push

```bash
cargo fmt --all -- --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked
cargo audit && cargo deny check
gitleaks git . --config .gitleaks.toml --no-banner       # history
gitleaks dir . --config .gitleaks.toml --no-banner       # working tree (also scans target/ if present)
```
