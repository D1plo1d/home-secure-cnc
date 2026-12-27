// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A router in a real Chrome: a person has a part out of a STEP file milled with two tools, a
// drawing out of a DXF file cut out with a pocket in it, and an assembly made of both.
//
//   node tools/shop-sim/mill.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// The router is not there: where its tool goes is what its motors' pins say (`tools/motion-sim`).
// What G-code leaves standing is checked in `crates/hs-mill`; here that this G-code is what gets
// to the motors, with the numbers that were typed.

import { answer, check, dir, picture as shoot, pictures, start, step, tryMotors, visit } from "./harness.mjs";
import { zip } from "../assembly/pack.mjs";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const picture = (name) => shoot(page, name), parts = join(import.meta.dirname, "../step");
const sent = (name, buffer) => ({ name, mimeType: "application/octet-stream", buffer });

/** A plate of 80 by 50 mm with round ends to the right, a round pocket and a line on layers of their own, and words, which nothing is cut from. */
const dxf = (() => {
  const line = (...pairs) => pairs.flat().join("\n");
  return line([0, "SECTION", 2, "HEADER", 9, "$INSUNITS", 70, 4, 0, "ENDSEC", 0, "SECTION", 2, "ENTITIES"],
    [0, "LWPOLYLINE", 8, "Outline", 90, 4, 70, 1, 10, 0, 20, 0, 10, 55, 20, 0, 42, 1, 10, 55, 20, 50, 10, 0, 20, 50],
    [0, "CIRCLE", 8, "Cup", 10, 40, 20, 25, 40, 12], [0, "LINE", 8, "Fold", 10, 10, 20, 8, 11, 10, 21, 42],
    [0, "TEXT", 8, "Notes", 10, 1, 20, 1, 40, 3, 1, "Oak"], [0, "ENDSEC", 0, "EOF", ""]);
})();
/** Where the middle of the tool was, from the front left corner of the stock and its top, while it went through something. */
const wentTo = (lines, zero) => { const out = []; for (let k = 0; k < lines.length; k += 5) out.push([lines[k + 2] - zero[0], lines[k + 3] - zero[1], lines[k + 4] - zero[2]]); return out; };
const box = (some) => [0, 1].flatMap((k) => { const v = some.map((p) => p[k]); return [Math.min(...v), Math.max(...v)]; });
const near = (a, b, by) => a.length === b.length && a.every((v, k) => Math.abs(v - b[k]) <= by);

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "8" });
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const bed = async (press = "") => (await fetch(`http://localhost:${port}/bed/0${press}`)).json();
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet"), setup = app.locator("#setup"), mill = app.frameLocator("#miller").locator("#mill");
  const press = (label) => card.getByRole("button", { name: label }).click();
  const fill = async (values) => { for (const [id, value] of Object.entries(values)) await mill.locator(`#mill-${id}`).fill(String(value)); };
  const says = (text) => mill.getByText(text).first().waitFor({ timeout: 60000 });

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A CNC router or mill" }).click();
  await answer(app, { how: "cartesian", ends: "none", top: "none", size0: 300, size1: 180, size2: 45, microsteps: 16, steps: "200", "turn-x": 4, "turn-y": 4, "turn-z": 4, speed: 30, accel: 200, "speed-z": 10, "accel-z": 50, spin: 18000 });
  await setup.locator("[data-save]").click();
  await setup.getByText("1. Move each motor").waitFor();
  await tryMotors(app, [0, 1, 2]);
  await setup.getByRole("button", { name: "It works" }).click();
  await press("It is empty");

  // ---- a model

  // There is nothing here that prints, so nobody is asked how.
  await app.locator("#files").setInputFiles([sent("holder.step", readFileSync(join(parts, "holder.step")))]);
  await says("60 × 40 × 12 mm");
  await picture("model");
  await mill.getByRole("button", { name: "Tip forward" }).click();
  await says("60 × 12 × 40 mm");
  check(await mill.locator("#mill-thick").inputValue() === "40", "the stock is as thick as it is high");
  for (let k = 0; k < 3; k += 1) await mill.getByRole("button", { name: "Tip forward" }).click();
  await says("60 × 40 × 12 mm");
  const see = mill.getByRole("button", { name: "See what comes out" });
  await see.click();
  await says("Say what the stock is");
  await fill({ title: "Walnut", thick: 11, "0-width": 6, "0-reach": 10, "0-depth": 3, "0-turns": 12000, "0-feed": 1500, "0-plunge": 400 });
  await see.click();
  await says("The stock is less thick than the model is high: 12 mm");
  await fill({ thick: 12, "0-turns": 24000 });
  await see.click();
  await says("“Turns a minute” is from 1 to 18000");
  await fill({ "0-turns": 12000 });
  await see.click();
  // Its cutting edge ends before the bottom does.
  await says("End mill, 6 mm would go 12.3 mm deep, and cuts only 10 mm");
  check(await mill.getByRole("button", { name: "Add to the queue" }).isDisabled(), "that cannot be made");
  await mill.getByRole("button", { name: "Change" }).click();
  await fill({ "0-reach": 22 });
  await mill.getByRole("button", { name: "Add a tool" }).click();
  await mill.getByRole("button", { name: "More settings" }).click();
  await fill({ "1-width": 3, "1-reach": 15, "1-depth": 1.5, "1-turns": 15000, "1-feed": 1500, "1-plunge": 400, "1-fine": 20 });
  await picture("tools");
  await see.click();
  await says("2. Ball nose, 3 mm");
  await says("In red is what these tools do not get to");
  await picture("comes-out");
  await mill.getByRole("button", { name: "Add to the queue" }).click();
  await mill.waitFor({ state: "detached", timeout: 30000 });
  step("a STEP file becomes G-code for a mill, and what the tools cannot do is said before");

  await card.getByText("Where is it?").waitFor({ timeout: 20000 });
  await bed("/corner");
  await press("It is there");
  await card.getByText("Clamp the stock: Walnut, 12 mm, and put in the end mill, 6 mm.").waitFor({ timeout: 20000 });
  await card.getByText("Later it asks for the ball nose, 3 mm.").waitFor();
  await picture("set-up");
  await press("Move or set the zero");
  await sheet.getByRole("button", { name: "X →" }).click();
  await page.waitForTimeout(500);
  for (let n = 0; n < 2; n += 1) { await sheet.getByRole("button", { name: "Z ↓" }).click(); await page.waitForTimeout(700); }
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await sheet.getByRole("button", { name: "Z", exact: true }).click();
  await sheet.getByRole("button", { name: "Done" }).click();
  const zero = (await bed()).at, t0 = Date.now();
  await press("Start cutting");
  await card.getByText("Put in the ball nose, 3 mm").waitFor({ timeout: 150000 });
  await picture("next-tool");
  const rough = wentTo((await bed()).lines, zero), through = rough.filter((p) => p[2] < -12), low = Math.min(...rough.map((p) => p[2]));
  check(Math.abs(low + 12.3) < 0.03, `0.3 mm into what is under it: ${low}`);
  // Round it on the outside, 3 mm from it once it was 3.2; and the hole, 3 mm inside of it.
  const [x0, x1, y0, y1] = box(through).map((v, k) => v + (k % 2 ? -0.2 : 0.2)), mid = [x0 + 3 + 48, y0 + 3 + 18], hole = through.filter((p) => Math.hypot(p[0] - mid[0], p[1] - mid[1]) < 5);
  check(near([x1 - x0, y1 - y0], [66, 46], 0.1), `it is cut out where it ends: ${x1 - x0} by ${y1 - y0}`);
  check(hole.length > 10 && near(box(hole), [mid[0] - 2, mid[0] + 2, mid[1] - 2, mid[1] + 2], 0.1), `the hole is 10 mm wide: ${box(hole)}`);
  check(through.every((p) => hole.includes(p) || Math.hypot(Math.max(x0 + 3 - p[0], 0, p[0] - x1 + 3), Math.max(y0 + 3 - p[1], 0, p[1] - y1 + 3)) > 2.95), "and nowhere else does it go through");
  const pocket = rough.filter((p) => Math.abs(p[2] + 6) < 0.02 && p[0] > x0 + 10 && p[0] < x0 + 35 && p[1] > y0 + 10 && p[1] < y0 + 30);
  check(near(box(pocket), [x0 + 14, x0 + 34, y0 + 14, y0 + 28], 0.1), `the pocket is where it was drawn: ${box(pocket)} from ${x0},${y0}`);
  await press("Carry on");
  await card.getByText("holder is done").waitFor({ timeout: 400000 });
  const all = wentTo((await bed()).lines, zero).slice(rough.length), back = all.filter((p) => p[2] < -0.02);
  // The ball rides on the round edge: its middle is as far from the middle of that as both are round.
  const on = back.filter((p) => p[1] > y0 + 3 + 34 + 0.5 && p[1] < y0 + 3 + 41 && p[0] > x0 + 6 && p[0] < x1 - 6 && p[2] > -5);
  const off = on.map((p) => Math.hypot(p[1] - (y0 + 3 + 34), p[2] + 1.5 + 6) - 7.5);
  check(on.length > 200 && Math.max(...off.map(Math.abs)) < 0.06, `it follows the round edge: ${on.length} places, off by ${Math.min(...off)} to ${Math.max(...off)}`);
  await picture("done");
  console.log(`    cut in ${Math.round((Date.now() - t0) / 1000)} s`);
  await press("It came out well");
  step("it is cut out as it was drawn, with the next tool where the G-code changes it");

  // ---- a drawing

  await app.locator("#files").setInputFiles([sent("plate.dxf", Buffer.from(dxf))]);
  await says("80 × 50 mm");
  await says("Layer “Outline”");
  await says("1 piece of text is left out");
  const does = (layer, what) => mill.getByRole("group", { name: `What to do with layer ${layer}` }).getByRole("button", { name: what }).click();
  await does("Cup", "Pocket");
  await does("Fold", "Line");
  await picture("drawing");
  check(await mill.locator("#mill-0-feed").inputValue() === "1500" && await mill.locator("#mill-1-width").inputValue() === "3", "the stock's numbers are remembered");
  await fill({ thick: 9 });
  await see.click();
  await says("Say how deep that is");
  const deep = mill.locator('[id^="mill-deep-"]');
  check(await deep.count() === 2, "a pocket and a line are as deep as somebody says");
  await deep.nth(0).fill("4"); await deep.nth(1).fill("1");
  await see.click();
  await mill.getByRole("button", { name: "Add to the queue" }).waitFor({ timeout: 60000 });
  await picture("drawing-comes-out");
  await mill.getByRole("button", { name: "Change" }).click();
  await mill.getByRole("button", { name: "Cancel" }).click();
  await mill.waitFor({ state: "detached" });
  step("a DXF drawing is cut by its layers, and the tools for a stock are remembered");

  // ---- what is in a STEP file

  // The file is in inches, and one of its parts is turned and moved in it.
  const inIt = await app.locator("body").evaluate(async (_, bytes) => {
    const [{ bodies }] = await readStep([{ name: "pair.step", data: Uint8Array.from(bytes) }]);
    return bodies.map(({ name, colour, triangles }) => { const of = (k) => { let low = Infinity, high = -Infinity; for (let n = k; n < triangles.length; n += 3) { low = Math.min(low, triangles[n]); high = Math.max(high, triangles[n]); } return [low, high]; }; return { name, colour, box: [0, 1, 2].flatMap(of) }; });
  }, [...readFileSync(join(parts, "pair.step"))]);
  check(inIt.length === 2 && inIt[0].name === "Base" && near(inIt[0].box, [0, 50, 0, 30, 0, 10], 0.001) && inIt[0].colour === "#1966cc", `the base is where it was drawn: ${JSON.stringify(inIt)}`);
  check(inIt[1].name === "Peg" && near(inIt[1].box, [41, 49, 6, 14, 10, 30], 0.05), `the peg is turned and moved: ${JSON.stringify(inIt[1])}`);
  const bad = await app.locator("body").evaluate(() => readStep([{ name: "bad.step", data: new TextEncoder().encode("ISO-10303-21; nothing of the kind") }]).catch((e) => e.message));
  check(/^bad\.step: /.test(bad), `and what is none is said to be: ${JSON.stringify(bad)}`);
  step("a STEP file's bodies have their names, their colours and their places, in mm");

  // ---- an assembly

  const kit = { assembly: "1.1", name: "Stand", materials: { oak: { stock: "Oak", thick: 10 }, ply: { sheet: "Walnut", thick: 9 }, black: { kind: "PLA" } },
    parts: { base: { name: "Base", file: "pair.step", body: "Base", material: "oak" }, plate: { name: "Plate", file: "plate.dxf", material: "ply", count: 2, cut: { Outline: "cut", Cup: { pocket: 4 }, Fold: "mark" } }, peg: { name: "Peg", file: "pair.step", body: "Peg", material: "black" } },
    steps: [{ say: "Lay the plates on the base.", add: [{ part: "base" }, { part: "plate", at: [0, 0, 10] }, { part: "plate", at: [0, 0, 19] }] }, { add: [{ part: "peg" }] }] };
  const file = (more = {}) => sent("stand.assembly", zip([["assembly.json", Buffer.from(JSON.stringify({ ...kit, ...more }))], ["pair.step", readFileSync(join(parts, "pair.step"))], ["plate.dxf", Buffer.from(dxf)]])), screen = app.locator("#kit");
  await app.locator("#files").setInputFiles([file({ parts: { base: { ...kit.parts.base, body: "Bass" } }, steps: [] })]);
  await app.getByText("“Base” needs “Bass”, which is not in pair.step. In it: Base, Peg").waitFor({ timeout: 30000 });
  await app.locator("#files").setInputFiles([file()]);
  await screen.getByText("Router knows how to mill it").waitFor({ timeout: 30000 }).catch(() => screen.getByText("knows how to mill it").waitFor({ timeout: 1000 }));
  await screen.getByText(/You are asked which tools .* has for it/).waitFor();
  await screen.getByText("There is no printer here").waitFor();
  await picture("assembly");
  await screen.getByRole("button", { name: "Look at the instructions" }).click();
  await page.waitForTimeout(800);
  for (let k = 0; k < 2; k += 1) { await app.locator("#book footer .main").click(); await page.waitForTimeout(900); await picture(`book-${k}`); }
  await page.keyboard.press("Escape");
  await app.locator("#book").waitFor({ state: "detached" }).catch(() => {});
  await screen.getByRole("button", { name: /^Make/ }).click();
  await says("Oak, 10 mm");
  await picture("asks");
  await fill({ "0-width": 6, "0-reach": 22, "0-depth": 2, "0-turns": 12000, "0-feed": 1200, "0-plunge": 300 });
  while (await mill.getByRole("button", { name: "Without this tool" }).count()) await mill.getByRole("button", { name: "Without this tool" }).last().click();
  await mill.getByRole("button", { name: "Go on" }).click();
  await screen.waitFor({ state: "detached", timeout: 90000 });
  await app.getByText("Stand is in the queue").waitFor();
  const queued = await app.locator("body").evaluate(() => ({ parts: shop.packages.find((p) => p.name === "Stand").parts, files: shop.files }));
  const needs = (name) => queued.files.find((f) => f.id === queued.parts.find((p) => p.name === name)?.files[0])?.needs;
  check(needs("Base")?.sheet === "Oak, 10 mm" && needs("Base").kind === "mill" && needs("Base").tools === 1, `the base is milled out of oak: ${JSON.stringify(queued)}`);
  check(needs("Plate")?.sheet === "Walnut, 9 mm" && queued.parts.find((p) => p.name === "Plate").pieces[0].count === 2, "both plates come out of one sheet");
  await app.locator("body").evaluate(() => scrollTo(0, 1e5));
  await picture("queue");
  step("an assembly has parts milled out of a STEP file's bodies and a DXF drawing, and asks only for what is not known");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: join(pictures || dir, "failure.png") }).catch(() => {});
  if (running) console.log(running.said().split("\n").slice(-6).join("\n"));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
