#!/usr/bin/env python3
"""Smoke test for tools/check_signing_hygiene.py."""
from __future__ import annotations

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    r = subprocess.run([sys.executable, str(ROOT / "tools" / "check_signing_hygiene.py")], cwd=ROOT)
    if r.returncode != 0:
        print("expected a clean tree to pass check_signing_hygiene.py", file=sys.stderr)
        return 1
    print("ok: check_signing_hygiene passes on this tree")
    return 0


if __name__ == "__main__":
    sys.exit(main())
