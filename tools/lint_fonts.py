#!/usr/bin/env python3
"""Font-size lint for Procwell UI code.

Numeric font sizes outside src/theme.rs fail CI unless they use the type-scale
constants there or match the whitelisted icon/plot sizes below.

Usage:
    python3 tools/lint_fonts.py [--root DIR]

Inline exceptions:
    // lint-fonts: allow <reason>     on the same or the previous line

Standard library only.
"""
from __future__ import annotations

import argparse
import os
import re
import sys

ALLOW_RE = re.compile(r"lint-fonts:\s*allow\s+(\S+)")
# Type scale (12, 14, 16, 28): only in theme.rs.
TYPE_SCALE = frozenset({12.0, 14.0, 16.0, 28.0})
# Icon badges, gauges, plots, banner compact titles, tabular numbers, etc.
WHITELIST_SIZES = frozenset({
    11.0, 11.5, 12.5, 13.0, 13.5, 15.0, 15.5, 18.0, 20.0, 21.0, 22.0, 24.0, 26.0, 32.0, 34.0, 36.0, 38.0, 40.0, 44.0, 96.0,
})
SIZE_RE = re.compile(
    r"(?:(?:egui::)?RichText::[^;{]*?\.size\(|FontId::(?:new|proportional)\()"
    r"\s*(-?\d+(?:\.\d+)?)(?:_f32|_f64)?(?=\s*[,)])",
)
FLOAT_RE = re.compile(r"^-?(?:\d+|\d*\.\d+)(?:_f32|_f64)?$")

MESSAGE = (
    "hard-coded font size; use theme::{CAPTION,BODY,SECTION,PAGE_TITLE} in src/theme.rs "
    "or add // lint-fonts: allow <reason>"
)


def line_of(src: str, pos: int) -> int:
    return src.count("\n", 0, pos) + 1


def is_test_region(code: str, pos: int, path: str) -> bool:
    p = path.replace("\\", "/")
    b = os.path.basename(p)
    if b.endswith("tests.rs") or "/tests/" in p or b in ("bench_tests.rs", "fuzz_tests.rs"):
        return True
    for m in re.finditer(r"#\[cfg\(test\)\]", code[:pos]):
        ob = code.find("{", m.end())
        sc = code.find(";", m.end())
        if ob < 0 or (0 <= sc < ob):
            continue
        depth = 0
        k = ob
        while k < len(code):
            if code[k] == "{":
                depth += 1
            elif code[k] == "}":
                depth -= 1
                if depth == 0:
                    break
            k += 1
        if ob < pos < k:
            return True
    return False


def parse_float(tok: str) -> float | None:
    t = tok.strip().replace("_f32", "").replace("_f64", "")
    if not FLOAT_RE.match(tok.strip()):
        return None
    try:
        return float(t)
    except ValueError:
        return None


def allows(lines: list[str], line_idx: int) -> bool:
    for idx in (line_idx, line_idx - 1):
        if idx < 0:
            continue
        m = ALLOW_RE.search(lines[idx])
        if m and m.group(1):
            return True
    return False


def rel_path(root: str, path: str) -> str:
    path = os.path.abspath(path)
    root = os.path.abspath(root)
    if path.startswith(root + os.sep):
        return path[len(root) + 1 :].replace("\\", "/")
    return path.replace("\\", "/")


def is_theme_file(root: str, path: str) -> bool:
    return os.path.normpath(path) == os.path.normpath(os.path.join(root, "src", "theme.rs"))


def size_allowed(value: float, *, in_theme: bool) -> bool:
    if in_theme:
        return True
    if value in TYPE_SCALE:
        return False
    return value in WHITELIST_SIZES


def check_file(root: str, path: str) -> list[tuple[str, int, str]]:
    in_theme = is_theme_file(root, path)
    with open(path, encoding="utf-8") as f:
        src = f.read()
    lines = src.split("\n")
    findings: list[tuple[str, int, str]] = []
    display = rel_path(root, path)

    for m in SIZE_RE.finditer(src):
        pos = m.start()
        if is_test_region(src, pos, path):
            continue
        ln = line_of(src, pos)
        if allows(lines, ln - 1):
            continue
        val = parse_float(m.group(1))
        if val is None:
            continue
        if size_allowed(val, in_theme=in_theme):
            continue
        findings.append((display, ln, MESSAGE))

    return findings


def iter_rust_sources(root: str):
    src_dir = os.path.join(root, "src")
    if not os.path.isdir(src_dir):
        return
    for dp, _, fns in os.walk(src_dir):
        for fn in sorted(fns):
            if fn.endswith(".rs"):
                yield os.path.join(dp, fn)


def run(root: str) -> list[tuple[str, int, str]]:
    root = os.path.abspath(root)
    out: list[tuple[str, int, str]] = []
    for path in iter_rust_sources(root):
        out.extend(check_file(root, path))
    out.sort(key=lambda t: (t[0], t[1], t[2]))
    return out


def main(argv: list[str] | None = None) -> int:
    default_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    ap = argparse.ArgumentParser(description="Procwell font-size lint")
    ap.add_argument("--root", default=default_root)
    a = ap.parse_args(argv)
    findings = run(a.root)
    for path, line, msg in findings:
        print(f"{path}:{line}: {msg}")
    if findings:
        return 1
    print("ok: no disallowed hard-coded font sizes outside src/theme.rs")
    return 0


if __name__ == "__main__":
    sys.exit(main())