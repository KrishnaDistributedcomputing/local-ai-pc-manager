#!/usr/bin/env python3
"""Documentation drift checks for Procwell.

Verifies:
  * Cargo.toml version is mentioned as "Current version: X" in FEATURE_MAP.md
  * Removed features are not advertised as current in README.md / docs/HELP.md
  * FEATURE_MAP disk-usage constants match src/diskuse.rs (exact numbers)
  * HELP mentions both Credential Manager prefixes (WindowsToolbox/ and Procwell/)
  * In-app Disk usage guide safety text is not still "read-only only"

Usage:
    python3 tools/check_docs.py [--root DIR]
    python3 tools/check_docs.py --fixture tools/fixtures/docs_fail_gpu_trainer
    python3 tools/test_check_docs.py

Exit code 1 on any error. Diagnostics name the rule and the fix.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

BANNED_CURRENT = [
    # Removed in v0.12.0 — must not appear as a current capability.
    (re.compile(r"supervise a GPU training job", re.I), "gpu-trainer-removed",
     "GPU Trainer was removed in v0.12.0; remove current advertising (historical changelog notes are fine in CHANGELOG.md only)."),
    (re.compile(r"GPU training:\s*heat", re.I), "gpu-trainer-risk-row",
     "Remove the GPU training risk row; the trainer no longer ships."),
    (re.compile(r"\bgpu\s*trainer\b", re.I), "gpu-trainer-name",
     "Do not present GPU Trainer as a current feature outside FEATURE_MAP removal notes / CHANGELOG."),
]

DISK_CONST_RE = {
    "MAX_ENTRIES": re.compile(r"pub const MAX_ENTRIES:\s*u64\s*=\s*([0-9_]+)"),
    "MAX_DEPTH": re.compile(r"pub const MAX_DEPTH:\s*usize\s*=\s*([0-9_]+)"),
    "MAX_CHILDREN": re.compile(r"pub const MAX_CHILDREN:\s*usize\s*=\s*([0-9_]+)"),
}


def cargo_version(root: Path) -> str:
    m = re.search(r'^version\s*=\s*"([^"]+)"', (root / "Cargo.toml").read_text(encoding="utf-8"), re.M)
    if not m:
        raise SystemExit("check_docs: could not read version from Cargo.toml")
    return m.group(1)


def rust_consts(root: Path) -> dict[str, int]:
    text = (root / "src" / "diskuse.rs").read_text(encoding="utf-8")
    out = {}
    for name, rx in DISK_CONST_RE.items():
        m = rx.search(text)
        if not m:
            raise SystemExit(f"check_docs: missing {name} in src/diskuse.rs")
        out[name] = int(m.group(1).replace("_", ""))
    return out


def entries_documented(fmap: str, value: int) -> bool:
    plain = str(value)
    grouped = f"{value:,}"
    return plain in fmap or grouped in fmap


def check(root: Path) -> list[str]:
    errors: list[str] = []
    version = cargo_version(root)
    fmap = (root / "FEATURE_MAP.md").read_text(encoding="utf-8")
    readme = (root / "README.md").read_text(encoding="utf-8")
    help_md = (root / "docs" / "HELP.md").read_text(encoding="utf-8")

    if not re.search(rf"(?m)^.*Current version:\s*{re.escape(version)}\s*\.?\s*$", fmap):
        errors.append(
            f"FEATURE_MAP.md:version-sync: error: expected a line containing 'Current version: {version}'. "
            f"Update the feature map header when Cargo.toml changes."
        )

    # Banlist only applies to user-facing current docs, not CHANGELOG history.
    for path, text in [("README.md", readme), ("docs/HELP.md", help_md)]:
        for rx, rule, hint in BANNED_CURRENT:
            if rx.search(text):
                errors.append(f"{path}:{rule}: error: {hint}")

    # FEATURE_MAP may mention removal; still ban presenting it as current.
    if re.search(r"supervise a GPU training job", fmap, re.I):
        errors.append("FEATURE_MAP.md:gpu-trainer-removed: error: do not advertise GPU training as current.")

    consts = rust_consts(root)
    if not re.search(rf"at most {consts['MAX_CHILDREN']} children per folder", fmap):
        errors.append(
            f"FEATURE_MAP.md:disk-children: error: expected 'at most {consts['MAX_CHILDREN']} children per folder' "
            f"to match src/diskuse.rs MAX_CHILDREN."
        )
    if not re.search(rf"{consts['MAX_DEPTH']} levels kept", fmap):
        errors.append(
            f"FEATURE_MAP.md:disk-depth: error: expected '{consts['MAX_DEPTH']} levels kept' "
            f"to match src/diskuse.rs MAX_DEPTH."
        )
    if not entries_documented(fmap, consts["MAX_ENTRIES"]):
        errors.append(
            f"FEATURE_MAP.md:disk-entries: error: expected MAX_ENTRIES={consts['MAX_ENTRIES']} documented "
            f"(as {consts['MAX_ENTRIES']} or {consts['MAX_ENTRIES']:,})."
        )

    if "WindowsToolbox/" not in help_md:
        errors.append("docs/HELP.md:cred-windows-toolbox: error: document the WindowsToolbox/ Credential Manager prefix.")
    if "Procwell/" not in help_md and "virustotal-api-key" not in help_md:
        errors.append(
            "docs/HELP.md:cred-procwell: error: document the Procwell/virustotal-api-key Credential Manager entry."
        )

    # Silent speak must not be described as a full recognition product in HELP/README current text.
    if re.search(r"Silent speak[^\n]{0,80}recognis", help_md, re.I) and "does not recognise" not in help_md.lower() and "not recognise" not in help_md.lower():
        errors.append("docs/HELP.md:silent-speak: error: Silent speak is a camera preview only; say it does not recognise speech.")

    guide = root / "src" / "guide.rs"
    if guide.is_file():
        g = guide.read_text(encoding="utf-8")
        # Disk usage is no longer read-only-only once Open / Recycle ship.
        if re.search(r'Tab::DiskUsage[\s\S]{0,800}?safety:\s*"Read-only\. Nothing is deleted or moved\."', g):
            errors.append(
                "src/guide.rs:disk-guide-safety: error: Disk usage guide still says read-only only; "
                "update safety text for Open in Explorer / Recycle Bin (Preview)."
            )

    return errors


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", type=Path, default=None)
    ap.add_argument("--fixture", type=Path, default=None, help="Treat this directory as the repo root (for tests).")
    args = ap.parse_args()
    root = args.fixture or args.root or Path(__file__).resolve().parent.parent
    errs = check(root)
    if errs:
        print("FAILED:")
        for e in errs:
            print(f" - {e}")
        return 1
    print(f"ok: docs check passed for version {cargo_version(root)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
