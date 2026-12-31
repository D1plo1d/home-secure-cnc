#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Puts slicers together, each as one file for printers: `releases/1.0/cura.slicer` for prints,
`releases/1.2/mill.slicer` for mills (`web/mill`), `releases/1.2/laser.slicer` for laser cutters
(`web/cutter`), `releases/1.3/board.slicer` for circuit boards (`web/board`), and
`releases/1.2/step.slicer`, which reads STEP (`web/step`). Another such file has no program in it: `releases/1.2/lists.slicer` is the printers that Cura knows, and which filament
a barcode is on (`web/filament`).

    web/slicer/pack.py release cura [<cura-wasm's web/dist>]    after any change to it
    web/slicer/pack.py release mill
    web/slicer/pack.py release step [<occt-import-js's dist>]
    web/slicer/pack.py release laser
    web/slicer/pack.py release board
    web/slicer/pack.py release lists
    web/slicer/pack.py check                                    whether all are of what is here

What is in such a file, and what a slicer is to the app, is in `docs/slicer.md`. This is
their own part of it, which only they read:

    pack  = length[4] ‖ the page, by gzip ‖ rest
    rest  = length[4] ‖ {"name": [length of each block..]..} ‖ blocks
    block = 9 × (5 × pb + lp) + lc[1] ‖ length[4, the lowest byte first] ‖ LZMA

The lists have no page, but only the rest, with gzip for blocks: the app itself reads them.

What this was chosen by, 2026-12-24, in Chrome, from the first byte to an engine that is
compiled (2.4 MB), with as many kB a second as a chip may manage:

                                   650 kB/s   1000 kB/s   and a CPU a quarter as fast
    gzip, 825 kB                    1.27 s     0.83 s      1.28 s     0.83 s
    LZMA, 626 kB                    1.14 s     0.79 s      1.60 s     1.27 s
    LZMA in four, 657 kB            1.05 s     0.71 s      1.18 s     0.84 s

In four, as each is unpacked while the next one comes. Brotli is as small, and built into
Safari and Firefox, but not into Chrome.

Without a build of cura-wasm or of occt-import-js the engine is taken from the file that there is.
Needs zopfli.
"""

import gzip, hashlib, json, lzma, os, re, struct, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
# The oldest version of the interface that each can do with: `docs/slicer.md`. When one needs a
# newer one its file goes to another directory, and the last one that needed less stays.
INTERFACES = {"cura": "1.0.0", "mill": "1.2.0", "step": "1.2.0", "laser": "1.2.0", "lists": "1.2.0", "board": "1.3.0"}
ROLES = {"cura": "prints", "mill": "mills", "step": "reads", "laser": "cuts", "lists": "lists", "board": "boards"}
FILES = {name: HERE / "releases" / needs.rpartition(".")[0] / f"{name}.slicer" for name, needs in INTERFACES.items()}
SIGNATURE = 2420
ROLE_LISTS = 4  # As in `proto/shop.proto`.
# Cura's own modules, in the order they need each other.
MODULES = ["dom", "view", "scene", "paint", "tools", "settings", "core"]
# These have names of their own that others have too, and give only this.
APART = {"tools": "Tools"}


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


def page_of(title, script):
    """A page that looks as the app does, and has all that it needs in it."""
    script = slim(script).replace("</script", "<\\/script")
    style = re.search(r"<style>(.*?)</style>", (ROOT / "web/shop-app/index.html").read_text(), re.S)[1]
    return (
        f'<!doctype html>\n<html lang="en">\n<meta charset="utf-8">\n<title>{title}</title>\n'
        f'<style>\n{slim(style)}</style>\n<div class="toast" id="toast" role="status"></div>\n<script>\n{script}</script>\n'
    ).encode()


def cura():
    read = lambda name: (HERE / name).read_text()
    script = '"use strict";\n'
    for module in MODULES:
        gives = APART.get(module)
        script += f"const {gives} = (() => {{\n" if gives else ""
        for line in read(f"cura/{module}.js").splitlines():
            if not (line.startswith("import ") and line.endswith(";")):
                script += line.removeprefix("export ") + "\n"
        script += f"return {gives};\n}})();\n" if gives else ""
    screen = json.dumps(slim(read("prepare.html")), ensure_ascii=False)
    script += f"const PAGE = {screen};\n" + read("unpack.js") + read("engine.js") + read("threemf.js") + read("parts.js") + read("given.js") + read("heights.js") + read("prepare.js") + read("frame.js")
    return page_of("Cura", script)


def other(name, title, *files):
    """The page of one that has its worker in it."""
    read = lambda file: re.sub(r"^export ", "", (ROOT / "web" / file).read_text(), flags=re.M)
    worker = json.dumps(slim(read(f"{name}/worker.js")), ensure_ascii=False)
    files = ["slicer/unpack.js", "slicer/engine.js", *files, "slicer/frame.js"]
    return page_of(title, f'"use strict";\nconst WORKER = {worker};\n' + "\n".join(map(read, files)))


PAGES = {
    "cura": cura,
    "mill": lambda: other("mill", "Mill", "cutter/drawing.js", "mill/models.js", "mill/screen.js"),
    "step": lambda: other("step", "STEP", "step/reader.js"),
    "laser": lambda: other("cutter", "Laser", "cutter/drawing.js", "cutter/screen.js"),
    "board": lambda: other("board", "Boards", "board/files.js", "board/screen.js"),
}
# The engines that are kept built here.
ENGINES = {"mill": ROOT / "web/mill/engine.wasm", "laser": ROOT / "web/cutter/engine.wasm", "board": ROOT / "web/board/engine.wasm"}
# What occt-import-js 0.0.23 has: `web/step/SOURCE.md`.
OCCT = {
    "occt-import-js.js": "3fb44ce11d00611f9b3f3c5775d520ebab48930c1f08279b7b1316f05f0d3379",
    "occt-import-js.wasm": "33391fc9d94ea5c869a6718488bf0a9a464222bac9bdc764dfe1690cef281952",
}


def without_text_as_code(script):
    """The reader's script, with two functions that would need `unsafe-eval` as closures."""
    closures = (ROOT / "web/step/closures.js").read_text()
    crafts, calls = closures[closures.index("function craft") :].split("var __emval_get_method_caller")
    for start, end, new in [
        ("function craftInvokerFunction(", "var ensureOverloadTable=", crafts),
        ("var __emval_get_method_caller=", "var __emval_get_property=", "var __emval_get_method_caller" + calls),
    ]:
        assert script.count(start) == script.count(end) == 1
        at, to = script.index(start), script.index(end)
        script = script[:at] + new.strip() + "\n" + script[to:]
    assert "newFunc(Function" not in script
    return script


def printers(alike=False):
    """Every printer that Cura knows. Most of what is said of one is said of others too,
    so each saying is kept once: `t` has pairs of a name and a value, and an object is the
    numbers of its pairs, `{"d": [..]}`. `alike`: with pairs that are alike beside each other,
    of which gzip makes a quarter less."""
    pairs, known, order = [], {}, []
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
                order.append((1 + max((order[n][0] for n in inside(v)), default=-1), key))
                pairs.append([name, v])
                known[key] = len(pairs) - 1
            numbers.append(known[key])
        return {"d": numbers}

    def inside(value):
        if isinstance(value, list):
            return [n for v in value for n in inside(v)]
        return value["d"] if isinstance(value, dict) else []

    def renumbered(value, now):
        if isinstance(value, list):
            return [renumbered(v, now) for v in value]
        return {"d": [now[n] for n in value["d"]]} if isinstance(value, dict) else value

    every = json.loads(gzip.decompress((HERE / "cura/printers.json.gz").read_bytes()))
    short = {name: shorten(printer) for name, printer in every.items()}
    if alike:
        places = sorted(range(len(pairs)), key=order.__getitem__)
        now = {old: new for new, old in enumerate(places)}
        pairs = [[pairs[old][0], renumbered(pairs[old][1], now)] for old in places]
        short = {name: renumbered(printer, now) for name, printer in short.items()}
    return compact({"t": pairs, "p": short}).encode()


def lists():
    """What is in the lists, by name."""
    return {
        "printers.json": printers(alike=True),
        "filaments.json": gzip.decompress((ROOT / "web/filament/filaments.json.gz").read_bytes()),
    }


HIDDEN = {"polygon", "polygons", "extruder", "optional_extruder"}  # As in `cura/settings.js`.


def said(base):
    """What the settings say in English: `(whose, text)` of each name, explanation and choice that is shown."""

    def walk(settings):
        for key, one in settings.items():
            is_group = one.get("type") == "category"
            if one.get("type") not in HIDDEN:
                yield f"{key} label", one["label"]
                if one.get("description") and not is_group:
                    yield f"{key} description", one["description"]
                for choice, text in (one.get("options") or {}).items():
                    yield f"{key} option {choice}", text
            yield from walk(one.get("children") or {})

    return list(walk(base["settings"]))


def words(base):
    """The same in other languages, `words/README.md`: whose each text is, once, and the texts of each language in that order."""
    english = said(json.loads(base))
    compact = lambda v: json.dumps(v, separators=(",", ":"), ensure_ascii=False).encode()
    out = {"words.json": compact([whose for whose, _ in english])}
    for file in sorted((HERE / "words").glob("*.tsv")):
        rows = [line.split("\t") for line in file.read_text().splitlines()]
        plain = lambda text: re.sub(r"\\(.)", lambda m: "\n" if m[1] == "n" else m[1], text)
        if [(row[0], plain(row[1])) for row in rows] != english:
            sys.exit(f"{file.relative_to(ROOT)} is not of what this Cura says: web/slicer/words/take.py")
        out[f"words-{file.stem}.json"] = compact([plain(row[2]) for row in rows])
    return out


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
    screen, rest = None, pack
    if fields(record[:-SIGNATURE]).get(9) != ROLE_LISTS:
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


def parts_of(name, dist, parts):
    """What is behind the page: made anew from what is given or here, or else as it was."""
    if name == "cura":
        if dist:
            for part, path, lc, count in [
                ("worker.js", "cura_single.worker.js", 0, 1),
                ("base.json", "data/base.json", 3, 1),
                ("materials.json", "data/materials.json", 3, 1),
                ("cura.wasm", "cura_single_bg.wasm", 4, 4),
            ]:
                parts[part] = list(blocks((dist / path).read_bytes(), lc, count))
        parts["printers.json"] = list(blocks(printers(), 4, 1))
        # Last, so that nobody waits for a language to begin.
        parts = {part: some for part, some in parts.items() if not part.startswith("words")}
        base = b"".join(map(unblock, parts["base.json"]))
        parts |= {part: list(blocks(text, 3, 1)) for part, text in words(base).items()}
    elif name in ENGINES:
        parts["engine.wasm"] = list(blocks(ENGINES[name].read_bytes(), 4, 1))
    elif name == "lists":
        import zopfli.gzip

        parts = {part: [zopfli.gzip.compress(text, numiterations=5)] for part, text in lists().items()}
    elif dist:
        both = {file: (dist / file).read_bytes() for file in OCCT}
        for file, sha in OCCT.items():
            assert hashlib.sha256(both[file]).hexdigest() == sha, f"{file} is another one"
        script, wasm = both.values()
        parts["reader.js"] = list(blocks(without_text_as_code(script.decode()).encode(), 3, 1))
        parts["reader.wasm"] = list(blocks(wasm, 4, 8))
    assert parts, "there is nothing to take the engine from"
    return parts


def is_of_what_is_here(name):
    if not FILES[name].exists():
        return False
    _, _, screen, parts = read(FILES[name].read_bytes())
    if name == "lists":
        return {part: gzip.decompress(some) for part, (some,) in parts.items()} == lists()
    whole = lambda part: b"".join(map(unblock, parts[part]))
    same = screen == PAGES[name]()
    if name == "cura":
        same &= whole("printers.json") == printers()
        same &= {part: whole(part) for part in parts if part.startswith("words")} == words(whole("base.json"))
    elif name in ENGINES:
        same &= whole("engine.wasm") == ENGINES[name].read_bytes()
    else:
        closures = (ROOT / "web/step/closures.js").read_text()
        crafts, calls = closures[closures.index("function craft") :].split("var __emval_get_method_caller")
        script = whole("reader.js").decode()
        same &= crafts.strip() in script and calls.strip() in script
        same &= hashlib.sha256(whole("reader.wasm")).hexdigest() == OCCT["occt-import-js.wasm"]
    return same


def version_of(name, serial):
    """What people call it, after what it is made of, and which of our releases of that it is."""
    if name == "cura":
        cura = re.search(r"UltiMaker Cura ([\d.]+)", (HERE / "cura/SOURCE.md").read_text())[1].rstrip(".")
        return "Cura", f"{cura}, release {serial}"
    return {"mill": "Mill", "step": "STEP", "laser": "Laser", "lists": "Lists", "board": "Boards"}[name], f"release {serial}"


def release(name, dist):
    import zopfli.gzip

    file = FILES[name]
    _, _, _, parts = read(file.read_bytes()) if file.exists() else (0, "", b"", {})
    parts = parts_of(name, dist, parts)
    head = json.dumps({part: [len(b) for b in some] for part, some in parts.items()}, separators=(",", ":")).encode()
    front = zopfli.gzip.compress(PAGES[name](), numiterations=15) if name in PAGES else b""
    pack = struct.pack(">I", len(front)) + front if front else b""
    pack += struct.pack(">I", len(head)) + head
    pack += b"".join(block for some in parts.values() for block in some)
    file.parent.mkdir(parents=True, exist_ok=True)
    # One more than the last that was committed, for whichever interface, however often it is
    # made anew before that.
    git = lambda *what: subprocess.run(["git", *what], cwd=HERE, capture_output=True, check=True).stdout
    committed = git("ls-tree", "-r", "--name-only", "HEAD", "releases").decode().split()
    committed = [path for path in committed if path.endswith(f"/{name}.slicer")]
    serial = 1 + max((read(git("show", f"HEAD:./{path}"))[0] for path in committed), default=0)
    with tempfile.TemporaryDirectory() as at:
        whole = Path(at) / "pack"
        whole.write_bytes(pack)
        tool = ["cargo", "run", "--quiet", "--release", "--manifest-path", ROOT / "crates/hs-shop-device/Cargo.toml", "--example", "release", "--"]
        subprocess.run([*tool, ROLES[name], INTERFACES[name], str(serial), *version_of(name, serial), whole, file], check=True, env=os.environ)
    print(f"{file.relative_to(ROOT)}: release {serial}, {file.stat().st_size} bytes, the page {len(front)}")


def main():
    match sys.argv[1:]:
        case ["check"]:
            for name, file in FILES.items():
                if not is_of_what_is_here(name):
                    sys.exit(f"{file.relative_to(ROOT)} is not of what is here: web/slicer/pack.py release {name}")
        case ["release", name, *dist] if name in FILES and len(dist) < 2:
            release(name, Path(dist[0]) if dist else None)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
