// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What is in a drawing (SVG): the lines and the areas of each colour, in millimetres, as they
// would be seen. The browser itself reads the file, so this is for a page and not a worker.
//
// The laser's slicer (`screen.js`) has it, and the app, which draws an assembly's sheets with it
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
/**
 * What is in a drawing: its size in mm, and for each colour its lines or its areas, with
 * zero at the front left. `left` counts what cannot be cut as it is.
 */
export function read(text) {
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
    const low = [Infinity, Infinity], high = [-Infinity, -Infinity], each = (f) => { for (const l of all) for (const s of l.shapes) for (const { points } of s.lines) for (const p of points) f(p); };
    each((p) => { for (const i of [0, 1]) { low[i] = Math.min(low[i], p[i]); high[i] = Math.max(high[i], p[i]); } });
    each((p) => { p[0] -= low[0]; p[1] -= low[1]; });
    return { size: [high[0] - low[0], high[1] - low[1]], layers: all, left };
  } finally { host.remove(); }
}

/** What becomes of each colour unless somebody says otherwise: what is only drawn with its lines is cut, and what is filled is a picture. */
export const usualFor = (layer) => (layer.kind === "area" ? "area" : "cut");
