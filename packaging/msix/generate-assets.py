#!/usr/bin/env python3
"""Regenerate the MSIX tile/logo PNGs from assets/logo-mark.png.

The generated PNGs are committed under packaging/msix/Assets/, so this
script only needs to run when the logo itself changes:

    python packaging/msix/generate-assets.py

Requires Pillow (pip install Pillow). Sizes follow the Microsoft Store
asset list: the base size plus the scale-100/125/150/200/400 variants
Windows picks from, and the targetsize variants used in the taskbar,
Start menu list, and Alt-Tab.
"""
import math
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "assets" / "logo-mark.png"
OUT = Path(__file__).resolve().parent / "Assets"

# name -> (width, height) at scale 100
BASE = {
    "StoreLogo": (50, 50),
    "Square44x44Logo": (44, 44),
    "Square71x71Logo": (71, 71),
    "Square150x150Logo": (150, 150),
    "Square310x310Logo": (310, 310),
    "Wide310x150Logo": (310, 150),
}
SCALES = (100, 125, 150, 200, 400)
TARGET_SIZES = (16, 24, 32, 48, 256)


def render(logo: Image.Image, width: int, height: int) -> Image.Image:
    """Center the square logo on a transparent canvas of width x height."""
    side = min(width, height)
    # Keep a small margin so the mark never touches the tile edge.
    inner = max(1, round(side * 0.92))
    mark = logo.resize((inner, inner), Image.LANCZOS)
    canvas = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    canvas.alpha_composite(mark, ((width - inner) // 2, (height - inner) // 2))
    return canvas


def main() -> None:
    logo = Image.open(SOURCE).convert("RGBA")
    OUT.mkdir(parents=True, exist_ok=True)
    written = []
    for name, (width, height) in BASE.items():
        for scale in SCALES:
            w = math.floor(width * scale / 100 + 0.5)
            h = math.floor(height * scale / 100 + 0.5)
            suffix = "" if scale == 100 else f".scale-{scale}"
            path = OUT / f"{name}{suffix}.png"
            render(logo, w, h).save(path)
            written.append(path.name)
    for size in TARGET_SIZES:
        for suffix in ("", "_altform-unplated"):
            path = OUT / f"Square44x44Logo.targetsize-{size}{suffix}.png"
            render(logo, size, size).save(path)
            written.append(path.name)
    print(f"Wrote {len(written)} assets to {OUT}")
    for name in sorted(written):
        print(f"  {name}")


if __name__ == "__main__":
    main()
