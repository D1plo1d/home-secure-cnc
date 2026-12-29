#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes `relay.json`: the printers with a firmware of their own that `docs/relay.md` is about,
as their makers' slicers have them. Only what a file has to be matched by: what the slicer
calls the model, how large it is, and which nozzles there are for it.

    web/printers/relay.py <a clone of https://github.com/OrcaSlicer/OrcaSlicer> \
        <a clone of https://github.com/prusa3d/PrusaSlicer-settings-prusa-fff>

Of Prusa's those that `crates/hs-relay/src/prusa.rs` was written for: every CORE One, also with
the INDX (four or eight tools) or an MMU3 (five). Prusa's slicer calls the CORE One, the One+ and
the One+ (Gen 2) all the same, and so it is with the L and the L+.

Of Bambu Lab's those with more than one nozzle are left out: which of them prints, they have to
be told in a way that nobody has written down yet. So is the A2L, whose AMS lite counts its
places in a way of its own.

`files` is how one of theirs wants to be told which file to print: the older ones by its place on
the card. That is from https://github.com/greghesp/ha-bambulab, `LEGACY_SDCARD_PRINTERS`, on
2026-12-28.
"""
import json
import pathlib
import re
import subprocess
import sys

clone, prusa = map(pathlib.Path, sys.argv[1:3])


def commit(of):
    return subprocess.run(["git", "-C", of, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()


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


def prusas():
    newest = max((prusa / "PrusaResearch").glob("*.ini"), key=lambda p: [int(n) for n in re.findall(r"\d+", p.stem)] if re.fullmatch(r"[\d.]+", p.stem) else [0])
    models, kinds, into = {}, {}, None
    for line in newest.read_text().splitlines():
        if head := re.fullmatch(r"\[(?:(printer_model|printer):)?(.*)\]", line):
            into = {"printer_model": models, "printer": kinds}.get(head[1], {}).setdefault(head[2], {})
        elif into is not None and "=" in line and not line.startswith("#"):
            key, value = line.split("=", 1)
            into[key.strip()] = value.strip()

    def value(name, key):
        if key in kinds[name]:
            return kinds[name][key]
        # The last of those that it takes over from counts.
        said = [value(of.strip(), key) for of in kinds[name].get("inherits", "").split(";") if of.strip() in kinds]
        return next((one for one in reversed(said) if one is not None), None)

    for model, about in sorted(models.items()):
        if not model.startswith("COREONE"):
            continue
        of = [k for k in kinds if not k.startswith("*") and value(k, "printer_model") == model]
        corners = [[tuple(map(float, c.split("x"))) for c in value(k, "bed_shape").split(",")] for k in of]
        size = [min(max(c[axis] for c in one) for one in corners) for axis in (0, 1)] + [min(float(value(k, "max_print_height")) for k in of)]
        heads = {len(value(k, "nozzle_diameter").split(",")) for k in of}
        assert len(heads) == 1
        name = about["name"].replace("&&", "&").removeprefix("Prusa ").replace("L / L+", "L & L+")
        # `One & One+ & One+ (Gen 2)` as somebody would say it.
        name = " and ".join([*[", ".join(name.split(" & ")[:-1])], name.split(" & ")[-1]]).removeprefix(" and ")
        yield {"model": model, "name": name, "speaks": "prusa", "size": size, "nozzles": sorted({float(value(k, "nozzle_diameter").split(",")[0]) for k in of}), "heads": heads.pop()}


found = [*printers("BBL", lambda name: True, "bambu"), *printers("Snapmaker", lambda name: name == "Snapmaker U1", "moonraker"), *prusas()]
out = pathlib.Path(__file__).with_name("relay.json")
rows = ",\n".join("    " + json.dumps(p) for p in found)
out.write_text(f'{{\n  "from": "OrcaSlicer {commit(clone)}, PrusaSlicer-settings-prusa-fff {commit(prusa)}",\n  "printers": [\n{rows}\n  ]\n}}\n')
