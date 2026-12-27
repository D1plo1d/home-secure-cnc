#!/usr/bin/env python3
# SPDX-License-Identifier: CC0-1.0
"""Makes the parts of the pen tray: `pip install cadquery-ocp`, then

  python3 examples/pen-tray/make.py && node tools/assembly/pack.mjs examples/pen-tray examples/pen-tray.assembly

`tray.step` has two bodies, each where it is in the finished thing: the tray, which is milled out of
one piece of wood, and one of the feet, which are printed. `bottom.dxf` is a plate with a shallow
pocket for each foot, on a layer of its own.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/step"))
from make import BRepFilletAPI_MakeFillet, box, cut, cylinder, edges_where, write  # noqa: E402
from OCP.gp import gp_Trsf  # noqa: E402

LONG, DEEP, HIGH, PLATE = 200, 80, 18, 6
FEET = [(16, 16), (LONG - 16, 16), (16, DEEP - 16), (LONG - 16, DEEP - 16)]
parts = Path(__file__).parent / "parts"


def rounded(shape, radius, where):
    fillet = BRepFilletAPI_MakeFillet(shape)
    for edge in edges_where(shape, where):
        fillet.Add(radius, edge)
    return fillet.Shape()


def upright(a, b):
    return abs(a[2] - b[2]) > 1


def hollow(x, y, w, d, z):
    """What is taken out: round at its corners, and rounder where its sides meet the bottom."""
    body = rounded(box(x, y, z, w, d, 40), 8, upright)
    return rounded(body, 5, lambda a, b: abs(a[2] - z) < 1e-6 and abs(b[2] - z) < 1e-6)


top = PLATE + HIGH
tray = rounded(box(0, 0, PLATE, LONG, DEEP, HIGH), 10, upright)
tray = rounded(tray, 3, lambda a, b: abs(a[2] - top) < 1e-6 and abs(b[2] - top) < 1e-6)
tray = cut(cut(tray, hollow(10, 10, 130, 60, PLATE + 4)), hollow(148, 10, 42, 60, PLATE + 4))
foot = cylinder(*FEET[0], -2, 7, 4)
write(parts / "tray.step", [("Tray", tray, (0.45, 0.3, 0.2), gp_Trsf()), ("Foot", foot, (0.15, 0.15, 0.15), gp_Trsf())])


def pairs(*all_of_them):
    return [str(v) for v in all_of_them]


r, bow = 10, 0.41421356
corners = [(r, 0, 0), (LONG - r, 0, bow), (LONG, r, 0), (LONG, DEEP - r, bow), (LONG - r, DEEP, 0), (r, DEEP, bow), (0, DEEP - r, 0), (0, r, bow)]
out = pairs(0, "SECTION", 2, "HEADER", 9, "$INSUNITS", 70, 4, 0, "ENDSEC", 0, "SECTION", 2, "ENTITIES", 0, "LWPOLYLINE", 8, "Outline", 90, len(corners), 70, 1)
for x, y, b in corners:
    out += pairs(10, x, 20, y, 42, b)
for x, y in FEET:
    out += pairs(0, "CIRCLE", 8, "Feet", 10, x, 20, y, 40, 7.2)
out += pairs(0, "ENDSEC", 0, "EOF", "")
(parts / "bottom.dxf").write_text("\n".join(out))
