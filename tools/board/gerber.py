#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Reads Gerber and drill files with gerbonara (https://github.com/jaseg/gerbonara) and with ours,
and compares what is copper, and how far everything else is from it.

    tools/board/gerber.py <files or directories>..

Needs gerbonara, shapely and numpy, and `cargo build --release -p hs-board --example seen`.
"""

import contextlib, io, subprocess, sys, warnings
from pathlib import Path

import numpy as np
import shapely
from gerbonara import ExcellonFile, GerberFile
from gerbonara.utils import MM

warnings.filterwarnings("ignore")
ROOT = Path(__file__).resolve().parents[2]
SEEN = ROOT / "target/release/examples/seen"


def shape_of(path):
    """What is dark in it, as shapely has it."""
    out, runs = shapely.Polygon(), []

    def flush():
        nonlocal out, runs
        if runs:
            some = shapely.union_all([one for _, one in runs])
            out = out.union(some) if runs[0][0] else out.difference(some)
        runs = []

    for thing in GerberFile.open(path).objects:
        for one in thing.to_primitives(MM):
            if type(one).__name__ in ("Line", "Arc") and one.width == 0:
                continue
            if type(one).__name__ == "Circle":
                shape = shapely.Point(one.x, one.y).buffer(one.r, 64)
            elif type(one).__name__ == "Line":
                shape = shapely.LineString([(one.x1, one.y1), (one.x2, one.y2)]).buffer(one.width / 2, 64)
            elif type(one).__name__ == "Arc":
                # From one end to the other about its middle, with round ends.
                middle = np.array([one.x1 + one.cx, one.y1 + one.cy])
                a, b = np.array([one.x1, one.y1]) - middle, np.array([one.x2, one.y2]) - middle
                start, way = np.arctan2(a[1], a[0]), np.arctan2(b[1], b[0]) - np.arctan2(a[1], a[0])
                way = -((-way) % (2 * np.pi)) if one.clockwise else way % (2 * np.pi)
                way = way or 2 * np.pi
                at = start + way * np.linspace(0, 1, 300)
                r = np.hypot(*a)
                shape = shapely.LineString(middle + r * np.stack([np.cos(at), np.sin(at)], 1)).buffer(one.width / 2, 64)
            else:
                poly = one.to_arc_poly().approximate_arcs(0.0005)
                points = [p for p in poly.outline]
                if len(points) < 3:
                    continue
                shape = shapely.make_valid(shapely.Polygon(points))
            if runs and runs[0][0] != one.polarity_dark:
                flush()
            runs.append((one.polarity_dark, shape))
    flush()
    return out


def gerber(path):
    try:
        # It says things while it is at it.
        with contextlib.redirect_stdout(io.StringIO()):
            shape = shape_of(path)
    except Exception as why:
        return f"gerbonara cannot read it ({type(why).__name__})", True
    if shape.is_empty:
        return "nothing in it", True
    x0, y0, x1, y1 = shape.bounds
    step = max(0.05, max(x1 - x0, y1 - y0) / 1500)
    x0, y0 = x0 - 0.6 - 0.37 * step, y0 - 0.6 - 0.37 * step
    nx, ny = int((x1 - x0 + 0.6) / step) + 2, int((y1 - y0 + 0.6) / step) + 2
    ours = subprocess.run([SEEN, path, *map(str, (x0, y0, step, nx, ny))], capture_output=True)
    if ours.returncode:
        return f"ours does not read it: {ours.stderr.decode().strip()}", False
    ours = np.frombuffer(ours.stdout, "<i2").reshape(ny, nx) / 1000
    xs, ys = np.meshgrid(x0 + step * np.arange(nx), y0 + step * np.arange(ny))
    shapely.prepare(shape)
    inside = shapely.contains_xy(shape, xs, ys)
    # Some thousand places, how far they are.
    some = np.random.default_rng(1).integers(0, nx * ny, 6000)
    points = shapely.points(xs.flat[some], ys.flat[some])
    away = shapely.distance(shape, points)
    edge = shapely.distance(shape.boundary, points)
    near = (away > 0) & (away < 0.45)
    # Arcs and circles are straight pieces for us, up to 0.01 mm off.
    wrong = (inside != (ours < 0))
    if wrong.any():
        off = shapely.distance(shape.boundary, shapely.points(xs[wrong], ys[wrong]))
        wrong = int((off > 0.012).sum())
    else:
        wrong = 0
    much = ours.flat[some][near] - away[near]
    worst = (much.min(), much.max()) if near.any() else (0, 0)
    good = wrong == 0 and worst[1] < 0.012
    return f"{inside.mean():6.1%} dark, {wrong} of {nx * ny} places differ, distances {worst[0]:+.3f}..{worst[1]:+.3f} mm", good


def drill(path):
    try:
        theirs = ExcellonFile.open(path)
    except Exception as why:
        return f"gerbonara cannot read it ({type(why).__name__}: {why})", True
    want = []
    for one in theirs.objects:
        wide = one.aperture.equivalent_width(MM)
        one = one.converted(MM)
        if hasattr(one, "x1"):
            want.append((one.x1, one.y1, one.x2, one.y2, wide))
        else:
            want.append((one.x, one.y, one.x, one.y, wide))
    ours = subprocess.run([SEEN, path], capture_output=True, text=True)
    if ours.returncode:
        return f"ours does not read it: {ours.stderr.strip().splitlines()[-2:]}", False
    have = [tuple(map(float, line.split())) for line in ours.stdout.splitlines()]
    key = lambda all: sorted(tuple(round(v, 3) + 0 for v in one) for one in all)
    want, have = np.array(key(want)), np.array(key(have))
    same = want.shape == have.shape and np.abs(want - have).max(initial=0) < 0.003
    return f"{len(have)} holes, gerbonara {len(want)}", same


def main():
    files = []
    for name in map(Path, sys.argv[1:]):
        files += sorted(p for p in name.rglob("*") if p.is_file()) if name.is_dir() else [name]
    bad = 0
    for path in files:
        start = path.read_text(errors="replace")[:20000]
        if "%FS" in start or "%ADD" in start:
            said, good = gerber(path)
        elif start.lstrip().startswith("M48") or "\nM48" in start or start.startswith("%\n"):
            said, good = drill(path)
        else:
            continue
        bad += not good
        print("  " if good else "!!", path.name, said, flush=True)
    sys.exit(f"{bad} are not the same" if bad else 0)


main()
