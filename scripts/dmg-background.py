#!/usr/bin/env python3
"""Draws the DMG window background in the house light theme: a #F7F7F7 page, #E5E5E5 hairlines,
#111 ink, the Penmail mark and wordmark, an arrow between the two icon slots and the instruction.

    python3 scripts/dmg-background.py      # writes bundle/dmg/background.png and background@2x.png

Needs Pillow. dmgbuild folds the two PNGs into one HiDPI .tiff. The layout matches
scripts/dmg-settings.py: a 640x400 content area, 112 pt icons centred at (160, 200) and (480, 200).

Why light: over a background picture Finder draws icon labels in black in both Light and Dark
appearance (checked on macOS 27), and their colour can't be set from .DS_Store. Black labels are
only readable on a light page. Run this again only when the design changes; the PNGs are committed.
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "bundle" / "dmg"
FONTS = ROOT / "app" / "penmail" / "assets" / "fonts"

W, H = 640, 400
PAGE = (247, 247, 247)  # #F7F7F7
HAIRLINE = (229, 229, 229)  # #E5E5E5
INK = (17, 17, 17)  # #111111
MUTED = (92, 92, 92)  # #5C5C5C, 6.4:1 on the page
ARROW = (120, 120, 120)  # #787878

# The mark (assets/penmail-lockup.svg) on its 9x8 pixel grid: the envelope body, the flap at
# 70 %, and the fold pixels at 20 %.
BODY = [(0, 3), (1, 3), (1, 4), (2, 4), (2, 5), (3, 5), (3, 6), (6, 6), (6, 5), (7, 5), (7, 4), (8, 4), (8, 3), (9, 3), (9, 8), (0, 8)]
FLAP = [(0, 1), (9, 1), (9, 2), (7, 2), (7, 3), (6, 3), (6, 4), (5, 4), (5, 5), (4, 5), (4, 4), (3, 4), (3, 3), (2, 3), (2, 2), (0, 2)]
FOLD = [(1, 2), (2, 3), (3, 4), (7, 2), (6, 3), (5, 4)]

PAD = 32
HEADER_Y = 44  # centre line of the header
HEADER_RULE = 80
ICON_Y = 200  # icon centres, as in dmg-settings.py
FOOTER_RULE = 320
FOOTER_Y = 360


def blend(c, a):
    return tuple(round(PAGE[i] + (c[i] - PAGE[i]) * a) for i in range(3))


def draw(scale: int) -> Image.Image:
    s = scale
    img = Image.new("RGB", (W * s, H * s), PAGE)
    d = ImageDraw.Draw(img)

    def font(name, size):
        return ImageFont.truetype(str(FONTS / name), size * s)

    def rule(y):
        d.rectangle([0, y * s, W * s, (y + 1) * s - 1], fill=HAIRLINE)

    # Header: the mark (rows 1-8 of its grid, 4 px a cell) and "Penmail", the tagline on the right.
    unit = 4
    ox, oy = PAD, HEADER_Y - (1 + 8) * unit / 2
    pts = lambda poly: [((ox + x * unit) * s, (oy + y * unit) * s) for x, y in poly]  # noqa: E731
    d.polygon(pts(BODY), fill=INK)
    d.polygon(pts(FLAP), fill=blend(INK, 0.7))
    for x, y in FOLD:
        x0, y0 = (ox + x * unit) * s, (oy + y * unit) * s
        d.rectangle([x0, y0, x0 + unit * s - 1, y0 + unit * s - 1], fill=blend(INK, 0.2))
    d.text(((PAD + 9 * unit + 12) * s, HEADER_Y * s), "Penmail", font=font("Inter-SemiBold.ttf", 20), fill=INK, anchor="lm")
    d.text(((W - PAD) * s, HEADER_Y * s), "EVERY INBOX. ONE WINDOW.", font=font("OpenMono-Regular.ttf", 12), fill=MUTED, anchor="rm")
    rule(HEADER_RULE)

    # The arrow between the icon slots: a 2 px shaft and a square-cornered head.
    x0, x1, y = 262, 374, ICON_Y
    d.rectangle([x0 * s, (y - 1) * s, x1 * s - 1, (y + 1) * s - 1], fill=ARROW)
    for i in range(9):
        d.rectangle([(x1 - i - 2) * s, (y - 1 - i) * s, (x1 - i) * s - 1, (y + 1 + i) * s - 1], fill=ARROW)

    # Footer: the instruction, a hairline above it.
    rule(FOOTER_RULE)
    d.text((W / 2 * s, FOOTER_Y * s), "Drag Penmail to Applications", font=font("Inter-Medium.ttf", 15), fill=INK, anchor="mm")
    return img


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for scale, name in ((1, "background.png"), (2, "background@2x.png")):
        img = draw(scale)
        img.save(OUT / name, dpi=(72 * scale, 72 * scale), optimize=True)
        print(OUT / name)


if __name__ == "__main__":
    main()
