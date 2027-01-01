#!/usr/bin/env python3
"""Unit tests for tools/lint_colors.py.

Run: python3 -m unittest tools/test_lint_colors.py  (or python3 tools/test_lint_colors.py)
"""
from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LINT = ROOT / "tools" / "lint_colors.py"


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


class LintColorsTests(unittest.TestCase):
    def test_failing_fixture_hard_coded_rgb(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(
                tmp,
                {"src/ui.rs": "fn paint() { let c = Color32::from_rgb(1, 2, 3); }\n"},
            )
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertIn("src/ui.rs", r.stdout)
            actionable = "theme palette" in r.stdout.lower() or "lint-colors: allow" in r.stdout
            self.assertTrue(actionable, r.stdout)

    def test_passing_near_miss_variable_rgb(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(
                tmp,
                {"src/ui.rs": "fn paint(r: u8, g: u8, b: u8) { let _ = Color32::from_rgb(r, g, b); }\n"},
            )
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("ok:", r.stdout)

    def test_theme_module_is_exempt(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(
                tmp,
                {},
                theme="pub fn palette() -> Color32 { Color32::from_rgb(10, 20, 30) }\n",
            )
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_allow_comment_suppresses(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(
                tmp,
                {"src/ui.rs": "fn logo() { let _ = Color32::WHITE; // lint-colors: allow brand logo glyph\n}\n"},
            )
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_transparent_is_allowed(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(tmp, {"src/ui.rs": "fn clear() { let _ = Color32::TRANSPARENT; }\n"})
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_named_white_fails(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            write_tree(tmp, {"src/ui.rs": "fn bad() { let _ = Color32::WHITE; }\n"})
            r = run_lint(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            actionable = "theme palette" in r.stdout.lower() or "lint-colors: allow" in r.stdout
            self.assertTrue(actionable, r.stdout)


if __name__ == "__main__":
    unittest.main()