// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Model files for the tests, made on the spot, and what a G-code file lays down.

/** The 12 triangles of a box. */
export function box([x, y, z], [w, d, h]) {
  const p = (i) => [x + (i & 1 ? w : 0), y + (i & 2 ? d : 0), z + (i & 4 ? h : 0)], out = [];
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) out.push([a, b, c], [a, c, e]);
  return out.map((t) => t.map(p));
}
/** A plate with a pocket from above: `at` and `size` of the plate, and of what goes into it. */
export function pocket([x, y, z], [w, d, h], [px, py, pz], [pw, pd]) {
  const top = z + h, round = (x0, y0, x1, y1, at) => [[x0, y0, at], [x1, y0, at], [x1, y1, at], [x0, y1, at]], quad = (a, b, c, e) => [[a, b, c], [a, c, e]];
  const [low, high, rim, floor] = [round(x, y, x + w, y + d, z), round(x, y, x + w, y + d, top), round(px, py, px + pw, py + pd, top), round(px, py, px + pw, py + pd, pz)];
  const out = [...quad(low[0], low[3], low[2], low[1]), ...quad(...floor)];
  for (let k = 0; k < 4; k += 1) { const n = (k + 1) % 4; out.push(...quad(low[k], low[n], high[n], high[k]), ...quad(high[k], high[n], rim[n], rim[k]), ...quad(rim[k], rim[n], floor[n], floor[k])); }
  return out;
}
export function stl(name, triangles) {
  const out = Buffer.alloc(84 + 50 * triangles.length);
  out.writeUInt32LE(triangles.length, 80);
  triangles.forEach((t, i) => t.flat().forEach((v, k) => out.writeFloatLE(v, 84 + 50 * i + 12 + 4 * k)));
  return { name, mimeType: "model/stl", buffer: out };
}
/** A 3MF file, as an archive without compression. */
export function archive(name, files) {
  const parts = [], list = [];
  let at = 0;
  for (const [path, text] of Object.entries(files)) {
    const data = Buffer.from(text), called = Buffer.from(path), head = Buffer.alloc(30), entry = Buffer.alloc(46), sum = crc(data);
    head.writeUInt32LE(0x04034b50, 0); head.writeUInt16LE(20, 4); head.writeUInt32LE(sum, 14); head.writeUInt32LE(data.length, 18); head.writeUInt32LE(data.length, 22); head.writeUInt16LE(called.length, 26);
    entry.writeUInt32LE(0x02014b50, 0); entry.writeUInt16LE(20, 6); entry.writeUInt32LE(sum, 16); entry.writeUInt32LE(data.length, 20); entry.writeUInt32LE(data.length, 24); entry.writeUInt16LE(called.length, 28); entry.writeUInt32LE(at, 42);
    parts.push(head, called, data); list.push(entry, called);
    at += head.length + called.length + data.length;
  }
  const end = Buffer.alloc(22), size = list.reduce((n, b) => n + b.length, 0), count = Object.keys(files).length;
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(count, 8); end.writeUInt16LE(count, 10); end.writeUInt32LE(size, 12); end.writeUInt32LE(at, 16);
  return { name, mimeType: "model/3mf", buffer: Buffer.concat([...parts, ...list, end]) };
}
function crc(data) {
  let c = -1;
  for (const b of data) { c ^= b; for (let k = 0; k < 8; k += 1) c = (c >>> 1) ^ (c & 1 ? 0xedb88320 : 0); }
  return ~c >>> 0;
}
/** The mesh of some triangles. `paint`: by the number of one what is said of it. */
export const mesh = (triangles, paint = {}) => `<mesh><vertices>${triangles.flat().map(([x, y, z]) => `<vertex x="${x}" y="${y}" z="${z}"/>`).join("")}</vertices><triangles>${triangles.map((_, i) => `<triangle v1="${3 * i}" v2="${3 * i + 1}" v3="${3 * i + 2}" ${paint[i] ?? ""}/>`).join("")}</triangles></mesh>`;
export const RELS = '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>';
export const doc = (objects, build) => `<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:slic3rpe="http://schemas.slic3r.org/3mf/2017/06"><resources>${objects}</resources><build>${build}</build></model>`;

/** What each tool lays down: `[tool, height, x, y, mm³ of filament / its cross-section]` for the end of each line. */
export function laid(text) {
  const out = [], at = { X: 0, Y: 0, Z: 0, E: 0 };
  let tool = 0, by = false, kind = "";
  for (const line of text.split("\n")) {
    if (/^T\d/.test(line)) tool = Number(line.slice(1)); else if (line.startsWith("M83")) by = true; else if (line.startsWith("M82")) by = false; else if (line.startsWith(";TYPE:")) kind = line.slice(6);
    else if (/^G92/.test(line)) { for (const [, a, v] of line.matchAll(/([XYZE])(-?[\d.]+)/g)) at[a] = Number(v); }
    else if (/^G[01] /.test(line)) {
      const was = { ...at };
      if (by) at.E = was.E = 0;
      for (const [, a, v] of line.matchAll(/([XYZE])(-?[\d.]+)/g)) at[a] = Number(v);
      const e = at.E - was.E;
      if (e > 0 && (at.X !== was.X || at.Y !== was.Y)) out.push({ tool, z: at.Z, x: (at.X + was.X) / 2, y: (at.Y + was.Y) / 2, x0: was.X, y0: was.Y, x1: at.X, y1: at.Y, e, kind });
    }
  }
  return out;
}
export const sum = (lines) => lines.reduce((n, l) => n + l.e, 0) * Math.PI * (1.75 / 2) ** 2;
