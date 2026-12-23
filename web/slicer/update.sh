#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Brings the slicer in `web/slicer/cura` up to date.
#
#   web/slicer/update.sh <a checkout of D1plo1d/cura-wasm that has been built>
#
# It is kept here built, so that a printer's firmware and the simulator need only
# Rust. Building it takes more: see that repository's README. (It cannot be a
# submodule: it uses Git's SHA-1 object format and this repository SHA-256.)
# Needs Python with zopfli.
set -eu
from="$(cd "$1" && pwd)"
cd "$(dirname "$0")/cura"
test -z "$(git -C "$from" status --porcelain --untracked-files=no)" || { echo "$from has changes that are not committed" >&2; exit 1; }
for name in dom view scene tools settings core; do cp "$from/web/src/$name.js" .; done
cp "$from/LICENSE.md" "$from/LICENSE-AGPL-3.0" "$from/LICENSE-LGPL-3.0" .
cp "$from/web/dist/cura_single.worker.js" worker.js
python3 - "$from/web/dist" <<'P'
import json, pathlib, sys
import zopfli.gzip
dist = pathlib.Path(sys.argv[1])
def put(name, data):
    pathlib.Path(name + ".gz").write_bytes(zopfli.gzip.compress(data, numiterations=15))
put("cura.wasm", (dist / "cura_single_bg.wasm").read_bytes())
put("base.json", (dist / "data/base.json").read_bytes())
put("materials.json", (dist / "data/materials.json").read_bytes())
printers = {p.stem: json.loads(p.read_text()) for p in sorted((dist / "data/printers").glob("*.json"))}
put("printers.json", json.dumps(printers, separators=(",", ":"), ensure_ascii=False).encode())
P
cat > SOURCE.md <<S
# The slicer

Built from <https://github.com/D1plo1d/cura-wasm> at commit
\`$(git -C "$from" rev-parse HEAD)\` with \`web/slicer/update.sh\`. Do not edit
these files here: change them there.

It is a port of UltiMaker Cura 5.14.0 and keeps Cura's licences, which are in
[LICENSE.md](LICENSE.md): the engine (\`cura.wasm.gz\`, \`worker.js\`) is under the
AGPL 3, the rest under the LGPL 3. Whoever is given an app with it in, over a
network too, has to be able to get the source of all of it.
S
ls -l
