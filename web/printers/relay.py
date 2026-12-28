#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes `relay.json`: the printers with a firmware of their own that `docs/relay.md` is about,
as their makers' slicers have them. Only what a file has to be matched by: what the slicer
calls the model, how large it is, and which nozzles there are for it.

    web/printers/relay.py <a clone of https://github.com/OrcaSlicer/OrcaSlicer>

Of Bambu Lab's those with more than one nozzle are left out: which of them prints, they have to
be told in a way that nobody has written down yet. So is the A2L, whose AMS lite counts its
places in a way of its own.

`files` is how one of theirs wants to be told which file to print: the older ones by its place on
the card. That is from https://github.com/greghesp/ha-bambulab, `LEGACY_SDCARD_PRINTERS`, on
2026-12-28.
"""
import json
import pathlib
import subprocess
import sys

clone = pathlib.Path(sys.argv[1])
commit = subprocess.run(["git", "-C", clone, "rev-parse", "HEAD"], capture_output=True, text=True, check=True)


ON_CARD = {"Bambu Lab " + name for name in ("X1", "X1 Carbon", "X1E", "P1P", "P1S", "A1", "A1 mini")}


def printers(maker, wanted, speaks):
    folder = clone / "resources/profiles" / maker / "machine"
    files = {}
    for path in folder.glob("*.json"):
        profile = json.loads(path.read_text())
        files[profile["name"]] = profile

    def value(profile, key):
        while key not in profile and profile.get("inherits"):
            profile = files[profile["inherits"]]
        return profile.get(key)

    for name, model in sorted(files.items()):
        if model.get("type") != "machine_model" or not wanted(name):
            continue
        kinds = [p for p in files.values() if value(p, "printer_model") == name and p.get("instantiation") == "true"]
        sizes, nozzles, heads = set(), set(), set()
        for kind in kinds:
            corners = [tuple(float(v) for v in corner.split("x")) for corner in value(kind, "printable_area")]
            wide, deep = (max(axis) - min(axis) for axis in zip(*corners))
            sizes.add((wide, deep, float(value(kind, "printable_height"))))
            each = value(kind, "nozzle_diameter")
            heads.add(len(each))
            nozzles.add(float(each[0]))
        # Another nozzle may make it a little smaller.
        size = [min(axis) for axis in zip(*sizes)]
        heads = max(heads)
        if speaks == "bambu" and (heads > 1 or name.endswith("A2L")):
            print("left out:", name, file=sys.stderr)
            continue
        told = {"files": "card" if name in ON_CARD else "ftp"} if speaks == "bambu" else {}
        yield {"model": name, "speaks": speaks, "size": [round(v, 2) for v in size], "nozzles": sorted(nozzles), "heads": heads, **told}


found = [*printers("BBL", lambda name: True, "bambu"), *printers("Snapmaker", lambda name: name == "Snapmaker U1", "moonraker")]
out = pathlib.Path(__file__).with_name("relay.json")
rows = ",\n".join("    " + json.dumps(p) for p in found)
out.write_text(f'{{\n  "from": "OrcaSlicer {commit.stdout.strip()}",\n  "printers": [\n{rows}\n  ]\n}}\n')
