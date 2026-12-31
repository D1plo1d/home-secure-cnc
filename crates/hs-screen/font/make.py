#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes the letters of the printer's screen from Inter: `make.py <directory with Inter's .otf>`.

A font here is: how many letters (u16), how high a line is and where its base is (u8 each),
then for each letter, in order, which it is (u16), how wide and high its picture is, where
that goes from the place on the base (i8 each) and how far it is to the next (u8), and where
the picture starts (u16, in units of 2 bytes). Pictures follow, half a byte a pixel, each row
beginning with a new byte. All numbers little-endian. `src/font.rs` reads it.
"""
import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

# What names in Europe and the Americas are written with, and what the screens say.
LATIN = [*range(0x20, 0x7F), *range(0xA0, 0x180), *map(ord, "–—‘’“”…€→•◌")]
FIGURES = [*map(ord, "0123456789% ")]
FONTS = [("small", "Inter-Medium.otf", 15, LATIN), ("strong", "Inter-SemiBold.otf", 19, LATIN),
         ("large", "InterDisplay-SemiBold.otf", 50, FIGURES),
         # For a screen with 480 by 320 pixels: a third larger.
         ("small-480", "Inter-Medium.otf", 20, LATIN), ("strong-480", "Inter-SemiBold.otf", 25, LATIN),
         ("large-480", "InterDisplay-SemiBold.otf", 66, FIGURES)]


def main(inter: Path) -> None:
    here = Path(__file__).parent
    for name, file, size, letters in FONTS:
        # Figures as wide as each other, so that a number does not jump about.
        font = ImageFont.truetype(str(inter / file), size, layout_engine=ImageFont.Layout.RAQM)
        features = ["tnum"]
        up, down = font.getmetrics()
        table, pictures = [], b""
        for letter in sorted(set(letters)):
            text = chr(letter)
            left, top, right, bottom = font.getbbox(text, anchor="ls", features=features)
            wide, high = max(0, right - left), max(0, bottom - top)
            image = Image.new("L", (max(1, wide), max(1, high)))
            ImageDraw.Draw(image).text((-left, -top), text, 255, font=font, anchor="ls", features=features)
            rows = b""
            for y in range(high):
                row = [round(image.getpixel((x, y)) / 17) for x in range(wide)] + [0]
                rows += bytes(row[x] << 4 | row[x + 1] for x in range(0, wide, 2))
            rows += b"\0" * (len(rows) % 2)
            on = round(font.getlength(text, features=features))
            table.append(struct.pack("<HBBbbBxH", letter, wide, high, left, top, on, len(pictures) // 2))
            pictures += rows
        assert len(pictures) // 2 < 1 << 16
        out = struct.pack("<HBB", len(table), up + down, up) + b"".join(table) + pictures
        (here / f"{name}.bin").write_bytes(out)
        print(name, len(table), "letters", len(out), "bytes, line", up + down, "base", up)


main(Path(sys.argv[1]))
