"""Build the RustRPC logos.

Writes 1024x1024 PNGs with a transparent background into assets/logos/:

  rustrpc-app.png     app logo: orange tile, dark R with broadcast waves
  rpc-presence.png    RPC page logo: blurple tile, white P with online dot
  route-options.png   Route Options page logo: blue tile, shield with a route
  preview.png         dark sheet with all three logos at large and small sizes

Needs Pillow. Run from the project folder:  python tools/make_logos.py
"""

import math
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "logos"
BASE = 1024
SS = 3
S = BASE * SS

INK = (28, 20, 8)
WHITE = (255, 255, 255)
GREEN_DOT = (66, 214, 150)

BG = (13, 15, 19)
CARD = (22, 25, 31)
BORDER = (42, 47, 57)
TEXT = (232, 235, 240)
MUTED = (138, 146, 160)


def load_font(*names: str) -> str:
    for name in names:
        path = Path("C:/Windows/Fonts") / name
        if path.is_file():
            return str(path)
    raise SystemExit(f"No font found in C:/Windows/Fonts: {names}")


BLACK = ("seguibl.ttf", "ariblk.ttf", "arialbd.ttf", "segoeuib.ttf")
BOLD = ("segoeuib.ttf", "seguisb.ttf", "arialbd.ttf")
REGULAR = ("segoeui.ttf", "arial.ttf")


def vertical_gradient(top, bottom, size: int) -> Image.Image:
    img = Image.new("RGB", (size, size))
    draw = ImageDraw.Draw(img)
    for y in range(size):
        t = y / (size - 1)
        color = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        draw.line([(0, y), (size, y)], fill=color)
    return img.convert("RGBA")


def tile(top, bottom, rim, highlight):
    """Rounded-square tile with gradient, soft rim and top highlight."""
    mask = Image.new("L", (S, S), 0)
    margin = 40 * SS
    radius = 232 * SS
    ImageDraw.Draw(mask).rounded_rectangle(
        [margin, margin, S - margin, S - margin], radius=radius, fill=255
    )
    grad = vertical_gradient(top, bottom, S)
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)

    over = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    od = ImageDraw.Draw(over)
    od.rounded_rectangle(
        [margin, margin, S - margin, S - margin],
        radius=radius,
        outline=rim,
        width=14 * SS,
    )
    inset = 26 * SS
    od.rounded_rectangle(
        [margin + inset, margin + 22 * SS, S - margin - inset, S - margin - 22 * SS],
        radius=radius - 22 * SS,
        outline=highlight,
        width=10 * SS,
    )
    over.putalpha(ImageChops.multiply(over.getchannel("A"), mask))
    return Image.alpha_composite(img, over), grad


def draw_centered_text(img: Image.Image, text: str, font_name: str, size: int, center, fill):
    draw = ImageDraw.Draw(img)
    font = ImageFont.truetype(font_name, size * SS)
    bbox = draw.textbbox((0, 0), text, font=font)
    w = bbox[2] - bbox[0]
    h = bbox[3] - bbox[1]
    x = center[0] * SS - w / 2 - bbox[0]
    y = center[1] * SS - h / 2 - bbox[1]
    draw.text((x, y), text, font=font, fill=fill)


def bezier(p0, p1, p2, p3, steps: int = 32):
    pts = []
    for i in range(steps + 1):
        t = i / steps
        mt = 1.0 - t
        x = mt**3 * p0[0] + 3 * mt * mt * t * p1[0] + 3 * mt * t * t * p2[0] + t**3 * p3[0]
        y = mt**3 * p0[1] + 3 * mt * mt * t * p1[1] + 3 * mt * t * t * p2[1] + t**3 * p3[1]
        pts.append((x * SS, y * SS))
    return pts


def build_app() -> Image.Image:
    img, _ = tile((249, 191, 86), (228, 141, 42), (118, 68, 16, 130), (255, 232, 176, 70))
    ink = INK + (255,)
    draw_centered_text(img, "R", load_font(*BLACK), 600, (424, 524), ink)

    # Broadcast waves: a dot with two round-capped arcs, upper right.
    cx, cy, width = 656, 452, 38
    draw = ImageDraw.Draw(img)
    for radius in (92, 168):
        box = [
            (cx - radius) * SS,
            (cy - radius) * SS,
            (cx + radius) * SS,
            (cy + radius) * SS,
        ]
        draw.arc(box, 276, 352, fill=ink, width=width * SS)
        for angle in (276, 352):
            a = math.radians(angle)
            x = (cx + radius * math.cos(a)) * SS
            y = (cy + radius * math.sin(a)) * SS
            hr = width * SS / 2
            draw.ellipse([x - hr, y - hr, x + hr, y + hr], fill=ink)
    dot = 28 * SS
    draw.ellipse([cx * SS - dot, cy * SS - dot, cx * SS + dot, cy * SS + dot], fill=ink)
    return img


def build_rpc() -> Image.Image:
    img, _ = tile((126, 138, 255), (72, 84, 218), (30, 34, 108, 135), (214, 219, 255, 70))
    draw_centered_text(img, "P", load_font(*BLACK), 600, (444, 512), WHITE + (255,))

    # Online status dot at the lower right of the P.
    dx, dy, dot = 702, 656, 78
    draw = ImageDraw.Draw(img)
    draw.ellipse(
        [dx * SS - dot * SS, dy * SS - dot * SS, dx * SS + dot * SS, dy * SS + dot * SS],
        fill=GREEN_DOT + (255,),
    )
    return img


def shield_mask() -> Image.Image:
    dy = -28
    mask = Image.new("L", (S, S), 0)
    draw = ImageDraw.Draw(mask)
    pts = []
    pts += bezier((268, 348 + dy), (268, 318 + dy), (292, 298 + dy), (330, 298 + dy))
    pts += [(330 * SS, (298 + dy) * SS), (694 * SS, (298 + dy) * SS)]
    pts += bezier((694, 298 + dy), (732, 298 + dy), (756, 318 + dy), (756, 348 + dy))
    pts += [(756 * SS, (520 + dy) * SS)]
    pts += bezier((756, 520 + dy), (756, 664 + dy), (652, 766 + dy), (512, 842 + dy))
    pts += bezier((512, 842 + dy), (372, 766 + dy), (268, 664 + dy), (268, 520 + dy))
    pts += [(268 * SS, (348 + dy) * SS)]
    draw.polygon(pts, fill=255)

    # Route path cut out of the shield: S-curve with two end nodes. Drawn as
    # stamped circles so the curve has no seam between segments.
    cut = ImageDraw.Draw(mask)
    path = bezier((408, 620), (566, 636), (462, 410), (620, 426), 64)
    half = 48 * SS / 2
    for p in path:
        cut.ellipse([p[0] - half, p[1] - half, p[0] + half, p[1] + half], fill=0)
    for p in (path[0], path[-1]):
        r = 62 * SS
        cut.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=0)
    return mask


def build_route() -> Image.Image:
    img, _ = tile((108, 162, 255), (52, 102, 214), (18, 40, 108, 135), (204, 224, 255, 70))
    white = Image.new("RGBA", (S, S), WHITE + (255,))
    img.paste(white, (0, 0), shield_mask())
    return img


def text_at(img: Image.Image, text: str, font_name: str, size: int, center, fill):
    draw = ImageDraw.Draw(img)
    font = ImageFont.truetype(font_name, size)
    bbox = draw.textbbox((0, 0), text, font=font)
    w = bbox[2] - bbox[0]
    h = bbox[3] - bbox[1]
    x = center[0] - w / 2 - bbox[0]
    y = center[1] - h / 2 - bbox[1]
    draw.text((x, y), text, font=font, fill=fill)


def build_preview(logos) -> Image.Image:
    width, height = 1680, 780
    sheet = Image.new("RGBA", (width, height), BG + (255,))
    draw = ImageDraw.Draw(sheet)
    bold = load_font(*BOLD)
    regular = load_font(*REGULAR)
    for i, (logo, title, subtitle) in enumerate(logos):
        x = 40 + i * 540
        draw.rounded_rectangle(
            [x, 40, x + 520, 740], radius=22, fill=CARD + (255,), outline=BORDER + (255,), width=2
        )
        big = logo.resize((280, 280), Image.LANCZOS)
        sheet.alpha_composite(big, (x + 120, 82))
        text_at(sheet, title, bold, 36, (x + 260, 404), TEXT + (255,))
        text_at(sheet, subtitle, regular, 21, (x + 260, 446), MUTED + (255,))

        sizes = (104, 64, 40, 24)
        gap = 34
        total = sum(sizes) + gap * (len(sizes) - 1)
        sx = x + (520 - total) // 2
        base_y = 608
        for size in sizes:
            small = logo.resize((size, size), Image.LANCZOS)
            sheet.alpha_composite(small, (sx, base_y - size // 2))
            sx += size + gap
    return sheet


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    app = build_app()
    rpc = build_rpc()
    route = build_route()
    finals = []
    for name, img in (
        ("rustrpc-app.png", app),
        ("rpc-presence.png", rpc),
        ("route-options.png", route),
    ):
        final = img.resize((BASE, BASE), Image.LANCZOS)
        final.save(OUT / name)
        finals.append(final)
    preview = build_preview(
        [
            (finals[0], "RustRPC", "App logo"),
            (finals[1], "RPC Presence", "RPC page logo"),
            (finals[2], "Route Options", "Route Options page logo"),
        ]
    )
    preview.save(OUT / "preview.png")
    print("Wrote assets/logos/rustrpc-app.png, rpc-presence.png, route-options.png, preview.png")


if __name__ == "__main__":
    main()
