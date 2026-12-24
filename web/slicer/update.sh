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
rm -f cura.wasm.gz base.json.gz materials.json.gz worker.js
python3 - "$from/web/dist" <<'P'
import json, lzma, pathlib, struct, sys
import zopfli.gzip
dist = pathlib.Path(sys.argv[1])
printers = {p.stem: json.loads(p.read_text()) for p in sorted((dist / "data/printers").glob("*.json"))}
printers = json.dumps(printers, separators=(",", ":"), ensure_ascii=False).encode()
pathlib.Path("printers.json.gz").write_bytes(zopfli.gzip.compress(printers, numiterations=15))

# All that the slicer starts from, in one file: slicer.pack, `docs/shop.md`.
#
#   length[4] ‖ {"name": [length of each block..]..} ‖ blocks
#   block = 9 × (5 × pb + lp) + lc[1] ‖ length[4, the lowest byte first] ‖ LZMA
#
# What this was chosen by, 2026-12-24, in Chrome, from the first byte to an engine that
# is compiled (2.4 MB), with as many kB a second as a chip may manage:
#
#                                  650 kB/s   1000 kB/s   and a CPU a quarter as fast
#   gzip, 825 kB                    1.27 s     0.83 s      1.28 s     0.83 s
#   LZMA, 626 kB                    1.14 s     0.79 s      1.60 s     1.27 s
#   LZMA in four, 657 kB            1.05 s     0.71 s      1.18 s     0.84 s
#
# In four, as each is unpacked while the next one comes. Brotli is as small, and built
# into Safari and Firefox, but not into Chrome.
def pack(data, lc, blocks):
    size = -(-len(data) // blocks)
    for at in range(0, len(data), size):
        part = data[at:at + size]
        best = {"id": lzma.FILTER_LZMA1, "dict_size": 1 << 22, "lc": lc, "lp": 0, "pb": 0, "nice_len": 273, "mf": lzma.MF_BT4, "depth": 1000}
        yield bytes([lc]) + struct.pack("<I", len(part)) + lzma.compress(part, format=lzma.FORMAT_RAW, filters=[best])
parts = {}
for name, path, lc, blocks in [
    ("worker.js", "cura_single.worker.js", 0, 1),
    ("base.json", "data/base.json", 3, 1),
    ("materials.json", "data/materials.json", 3, 1),
    ("cura.wasm", "cura_single_bg.wasm", 4, 4),
]:
    parts[name] = list(pack((dist / path).read_bytes(), lc, blocks))
head = json.dumps({name: [len(b) for b in blocks] for name, blocks in parts.items()}, separators=(",", ":")).encode()
pathlib.Path("slicer.pack").write_bytes(struct.pack(">I", len(head)) + head + b"".join(b for blocks in parts.values() for b in blocks))
P
# What devices call it.
cargo run --quiet --release --manifest-path ../../../crates/hs-shop-device/Cargo.toml --example name -- slicer.pack > slicer.ref
cat > SOURCE.md <<S
# The slicer

Built from <https://github.com/D1plo1d/cura-wasm> at commit
\`$(git -C "$from" rev-parse HEAD)\` with \`web/slicer/update.sh\`. Do not edit
these files here: change them there.

It is a port of UltiMaker Cura 5.14.0 and keeps Cura's licences, which are in
[LICENSE.md](LICENSE.md): the engine (in \`slicer.pack\`) is under the
AGPL 3, the rest under the LGPL 3. Whoever is given an app with it in, over a
network too, has to be able to get the source of all of it.
S
ls -l
