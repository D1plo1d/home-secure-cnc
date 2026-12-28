#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes `relay.json`: the printers with a firmware of their own that `docs/relay.md` is about,
as their makers' slicers have them. Only what a file has to be matched by: what the slicer
calls the model, how large it is, and which nozzles there are for it.

    web/printers/relay.py <a clone of https://github.com/OrcaSlicer/OrcaSlicer>

Those with more than one nozzle of Bambu Lab's are left out: which of them prints, their
printers have to be told in a way that nobody has written down yet.
"""
import json
import pathlib
import subprocess
import sys

clone = pathlib.Path(sys.argv[1])
commit = subprocess.run(["git", "-C", clone, "rev-parse", "HEAD"], capture_output=True, text=True, check=True)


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
        if speaks == "bambu" and heads > 1:
            print("left out:", name, file=sys.stderr)
            continue
        yield {"model": name, "speaks": speaks, "size": [round(v, 2) for v in size], "nozzles": sorted(nozzles), "heads": heads}


found = [*printers("BBL", lambda name: True, "bambu"), *printers("Snapmaker", lambda name: name == "Snapmaker U1", "moonraker")]
out = pathlib.Path(__file__).with_name("relay.json")
rows = ",\n".join("    " + json.dumps(p) for p in found)
out.write_text(f'{{\n  "from": "OrcaSlicer {commit.stdout.strip()}",\n  "printers": [\n{rows}\n  ]\n}}\n')
