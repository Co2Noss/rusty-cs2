"""Build the RustRPC app icon from the orange app logo.

Writes assets/icon.png (256x256) and assets/icon.ico (multi-size, used for
the exe, the window and the tray icon). The artwork comes from
tools/make_logos.py (build_app), so the icon matches the in-app logo.
Needs Pillow.

Run from the project folder:  python tools/make_icon.py
"""

import sys
from pathlib import Path

from PIL import Image

sys.dont_write_bytecode = True
from make_logos import build_app  # noqa: E402  (no __pycache__ in tools/)

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"


def main() -> None:
    master = build_app().resize((256, 256), Image.LANCZOS)
    ASSETS.mkdir(exist_ok=True)
    master.save(ASSETS / "icon.png")
    sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    master.save(ASSETS / "icon.ico", format="ICO", sizes=sizes)
    print("Wrote assets/icon.png and assets/icon.ico")


if __name__ == "__main__":
    main()
