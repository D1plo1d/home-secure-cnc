#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares how web/cutter/drawing.js reads DXF with ezdxf, which many programs read it with.

    pip install ezdxf; tools/drawings/dxf.py [how many, 200]

Makes up drawings with everything flat in them that is read, in blocks within blocks, seen from
below, in all units and versions, and has both say what is where.
"""

import json, math, random, subprocess, sys, tempfile
from pathlib import Path

import logging

import ezdxf
from ezdxf import path

logging.getLogger("ezdxf").setLevel(logging.ERROR)
HERE = Path(__file__).resolve().parent
UNITS = {0: 1, 1: 25.4, 2: 304.8, 4: 1, 5: 10, 6: 1000}


def some(space, rnd, blocks, depth):
    at = lambda: (rnd.uniform(-50, 50), rnd.uniform(-50, 50))
    for _ in range(rnd.randint(1, 7)):
        about = {"layer": rnd.choice(["0", "Outline", "Pocket 3mm", "ENGRAVE"])}
        if rnd.random() < 0.3:
            about["color"] = rnd.randint(1, 255)
        below = {"extrusion": (0, 0, -1)} if rnd.random() < 0.2 else {}
        kind = rnd.randint(0, 8 if blocks and depth < 3 else 7)
        if kind == 0:
            space.add_line(at(), at(), dxfattribs=about)
        elif kind == 1:
            space.add_circle(at(), rnd.uniform(0.5, 30), dxfattribs=about | below)
        elif kind == 2:
            space.add_arc(at(), rnd.uniform(0.5, 30), rnd.uniform(0, 360), rnd.uniform(0, 360), dxfattribs=about | below)
        elif kind == 3 and space.doc.dxfversion > "AC1009":
            turn = rnd.uniform(0, 7)
            long = rnd.uniform(1, 30)
            whole = rnd.random() < 0.3
            space.add_ellipse(at(), (long * math.cos(turn), long * math.sin(turn)), rnd.uniform(0.1, 1), 0 if whole else rnd.uniform(0, 6), math.tau if whole else rnd.uniform(0, 6), dxfattribs=about | below)
        elif kind in (4, 5):
            corners = [(*at(), rnd.choice([0, 0, rnd.uniform(-1.5, 1.5)])) for _ in range(rnd.randint(2, 7))]
            closed = rnd.random() < 0.5
            if kind == 4 and space.doc.dxfversion > "AC1009":
                space.add_lwpolyline(corners, format="xyb", close=closed, dxfattribs=about | below)
            else:
                space.add_polyline2d(corners, format="xyb", close=closed, dxfattribs=about | below)
        elif kind == 6 and space.doc.dxfversion > "AC1009":
            points = [at() for _ in range(rnd.randint(4, 8))]
            if rnd.random() < 0.5:
                space.add_open_spline(points, degree=rnd.choice([2, 3]), dxfattribs=about)
            else:
                space.add_rational_spline(points, [rnd.uniform(0.3, 3) for _ in points], degree=3, dxfattribs=about)
        elif kind == 7:
            space.add_text("Nobody cuts this", dxfattribs=about)
        elif kind == 8:
            size = rnd.uniform(0.3, 2)
            more = {"rotation": rnd.uniform(0, 360), "xscale": size, "yscale": size * rnd.choice([1, 1, -1]), "zscale": size}
            if rnd.random() < 0.3:
                more |= {"column_count": 2, "row_count": 3, "column_spacing": 11, "row_spacing": 7}
            space.add_blockref(rnd.choice(blocks), at(), dxfattribs=about | more | below)


def flat(entity, name, out, places=()):
    """What ezdxf says, by layer: lines of points. `places`: where each block goes that it is in."""
    layer = entity.dxf.layer if entity.dxf.layer != "0" or name is None else name
    if entity.dxftype() == "INSERT":
        for one in entity.multi_insert() if entity.mcount > 1 else [entity]:
            for inner in entity.doc.blocks[entity.dxf.name]:
                flat(inner, layer, out, (one.matrix44(), *places))
    elif entity.dxftype() != "TEXT":
        if entity.dxftype() == "SPLINE":
            # As a path it would only be about where it is.
            points = list(entity.construction_tool().flattening(0.0002, segments=32))
        else:
            points = list(path.make_path(entity).flattening(0.0005))
        for place in places:
            points = list(place.transform_vertices(points))
        out.setdefault(layer, []).append([(p.x, p.y) for p in points])


def length(line):
    return sum(math.dist(a, b) for a, b in zip(line, line[1:]))


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 200
    with tempfile.TemporaryDirectory() as at:
        wanted = []
        for seed in range(count):
            rnd = random.Random(seed)
            doc = ezdxf.new(rnd.choice(["R12", "R2000", "R2010", "R2018"]))
            unit = rnd.choice(list(UNITS))
            doc.header["$INSUNITS"] = unit
            for name, colour in [("Outline", 1), ("Pocket 3mm", 5), ("ENGRAVE", 30)]:
                doc.layers.add(name, color=colour)
            blocks = []
            for n in range(rnd.randint(0, 3)):
                block = doc.blocks.new(f"B{n}", base_point=(rnd.uniform(-5, 5), rnd.uniform(-5, 5)))
                some(block, rnd, list(blocks), len(blocks))
                blocks.append(f"B{n}")
            some(doc.modelspace(), rnd, blocks, 0)
            doc.modelspace().add_line((0, 0), (1, 1), dxfattribs={"layer": "Outline"})
            file = Path(at) / f"{seed}.dxf"
            doc.saveas(file)
            out = {}
            # The oldest version has no units.
            scale = 1 if doc.dxfversion == "AC1009" else UNITS[unit]
            for entity in ezdxf.readfile(file).modelspace():
                flat(entity, None, out)
            lines = [line for some_ in out.values() for line in some_]
            low = [min(p[i] for line in lines for p in line) for i in (0, 1)]
            high = [max(p[i] for line in lines for p in line) for i in (0, 1)]
            wanted.append({
                "file": str(file),
                "size": [scale * (b - a) for a, b in zip(low, high)],
                "layers": {name: {
                    "long": scale * sum(map(length, some_)),
                    "low": [scale * (min(p[i] for line in some_ for p in line) - low[i]) for i in (0, 1)],
                    "high": [scale * (max(p[i] for line in some_ for p in line) - low[i]) for i in (0, 1)],
                } for name, some_ in out.items()},
            })
        (Path(at) / "wanted.json").write_text(json.dumps(wanted))
        sys.exit(subprocess.run(["node", HERE / "dxf.mjs", Path(at) / "wanted.json"]).returncode)


main()
