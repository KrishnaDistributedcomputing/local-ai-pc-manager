#!/usr/bin/env python3
"""Tests for tools/check_docs.py: failing fixture, passing near-miss, actionable diagnostic."""
from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECK = ROOT / "tools" / "check_docs.py"


def run(root: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, str(CHECK), "--fixture", str(root)], capture_output=True, text=True)


def base_tree(tmp: Path) -> None:
    (tmp / "src").mkdir()
    (tmp / "docs").mkdir()
    (tmp / "Cargo.toml").write_text('[package]\nname = "procwell"\nversion = "0.16.0"\n', encoding="utf-8")
    (tmp / "src" / "diskuse.rs").write_text(
        "pub const MAX_ENTRIES: u64 = 3_000_000;\npub const MAX_DEPTH: usize = 6;\npub const MAX_CHILDREN: usize = 30;\n",
        encoding="utf-8",
    )
    (tmp / "src" / "guide.rs").write_text(
        'Tab::DiskUsage => PageGuide {\n'
        '            safety: "Read-only inspection of sizes; Open in Explorer and Move to Recycle Bin (Preview) act only on a confirmed path.",\n'
        "        },\n",
        encoding="utf-8",
    )
    (tmp / "FEATURE_MAP.md").write_text(
        "# map\nCurrent version: 0.16.0.\n"
        "Disk usage: at most 3,000,000 entries; at most 30 children per folder; 6 levels kept.\n"
        "Removed: GPU Trainer in v0.12.0.\n",
        encoding="utf-8",
    )
    (tmp / "README.md").write_text(
        "# Procwell\nGPU usage and temperature readings stay on the Dashboard.\n",
        encoding="utf-8",
    )
    (tmp / "docs" / "HELP.md").write_text(
        "# Help\nCredential Manager names begin with WindowsToolbox/ for LLM keys;\n"
        "VirusTotal uses Procwell/virustotal-api-key.\n"
        "Silent speak is a camera preview and does not recognise speech.\n",
        encoding="utf-8",
    )


class CheckDocsTests(unittest.TestCase):
    def test_passing_near_miss_allows_gpu_usage_wording(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            r = run(tmp)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("ok:", r.stdout)

    def test_failing_fixture_gpu_trainer_advert(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "README.md").write_text(
                "# Procwell\nIt can supervise a GPU training job while you are away.\n",
                encoding="utf-8",
            )
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("gpu-trainer-removed", r.stdout)
            self.assertIn("GPU Trainer was removed", r.stdout)

    def test_failing_fixture_gpu_trainer_case_insensitive(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "README.md").write_text("# Procwell\nTry the gpu trainer today.\n", encoding="utf-8")
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("gpu-trainer-name", r.stdout)

    def test_failing_fixture_disk_constant_drift(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "FEATURE_MAP.md").write_text(
                "# map\nCurrent version: 0.16.0.\n"
                "Disk usage: at most 3,000,000 entries; at most 60 children per folder; 12 levels kept.\n",
                encoding="utf-8",
            )
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertTrue("disk-children" in r.stdout or "disk-depth" in r.stdout)
            self.assertIn("MAX_CHILDREN", r.stdout)

    def test_failing_fixture_entries_must_match_source_not_hardcoded(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "src" / "diskuse.rs").write_text(
                "pub const MAX_ENTRIES: u64 = 4_000_000;\npub const MAX_DEPTH: usize = 6;\npub const MAX_CHILDREN: usize = 30;\n",
                encoding="utf-8",
            )
            # FEATURE_MAP still documents the old 3,000,000 — must fail.
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("disk-entries", r.stdout)

    def test_failing_fixture_version_header(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "FEATURE_MAP.md").write_text(
                "# map\nCurrent version: 0.15.0.\n"
                "Also mentions 0.16.0 somewhere else.\n"
                "Disk usage: at most 3,000,000 entries; at most 30 children per folder; 6 levels kept.\n",
                encoding="utf-8",
            )
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("version-sync", r.stdout)

    def test_failing_fixture_disk_guide_safety(self):
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            base_tree(tmp)
            (tmp / "src" / "guide.rs").write_text(
                'Tab::DiskUsage => PageGuide {\n            safety: "Read-only. Nothing is deleted or moved.",\n        },\n',
                encoding="utf-8",
            )
            r = run(tmp)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("disk-guide-safety", r.stdout)


if __name__ == "__main__":
    unittest.main()
