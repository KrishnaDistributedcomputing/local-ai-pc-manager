#!/usr/bin/env python3
"""Build Microsoft Store / MSIX tile and logo PNGs from assets/icon.png.

Requires Pillow. Writes under packaging/msix/Assets/ (committed so CI does not need Pillow).

  python3 tools/make_msix_assets.py
  python3 tools/make_msix_assets.py --check   # verify expected files exist and match sizes
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "assets" / "icon.png"
OUT = ROOT / "packaging" / "msix" / "Assets"


def _png_size(path: Path) -> tuple[int, int]:
    """Read width/height from a PNG IHDR without requiring Pillow."""
    data = path.read_bytes()
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"not a PNG: {path}")
    # IHDR: length(4) + type(4) + width(4) + height(4)
    import struct

    width, height = struct.unpack(">II", data[16:24])
    return width, height

# (basename without scale, list of (scale_pct, width, height))
# Square44 also gets targetsize-* and altform-unplated variants.
SCALES = (100, 125, 150, 200, 400)


def scale_size(base_w: int, base_h: int, scale: int) -> tuple[int, int]:
    return (max(1, round(base_w * scale / 100)), max(1, round(base_h * scale / 100)))


ASSETS: list[tuple[str, int, int]] = [
    ("Square150x150Logo", 150, 150),
    ("Square44x44Logo", 44, 44),
    ("Wide310x150Logo", 310, 150),
    ("LargeTile", 310, 310),
    ("SmallTile", 71, 71),
    ("StoreLogo", 50, 50),
    ("SplashScreen", 620, 300),
]

TARGET_SIZES = (16, 24, 32, 48, 256)


def fit_icon(src: Image.Image, width: int, height: int, *, splash: bool = False) -> Image.Image:
    """Centre the icon on a transparent canvas; SplashScreen uses a soft dark fill."""
    canvas = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    if splash:
        canvas = Image.new("RGBA", (width, height), (32, 32, 32, 255))
    # Keep margin so the glyph is not clipped by Windows tile chrome.
    margin = 0.12 if not splash else 0.22
    box = (int(width * (1 - margin)), int(height * (1 - margin)))
    icon = src.copy()
    icon.thumbnail(box, Image.Resampling.LANCZOS)
    x = (width - icon.width) // 2
    y = (height - icon.height) // 2
    canvas.paste(icon, (x, y), icon)
    return canvas


def expected_files() -> list[tuple[Path, int, int]]:
    files: list[tuple[Path, int, int]] = []
    for name, bw, bh in ASSETS:
        for scale in SCALES:
            w, h = scale_size(bw, bh, scale)
            files.append((OUT / f"{name}.scale-{scale}.png", w, h))
        # Unscaled name used by the manifest (scale-100 content).
        files.append((OUT / f"{name}.png", bw, bh))
    for ts in TARGET_SIZES:
        files.append((OUT / f"Square44x44Logo.targetsize-{ts}.png", ts, ts))
        files.append((OUT / f"Square44x44Logo.targetsize-{ts}_altform-unplated.png", ts, ts))
    return files


def generate() -> None:
    try:
        from PIL import Image
    except ImportError:
        print("error: Pillow is required to generate assets (pip install Pillow)", file=sys.stderr)
        sys.exit(2)
    if not SRC.is_file():
        raise SystemExit(f"missing source icon: {SRC}")
    src = Image.open(SRC).convert("RGBA")
    OUT.mkdir(parents=True, exist_ok=True)
    for name, bw, bh in ASSETS:
        splash = name == "SplashScreen"
        for scale in SCALES:
            w, h = scale_size(bw, bh, scale)
            img = fit_icon(src, w, h, splash=splash)
            img.save(OUT / f"{name}.scale-{scale}.png", optimize=True)
        fit_icon(src, bw, bh, splash=splash).save(OUT / f"{name}.png", optimize=True)
    for ts in TARGET_SIZES:
        icon = fit_icon(src, ts, ts)
        icon.save(OUT / f"Square44x44Logo.targetsize-{ts}.png", optimize=True)
        icon.save(OUT / f"Square44x44Logo.targetsize-{ts}_altform-unplated.png", optimize=True)
    print(f"wrote {len(expected_files())} PNGs under {OUT.relative_to(ROOT)}")


def check() -> None:
    missing = []
    wrong = []
    for path, w, h in expected_files():
        if not path.is_file():
            missing.append(path.name)
            continue
        try:
            size = _png_size(path)
        except ValueError as e:
            wrong.append(str(e))
            continue
        if size != (w, h):
            wrong.append(f"{path.name}: got {size}, want {(w, h)}")
    if missing or wrong:
        for m in missing:
            print(f"missing: {m}", file=sys.stderr)
        for wmsg in wrong:
            print(f"size: {wmsg}", file=sys.stderr)
        raise SystemExit(1)
    print(f"ok: {len(expected_files())} assets in {OUT.relative_to(ROOT)}")


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--check", action="store_true", help="verify committed assets without rewriting")
    args = p.parse_args()
    if args.check:
        check()
    else:
        generate()
        check()


if __name__ == "__main__":
    main()
