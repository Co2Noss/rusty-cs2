"""Extract the CS2 Rich Presence art assets from their source images.

Reads assets/source/cs2_rich_presence_sheet.webp (12 tiles) plus the extra
art in assets/source/rush_001.webp, and writes one 1024x1024 PNG per asset to
assets/cs2_rpc/, named with the Discord asset key.

Usage: python tools/extract_assets.py
Needs Pillow and numpy (python -m pip install pillow numpy).
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "assets" / "source" / "cs2_rich_presence_sheet.webp"
OUT_DIR = ROOT / "assets" / "cs2_rpc"

# Tile grid measured on the 1024x1024 sheet.
COLS = [51, 292, 533, 774]
ROWS = [205, 479, 753]
TILE_W, TILE_H = 199, 200
CORNER_RADIUS = 17
# Rebuild this many pixels inward from the tile edge to remove the dark
# antialiased rim that the rounded corners left in the sheet.
CORNER_INSET = 2

# Row-major order matches the labels on the sheet.
NAMES = [
    "de_mirage", "de_inferno", "de_dust2", "de_nuke",
    "de_ancient", "de_anubis", "de_vertigo", "cs2_menu",
    "team_ct", "team_t", "mode_premier", "team_spec",
]

TARGET = 1024

# Standalone art that is not part of the sprite sheet: (asset key, source).
EXTRA_SOURCES = [
    ("rush_001", ROOT / "assets" / "source" / "rush_001.webp"),
]


def square_corners(tile: Image.Image, radius: int, inset: int) -> Image.Image:
    """Fill the rounded corners so the tile becomes a full square.

    The sheet tiles have rounded corners with the dark page background in
    them. The corner pixels are filled by diffusion from the tile border, so
    the fill follows the border color without streaks or dark edges.
    """
    w, h = tile.size
    arr = np.asarray(tile, dtype=np.float64).copy()

    mask = Image.new("L", (w, h), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (inset, inset, w - 1 - inset, h - 1 - inset),
        radius=radius - inset,
        fill=255,
    )
    outside = np.asarray(mask) < 128

    # Start: extend each row sideways from the tile border.
    for y in range(h):
        xs = np.where(~outside[y])[0]
        if xs.size == 0:
            continue
        left, right = int(xs[0]), int(xs[-1])
        arr[y, :left] = arr[y, left]
        arr[y, right + 1:] = arr[y, right]

    # Smooth the fill: repeated neighbor averaging on outside pixels only.
    for _ in range(250):
        up = np.vstack([arr[:1], arr[:-1]])
        down = np.vstack([arr[1:], arr[-1:]])
        left = np.hstack([arr[:, :1], arr[:, :-1]])
        right = np.hstack([arr[:, 1:], arr[:, -1:]])
        avg = (up + down + left + right) / 4.0
        arr[outside] = avg[outside]

    return Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")


def upscale(tile: Image.Image) -> Image.Image:
    big = tile.resize((TARGET, TARGET), Image.LANCZOS)
    # Mild sharpening after upscaling from 199x200 to 1024x1024.
    return big.filter(ImageFilter.UnsharpMask(radius=2.0, percent=55, threshold=2))


def export_extra(name: str, src: Path) -> None:
    """Convert a standalone square art image to a 1024x1024 PNG."""
    img = Image.open(src).convert("RGB")
    w, h = img.size
    if w != h:
        side = min(w, h)
        left, top = (w - side) // 2, (h - side) // 2
        img = img.crop((left, top, left + side, top + side))
    if img.size == (TARGET, TARGET):
        out = img
    elif img.size[0] < TARGET:
        out = upscale(img)
    else:
        out = img.resize((TARGET, TARGET), Image.LANCZOS)
    path = OUT_DIR / f"{name}.png"
    out.save(path, "PNG", optimize=True)
    print(f"{path.relative_to(ROOT)}  {out.size[0]}x{out.size[1]}  {path.stat().st_size // 1024} KB")


def main() -> None:
    if not SRC.exists():
        raise SystemExit(f"Source sheet not found: {SRC}")
    sheet = Image.open(SRC).convert("RGB")
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    idx = 0
    for y in ROWS:
        for x in COLS:
            name = NAMES[idx]
            idx += 1
            tile = sheet.crop((x, y, x + TILE_W, y + TILE_H))
            tile = square_corners(tile, CORNER_RADIUS, CORNER_INSET)
            out = upscale(tile)
            path = OUT_DIR / f"{name}.png"
            out.save(path, "PNG", optimize=True)
            print(f"{path.relative_to(ROOT)}  {out.size[0]}x{out.size[1]}  {path.stat().st_size // 1024} KB")

    for name, src in EXTRA_SOURCES:
        if src.exists():
            export_extra(name, src)
        else:
            print(f"skip {name}: {src.relative_to(ROOT)} not found")


if __name__ == "__main__":
    main()
