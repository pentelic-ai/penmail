#!/usr/bin/env python3
"""Draws the DMG window background in the house style: dark grey, the Penmail mark, hairlines,
OpenMono labels and "Drag to Applications" between the two icon slots.

    python3 scripts/dmg-background.py      # writes bundle/dmg/background.png and background@2x.png

Needs Pillow. The layout matches scripts/dmg-settings.py: a 640x400 window, 128 pt icons centred
at (160, 196) and (480, 196). Run it again only when the design changes; the PNGs are committed.
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "bundle" / "dmg"
FONTS = ROOT / "app" / "penmail" / "assets" / "fonts"

W, H = 640, 400
BG = (22, 22, 22)  # --surface #161616
HAIRLINE = (46, 46, 46)  # --border #2E2E2E
MUTED = (143, 143, 143)  # --muted #8F8F8F
TEXT = (219, 219, 219)  # --emphasis #DBDBDB
INK = (250, 250, 250)  # --ink #FAFAFA
ICON = (106, 106, 106)  # --icon #6A6A6A

# The mark (assets/penmail-lockup.svg) on its 9x8 pixel grid: the envelope body, the flap at
# 70 %, and the fold pixels at 20 %.
BODY = [(0, 3), (1, 3), (1, 4), (2, 4), (2, 5), (3, 5), (3, 6), (6, 6), (6, 5), (7, 5), (7, 4), (8, 4), (8, 3), (9, 3), (9, 8), (0, 8)]
FLAP = [(0, 1), (9, 1), (9, 2), (7, 2), (7, 3), (6, 3), (6, 4), (5, 4), (5, 5), (4, 5), (4, 4), (3, 4), (3, 3), (2, 3), (2, 2), (0, 2)]
FOLD = [(1, 2), (2, 3), (3, 4), (7, 2), (6, 3), (5, 4)]


def blend(c, a):
    return tuple(round(BG[i] + (c[i] - BG[i]) * a) for i in range(3))


def draw(scale: int) -> Image.Image:
    img = Image.new("RGB", (W * scale, H * scale), BG)
    d = ImageDraw.Draw(img)
    s = scale

    def font(name, size):
        return ImageFont.truetype(str(FONTS / name), size * s)

    # Header: the mark and the wordmark label, a hairline under it.
    unit, ox, oy = 3, 32, 26
    pts = lambda poly: [((ox + x * unit) * s, (oy + y * unit) * s) for x, y in poly]  # noqa: E731
    d.polygon(pts(BODY), fill=INK)
    d.polygon(pts(FLAP), fill=blend(INK, 0.7))
    for x, y in FOLD:
        x0, y0 = (ox + x * unit) * s, (oy + y * unit) * s
        d.rectangle([x0, y0, x0 + unit * s - 1, y0 + unit * s - 1], fill=blend(INK, 0.2))
    d.text((68 * s, 38 * s), "PENMAIL", font=font("OpenMono-Medium.ttf", 13), fill=TEXT, anchor="lm")
    d.text(((W - 32) * s, 38 * s), "EVERY INBOX. ONE WINDOW.", font=font("OpenMono-Regular.ttf", 11), fill=MUTED, anchor="rm")
    d.rectangle([0, 72 * s, W * s, 72 * s + s - 1], fill=HAIRLINE)

    # The arrow between the icon slots: a hairline shaft and a square-cornered head.
    y = 196 * s
    d.rectangle([254 * s, y, 378 * s, y + s - 1], fill=ICON)
    for i in range(7):
        d.rectangle([(378 - i) * s, y - i * s, (379 - i) * s - 1, y + (i + 1) * s - 1], fill=ICON)

    # Footer: the instruction, a hairline above it.
    d.rectangle([0, 328 * s, W * s, 328 * s + s - 1], fill=HAIRLINE)
    d.text((W / 2 * s, 360 * s), "DRAG PENMAIL TO APPLICATIONS", font=font("OpenMono-Medium.ttf", 12), fill=TEXT, anchor="mm")
    return img


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for scale, name in ((1, "background.png"), (2, "background@2x.png")):
        img = draw(scale)
        img.info["dpi"] = (72 * scale, 72 * scale)
        img.save(OUT / name, dpi=(72 * scale, 72 * scale), optimize=True)
        print(OUT / name)


if __name__ == "__main__":
    main()
