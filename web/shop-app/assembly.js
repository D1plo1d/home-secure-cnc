// SPDX-License-Identifier: AGPL-3.0-or-later
//
// An assembly: many parts that make one thing, what each is made of, and how they go together,
// in one file (docs/assembly.md). This reads such a file, says what of it the machines here can
// make, has the slicers make the G-code (docs/slicer.md, "Many parts at once"), and puts all of
// it in the queue as one package that knows which print is for which of several the same.
//
// Fetched from the device when somebody opens one; it runs beside app.js and uses what is there.
// The models stay in the browser, but for the file itself: that is kept with the queue, so that
// whoever builds it later has the instructions.

globalThis.hsAssembly = (() => {
  "use strict";

  // ------------------------------------------------------------ the file

  const LARGEST = 256e6, MOST = 2000; // Bytes in all of it, unpacked, and files.
  /** What is in a ZIP: for each name what gives its bytes. */
  function unzip(bytes) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), out = new Map(), text = new TextDecoder(), bad = () => { throw new Error("The file is damaged, or is no assembly"); };
    let end = bytes.length - 22, room = LARGEST;
    while (end >= 0 && end > bytes.length - 65600 && view.getUint32(end, true) !== 0x06054b50) end -= 1;
    if (end < 0 || view.getUint32(end, true) !== 0x06054b50) bad();
    let at = view.getUint32(end + 16, true);
    const count = view.getUint16(end + 10, true);
    if (count > MOST) bad();
    for (let n = 0; n < count; n += 1) {
      if (at + 46 > bytes.length || view.getUint32(at, true) !== 0x02014b50) bad();
      const flags = view.getUint16(at + 8, true), how = view.getUint16(at + 10, true), packed = view.getUint32(at + 20, true), size = view.getUint32(at + 24, true), long = view.getUint16(at + 28, true), from = view.getUint32(at + 42, true), name = text.decode(bytes.subarray(at + 46, at + 46 + long));
      at += 46 + long + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
      if (name.endsWith("/")) continue;
      out.set(name.replace(/^\.?\//, ""), async () => {
        if (flags & 1 || (how !== 0 && how !== 8) || from + 30 > bytes.length || (room -= size) < 0) bad();
        const start = from + 30 + view.getUint16(from + 26, true) + view.getUint16(from + 28, true), data = bytes.subarray(start, start + packed);
        if (!how) return data;
        const whole = new Uint8Array(size), reader = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw")).getReader();
        // Not more than it says, whatever is in it.
        for (let got = 0; ;) { const { done, value } = await reader.read(); if (done) { if (got !== size) bad(); return whole; } if (got + value.length > size) bad(); whole.set(value, got); got += value.length; }
      });
    }
    return out;
  }

  const CRC = Uint32Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k += 1) c = c & 1 ? c >>> 1 ^ 0xedb88320 : c >>> 1; return c >>> 0; });
  /** A ZIP of `[name, bytes]`. */
  async function zip(files) {
    const parts = [], list = [], text = new TextEncoder();
    let at = 0, room = 0;
    for (const [name, bytes] of files) {
      const called = text.encode(name), packed = new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate-raw"))).arrayBuffer()), head = new DataView(new ArrayBuffer(30)), entry = new DataView(new ArrayBuffer(46));
      let sum = 0xffffffff; for (const b of bytes) sum = CRC[(sum ^ b) & 255] ^ sum >>> 8;
      for (const [v, from] of [[head, 0], [entry, 2]]) { v.setUint32(0, from ? 0x02014b50 : 0x04034b50, true); v.setUint16(4 + from, 20, true); v.setUint16(6 + from, 0x0800, true); v.setUint16(8 + from, 8, true); v.setUint16(12 + from, 0x21, true); v.setUint32(14 + from, ~sum >>> 0, true); v.setUint32(18 + from, packed.length, true); v.setUint32(22 + from, bytes.length, true); v.setUint16(26 + from, called.length, true); }
      entry.setUint16(4, 20, true); entry.setUint32(42, at, true);
      parts.push(head, called, packed); list.push(entry, called);
      at += 30 + called.length + packed.length; room += 46 + called.length;
    }
    const end = new DataView(new ArrayBuffer(22));
    end.setUint32(0, 0x06054b50, true); end.setUint16(8, files.length, true); end.setUint16(10, files.length, true); end.setUint32(12, room, true); end.setUint32(16, at, true);
    return new Uint8Array(await new Blob([...parts, ...list, end]).arrayBuffer());
  }

  // What a filament can do, about: up to how many °C it keeps its shape, and whether it bends or lasts outside.
  const KEEPS = { PLA: 50, PVB: 50, PETG: 70, PCTG: 70, CPE: 70, HIPS: 85, ABS: 90, ASA: 90, PC: 110 }, BENDS = ["TPU", "TPE", "TPC", "PEBA"], OUTSIDE = ["ASA", "PETG", "PCTG"], ANY = ["PLA", "PETG", "PCTG", "ABS", "ASA"];
  // How hot the nozzle and the bed have to be for it, as crates/hs-shop has it.
  const HOT = { PLA: [210, 60], PETG: [240, 80], PCTG: [260, 80], ABS: [250, 100], ASA: [255, 100], TPU: [225, 45], PC: [280, 110], PA: [265, 90] };
  const CHOICES = 8; // Of one part, as many as a record has room for.

  const wrong = (where, what) => new Error(`${where} ${what}`);
  const listOf = (v) => (v === undefined || v === null ? [] : Array.isArray(v) ? v : [v]);
  const words = (v, most = 80) => (typeof v === "string" ? v.replace(/\s+/g, " ").trim().slice(0, most) : "");
  function numbersOf(v, count, where) { if (!Array.isArray(v) || v.length !== count || !v.every((n) => Number.isFinite(n) && Math.abs(n) < 1e5)) throw wrong(where, `has to be ${count} numbers`); return v; }
  const whole = (v, or, where) => { if (v === undefined) return or; if (!Number.isInteger(v) || v < 1 || v > 9999) throw wrong(where, "has to be a whole number from 1"); return v; };
  /** A turn round X, then Y, then Z, in degrees, as nine numbers. */
  function turnOf(v, where) {
    if (v === undefined) return [1, 0, 0, 0, 1, 0, 0, 0, 1];
    const [x, y, z] = numbersOf(v, 3, where).map((d) => d * Math.PI / 180), exact = (n) => (Math.abs(n) < 1e-12 ? 0 : n), [a, b, c, d, e, f] = [Math.cos(x), Math.sin(x), Math.cos(y), Math.sin(y), Math.cos(z), Math.sin(z)].map(exact);
    return [e * c, e * d * b - f * a, e * d * a + f * b, f * c, f * d * b + e * a, f * d * a - e * b, -d, c * b, c * a];
  }
  function materialOf(id, m) {
    const where = `The material “${id}”`;
    // A sheet is cut through, by a laser or a mill. Of a stock a mill takes away whatever is too much.
    if (m.sheet !== undefined || m.stock !== undefined) {
      const thick = Number(m.thick), stock = m.sheet === undefined, title = words(stock ? m.stock : m.sheet, stock ? 40 : 60).replaceAll(/[=:;]/g, " ");
      if (!title || !(thick > 0 && thick <= (stock ? 300 : 100))) throw wrong(where, `needs to say what the ${stock ? "stock" : "sheet"} is, and how thick in mm`);
      return { id, sheet: `${title}, ${+thick.toFixed(2)} mm`, title, stock, thick, size: m.size === undefined ? undefined : numbersOf(m.size, 2, `${where}: size`), colour: hexIn(listOf(m.colour)[0], where) || "#d9b98a" };
    }
    const colours = listOf(m.colour).map((c) => hexIn(c, where)), finish = words(m.finish, 20).toLowerCase();
    let kinds = listOf(m.kind).map((k) => words(k, 12).toUpperCase()).filter(Boolean);
    const said = kinds.length;
    if (!said) kinds = m.flexible ? BENDS : ANY;
    if (m.heat !== undefined) kinds = kinds.filter((k) => KEEPS[k] === undefined ? said : KEEPS[k] >= Number(m.heat));
    if (m.outdoors) kinds = said ? kinds : OUTSIDE.filter((k) => kinds.includes(k));
    if (!kinds.length) throw wrong(where, `asks for something that keeps its shape at ${Number(m.heat)} °C${m.outdoors ? " and lasts outside" : ""}, and no filament that is known does`);
    const any = kinds.flatMap((kind) => (colours.length ? colours : [""]).map((colour) => ({ kind, colour, finish }))).slice(0, CHOICES);
    const near = m.near === undefined ? 100 : Number(m.near);
    if (!(near >= 0 && near <= 765)) throw wrong(where, "says something that cannot be of how near a colour has to be");
    return { id, any, near: Math.round(near), colour: colours[0] || "", why: [m.flexible && "bends", m.heat !== undefined && `keeps its shape at ${Number(m.heat)} °C`, m.outdoors && "lasts outside"].filter(Boolean).join(", ") };
  }
  function hexIn(c, where) { if (c === undefined || c === "") return ""; const named = Object.keys(COLOURS).find((hex) => COLOURS[hex] === String(c).toLowerCase()); if (!named && !/^#[0-9a-f]{6}$/i.test(c)) throw wrong(where, `has a colour that is none: ${words(String(c), 20)}`); return (named || c).toLowerCase(); }
  /** How it is printed: only what is here, as a file may come from anybody. */
  function printOf(p = {}, where) {
    const out = {}, range = (key, low, high) => { if (p[key] === undefined) return; const v = Number(p[key]); if (!(v >= low && v <= high)) throw wrong(where, `has a ${key} that is not from ${low} to ${high}`); out[key] = v; };
    range("layer", 0.04, 1); range("infill", 0, 100); range("walls", 1, 50);
    for (const key of ["supports", "brim"]) if (p[key] !== undefined) out[key] = p[key] === true;
    return out;
  }
  const DOES = { cut: "cut", mark: "mark", engrave: "area", none: "none" }, FLAT = /\.(svg|dxf)$/i, STEP = /\.(step|stp)$/i, MODEL = /\.(stl|obj|3mf|step|stp)$/i;
  /** What is done with a layer: a word, or for a mill also how deep, as `["pocket", 3]`. */
  function doesOf(what, thick, where) {
    if (DOES[what]) return DOES[what];
    const [is, deep, ...more] = Object.entries(what || {}).flat();
    if (!["pocket", "mark"].includes(is) || more.length || !(deep > 0 && deep <= thick)) throw wrong(where, 'may be "cut", "mark", "engrave", "none", {"pocket": 3} or {"mark": 0.5}, no deeper than it is thick');
    return [is, deep];
  }

  /** What `assembly.json` says, looked through: whatever makes no sense is said in words. */
  function readBook(text, files) {
    let said;
    try { said = JSON.parse(text); } catch (e) { throw new Error(`assembly.json cannot be read: ${e.message}`); }
    const version = /^(\d+)\.(\d+)$/.exec(said?.assembly || "");
    if (!version) throw new Error("assembly.json does not say which version of the format it is in");
    if (+version[1] !== 1) throw new Error(`It is in version ${said.assembly} of the format, which this app does not know`);
    const name = words(said.name, 60) || "Assembly", materials = {}, parts = {}, hardware = {};
    const there = (file, where, ending) => { if (typeof file !== "string" || !files.has(file)) throw wrong(where, `needs ${words(String(file), 80)}, which is not in the file`); if (!ending.test(file)) throw wrong(where, `has a file of a kind that is not known: ${words(file, 80)}`); return file; };
    for (const [id, m] of Object.entries(said.materials || {})) materials[id] = materialOf(id, m || {});
    for (const [id, p] of Object.entries(said.parts || {})) {
      const where = `The part “${id}”`, material = materials[p.material];
      if (id.length > 40) throw wrong(where, "has too long a name: 40 letters at most, and `name` for more");
      if (!material) throw wrong(where, "does not say what it is made of");
      const flat = FLAT.test(p.file), does = flat && p.cut ? Object.fromEntries(Object.entries(p.cut).map(([of, what]) => [/\.dxf$/i.test(p.file) && !/^#[0-9a-f]{6}$/i.test(of) ? of : hexIn(of, where), doesOf(what, material.thick, `${where}: what to do with ${words(of, 20)}`)])) : undefined;
      if (does && Object.values(does).some((d) => d[0] === "pocket")) material.pockets = true;
      parts[id] = { id, sort: "part", name: words(p.name) || id, file: there(p.file, where, material.stock ? /\.(svg|dxf|stl|obj|3mf|step|stp)$/i : material.sheet ? FLAT : MODEL), body: words(p.body), flat, material, colour: hexIn(p.colour, where) || material.colour, count: whole(p.count, 0, `${where}: count`), turn: turnOf(p.turn, `${where}: turn`), settings: flat ? { does } : material.sheet ? {} : printOf(p.print, where), madeOf: material.sheet || materialName(material.any[0]) };
    }
    if (!Object.keys(parts).length) throw new Error("There are no parts in it");
    for (const [id, h] of Object.entries(said.hardware || {})) hardware[id] = { id, sort: "hardware", name: words(h.name) || id, file: h.file && there(h.file, `“${id}”`, MODEL), body: words(h.body), colour: hexIn(h.colour, `“${id}”`) || "#b9bec4", count: whole(h.count, 0, `“${id}”: count`) };
    const placed = new Map(), steps = listOf(said.steps).map((s, n) => ({
      say: words(s.say, 400), mind: words(s.mind, 300), view: s.view === undefined ? undefined : numbersOf(s.view, 2, `Step ${n + 1}: view`),
      add: listOf(s.add).map((one) => {
        const what = one.part !== undefined ? parts[one.part] : hardware[one.hardware], where = `Step ${n + 1}`;
        if (!what) throw wrong(where, `adds “${words(String(one.part ?? one.hardware), 40)}”, which is not in the list`);
        placed.set(what, (placed.get(what) || 0) + 1);
        return { part: one.part, hardware: one.hardware, at: one.at === undefined ? [0, 0, 0] : numbersOf(one.at, 3, `${where}: at`), turn: turnOf(one.turn, `${where}: turn`), from: one.from === undefined ? undefined : numbersOf(one.from, 3, `${where}: from`) };
      }),
    }));
    for (const what of [...Object.values(parts), ...Object.values(hardware)]) {
      const used = placed.get(what) || 0;
      if (what.count && used > what.count) throw wrong(`“${what.name}”`, `is used ${used} times, and there ${what.count === 1 ? "is one" : `are ${what.count}`}`);
      what.count ||= Math.max(1, used);
    }
    return { name, by: words(said.by), licence: words(said.licence), about: words(said.about, 300), tools: listOf(said.tools).map((t) => words(t)).filter(Boolean), view: said.view === undefined ? undefined : numbersOf(said.view, 2, "view"), materials, parts, hardware, steps, said };
  }

  // ----------------------------------------------------------- the shapes

  /** Triangles, nine numbers each, and how far they reach. */
  function meshOf(triangles) {
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < triangles.length; i += 1) { const v = triangles[i], k = i % 3; if (v < low[k]) low[k] = v; if (v > high[k]) high[k] = v; }
    if (!(high[0] >= low[0])) throw new Error("It has no surfaces in it");
    return { triangles, low, high };
  }
  function stl(bytes) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), count = bytes.length > 84 ? view.getUint32(80, true) : 0;
    if (count && 84 + 50 * count <= bytes.length) {
      const out = new Float32Array(9 * count);
      for (let i = 0; i < count; i += 1) for (let k = 0; k < 9; k += 1) out[9 * i + k] = view.getFloat32(84 + 50 * i + 12 + 4 * k, true);
      return out;
    }
    return Float32Array.from([...new TextDecoder().decode(bytes).matchAll(/vertex\s+(\S+)\s+(\S+)\s+(\S+)/g)].flatMap((m) => [+m[1], +m[2], +m[3]]));
  }
  function obj(bytes) {
    const v = [], out = [];
    for (const line of new TextDecoder().decode(bytes).split("\n")) {
      const [what, ...rest] = line.trim().split(/\s+/);
      if (what === "v") v.push(rest.slice(0, 3).map(Number));
      else if (what === "f") { const at = rest.map((r) => { const n = parseInt(r, 10); return v[n < 0 ? v.length + n : n - 1]; }); for (let k = 2; k < at.length; k += 1) if (at[0] && at[k - 1] && at[k]) out.push(...at[0], ...at[k - 1], ...at[k]); }
    }
    return Float32Array.from(out);
  }
  async function threeMf(bytes) {
    const files = unzip(bytes), out = [], docs = new Map(), SCALE = { micron: 0.001, millimeter: 1, centimeter: 10, inch: 25.4, foot: 304.8, meter: 1000 };
    const doc = async (name) => { const at = name.replace(/^\//, ""); if (!docs.has(at)) docs.set(at, new DOMParser().parseFromString(new TextDecoder().decode(await files.get(at)()), "application/xml")); return docs.get(at); };
    const main = [...files.keys()].find((n) => /^3D\/[^/]*\.model$/i.test(n)), of = (e, name) => [...e.getElementsByTagNameNS("*", name)], path = (e) => [...e.attributes].find((a) => a.localName === "path")?.value;
    if (!main) throw new Error("There is no model in it");
    const read = (t) => (t ? t.trim().split(/\s+/).map(Number) : [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    const join = (a, b) => Array.from({ length: 12 }, (_, i) => { const r = Math.floor(i / 3), c = i % 3; return a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c] + (r === 3 ? b[9 + c] : 0); });
    async function add(at, id, m, depth) {
      const found = of(await doc(at), "object").find((o) => o.getAttribute("id") === id);
      if (!found || depth > 20) return;
      const places = of(found, "vertex").map((v) => { const [x, y, z] = ["x", "y", "z"].map((k) => +v.getAttribute(k)); return [0, 1, 2].map((c) => x * m[c] + y * m[3 + c] + z * m[6 + c] + m[9 + c]); });
      for (const t of of(found, "triangle")) for (const k of ["v1", "v2", "v3"]) out.push(...places[+t.getAttribute(k)]);
      for (const c of of(found, "component")) await add(path(c) || at, c.getAttribute("objectid"), join(read(c.getAttribute("transform")), m), depth + 1);
    }
    const root = await doc(main), scale = SCALE[root.documentElement.getAttribute("unit")] || 1;
    for (const item of of(root, "item")) await add(path(item) || main, item.getAttribute("objectid"), read(item.getAttribute("transform")), 0);
    return Float32Array.from(out, (v) => v * scale);
  }
  const areaOf = (p) => p.reduce((sum, [x, y], k) => { const [a, b] = p[(k + 1) % p.length]; return sum + x * b - a * y; }, 0) / 2;
  const inside = ([x, y], p) => { let is = false; p.forEach((a, k) => { const b = p[(k + 1) % p.length]; if ((a[1] <= y) !== (b[1] <= y) && a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) > x) is = !is; }); return is; };
  const side = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
  /**
   * An area with holes in it as triangles: each hole is joined to the edge, and then one corner
   * after the other is cut off (Eberly, "Triangulation by Ear Clipping").
   */
  function triangulate(edge, holes) {
    let ring = areaOf(edge) > 0 ? [...edge] : edge.toReversed();
    const right = (p) => Math.max(...p.map((q) => q[0]));
    const around = (list, k) => [list[(k + list.length - 1) % list.length], list[k], list[(k + 1) % list.length]];
    // Whether a place is on the inner side of a corner. Where holes are joined a corner is there twice, and only one of them is right.
    const sees = (k, p) => { const [a, b, c] = around(ring, k); return side(a, b, c) >= 0 ? side(a, b, p) >= 0 && side(b, c, p) >= 0 : side(a, b, p) > 0 || side(b, c, p) > 0; };
    for (const hole of holes.map((h) => (areaOf(h) < 0 ? [...h] : h.toReversed())).sort((a, b) => right(b) - right(a))) {
      // From its corner furthest to the right to the nearest edge there, and to a corner that can be seen from it.
      const from = hole.reduce((best, p, k) => (p[0] > hole[best][0] ? k : best), 0), at = hole[from];
      let near = Infinity, end = null;
      ring.forEach((a, k) => { const b = ring[(k + 1) % ring.length]; if ((a[1] <= at[1]) !== (b[1] <= at[1])) { const x = a[0] + (at[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]); if (x >= at[0] && x < near) { near = x; end = a[0] > b[0] ? a : b; } } });
      if (!end) continue;
      const wall = [near, at[1]], way = Math.sign(side(at, wall, end)) || 1, inFront = (p) => [[at, wall], [wall, end], [end, at]].every(([a, b]) => side(a, b, p) * way >= 0);
      const steep = (p) => Math.abs(p[1] - at[1]) / Math.max(p[0] - at[0], 1e-12), far = (p) => Math.hypot(p[0] - at[0], p[1] - at[1]);
      let hit = -1;
      ring.forEach((p, k) => {
        if (p[0] < at[0] || !(p === end || inFront(p)) || !sees(k, at)) return;
        if (hit < 0 || steep(p) < steep(ring[hit]) || steep(p) === steep(ring[hit]) && far(p) < far(ring[hit])) hit = k;
      });
      if (hit < 0) continue;
      ring = [...ring.slice(0, hit + 1), ...hole.slice(from), ...hole.slice(0, from + 1), ...ring.slice(hit)];
    }
    const out = [], left = [...ring];
    for (let stuck = 0, k = 0; left.length > 2 && stuck < 2 * left.length;) {
      const n = left.length, here = k % n, [a, b, c] = around(left, here), turn = side(a, b, c), same = (p, q) => p[0] === q[0] && p[1] === q[1];
      // Only corners that point inwards can be in the way. Once nothing else is left, those that only touch are not.
      const clear = () => left.every((p, i) => i === here || i === (here + 1) % n || i === (here + n - 1) % n || same(p, a) || stuck >= n && (same(p, b) || same(p, c)) || side(...around(left, i)) > 0 || !(side(a, b, p) >= 0 && side(b, c, p) >= 0 && side(c, a, p) >= 0));
      if (Math.abs(turn) < 1e-10 || turn > 0 && clear()) { if (turn > 1e-10) out.push([a, b, c]); left.splice(here, 1); stuck = 0; k = here ? here - 1 : 0; } else { stuck += 1; k = here + 1; }
    }
    return out;
  }
  /** Triangles as an STL file. */
  function asStl(triangles) {
    const count = triangles.length / 9, view = new DataView(new ArrayBuffer(84 + 50 * count));
    view.setUint32(80, count, true);
    for (let i = 0; i < count; i += 1) for (let k = 0; k < 9; k += 1) view.setFloat32(96 + 50 * i + 4 * k, triangles[9 * i + k], true);
    return new Uint8Array(view.buffer);
  }
  /** What is cut out of a sheet so thick, lying flat with its front left corner at zero. */
  function sheetOf(drawing, does, thick) {
    const doesWith = (l) => does?.[l.name] ?? does?.[l.colour] ?? hsDrawing.usualFor(l), closed = (l) => l.shapes.flatMap((s) => s.lines.filter((line) => line.closed || l.kind === "area").map(({ points }) => {
      const p = points.filter((q, k) => !k || Math.hypot(q[0] - points[k - 1][0], q[1] - points[k - 1][1]) > 1e-4);
      while (p.length > 1 && Math.hypot(p[0][0] - p.at(-1)[0], p[0][1] - p.at(-1)[1]) < 1e-4) p.pop();
      return p;
    })).filter((p) => p.length > 2), lines = drawing.layers.filter((l) => doesWith(l) === "cut").flatMap(closed);
    // Pockets are drawn if they are what most are: one outline each, that nothing else crosses.
    const pockets = drawing.layers.filter((l) => doesWith(l)[0] === "pocket").flatMap((l) => closed(l).map((edge) => ({ edge, floor: thick - doesWith(l)[1] }))).filter(({ edge }, k, all) => ![...lines, ...all.map((p) => p.edge)].some((q) => q !== edge && q.some((c) => inside(c, edge))) && all.every((p) => p.edge === edge || !edge.some((c) => inside(c, p.edge))));
    const walls = (ring, low, high, out) => ring.forEach((a, n) => { const b = ring[(n + 1) % ring.length]; out.push(...a, low, ...b, low, ...b, high, ...a, low, ...b, high, ...a, high); });
    const depth = lines.map((p) => lines.filter((q) => q !== p && inside(p[0], q)).length), out = [];
    lines.forEach((edge, k) => {
      if (depth[k] % 2) return;
      const holes = lines.filter((p, n) => depth[n] === depth[k] + 1 && inside(p[0], edge)), hollow = (h) => (areaOf(h) < 0 ? h : h.toReversed());
      const mine = pockets.filter((p) => p.floor > 0 && p.edge.every((c) => inside(c, edge) && !holes.some((h) => inside(c, h))));
      for (const [a, b, c] of triangulate(edge, [...holes, ...mine.map((p) => p.edge)])) out.push(...a, thick, ...b, thick, ...c, thick);
      for (const [a, b, c] of triangulate(edge, holes)) out.push(...a, 0, ...c, 0, ...b, 0);
      for (const ring of [areaOf(edge) > 0 ? edge : edge.toReversed(), ...holes.map(hollow)]) walls(ring, 0, thick, out);
      for (const { edge: pocket, floor } of mine) { for (const [a, b, c] of triangulate(pocket, [])) out.push(...a, floor, ...b, floor, ...c, floor); walls(hollow(pocket), floor, thick, out); }
    });
    return Float32Array.from(out);
  }

  /** Reads a whole assembly. `mesh(what)`: the shape of a part, or of something from the shop. */
  async function read(bytes) {
    const files = unzip(bytes), front = [...files.keys()].find((n) => /(^|\/)assembly\.json$/.test(n) && n.split("/").length <= 2);
    if (!front) throw new Error("There is no assembly in this file");
    // Somebody may have packed the directory and not what is in it.
    const base = front.slice(0, -"assembly.json".length), own = new Map([...files].filter(([n]) => n.startsWith(base)).map(([n, get]) => [n.slice(base.length), get]));
    const kit = readBook(new TextDecoder().decode(await own.get("assembly.json")()), own), meshes = new Map(), datas = new Map();
    const data = (file) => { if (!datas.has(file)) datas.set(file, own.get(file)()); return datas.get(file); };
    const mesh = async ({ file, material, settings }) => {
      if (!file) return null;
      const some = await data(file), ending = file.toLowerCase().split(".").pop();
      return meshOf(ending === "stl" ? stl(some) : ending === "obj" ? obj(some) : ending === "3mf" ? await threeMf(some) : STEP.test(file) ? new Float32Array(0) : sheetOf((await script("drawing.js", "hsDrawing")).read(new TextDecoder().decode(some)), settings.does, material.thick));
    };
    return { ...kit, files: own, data, mesh: (what) => { const key = `${what.sort} ${what.id}`; if (!meshes.has(key)) meshes.set(key, mesh(what)); return meshes.get(key); } };
  }

  /**
   * The same assembly with each model out of a STEP file as an STL of its own: whoever opens the
   * instructions later does not need what reads STEP. Nothing if there are none in it.
   */
  async function withoutStep(kit) {
    const { said, files } = kit, those = [...Object.values(kit.parts), ...Object.values(kit.hardware)].filter((what) => STEP.test(what.file || "")), names = [...new Set(those.map((what) => what.file))];
    if (!names.length) return null;
    const read = await readStep(await Promise.all(names.map(async (name) => ({ name, data: Uint8Array.from(await kit.data(name)) })))), made = new Map(), now = structuredClone(said);
    for (const { sort, id, name, file, body } of those) {
      const { bodies } = read[names.indexOf(file)], some = body ? bodies.filter((b) => b.name === body).slice(0, 1) : bodies, called = `step/${names.indexOf(file)}-${body ? bodies.indexOf(some[0]) : "all"}.stl`;
      if (!some.length) throw wrong(`“${name}”`, `needs “${body}”, which is not in ${words(file)}. In it: ${[...new Set(bodies.map((b) => b.name))].slice(0, 12).join(", ") || "nothing with a name"}`);
      if (!made.has(called)) made.set(called, asStl(joinedUp(some)));
      const what = now[sort === "part" ? "parts" : "hardware"][id]; what.file = called; delete what.body;
    }
    return zip([["assembly.json", new TextEncoder().encode(JSON.stringify(now, null, 1))], ...await Promise.all([...files].filter(([n]) => n !== "assembly.json" && !names.includes(n)).map(async ([n, get]) => [n, await get()])), ...made]);
  }

  // --------------------------------------------- what is here, and what will do

  /** How far apart two colours look: the same as in crates/hs-shop. */
  function apart(a, b) {
    const read = (c) => (/^#[0-9a-f]{6}$/i.test(c || "") ? [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16)) : null), [x, y] = [read(a), read(b)];
    if (!x || !y) return Infinity;
    const red = Math.floor((x[0] + y[0]) / 2), square = (i) => (x[i] - y[i]) ** 2;
    return Math.floor(Math.sqrt(((512 + red) * square(0) >> 8) + 4 * square(1) + ((767 - red) * square(2) >> 8)));
  }
  const serves = (on, wanted, near) => (!wanted.kind || on.kind.toUpperCase() === wanted.kind) && (!wanted.finish || on.finish === wanted.finish) && (!wanted.colour || on.colour === wanted.colour || apart(on.colour, wanted.colour) <= near);
  const printers = () => shop.stations.map((s, i) => ({ s, i })).filter(({ s }) => has(s, "printer") && s.cura && !s.unchecked);
  const those = (tool) => shop.stations.map((s, i) => ({ s, i })).filter(({ s }) => has(s, tool) && !s.unchecked), lasers = () => those("laser"), mills = () => those("mill");
  /** For each printer which filament it would print a material with, and whether that is on. */
  function waysOf({ any, near }) {
    return printers().map(({ s, i }) => {
      const on = spotsOf(s).map(({ loaded }) => loaded && any.find((m) => serves(loaded, m, near))).find(Boolean);
      const can = any.find(({ kind }) => { const [nozzle, bed] = HOT[kind] || [0, 0]; return nozzle <= s.heat[0] && (!s.heat[1] || bed <= s.heat[1]); });
      return { s, i, on: !!on, kind: (on || can)?.kind };
    }).filter((w) => w.kind);
  }
  /** Those that parts of it are sliced for: every one that has it on, and, if somebody may be asked or nobody has it on, the others as well. */
  function chosenFor(material, asks) { const all = waysOf(material), on = all.filter((w) => w.on); return asks || !on.length ? all : on; }

  // ------------------------------------------------------------- the screen

  const STYLE = `<style>
    #kit { position: fixed; inset: 0; z-index: 1; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
    #kit > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(6.5rem + env(safe-area-inset-bottom)); }
    #kit .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; }
    #kit .look { display: block; width: 100%; margin-top: .9rem; background: #fff; border: 1px solid var(--line); border-radius: 1rem; padding: .4rem; color: #161616; position: relative; }
    #kit .look canvas { display: block; width: 100%; height: 13rem; } #kit .look span { position: absolute; right: .7rem; bottom: .7rem; background: #161616; color: #fff; border-radius: .7rem; padding: .45rem .8rem; font-weight: 600; font-size: .92rem; }
    #kit .go { position: fixed; inset: auto 0 0; background: linear-gradient(transparent, var(--ground) 30%); padding: 1.4rem 1rem calc(.8rem + env(safe-area-inset-bottom)); }
    #kit .go > div { max-width: 32rem; margin: 0 auto; } #kit .go .main { width: 100%; min-height: 3.2rem; border-radius: 1rem; }
    #kit .part { padding: .55rem 0 0; } #kit .part:first-child { padding: 0; }
    #kit h2 { margin: 1.6rem 0 0; }
  </style><div></div><div class="go"><div></div></div>`;
  let shown = null, away = null; // Draws the open one again, and takes it away.

  /** Opens an assembly: what it is, what will make it, and off it goes. */
  async function open(file) {
    let bytes = new Uint8Array(await file.arrayBuffer()), kit = await read(bytes);
    const draws = await script("book.js", "hsBook");
    if ([...Object.values(kit.parts), ...Object.values(kit.hardware)].some((what) => STEP.test(what.file || ""))) {
      if (!hasSlicer(() => open(file).catch((e) => toast(e.message)), "step")) return;
      kit = await read(bytes = await withoutStep(kit));
    }
    away?.();
    const root = document.createElement("div");
    root.id = "kit"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", kit.name);
    root.innerHTML = STYLE;
    $("layer").before(root);
    const [, body, foot] = root.children, few = printers().length < 2;
    const made = { copies: 1, asks: false, together: few, problem: "", busy: null, changes: null, with: {} };
    /** What makes something flat or milled: `cut` for a laser, or `mill`. Of a sheet somebody may choose. */
    const maker = (m) => (m.stock || m.pockets ? "mill" : made.with[m.id] || (lasers().length || !mills().length ? "cut" : "mill"));
    const madeOf = (sheet) => Object.values(kit.parts).filter((p) => !!p.material.sheet === sheet), using = (m) => Object.values(kit.parts).filter((p) => p.material === m);
    const used = Object.values(kit.materials).filter((m) => using(m).length), filaments = used.filter((m) => !m.sheet), sheets = used.filter((m) => m.sheet);
    const name = (list) => (list.length < 2 ? list.join("") : `${list.slice(0, -1).join(", ")} and ${list.at(-1)}`);
    // Nobody is asked for something that is on already, so at first only what is not is worth asking for.
    made.asks = filaments.some((m) => !waysOf(m).some((w) => w.on));

    function filamentRow(m) {
      const ways = waysOf(m), on = ways.filter((w) => w.on), others = ways.filter((w) => !w.on), [first] = m.any, more = [...new Set(m.any.map((o) => o.kind))].slice(1);
      const stands = !printers().length ? "There is no printer here" : on.length ? `On ${name(on.map((w) => esc(w.s.name)))} now${made.asks && others.length ? `. ${name(others.map((w) => esc(w.s.name)))} may ask for it` : ""}` : !ways.length ? "No printer here gets hot enough for it" : made.asks ? `On no printer: ${others.length > 1 ? "one of them" : esc(others[0].s.name)} will ask you for it` : "On no printer: these parts wait until somebody puts it on";
      const pick = made.changes === m.id ? `<div class="kinds" role="group" aria-label="Another filament for this">${[...shop.stations.flatMap((s) => spotsOf(s).map((spot) => spot.loaded)).filter(Boolean), ...(m.said ? m.said.any : []), { kind: first.kind, colour: "", finish: "" }].filter((o, k, all) => all.findIndex((p) => materialName(p) === materialName(o)) === k).map((o, k) => `<button data-kit="take" data-id="${esc(m.id)}" data-kind="${esc(o.kind)}" data-colour="${esc(o.colour)}" data-finish="${esc(o.finish || "")}" aria-pressed="${m.any[0].kind === o.kind && m.any[0].colour === o.colour}">${o.colour ? material(o) : `${esc(o.kind)}, any colour`}</button>`).join("")}</div>` : "";
      return `<div><div class="row"><div class="grow"><p>${first.colour ? material(first) : `${esc(first.kind)}, any colour`}${more.length ? ` <span class="muted small">or ${name(more.map(esc))}</span>` : ""}</p><p class="small ${on.length ? "muted" : "hot"}">${stands}</p><p class="muted small">For ${name(using(m).map((p) => `${p.count > 1 ? `${p.count} × ` : ""}${esc(p.name)}`))}${m.why ? `. It ${esc(m.why)}` : ""}</p></div><button class="side" data-kit="change" data-id="${esc(m.id)}" aria-expanded="${made.changes === m.id}">${made.changes === m.id ? "Done" : "Change"}</button></div>${pick}</div>`;
    }
    function sheetRow(m) {
      const by = maker(m), mill = by === "mill", all = mill ? mills() : lasers(), knows = all.filter(({ s }) => { try { const { sheets, mill: { stocks } = {} } = JSON.parse(s.sheets || "{}"); return mill ? stocks?.some(([x]) => x.toLowerCase() === m.title.toLowerCase()) : sheets?.some((x) => x.name.toLowerCase() === m.sheet.toLowerCase()); } catch { return false; } });
      const either = !m.stock && !m.pockets && lasers().length && mills().length ? `<div class="kinds" role="group" aria-label="What cuts it">${[["cut", "With the laser"], ["mill", "With the mill"]].map(([v, label]) => `<button data-kit="with" data-id="${esc(m.id)}" data-v="${v}" aria-pressed="${by === v}">${label}</button>`).join("")}</div>` : "";
      return `<div><p class="chip"><i class="dot" style="background:${colourOf(m.colour)}"></i>${esc(m.sheet)}</p><p class="small ${all.length ? "muted" : "hot"}">${all.length ? knows.length ? `${name(knows.map(({ s }) => esc(s.name)))} knows how to ${mill ? "mill" : "cut"} it` : mill ? `You are asked which tools ${esc(all[0].s.name)} has for it, and how fast they go` : `You are asked how strong and how fast ${esc(all[0].s.name)} cuts it` : `There is no ${mill ? "mill" : "laser cutter"} here, so these parts are left out`}</p>${either}<p class="muted small">For ${name(using(m).map((p) => `${p.count > 1 ? `${p.count} × ` : ""}${esc(p.name)}`))}</p></div>`;
    }
    /** What each kind of machine here makes of it. */
    const split = () => { const by = (what) => madeOf(true).filter((p) => maker(p.material) === what); return { print: printers().length ? madeOf(false) : [], cut: lasers().length ? by("cut") : [], mill: mills().length ? by("mill") : [] }; };
    const able = () => Object.values(split()).flat().length;
    function render() {
      if (!root.isConnected) { shown = null; return; }
      const hardware = Object.values(kit.hardware), yes = (on, what, label) => `<button class="side" role="switch" aria-checked="${on}" aria-label="${label}" data-kit="${what}">${on ? "On" : "Off"}</button>`;
      const pieces = Object.values(kit.parts).reduce((n, p) => n + p.count, 0) * made.copies;
      refit(body, `<div class="top"><h3 class="big" style="margin:0">${esc(kit.name)}</h3><button class="side" data-kit="leave">Cancel</button></div>
        ${kit.about || kit.by ? `<p class="muted small">${esc([kit.about, kit.by && `By ${kit.by}`, kit.licence].filter(Boolean).join(" · "))}</p>` : ""}
        ${kit.steps.length ? `<button class="look" data-kit="book" aria-label="Look at the instructions"><canvas data-keep></canvas><span>Instructions</span></button>` : ""}
        <div class="group"><div class="row"><div class="grow"><p>How many</p><p class="muted small">Each one is whole before the next is begun</p></div>${stepper(made.copies, "kit-copies").replaceAll("data-act", "data-kit")}</div></div>
        ${filaments.length ? `<h2>Printed</h2><div class="group">${filaments.map(filamentRow).join("")}
          <div class="row"><div class="grow"><p>Ask for filament that is not on</p><p class="muted small">${made.asks ? "Printers that can use it ask you to put it on" : "Only printers that have it on make these parts"}</p></div>${yes(made.asks, "asks", "Ask for filament that is not on")}</div>
          <div class="row"><div class="grow"><p>Several parts on a bed</p><p class="muted small">${made.together ? "Fewer beds to clear. If one goes wrong, all that is on it is made again" : "Each part is a print of its own, so that all printers work at once"}</p></div>${yes(made.together, "together", "Several parts on a bed")}</div></div>` : ""}
        ${sheets.length ? `<h2>${sheets.some((m) => m.stock) ? "Cut and milled" : "Cut from sheets"}</h2><div class="group">${sheets.map(sheetRow).join("")}</div>` : ""}
        ${hardware.length || kit.tools.length ? `<h2>Not made here</h2><div class="group">${hardware.map((h) => `<div class="row"><div class="grow">${esc(h.name)}</div><span class="muted">${h.count * made.copies}</span></div>`).join("")}${kit.tools.length ? `<div><p class="muted small">To build it: ${kit.tools.map(esc).join(", ")}</p></div>` : ""}</div>` : ""}`);
      const { busy } = made;
      refit(foot.firstElementChild, `${made.problem ? `<div class="needs bad" style="margin:0 0 .7rem"><p class="small" role="alert">${esc(made.problem)}</p></div>` : ""}${busy ? `<div class="row"><div class="grow"><p>${esc(busy.words)}</p><div class="bar"><i style="width:${Math.round(100 * busy.part)}%"></i></div></div><button class="side" data-kit="stop">Stop</button></div>`
        : `<button class="main" data-kit="make" ${able() ? "" : "disabled"}>${able() ? `Make ${made.copies > 1 ? `${made.copies} · ` : ""}${many(pieces, "part")}` : "No machine here can make this"}</button>`}`);
      const canvas = body.querySelector("canvas[data-keep]");
      if (canvas && !canvas.dataset.drawn) { canvas.dataset.drawn = "true"; draws.drawWhole(canvas, kit).catch(() => {}); }
    }
    const again = () => { const canvas = body.querySelector("canvas[data-keep]"); if (canvas) draws.drawWhole(canvas, kit).catch(() => {}); };
    shown = render;
    away = leave;
    function leave() { root.remove(); shown = away = null; stopAll(); document.removeEventListener("keydown", keys); removeEventListener("resize", again); }
    const stopAll = () => { for (const what of ["print", "cut", "mill"]) stopJobs(what); };
    const keys = (e) => { if (e.key === "Escape" && !sheet && !document.getElementById("book")) leave(); };

    async function make() {
      made.problem = ""; made.changes = null;
      const some = split(), { print: prints, cut: cuts, mill: milled } = some;
      if (!shop.slicer) throw new Error("This device takes G-code, not models");
      if (prints.length && !hasSlicer(make0) || milled.length && !hasSlicer(make0, "mill") || cuts.length && !hasSlicer(make0, "cut")) return;
      const run = made.run = {}, going = () => made.run === run && root.isConnected, parts = { print: 0, cut: 0, mill: 0 };
      const stands = () => { if (going()) { made.busy = { part: 0.92 * Object.keys(parts).reduce((sum, k) => sum + parts[k] * some[k].length, 0) / able(), words: "Slicing, and sending it to the machines" }; render(); } };
      stands();
      const jobsOf = async (some, on) => {
        const files = [...new Set(some.map((p) => p.file))], models = await Promise.all(files.map(async (f) => (on.stl && /\.3mf$/i.test(f) ? { name: f.split("/").pop().replace(/3mf$/i, "stl"), data: asStl(await threeMf(await kit.data(f))) } : { name: f.split("/").pop(), data: await kit.data(f) })));
        return { models, jobs: some.map((p) => ({ id: p.id, name: p.name, model: files.indexOf(p.file), count: p.count, turn: p.turn, settings: on.stl && p.settings.does ? { does: Object.fromEntries(Object.entries(p.settings.does).map(([k, v]) => [k, v === "mark" ? ["mark", 0.5] : v])) } : p.settings, on: on(p.material), ...(made.together || p.material.sheet ? { with: p.material.id } : {}) })) };
      };
      try {
        const results = await Promise.all([
          prints.length && jobsOf(prints, (m) => chosenFor(m, made.asks).map(({ i, kind }) => ({ machine: i, kind }))).then((jobs) => runJobs("print", jobs, (part) => { parts.print = part; stands(); })),
          milled.length && jobsOf(milled, Object.assign((m) => mills().map(({ i }) => ({ machine: i, stock: m.title, thick: m.thick, size: m.size })), { stl: true })).then((jobs) => runJobs("mill", jobs, (part) => { parts.mill = part; stands(); })),
          cuts.length && jobsOf(cuts, (m) => lasers().map(({ i }) => ({ machine: i, sheet: m.sheet, size: m.size }))).then((jobs) => runJobs("cut", jobs, (part) => { parts.cut = part; stands(); })),
        ]);
        if (!going()) return;
        const all = results.filter(Boolean), done = all.flatMap((r) => r.parts), left = all.flatMap((r) => r.left);
        const lost = Object.values(kit.parts).filter((p) => !done.some((d) => d.holds.some((h) => h.job === p.id)));
        const nowhere = lost.filter((p) => Object.values(some).some((list) => list.includes(p)));
        if (!done.length) throw new Error(whyNot(nowhere, left) || "No machine here can make any of it");
        // Something that nobody saw coming: a person says whether the rest is worth making. What they left out themselves they know of.
        if (nowhere.some((p) => left.find((l) => l.job === p.id)?.why !== "left out") && !made.without) { made.without = true; made.busy = null; made.problem = `${whyNot(nowhere, left)} Press Make again to make the rest.`; render(); return; }
        made.busy = { part: 0.95, words: "Putting it in the queue" }; render();
        // Its own file goes with it, for the instructions. If there is no room for that, the parts are made all the same.
        let book = 0;
        try { book = await putFile(`${kit.name}.assembly`, bytes, () => {}, going, [], true); if (!going()) return; await ask("endFile", { file: book }); } catch (e) { if (!(e instanceof Refused)) throw e; book = 0; }
        await putPackage({ name: kit.name, copies: made.copies, book, parts: done.map((d) => {
          const { material: m } = kit.parts[d.holds[0].job];
          return { name: d.name, copies: d.copies, files: d.files, pieces: d.holds.map(({ job, count }) => ({ part: job, count })), wish: m.sheet ? {} : { any: m.any, near: m.near, asLoaded: !made.asks } };
        }) });
        leave();
        toast(book ? `${kit.name} is in the queue` : `${kit.name} is in the queue. There was no room to keep its instructions here: keep the file`);
        await look();
      } catch (e) {
        if (!going()) return;
        stopAll();
        made.busy = null; made.problem = e instanceof Refused ? REFUSAL[e.message] || e.message : e.message;
        render();
        if (e.isOld) { toast("The slicer here is from before assemblies. Update it first"); aboutSlicer(); }
      }
    }
    const make0 = () => { make().catch((e) => { made.busy = null; made.problem = e.message; render(); }); };
    /** Why some parts cannot be made, by the first reason of each. */
    const whyNot = (some, left) => some.map((p) => { const why = left.find((l) => l.job === p.id)?.why; return `${p.name}: ${why === "size" ? "it is too large for every machine here" : why === "left out" ? "it is left out" : why ? why.replace(/\.$/, "").replace(/^(does|gets) /, "the printer $1 ") : "no machine here can make it"}.`; }).join(" ");

    root.addEventListener("click", (e) => {
      const b = e.target.closest("[data-kit]"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      if (d.kit === "leave") return leave();
      if (d.kit === "book") return void draws.open(kit);
      if (d.kit === "stop") { made.run = null; stopAll(); made.busy = null; return render(); }
      if (made.busy) return;
      if (d.kit === "make") return make0();
      made.without = false; made.problem = "";
      if (d.kit === "kit-copies") made.copies = Math.max(1, Math.min(250, made.copies + +d.by));
      if (d.kit === "asks") made.asks = !made.asks;
      if (d.kit === "together") made.together = !made.together;
      if (d.kit === "with") made.with[d.id] = d.v;
      if (d.kit === "change") made.changes = made.changes === d.id ? null : d.id;
      if (d.kit === "take") { const m = kit.materials[d.id]; m.said ||= { any: m.any }; const own = m.said.any.find((o) => materialName(o) === materialName({ kind: d.kind, colour: d.colour, finish: d.finish })); m.any = own ? m.said.any : [{ kind: d.kind, colour: d.colour, finish: d.finish }]; for (const p of using(m)) p.colour = d.colour || m.colour; }
      render();
    });
    document.addEventListener("keydown", keys);
    addEventListener("resize", again);
    render();
  }

  // ------------------------------------------------------- once it is made

  const books = new Map(); // What was read already, by its file.
  /** The instructions of a package in the queue: for one of several the same, if that is said. */
  async function build(id, set) {
    const pack = shop.packages.find((p) => p.id === id), file = pack && shop.files.find((f) => f.id === pack.book);
    if (!file) throw new Error("Its instructions are not here");
    if (!books.has(file.id)) {
      toast("Opening the instructions…");
      const bytes = new Uint8Array(file.len), size = 32 * 1024;
      // It may be on another device of the group.
      for (let n = 0; !shop.files.find((f) => f.id === file.id)?.here; n += 1) {
        if (n > 40) throw new Error("No device that has them can be reached");
        if (n % 10 === 0 && file.id < PER_DEVICE) await askHere("fetchFile", file.id);
        await pause(500); await look();
      }
      for (let at = 0; at < bytes.length;) { const { data } = await ask("readFile", { file: file.id, at }); if (!data.length) throw new Error("The SD card cannot be read"); bytes.set(data, at); at += data.length; if (data.length < size && at < bytes.length) continue; }
      books.set(file.id, await read(bytes));
      if (books.size > 3) books.delete(books.keys().next().value);
    }
    $("toast").classList.remove("on");
    const kit = books.get(file.id);
    const stands = (part) => {
      const now = shop.packages.find((p) => p.id === id);
      if (!now) return null;
      const of = now.parts.flatMap((p) => p.pieces.filter((x) => x.part === part).map((x) => [p, x.count]));
      if (!of.length) return { made: 0, of: kit.parts[part].count, words: "not made here" };
      const k = set ?? 0, sum = (f) => of.reduce((n, [p, count]) => n + f(p) * count, 0), all = sum((p) => p.copies), there = sum((p) => Math.min(p.sets[k] || 0, p.copies)), coming = sum((p) => p.taking.filter((t) => t === k).length);
      return { made: there, of: all, words: there >= all ? "made" : `${there} of ${all} made${coming ? `, ${coming} on the way` : ""}` };
    };
    (await script("book.js", "hsBook")).open(kit, { stands, title: pack.copies > 1 ? `no. ${(set ?? 0) + 1} of ${pack.copies}` : "" });
  }

  return { open, build, read, unzip, threeMf, asStl, triangulate, areaOf, serves, redraw: () => shown?.() };
})();
