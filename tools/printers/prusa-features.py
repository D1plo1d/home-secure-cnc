#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Whether docs/prusa.md has a line about everything that Prusa's firmware does on the printers
that it is about.

    tools/printers/prusa-features.py <a clone of https://github.com/prusa3d/Prusa-Firmware-Buddy>
"""
import pathlib
import re
import sys

options = (pathlib.Path(sys.argv[1]) / "ProjectOptions.cmake").read_text()
OURS = {"COREONE", "COREONE_INDX", "COREONEL", "COREONEL_INDX"}
there = {}
for call in re.finditer(r'set(?:_feature_for_printers(?:_master_board)?)?\(\s*((?:HAS|PRINTERS_WITH)_\w+)([^)]*)\)', options):
    printers = set(re.findall(r'"([^"]+)"', call[2])) & OURS
    if printers:
        there.setdefault(re.sub(r"^(HAS|PRINTERS_WITH)_", "", call[1]), set()).update(printers)
assert len(there) > 60, "the file has changed"
page = (pathlib.Path(__file__).parents[2] / "docs/prusa.md").read_text()
rows = [line.split("|")[1:3] for line in page.splitlines() if line.startswith("| `")]
known = {name: state.strip() for cell, state in rows for name in re.findall(r"`(\w+)`", cell)}
missing, gone = sorted(set(there) - set(known)), sorted(set(known) - set(there))
print("\n".join([f"no line about {name}: {', '.join(sorted(there[name]))}" for name in missing] + [f"not in Prusa's any more: {name}" for name in gone]))
if missing or gone:
    sys.exit(1)
count = {state: sum(1 for one in known.values() if one == state) for state in dict.fromkeys(known.values())}
print(f"{len(known)} of them:", ", ".join(f"{n} {state}" for state, n in count.items()))
