// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Makes the shapes of the pen box, for whoever wants another size, and packs it:
//
//   node examples/pen-box/make.mjs

import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { reader } from "../../tools/assembly/pack.mjs";

const here = import.meta.dirname, { triangulate, areaOf } = reader();
const circle = (x, y, r, n = 40) => Array.from({ length: n }, (_, k) => [x + r * Math.cos(2 * Math.PI * k / n), y + r * Math.sin(2 * Math.PI * k / n)]);
const ngon = (x, y, r) => circle(x, y, r, 6);
const rect = (x, y, w, h) => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
/** Something with the same outline from `low` to `high`. */
function rise(edge, holes, low, high) {
  const out = [], quad = (a, b) => out.push([[...a, low], [...b, low], [...b, high]], [[...a, low], [...b, high], [...a, high]]);
  for (const [a, b, c] of triangulate(edge, holes)) out.push([[...a, high], [...b, high], [...c, high]], [[...a, low], [...c, low], [...b, low]]);
  for (const ring of [areaOf(edge) > 0 ? edge : edge.toReversed(), ...holes.map((h) => (areaOf(h) < 0 ? h : h.toReversed()))]) ring.forEach((a, k) => quad(a, ring[(k + 1) % ring.length]));
  return out;
}
function stl(name, ...some) {
  const all = some.flat(), out = Buffer.alloc(84 + 50 * all.length);
  out.writeUInt32LE(all.length, 80);
  all.forEach((t, k) => t.flat().forEach((v, n) => out.writeFloatLE(v, 84 + 50 * k + 12 + 4 * n)));
  writeFileSync(join(here, "parts", name), out);
}
const path = (points) => `M${points.map(([x, y]) => `${+x.toFixed(3)} ${+(-y).toFixed(3)}`).join("L")}Z`;
/** A drawing in mm, with Y going up. Red is cut, and black engraved. */
function svg(name, [w, h], cuts, engraved = []) {
  writeFileSync(join(here, "parts", name), `<svg xmlns="http://www.w3.org/2000/svg" width="${w}mm" height="${h}mm" viewBox="0 ${-h} ${w} ${h}">\n  <g fill="none" stroke="#ff0000" stroke-width="0.1">\n${cuts.map((c) => `    <path d="${path(c)}"/>`).join("\n")}\n  </g>\n${engraved.length ? `  <g fill="#000000">\n${engraved.map((c) => `    <path d="${path(c)}"/>`).join("\n")}\n  </g>\n` : ""}</svg>\n`);
}

const SIDE = 90, HIGH = 96, POST = 12, SLOT = 3.2, HOLE = 9.2, FOOT = 6, UP = FOOT + 3;
// A post, with a slot for a side on each of two sides, and a hole for a screw all through.
const slots = [[0, 0], [POST, 0], [POST, 3], [6, 3], [6, 3 + SLOT], [POST, 3 + SLOT], [POST, POST], [3 + SLOT, POST], [3 + SLOT, 6], [3, 6], [3, POST], [0, POST]];
stl("post.stl", rise(slots, [circle(HOLE, HOLE, 1.3, 24)], 0, HIGH));
// Printed with the room for the screw's head up; it goes on the other way round.
stl("foot.stl", rise(circle(7, 7, 7), [circle(7, 7, 1.7, 24)], 0, 2.6), rise(circle(7, 7, 7), [circle(7, 7, 3.2, 24)], 2.6, FOOT));
// Printed with its pegs up; it goes on the other way round.
const wide = SIDE + 4, pegs = [2 + HOLE, wide - 2 - HOLE];
stl("rim.stl", rise(rect(0, 0, wide, wide), [rect(14, 14, wide - 28, wide - 28)], 0, 5), ...pegs.flatMap((x) => pegs.map((y) => rise(circle(x, y, 1.25, 24), [], 5, 10))));
stl("screw.stl", rise(circle(0, 0, 2.75, 32), [ngon(0, 0, 1.45)], 0, 3), rise(circle(0, 0, 2.75, 32), [], 2.9, 3), rise(circle(0, 0, 1.5, 24), [], 3, 19));

const panel = [SIDE - 2 * 6.2, HIGH];
svg("side.svg", panel, [rect(0, 0, ...panel)]);
const [cx, cy] = [panel[0] / 2, 52];
// Three pencils, cut out, and a line under them.
const pencil = (x, y, long) => [[x - 4, y], [x + 4, y], [x + 4, y + long], [x, y + long + 11], [x - 4, y + long]];
svg("front.svg", panel, [rect(0, 0, ...panel), pencil(cx - 16, cy - 22, 30), pencil(cx, cy - 22, 42), pencil(cx + 16, cy - 22, 24)], [rect(cx - 24, cy - 32, 48, 4)]);
svg("base.svg", [SIDE, SIDE], [rect(0, 0, SIDE, SIDE), ...[HOLE, SIDE - HOLE].flatMap((x) => [HOLE, SIDE - HOLE].map((y) => circle(x, y, 1.6, 32)))]);

// Where a corner's part goes on each of the four, turned by a quarter more each time.
const round = ([x, y]) => [SIDE - y, x], four = (at, z, more) => [0, 90, 180, -90].map((turn) => { const place = { at: [...at.map((v) => +v.toFixed(2)), z], ...more(turn) }; at = round(at); return place; });
const kit = {
  assembly: "1.0", name: "Pen box", by: "Home Secure CNC", licence: "CC0", about: "Holds pens. Four sides of plywood in four printed posts, on rubber feet.",
  materials: {
    posts: { kind: ["PLA", "PETG"], colour: "black" },
    rim: { kind: ["PLA", "PETG"], colour: "#c8372d" },
    feet: { flexible: true },
    ply: { sheet: "Birch plywood", thick: 3 },
  },
  parts: {
    post: { name: "Post", file: "parts/post.stl", material: "posts", count: 4, print: { walls: 3 } },
    rim: { name: "Rim", file: "parts/rim.stl", material: "rim" },
    foot: { name: "Foot", file: "parts/foot.stl", material: "feet", count: 4, print: { infill: 30 } },
    base: { name: "Bottom", file: "parts/base.svg", material: "ply" },
    front: { name: "Front", file: "parts/front.svg", material: "ply" },
    side: { name: "Side", file: "parts/side.svg", material: "ply", count: 3 },
  },
  hardware: { screw: { name: "Screw, M3 × 16", file: "parts/screw.stl", count: 4 } },
  tools: ["Hex key, 2.5 mm"],
  steps: [
    { say: "Stand a post on each corner of the bottom, with its slots facing the next ones.", add: [{ part: "base", at: [0, 0, FOOT], from: [0, 0, 0] }, ...four([0, 0], UP, (turn) => ({ part: "post", turn: [0, 0, turn], from: [0, 0, 34] }))] },
    { say: "Screw them on from below, each through a foot.", mind: "Stop when the foot gives. The screw cuts its own thread, and tears it out if you go on.", view: [-32, -28],
      add: [...four([HOLE, HOLE], 0, () => ({})).map(({ at: [x, y] }) => ({ part: "foot", at: [+(x - 7).toFixed(2), +(y + 7).toFixed(2), FOOT], turn: [180, 0, 0], from: [0, 0, -16] })), ...four([HOLE, HOLE], 0.4, () => ({ hardware: "screw", from: [0, 0, -40] }))] },
    { say: "Slide the front and the sides down into the slots.", add: four([6.2, 6.1], UP, (turn) => ({ part: turn ? "side" : "front", turn: [90, 0, turn], from: [0, 0, 74] })) },
    { say: "Press the rim on. Its pegs go into the holes in the posts.", add: [{ part: "rim", at: [-2, SIDE + 2, UP + HIGH + 5], turn: [180, 0, 0], from: [0, 0, 32] }] },
  ],
};
const list = (key, items) => `  "${key}": {\n${Object.entries(items).map(([id, v]) => `    "${id}": ${JSON.stringify(v)}`).join(",\n")}\n  }`;
const { materials, parts, hardware, tools, steps, ...first } = kit;
writeFileSync(join(here, "assembly.json"), `{\n${Object.entries(first).map(([k, v]) => `  "${k}": ${JSON.stringify(v)}`).join(",\n")},\n${list("materials", materials)},\n${list("parts", parts)},\n${list("hardware", hardware)},\n  "tools": ${JSON.stringify(tools)},\n  "steps": [\n${steps.map(({ add, ...s }) => `    { ${Object.entries(s).map(([k, v]) => `"${k}": ${JSON.stringify(v)}`).join(", ")}, "add": [\n${add.map((a) => `      ${JSON.stringify(a)}`).join(",\n")}\n    ] }`).join(",\n")}\n  ]\n}\n`);
execFileSync("node", [join(here, "../../tools/assembly/pack.mjs"), here, join(here, "../pen-box.assembly")], { stdio: "inherit" });
