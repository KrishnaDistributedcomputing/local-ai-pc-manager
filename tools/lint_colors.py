#!/usr/bin/env python3
"""Colour lint for Procwell UI code.

Hard-coded egui Color32 literals outside src/theme.rs fail CI. Palette colours must
come from src/theme.rs Fluent palette helpers (BG(), ACCENT(), TEXT(), and similar).

Usage:
    python3 tools/lint_colors.py [--root DIR]

Inline exceptions (use sparingly; give a short reason):
    // lint-colors: allow <reason>     on the same or the previous line

Standard library only.
"""
from __future__ import annotations

import argparse
import os
import re
import sys

ALLOW_RE = re.compile(r"lint-colors:\s*allow\s+(\S+)")
NAMED_COLORS = frozenset({
    "WHITE", "BLACK", "RED", "GREEN", "BLUE", "YELLOW",
    "LIGHT_GRAY", "DARK_GRAY", "GRAY", "KHAKI",
})
NAMED_RE = re.compile(r"Color32::(" + "|".join(NAMED_COLORS) + r")\b")
INT_LITERAL = re.compile(r"^-?(?:0x[0-9a-fA-F_]+|\d[\d_]*)(?:u8|u16|u32|i32|usize|f32|f64)?$")

FROM_METHODS = (
    "from_rgb",
    "from_rgba_unmultiplied",
    "from_rgba_premultiplied",
    "from_black_alpha",
    "from_white_alpha",
)
FROM_RE = re.compile(
    r"Color32::(" + "|".join(FROM_METHODS) + r")\s*\(([^)]*)\)",
)

MESSAGE = (
    "hard-coded Color32; use a theme palette helper (BG(), ACCENT(), TEXT(), …) "
    "or add // lint-colors: allow <reason>"
)


def line_of(src: str, pos: int) -> int:
    return src.count("\n", 0, pos) + 1


def is_test_region(code: str, pos: int, path: str) -> bool:
    """Skip #[cfg(test)] mod ... { ... } bodies (same idea as tools/lint_text.py)."""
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


def split_args(args: str) -> list[str]:
    parts: list[str] = []
    depth = 0
    start = 0
    for i, ch in enumerate(args):
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append(args[start:i])
            start = i + 1
    parts.append(args[start:])
    return parts


def args_contain_int_literal(args: str) -> bool:
    for arg in split_args(args):
        s = arg.strip()
        if not s:
            continue
        if INT_LITERAL.match(s):
            return True
    return False


def allows(lines: list[str], line_idx: int) -> bool:
    """line_idx is 0-based index into lines for the flagged line."""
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


def check_file(root: str, path: str) -> list[tuple[str, int, str]]:
    if is_theme_file(root, path):
        return []
    with open(path, encoding="utf-8") as f:
        src = f.read()
    lines = src.split("\n")
    findings: list[tuple[str, int, str]] = []
    display = rel_path(root, path)

    def maybe_add(pos: int) -> None:
        if is_test_region(src, pos, path):
            return
        ln = line_of(src, pos)
        if allows(lines, ln - 1):
            return
        findings.append((display, ln, MESSAGE))

    for m in NAMED_RE.finditer(src):
        maybe_add(m.start())

    for m in FROM_RE.finditer(src):
        if args_contain_int_literal(m.group(2)):
            maybe_add(m.start())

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
    ap = argparse.ArgumentParser(description="Procwell Color32 palette lint")
    ap.add_argument("--root", default=default_root)
    a = ap.parse_args(argv)
    findings = run(a.root)
    for path, line, msg in findings:
        print(f"{path}:{line}: {msg}")
    if findings:
        return 1
    print("ok: no hard-coded Color32 literals outside src/theme.rs")
    return 0


if __name__ == "__main__":
    sys.exit(main())