// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The reader of assemblies, without a browser: files that are damaged, or say what makes no
// sense; and areas with holes, as triangles.
//
//   node --test tools/assembly/test.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { filesIn, reader, zip } from "./pack.mjs";

const { read, triangulate, areaOf, serves } = reader(), example = join(import.meta.dirname, "../../examples/pen-box");
const say = (what) => new TextEncoder().encode(JSON.stringify(what));
const cube = Buffer.from(filesIn(example).find(([name]) => name.endsWith("foot.stl"))[1]);
const kit = (more = {}, files = [["a.stl", cube]]) => new Uint8Array(zip([["assembly.json", say({ assembly: "1.0", name: "Thing", materials: { m: { kind: "PLA" } }, parts: { a: { file: "a.stl", material: "m" } }, ...more })], ...files]));

test("the example is what its directory says", async () => {
  const packed = readFileSync(`${example}.assembly`);
  assert.deepEqual(packed, zip(filesIn(example)), "node examples/pen-box/make.mjs makes it anew");
  const box = await read(new Uint8Array(packed));
  assert.deepEqual(Object.values(box.parts).map((p) => [p.id, p.count]), [["post", 4], ["rim", 1], ["foot", 4], ["base", 1], ["front", 1], ["side", 3]]);
  assert.equal(box.parts.base.material.sheet, "Birch plywood, 3 mm");
  assert.deepEqual(box.parts.post.material.any, [{ kind: "PLA", colour: "#1a1a1a", finish: "" }, { kind: "PETG", colour: "#1a1a1a", finish: "" }]);
  assert.deepEqual(box.parts.foot.material.any.map((m) => m.kind), ["TPU", "TPE", "TPC", "PEBA"]);
  const rim = await box.mesh(box.parts.rim);
  assert.deepEqual([...rim.low, ...rim.high], [0, 0, 0, 94, 94, 10]);
  // The rim is turned over: what was up is down now.
  const { turn, at } = box.steps[3].add[0];
  assert.deepEqual(turn.map((v) => v + 0), [1, 0, 0, 0, -1, 0, 0, 0, -1]);
  assert.deepEqual(at, [-2, 92, 110]);
});

test("whatever is wrong is said in words", async () => {
  const fails = (bytes, words) => assert.rejects(async () => read(bytes), (e) => { assert.match(e.message, words); return true; });
  await fails(new Uint8Array(100), /no assembly/);
  await fails(new Uint8Array(zip([["a.stl", cube]])), /There is no assembly/);
  const good = kit();
  for (const cut of [good.length - 1, good.length - 30, good.length >> 1]) await fails(good.subarray(0, cut), /damaged/);
  // It says that there is less in it than there is, or that there is far more than anybody has room for.
  for (const size of [10, 0xfffffff0]) {
    const lies = kit(), view = new DataView(lies.buffer, lies.byteOffset);
    let at = lies.length - 22; at = view.getUint32(at + 16, true); view.setUint32(at + 24, size, true);
    await fails(lies, /damaged/);
  }
  for (const [more, words] of [
    [{ assembly: "2.0" }, /version 2.0/], [{ assembly: undefined }, /does not say which version/], [{ parts: {} }, /no parts/],
    [{ parts: { a: { file: "b.stl", material: "m" } } }, /“a” needs b.stl/], [{ parts: { a: { file: "a.stl" } } }, /“a” does not say what it is made of/],
    [{ parts: { a: { file: "a.stl", material: "m", count: 0.5 } } }, /count has to be a whole number/], [{ parts: { a: { file: "a.stl", material: "m", print: { infill: 300 } } } }, /infill that is not from 0 to 100/],
    [{ materials: { m: { kind: "PLA", colour: "mauvish" } } }, /a colour that is none: mauvish/], [{ materials: { m: { heat: 500 } } }, /no filament that is known does/], [{ materials: { m: { sheet: "Ply" } } }, /how thick/],
    [{ steps: [{ add: [{ part: "b" }] }] }, /Step 1 adds “b”/], [{ steps: [{ add: [{ part: "a", at: [1, 2] }] }] }, /at has to be 3 numbers/],
    [{ parts: { a: { file: "a.stl", material: "m", count: 1 } }, steps: [{ add: [{ part: "a" }, { part: "a" }] }] }, /is used 2 times, and there is one/],
    [{ parts: { a: { file: "../a.stl", material: "m" } } }, /not in the file/],
  ]) await fails(kit(more), words);
  await assert.rejects(async () => { const it = await read(kit({}, [["a.stl", new TextEncoder().encode("not a model")]])); await it.mesh(it.parts.a); }, /no surfaces/);
  // What nobody has heard of does no harm, and the machine's own settings cannot be reached.
  const odd = await read(kit({ parts: { a: { file: "a.stl", material: "m", print: { walls: 4, machine_start_gcode: "M104 S500", supports: "yes" }, wings: 2 } }, later: true }));
  assert.deepEqual(odd.parts.a.settings, { walls: 4, supports: false });
});

test("parts are milled as deep as it says, and never deeper than there is", async () => {
  const drawing = new TextEncoder().encode("<svg/>"), files = [["a.stl", cube], ["b.dxf", drawing], ["c.svg", drawing], ["d.step", drawing]];
  const parts = (b, materials = {}) => ({ assembly: "1.1", materials: { m: { kind: "PLA" }, oak: { stock: "Oak", thick: 18, size: [300, 200] }, ply: { sheet: "Ply", thick: 6 }, ...materials }, parts: { a: { file: "a.stl", material: "oak" }, b } });
  const it = await read(kit(parts({ file: "b.dxf", material: "ply", cut: { "Outline 1": "cut", "#FF0000": { mark: 0.5 }, Cups: { pocket: 6 } } }), files));
  assert.deepEqual(it.parts.b.settings.does, { "Outline 1": "cut", "#ff0000": ["mark", 0.5], Cups: ["pocket", 6] });
  assert.ok(it.materials.ply.pockets && !it.materials.ply.stock && it.materials.oak.stock && !it.materials.oak.pockets);
  assert.equal(it.materials.oak.sheet, "Oak, 18 mm");
  assert.deepEqual(it.parts.a.settings, {});
  assert.equal((await read(kit(parts({ file: "d.step", body: "Leg", material: "m" }), files))).parts.b.body, "Leg");
  for (const [b, words] of [
    [{ file: "b.dxf", material: "ply", cut: { Cups: { pocket: 7 } } }, /what to do with Cups may be/], [{ file: "b.dxf", material: "ply", cut: { Cups: { pocket: "deep" } } }, /may be/], [{ file: "b.dxf", material: "ply", cut: { Cups: { cut: 3 } } }, /may be/],
    [{ file: "c.svg", material: "ply", cut: { Cups: "cut" } }, /a colour that is none/], [{ file: "a.stl", material: "ply" }, /kind that is not known/], [{ file: "c.svg", material: "m" }, /kind that is not known/],
  ]) await assert.rejects(async () => read(kit(parts(b), files)), (e) => { assert.match(e.message, words); return true; });
  await assert.rejects(async () => read(kit(parts({ file: "a.stl", material: "x" }, { x: { stock: "Oak", thick: 0 } }), files)), /what the stock is, and how thick/);
});

test("the pen tray is what its directory says", async () => {
  const tray = join(import.meta.dirname, "../../examples/pen-tray"), packed = readFileSync(`${tray}.assembly`);
  assert.deepEqual(packed, zip(filesIn(tray)), "node tools/assembly/pack.mjs examples/pen-tray examples/pen-tray.assembly makes it anew");
  assert.deepEqual(Object.values((await read(new Uint8Array(packed))).parts).map((p) => [p.id, p.count, p.body]), [["tray", 1, "Tray"], ["bottom", 1, ""], ["foot", 4, "Foot"]]);
});

test("a material asks for what a filament can do", async () => {
  const kinds = async (m) => (await read(kit({ materials: { m } }))).parts.a.material.any.map((o) => o.kind + o.colour);
  assert.deepEqual(await kinds({ heat: 80 }), ["ABS", "ASA"]);
  assert.deepEqual(await kinds({ kind: ["PLA", "PETG", "PC"], heat: 60 }), ["PETG", "PC"]);
  assert.deepEqual(await kinds({ outdoors: true }), ["ASA", "PETG", "PCTG"]);
  assert.deepEqual(await kinds({ kind: "petg", colour: ["white", "#123456"] }), ["PETG#ffffff", "PETG#123456"]);
  const on = (kind, colour, finish = "") => ({ kind, colour, finish });
  assert.ok(serves(on("PLA", "#f4f2ec"), on("PLA", "#ffffff"), 100) && !serves(on("PLA", "#f4f2ec"), on("PLA", "#ffffff"), 0) && !serves(on("PLA", ""), on("PLA", "#ffffff"), 100));
});

test("areas with holes become triangles that cover them, and nothing else", () => {
  let seed = 11; const dice = () => (seed = seed * 48271 % 2147483647) / 2147483647;
  const star = (x, y, r, n) => Array.from({ length: n }, (_, k) => { const far = r * (0.45 + 0.55 * dice()), a = 2 * Math.PI * k / n; return [x + far * Math.cos(a), y + far * Math.sin(a)]; });
  for (let round = 0; round < 400; round += 1) {
    const cells = 1 + round % 4, size = 20, edge = round % 3 ? [[0, 0], [cells * size, 0], [cells * size, cells * size], [0, cells * size]] : [[-5, -5], [cells * size + 5, -5], [cells * size + 5, cells * size / 2], [cells * size + 9, cells * size + 6], [-5, cells * size + 6]], holes = [];
    for (let i = 0; i < cells; i += 1) for (let j = 0; j < cells; j += 1) if (dice() < 0.8) { const regular = round % 2, x = (i + 0.5) * size, y = (j + 0.5) * size; holes.push(regular ? Array.from({ length: 12 }, (_, k) => [x + 6 * Math.cos(k * Math.PI / 6), y + 6 * Math.sin(k * Math.PI / 6)]) : star(x, y, 9, 5 + round % 9)); }
    if (dice() < 0.5) holes.forEach((h) => h.reverse());
    const triangles = triangulate(edge, holes), want = Math.abs(areaOf(edge)) - holes.reduce((sum, h) => sum + Math.abs(areaOf(h)), 0);
    assert.ok(triangles.every((t) => areaOf(t) > 0));
    const got = triangles.reduce((sum, t) => sum + areaOf(t), 0);
    assert.ok(Math.abs(got - want) < 1e-6 * want, `${round}: ${got}, not ${want}, with ${holes.length} holes`);
  }
});
