#!/usr/bin/env python3
"""Turn the .cells dumps written by the render tests into PNG pictures.

    python3 -I crates/quran-tty/tools/snap2png.py out/app-snapshots/cells out/app-snapshots/png [name-prefix ...]

Each cell is drawn 10x20 px with DejaVu Sans Mono, so the frames can be
looked at the way a terminal would show them (Arabic is not shaped here).
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

CW, CH = 10, 20
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
BOLD = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"
ITALIC = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf"


def rgb(h):
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def main():
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    prefixes = sys.argv[3:]
    dst.mkdir(parents=True, exist_ok=True)
    fonts = {
        "00": ImageFont.truetype(FONT, 15),
        "10": ImageFont.truetype(BOLD, 15),
        "01": ImageFont.truetype(ITALIC, 15),
        "11": ImageFont.truetype(BOLD, 15),
    }
    for path in sorted(src.glob("*.cells")):
        if prefixes and not any(path.name.startswith(p) for p in prefixes):
            continue
        lines = path.read_text(encoding="utf-8").split("\n")
        w, h = map(int, lines[0].split())
        img = Image.new("RGB", (w * CW, h * CH), (13, 17, 23))
        d = ImageDraw.Draw(img)
        for line in lines[1:]:
            parts = line.split(" ", 5)
            if len(parts) < 6:
                continue
            x, y, fg, bg, mods, sym = int(parts[0]), int(parts[1]), rgb(parts[2]), rgb(parts[3]), parts[4], parts[5]
            px, py = x * CW, y * CH
            d.rectangle([px, py, px + CW - 1, py + CH - 1], fill=bg)
            if sym == "▀":
                d.rectangle([px, py, px + CW - 1, py + CH // 2 - 1], fill=fg)
            elif sym == "▌":
                d.rectangle([px, py, px + CW // 2 - 1, py + CH - 1], fill=fg)
            elif sym in ("─", "━"):
                t = 1 if sym == "─" else 3
                d.rectangle([px, py + CH // 2 - t // 2, px + CW - 1, py + CH // 2 + t // 2], fill=fg)
            elif sym == "│":
                d.rectangle([px + CW // 2, py, px + CW // 2, py + CH - 1], fill=fg)
            elif sym.strip():
                d.text((px, py + 1), sym, font=fonts.get(mods, fonts["00"]), fill=fg)
        img.save(dst / (path.stem + ".png"))
        print(dst / (path.stem + ".png"))


if __name__ == "__main__":
    main()
