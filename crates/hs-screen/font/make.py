#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes the letters of the printers' screens: `make.py <directory with Inter's .otf> <NotoSansCJK-Medium.ttc>`.

They are Inter's, and for Japanese those of Noto Sans CJK JP that `words/ja.tsv` needs for what is in `words/screen.txt`: to
be made anew if that has others. Both are under the OFL.

A font here is: how many letters (u16), how high a line is and where its base is (u8 each),
then for each letter, in order, which it is (u16), how wide and high its picture is, where
that goes from the place on the base (i8 each) and how far it is to the next (u8), and where
the picture starts (u16, in units of 4 bytes). Pictures follow, half a byte a pixel, each row
beginning with a new byte. All numbers little-endian. `src/font.rs` reads it.
"""
import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).parent
WORDS = HERE / "../../../words"
# What names in Europe and the Americas are written with, and what the screens say.
LATIN = [*range(0x20, 0x7F), *range(0xA0, 0x180), *range(0x400, 0x460), 0x490, 0x491, 0x2116, *map(ord, "–—‘’“”„…€→•◌")]
FIGURES = [*map(ord, "0123456789% ")]


def japanese() -> list[int]:
    """What Inter does not have of what the screens say in Japanese."""
    says = set((WORDS / "screen.txt").read_text().splitlines())
    lines = (line.split("\t") for line in (WORDS / "ja.tsv").read_text().splitlines())
    return sorted({ord(letter) for line in lines if line[0] in says for letter in line[1] if ord(letter) >= 0x3000})


def main(inter: Path, noto: Path) -> None:
    both = LATIN + japanese()
    fonts = [("small", "Inter-Medium.otf", 15, both), ("strong", "Inter-SemiBold.otf", 19, both),
             ("large", "InterDisplay-SemiBold.otf", 50, FIGURES),
             # For a screen with 480 by 320 pixels: a third larger.
             ("small-480", "Inter-Medium.otf", 20, both), ("strong-480", "Inter-SemiBold.otf", 25, both),
             ("large-480", "InterDisplay-SemiBold.otf", 66, FIGURES)]
    for name, file, size, letters in fonts:
        # Figures as wide as each other, so that a number does not jump about.
        latin = ImageFont.truetype(str(inter / file), size, layout_engine=ImageFont.Layout.RAQM)
        # The first in that file is the Japanese one. Its letters fill more of their size.
        wide_ones = ImageFont.truetype(str(noto), round(size * 0.94), index=0, layout_engine=ImageFont.Layout.RAQM)
        assert wide_ones.getname()[0] == "Noto Sans CJK JP", wide_ones.getname()
        up, down = latin.getmetrics()
        table, pictures = [], b""
        for letter in sorted(set(letters)):
            font, features = (wide_ones, []) if letter >= 0x3000 else (latin, ["tnum"])
            text = chr(letter)
            left, top, right, bottom = font.getbbox(text, anchor="ls", features=features)
            wide, high = max(0, right - left), max(0, bottom - top)
            assert letter < 0x3000 or (-up <= top and bottom <= down) or not high, f"{text} is higher than a line"
            image = Image.new("L", (max(1, wide), max(1, high)))
            ImageDraw.Draw(image).text((-left, -top), text, 255, font=font, anchor="ls", features=features)
            rows = b""
            for y in range(high):
                row = [round(image.getpixel((x, y)) / 17) for x in range(wide)] + [0]
                rows += bytes(row[x] << 4 | row[x + 1] for x in range(0, wide, 2))
            rows += b"\0" * (-len(rows) % 4)
            on = round(font.getlength(text, features=features))
            table.append(struct.pack("<HBBbbBxH", letter, wide, high, left, top, on, len(pictures) // 4))
            pictures += rows
        assert len(pictures) // 4 < 1 << 16
        out = struct.pack("<HBB", len(table), up + down, up) + b"".join(table) + pictures
        (HERE / f"{name}.bin").write_bytes(out)
        print(name, len(table), "letters", len(out), "bytes, line", up + down, "base", up)


main(Path(sys.argv[1]), Path(sys.argv[2]))
