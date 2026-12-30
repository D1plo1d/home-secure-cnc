// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Reads a 3MF file with all that it says of colours: which parts a thing has and which filament each is of
// (PrusaSlicer, Bambu Studio, OrcaSlicer, Cura), what is painted on them, colours that change at a height, and the
// colours of the format itself. Cura's engine makes one model of all that, without a word of it.
//
// How paint is written down follows `TriangleSelector` in PrusaSlicer, and the names in the files are those of
// `Format/3mf.cpp` there and `Format/bbs_3mf.cpp` in Bambu Studio (AGPL-3.0).

/** The files in a ZIP, unpacked when they are asked for: `{ names, read(name) }`. */
function zipOf(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length), damaged = () => new Error("The file is damaged.");
  let end = bytes.length - 22;
  for (const least = Math.max(0, end - 66000); end >= least && view.getUint32(end, true) !== 0x06054b50;) end -= 1;
  if (end < 0 || view.getUint32(end, true) !== 0x06054b50) throw damaged();
  // What has no room in the old fields is all ones there, and is said elsewhere (ZIP64), also in small files.
  const long = (at) => Number(view.getBigUint64(at, true)), FULL = 0xffffffff;
  const entries = new Map();
  let count = view.getUint16(end + 10, true), start = view.getUint32(end + 16, true);
  if ((start === FULL || count === 0xffff) && end >= 20 && view.getUint32(end - 20, true) === 0x07064b50) {
    const more = long(end - 12);
    if (more + 56 > bytes.length) throw damaged();
    [count, start] = [long(more + 32), long(more + 48)];
  }
  for (let n = count, at = start; n; n -= 1) {
    if (at + 46 > bytes.length || view.getUint32(at, true) !== 0x02014b50) throw damaged();
    const [name, extra, note] = [28, 30, 32].map((k) => view.getUint16(at + k, true));
    const e = { how: view.getUint16(at + 10, true), size: view.getUint32(at + 20, true), at: view.getUint32(at + 42, true) };
    for (let x = at + 46 + name, last = x + extra; x + 4 <= last; x += 4 + view.getUint16(x + 2, true)) {
      if (view.getUint16(x, true) !== 1) continue;
      let k = x + 4;
      if (view.getUint32(at + 24, true) === FULL) k += 8;
      if (e.size === FULL) { e.size = long(k); k += 8; }
      if (e.at === FULL) e.at = long(k);
    }
    entries.set(new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + name)).replace(/^\//, ""), e);
    at += 46 + name + extra + note;
  }
  return {
    names: [...entries.keys()],
    async read(name) {
      const e = entries.get(name);
      if (!e) return "";
      const from = e.at + 30 + view.getUint16(e.at + 26, true) + view.getUint16(e.at + 28, true), data = bytes.subarray(from, from + e.size);
      if (e.how !== 0 && e.how !== 8) throw damaged();
      const whole = e.how ? await new Response(new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw"))).arrayBuffer() : data;
      return new TextDecoder().decode(whole);
    },
  };
}

/** Calls `on(name, tag, ends, after)` for each tag of some XML, without the name's prefix. `tag` is all that is between the brackets, `after` what follows a metadata. */
function eachTag(xml, on) {
  for (let at = xml.indexOf("<"); at >= 0; at = xml.indexOf("<", at)) {
    if (xml.startsWith("<!--", at)) { at = xml.indexOf("-->", at); if (at < 0) return; continue; }
    let end = xml.indexOf(">", at);
    if (end < 0) return;
    // A name may have one in it.
    while ((xml.slice(at, end).split('"').length & 1) === 0) { const next = xml.indexOf(">", end + 1); if (next < 0) break; end = next; }
    const ends = xml[at + 1] === "/", tag = xml.slice(at + (ends ? 2 : 1), end), name = /^[^\s/]*/.exec(tag)[0];
    on(name.slice(name.indexOf(":") + 1), tag, ends, name === "metadata" ? xml.slice(end + 1, end + 100) : "");
    if (!ends && tag.endsWith("/")) on(name.slice(name.indexOf(":") + 1), "", true);
    at = end + 1;
  }
}
const ENTITIES = { lt: "<", gt: ">", amp: "&", quot: '"', apos: "'" };
const plainText = (s) => s?.replace(/&(#x?)?(\w+);/g, (all, number, name) => (number ? String.fromCodePoint(parseInt(name, number === "#x" ? 16 : 10) || 32) : ENTITIES[name] ?? all));
/** An attribute of a tag, whatever its prefix. */
const attribute = (tag, name) => { const m = new RegExp(`\\s(?:[\\w.-]+:)?${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`).exec(tag); return m ? plainText(m[1] ?? m[2]) : undefined; };
/** The same for the many tags of a mesh, which have to be quick. */
const numberIn = (tag, name) => { const at = tag.indexOf(name); return at < 0 ? NaN : parseFloat(tag.slice(at + name.length, tag.indexOf('"', at + name.length))); };
const colourIn = (hex) => (/^#[0-9a-f]{6}/i.test(hex ?? "") ? hex.slice(0, 7).toLowerCase() : "");

const SAME = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
/** Points are rows here, in front of the matrix. */
const matrixOf = (text) => { const m = text?.trim().split(/\s+/).map(Number); return m?.length === 12 && m.every(Number.isFinite) ? m : SAME; };
const moved = (m, x, y, z) => [0, 1, 2].map((c) => x * m[c] + y * m[3 + c] + z * m[6 + c] + m[9 + c]);
/** First `a`, then `b`. */
const bothOf = (a, b) => [0, 3, 6, 9].flatMap((r) => { const [x, y, z] = a.slice(r, r + 3); return r === 9 ? moved(b, x, y, z) : moved([...b.slice(0, 9), 0, 0, 0], x, y, z); });
const UNITS = { micron: 0.001, millimeter: 1, centimeter: 10, inch: 25.4, foot: 304.8, meter: 1000 };

/** What else is painted on triangles, by both programs' names. */
const PAINTED = [["held", ["custom_supports", "paint_supports"]], ["seamed", ["custom_seam", "paint_seam"]]];
/** One `.model`: its objects, what is to be built, and its colours by group. */
function modelOf(xml) {
  const doc = { objects: new Map(), items: [], colours: new Map(), unit: 1, by: /<metadata name="Application">([^<]*)/.exec(xml.slice(0, 5000))?.[1] };
  let object = null, group = null;
  eachTag(xml, (name, tag, ends, after) => {
    if (ends) { if (name === "object") object = null; if (name === "colorgroup" || name === "basematerials") group = null; return; }
    switch (name) {
      case "vertex": object?.points.push(numberIn(tag, ' x="'), numberIn(tag, ' y="'), numberIn(tag, ' z="')); break;
      case "triangle": {
        if (!object) break;
        const n = object.corners.length / 3;
        object.corners.push(numberIn(tag, ' v1="'), numberIn(tag, ' v2="'), numberIn(tag, ' v3="'));
        if (tag.length < 40 && !tag.includes("p")) break;
        // Where supports are wanted or not, and seams.
        for (const [kind, names] of PAINTED) { const code = attribute(tag, names[0]) ?? attribute(tag, names[1]); if (code) object[kind].set(n, code); }
        const paint = attribute(tag, "paint_color") ?? attribute(tag, "mmu_segmentation"), p = attribute(tag, "p1");
        if (paint) { object.paint.set(n, paint); object.isPrusa ||= tag.includes("mmu_segmentation"); }
        else if (p !== undefined) object.dyed.set(n, [attribute(tag, "pid") ?? object.pid, +p]);
        break;
      }
      case "object":
        object = { name: attribute(tag, "name"), type: attribute(tag, "type") ?? "model", pid: attribute(tag, "pid"), index: +(attribute(tag, "pindex") ?? 0), points: [], corners: [], paint: new Map(), held: new Map(), seamed: new Map(), dyed: new Map(), parts: [], said: {} };
        doc.objects.set(attribute(tag, "id"), object);
        break;
      case "component": object?.parts.push({ id: attribute(tag, "objectid"), path: attribute(tag, "path")?.replace(/^\//, ""), at: matrixOf(attribute(tag, "transform")) }); break;
      case "item": if (attribute(tag, "printable") !== "0") doc.items.push({ id: attribute(tag, "objectid"), path: attribute(tag, "path")?.replace(/^\//, ""), at: matrixOf(attribute(tag, "transform")) }); break;
      case "colorgroup": case "basematerials": doc.colours.set(attribute(tag, "id"), group = []); break;
      case "color": group?.push({ colour: colourIn(attribute(tag, "color")) }); break;
      case "base": group?.push({ colour: colourIn(attribute(tag, "displaycolor")), called: attribute(tag, "name") }); break;
      case "model": doc.unit = UNITS[attribute(tag, "unit")] ?? 1; break;
      case "metadata":
        // Cura's own, whose first one is number 0.
        if (object && attribute(tag, "name") === "cura:extruder_nr") object.cura = parseInt(after, 10);
        else if (object && attribute(tag, "name")?.startsWith("cura:")) object.said[attribute(tag, "name").slice(5)] = plainText(after.slice(0, Math.max(0, after.indexOf("<"))).trim());
        break;
    }
  });
  return doc;
}

/** What PrusaSlicer or Bambu Studio say of each object and its parts: `{ objects, plates }`. */
function partsOf(xml) {
  const objects = new Map(), plates = new Map();
  let object = null, part = null, plate = null;
  eachTag(xml, (name, tag, ends) => {
    if (ends) { if (name === "object") object = null; if (name === "volume" || name === "part") part = null; if (name === "plate") plate = null; return; }
    if (name === "object") objects.set(attribute(tag, "id"), object = { parts: [], said: {} });
    else if (name === "volume" || name === "part") object?.parts.push(part = { id: attribute(tag, "id"), first: attribute(tag, "firstid"), last: attribute(tag, "lastid"), type: attribute(tag, "subtype"), said: {} });
    else if (name === "plate") plate = { objects: [] };
    else if (name === "metadata") {
      const [key, value] = [attribute(tag, "key"), attribute(tag, "value")];
      if (plate) { if (key === "plater_id") plates.set(value, plate); if (key === "object_id") plate.objects.push(value); }
      else if (part) { if (key === "volume_type") part.type = value; else if (["name", "extruder"].includes(key)) part[key] = value; else part.said[key] = value; }
      else if (object) { if (["name", "extruder"].includes(key)) object[key] = value; else object.said[key] = value; }
    }
  });
  return { objects, plates };
}
/** What Cura calls an object that is there for others. */
const PURPOSES_OF_CURA = { infill_mesh: "fill", cutting_mesh: "change", support_mesh: "support", anti_overhang_mesh: "block" };
/** What such a part is for, by both programs' names. Nothing: it is printed. */
const PURPOSES = { ParameterModifier: "change", modifier_part: "change", SupportBlocker: "block", support_blocker: "block", SupportEnforcer: "none", support_enforcer: "none", NegativeVolume: "hole", negative_part: "hole" };

/**
 * A triangle's paint as pieces of it: `{ state, corners }`, with each corner as how much of the first, second and third
 * corner of the whole is in it. State 0 is what is not painted, and the others are filaments, from 1.
 */
function piecesOf(code, isPrusa) {
  let at = code.length;
  const out = [], next = () => { at -= 1; const v = at < 0 ? NaN : parseInt(code[at], 16); if (Number.isNaN(v)) throw new Error("The paint is damaged."); return v; };
  const half = (a, b) => a.map((v, k) => (v + b[k]) / 2);
  const read = (corners, depth) => {
    const one = next(), sides = one & 3;
    if (depth > 40) throw new Error("The paint is damaged.");
    if (!sides) {
      let state = one >> 2;
      if (state === 3) {
        // More than two have more to say, and both programs do that in their own way.
        let more = next();
        if (isPrusa && more === 14) { more = next(); state = 17 + (more | next() << 4); }
        else { while (!isPrusa && more === 15) { state += 15; more = next(); } state += more; }
      }
      out.push({ state, corners });
      return;
    }
    const first = sides === 3 ? 0 : (one >> 2) % 3, [a, b, c] = [0, 1, 2].map((k) => corners[(first + k) % 3]);
    let children;
    if (sides === 1) { const bc = half(b, c); children = [[a, b, bc], [bc, c, a]]; }
    else if (sides === 2) { const [ab, ac] = [half(a, b), half(a, c)]; children = [[a, ab, ac], [ab, b, ac], [b, c, ac]]; }
    else { const [ab, bc, ca] = [half(a, b), half(b, c), half(c, a)]; children = [[a, ab, ca], [ab, b, bc], [bc, c, ca], [ab, bc, ca]]; }
    // They come from the last to the first.
    for (const child of children.reverse()) read(child, depth + 1);
  };
  read([[1, 0, 0], [0, 1, 0], [0, 0, 1]], 0);
  return out;
}
const areaOf = (t, i) => { const [a, b] = [3, 6].map((k) => [0, 1, 2].map((c) => t[i + k + c] - t[i + c])); return Math.hypot(a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]) / 2; };
const shareOf = ([a, b, c]) => Math.abs((b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]));
const boxOf = (t) => { const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity]; for (let i = 0; i < t.length; i += 1) { const k = i % 3; if (t[i] < low[k]) low[k] = t[i]; if (t[i] > high[k]) high[k] = t[i]; } return [low, high]; };
const aroundAll = (boxes) => [[0, 1, 2].map((k) => Math.min(...boxes.map((b) => b[0][k]))), [0, 1, 2].map((k) => Math.max(...boxes.map((b) => b[1][k])))];
/** The triangles of a box. */
const blockOf = ([low, high]) => { const p = (i) => [0, 1, 2].map((k) => (i >> k & 1 ? high : low)[k]); return Float32Array.from([[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].flatMap(([a, b, c, d]) => [a, b, c, a, c, d]).flatMap(p)); };

/**
 * Reads a file: `{ things, filaments, left, said }`.
 *
 * `filaments` are those that something is printed with: `{ colour, kind }`, empty where the file does not say.
 * A thing is what stays together: `{ name, parts, like }`, with `like` the number of an earlier one that is the same.
 * A part is `{ name, triangles, filament, role, paint }`: millimetres as they are in the file, the number of a filament,
 * nothing if it is printed, `change` if it only changes the filament within it or `block` if there are no supports in
 * it, and which triangles are painted: a map from their number to their pieces (`piecesOf`), whose states are numbers
 * of filaments too, or -1. In the same way `held` has where supports are wanted (1) or not (2), and `seamed` where seams are.
 * A thing may have `layers`, how thick its layers are by the height (`heights.js`), and `pauses`: `[{ z, note }]`, with how high
 * it is then. `left` are sentences on what is not taken over. A part's own settings are in its `said`, by the
 * names of the slicer that wrote them; one that is there only for them has `isOnlySaid`. What the file says of settings for
 * all of it is `{ form, by, printer, said, other, changed, codes, lost }`, for `given3mf`, or null.
 */
async function read3mf(bytes) {
  const zip = zipOf(bytes), docs = new Map();
  const rels = await zip.read("_rels/.rels");
  let main = zip.names.find((n) => /^3D\/[^/]+\.model$/i.test(n)) ?? zip.names.find((n) => /\.model$/i.test(n));
  eachTag(rels, (name, tag) => { if (name === "Relationship" && /3dmodel$/.test(attribute(tag, "Type") ?? "")) { const to = attribute(tag, "Target")?.replace(/^\//, ""); if (zip.names.includes(to)) main = to; } });
  if (!main) throw new Error("It holds no model.");
  const doc = async (name) => { if (!docs.has(name)) docs.set(name, modelOf(await zip.read(name))); return docs.get(name); };
  const top = await doc(main);

  // Which filaments there are, and which part has which.
  const filaments = [], left = new Set();
  let settings = partsOf(await zip.read("Metadata/model_settings.config")), thick = 0.2, all = null;
  const isBambu = settings.objects.size > 0, listed = (list, kinds) => list.forEach((c, k) => { filaments[k] = { colour: colourIn(c), kind: (/^[A-Z]+/.exec((kinds[k] ?? "").toUpperCase()) ?? [""])[0] }; });
  if (isBambu) {
    try { all = JSON.parse(await zip.read("Metadata/project_settings.config")); listed(all.filament_colour ?? [], all.filament_type ?? []); thick = parseFloat(all.layer_height) || thick; } catch { /* There is none, or it says nothing. */ }
  } else {
    settings = partsOf(await zip.read("Metadata/Slic3r_PE_model.config"));
    const said = all = Object.fromEntries((await zip.read("Metadata/Slic3r_PE.config")).split("\n").map((l) => /^;\s*(\w+)\s*=\s*(.*?)\s*$/.exec(l)).filter(Boolean).map((m) => [m[1], m[2]])), list = (key) => (said[key] ? said[key].split(";") : []).map((v) => v.replace(/^"|"$/g, ""));
    // An extruder's own colour counts before that of its filament.
    listed(list("filament_colour").map((c, k) => colourIn(list("extruder_colour")[k]) || c), list("filament_type"));
    thick = parseFloat(said.layer_height) || thick;
  }
  const numbered = (n) => { const k = n - 1; if (!(k >= 0 && k < 255)) return 0; while (filaments.length <= k) filaments.push({ colour: "", kind: "" }); return k; };
  const own = new Map(); // The format's own colours, by what they are.
  const byColour = (file, pid, index) => {
    const c = file.colours.get(pid)?.[index];
    if (!c?.colour) return null;
    const key = `${c.colour} ${c.called ?? ""}`;
    if (!own.has(key)) own.set(key, filaments.push({ colour: c.colour, kind: (/\b(PLA|PETG|ABS|ASA|TPU|PA|PC|PVA|HIPS)\b/.exec((c.called ?? "").toUpperCase()) ?? [""])[0] }) - 1);
    return own.get(key);
  };

  // Everything that is to be built, piece by piece, where it belongs.
  const isSaid = settings.objects.size > 0, lost = new Set();
  const builds = [];
  for (const item of top.items) {
    const about = settings.objects.get(item.id), parts = [], name = about?.name;
    const walk = async (path, id, at, depth, part) => {
      const file = await doc(path), o = file.objects.get(id);
      if (!o || depth > 20 || o.type !== "model") return;
      for (const p of o.parts) await walk(p.path ?? path, p.id, bothOf(p.at, at), depth + 1, about?.parts.find((x) => x.id === p.id && x.first === undefined) ?? part);
      const count = o.corners.length / 3;
      if (!count) return;
      const slices = about?.parts.filter((p) => p.first !== undefined) ?? [];
      for (const s of slices.length ? slices : [{ ...part, first: 0, last: count - 1 }]) {
        const role = PURPOSES[s.type] ?? Object.entries(PURPOSES_OF_CURA).find(([key]) => o.said[key] === "True")?.[1] ?? "", own = { ...about?.said, ...s.said, ...Object.fromEntries(Object.entries(o.said).filter(([key]) => !(key in PURPOSES_OF_CURA) && !/^(print_order|drop_to_buildplate|extruder_nr)$/.test(key))) }, said = parseInt(s.extruder ?? 0, 10) || parseInt(about?.extruder ?? 0, 10);
        if (/enforcer$/i.test(s.type ?? "")) lost.add("Blocks that supports are wanted in");
        if (role === "hole") left.add("Parts that make holes are left out: Cura knows none.");
        // One that changes no filament may still change settings.
        const isOnlySaid = role === "fill" || (role === "change" && !(parseInt(s.extruder ?? 0, 10) > 0 || o.cura >= 0));
        if (role === "none" || role === "hole" || (isOnlySaid && !Object.keys(own).some((key) => !/^(matrix|source_|mesh)/.test(key)))) continue;
        const [first, last] = [Math.max(0, +s.first), Math.min(count - 1, +s.last)];
        const base = said > 0 ? numbered(said) : isSaid ? numbered(1) : o.cura >= 0 ? numbered(o.cura + 1) : byColour(file, o.pid, o.index);
        const triangles = new Float32Array(Math.max(0, last - first + 1) * 9), paint = new Map(), marks = { held: new Map(), seamed: new Map() }, turned = det(at) < 0;
        let n = 0;
        for (let i = first; i <= last; i += 1) {
          const c = [0, 1, 2].map((k) => o.corners[3 * i + k]);
          if (!c.every((v) => v >= 0 && 3 * v + 2 < o.points.length)) continue;
          // One that is mirrored would be inside out.
          const order = turned ? [0, 2, 1] : [0, 1, 2];
          order.forEach((k, j) => triangles.set(moved(at, o.points[3 * c[k]], o.points[3 * c[k] + 1], o.points[3 * c[k] + 2]).map((v) => v * top.unit), 9 * n + 3 * j));
          if (!role) for (const [kind] of PAINTED) if (o[kind].has(i)) marks[kind].set(n, piecesOf(o[kind].get(i), true).map((p) => ({ state: p.state, corners: p.corners.map((v) => order.map((k) => v[k])) })));
          let pieces;
          if (o.paint.has(i) && !role) pieces = piecesOf(o.paint.get(i), o.isPrusa).map((p) => ({ state: p.state ? numbered(p.state) : -1, corners: p.corners.map((v) => order.map((k) => v[k])) }));
          else if (!said && !isSaid && o.dyed.has(i) && !role) { const f = byColour(file, ...o.dyed.get(i)); if (f !== null && f !== base) pieces = [{ state: f, corners: [[1, 0, 0], [0, 1, 0], [0, 0, 1]] }]; }
          if (pieces?.some((p) => p.state >= 0 && p.state !== base)) paint.set(n, pieces);
          n += 1;
        }
        if (n) parts.push({ name: s.name ?? o.name ?? name ?? "", triangles: triangles.subarray(0, 9 * n), filament: base, role, paint, ...marks, said: own, ...(isOnlySaid ? { isOnlySaid } : {}) });
      }
    };
    await walk(item.path ?? main, item.id, item.at, 0, undefined);
    settle(parts);
    if (parts.some((p) => !p.role)) builds.push({ item, name: name ?? (await doc(item.path ?? main)).objects.get(item.id)?.name ?? "", parts });
  }
  /** A part that only changes settings is of the filament of what it lies in, and has what that has unless it says otherwise. */
  function settle(parts) {
    for (const p of parts.filter((x) => x.isOnlySaid && !x.isSettled)) {
      p.isSettled = true;
      const box = boxOf(p.triangles), in_ = parts.filter((x) => { const b = x.role ? null : boxOf(x.triangles); return b && [0, 1, 2].every((k) => b[0][k] < box[1][k] && box[0][k] < b[1][k]); });
      if (!in_.length || new Set(in_.map((x) => x.filament)).size > 1 || in_.some((x) => x.paint.size)) { if (in_.length) lost.add("Settings for a block in it that lies in several colours"); p.isOut = true; continue; }
      p.filament = in_[0].filament;
      if (in_.length === 1) p.said = { ...in_[0].said, ...p.said };
    }
    for (let i = parts.length - 1; i >= 0; i -= 1) if (parts[i].isOut) parts.splice(i, 1);
  }
  if (!builds.length) throw new Error("There is no solid in this file.");

  // Where the filament changes with the height: one print head that prints all of a layer with one.
  const changes = [], pauses = [];
  const byHeight = await zip.read(isBambu ? "Metadata/custom_gcode_per_layer.xml" : "Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml");
  let plate = null, list = [], first = true, hasCodes = false;
  eachTag(byHeight, (name, tag, ends) => {
    if (name === "plate" || name === "custom_gcodes_per_print_z") { if (!ends) { list = []; plate = null; } return; }
    if (ends) return;
    if (name === "plate_info") plate = attribute(tag, "id");
    if (name === "layer" || name === "code") {
      const type = attribute(tag, "type");
      if (type === "1") pauses.push({ plate, z: parseFloat(attribute(tag, "top_z") ?? attribute(tag, "print_z")), note: attribute(tag, "extra") ?? "" });
      if (type === "3" || type === "4") hasCodes = true;
    }
    if (name === "layer" || name === "code") list.push({ z: parseFloat(attribute(tag, "top_z") ?? attribute(tag, "print_z")), type: attribute(tag, "type"), extruder: +attribute(tag, "extruder"), colour: colourIn(attribute(tag, "color")) });
    if (name === "mode") { if (list.length && attribute(tag, "value") !== "MultiExtruder" && (isBambu || first)) changes.push({ plate, list }); first = false; }
  });
  for (const { plate: on, list: all } of changes) {
    const here = settings.plates.get(on)?.objects, bands = [];
    for (const { z, type, extruder, colour } of all.sort((a, b) => a.z - b.z)) {
      // 0 is a change of colour, which has no number of its own, and 2 one to another extruder.
      if (!(z > 0) || (type !== "0" && type !== "2")) continue;
      const base = builds[0].parts[0].filament ?? 0;
      let k = type === "2" ? numbered(extruder || 1) : filaments.findIndex((f) => f.colour === colour);
      if (k < 0) k = filaments.push({ colour, kind: filaments[base]?.kind ?? "" }) - 1;
      bands.push({ from: z - thick, filament: k });
    }
    for (const b of builds) {
      if (!bands.length || (here && !here.includes(b.item.id))) continue;
      const [low, high] = aroundAll(b.parts.filter((p) => !p.role).map((p) => boxOf(p.triangles)));
      bands.forEach((band, i) => {
        const [from, to] = [band.from, bands[i + 1]?.from ?? high[2] + 1];
        if (from < high[2] && to > from) b.parts.push({ name: "", role: "change", filament: band.filament, paint: new Map(), triangles: blockOf([[low[0] - 1, low[1] - 1, from], [high[0] + 1, high[1] + 1, Math.min(to, high[2] + 1)]]) });
      });
    }
  }

  // Layers that are not all as thick, and what counts only from one height to another. Objects have numbers in their order there.
  const numbers = [...new Set(top.items.map((item) => item.id))], usual = thick, share = (v) => (String(v).endsWith("%") ? parseFloat(v) * usual / 100 : parseFloat(v)), lowest1 = share((isBambu ? all?.initial_layer_print_height : all?.first_layer_height) ?? usual) || usual;
  const least = parseFloat(isBambu ? all?.min_layer_height?.[0] ?? all?.min_layer_height : all?.min_layer_height) || 0.07;
  const profiles = new Map((await zip.read(isBambu ? "Metadata/layer_heights_profile.txt" : "Metadata/Slic3r_PE_layer_heights_profile.txt")).split(/\r?\n/).map((l) => /^object_id=(\d+)\|(.+)$/.exec(l)).filter(Boolean).map((m) => [+m[1], m[2].split(";").map(Number)]).filter(([, l]) => l.length > 3 && l.length % 2 === 0 && l.every(Number.isFinite)));
  const ranges = new Map();
  let one = null, range = null;
  eachTag((await zip.read(isBambu ? "Metadata/layer_config_ranges.xml" : "Metadata/Prusa_Slicer_layer_config_ranges.xml")).replace(/<option\b([^>]*)>([^<]*)<\/option>/g, (_, more, v) => `<option${more} says="${v.replace(/"/g, "&quot;")}"/>`), (name, tag, ends) => {
    if (ends) return;
    if (name === "object") ranges.set(+attribute(tag, "id"), one = []);
    if (name === "range") one?.push(range = { from: parseFloat(attribute(tag, "min_z")), to: parseFloat(attribute(tag, "max_z")), said: {} });
    if (name === "option" && range) range.said[attribute(tag, "opt_key")] = attribute(tag, "says");
  });
  for (const b of builds) {
    const n = numbers.indexOf(b.item.id) + 1, bands = ranges.get(n) ?? [];
    if (profiles.has(n)) b.layers = { profile: profiles.get(n), least };
    else if (bands.some((r) => share(r.said.layer_height) > 0 && Math.abs(share(r.said.layer_height) - usual) > 1e-6)) b.layers = { profile: bandsOf(bands.map((r) => ({ ...r, layer: share(r.said.layer_height) || usual })), lowest1, usual), least };
    const [low, high] = aroundAll(b.parts.filter((p) => !p.role).map((p) => boxOf(p.triangles)));
    for (const { from, to, said: { layer_height, extruder, ...said } } of bands) {
      const triangles = blockOf([[low[0] - 1, low[1] - 1, from], [high[0] + 1, high[1] + 1, Math.min(to, high[2] + 1)]]);
      if (!(from < high[2] && to > from)) continue;
      if (+extruder > 0) b.parts.push({ name: "", role: "change", filament: numbered(+extruder), paint: new Map(), triangles });
      if (Object.keys(said).length) b.parts.push({ name: `${tidy(from)} to ${tidy(to)} mm`, role: "change", filament: null, paint: new Map(), triangles, said: { ...said }, isOnlySaid: true });
    }
    settle(b.parts);
    // They wait before a layer that begins where the one below ends.
    const here = settings.plates.size > 1 ? (p) => p.plate === null || settings.plates.get(p.plate)?.objects.includes(b.item.id) : () => true;
    b.pauses = pauses.filter((p) => p.z > 0 && here(p)).map(({ z, note }) => ({ z: z - (b.layers ? thickAt(b.layers.profile, z - least) : usual), note }));
  }

  // What touches belongs together, and so does everything if something would float by itself.
  const boxes = builds.map((b) => aroundAll(b.parts.filter((p) => !p.role).map((p) => boxOf(p.triangles)))), of = builds.map((_, i) => i);
  const root = (i) => (of[i] === i ? i : (of[i] = root(of[i])));
  for (let i = 0; i < builds.length; i += 1) for (let j = 0; j < i; j += 1) if ([0, 1, 2].every((k) => boxes[i][0][k] <= boxes[j][1][k] + 0.02 && boxes[j][0][k] <= boxes[i][1][k] + 0.02)) of[root(i)] = root(j);
  const lowest = Math.min(...boxes.map((b) => b[0][2])), lows = new Map();
  boxes.forEach((b, i) => lows.set(root(i), Math.min(lows.get(root(i)) ?? Infinity, b[0][2])));
  if (!isBambu && [...lows.values()].some((z) => z > lowest + 0.5)) of.fill(0);
  const things = [], before = new Map();
  for (const k of new Set(builds.map((_, i) => root(i)))) {
    const all = builds.filter((_, i) => root(i) === k), parts = all.flatMap((b) => b.parts);
    // The same thing once more only stands somewhere else.
    const key = all.length === 1 ? JSON.stringify([all[0].item.id, all[0].item.path, all[0].item.at.slice(0, 9), all[0].parts.length]) : "";
    const layers = all.map((b) => b.layers).filter(Boolean), waits = [...new Map(all.flatMap((b) => b.pauses).map((p) => [`${p.z.toFixed(3)} ${p.note}`, p])).values()];
    things.push({ name: all[0].name || all[0].parts[0].name, parts, layers, pauses: waits, ...(key && before.has(key) ? { like: before.get(key) } : {}) });
    if (key && !before.has(key)) before.set(key, things.length - 1);
  }

  // What nothing is said of is of the first, or of one without a colour beside those of the format.
  const bare = things.flatMap((t) => t.parts).filter((p) => p.filament === null);
  if (bare.length) { const k = own.size ? filaments.push({ colour: "", kind: "" }) - 1 : numbered(1); for (const p of bare) p.filament = k; }

  // Only what is used counts, and only if it is more than one.
  const used = new Map(), use = (k, area) => { if (k !== null && k >= 0) used.set(k, (used.get(k) ?? 0) + area); };
  for (const { parts } of things) for (const p of parts) {
    let bare = 0;
    for (let i = 0; i < p.triangles.length; i += 9) {
      const area = areaOf(p.triangles, i), pieces = p.paint.get(i / 9);
      if (!pieces) { bare += area; continue; }
      for (const { state, corners } of pieces) { const some = area * shareOf(corners); if (state < 0) bare += some; else use(state, some); }
    }
    use(p.filament, bare);
  }
  const said = await saidIn(zip, all, isBambu, top.by, hasCodes, lost);
  // Cura has them among what it does to a finished file.
  for (const t of things) t.pauses.push(...said?.pauses ?? []);
  return { things, filaments: filaments.map((f, k) => ({ ...f, area: used.get(k) ?? 0 })), left: [...left], said };
}
/** What a file says of settings for everything in it. */
async function saidIn(zip, all, isBambu, application, hasCodes, lost) {
  if (zip.names.some((n) => /^3D\/Textures?\//i.test(n))) lost.add("What is painted on it");
  const none = [...lost].map((name) => ({ name, why: "Not read from files yet" }));
  if (all && Object.keys(all).length) {
    const filled = (v) => (Array.isArray(v) ? v.some(filled) : !/^("?"?;?)*$|^[01]$/.test(v ?? "")), codes = hasCodes || Object.entries(all).some(([key, v]) => /_gcode$/.test(key) && filled(v));
    const [process] = isBambu ? all.different_settings_to_system ?? [] : [], by = /^\w*(Slicer|Studio)/.exec(application ?? "")?.[0];
    return {
      form: isBambu ? "bambu" : "prusa", by: (by === "BambuStudio" ? "Bambu Studio" : by) ?? (isBambu ? "Bambu Studio" : "PrusaSlicer"), said: all, other: [], codes, lost: none,
      printer: (isBambu ? all.printer_model : all.printer_settings_id || all.printer_model)?.replace(/^"|"$/g, "") ?? "", changed: process ? process.split(";").filter(Boolean) : null,
    };
  }
  // Cura has a file for each of its lists: those that somebody has changed, and those of a profile of their own.
  const lists = new Map();
  let codes = false, printer = "", quality = "", scripts = "";
  for (const name of zip.names.filter((n) => /^Cura\/[^/]+\.cfg$/i.test(n))) {
    const sections = {};
    let own = null;
    for (const line of (await zip.read(name)).split(/\r?\n/)) {
      const head = /^\[(.+)\]\s*$/.exec(line), pair = /^([\w.]+)\s*=\s*(.*)$/.exec(line);
      if (head) own = sections[head[1]] = {}; else if (pair && own) own[pair[1]] = pair[2];
    }
    const about = sections.metadata ?? {};
    if (/\.global\.cfg$/.test(name)) { printer = sections.general?.name ?? ""; scripts = about.post_processing_scripts ?? ""; }
    lists.set(sections.general?.id ?? name.slice(5).replace(/\.inst\.cfg$|\.\w+\.cfg$/, ""), { type: about.type, position: about.position, nozzle: about.extruder, values: sections.values ?? {}, quality: about.quality_type });
  }
  const said = {}, nozzles = [];
  for (const type of ["quality_changes", "user"]) for (const { type: is, position, nozzle, values, quality: q } of lists.values()) {
    if (is !== type) continue;
    if (type === "quality_changes") quality ||= q ?? "";
    const k = position ?? lists.get(nozzle)?.position;
    Object.assign(k === undefined ? said : (nozzles[+k] ??= {}), values);
  }
  try {
    const { global = {}, ...more } = JSON.parse(await zip.read("Cura/user-settings.json"));
    const text = (some) => Object.fromEntries(Object.entries(some).map(([k, v]) => [k, v === true ? "True" : v === false ? "False" : String(v)]));
    Object.assign(said, text(global));
    for (const [name, some] of Object.entries(more)) { const k = /^extruder_(\d+)$/.exec(name)?.[1]; if (k) Object.assign(nozzles[+k] ??= {}, text(some)); }
  } catch { /* There is none. */ }
  const pauses = [];
  for (const script of scripts.replace(/\\+n/g, "\n").split(/^(?=\[)/m)) {
    const own = Object.fromEntries([...script.matchAll(/^(\w+)\s*=\s*(.*)$/gm)].map((m) => [m[1], m[2].trim()])), [, is] = /^\[(\w+)\]/.exec(script) ?? [];
    if (!is || own.enabled === "False") continue;
    if (is !== "PauseAtHeight") { none.push({ name: `“${inWords(is.replace(/(?!^)([A-Z])/g, " $1").toLowerCase())}”`, why: "What Cura does to a finished file is not done here" }); continue; }
    const first = parseFloat(said.layer_height_0 ?? said.layer_height) || 0.2, each = parseFloat(said.layer_height) || 0.2, words = (own.display_text ?? "").split(",");
    (own.pause_at === "layer_no" ? (own.pause_layer ?? "").split(",").map((n) => first + (parseInt(n, 10) - 1) * each) : (own.pause_height ?? "").split(",").map(Number)).forEach((z, i) => { if (z > 0) pauses.push({ z, note: (words[i] ?? words.at(-1) ?? "").trim() }); });
  }
  codes = [said, ...nozzles].some((some) => Object.keys(some ?? {}).some((key) => /gcode/.test(key)));
  if (!lists.size && !Object.keys(said).length && !nozzles.length && !none.length) return null;
  if (quality && said.layer_height === undefined) none.push({ name: "Layers", why: `The file only names Cura's profile “${inWords(quality)}”, which is different for every printer` });
  return { form: "cura", by: "Cura", printer, said: { ...nozzles[0], ...said }, other: nozzles.slice(1).map((some) => some ?? {}), changed: null, codes, lost: none, pauses };
}
const tidy = (n) => Math.round(n * 1000) / 1000;
const det = (m) => m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6]);
