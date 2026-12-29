// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A laser cutter in a real Chrome: a person sets one up, lays a sheet in, cuts a file from
// LightBurn, opens the lid in the middle of it, and cuts and engraves a drawing.
//
//   node tools/shop-sim/laser.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// The laser is not there: what it burns is what its pins say (`tools/motion-sim`).

import { answer, check, dir, file, picture as shoot, pictures, start, step, tryOut, visit } from "./harness.mjs";
import { zip } from "../assembly/pack.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, name);

/** A sign with a hole in it, as LightBurn 1.7 writes it. */
const sign = (power) => ["; LightBurn 1.7.03", "; GRBL device profile, absolute coords", "; Bounds: X0 Y0 to X80 Y50", "G00 G17 G40 G21 G54", "G90", "M4",
  "; Cut @ 1500 mm/min, 80% power", "M8", "G0 X50Y25", "G91", `G3X0Y0I-10S${power}F1500`, "G90", "G0 X0Y0", "G91", `G1X80S${power}F1500`, "G1Y50", "G1X-80", "G1Y-50", "M9", "G1S0", "M5", "G90", "; return to user-defined finish pos", "G0 X0Y0", "M2", ""].join("\n");

/** A tag of 60 by 40 mm with a hole, a square ring filled in, words, and things that a drawing should not have. */
const tag = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="80mm" height="60mm" viewBox="0 0 160 120">
  <script>globalThis.gotcha = 1</script><style>.c { fill: none; stroke: #f00; stroke-width: .2 } body { display: none }</style>
  <defs><path id="ring" fill-rule="evenodd" d="M0 0h32v32H0zM8 8v16h16V8z"/></defs>
  <g transform="translate(10 10)" onclick="globalThis.gotcha = 1"><rect class="c" width="120" height="80" rx="6"/><circle class="c" cx="16" cy="16" r="6"/>
  <use xlink:href="#ring" x="54" y="24"/><text x="70" y="70">Hi</text><image href="x.png" onerror="globalThis.gotcha = 1"/></g></svg>`;
async function fill(cut, values) {
  for (const [id, value] of Object.entries(values)) await cut.locator(`#cut-${id}`).fill(String(value));
}

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "6" });
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const bed = async (press = "") => (await fetch(`http://localhost:${port}/bed/0${press}`)).json();
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet"), setup = app.locator("#setup");
  const press = (label) => card.getByRole("button", { name: label }).click();

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A laser cutter" }).click();
  await picture("asks");
  const asked = await answer(app, {
    how: "corexy", lifts: "false", ends: "xy", size0: 400, size1: 300, microsteps: 16, steps: "200", "turn-x": 40, "turn-y": 40, "end-x": 0, "end-y": 300,
    speed: 400, accel: 3000, type: "co2", cycle: "0.0001", most: 80, least: 5, lid: "^!", cooling: "none",
  });
  check(asked.length >= 15, `it asks for what nobody can know: ${asked}`);
  await picture("answered");
  await setup.locator("[data-save]").click();
  await setup.getByText("A CO₂ tube has to have something that says that it is cooled").waitFor();
  await setup.locator('#su-cooling [data-v="^!"]').click();
  await setup.locator("[data-save]").click();
  await setup.getByText("Press each switch by hand").waitFor();
  // Its lid and its chiller are tried as well.
  await setup.getByText("Shut", { exact: true }).waitFor();
  await bed("/lid");
  await setup.getByText("Open", { exact: true }).waitFor();
  await picture("lid");
  await bed("/lid");
  await bed("/chiller");
  await setup.getByText("It is not cooled").waitFor();
  await bed("/chiller");
  await tryOut(app, port, 0, { motors: 2, paper: false });
  await setup.getByRole("button", { name: "It works" }).click();
  await card.getByText("400 × 300").waitFor({ timeout: 1000 }).catch(() => {});
  step("a CO₂ laser is set up from nothing, not without cooling, and its lid and its cooling are tried too");

  await press("It is empty");
  await app.locator("#files").setInputFiles([file("strong.gc.nc", sign(8000)), file("sign.nc", sign(800))]);
  const go = sheet.getByRole("button", { name: /^Make / });
  await go.waitFor({ timeout: 30000 });
  await sheet.getByRole("switch").click();
  await sheet.getByText("80 × 50 mm, for a laser").first().waitFor();
  await go.click();
  await app.getByText("Written for a laser whose full power is at least S8000").waitFor();
  await card.getByText("Its strongest line has 80% power").waitFor();
  await picture("set-up");
  step("a file of a laser with other numbers is not cut, and one that suits it waits for a person");

  // It never begins by itself, nor at one press.
  await card.getByRole("button", { name: "Move or set the zero" }).click();
  check(await sheet.getByText("Touch off").count() === 0 && await sheet.getByText("Z ↑").count() === 0, "nothing goes up or down");
  await sheet.getByRole("button", { name: "by 10 mm" }).click();
  await sheet.getByRole("button", { name: "X →" }).click();
  for (let n = 0; n < 4; n += 1) { await page.waitForTimeout(400); await sheet.getByRole("button", { name: "Y ↓" }).click(); }
  await page.waitForTimeout(900);
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await picture("moves");
  await sheet.getByRole("button", { name: "Done" }).click();
  const zero = (await bed()).at;
  await press("Show the edge");
  let far = zero[0];
  for (let n = 0; n < 200; n += 1) {
    const now = await bed();
    check(!now.lit, "it goes round in the dark");
    far = Math.max(far, now.at[0]);
    if (far > zero[0] + 70 && Math.hypot(now.at[0] - zero[0], now.at[1] - zero[1]) < 0.1) break;
    await page.waitForTimeout(20);
  }
  check(Math.abs(far - zero[0] - 80) < 3, `it goes round the edge: ${far - zero[0]}`);
  check((await bed()).lines.length === 0, "and burns nothing");
  await bed("/lid");
  await card.getByText("the lid is open").waitFor();
  await press("Start cutting");
  await press("I am next to it: start");
  await app.getByText("It is open: shut the lid or the door first").waitFor();
  await bed("/lid");
  await page.waitForTimeout(400);
  await press("Start cutting");
  await page.waitForTimeout(500);
  check((await bed()).state === "idle", "one press is not enough");
  await press("I am next to it: start");
  await card.getByText("Cutting").waitFor({ timeout: 30000 });
  step("it shows the edge without its beam, and begins only with the lid shut and at the second press");

  for (let n = 0; n < 400 && (await bed()).lines.length < 400; n += 1) await page.waitForTimeout(20);
  await picture("cutting");
  await bed("/lid");
  await card.getByText("The lid was opened").waitFor({ timeout: 10000 });
  await picture("lid-open");
  let now = await bed();
  const before = now.lines.length;
  await page.waitForTimeout(600);
  now = await bed();
  check(!now.lit && now.lines.length === before, "nothing burns with the lid open");
  await bed("/lid");
  await page.waitForTimeout(400);
  await press("Carry on");
  await card.getByText("is done").waitFor({ timeout: 60000 });
  const lines = (await bed()).lines, xs = lines.filter((_, k) => k % 5 === 0 || k % 5 === 2), ys = lines.filter((_, k) => k % 5 === 1 || k % 5 === 3);
  const size = [Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)];
  check(Math.abs(size[0] - 80) < 0.5 && Math.abs(size[1] - 50) < 0.5, `what it cut is the right size: ${size}`);
  await picture("done");
  step("opened in the middle of a cut it goes dark, waits, and goes on; the sign is 80 by 50 mm");

  // ---- a drawing

  await press("It came out well");
  await app.locator("#files").setInputFiles([{ name: "tag.svg", mimeType: "image/svg+xml", buffer: Buffer.from(tag) }]);
  const cutter = app.frameLocator("#cutter"), cut = cutter.locator("#cut");
  await cut.waitFor({ timeout: 20000 });
  check(await cut.locator("#cut-width").inputValue() === "60" && await cut.locator("#cut-height").inputValue() === "40", "it is as large as the drawing says");
  await cut.getByText("1 piece of text is left out").waitFor();
  check(!await app.locator("body").evaluate(() => globalThis.gotcha) && !await cutter.locator("body").evaluate(() => globalThis.gotcha), "nothing in a drawing runs");
  await cut.locator("[data-cut]").click();
  await cut.getByText("The power is from 1 to 100%").waitFor();
  await picture("drawing");
  await fill(cut, { "cut-0": 80, "cut-1": 20, "area-0": 30, "area-1": 200, "area-2": 0.2, title: "Birch, 3 mm" });
  await picture("drawing-said");
  await cut.locator("[data-cut]").click();
  await cut.waitFor({ state: "detached", timeout: 30000 });
  await card.getByText("Set up for tag").waitFor({ timeout: 20000 });
  await press("Start cutting");
  await press("I am next to it: start");
  await card.getByText("tag is done").waitFor({ timeout: 120000 });
  await picture("drawing-done");
  const burnt = (await bed()).lines, at = zero.slice(0, 2);
  const parts = Array.from({ length: burnt.length / 5 }, (_, k) => burnt.slice(5 * k, 5 * k + 4).map((v, i) => v - at[i % 2]));
  const all = (f) => parts.flatMap(([a, b, c, d]) => [f([a, b]), f([c, d])]);
  const near = (v, want, what) => check(Math.abs(v - want) < 0.3, `${what}: ${v}, not ${want}`);
  near(Math.min(...all(([x]) => x)), 0, "its left"); near(Math.max(...all(([x]) => x)), 60, "its right");
  near(Math.min(...all(([, y]) => y)), 0, "its front"); near(Math.max(...all(([, y]) => y)), 40, "its back");
  // The hole, 3 mm wide at 8 mm from the top left corner, is cut before the outside.
  const hole = parts.findIndex(([x, y]) => Math.abs(Math.hypot(x - 8, y - 32) - 3) < 0.1), edge = parts.findIndex(([, y, , d]) => y < 0.1 && d < 0.1);
  check(hole >= 0 && edge > hole, `the hole comes before the outside: ${hole}, ${edge}`);
  // The square ring is engraved, and not what is inside of it.
  const inside = (x0, x1, y0, y1) => parts.filter(([a, b, c, d]) => Math.min(a, c) > x0 && Math.max(a, c) < x1 && Math.min(b, d) > y0 && Math.max(b, d) < y1).length;
  check(inside(25, 45, 9, 31) > 80, "the ring is engraved");
  check(inside(31.2, 38.8, 16.2, 23.8) === 0, "and what is inside of it is not");
  step("a drawing is cut and engraved: its size, its hole first, and nothing where nothing should be");

  // The same out of a DXF file, in inches, by its layers: a plate with a round hole, and a circle that nobody wants.
  await press("It came out well");
  const dxf = [0, "SECTION", 2, "HEADER", 9, "$INSUNITS", 70, 1, 0, "ENDSEC", 0, "SECTION", 2, "ENTITIES", 0, "LWPOLYLINE", 8, "Edge", 90, 4, 70, 1, 10, 1, 20, 1, 10, 3, 20, 1, 10, 3, 20, 2, 10, 1, 20, 2,
    0, "CIRCLE", 8, "Edge", 10, 2, 20, 1.5, 40, 0.25, 0, "CIRCLE", 8, "Guides", 10, 2, 20, 1.5, 40, 0.4, 0, "ENDSEC", 0, "EOF", ""].join("\n");
  await app.locator("#files").setInputFiles([file("plate.dxf", dxf)]);
  await cut.getByText("Layer “Guides”").waitFor();
  await cut.getByRole("group", { name: /Guides/ }).getByRole("button", { name: /Leave/ }).click();
  check(await cut.locator("#cut-width").inputValue() === "50.8" && await cut.locator("#cut-height").inputValue() === "25.4", "inches are 25.4 mm");
  await picture("dxf");
  await cut.locator("[data-cut]").click();
  await cut.waitFor({ state: "detached", timeout: 30000 });
  await press("Start cutting");
  await press("I am next to it: start");
  await card.getByText("plate is done").waitFor({ timeout: 120000 });
  const plate = (await bed()).lines.filter((_, k) => k % 5 < 4).map((v, k) => v - at[k % 2]), along = (k) => plate.filter((_, n) => n % 2 === k);
  near(Math.max(...along(0)) - Math.min(...along(0)), 50.8, "its width"); near(Math.max(...along(1)) - Math.min(...along(1)), 25.4, "its height");
  const rounds = plate.flatMap((v, k) => (k % 2 ? [] : [Math.hypot(v - 25.4, plate[k + 1] - 12.7)])).filter((r) => r < 12);
  check(rounds.length > 20 && rounds.every((r) => Math.abs(r - 6.35) < 0.15), `the hole is where it was drawn, and nothing else is: ${Math.min(...rounds)} to ${Math.max(...rounds)}`);
  step("a DXF drawing is cut by its layers, in the unit that it says");

  // Its lines are where Chrome itself draws them, whatever letters a path is written with.
  const astray = await cutter.locator("body").evaluate(() => {
    let seed = 7; const dice = (n) => { seed = (seed * 48271) % 2147483647; return seed % n; };
    const n = () => `${dice(2) ? "-" : ""}${dice(90)}${dice(2) ? `.${dice(99)}` : ""}`, wrong = [];
    const LONG = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2 };
    for (let k = 0; k < 100; k += 1) {
      let d = `M${n()} ${n()}`;
      for (let m = 0; m < 8; m += 1) {
        const letter = "LHVCSQTAZMlhvcsqtazm"[dice(20)], what = letter.toUpperCase();
        // The flags of an arc without anything between them, as programs that save space write it.
        // Very thin ones Chrome itself only has to a tenth of a millimetre.
        if (what === "A") d += `${letter}${20 + dice(60)} ${20 + dice(60)} ${dice(180)} ${dice(2)}${dice(2)}${n()} ${n()}`;
        else d += letter + Array.from({ length: LONG[what] || 0 }, n).join(dice(2) ? "," : " ");
      }
      const path = document.createElementNS("http://www.w3.org/2000/svg", "path"); path.setAttribute("d", d);
      const lines = flatten(d, (x, y) => [x, y]);
      const long = lines.reduce((sum, { points, closed }) => points.reduce((s, p, i) => s + (i ? Math.hypot(p[0] - points[i - 1][0], p[1] - points[i - 1][1]) : closed ? Math.hypot(p[0] - points.at(-1)[0], p[1] - points.at(-1)[1]) : 0), sum), 0), really = path.getTotalLength();
      const there = []; for (let at = 0; at <= really + 0.1; at += 0.1) { const { x, y } = path.getPointAtLength(at); there.push([x, y]); }
      const off = lines.some(({ points }) => points.length > 1 && points.some(([x, y]) => !there.some(([a, b]) => Math.hypot(a - x, b - y) < 0.15)));
      if (off || Math.abs(long - really) > 0.002 * really + 0.02) wrong.push(`${d}: ${long.toFixed(2)}, not ${really.toFixed(2)}${off ? ", and off the line" : ""}`);
    }
    return wrong;
  });
  check(!astray.length, `${astray.length} paths are not where they should be: ${astray.slice(0, 3).join(" | ")}`);
  step("a hundred paths of all kinds are where the browser itself draws them");

  // What was said of the sheet is there the next time, and it can be made larger.
  await press("It came out well");
  await app.locator("#files").setInputFiles([{ name: "tag.svg", mimeType: "image/svg+xml", buffer: Buffer.from(tag) }]);
  await cut.waitFor();
  check(await cut.locator("#cut-cut-0").inputValue() === "80" && await cut.locator("#cut-area-2").inputValue() === "0.2", "the sheet is remembered");
  await cut.locator("#cut-width").fill("500"); await cut.locator("#cut-width").press("Tab");
  await cut.getByText("400 × 300 mm at most").waitFor();
  check(Math.abs(Number(await cut.locator("#cut-height").inputValue()) - 333.333) < 0.01, "its height goes with it");
  await cut.getByRole("button", { name: "Cancel" }).click();
  step("the sheet's numbers are remembered, and what is too large is not taken");

  // Nor is anybody asked for them if the sheet is in an assembly, and as many parts as fit are cut from one.
  const square = `<svg xmlns="http://www.w3.org/2000/svg" width="90mm" height="90mm" viewBox="0 0 90 90"><rect width="90" height="90" fill="none" stroke="red"/></svg>`;
  await app.locator("#files").setInputFiles([{ name: "tiles.assembly", mimeType: "application/zip", buffer: zip([["assembly.json", Buffer.from(JSON.stringify({ assembly: "1.0", name: "Tiles", materials: { birch: { sheet: "Birch", thick: 3 } }, parts: { tile: { name: "Tile", file: "tile.svg", material: "birch", count: 26 } } }))], ["tile.svg", Buffer.from(square)]]) }]);
  await app.locator("#kit").getByText("knows how to cut it").waitFor({ timeout: 20000 });
  await app.locator("#kit").getByRole("button", { name: "Make 26 parts" }).click();
  await app.getByText("0 of 26 parts").waitFor({ timeout: 30000 });
  // 4 by 3 of them on each of two sheets that are alike, and the other two on a third one.
  await app.getByText("Tile, sheet 1", { exact: true }).first().waitFor();
  await app.getByText("Tile, sheet 2", { exact: true }).first().waitFor();
  await picture("sheets");
  await card.getByText("Lay the sheet in: Birch, 3 mm").waitFor({ timeout: 20000 });
  step("an assembly's parts are laid out on as few sheets as it takes, and a sheet that is known is not asked for");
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
