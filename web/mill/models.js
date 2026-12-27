// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Models as triangles, nine numbers each: STL and OBJ. (3MF is an archive, which the app opens
// before a model gets here.) And what they look like from above.

/** Triangles, and how far they reach. */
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
const modelOf = (name, bytes) => meshOf(/\.obj$/i.test(name) ? obj(bytes) : stl(bytes));
/** Turned by nine numbers, a matrix by rows, and with its lowest corner at zero. */
function turnedBy(mesh, m) {
  const { triangles: t } = mesh, out = new Float32Array(t.length);
  for (let i = 0; i < t.length; i += 3) for (let r = 0; r < 3; r += 1) out[i + r] = m[3 * r] * t[i] + m[3 * r + 1] * t[i + 1] + m[3 * r + 2] * t[i + 2];
  const { low } = meshOf(out);
  for (let i = 0; i < out.length; i += 1) out[i] -= low[i % 3];
  return meshOf(out);
}
const times = (a, b) => Array.from({ length: 9 }, (_, i) => [0, 1, 2].reduce((sum, k) => sum + a[3 * Math.floor(i / 3) + k] * b[3 * k + i % 3], 0));
/** How high a model is on a grid of places, seen from above; -1 where there is nothing. */
function heightsOf({ triangles: t, high }, step) {
  const nx = Math.ceil(high[0] / step) + 1, ny = Math.ceil(high[1] / step) + 1, out = new Float32Array(nx * ny).fill(-1);
  for (let i = 0; i < t.length; i += 9) {
    const [ax, ay, az, bx, by, bz, cx, cy, cz] = [t[i] / step, t[i + 1] / step, t[i + 2], t[i + 3] / step, t[i + 4] / step, t[i + 5], t[i + 6] / step, t[i + 7] / step, t[i + 8]], turn = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    if (turn <= 1e-12) continue;
    for (let y = Math.max(0, Math.ceil(Math.min(ay, by, cy))); y <= Math.min(ny - 1, Math.max(ay, by, cy)); y += 1) for (let x = Math.max(0, Math.ceil(Math.min(ax, bx, cx))); x <= Math.min(nx - 1, Math.max(ax, bx, cx)); x += 1) {
      const u = ((x - ax) * (cy - ay) - (y - ay) * (cx - ax)) / turn, v = ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) / turn;
      if (u < -1e-6 || v < -1e-6 || u + v > 1 + 1e-6) continue;
      const z = az + u * (bz - az) + v * (cz - az);
      if (z > out[y * nx + x]) out[y * nx + x] = z;
    }
  }
  return { nx, ny, step, left: out };
}
/**
 * Draws heights as if light fell on them from the top left: `left` in the stock's colour, what is
 * cut through dark, and in red what is higher than `goal` says.
 */
function relief(canvas, { nx, ny, step, left, goal }, thick, [r, g, b] = [214, 178, 130]) {
  canvas.width = nx; canvas.height = ny;
  const pen = canvas.getContext("2d"), picture = pen.createImageData(nx, ny), { data } = picture;
  for (let y = 0; y < ny; y += 1) for (let x = 0; x < nx; x += 1) {
    const n = y * nx + x, z = left[n], out = 4 * ((ny - 1 - y) * nx + x), at = (i, j) => Math.max(0, left[Math.min(ny - 1, Math.max(0, y + j)) * nx + Math.min(nx - 1, Math.max(0, x + i))]);
    if (z < 0 && !goal) { data[out + 3] = 0; continue; }
    const dx = (at(1, 0) - at(-1, 0)) / (2 * step), dy = (at(0, 1) - at(0, -1)) / (2 * step), light = (0.75 + 0.4 * dx - 0.4 * dy) / Math.sqrt(1 + dx * dx + dy * dy), dark = z <= 0.01 ? 0.28 : (0.62 + 0.38 * Math.min(1, z / thick)) * Math.min(1.15, Math.max(0.35, 0.35 + 0.85 * light));
    const much = goal && goal[n] >= 0 && z > goal[n] + 0.3 && [1, -1, nx, -nx].every((k) => !(goal[n + k] > z - 0.3));
    data[out] = much ? 200 : r * dark; data[out + 1] = much ? 60 : g * dark; data[out + 2] = much ? 40 : b * dark; data[out + 3] = 255;
  }
  pen.putImageData(picture, 0, 0);
}
