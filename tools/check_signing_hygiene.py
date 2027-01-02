#!/usr/bin/env python3
"""Refuse private signing material in the git tree (Microsoft Store / Authenticode).

Fails when a tracked file looks like a private key or certificate store (.pfx, .p12, .key,
codesign.key). Public .cer / .crt files are allowed. Also fails if an MSIX build output was
committed under packaging/msix/out or as a tracked .msix / .msixupload / .appxsym.

  python3 tools/check_signing_hygiene.py
"""
from __future__ import annotations

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BAD_SUFFIXES = {".pfx", ".p12", ".key", ".snk", ".jks", ".keystore"}
BAD_NAMES = {"codesign.key", "codesign.pfx"}
BAD_PACKAGING = {".msix", ".msixupload", ".appxsym"}


def tracked_files() -> list[str]:
    r = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "-z"],
        check=True,
        capture_output=True,
    )
    return [p for p in r.stdout.decode("utf-8", "surrogateescape").split("\0") if p]


def main() -> int:
    errors: list[str] = []
    for rel in tracked_files():
        p = Path(rel)
        name = p.name
        suf = p.suffix.lower()
        if name in BAD_NAMES or suf in BAD_SUFFIXES:
            errors.append(f"tracked private signing material: {rel}")
            continue
        if suf in BAD_PACKAGING or rel.startswith("packaging/msix/out/"):
            errors.append(f"tracked MSIX build output (generate in CI, do not commit): {rel}")
    if errors:
        print("FAILED:")
        for e in errors:
            print(f" - {e}")
        return 1
    print("ok: no private signing material or MSIX build outputs are tracked")
    return 0


if __name__ == "__main__":
    sys.exit(main())
