#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what is made of an uneven bed with Klipper's own `bed_mesh.py`: where it is felt, what is in between
those places, and by how much the nozzle goes up or down anywhere.

    meshes.py [first] [count]    `[bed_mesh]` sections made up from these seeds

It takes `cargo build --release -p hs-macro --examples` and `tools/klipper/setup.sh`. See README.md.
"""

import math
import os
import random
import subprocess
import sys
import types

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
MESH = os.environ.get("MESH", os.path.join(ROOT, "target", "release", "examples", "mesh"))
sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
from extras import bed_mesh  # noqa: E402

# How far a place and a height may be off, in millimetres: ours are in single precision.
CLOSE = (0.0002, 2e-6)


class Refused(Exception):
    pass


class Config:
    """As much of Klipper's own as `bed_mesh.py` asks for."""

    error = Refused

    def __init__(self, settings):
        self.settings = settings

    def get(self, key, usual=None, **_):
        return self.settings.get(key, usual)

    def number(self, kind, key, usual=None, minval=None, maxval=None, above=None, below=None, **_):
        value = self.settings.get(key)
        if value is None:
            return usual
        value = kind(value)
        if minval is not None and value < minval or maxval is not None and value > maxval or above is not None and value <= above:
            raise Refused(key)
        return value

    def getfloat(self, key, usual=None, **more):
        return self.number(float, key, usual, **more)

    def getint(self, key, usual=None, **more):
        return self.number(int, key, usual, **more)

    def getlist(self, kind, key, usual=None, count=None):
        value = self.settings.get(key)
        if value is None:
            return usual
        value = tuple(kind(one) for one in value.split(","))
        if count is not None and len(value) != count:
            raise Refused(key)
        return value

    def getfloatlist(self, key, usual=None, count=None):
        return self.getlist(float, key, usual, count)

    def getintlist(self, key, usual=None, count=None):
        return self.getlist(int, key, usual, count)


class Helper:
    """What goes round and feels."""

    def __init__(self, *_):
        pass

    def use_xy_offsets(self, _):
        pass

    def update_probe_points(self, points, _):
        self.points = points


class Nobody:
    def __getattr__(self, _):
        return lambda *_, **__: None


def theirs(settings, height, looks):
    """Where it feels, the mesh, and what is added at `looks`."""
    config = Config(settings)
    bed = types.SimpleNamespace(set_mesh=lambda mesh: setattr(bed, "mesh", mesh), save_profile=lambda _: None)
    calibrate = bed_mesh.BedMeshCalibrate.__new__(bed_mesh.BedMeshCalibrate)
    config.get_printer = lambda: types.SimpleNamespace(
        lookup_object=lambda *_: Nobody(), command_error=Refused, load_object=lambda *_: Nobody()
    )
    bed_mesh.probe.ProbePointsHelper = Helper
    calibrate.__init__(config, bed)
    points = calibrate.probe_mgr.get_std_path()
    felt = [height(x, y) for x, y in points]
    whole = types.SimpleNamespace(
        fade_start=config.getfloat("fade_start", 1.0), fade_end=config.getfloat("fade_end", 0.0)
    )
    mesh = bed_mesh.BedMesh.__new__(bed_mesh.BedMesh)
    mesh.fade_start, mesh.fade_end = whole.fade_start, whole.fade_end
    mesh.fade_dist = mesh.fade_end - mesh.fade_start
    if mesh.fade_dist <= 0:
        mesh.fade_start = mesh.fade_end = mesh.FADE_DISABLE
    mesh.base_fade_target = config.getfloat("fade_target", None)
    mesh.fade_target = mesh.tool_offset = 0.0
    mesh.gcode = types.SimpleNamespace(error=Refused)
    mesh.printer = types.SimpleNamespace(lookup_object=lambda *_: Nobody())
    mesh.splitter = bed_mesh.MoveSplitter(config, None)
    mesh.update_status = lambda: None
    bed.set_mesh = mesh.set_mesh
    calibrate.bedmesh = bed
    calibrate.gcode = types.SimpleNamespace(error=Refused, respond_info=lambda _: None)
    results = [types.SimpleNamespace(bed_x=x, bed_y=y, bed_z=z) for (x, y), z in zip(points, felt)]
    try:
        calibrate.probe_finalize(results)
    except Refused as why:
        return points, felt, str(why), None
    adds = []
    for x, y, z in looks:
        factor = mesh.get_z_factor(z)
        if not factor:
            adds.append(mesh.fade_target)
            continue
        mesh.splitter.z_factor = factor
        adds.append(mesh.splitter._calc_z_offset((x, y, z)))
    return points, felt, mesh.z_mesh.mesh_matrix, adds


def made_up(seed):
    dice = random.Random(seed)
    settings = {}
    size = dice.uniform(80, 400)
    if dice.random() < 0.25:
        radius = round(size / 2, dice.choice([0, 1, 2]))
        settings["mesh_radius"] = radius
        if dice.random() < 0.3:
            settings["mesh_origin"] = f"{dice.randint(-5, 5)}, {dice.randint(-5, 5)}"
        count = [dice.choice([3, 5, 5, 7, 9, 11])] * 2
        settings["round_probe_count"] = count[0]
        low, high = (-radius, -radius), (radius, radius)
    else:
        low = [round(dice.uniform(0, 30), dice.choice([0, 0, 1, 2])) for _ in "xy"]
        high = [round(size - dice.uniform(0, 30), dice.choice([0, 0, 1, 2])) for _ in "xy"]
        settings["mesh_min"], settings["mesh_max"] = (", ".join(map(str, at)) for at in (low, high))
        count = [dice.choice([3, 4, 5, 5, 6, 7, 9, 12, 25]) for _ in "xy"]
        settings["probe_count"] = ", ".join(map(str, count))
    if max(count) > 6 or dice.random() < 0.4:
        settings["algorithm"] = "bicubic"
        if dice.random() < 0.5:
            settings["bicubic_tension"] = round(dice.uniform(0, 2), 2)
    if min(count) < 4 and max(count) > 6:
        settings["probe_count"] = ", ".join(str(max(one, 4)) for one in count)
    if dice.random() < 0.6:
        settings["mesh_pps"] = dice.choice(["0", "1", "2, 3", "4", "0, 2", "3, 0"])
    if dice.random() < 0.7:
        settings["fade_start"], settings["fade_end"] = round(dice.uniform(0, 2), 1), dice.choice([5, 10, 2.5])
        if dice.random() < 0.4:
            settings["fade_target"] = dice.choice([0, 0, 0.05])
    if "mesh_origin" in settings:
        pass  # Klipper sees whether it is on the bed as if its middle were at zero.
    elif dice.random() < 0.4:
        settings["zero_reference_position"] = f"{dice.uniform(low[0], high[0]):.1f}, {dice.uniform(low[1], high[1]):.1f}"
    elif dice.random() < 0.2:
        settings["zero_reference_position"] = f"{high[0] + 3:.1f}, {high[1] - 20:.1f}"
    # Nor does it look for those in the right place then.
    if "mesh_origin" not in settings and dice.random() < 0.4:
        # Magnets, one beside the other.
        for i in range(dice.randint(1, 3)):
            x, y = low[0] + (0.1 + 0.3 * i) * (high[0] - low[0]), dice.uniform(low[1] - 10, high[1])
            settings[f"faulty_region_{i + 1}_min"] = f"{x:.1f}, {y:.1f}"
            settings[f"faulty_region_{i + 1}_max"] = f"{x + dice.uniform(1, 25):.1f}, {y + dice.uniform(1, 40):.1f}"
    waves = [(dice.uniform(-0.15, 0.15), dice.uniform(0.2, 3), dice.uniform(0, 6)) for _ in range(4)]

    def height(x, y):
        by = zip(waves, (x, y, x + y, x - y))
        return round(sum(a * math.sin(n * at / size + off) for (a, n, off), at in by), 5)

    looks = [
        (dice.uniform(low[0] - 20, high[0] + 20), dice.uniform(low[1] - 20, high[1] + 20), dice.choice([0.2, 1, 3, 8, 50]))
        for _ in range(40)
    ]
    return settings, height, [tuple(round(at, 3) for at in look) for look in looks]


def on_edge(text, ours, points):
    """Whether some are felt here and not with Klipper, as they are as far from the middle as the bed is large, and it
    has them a hair further."""
    settings = dict(line.split(": ") for line in text.split("|")[1:])
    if "mesh_radius" not in settings or len(ours) == len(points):
        return False
    radius = math.floor(float(settings["mesh_radius"]) * 10) / 10
    middle = tuple(map(float, settings.get("mesh_origin", "0, 0").split(",")))
    more = [at for at in ours if not any(math.dist(at, other) < 0.001 for other in points)]
    return len(more) == len(ours) - len(points) and all(abs(math.dist(at, middle) - radius) < 0.002 for at in more)


def main():
    first, count = (int(one) for one in (sys.argv[1:] + ["1", "300"][len(sys.argv) - 1:])[:2])
    asked, known = [], []
    for seed in range(first, first + count):
        settings, height, looks = made_up(seed)
        try:
            known.append(theirs(settings, height, looks))
        except (Refused, bed_mesh.BedMeshError) as why:
            known.append(([], [], str(why), None))
        text = "[bed_mesh]|" + "|".join(f"{key}: {value}" for key, value in settings.items())
        asked += [text, " ".join(map(str, known[-1][1])), " ".join(str(n) for look in looks for n in look)]
    said = subprocess.run([MESH], input="\n".join(asked) + "\n", capture_output=True, text=True, check=True).stdout
    said = said.split("\n")
    wrong = refused = superset = edge = 0
    for i, (points, felt, matrix, adds) in enumerate(known):
        places, mesh, added = said[3 * i:3 * i + 3]
        why = None
        if isinstance(matrix, str) and "mesh_radius" in asked[3 * i] and ("table length" in matrix or "number of points" in matrix):
            superset += 1  # Of a round bed whose rows it does not get right.
        elif isinstance(matrix, str):
            refused += 1
            if mesh and mesh[0] in "-0123456789" and places != "refused":
                why = f"Klipper refuses it: {matrix.splitlines()[0]}"
        elif places == "refused" or not mesh or mesh[0] not in "-0123456789":
            why = f"it is refused here: {places[:20]} {mesh}"
        else:
            ours = [tuple(map(float, place.split(","))) for place in places.split()]
            if len(points) == len(ours) + 1:
                ours.append(points[-1])  # Where it counts as zero.
            if on_edge(asked[3 * i], ours, points):
                edge += 1
            elif len(ours) != len(points) or any(math.dist(a, b) > CLOSE[0] for a, b in zip(ours, points)):
                why = f"other places: {len(ours)} and {len(points)}"
            else:
                rows = [height for row in matrix for height in row]
                numbers = list(map(float, mesh.split()))
                off = max((abs(a - b) for a, b in zip(numbers, rows)), default=0)
                there = max(abs(a - b) for a, b in zip(map(float, added.split()), adds))
                if len(numbers) != len(rows) or off > CLOSE[1] or there > 5e-6:
                    why = f"{len(numbers)} heights and {len(rows)}, {off:.7f} off, {there:.7f} where it was looked up"
        if why:
            wrong += 1
            print(f"{first + i}: {why}\n   {asked[3 * i]}")
    print(f"{count} beds, {refused} of which both refuse, and {superset} only Klipper. {edge} with places just on a round edge. {wrong} differ")
    sys.exit(wrong > 0)


if __name__ == "__main__":
    main()
