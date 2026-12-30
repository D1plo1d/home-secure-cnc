// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Things of several parts, each of its own filament and maybe painted, for `prepare.js`. All parts of a thing are in the
// same place as in their file, so they are turned and moved as one.

/** A binary STL of some triangles. */
function stlOf(triangles) {
  const n = triangles.length / 9, out = new ArrayBuffer(84 + 50 * n), view = new DataView(out);
  view.setUint32(80, n, true);
  for (let i = 0; i < n; i += 1) for (let k = 0; k < 9; k += 1) view.setFloat32(84 + 50 * i + 12 + 4 * k, triangles[9 * i + k], true);
  return out;
}
const joined = (lists) => { const all = new Float32Array(lists.reduce((n, l) => n + l.length, 0)); let at = 0; for (const l of lists) { all.set(l, at); at += l.length; } return all; };

/**
 * Cuts long triangles in half until none has a longer line than the engine leaves whole, as it would do that itself and
 * nobody could say then which was which. Gives them with the number of the one that each is of, and each corner as how much
 * of that one's corners is in it.
 */
function shortened(triangles, most = 39.9) {
  const out = [], of = [], places = [], far = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
  for (let i = 0; i < triangles.length; i += 9) {
    const todo = [[0, 3, 6].map((k, j) => ({ p: [...triangles.subarray(i + k, i + k + 3)], b: [0, 1, 2].map((c) => +(c === j)) }))];
    while (todo.length) {
      const t = todo.pop(), long = [0, 1, 2].map((k) => far(t[k].p, t[(k + 1) % 3].p)), k = long.indexOf(Math.max(...long));
      if (long[k] > most && out.length < 9e7) {
        const [a, b, c] = [0, 1, 2].map((j) => t[(k + j) % 3]), middle = { p: a.p.map((v, j) => Math.fround((v + b.p[j]) / 2)), b: a.b.map((v, j) => (v + b.b[j]) / 2) };
        todo.push([a, middle, c], [middle, b, c]);
        continue;
      }
      for (const { p } of t) out.push(...p);
      of.push(i / 9); places.push(t.map((v) => v.b));
    }
  }
  return { triangles: Float32Array.from(out), of, places };
}

/**
 * Paints on the picture that the engine has made for a part what its file says. `from`: what `shortened` gave, `paint`: by
 * the number of a triangle its pieces (`piecesOf`), `dots(state)`: what a dot of that is, among the bits of `mask`, `data`: what
 * is there already.
 */
function paintIn({ triangles, places, width, height }, from, paint, dots, mask, data) {
  const keep = 255 & ~mask, count = triangles.length / 9;
  // The engine has the same triangles in another order, and may begin them at another corner.
  const same = (i, j) => { for (let turn = 0; turn < 3; turn += 1) { let k = 0; while (k < 9 && triangles[9 * i + k] === from.triangles[9 * j + (k + 3 * turn) % 9]) k += 1; if (k === 9) return turn; } return -1; };
  let known = null;
  const keyOf = (t, i) => { const c = [0, 3, 6].map((k) => `${t[9 * i + k]},${t[9 * i + k + 1]},${t[9 * i + k + 2]}`), k = c.indexOf([...c].sort()[0]); return [c[k], c[(k + 1) % 3], c[(k + 2) % 3]].join(); };
  for (let i = 0; i < count; i += 1) {
    let j = count - 1 - i, turn = j * 9 < from.triangles.length ? same(i, j) : -1;
    if (turn < 0) {
      if (!known) { known = new Map(); for (let k = 0; k < from.of.length; k += 1) known.set(keyOf(from.triangles, k), k); }
      j = known.get(keyOf(triangles, i));
      if (j === undefined) continue;
      turn = same(i, j);
    }
    const pieces = paint.get(from.of[j]);
    if (!pieces || turn < 0) continue;
    // Where its corners are in dots, with the middle of each dot at a whole number, and in the triangle of the file.
    const at = [0, 1, 2].map((k) => [places[6 * i + 2 * k] * width - 0.5, places[6 * i + 2 * k + 1] * height - 0.5]), own = [0, 1, 2].map((k) => from.places[j][(k + turn) % 3]);
    // From how much of each corner of the file's something has to dots: goes by the plane that both lie in.
    const d = det3(own), put = (b) => {
      if (Math.abs(d) < 1e-12) return at[0];
      const w = [0, 1, 2].map((k) => det3(own.map((o, n) => (n === k ? b : o))) / d);
      return [0, 1].map((c) => w[0] * at[0][c] + w[1] * at[1][c] + w[2] * at[2][c]);
    };
    const inside = edges(at), [left, right] = spanOf(at, 0, width), [low, high] = spanOf(at, 1, height);
    // First with what lies around each piece, so that nothing between them is missed, and then exactly.
    for (const loose of [0.8, 0]) for (const { state, corners } of pieces) {
      const c = corners.map(put), is = edges(c), dot = dots(state), [x0, x1] = spanOf(c, 0, width), [y0, y1] = spanOf(c, 1, height);
      for (let y = Math.max(low, y0); y <= Math.min(high, y1); y += 1) for (let x = Math.max(left, x0); x <= Math.min(right, x1); x += 1) if (is(x, y) >= -loose && inside(x, y) >= -1.6) data[y * width + x] = data[y * width + x] & keep | dot;
    }
  }
  return data;
}
const det3 = ([a, b, c]) => a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
const spanOf = (p, k, most) => [Math.max(0, Math.floor(Math.min(...p.map((v) => v[k]))) - 1), Math.min(most - 1, Math.ceil(Math.max(...p.map((v) => v[k]))) + 1)];
/** How far inside a flat triangle a spot is, at least, in dots: below zero it is outside. */
function edges(p) {
  const way = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]) < 0 ? -1 : 1;
  const lines = [0, 1, 2].map((k) => { const [a, b] = [p[k], p[(k + 1) % 3]], long = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1; return [a, [-(b[1] - a[1]) * way / long, (b[0] - a[0]) * way / long]]; });
  return (x, y) => Math.min(...lines.map(([a, n]) => (x - a[0]) * n[0] + (y - a[1]) * n[1]));
}

/** What a dot of a filament is, as Cura's painter has it: 0 for that of the model. */
const dotOf = (k) => (k === null ? 0 : (k + 1) << 4);
/** The rest of a dot: where a seam is to be, in the lowest two bits, and supports, in the next two. */
const REST = 15, MARKED = { held: [12, (state) => (state === 1 || state === 2 ? state << 2 : 0)], seamed: [3, (state) => (state === 1 || state === 2 ? state : 0)] };
/** Gives all that is in a part's place on a picture a filament, and leaves the rest. */
function fillIn({ data, width }, [x, y, w, h], dot) { for (let r = y; r < y + h; r += 1) for (let i = r * width + x; i < r * width + x + w; i += 1) data[i] = data[i] & REST | dot; }

/**
 * One picture for all parts that can be seen, for the view: a part that nothing is painted on has a single dot. Each part gets
 * `spot`, where it is there: `[x, y, width, height]`. `most`: the largest that can be shown. Nothing if there is no room.
 */
function pictureOf(parts, most) {
  const plain = parts.filter((p) => !p.picture), painted = parts.filter((p) => p.picture);
  let [x, y, wide, width, height] = [0, plain.length ? Math.ceil(plain.length / 64) + 1 : 0, 0, plain.length ? 64 : 0, plain.length ? Math.ceil(plain.length / 64) + 1 : 1];
  plain.forEach((p, i) => { p.spot = [i % 64, Math.floor(i / 64), 1, 1]; });
  for (const p of painted) {
    const { width: w, height: h } = p.picture;
    if (y + h + 1 > most) { x += wide + 1; y = 0; wide = 0; }
    p.spot = [x, y, w, h];
    y += h + 1; wide = Math.max(wide, w); width = Math.max(width, x + w); height = Math.max(height, y);
  }
  if (width > most || height > most) return null;
  const data = new Uint8Array(width * height), places = new Float32Array(parts.reduce((n, p) => n + p.triangles.length, 0) / 3 * 2);
  let at = 0;
  for (const p of parts) {
    const [sx, sy, w, h] = p.spot, n = p.triangles.length / 3 * 2;
    if (p.picture) {
      for (let r = 0; r < h; r += 1) data.set(p.picture.data.subarray(r * w, (r + 1) * w), (sy + r) * width + sx);
      for (let i = 0; i < n; i += 2) { places[at + i] = (sx + p.picture.places[i] * w) / width; places[at + i + 1] = (sy + p.picture.places[i + 1] * h) / height; }
    } else {
      data[sy * width + sx] = dotOf(p.filament);
      for (let i = 0; i < n; i += 2) { places[at + i] = (sx + 0.5) / width; places[at + i + 1] = (sy + 0.5) / height; }
    }
    at += n;
  }
  return { width, height, places, data };
}
/** What is on the picture of a part there now. */
function dotsOf({ spot: [x, y, w, h] }, { width, data }) {
  const out = new Uint8Array(w * h);
  for (let r = 0; r < h; r += 1) out.set(data.subarray((y + r) * width + x, (y + r) * width + x + w), r * w);
  return out;
}

/** The triangles that lie along a line through a model, cell by cell: `axis` is that of the line. */
function gridOf(triangles, axis, box, cells) {
  const [u, v] = [(axis + 1) % 3, (axis + 2) % 3], step = [u, v].map((k) => (box[1][k] - box[0][k]) / cells || 1), grid = Array.from({ length: cells * cells }, () => []);
  const cell = (value, k, i) => Math.floor((value - box[0][k]) / step[i]);
  for (let i = 0; i < triangles.length; i += 9) {
    const a = [0, 3, 6].map((k) => triangles[i + k + u]), b = [0, 3, 6].map((k) => triangles[i + k + v]);
    const [u0, u1, v0, v1] = [cell(Math.min(...a), u, 0), cell(Math.max(...a), u, 0), cell(Math.min(...b), v, 1), cell(Math.max(...b), v, 1)];
    for (let y = Math.max(0, v0); y <= Math.min(cells - 1, v1); y += 1) for (let x = Math.max(0, u0); x <= Math.min(cells - 1, u1); x += 1) grid[y * cells + x].push(i);
  }
  /** Where a line goes in and out, from one end to the other. */
  return (p, q) => {
    const x = cell(p, u, 0), y = cell(q, v, 1), out = [];
    if (x < 0 || y < 0 || x >= cells || y >= cells) return out;
    for (const i of grid[y * cells + x]) {
      const [ax, ay, bx, by, cx, cy] = [0, 3, 6].flatMap((k) => [triangles[i + k + u] - p, triangles[i + k + v] - q]), all = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
      if (!all) continue;
      const [wa, wb] = [(bx * cy - by * cx) / all, (cx * ay - cy * ax) / all], wc = 1 - wa - wb;
      if (wa < 0 || wb < 0 || wc < 0) continue;
      out.push(wa * triangles[i + axis] + wb * triangles[i + 3 + axis] + wc * triangles[i + 6 + axis]);
    }
    return out.sort((a, b) => a - b);
  };
}
/** How much of a triangle of a thing of several parts lies on another part: by where it begins in all of them together. */
function restsOf(parts) {
  const boxes = parts.map(boxOf), grids = parts.map((t, i) => { let made; return () => (made ??= gridOf(t, 2, boxes[i], Math.min(128, Math.max(8, Math.ceil(Math.sqrt(t.length / 36)))))); }), starts = [];
  let all = 0;
  for (const t of parts) { starts.push(all); all += t.length; }
  return (at) => {
    let own = parts.length - 1;
    while (starts[own] > at) own -= 1;
    const t = parts[own], i = at - starts[own], [a, b, c] = [0, 3, 6].map((k) => [t[i + k], t[i + k + 1], t[i + k + 2]]), u = b.map((v, k) => v - a[k]), v = c.map((w, k) => w - a[k]);
    const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]], long = Math.hypot(...n) || 1;
    let on = 0;
    for (const [x, y] of SPOTS) {
      const p = a.map((w, k) => w + u[k] * x + v[k] * y + n[k] / long * 0.05);
      if (parts.some((_, j) => j !== own && [0, 1, 2].every((k) => p[k] >= boxes[j][0][k] && p[k] <= boxes[j][1][k]) && grids[j]()(p[0], p[1]).filter((z) => z < p[2]).length % 2)) on += 1;
    }
    return on / SPOTS.length;
  };
}
/** Some places in a triangle, all of which count for as much of it. */
const SPOTS = [[0.301, 0.347], [0.627, 0.183], [0.179, 0.634], [0.163, 0.171], [0.071, 0.443], [0.441, 0.067], [0.463, 0.469]];
/** Whether two boxes have anything in common, or touch. */
const meets = (a, b) => [0, 1, 2].every((k) => a[0][k] <= b[1][k] + 0.05 && b[0][k] <= a[1][k] + 0.05);
/**
 * Whether two models fit into each other as they are in their files: they touch without a gap in many places, and nowhere is
 * there both. Files that only begin at the same spot are in each other's way.
 */
function fits(a, b, boxes) {
  if (!meets(...boxes)) return false;
  const box = [0, 1].map((k) => [0, 1, 2].map((c) => (k ? Math.min : Math.max)(boxes[0][k][c], boxes[1][k][c]) + (k ? 0.05 : -0.05)));
  let [both, least, touch, seen, state] = [0, 0, 0, 0, 1];
  const chance = () => { state = (state * 48271) % 2147483647; return state / 2147483647; };
  for (let axis = 0; axis < 3; axis += 1) {
    const [u, v] = [(axis + 1) % 3, (axis + 2) % 3], [one, two] = [a, b].map((t) => gridOf(t, axis, box, 24));
    let [inOne, inTwo] = [0, 0];
    for (let n = 0; n < 400; n += 1) {
      const p = box[0][u] + chance() * (box[1][u] - box[0][u]), q = box[0][v] + chance() * (box[1][v] - box[0][v]), [x, y] = [one(p, q), two(p, q)];
      if (x.length % 2 || y.length % 2 || !(x.length + y.length)) continue;
      seen += 1;
      const spans = (l) => Array.from({ length: l.length / 2 }, (_, i) => [Math.max(l[2 * i], box[0][axis]), Math.min(l[2 * i + 1], box[1][axis])]).filter(([s, e]) => e > s), long = (l) => l.reduce((sum, [s, e]) => sum + e - s, 0), [i, j] = [spans(x), spans(y)];
      inOne += long(i); inTwo += long(j);
      for (const [s, e] of i) for (const [f, g] of j) both += Math.max(0, Math.min(e, g) - Math.max(s, f));
      if (x.some((s) => y.some((t) => Math.abs(s - t) < 0.02))) touch += 1;
    }
    least += Math.min(inOne, inTwo);
  }
  return seen > 30 && touch > seen * 0.08 && both <= Math.max(least * 0.03, 1e-9 * seen);
}
