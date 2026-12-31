#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Brings the languages here in step with what Cura's settings say, in `cura.slicer` or in a build that is to go into it.

    web/slicer/words/take.py <Cura's resources/i18n, at that version> [<cura-wasm's web/dist>]

Takes what Cura has. What it lacks stays as it was if the English is the same, and else is listed: put it into the
file by hand, with nothing after it, and run this again. `README.md` says what is in a line."""

import ast, json, re, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import pack

# Cura has no Ukrainian.
CURAS = {"cs": "cs_CZ", "de": "de_DE", "es": "es_ES", "fr": "fr_FR", "it": "it_IT", "ja": "ja_JP", "pl": "pl_PL", "uk": "uk_UA"}
KEPT = lambda text: text.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", " ")


def po(path):
    """`{whose: (English, translation)}` of a gettext file, without what is empty or in doubt."""
    out, one, last, doubt = {}, {}, None, False
    for line in [*path.read_text(encoding="utf-8").splitlines(), ""]:
        if found := re.match(r'(msgctxt|msgid|msgstr)\s+(".*")$', line):
            last = found[1]
            one[last] = ast.literal_eval(found[2])
        elif line.startswith('"') and last:
            one[last] += ast.literal_eval(line)
        elif line.startswith("#,"):
            doubt = "fuzzy" in line
        elif not line.strip():
            if one.get("msgctxt") and one.get("msgstr") and not doubt:
                out[one["msgctxt"]] = (one["msgid"], one["msgstr"])
            one, last, doubt = {}, None, False
    return out


def main(there, dist=None):
    if dist:
        base = (dist / "data/base.json").read_bytes()
    else:
        base = b"".join(map(pack.unblock, pack.read(pack.FILES["cura"].read_bytes())[3]["base.json"]))
    english = pack.said(json.loads(base))
    lacks = 0
    for code, name in CURAS.items():
        file, curas = HERE / f"{code}.tsv", {}
        for what in ("fdmextruder", "fdmprinter"):
            if (path := there / name / f"{what}.def.json.po").exists():
                curas |= po(path)
        # The same sentence may be there for another setting only.
        by_text = {}
        for text, is_ in curas.values():
            by_text.setdefault(text, is_)
        old = [line.split("\t") for line in file.read_text().splitlines()]
        ours = {(row[0], row[1]): row[2] for row in old if len(row) == 3}
        lines = []
        for whose, text in english:
            here = curas.get(whose)
            is_ = here[1] if here and here[0] == text else None
            if not is_ and (mine := ours.get((whose, KEPT(text)))):
                lines.append(f"{whose}\t{KEPT(text)}\t{mine}")
            elif is_ or (is_ := by_text.get(text)):
                lines.append(f"{whose}\t{KEPT(text)}\t{KEPT(is_.strip())}\tCura")
            else:
                lacks += 1
                lines.append(f"{whose}\t{KEPT(text)}\t")
                print(f"{code}: {whose}: {text}")
        file.write_text("\n".join(lines) + "\n")
    sys.exit(f"{lacks} are missing" if lacks else 0)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    main(*map(Path, sys.argv[1:]))
