// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What a program for circuit boards writes: which of its files is which, archives of them, and
// which parts go where. Gerber and drill files are read by the engine.

// ------------------------------------------------------------------ archives

/** The files in a ZIP, `[{ name, data }]`, without its directories. */
export async function unzip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), out = [];
  let end = bytes.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) end -= 1;
  if (end < 0) throw new Error("It is not a ZIP file, or not all of one");
  let at = view.getUint32(end + 16, true);
  for (let left = view.getUint16(end + 10, true); left; left -= 1) {
    if (at + 46 > bytes.length || view.getUint32(at, true) !== 0x02014b50) throw new Error("It is damaged");
    const how = view.getUint16(at + 10, true), size = view.getUint32(at + 20, true), whole = view.getUint32(at + 24, true), [long, extra, note] = [28, 30, 32].map((k) => view.getUint16(at + k, true)), from = view.getUint32(at + 42, true);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + long));
    at += 46 + long + extra + note;
    if (name.endsWith("/") || /(^|\/)(\.|__MACOSX)/.test(name)) continue;
    if (whole > 50e6) throw new Error(`${name} in it is too large`);
    const start = from + 30 + view.getUint16(from + 26, true) + view.getUint16(from + 28, true), some = bytes.subarray(start, start + size);
    if (how !== 0 && how !== 8) throw new Error(`${name} is packed in a way that cannot be read here`);
    const data = how ? new Uint8Array(await new Response(new Blob([some]).stream().pipeThrough(new DecompressionStream("deflate-raw"))).arrayBuffer()) : some.slice();
    out.push({ name: name.split("/").pop(), data });
  }
  return out;
}

// ---------------------------------------------------------- which file is which

const KNOWN = [
  ["front", /\.(gtl|cmp|top)$|\bF[_.]?Cu\b|F_Cu|top[ _-]?(copper|layer)|copper[ _-]?top/i],
  ["back", /\.(gbl|sol|bot)$|B[_.]?Cu|bottom[ _-]?(copper|layer)|copper[ _-]?bot/i],
  ["edge", /\.(gko|gm1|gml|gm|out|oln|dim)$|Edge[_.]?Cuts|outline|profile|board[ _-]?shape/i],
  ["other", /\.(g[tb][sop]|plc|pls|stc|sts|crc|crs|gbp|gtp)$|[FB][_.](Mask|Paste|Silk|Fab|CrtYd|Adhes)|mask|paste|silk/i],
];
/** What a Gerber file is by its name, if it does not say so itself. */
export const byName = (name) => KNOWN.find(([, is]) => is.test(name))?.[0] || "other";
export const isList = (name, text) => /\.(brd|kicad_pcb|pos|csv|mnt|mnb)$/i.test(name) || /\.txt$/i.test(name) && /designator|refdes|reference/i.test(text.slice(0, 4000));

// ------------------------------------------------------------- lists of parts
//
// Each comes to `{ parts: [{ ref, value, package, at, turn, back, smd }], corner }`: millimetres
// and degrees against the clock, everything seen from the front. `corner` is the front left corner of
// the board, if the file knows where that is. `flips` turns the angle of a part on the back into what
// it is seen from there.

const room = (points) => (points.length ? [0, 1].map((i) => Math.min(...points.map((p) => p[i]))).concat([0, 1].map((i) => Math.max(...points.map((p) => p[i])))) : null);
/** How wide the mark is, if this is no part but a mark for cameras: `Fiducial_1mm_Mask2mm`, `FID1`. */
const markOf = (ref, name, wide) => (/fiducial/i.test(name) || /^FID\d*$/i.test(ref) ? wide || Number(/(\d+(?:\.\d+)?) ?mm/i.exec(name)?.[1]) || 1 : 0);
const listed = (parts, edge, flips) => { const all = room(edge); return { parts, corner: all && all.slice(0, 2), size: all && [all[2] - all[0], all[3] - all[1]], flips }; };

/** Eagle's boards, as PopCAM took them. */
function eagle(text) {
  const doc = new DOMParser().parseFromString(text, "text/xml"), num = (el, key) => Number(el.getAttribute(key));
  if (!doc.querySelector("eagle board")) throw new Error("It is of an Eagle from before version 6: open it in a newer one and save it");
  const packages = new Map();
  for (const library of doc.querySelectorAll("board libraries library")) for (const one of library.querySelectorAll("package")) packages.set(`${library.getAttribute("name")}/${library.getAttribute("urn") || ""}/${one.getAttribute("name")}`, one);
  const parts = [...doc.querySelectorAll("board elements element")].map((el) => {
    const rot = el.getAttribute("rot") || "R0", name = el.getAttribute("package"), of = packages.get(`${el.getAttribute("library")}/${el.getAttribute("library_urn") || ""}/${name}`);
    const pad = of?.querySelector("smd, circle");
    return { mark: markOf(el.getAttribute("name"), name, Number(pad?.getAttribute("dx") || 2 * (pad?.getAttribute("radius") || 0))), ref: el.getAttribute("name"), value: el.getAttribute("value") || "", package: name, at: [num(el, "x"), num(el, "y")], turn: Number(/[\d.]+$/.exec(rot)?.[0] || 0), back: rot.includes("M"), smd: !!of?.querySelector("smd") && !of.querySelector("pad") };
  });
  const edge = [...doc.querySelectorAll('board > plain > wire[layer="20"]')].flatMap((w) => {
    const [a, b] = [[num(w, "x1"), num(w, "y1")], [num(w, "x2"), num(w, "y2")]], bow = num(w, "curve") * Math.PI / 180;
    if (!bow) return [a, b];
    // Round a middle that is to the left of the way from the one to the other.
    const by = 0.5 / Math.tan(bow / 2), [x, y] = [(a[0] + b[0]) / 2 - (b[1] - a[1]) * by, (a[1] + b[1]) / 2 + (b[0] - a[0]) * by];
    return Array.from({ length: 33 }, (_, k) => { const t = bow * k / 32, [dx, dy] = [a[0] - x, a[1] - y]; return [x + dx * Math.cos(t) - dy * Math.sin(t), y + dx * Math.sin(t) + dy * Math.cos(t)]; });
  }).concat([...doc.querySelectorAll('board > plain > circle[layer="20"]')].flatMap((c) => [-1, 1].map((way) => [num(c, "x") + way * num(c, "radius"), num(c, "y") + way * num(c, "radius")])));
  // It turns a part first, and mirrors it then: from the back it is turned by as much.
  return listed(parts, edge, (turn) => turn);
}

/** KiCad's boards: lists in lists, `(footprint "R_0603" (layer "F.Cu") (at 10 20 90) ..)`. */
function kicad(text) {
  const tokens = text.matchAll(/"((?:[^"\\]|\\.)*)"|([()])|([^\s()"]+)/g), stack = [[]];
  for (const [, quoted, bracket, plain] of tokens) {
    if (bracket === "(") { const list = []; stack.at(-1).push(list); stack.push(list); } else if (bracket) { if (stack.length < 2) break; stack.pop(); } else stack.at(-1).push(quoted !== undefined ? quoted.replace(/\\(.)/g, "$1") : plain);
  }
  const board = stack[0].find((one) => one[0] === "kicad_pcb");
  if (!board) throw new Error("It is not a board of KiCad");
  const all = (list, name) => list.filter((one) => Array.isArray(one) && one[0] === name), of = (list, name) => all(list, name)[0];
  // Its Y goes down.
  const place = (list) => [Number(list[1]), -Number(list[2])];
  const parts = [...all(board, "footprint"), ...all(board, "module")].map((one) => {
    const said = (key, old) => all(one, "property").find((p) => p[1] === key)?.[2] ?? all(one, "fp_text").find((t) => t[1] === old)?.[2] ?? "", at = of(one, "at"), kind = of(one, "attr") || [];
    const through = all(one, "pad").some((pad) => pad[2] === "thru_hole");
    return { mark: markOf(said("Reference", "reference"), String(one[1]), Number(of(all(one, "pad")[0] || [], "size")?.[1])), ref: said("Reference", "reference"), value: said("Value", "value"), package: String(one[1]).split(":").pop(), at: place(at), turn: Number(at[3] || 0), back: of(one, "layer")?.[1] === "B.Cu", smd: (kind.includes("smd") || !kind.includes("through_hole") && !through) && !kind.includes("exclude_from_pos_files") && all(one, "pad").length > 0 };
  });
  const lines = ["gr_line", "gr_rect", "gr_arc", "gr_poly", "gr_circle", "gr_curve"].flatMap((name) => all(board, name)).filter((one) => of(one, "layer")?.[1] === "Edge.Cuts");
  const edge = lines.flatMap((one) => {
    if (one[0] === "gr_circle") { const [c, e] = [place(of(one, "center")), place(of(one, "end"))], r = Math.hypot(e[0] - c[0], e[1] - c[1]); return [[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]]; }
    return [...["start", "mid", "end"].map((key) => of(one, key)).filter(Boolean), ...(of(one, "pts") ? all(of(one, "pts"), "xy") : [])].map(place);
  });
  return listed(parts, edge, (turn) => 180 - turn);
}

const COLUMNS = {
  ref: /^(ref(erence|des)?s?|designators?|part ?id)$/i, value: /^(val(ue)?|comment|device)$/i, package: /^(package|footprint|pattern|case|pcb ?footprint)$/i,
  x: /^(pos ?-?x|mid ?-?x|cent(er|re|roid) ?-?x|x|loc(ation)? ?x|ref ?-?x)( ?\(?(mm|mils?|in(ch(es)?)?)\)?)?$/i, y: /^(pos ?-?y|mid ?-?y|cent(er|re|roid) ?-?y|y|loc(ation)? ?y|ref ?-?y)( ?\(?(mm|mils?|in(ch(es)?)?)\)?)?$/i,
  turn: /^(rot(ation)?|angle|orientation)( ?\(?deg(rees)?\)?)?$/i, side: /^(side|layer|tb|board ?side)$/i,
};
const UNIT = { mm: 1, mil: 0.0254, mils: 0.0254, th: 0.0254, in: 25.4, inch: 25.4, inches: 25.4 };
/** One line of a table, with quotes round what has a comma in it. */
function cells(line, by) {
  if (by === " ") return line.trim().split(/\s+/);
  const out = [""]; let quoted = false;
  for (let k = 0; k < line.length; k += 1) {
    const c = line[k];
    if (c === '"') { if (quoted && line[k + 1] === '"') { out[out.length - 1] += c; k += 1; } else quoted = !quoted; } else if (c === by && !quoted) out.push(""); else out[out.length - 1] += c;
  }
  return out.map((cell) => cell.trim());
}
/** Lists as KiCad (`.pos`, `.csv`), Altium, EasyEDA and assemblers have them: whatever has a line that says what is in which column. */
function table(text) {
  const lines = text.replace(/^\ufeff/, "").split(/\r?\n/), unit = /unit\s*[=:]\s*(\w+)/i.exec(text)?.[1].toLowerCase();
  let by = "", head = null, at = 0;
  for (; at < Math.min(lines.length, 60) && !head; at += 1) {
    const line = lines[at].replace(/^#+\s*/, "");
    for (const one of ["\t", ";", ",", " "]) {
      const names = cells(line, one), found = Object.fromEntries(Object.entries(COLUMNS).map(([key, is]) => [key, names.findIndex((name) => is.test(name.replace(/_/g, " ")))]));
      if (["ref", "x", "y", "turn"].every((key) => found[key] >= 0)) { by = one; head = { ...found, names }; break; }
    }
  }
  if (!head) throw new Error("There is no line in it that says which column is X, Y, the rotation and the name of the part");
  const named = /(mm|mils?|in(?:ch(?:es)?)?)\)?$/i.exec(head.names[head.x].replace(/^[a-z]+ ?-?x/i, ""))?.[1]?.toLowerCase(), usual = UNIT[named] ?? UNIT[unit] ?? 1;
  const length = (v) => { const [, n, u] = /^([-+]?[\d.]+(?:e[-+]?\d+)?)\s*([a-z]*)$/i.exec(v.replace(",", ".")) || []; return Number(n) * (UNIT[u?.toLowerCase()] ?? usual); };
  const parts = [];
  for (const line of lines.slice(at)) {
    if (!line.trim() || /^\s*#/.test(line)) continue;
    const row = cells(line, by), of = (key) => row[head[key]] ?? "", place = [length(of("x")), length(of("y"))], turn = Number(of("turn").replace(",", ".").replace(/[^\d.+-]/g, ""));
    if (!place.every(Number.isFinite) || !Number.isFinite(turn)) continue;
    parts.push({ mark: markOf(of("ref"), of("package")), ref: of("ref"), value: of("value"), package: of("package"), at: place, turn, back: /^b|bot/i.test(of("side")), smd: true });
  }
  // KiCad writes X of what is on the back below zero, if it is asked to.
  const turned = parts.filter((p) => p.back);
  if (parts.some((p) => !p.back && p.at[0] > 0) && turned.length && turned.every((p) => p.at[0] <= 0)) for (const p of turned) p.at[0] = -p.at[0];
  return { parts, corner: null, size: null, flips: (turn) => 180 - turn, isTable: true };
}
export function partsOf(name, text) {
  const list = /<eagle[\s>]/.test(text) ? eagle(text) : /^\s*\(kicad_pcb/.test(text) ? kicad(text) : table(text);
  if (!list.parts.length) throw new Error("There are no parts in it");
  return list;
}

/** The parts of one side, seen from there: from the front left corner of the board, which is `size` wide. */
export function seenFrom(list, back, corner, wide) {
  return list.parts.filter((p) => p.back === back && p.smd && !p.mark).map((p) => {
    const x = p.at[0] - corner[0], y = p.at[1] - corner[1];
    return { ...p, at: [back ? wide - x : x, y], turn: (((back ? list.flips(p.turn) : p.turn) % 360) + 360) % 360 };
  });
}
/** What there is of each kind: `{ name, refs, even }`, the most common first. */
export function sortsOf(parts) {
  const all = new Map();
  for (const p of parts) { const name = [p.value, p.package].filter(Boolean).join(" ").trim().slice(0, 40) || p.ref; if (!all.has(name)) all.set(name, { name, refs: [], even: true }); const one = all.get(name); one.refs.push(p.ref); p.sort = name; one.even &&= /^(R|C|L|FB|RN)\d/i.test(p.ref) && !/^CP|elec|tant|polar/i.test(p.package); }
  return [...all.values()].sort((a, b) => b.refs.length - a.refs.length);
}
