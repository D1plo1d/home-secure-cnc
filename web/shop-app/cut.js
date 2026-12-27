// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a drawing (SVG) to what a laser cutter cuts: which of its colours are cut, and which
// are engraved, how strong and how fast for the sheet that is in, and the G-code of it.
// Fetched from the device when somebody adds a drawing; it runs beside app.js and uses what
// is there. The drawing never leaves the browser, but for the lines that are cut.

globalThis.hsCut = (() => {
  "use strict";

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
  function flatten(d, to) {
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
  function read(text) {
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

  // ------------------------------------------------------------ from lines to G-code

  const far = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  const number = (v) => String(+v.toFixed(3));
  /** Where a line at one height is inside of a shape: pairs of X, by which way its edges go. */
  function spans({ lines, evenodd }, y) {
    const cuts = [];
    for (const { points } of lines) for (let k = 0; k < points.length; k += 1) {
      const a = points[k], b = points[(k + 1) % points.length];
      if ((a[1] <= y) !== (b[1] <= y)) cuts.push([a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]), b[1] > a[1] ? 1 : -1]);
    }
    cuts.sort((a, b) => a[0] - b[0]);
    const out = []; let round = 0;
    for (const [x, way] of cuts) {
      const was = evenodd ? round % 2 : round;
      round += evenodd ? 1 : way;
      const is = evenodd ? round % 2 : round;
      if (!was && is) out.push([x, x]); else if (was && !is) out.at(-1)[1] = x;
    }
    return out;
  }
  /** In which order to cut: what is inside of something else before it falls out, and otherwise the next one along. */
  function inOrder(lines, at) {
    const boxes = lines.map((line) => { const x = line.points.map((p) => p[0]), y = line.points.map((p) => p[1]); return { line, box: [x, y].map((v) => [v.reduce((a, b) => Math.min(a, b)), v.reduce((a, b) => Math.max(a, b))]) }; });
    const within = (a, b) => a !== b && a.box.every(([low, high], i) => low >= b.box[i][0] && high <= b.box[i][1]) && a.box.some(([low, high], i) => low > b.box[i][0] || high < b.box[i][1]);
    for (const a of boxes) a.depth = boxes.length > 3000 ? 0 : boxes.filter((b) => b.line.closed && within(a, b)).length;
    const out = [], left = new Set(boxes);
    for (let depth = Math.max(0, ...boxes.map((b) => b.depth)); left.size; depth -= 1) {
      const now = new Set([...left].filter((b) => b.depth === depth));
      while (now.size) {
        let best = null, near = Infinity, turned = false;
        for (const b of now) {
          const { points, closed } = b.line, first = far(at, points[0]), last = closed ? Infinity : far(at, points.at(-1));
          if (Math.min(first, last) < near) [best, near, turned] = [b, Math.min(first, last), last < first];
        }
        now.delete(best); left.delete(best);
        const line = turned ? { ...best.line, points: best.line.points.toReversed() } : best.line;
        out.push(line); at = line.closed ? line.points[0] : line.points.at(-1);
      }
    }
    return out;
  }
  /**
   * The G-code. `jobs`: in their order, `{ do: "area" | "line", shapes, power, speed, passes, gap }`,
   * with power in % and speed in mm/s. `full` is the machine's number for full power. Everything
   * is with `M4`, so that each millimetre gets the same, also where the head slows down.
   */
  function gcode(name, jobs, full) {
    const out = ["; for a laser cutter", `; ${name.replace(/[^\x20-\x7e]/g, "?")}`, "G21", "G90", "M4 S0", "M8"];
    let at = [0, 0], seconds = 0, speed = 0;
    const s = (power) => Math.round(power / 100 * full * 10) / 10;
    const go = (p) => { if (far(at, p) > 0.001) { out.push(`G0 X${number(p[0])} Y${number(p[1])}`); seconds += far(at, p) / 150 + 0.05; at = p; } };
    const burn = (p, power) => { out.push(`G1 X${number(p[0])} Y${number(p[1])} S${s(power)}`); seconds += far(at, p) / speed; at = p; };
    for (const job of jobs) {
      speed = job.speed;
      out.push(`G1 F${number(job.speed * 60)} S0`);
      if (job.do === "area") {
        let top = 0, bottom = Infinity, back = false;
        for (const { lines } of job.shapes) for (const { points } of lines) for (const p of points) { top = Math.max(top, p[1]); bottom = Math.min(bottom, p[1]); }
        const boxes = job.shapes.map((shape) => { let low = Infinity, high = -Infinity; for (const { points } of shape.lines) for (const p of points) { low = Math.min(low, p[1]); high = Math.max(high, p[1]); } return [low, high]; });
        for (let y = bottom + job.gap / 2; y < top; y += job.gap) {
          const all = job.shapes.flatMap((shape, k) => (y > boxes[k][0] && y < boxes[k][1] ? spans(shape, y) : [])).sort((a, b) => a[0] - b[0]), one = [];
          // What lies on something else is not burnt twice.
          for (const [from, to] of all) if (one.length && from <= one.at(-1)[1] + 0.01) one.at(-1)[1] = Math.max(one.at(-1)[1], to); else if (to - from > 0.01) one.push([from, to]);
          if (!one.length) continue;
          if (back) one.reverse().forEach((span) => span.reverse());
          one.forEach(([from, to], k) => {
            // Across a small gap it goes on at the same speed, in the dark.
            if (k && Math.abs(from - at[0]) < 20) burn([from, y], 0); else go([from, y]);
            burn([to, y], job.power);
          });
          back = !back; seconds += 0.1;
        }
      } else {
        for (const { points, closed } of inOrder(job.shapes.flatMap((shape) => shape.lines), at)) {
          go(points[0]);
          for (let pass = 0; pass < job.passes; pass += 1) {
            const way = closed ? [...points.slice(1), points[0]] : pass % 2 ? points.toReversed().slice(1) : points.slice(1);
            for (const p of way) if (far(at, p) > 0.005) burn(p, job.power);
          }
        }
      }
    }
    out.splice(1, 0, `;TIME:${Math.ceil(seconds)}`);
    out.push("M9", "M5", "G0 X0 Y0", "M2", "");
    return { text: out.join("\n"), seconds };
  }

  // -------------------------------------------------------------------- the screen

  const lasers = () => shop.stations.map((station, i) => ({ station, i })).filter(({ station }) => has(station, "laser"));
  /** What somebody has found out about sheets on one laser: it is kept with the machine. */
  function sheetsOf(station) { try { const { sheets } = JSON.parse(station.sheets || "{}"); return Array.isArray(sheets) ? sheets : []; } catch { return []; } }
  async function keepSheets(i, sheets) {
    const { name, model, cura, slicing: before } = shop.stations[i], slicing = () => slicingWith({ slicing: before, sheets: JSON.stringify({ sheets }) });
    // It takes 3,000 bytes. What was not used for longest goes.
    while (sheets.length && new TextEncoder().encode(slicing()).length > 2900) sheets.pop();
    await ask("setUp", { machine: i, name: short(name), model: short(model), cura: short(cura), slicing: slicing(), settings: await ask("settings", { machine: i }) });
  }

  /** Has a person say what to do with a drawing, and puts it in the queue. Done once that is closed. */
  async function open(file) {
    const drawing = read(await file.text()), name = plain(file.name.replace(/\.svg$/i, "")), known = lasers();
    // What is only ever drawn with its lines is to be cut; what is filled is a picture.
    const made = { i: known[0].i, width: drawing.size[0], sheet: null, title: "", values: null, does: new Map(drawing.layers.map((l) => [l.key, l.kind === "area" ? "area" : "cut"])), problem: "", busy: 0 };
    const EMPTY = () => ({ cut: ["", "", 1], mark: ["", "", 1], area: ["", "", 0.1] });
    const choose = (sheet) => { made.sheet = sheet; made.title = sheet?.name || ""; made.values = sheet ? structuredClone({ ...EMPTY(), ...sheet }) : EMPTY(); };
    choose(sheetsOf(shop.stations[made.i])[0] || null);

    const root = document.createElement("div");
    root.id = "cut"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", `Cut ${name}`);
    root.innerHTML = `<style>
      #cut { position: fixed; inset: 0; z-index: 2; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
      #cut > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(2rem + env(safe-area-inset-bottom)); }
      #cut .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; } #cut .big { margin: 0; overflow-wrap: anywhere; }
      #cut canvas { display: block; width: 100%; margin-top: .9rem; border-radius: 1rem; background: var(--surface); border: 1px solid var(--line); }
      #cut .two, #cut .three { display: grid; gap: .6rem; align-items: end; grid-template-columns: 1fr 1fr; } #cut .three { grid-template-columns: repeat(3, 1fr); }
      #cut label > span { display: block; color: var(--muted); font-size: .88rem; margin-bottom: .2rem; }
      #cut .kinds { margin: .5rem 0 0; } #cut .layer { display: flex; align-items: center; gap: .6rem; } #cut .dot { width: 1.4rem; height: 1.4rem; }
      #cut input[aria-invalid="true"] { outline: 2px solid var(--brick); outline-offset: 2px; }
    </style><div></div>`;
    document.body.append(root);
    const body = root.lastElementChild;
    const NAMES = { cut: "Cut through", mark: "Mark a line", area: "Engrave" }, OF = { line: ["cut", "mark", "none"], area: ["area", "cut", "mark", "none"] };
    const used = () => [...new Set(made.does.values())].filter((v) => v !== "none").sort((a, b) => ["area", "mark", "cut"].indexOf(a) - ["area", "mark", "cut"].indexOf(b));
    const size = () => { const share = made.width / drawing.size[0]; return drawing.size.map((v) => v * share); };
    // Something only as wide as a line, or as high, has no size in the other direction.
    const wide = drawing.size[0] > 0.01;
    const COUNT = { cut: ["Times", 1, 20], mark: ["Times", 1, 20], area: ["Lines apart, mm", 0.02, 2] };

    function render() {
      const { station } = known.find((l) => l.i === made.i), sheets = sheetsOf(station), [w, h] = size(), { left } = drawing;
      const chip = (what, value, label, on) => `<button data-${what}="${esc(value)}" aria-pressed="${on}">${esc(label)}</button>`;
      const field = (id, label, value, wrong) => `<label><span>${label}</span><input type="text" inputmode="decimal" id="cut-${id}" value="${esc(value)}" autocomplete="off" ${wrong ? 'aria-invalid="true"' : ""}></label>`;
      const fits = w <= station.size[0] + 0.01 && h <= station.size[1] + 0.01;
      const notes = [left.text && `${many(left.text, "piece")} of text ${left.text === 1 ? "is" : "are"} left out: turn text into paths in the program that you draw with.`, left.pictures && `${many(left.pictures, "picture")} in it ${left.pictures === 1 ? "is" : "are"} left out.`].filter(Boolean);
      body.innerHTML = `<div class="top"><h3 class="big">${esc(name)}</h3><button class="side" data-leave>Cancel</button></div>
        <canvas width="640" height="${Math.round(Math.min(640, Math.max(160, 640 * (h || 1) / (w || 1))))}" aria-label="What is cut and engraved"></canvas>
        ${notes.length ? `<div class="needs"><p class="small">${notes.join(" ")}</p></div>` : ""}
        ${known.length > 1 ? `<div class="kinds" role="group" aria-label="On which laser">${known.map((l) => chip("laser", l.i, l.station.name, l.i === made.i)).join("")}</div>` : ""}
        <div class="group"><div><div class="two">${field("width", "Width, mm", number(wide ? w : 0))}${field("height", "Height, mm", number(h))}</div>${fits ? "" : `<p class="small danger" style="margin-top:.4rem">${esc(station.name)} cuts ${Math.round(station.size[0])} × ${Math.round(station.size[1])} mm at most.</p>`}</div></div>
        <div class="group">${drawing.layers.map((l) => `<div><div class="layer"><i class="dot" style="background:${l.kind === "area" ? l.colour : "transparent"};border:${l.kind === "area" ? "1px" : "4px"} solid ${l.kind === "area" ? "var(--line)" : l.colour}"></i><span>${l.kind === "area" ? "Areas" : "Lines"} of this colour <span class="muted small">(${l.shapes.length})</span></span></div>
          <div class="kinds" role="group" aria-label="What to do with ${l.kind === "area" ? "areas" : "lines"} in ${l.colour}">${OF[l.kind].map((v) => `<button data-do="${v}" data-layer="${l.key}" aria-pressed="${made.does.get(l.key) === v}">${NAMES[v] ? (v !== "area" && l.kind === "area" ? `${NAMES[v]} round it` : NAMES[v]) : "Leave out"}</button>`).join("")}</div></div>`).join("")}</div>
        <div class="group"><div><p>What is the sheet?</p>${sheets.length ? `<div class="kinds" role="group" aria-label="Sheets">${sheets.map((s, k) => chip("sheet", k, s.name, made.sheet === s || made.sheet?.name === s.name)).join("")}${chip("sheet", "new", "Another", !made.sheet)}</div>` : ""}
          ${made.sheet ? "" : `<label style="display:block;margin-top:.6rem"><span>What it is, and how thick</span><input type="text" id="cut-title" value="${esc(made.title)}" maxlength="40" placeholder="Birch plywood, 3 mm"></label>`}</div>
          ${used().map((what) => { const [p, v, n] = made.values[what], [label] = COUNT[what]; return `<div><p>${NAMES[what]}</p><div class="three" style="margin-top:.4rem">${field(`${what}-0`, "Power, %", p, made.missed === `${what}-0`)}${field(`${what}-1`, "Speed, mm/s", v, made.missed === `${what}-1`)}${field(`${what}-2`, label, n, made.missed === `${what}-2`)}</div></div>`; }).join("")}
          <p class="small muted">Nobody can say power and speed for your laser and your sheet, so they are left to you. Many makers have a table to begin with. Try them on a piece that you can throw away; they are remembered for the next time.</p><p class="small muted">${{ diode: "Light from a blue diode goes through clear plastic, and burns what is behind it.", co2: "Bare metal does not take a CO₂ laser's light, and throws it back." }[station.laser?.type] || ""} Never cut vinyl or PVC: its fumes are poisonous, and eat the machine.</p></div>
        <p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p>
        <div class="actions"><button class="main" data-cut ${made.busy || !fits || !used().length ? "disabled" : ""}>${made.busy ? `Sending… ${Math.floor(made.busy * 100)}%` : "Add to the queue"}</button></div>`;
      draw(body.querySelector("canvas"));
    }
    function draw(canvas) {
      const pen = canvas.getContext("2d"), [w, h] = drawing.size, scale = Math.min((canvas.width - 32) / (w || 1), (canvas.height - 32) / (h || 1)), x0 = (canvas.width - w * scale) / 2, y0 = (canvas.height + h * scale) / 2;
      const trace = (shape) => { for (const { points, closed } of shape.lines) { points.forEach(([x, y], k) => pen[k ? "lineTo" : "moveTo"](x0 + x * scale, y0 - y * scale)); if (closed) pen.closePath(); } };
      const ink = getComputedStyle(document.body).getPropertyValue("--ink");
      pen.lineJoin = pen.lineCap = "round";
      for (const pass of ["area", "mark", "cut"]) for (const layer of drawing.layers) if (made.does.get(layer.key) === pass) {
        // What is engraved is as dark as it gets on wood, whatever its colour.
        if (pass === "area") { pen.fillStyle = "#8a5a34"; pen.globalAlpha = 0.75; for (const shape of layer.shapes) { pen.beginPath(); trace(shape); pen.fill(shape.evenodd ? "evenodd" : "nonzero"); } } else {
          pen.globalAlpha = 1; pen.strokeStyle = pass === "cut" ? ink : "#8a5a34"; pen.lineWidth = pass === "cut" ? 3 : 1.5; pen.setLineDash(pass === "cut" ? [] : [6, 5]);
          pen.beginPath(); layer.shapes.forEach(trace); pen.stroke(); pen.setLineDash([]);
        }
        pen.globalAlpha = 1;
      }
    }
    const typed = (id) => { const at = $(`cut-${id}`); return at ? at.value.trim().replace(",", ".") : null; };
    /** Takes what is typed, whether all of it is there or not. */
    function gather() {
      const width = Number(typed("width")), height = Number(typed("height")), [w, h] = size();
      if (wide && width > 0 && number(width) !== number(w)) made.width = width; else if (height > 0 && h > 0 && number(height) !== number(h)) made.width *= height / h;
      const title = $("cut-title"); if (title) made.title = title.value.trim();
      for (const what of used()) for (let k = 0; k < 3; k += 1) { const v = typed(`${what}-${k}`); if (v !== null) made.values[what][k] = v; }
    }
    /** Whether all of it is there and makes sense. */
    function whole() {
      const RANGE = (what) => [[1, 100, "The power is from 1 to 100%"], [0.1, 1000, "The speed is from 0.1 to 1000 mm/s"], [COUNT[what][1], COUNT[what][2], `“${COUNT[what][0]}” is from ${COUNT[what][1]} to ${COUNT[what][2]}`]];
      made.missed = ""; made.problem = "";
      for (const what of used()) for (const [k, [low, high, says]] of RANGE(what).entries()) {
        const v = Number(made.values[what][k]);
        if (made.values[what][k] === "" || !(v >= low && v <= high) || k === 2 && what !== "area" && v % 1) { made.missed = `${what}-${k}`; made.problem = `${NAMES[what]}: ${says}.`; return false; }
        made.values[what][k] = v;
      }
      if (!made.title) { made.problem = "Say what the sheet is, so that these are found again."; return false; }
      return true;
    }
    async function put() {
      const { station } = known.find((l) => l.i === made.i), share = made.width / drawing.size[0], jobs = [];
      const scaled = (shape) => ({ ...shape, lines: shape.lines.map((l) => ({ ...l, points: l.points.map(([x, y]) => [x * share, y * share]) })) });
      for (const what of used()) {
        const [power, speed, n] = made.values[what], shapes = drawing.layers.filter((l) => made.does.get(l.key) === what).flatMap((l) => l.shapes.map((shape) => ({ ...scaled(shape), lines: scaled(shape).lines.map((line) => (l.kind === "area" ? { ...line, closed: true } : line)) })));
        jobs.push({ do: what === "area" ? "area" : "line", shapes, power, speed, passes: what === "area" ? 1 : n, gap: what === "area" ? n : 0 });
      }
      const { text } = gcode(name, jobs, station.scale), bytes = new TextEncoder().encode(text);
      made.busy = 0.001; render();
      let gone = false;
      try {
        const id = await putFile(`${name}.gcode`, bytes, (some) => { made.busy = some; const button = body.querySelector("[data-cut]"); if (button) button.textContent = `Sending… ${Math.floor(some * 100)}%`; }, () => !(gone = !root.isConnected), [made.i]);
        if (gone) return;
        await ask("endFile", { file: id });
        await putPackage({ name, copies: 1, parts: [{ name, copies: 1, files: [id] }] });
      } finally { made.busy = 0; }
      const sheet = { name: made.title, ...(made.sheet || {}), ...Object.fromEntries(used().map((what) => [what, made.values[what]])) };
      // It is in the queue already, and what is remembered is only for the next time.
      await keepSheets(made.i, [sheet, ...sheetsOf(station).filter((s) => s.name !== sheet.name)]).catch(() => {});
      leave(); look();
    }
    let leave;
    const done = new Promise((resolve) => { leave = () => { root.remove(); resolve(); }; });
    root.addEventListener("click", async (e) => {
      const b = e.target.closest("button"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      if ("leave" in d) return leave();
      gather(); made.problem = "";
      if (d.do) made.does.set(d.layer, d.do);
      if (d.laser) { made.i = +d.laser; choose(sheetsOf(shop.stations[made.i])[0] || null); }
      if (d.sheet) choose(d.sheet === "new" ? null : sheetsOf(shop.stations[made.i])[+d.sheet]);
      if ("cut" in d && whole()) {
        try { return await put(); } catch (error) { made.problem = error instanceof Refused ? REFUSAL[error.message] || error.message : error.message; }
      }
      render();
      if (made.missed) $(`cut-${made.missed}`)?.focus();
    });
    // The other side follows the one that was typed.
    root.addEventListener("change", (e) => { if (/^cut-(width|height)$/.test(e.target.id)) { gather(); render(); } });
    root.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Escape") leave(); });
    render();
    return done;
  }

  return { open, read, flatten, spans, inOrder, gcode };
})();
