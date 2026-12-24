#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Brings `filaments.json.gz` up to date: which filament a barcode is on.

    web/filament/update.py <openprinttag-database> <open-filament-database>

with checkouts of https://github.com/OpenPrintTag/openprinttag-database and
https://github.com/OpenFilamentCollective/open-filament-database, both under the
MIT licence (LICENSES.md). Needs PyYAML and zopfli.

The table is in columns, sorted by barcode, as that is smallest: each barcode as
its distance from the one before, in base 36. `grams` is what is on a full roll, `empty`
what the roll weighs without it, and `dense` its density in g/cm³, each as a list of
values and the number of one for each barcode; 0 where neither says. `usual` has the
density that most of a kind have, for those of which nobody has said.
"""
import collections, json, os, pathlib, re, subprocess, sys
import yaml, zopfli.gzip

Loader = getattr(yaml, "CSafeLoader", yaml.SafeLoader)
load = lambda p: yaml.load(p.read_text(), Loader=Loader)
KINDS = "PETG PCTG PET PLA ABS ASA TPU TPE TPC PEBA PA PC PVA PVB HIPS PP CPE PCL BVOH PEEK PEI PPS PHA".split()

def barcode(text):
    """The number under the bars, if its last digit is right."""
    text = str(text).strip()
    if not text.isdigit() or len(text) not in (8, 12, 13, 14): return None
    digits = [int(c) for c in text.zfill(14)]
    return int(text) if sum(d * (3 if i % 2 == 0 else 1) for i, d in enumerate(digits)) % 10 == 0 else None

def kind(name):
    name = (name or "").upper().replace("NYLON", "PA")
    return next((k for k in KINDS if name.startswith(k)), None)

def nice(slug):
    return " ".join(w if any(c.isdigit() for c in w) else w.capitalize() for w in re.split(r"[_\-\s]+", slug) if w)

first, second = map(pathlib.Path, sys.argv[1:3])
rows = {}
# The second one first, so that the first one's names count where both know it.
for root, _, files in os.walk(second / "data"):
    if "sizes.json" not in files: continue
    root = pathlib.Path(root)
    brand, plastic, line, _ = root.relative_to(second / "data").parts
    colour = json.loads((root / "variant.json").read_text())
    shade = colour.get("color_hex") or ""
    shade = shade[0] if isinstance(shade, list) else shade
    brand = json.loads((root.parents[2] / "brand.json").read_text()).get("name", nice(brand)) if (root.parents[2] / "brand.json").exists() else nice(brand)
    about = json.loads((root.parent / "filament.json").read_text())
    line = about.get("name", nice(line))
    for size in json.loads((root / "sizes.json").read_text()):
        if (code := barcode(size.get("gtin"))) and (k := kind(plastic)):
            rows[code] = (k, shade, brand, f"{line} {colour.get('name', '')}".strip(), size.get("diameter"),
                          size.get("filament_weight") or 0, size.get("empty_spool_weight") or 0, about.get("density") or 0)
brands = {b["slug"]: b["name"] for b in map(load, (first / "data/brands").glob("*.yaml"))}
materials = {m["slug"]: m for m in map(load, (first / "data/materials").glob("**/*.yaml"))}
for package in map(load, (first / "data/material-packages").glob("**/*.yaml")):
    code, m = barcode(package.get("gtin")), materials.get((package.get("material") or {}).get("slug"))
    if code and m and (k := kind(m.get("type") or m.get("abbreviation"))):
        slug = (m.get("brand") or {}).get("slug", "")
        # What one does not say the other may.
        grams, empty, dense = rows.get(code, (0,) * 8)[5:]
        rows[code] = (k, (m.get("primary_color") or {}).get("color_rgba") or "", brands.get(slug, nice(slug)), m["name"], package.get("filament_diameter"),
                      package.get("nominal_netto_full_weight") or grams, empty, (m.get("properties") or {}).get("density") or dense)

codes = sorted(rows)
def base36(n):
    out = ""
    while True:
        n, d = divmod(n, 36)
        out = "0123456789abcdefghijklmnopqrstuvwxyz"[d] + out
        if not n: return out
def column(i, most_first=True):
    count = collections.Counter(rows[c][i] for c in codes)
    names = [n for n, _ in count.most_common()]
    return names, [names.index(rows[c][i]) for c in codes]
kinds, kind_of = column(0)
makers, maker_of = column(2)
hexes = [(rows[c][1].lstrip("#").lower() + "------")[:6] for c in codes]
names = [re.sub(rf"^{re.escape(rows[c][2])}\s+", "", rows[c][3], flags=re.I).replace("\n", " ").strip()[:60] for c in codes]
def values(i, sound):
    all, which = column(i)
    return {"all": [v if sound(v) else 0 for v in all], "of": " ".join(map(base36, which))}
usual = {}
for k in kinds:
    dense = collections.Counter(r[7] for r in rows.values() if r[0] == k and r[7])
    if dense: usual[k] = dense.most_common(1)[0][0]
commit = lambda p: subprocess.run(["git", "-C", p, "rev-parse", "--short=12", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
table = {
    "from": f"OpenPrintTag {commit(first)}, Open Filament Database {commit(second)}",
    "codes": " ".join(base36(b - a) for a, b in zip([0] + codes, codes)),
    "kinds": kinds, "kind": "".join(chr(65 + k) for k in kind_of),
    "colour": "".join(hexes),
    "brands": makers, "brand": " ".join(map(base36, maker_of)),
    "names": "\n".join(names),
    "grams": values(5, lambda v: 10 <= v <= 50000), "empty": values(6, lambda v: 10 <= v <= 5000),
    "dense": values(7, lambda v: 0.5 <= v <= 4), "usual": usual,
    "thick": "".join("1" if (rows[c][4] or 1.75) > 2 else "0" for c in codes),
}
data = json.dumps(table, separators=(",", ":"), ensure_ascii=False).encode()
out = zopfli.gzip.compress(data, numiterations=15)
(pathlib.Path(__file__).parent / "filaments.json.gz").write_bytes(out)
print(len(codes), "barcodes,", len(makers), "brands,", len(out), "bytes")
