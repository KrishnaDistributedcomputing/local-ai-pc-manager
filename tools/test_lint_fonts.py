#!/usr/bin/env python3
"""Unit tests for tools/lint_fonts.py.

Run: python3 -m unittest tools/test_lint_fonts.py  (or python3 tools/test_lint_fonts.py)
"""
from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LINT = ROOT / "tools" / "lint_fonts.py"


def run_lint(root: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(LINT), "--root", str(root)],
        capture_output=True,
        text=True,
    )


def write_tree(root: Path, files: dict[str, str], *, theme: str = "") -> None:
    src = root / "src"
    src.mkdir(parents=True, exist_ok=True)
    (src / "theme.rs").write_text(theme, encoding="utf-8")
    for rel, text in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")


class LintFontsTests(unittest.TestCase):
    def test_type_scale_outside_theme_fails(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(tmp, {"src/ui.rs": "fn x() { let _ = egui::RichText::new(\"a\").size(14.0); }\n"})
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertIn("src/ui.rs", r.stdout)

    def test_whitelisted_icon_size_passes(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(tmp, {"src/ui.rs": "fn x() { let _ = egui::FontId::new(32.0, Default::default()); }\n"})
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_theme_module_exempt(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(tmp, {}, theme="pub const BODY: f32 = 14.0;\nfn x() { let _ = egui::RichText::new(\"\").size(14.0); }\n")
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_allow_comment_suppresses(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(
                tmp,
                {"src/ui.rs": "fn x() { let _ = egui::RichText::new(\"a\").size(17.0); // lint-fonts: allow custom plot\n}\n"},
            )
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()