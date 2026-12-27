// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What is in a drawing (SVG or DXF): the lines and the areas of each colour or layer, in
// millimetres, as they would be seen. The browser itself reads an SVG, so this is for a page and
// not a worker.
//
// The slicers for lasers and mills have it (`screen.js`, `web/mill`), and the app, which draws an assembly's sheets with it
// in the instructions.

// -------------------------------------------------------- from lines to points

const FINE = 0.02; // How far a straight piece may be from the curve, in mm.
/** The numbers and letters of a path. */
const words = (d) => d.match(/[a-z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/gi) || [];
// The two flags of an arc may be written without anything in between.
const ARC = /^\s*,?\s*([-+]?[\d.]+(?:e[-+]?\d+)?)\s*,?\s*([-+]?[\d.]+(?:e[-+]?\d+)?)\s*,?\s*([-+]?[\d.]+(?:e[-+]?\d+)?)\s*,?\s*([01])\s*,?\s*([01])/i;
const spaced = (d) => d.replace(/([aA])([^a-zA-Z]*(?:e[-+]?\d+[^a-zA-Z]*)*)/g, (_, letter, rest) => {
  let out = letter, more = rest;
  for (let arc; (arc = ARC.exec(more));) {
    out += ` ${arc.slice(1).join(" ")} `; more = more.slice(arc[0].length);
    const end = /^\s*,?\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)\s*,?\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)/i.exec(more);
    if (!end) break;
    out += `${end[1]} ${end[2]} `; more = more.slice(end[0].length);
  }
  return out + more;
});
/**
 * A path as lines of points, each `{ points: [[x, y]..], closed }`, once `to(x, y)` has put
 * them where they are on the sheet, in mm.
 */
export function flatten(d, to) {
  const all = words(spaced(d)), out = [];
  let k = 0, letter = "", at = [0, 0], first = [0, 0], line = null, before = null, was = "";
  const num = () => Number(all[k++]), more = () => k < all.length && !/^[a-z]$/i.test(all[k]);
  const put = (p) => { line ||= start(at); line.points.push(to(...p)); at = p; };
  const start = (p) => { const one = { points: [to(...p)], closed: false }; out.push(one); return one; };
  const curve = (a, b, c) => {
    const from = at, [p, q, r, s] = [from, a, b, c].map((v) => to(...v));
    // How far the points in between are from a straight line says how many pieces it takes.
    const bend = Math.max(Math.hypot(p[0] - 2 * q[0] + r[0], p[1] - 2 * q[1] + r[1]), Math.hypot(q[0] - 2 * r[0] + s[0], q[1] - 2 * r[1] + s[1]));
    const count = Math.min(500, Math.max(1, Math.ceil(Math.sqrt(0.75 * bend / FINE))));
    for (let n = 1; n < count; n += 1) {
      const t = n / count, u = 1 - t;
      put([0, 1].map((i) => u ** 3 * from[i] + 3 * u * u * t * a[i] + 3 * u * t * t * b[i] + t ** 3 * c[i]));
    }
    put(c);
  };
  while (k < all.length) {
    if (/^[a-z]$/i.test(all[k])) letter = all[k++]; else if (!letter) return out;
    const small = letter === letter.toLowerCase(), what = letter.toUpperCase(), rel = small ? at : [0, 0];
    const point = () => { const x = num(), y = num(); return [x + rel[0], y + rel[1]]; };
    if (what === "Z") { if (line) { line.closed = true; line = null; } at = first; was = what; if (more()) return out; continue; }
    if (!more()) return out;
    if (what === "M") { at = first = point(); line = null; letter = small ? "l" : "L"; }
    else if (what === "L") put(point());
    else if (what === "H") put([num() + rel[0], at[1]]);
    else if (what === "V") put([at[0], num() + rel[1]]);
    else if (what === "C") { const a = point(), b = point(), c = point(); curve(a, b, c); before = b; }
    else if (what === "S") { const a = /[CS]/.test(was) ? [2 * at[0] - before[0], 2 * at[1] - before[1]] : at, b = point(), c = point(); curve(a, b, c); before = b; }
    else if (what === "Q" || what === "T") {
      const q = what === "Q" ? point() : /[QT]/.test(was) ? [2 * at[0] - before[0], 2 * at[1] - before[1]] : at, from = at, c = point();
      curve([0, 1].map((i) => from[i] + 2 / 3 * (q[i] - from[i])), [0, 1].map((i) => c[i] + 2 / 3 * (q[i] - c[i])), c); before = q;
    } else if (what === "A") { const [rx, ry, turn, large, sweep] = [num(), num(), num(), num(), num()]; arc(at, rx, ry, turn, large, sweep, point(), curve, put); }
    else return out;
    if (at.some((v) => !Number.isFinite(v))) return out.map((l) => ({ ...l, points: l.points.filter((p) => p.every(Number.isFinite)) }));
    was = what;
  }
  return out;
}
/** An arc as curves, by the way that SVG has it written down (appendix B.2.4 of SVG 2). */
function arc([x1, y1], rx, ry, turn, large, sweep, [x2, y2], curve, put) {
  if (x1 === x2 && y1 === y2) return;
  rx = Math.abs(rx); ry = Math.abs(ry);
  if (!rx || !ry) return put([x2, y2]);
  const phi = turn * Math.PI / 180, cos = Math.cos(phi), sin = Math.sin(phi), dx = (x1 - x2) / 2, dy = (y1 - y2) / 2;
  const x = cos * dx + sin * dy, y = -sin * dx + cos * dy, grow = Math.sqrt(Math.max(1, x * x / (rx * rx) + y * y / (ry * ry)));
  rx *= grow; ry *= grow;
  const under = rx * rx * y * y + ry * ry * x * x, f = (large === sweep ? -1 : 1) * Math.sqrt(Math.max(0, rx * rx * ry * ry - under) / under);
  const cx = f * rx * y / ry, cy = -f * ry * x / rx, mx = cos * cx - sin * cy + (x1 + x2) / 2, my = sin * cx + cos * cy + (y1 + y2) / 2;
  const from = Math.atan2((y - cy) / ry, (x - cx) / rx); let way = Math.atan2((-y - cy) / ry, (-x - cx) / rx) - from;
  if (sweep && way < 0) way += 2 * Math.PI; else if (!sweep && way > 0) way -= 2 * Math.PI;
  // In eighths, which a curve like that is within a few millionths of.
  const count = Math.ceil(Math.abs(way) / (Math.PI / 4) - 1e-9), step = way / count, k = 4 / 3 * Math.tan(step / 4);
  const on = (u, v) => [mx + cos * rx * u - sin * ry * v, my + sin * rx * u + cos * ry * v];
  for (let n = 0; n < count; n += 1) {
    const a = from + n * step, b = a + step;
    curve(on(Math.cos(a) - k * Math.sin(a), Math.sin(a) + k * Math.cos(a)), on(Math.cos(b) + k * Math.sin(b), Math.sin(b) - k * Math.cos(b)), n === count - 1 ? [x2, y2] : on(Math.cos(b), Math.sin(b)));
  }
}

// ---------------------------------------------------------- from a drawing to lines

const SHAPES = new Set(["path", "rect", "circle", "ellipse", "line", "polyline", "polygon"]);
const GROUPS = new Set(["svg", "g", "a", "switch"]);
// What is taken over from a file that somebody may have found anywhere: nothing that does
// anything, or that fetches something from elsewhere.
const KEPT = /^(id|class|style|transform|d|x|y|x1|y1|x2|y2|cx|cy|r|rx|ry|width|height|points|viewBox|preserveAspectRatio|fill|stroke|color|display|visibility|opacity|fill-rule|fill-opacity|stroke-opacity|stroke-width)$/;
const SVG = "http://www.w3.org/2000/svg";
function copied(from, byId, depth = 0) {
  const name = from.localName;
  if (depth > 40 || from.namespaceURI !== SVG) return null;
  if (name === "style") { const out = document.createElementNS(SVG, "style"); out.textContent = from.textContent.replace(/@import[^;]*;?|url\([^)]*\)/gi, ""); return out; }
  const isUse = name === "use";
  if (!isUse && !SHAPES.has(name) && !GROUPS.has(name) && name !== "symbol" && name !== "defs") return null;
  // Styles may stand in `defs`; what else is there is only drawn where it is used.
  if (name === "defs") { const out = document.createElementNS(SVG, "g"); for (const child of from.querySelectorAll("style")) out.append(copied(child, byId, depth + 1)); return out; }
  const out = document.createElementNS(SVG, isUse ? "g" : name === "symbol" ? "svg" : name);
  for (const { name: key, value } of from.attributes) if (KEPT.test(key) && !(isUse && /^(x|y|width|height)$/.test(key))) out.setAttribute(key, key === "style" ? value.replace(/url\([^)]*\)/gi, "") : value);
  if (isUse) {
    const what = byId.get((from.getAttribute("href") || from.getAttributeNS("http://www.w3.org/1999/xlink", "href") || "").slice(1));
    if (!what || what.contains(from)) return null;
    const there = document.createElementNS(SVG, "g"), it = copied(what, byId, depth + 1);
    if (!it) return null;
    if (it.localName === "svg") for (const key of ["width", "height"]) if (from.hasAttribute(key)) it.setAttribute(key, from.getAttribute(key));
    there.setAttribute("transform", `translate(${parseFloat(from.getAttribute("x")) || 0} ${parseFloat(from.getAttribute("y")) || 0})`);
    there.append(it); out.append(there);
    return out;
  }
  // A symbol is only drawn where it is used.
  for (const child of from.children) { const it = child.localName !== "symbol" && copied(child, byId, depth + 1); if (it) out.append(it); }
  return out;
}
/** Any shape as a path. */
function pathOf(shape) {
  const n = (key) => shape[key]?.baseVal?.value || 0, name = shape.localName;
  if (name === "path") return shape.getAttribute("d") || "";
  if (name === "line") return `M${n("x1")} ${n("y1")}L${n("x2")} ${n("y2")}`;
  if (name === "polyline" || name === "polygon") { const p = words(shape.getAttribute("points") || ""); return p.length < 4 ? "" : `M${p.join(" ")}${name === "polygon" ? "Z" : ""}`; }
  if (name === "circle" || name === "ellipse") {
    const x = n("cx"), y = n("cy"), rx = n(name === "circle" ? "r" : "rx"), ry = n(name === "circle" ? "r" : "ry");
    return rx > 0 && ry > 0 ? `M${x + rx} ${y}A${rx} ${ry} 0 0 1 ${x - rx} ${y}A${rx} ${ry} 0 0 1 ${x + rx} ${y}Z` : "";
  }
  const x = n("x"), y = n("y"), w = n("width"), h = n("height");
  if (!(w > 0 && h > 0)) return "";
  // One of the two corners' radii stands for both.
  const has = (key) => shape.hasAttribute(key), rx = Math.min(has("rx") ? n("rx") : n("ry"), w / 2), ry = Math.min(has("ry") ? n("ry") : n("rx"), h / 2);
  if (!(rx > 0 && ry > 0)) return `M${x} ${y}h${w}v${h}h${-w}Z`;
  const c = (dx, dy) => `a${rx} ${ry} 0 0 1 ${dx} ${dy}`;
  return `M${x + rx} ${y}h${w - 2 * rx}${c(rx, ry)}v${h - 2 * ry}${c(-rx, ry)}h${2 * rx - w}${c(-rx, -ry)}v${2 * ry - h}${c(rx, -ry)}Z`;
}
/** A colour as `#rrggbb`, or nothing if there is none to be seen. */
function hexOf(colour, opacity) {
  if (!colour || colour === "none" || !(Number(opacity) > 0)) return "";
  const n = /^rgba?\(/.test(colour) ? colour.match(/[\d.]+/g).map(Number) : [0, 0, 0];
  return n[3] === 0 ? "" : `#${n.slice(0, 3).map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;
}
// ------------------------------------------------------------------- DXF
//
// As Autodesk's DXF Reference has it: lines of a number, which says what comes, and then that.
// Only what is drawn flat is read. A layer is what a colour is in an SVG, and has a name.

const DXF = /^(?:\s*999\s*\n.*\n)*\s*0\s*\r?\n\s*SECTION/;
const SAID = { 1: 25.4, 2: 304.8, 3: 1609344, 4: 1, 5: 10, 6: 1000, 8: 0.0000254, 9: 0.0254, 10: 914.4, 13: 0.001, 14: 100 };
/** One of AutoCAD's 255 colours. */
function inked(n) {
  const hex = (...c) => `#${c.map((v) => Math.floor(v).toString(16).padStart(2, "0")).join("")}`;
  if (n < 10) return ["#000000", "#ff0000", "#ffff00", "#00ff00", "#00ffff", "#0000ff", "#ff00ff", "#000000", "#808080", "#c0c0c0"][n] || "#000000";
  if (n > 249) return hex(...Array(3).fill([0, 101, 102, 153, 204, 255][n - 250]));
  const most = [255, 165, 127, 76, 38][Math.floor(n % 10 / 2)], least = n % 2 ? most / 2 : 0, turn = Math.floor(n / 10 - 1) / 4;
  const of = (shift) => { const at = (turn + shift) % 6, up = Math.min(1, Math.max(0, Math.abs(at - 3) - 1)); return least + (most - least) * up; };
  return hex(of(0), of(4), of(2));
}
/** Points along an ellipse from one angle to another, the way it goes; `u` and `v` are its axes, and no piece is further than `fine` from it. */
function bow([cx, cy], u, v, from, way, fine) {
  const long = Math.max(Math.hypot(...u), Math.hypot(...v)), count = Math.min(720, Math.max(2, Math.ceil(Math.abs(way) / (2 * Math.acos(Math.max(0, 1 - fine / Math.max(long, fine)))))));
  return Array.from({ length: count + 1 }, (_, k) => { const a = from + way * k / count, c = Math.cos(a), s = Math.sin(a); return [cx + u[0] * c + v[0] * s, cy + u[1] * c + v[1] * s]; });
}
/** From one corner to the next: straight, or an arc if there is a bulge. That is the tangent of a quarter of its angle. */
function bulged(corners, closed, fine) {
  const out = [];
  corners.forEach(([x, y, b], k) => {
    const next = corners[(k + 1) % corners.length];
    out.push([x, y]);
    if (!b || k + 1 === corners.length && !closed) return;
    const way = 4 * Math.atan(b), dx = next[0] - x, dy = next[1] - y, far = (1 / b - b) / 4, middle = [(x + next[0]) / 2 - dy * far, (y + next[1]) / 2 + dx * far], r = [x - middle[0], y - middle[1]];
    out.push(...bow(middle, r, [-r[1], r[0]], 0, way, fine).slice(1, -1));
  });
  return { points: out, closed };
}
/** A NURBS, by de Boor's way. */
function spline(degree, knots, places, weights, fine) {
  const n = places.length, out = [], h = places.map(([x, y], k) => { const w = weights[k] ?? 1; return [x * w, y * w, w]; });
  const at = (t, i) => {
    const d = Array.from({ length: degree + 1 }, (_, j) => h[i - degree + j]);
    for (let r = 1; r <= degree; r += 1) for (let j = degree; j >= r; j -= 1) {
      const low = knots[i - degree + j], a = (t - low) / (knots[i + 1 + j - r] - low || 1);
      d[j] = d[j].map((v, k) => (1 - a) * d[j - 1][k] + a * v);
    }
    const [x, y, w] = d[degree];
    return [x / w, y / w];
  };
  for (let i = degree; i < n; i += 1) {
    const [a, b] = [knots[i], knots[i + 1]];
    if (!(b > a)) continue;
    const split = (t0, p, t1, q, deep) => {
      const t = (t0 + t1) / 2, m = at(t, i), t2 = (t0 + t) / 2, m2 = at(t2, i), long = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1;
      const off = ([x, y]) => Math.abs((x - p[0]) * (q[1] - p[1]) - (y - p[1]) * (q[0] - p[0])) / long;
      if (deep > 9 || deep > 1 && off(m) < fine && off(m2) < fine) return out.push(q);
      split(t0, p, t, m, deep + 1); split(t, m, t1, q, deep + 1);
    };
    const first = at(a, i);
    if (!out.length) out.push(first);
    split(a, first, b, at(b, i), 0);
  }
  return out;
}
/** Lines that end where others begin, put together: many programs write an outline piece by piece. */
export function joined(lines, near = 0.02) {
  const open = lines.filter((l) => !l.closed && l.points.length > 1), out = lines.filter((l) => l.closed), ends = new Map(), used = new Set();
  const key = (x, y) => `${x},${y}`, cell = ([x, y]) => [Math.round(x / near / 2), Math.round(y / near / 2)];
  open.forEach((line, k) => [0, 1].forEach((end) => { const at = key(...cell(line.points[end && line.points.length - 1])); if (!ends.has(at)) ends.set(at, []); ends.get(at).push([k, end]); }));
  const next = (p) => {
    const [x, y] = cell(p); let best = null, far = near;
    for (let i = -1; i < 2; i += 1) for (let j = -1; j < 2; j += 1) for (const [k, end] of ends.get(key(x + i, y + j)) || []) {
      if (used.has(k)) continue;
      const q = open[k].points[end && open[k].points.length - 1], d = Math.hypot(p[0] - q[0], p[1] - q[1]);
      if (d <= far) { far = d; best = [k, end]; }
    }
    return best;
  };
  open.forEach((line, k) => {
    if (used.has(k)) return;
    used.add(k);
    let points = [...line.points], closed = false;
    for (let round = 0; round < 2 && !closed; round += 1) {
      for (let more; !closed; ) {
        closed = points.length > 2 && Math.hypot(points[0][0] - points.at(-1)[0], points[0][1] - points.at(-1)[1]) <= near;
        if (closed || !(more = next(points.at(-1)))) break;
        used.add(more[0]);
        const { points: add } = open[more[0]];
        points.push(...(more[1] ? add.toReversed() : add).slice(1));
      }
      if (!closed) points = points.toReversed();
    }
    if (closed) points.pop();
    out.push({ points, closed });
  });
  return out;
}
/** What is in a DXF, as `read` has it. */
export function readDxf(text) {
  const lines = text.split(/\r\n|\r|\n/), all = [];
  for (let k = 0; k + 1 < lines.length; k += 2) {
    const code = parseInt(lines[k], 10), value = lines[k + 1];
    if (!Number.isFinite(code)) throw new Error("The DXF is damaged");
    all.push([code, code === 0 || code === 2 || code === 8 || code === 9 ? value.trim() : value]);
  }
  // Things begin with a 0. In the header a 9 does.
  const things = [], blocks = new Map(), names = new Map(), left = { text: 0, pictures: 0, others: 0 }, sheets = new Map();
  let section = "", header = "", unit = 0, block = null, table = "", last = null;
  const one = (e, code) => e.codes.find(([c]) => c === code)?.[1], num = (e, code, or = 0) => { const v = parseFloat(one(e, code)); return Number.isFinite(v) ? v : or; };
  const many = (e, code) => e.codes.filter(([c]) => c === code).map(([, v]) => parseFloat(v));
  for (const [code, value] of all) {
    if (code === 0) {
      last = { is: value, codes: [], more: [] };
      if (value === "SECTION" || value === "ENDSEC") { section = ""; block = null; continue; }
      if (section === "ENTITIES" || section === "BLOCKS") {
        const to = section === "ENTITIES" ? things : block?.things;
        if (value === "BLOCK") { block = { ...last, things: [] }; last = block; } else if (value === "ENDBLK") { if (block) blocks.set(one(block, 2), block); block = null; }
        else if (value === "VERTEX" && to?.at(-1)?.is === "POLYLINE") to.at(-1).more.push(last);
        else if (value !== "SEQEND") to?.push(last);
      } else if (section === "TABLES" && value === "LAYER") things.layers = [...(things.layers || []), last];
      continue;
    }
    if (!section && code === 2) { section = value; continue; }
    if (section === "HEADER") { if (code === 9) header = value; else if (header === "$INSUNITS" && code === 70) unit = parseInt(value, 10); continue; }
    last?.codes.push([code, value]);
  }
  const colourOf = (n) => (n > 0 && n < 256 ? inked(n) : null);
  for (const l of things.layers || []) names.set(one(l, 2), { colour: one(l, 420) ? `#${(parseInt(one(l, 420), 10) >>> 0).toString(16).slice(-6).padStart(6, "0")}` : colourOf(Math.abs(num(l, 62, 7))), off: num(l, 62, 7) < 0 || num(l, 70) & 1 });
  const scale = SAID[unit] || 1;
  /** `m`: where a point goes, as six numbers. */
  const walk = (some, m, inside, depth) => {
    // How far a straight piece may be from the curve, in the drawing's own units.
    const fine = FINE / 2 / Math.max(Math.hypot(m[0], m[1]), Math.hypot(m[2], m[3]), 1e-9);
    for (const e of some) {
      const own = one(e, 8) || "0", name = own === "0" && inside ? inside.name : own, layer = names.get(name);
      if (num(e, 67) || num(e, 60) || layer?.off || /^defpoints$/i.test(name)) continue;
      const true24 = one(e, 420), colour = (true24 ? `#${(parseInt(true24, 10) >>> 0).toString(16).slice(-6).padStart(6, "0")}` : colourOf(num(e, 62, 256))) || (num(e, 62, 256) === 0 && inside?.colour) || layer?.colour || "#000000";
      // Seen from below, X goes the other way.
      const flip = num(e, 230, 1) < 0 ? -1 : 1, to = ([x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]], turned = ([x, y]) => to([flip * x, y]);
      const put = ({ points, closed }, by = turned) => {
        const p = points.map(by);
        if (p.length < 2 || !p.every((q) => q.every(Number.isFinite))) return;
        if (!sheets.has(name)) sheets.set(name, { name, colour, lines: [] });
        sheets.get(name).lines.push({ points: p, closed });
      };
      const middle = [num(e, 10), num(e, 20)], r = num(e, 40), rad = (d) => d * Math.PI / 180;
      if (e.is === "LINE") put({ points: [middle, [num(e, 11), num(e, 21)]], closed: false }, to);
      else if (e.is === "CIRCLE") put({ points: bow(middle, [r, 0], [0, r], 0, 2 * Math.PI, fine).slice(0, -1), closed: true });
      else if (e.is === "ARC") { const a = rad(num(e, 50)); let way = rad(num(e, 51)) - a; while (way <= 1e-9) way += 2 * Math.PI; put({ points: bow(middle, [r, 0], [0, r], a, way, fine), closed: false }); }
      else if (e.is === "ELLIPSE") {
        const u = [num(e, 11), num(e, 21)], a = num(e, 41), v = [-u[1] * r * flip, u[0] * r * flip]; let way = num(e, 42, 2 * Math.PI) - a; while (way <= 1e-9) way += 2 * Math.PI;
        const whole = way > 2 * Math.PI - 1e-6, points = bow(middle, u, v, a, way, fine);
        put({ points: whole ? points.slice(0, -1) : points, closed: whole }, to);
      } else if (e.is === "LWPOLYLINE") {
        const corners = [];
        for (const [code, v] of e.codes) if (code === 10) corners.push([parseFloat(v), 0, 0]); else if (code === 20 && corners.length) corners.at(-1)[1] = parseFloat(v); else if (code === 42 && corners.length) corners.at(-1)[2] = parseFloat(v);
        if (corners.length > 1) put(bulged(corners, !!(num(e, 70) & 1), fine));
      } else if (e.is === "POLYLINE" && !(num(e, 70) & 80)) {
        // Of one that is smoothed the corners it was made from are there too.
        const corners = e.more.filter((v) => !(num(v, 70) & 16)).map((v) => [num(v, 10), num(v, 20), num(v, 42)]);
        if (corners.length > 1) put(bulged(corners, !!(num(e, 70) & 1), fine));
      } else if (e.is === "SPLINE") {
        const xs = many(e, 10), ys = many(e, 20), places = xs.map((x, k) => [x, ys[k]]), knots = many(e, 40), degree = num(e, 71, 3), fits = many(e, 11).map((x, k) => [x, many(e, 21)[k]]);
        const points = places.length > degree && knots.length >= places.length + degree + 1 ? spline(degree, knots, places, many(e, 41), fine) : fits;
        if (points.length < 2) { left.others += 1; continue; }
        const closed = Math.hypot(points[0][0] - points.at(-1)[0], points[0][1] - points.at(-1)[1]) < 1e-6;
        put({ points: closed ? points.slice(0, -1) : points, closed }, to);
      } else if (e.is === "INSERT") {
        const from = blocks.get(one(e, 2));
        if (!from || depth > 20) continue;
        const [sx, sy, a] = [num(e, 41, 1), num(e, 42, 1), rad(num(e, 50))], [c, s] = [Math.cos(a), Math.sin(a)], [bx, by] = [num(from, 10), num(from, 20)];
        for (let i = 0; i < Math.min(500, Math.max(1, num(e, 70, 1))); i += 1) for (let j = 0; j < Math.min(500, Math.max(1, num(e, 71, 1))); j += 1) {
          const dx = i * num(e, 44), dy = j * num(e, 45), x = middle[0] + c * (dx - bx * sx) - s * (dy - by * sy), y = middle[1] + s * (dx - bx * sx) + c * (dy - by * sy);
          // Its own turn first, then where it is put, and then what it is in.
          const k = [flip * c * sx, s * sx, -flip * s * sy, c * sy, flip * x, y];
          walk(from.things, [m[0] * k[0] + m[2] * k[1], m[1] * k[0] + m[3] * k[1], m[0] * k[2] + m[2] * k[3], m[1] * k[2] + m[3] * k[3], m[0] * k[4] + m[2] * k[5] + m[4], m[1] * k[4] + m[3] * k[5] + m[5]], { name, colour }, depth + 1);
        }
      } else if (/^M?TEXT$|^ATTRIB$/.test(e.is)) left.text += 1;
      else if (e.is === "IMAGE") left.pictures += 1;
      else if (!/^(ATTDEF|DIMENSION|LEADER|MULTILEADER|VIEWPORT|POINT|XLINE|RAY)$/.test(e.is)) left.others += 1;
    }
  };
  walk(things, [scale, 0, 0, scale, 0, 0], null, 0);
  // Without its unit it could be anything.
  left.unit = !SAID[unit];
  const layers = [...sheets.values()].map(({ name, colour, lines: some }) => ({ key: `line ${name}`, kind: "line", name, colour, shapes: [{ lines: joined(some) }] }));
  if (!layers.length) throw new Error(left.text ? "There is only text in it. Turn text into lines first" : left.others ? "There is nothing flat in it: only solids, or what this cannot read" : "There is nothing to cut in it");
  return settled(layers, left);
}
/** With zero at the front left of all of it. */
function settled(all, left) {
  const low = [Infinity, Infinity], high = [-Infinity, -Infinity], each = (f) => { for (const l of all) for (const s of l.shapes) for (const { points } of s.lines) for (const p of points) f(p); };
  each((p) => { for (const i of [0, 1]) { low[i] = Math.min(low[i], p[i]); high[i] = Math.max(high[i], p[i]); } });
  each((p) => { p[0] -= low[0]; p[1] -= low[1]; });
  return { size: [high[0] - low[0], high[1] - low[1]], layers: all, left };
}

/**
 * What is in a drawing: its size in mm, and for each colour its lines or its areas, with
 * zero at the front left. `left` counts what cannot be cut as it is.
 */
export function read(text) {
  if (DXF.test(text.slice(0, 2000))) return readDxf(text);
  if (text.startsWith("AutoCAD Binary DXF")) throw new Error("This DXF is a binary one: save it as text (ASCII)");
  const file = new DOMParser().parseFromString(text, "image/svg+xml"), from = file.documentElement;
  if (from.localName !== "svg" || file.querySelector("parsererror")) throw new Error("This is not a drawing that can be read");
  const byId = new Map([...from.querySelectorAll("[id]")].map((e) => [e.id, e])), root = copied(from, byId);
  // Its styles are its own business: in there they do not touch the app.
  const host = document.createElement("div");
  host.style.cssText = "position:fixed;left:0;top:0;width:0;height:0;overflow:hidden;opacity:0;pointer-events:none";
  host.attachShadow({ mode: "open" }).append(root);
  document.body.append(host);
  try {
    const box = root.viewBox.baseVal, has = (key) => /^\s*[\d.]+(px|mm|cm|in|pt|pc|q)?\s*$/i.test(root.getAttribute(key) || "");
    // Without a unit a drawing counts 96 to an inch, as browsers do.
    const size = ["width", "height"].map((key, i) => (has(key) ? root[key].baseVal.value : box && box.width ? [box.width, box.height][i] : 300));
    if (has("width") && !has("height") && box?.width) size[1] = size[0] * box.height / box.width;
    // Laid out with a pixel for each of its units, as a page has only 64ths of a pixel. How
    // large that really is, is worked out here.
    let scale = [1, 1];
    if (box?.width > 0 && box.height > 0) {
      scale = [size[0] / box.width, size[1] / box.height];
      if (!/^\s*none/.test(root.getAttribute("preserveAspectRatio") || "")) scale.fill(Math.min(...scale));
      size[0] = box.width; size[1] = box.height;
    }
    const paper = size.map((v) => Math.min(1e5, Math.max(1, Math.ceil(v))));
    root.removeAttribute("preserveAspectRatio");
    root.setAttribute("viewBox", `${box?.width > 0 ? `${box.x} ${box.y}` : "0 0"} ${paper.join(" ")}`);
    root.setAttribute("width", paper[0]); root.setAttribute("height", paper[1]);
    const mm = scale.map((v) => v * 25.4 / 96), corner = root.getBoundingClientRect(), layers = new Map(), left = { text: 0, pictures: 0 };
    left.text = from.querySelectorAll("text").length; left.pictures = from.querySelectorAll("image").length;
    const add = (kind, colour, shape) => { const key = `${kind} ${colour}`; if (!layers.has(key)) layers.set(key, { key, kind, colour, shapes: [] }); layers.get(key).shapes.push(shape); };
    const walk = (element) => {
      const style = getComputedStyle(element);
      if (style.display === "none") return;
      if (!SHAPES.has(element.localName)) { for (const child of element.children) if (child.localName !== "style") walk(child); return; }
      if (style.visibility !== "visible") return;
      // With zero at the bottom, as a machine has it, and not at the top.
      const m = element.getScreenCTM(), to = (x, y) => [(m.a * x + m.c * y + m.e - corner.left) * mm[0], -(m.b * x + m.d * y + m.f - corner.top) * mm[1]];
      const lines = flatten(pathOf(element), to).filter((l) => l.points.length > 1);
      if (!lines.length) return;
      const line = parseFloat(style.strokeWidth) > 0 ? hexOf(style.stroke, style.strokeOpacity) : "", area = element.localName === "line" ? "" : hexOf(style.fill, style.fillOpacity);
      if (area) add("area", area, { lines, evenodd: style.fillRule === "evenodd" });
      if (line) add("line", line, { lines });
    };
    walk(root);
    const all = [...layers.values()];
    if (!all.length) throw new Error(left.text || left.pictures ? "There is only text or pictures in it. Turn text into paths first" : "There is nothing to cut in it");
    return settled(all, left);
  } finally { host.remove(); }
}

/** What becomes of each colour unless somebody says otherwise: what is only drawn with its lines is cut, and what is filled is a picture. */
export const usualFor = (layer) => (layer.kind === "area" ? "area" : "cut");
