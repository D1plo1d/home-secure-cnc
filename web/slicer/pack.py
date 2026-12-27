#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Puts Cura together as one file for printers: `releases/1.0/cura.slicer`.

    web/slicer/pack.py release [<cura-wasm's web/dist>]   after any change to it
    web/slicer/pack.py check                              whether it is of what is here

What is in such a file, and what a slicer is to the app, is in `docs/slicer.md`. This is
Cura's own part of it, which only Cura reads:

    pack  = length[4] ‖ the page, by gzip ‖ rest
    rest  = length[4] ‖ {"name": [length of each block..]..} ‖ blocks
    block = 9 × (5 × pb + lp) + lc[1] ‖ length[4, the lowest byte first] ‖ LZMA

What this was chosen by, 2026-12-24, in Chrome, from the first byte to an engine that is
compiled (2.4 MB), with as many kB a second as a chip may manage:

                                   650 kB/s   1000 kB/s   and a CPU a quarter as fast
    gzip, 825 kB                    1.27 s     0.83 s      1.28 s     0.83 s
    LZMA, 626 kB                    1.14 s     0.79 s      1.60 s     1.27 s
    LZMA in four, 657 kB            1.05 s     0.71 s      1.18 s     0.84 s

In four, as each is unpacked while the next one comes. Brotli is as small, and built into
Safari and Firefox, but not into Chrome.

Without a build of cura-wasm the engine is taken from the file that there is. Needs zopfli.
"""

import gzip, hashlib, json, lzma, os, re, struct, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
# The oldest version of the interface that this can do with: `docs/slicer.md`. When it needs a
# newer one the file goes to another directory, and the last one that needed less stays.
INTERFACE = "1.0.0"
FILE = HERE / "releases" / INTERFACE.rpartition(".")[0] / "cura.slicer"
SIGNATURE = 2420
# Cura's own modules, in the order they need each other.
MODULES = ["dom", "view", "scene", "tools", "settings", "core"]


def slim(text):
    """Without lines that are only a comment, and indentation: as `web/slim.rs`."""
    out, inside = [], False
    for line in map(str.strip, text.splitlines()):
        starts = not inside and line.startswith("/*")
        whole = "*/" not in line or line.endswith("*/")
        comment = inside or (starts and whole) or line.startswith("//")
        inside = (inside or starts) and "*/" not in line
        if line and not (comment and "SPDX" not in line and "Copyright" not in line):
            out.append(line)
    return "\n".join(out) + "\n"


def page():
    """The screen: it looks as the app does, and has all that it needs in it."""
    read = lambda name: (HERE / name).read_text()
    script = '"use strict";\n'
    for module in MODULES:
        for line in read(f"cura/{module}.js").splitlines():
            if not (line.startswith("import ") and line.endswith(";")):
                script += line.removeprefix("export ") + "\n"
    screen = json.dumps(slim(read("prepare.html")), ensure_ascii=False)
    script += f"const PAGE = {screen};\n" + read("unpack.js") + read("engine.js") + read("prepare.js") + read("frame.js")
    script = slim(script).replace("</script", "<\\/script")
    style = re.search(r"<style>(.*?)</style>", (ROOT / "web/shop-app/index.html").read_text(), re.S)[1]
    return (
        '<!doctype html>\n<html lang="en">\n<meta charset="utf-8">\n<title>Cura</title>\n'
        f'<style>\n{slim(style)}</style>\n<div class="toast" id="toast" role="status"></div>\n<script>\n{script}</script>\n'
    ).encode()


def printers():
    """Every printer that Cura knows. Most of what is said of one is said of others too,
    so each saying is kept once: `t` has pairs of a name and a value, and an object is the
    numbers of its pairs, `{"d": [..]}`."""
    pairs, known = [], {}
    compact = lambda v: json.dumps(v, separators=(",", ":"), ensure_ascii=False)

    def shorten(value):
        if isinstance(value, list):
            return [shorten(v) for v in value]
        if not isinstance(value, dict):
            return value
        numbers = []
        for name, v in value.items():
            key = compact([name, v])
            if key not in known:
                v = shorten(v)
                pairs.append([name, v])
                known[key] = len(pairs) - 1
            numbers.append(known[key])
        return {"d": numbers}

    every = json.loads(gzip.decompress((HERE / "cura/printers.json.gz").read_bytes()))
    short = {name: shorten(printer) for name, printer in every.items()}
    return compact({"t": pairs, "p": short}).encode()


def blocks(data, lc, count):
    size = -(-len(data) // count)
    for at in range(0, len(data), size):
        part = data[at : at + size]
        best = {"id": lzma.FILTER_LZMA1, "dict_size": 1 << 22, "lc": lc, "lp": 0, "pb": 0, "nice_len": 273, "mf": lzma.MF_BT4, "depth": 1000}
        yield bytes([lc]) + struct.pack("<I", len(part)) + lzma.compress(part, format=lzma.FORMAT_RAW, filters=[best])


def unblock(block):
    lc = block[0]
    size, = struct.unpack("<I", block[1:5])
    how = {"id": lzma.FILTER_LZMA1, "dict_size": 1 << 22, "lc": lc, "lp": 0, "pb": 0}
    return lzma.LZMADecompressor(lzma.FORMAT_RAW, filters=[how]).decompress(block[5:], size)


def fields(message):
    """The numbers and texts of a protocol buffer, by their field: `Release` in
    `proto/shop.proto`."""
    at, out = 0, {}

    def varint():
        nonlocal at
        n = shift = 0
        while True:
            n, shift, at = n | (message[at] & 127) << shift, shift + 7, at + 1
            if message[at - 1] < 128:
                return n

    while at < len(message):
        key = varint()
        value = varint()
        if key & 7 == 2:
            value, at = message[at : at + value], at + value
        else:
            assert key & 7 == 0
        out[key >> 3] = value
    return out


def read(file):
    """The serial, the version, the page and the blocks of a release."""
    size, = struct.unpack(">H", file[:2])
    record, pack = file[2 : 2 + size], file[2 + size :]
    release = fields(record[:-SIGNATURE])
    assert release[5] == hashlib.sha256(pack).digest()
    size, = struct.unpack(">I", pack[:4])
    screen, rest = gzip.decompress(pack[4 : 4 + size]), pack[4 + size :]
    size, = struct.unpack(">I", rest[:4])
    at, parts = 4 + size, {}
    for name, sizes in json.loads(rest[4:at]).items():
        parts[name] = []
        for size in sizes:
            parts[name].append(rest[at : at + size])
            at += size
    return release[4], release[8].decode(), screen, parts


def main():
    what, *dist = sys.argv[1:] or [""]
    _, _, screen, parts = read(FILE.read_bytes()) if FILE.exists() else (0, "", b"", {})
    known = printers()
    if what == "check":
        same = screen == page() and b"".join(map(unblock, parts["printers.json"])) == known
        if not same:
            sys.exit(f"{FILE.relative_to(ROOT)} is not of what is here: web/slicer/pack.py release")
        return
    if what != "release":
        sys.exit(__doc__)
    import zopfli.gzip

    if dist:
        dist = Path(dist[0])
        for name, path, lc, count in [
            ("worker.js", "cura_single.worker.js", 0, 1),
            ("base.json", "data/base.json", 3, 1),
            ("materials.json", "data/materials.json", 3, 1),
            ("cura.wasm", "cura_single_bg.wasm", 4, 4),
        ]:
            parts[name] = list(blocks((dist / path).read_bytes(), lc, count))
    parts["printers.json"] = list(blocks(known, 4, 1))
    head = json.dumps({name: [len(b) for b in part] for name, part in parts.items()}, separators=(",", ":")).encode()
    front = zopfli.gzip.compress(page(), numiterations=15)
    pack = struct.pack(">I", len(front)) + front + struct.pack(">I", len(head)) + head
    pack += b"".join(block for part in parts.values() for block in part)
    # Cura's version, and which of our releases of it: CURA in SOURCE.md says the first.
    cura = re.search(r"UltiMaker Cura ([\d.]+)", (HERE / "cura/SOURCE.md").read_text())[1].rstrip(".")
    FILE.parent.mkdir(parents=True, exist_ok=True)
    # One more than the last that was committed, for whichever interface, however often it is
    # made anew before that.
    git = lambda *what: subprocess.run(["git", *what], cwd=HERE, capture_output=True, check=True).stdout
    committed = git("ls-tree", "-r", "--name-only", "HEAD", "releases").decode().split()
    serial = 1 + max((read(git("show", f"HEAD:./{name}"))[0] for name in committed), default=0)
    with tempfile.TemporaryDirectory() as at:
        whole = Path(at) / "pack"
        whole.write_bytes(pack)
        tool = ["cargo", "run", "--quiet", "--release", "--manifest-path", ROOT / "crates/hs-shop-device/Cargo.toml", "--example", "release", "--"]
        subprocess.run([*tool, INTERFACE, str(serial), "Cura", f"{cura}, release {serial}", whole, FILE], check=True, env=os.environ)
    print(f"{FILE.relative_to(ROOT)}: release {serial}, {FILE.stat().st_size} bytes, the page {len(front)}")


main()
