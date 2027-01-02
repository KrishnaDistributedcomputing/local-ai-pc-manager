#!/usr/bin/env python3
"""Fail if Media Foundation or camera-capture APIs reappear under src/.

Silent speak (camera preview) was removed in v0.16.2. This check keeps it gone:
source must not import Media Foundation or call webcam capture APIs again.

Usage:
    python3 tools/check_no_camera.py [--root DIR]
    python3 tools/test_check_no_camera.py

Exit code 1 on any match. Historical mentions in docs/CHANGELOG are out of scope.
"""
from __future__ import annotations

import argparse
import os
import re
import sys

# Patterns that would bring camera capture back. Keep specific; avoid ordinary words
# like "silent" uninstall or "camera" in unrelated comments about Windows indicators.
BANNED = [
    (re.compile(r"Win32_Media_MediaFoundation"), "windows-feature-mf",
     "Win32_Media_MediaFoundation must not return (Silent speak removed in v0.16.2)."),
    (re.compile(r"Win32::Media::MediaFoundation"), "rust-mf-path",
     "windows::Win32::Media::MediaFoundation must not return."),
    (re.compile(r"\bIMFSourceReader\b"), "imf-source-reader",
     "IMFSourceReader is camera capture; do not reintroduce it."),
    (re.compile(r"\bIMFMediaSource\b"), "imf-media-source",
     "IMFMediaSource is camera capture; do not reintroduce it."),
    (re.compile(r"\bMFCreateSourceReaderFromMediaSource\b"), "mf-create-reader",
     "MFCreateSourceReaderFromMediaSource must not return."),
    (re.compile(r"\bMFStartup\b"), "mf-startup",
     "MFStartup must not return."),
    (re.compile(r"\bmfplat\.dll\b", re.I), "mfplat-dll",
     "mfplat.dll must not be loaded (Silent speak removed in v0.16.2)."),
    (re.compile(r"\bmfreadwrite\.dll\b", re.I), "mfreadwrite-dll",
     "mfreadwrite.dll must not be loaded."),
    (re.compile(r"\bmfsensorgroup\.dll\b", re.I), "mfsensorgroup-dll",
     "mfsensorgroup.dll must not be loaded."),
    (re.compile(r"\bsilent_win\b"), "silent-win-mod",
     "silent_win must not return (camera module removed)."),
    (re.compile(r"mod\s+silent\b"), "silent-mod",
     "mod silent must not return (camera module removed)."),
    (re.compile(r"Silent speak", re.I), "silent-speak-ui",
     "Silent speak UI must not return; the feature was removed in v0.16.2."),
    # User-visible copy must not advertise a camera feature after removal.
    (re.compile(r'"(?:[^"\\]|\\.)*Camera frames(?:[^"\\]|\\.)*"'), "camera-frames-string",
     "User-visible string must not mention camera frames (Silent speak removed)."),
    (re.compile(r'"(?:[^"\\]|\\.)*\b[Cc]amera\b(?:[^"\\]|\\.)*"'), "camera-user-string",
     "User-visible string must not mention the camera (Silent speak removed)."),
    (re.compile(r'"(?:[^"\\]|\\.)*webcam(?:[^"\\]|\\.)*"', re.I), "webcam-user-string",
     "User-visible string must not mention a webcam (Silent speak removed)."),
]


def iter_src_files(root: str):
    src = os.path.join(root, "src")
    for dp, _, fns in os.walk(src):
        for fn in sorted(fns):
            if fn.endswith(".rs"):
                yield os.path.join(dp, fn)
    cargo = os.path.join(root, "Cargo.toml")
    if os.path.exists(cargo):
        yield cargo


def check(root: str) -> list[str]:
    errors: list[str] = []
    for path in iter_src_files(root):
        rel = os.path.relpath(path, root).replace("\\", "/")
        try:
            with open(path, encoding="utf-8") as f:
                text = f.read()
        except OSError as e:
            errors.append(f"{rel}:1:read: error: {e}")
            continue
        for i, line in enumerate(text.splitlines(), 1):
            for rx, rule, msg in BANNED:
                if rx.search(line):
                    errors.append(f"{rel}:{i}:{rule}: error: {msg}")
    return errors


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Guard against reintroducing camera / Media Foundation code")
    ap.add_argument("--root", default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    a = ap.parse_args(argv)
    errs = check(os.path.abspath(a.root))
    if errs:
        print("FAILED:")
        for e in errs:
            print(f" - {e}")
        return 1
    print("ok: no Media Foundation or camera-capture APIs under src/")
    return 0


if __name__ == "__main__":
    sys.exit(main())
