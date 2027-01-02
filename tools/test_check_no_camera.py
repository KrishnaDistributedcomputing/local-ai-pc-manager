#!/usr/bin/env python3
"""Unit tests for tools/check_no_camera.py."""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_no_camera  # noqa: E402

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_no_camera.py")


def make_root(files: dict[str, str]) -> str:
    root = tempfile.mkdtemp(prefix="check-no-camera-")
    for rel, text in files.items():
        p = os.path.join(root, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
    return root


class CheckNoCameraTests(unittest.TestCase):
    def test_clean_tree_passes(self):
        root = make_root({
            "src/main.rs": "fn main() {}\n",
            "Cargo.toml": '[package]\nname = "procwell"\nversion = "0.16.2"\n',
        })
        self.assertEqual(check_no_camera.check(root), [])
        r = subprocess.run([sys.executable, SCRIPT, "--root", root], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_media_foundation_in_cargo_fails(self):
        root = make_root({
            "src/a.rs": "fn a() {}\n",
            "Cargo.toml": 'features = ["Win32_Media_MediaFoundation"]\n',
        })
        errs = check_no_camera.check(root)
        self.assertTrue(any("windows-feature-mf" in e for e in errs), errs)

    def test_imf_source_reader_fails(self):
        root = make_root({
            "src/cam.rs": "use windows::Win32::Media::MediaFoundation::IMFSourceReader;\n",
            "Cargo.toml": '[package]\nname = "x"\n',
        })
        errs = check_no_camera.check(root)
        self.assertTrue(any("imf-source-reader" in e or "rust-mf-path" in e for e in errs), errs)

    def test_silent_speak_ui_fails(self):
        root = make_root({
            "src/chat.rs": 'ui.label("Silent speak (Preview)");\n',
            "Cargo.toml": '[package]\nname = "x"\n',
        })
        errs = check_no_camera.check(root)
        self.assertTrue(any("silent-speak-ui" in e for e in errs), errs)

    def test_mfplat_dll_fails(self):
        root = make_root({
            "src/x.rs": 'let _ = "mfplat.dll";\n',
            "Cargo.toml": '[package]\nname = "x"\n',
        })
        errs = check_no_camera.check(root)
        self.assertTrue(any("mfplat-dll" in e for e in errs), errs)

    def test_user_visible_camera_string_fails(self):
        root = make_root({
            "src/guide.rs": 'safety: "Camera frames never leave the PC and are never saved.",\n',
            "Cargo.toml": '[package]\nname = "x"\n',
        })
        errs = check_no_camera.check(root)
        self.assertTrue(any("camera-user-string" in e or "camera-frames-string" in e for e in errs), errs)


if __name__ == "__main__":
    unittest.main()
