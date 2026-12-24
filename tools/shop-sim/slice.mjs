// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a model to a printed part, in a real Chrome: drop STL files in, slice them
// in the browser, look at the layers, and let the simulated printers make them.
// What the step pulses laid down is then measured against the model.
//
//   node tools/shop-sim/slice.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { readFileSync } from "node:fs";
import { join } from "node:path";

/** A binary STL of boxes: [x, y, z, width, depth, height] each. */
function boxes(...list) {
  const triangles = [];
  for (const [x, y, z, w, d, h] of list) {
    const p = (i) => [x + (i & 1 ? w : 0), y + (i & 2 ? d : 0), z + (i & 4 ? h : 0)];
    for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) triangles.push([p(a), p(b), p(c)], [p(a), p(c), p(e)]);
  }
  const out = Buffer.alloc(84 + 50 * triangles.length);
  out.writeUInt32LE(triangles.length, 80);
  triangles.forEach((t, i) => t.flat().forEach((v, k) => out.writeFloatLE(v, 84 + 50 * i + 12 + 4 * k)));
  return out;
}
const model = (name, ...list) => ({ name, mimeType: "model/stl", buffer: boxes(...list) });

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
try {
  running = await start(0, [], "", { SHOP_SLICER: "none" });
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const prep = app.locator("#prepare"), group = (name) => prep.getByRole("group", { name, exact: true });
  const button = (name) => prep.locator("#prep-actions").getByRole("button", { name });
  const load = async (name, colour) => {
    await card(name).getByRole("button", { name: "It is empty" }).click();
    await card(name).getByRole("button", { name: /More about/ }).click();
    await app.locator("#sheet").getByRole("button", { name: "Change" }).click();
    await app.locator("#sheet").getByRole("button", { name: colour }).click();
    await app.locator("#sheet").getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText(`${colour} PLA`).waitFor();
  };
  await load("Ada", "green");
  await load("Bo", "blue");

  // A small plate with a step on it.
  const began = Date.now();
  const hook = [model("coat_hook.stl", [0, 0, 0, 24, 16, 2], [0, 0, 0, 10, 16, 5])], sheet = app.locator("#sheet");
  await app.locator("#files").setInputFiles(hook);

  // A new printer has no slicer, and takes the right one from wherever the app has it.
  await sheet.getByText("This printer has no slicer yet").waitFor();
  await picture("no-slicer");
  const pack = join(import.meta.dirname, "../../web/slicer/cura/slicer.pack"), wrong = readFileSync(pack);
  wrong[1000] ^= 1;
  await page.route("https://raw.githubusercontent.com/**", (r) => r.fulfill({ status: 404, headers: { "Access-Control-Allow-Origin": "*" } }));
  await sheet.getByRole("button", { name: "Get it from GitHub" }).click();
  await sheet.getByText("It is not to be had there just now").waitFor();
  const chooses = page.waitForEvent("filechooser");
  await sheet.getByRole("button", { name: "Choose the file" }).click();
  await (await chooses).setFiles({ name: "slicer.pack", mimeType: "application/octet-stream", buffer: wrong });
  await sheet.getByText("This is not the slicer that this printer was made for").waitFor({ timeout: 30000 });
  await page.unroute("https://raw.githubusercontent.com/**");
  await page.route(/^https:\/\/raw\.githubusercontent\.com\/D1plo1d\/home-secure-cnc\/[0-9a-f]{64}\/web\/slicer\/cura\/slicer\.pack$/, (r) => r.fulfill({ path: pack, headers: { "Access-Control-Allow-Origin": "*" } }));
  await sheet.getByRole("button", { name: "Get it from GitHub" }).click();
  await prep.waitFor({ timeout: 30000 });
  step("a printer without a slicer is given it, and takes only the right one");
  await button("Slice").waitFor({ timeout: 60000 });
  console.log(`    the slicer was there after ${((Date.now() - began) / 1000).toFixed(1)} s`);
  await prep.getByText("24 × 16 × 5 mm").waitFor();
  check(await group("Filament").getByRole("button", { name: "PLA", exact: true }).getAttribute("aria-pressed") === "true", "it takes what is loaded");
  await group("Layers").getByRole("button", { pressed: true }).waitFor();
  await picture("model");
  step("a model opens in the app, on the bed, with what is loaded already chosen");

  await group("Strength").getByRole("button", { name: "Strong" }).click();
  await group("Strength").getByRole("button", { name: "Strong", pressed: true }).waitFor();
  await prep.getByRole("button", { name: /More settings/ }).click();
  await app.locator("#find-setting").fill("wall line count");
  await app.locator("#s-wall_line_count").fill("3");
  await app.locator("#s-wall_line_count").press("Enter");
  await app.locator("#changed").getByText("2 changed").waitFor();
  await picture("settings");
  await app.locator("#settings-close").click();
  await prep.getByRole("button", { name: "More settings, 1 changed" }).waitFor();
  step("it is made stronger, and any of Cura's settings can be changed");

  await button("Slice").click();
  await button("Print it").waitFor({ timeout: 120000 });
  await prep.getByText("On Ada or Bo, whichever is free first").waitFor();
  await picture("layers");
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  await card("Ada").getByText(/Warming up|Printing/).waitFor({ timeout: 30000 });
  await picture("queued");
  step("it is sliced for both kinds of printer, and the first free one starts on it");

  await card("Ada").getByText("is done").waitFor({ timeout: 400000 });
  const bed = await (await fetch(`http://localhost:${port}/bed/0`)).json();
  // Each is from x, y to x, y, and how high.
  const lines = [];
  for (let i = 0; i < bed.lines.length; i += 5) lines.push(bed.lines.slice(i, i + 5));
  // Without the lines that prime the nozzle at the edge of the bed, and the skirt.
  const top = lines.filter((l) => l[4] > 2.3), low = lines.filter((l) => l[4] > 0.9 && l[4] < 2.1);
  const span = (some, k) => { const all = some.flatMap((l) => [l[k], l[k + 2]]); return Math.max(...all) - Math.min(...all); };
  const says = [span(low, 0), span(low, 1), span(top, 0), Math.max(...lines.map((l) => l[4]))].map((v) => +v.toFixed(2));
  console.log(`    printed: ${says.join(", ")} mm between the middles of the outer lines; ${bed.bad} bad pulses`);
  // The outer lines run half a line inside the model.
  [23.6, 15.6, 9.6, 5].forEach((wanted, i) => check(Math.abs(says[i] - wanted) < 0.15, `${says[i]} mm is ${wanted} mm`));
  check(!bed.bad, "no pulse is too short");
  step("the printer makes it, and it measures what the model does");

  // Six tiles, of which a bed of the larger printer holds four.
  await app.locator("#files").setInputFiles([model("tile.stl", [0, 0, 0, 120, 110, 0.4])]);
  await button("Slice").waitFor({ timeout: 60000 });
  await group("Colour").getByRole("button", { name: "green" }).click();
  const view = await app.locator("#prep-view").boundingBox();
  const middle = async () => { const panel = await app.locator("#prep-panel").boundingBox(); return panel.y > 100 ? [view.width / 2, (panel.y - view.y) / 2 + 20] : [panel.x / 2, view.height / 2]; };
  // The view glides into place first.
  await page.waitForTimeout(600);
  await page.mouse.click(...await middle());
  await prep.locator("#tools").getByRole("button", { name: "Copy" }).click();
  await prep.locator("#tool-panel").getByRole("textbox", { name: "How many copies" }).fill("5");
  await prep.locator("#tool-panel").getByRole("button", { name: "Add copies" }).click();
  await prep.getByText("6 models on 2 beds").waitFor({ timeout: 20000 });
  await picture("beds");
  await button("Slice").click();
  await button("Print it").waitFor({ timeout: 120000 });
  await prep.locator("#beds").getByRole("button", { name: "Bed 2" }).click();
  await picture("bed-2");
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  await app.locator(".package", { hasText: "Bed 2 of 2" }).waitFor();
  step("what does not fit on one bed is spread over two, as one thing with two parts");

  // Something that hangs in the air, stopped half way, turned down to size, and too big.
  await app.locator("#files").setInputFiles([model("table.stl", [0, 0, 0, 8, 30, 20], [0, 0, 20, 40, 30, 3])]);
  await prep.getByText("The striped sides would be printed on air").waitFor({ timeout: 60000 });
  await picture("hangs");
  await group("Supports").getByRole("button", { name: "Where it hangs" }).click();
  await prep.getByText("The striped sides would be printed on air").waitFor({ state: "detached" });
  await group("Layers").getByRole("button").first().click();
  await prep.getByText("Finest, and slowest").waitFor();
  await button("Slice").click();
  await button("Stop").click();
  await button("Slice").waitFor({ timeout: 30000 });
  await button("Slice").click();
  await button("Print it").waitFor({ timeout: 200000 });
  await picture("supports");
  await button("Change it").click();
  await app.locator("#files").setInputFiles([model("mast.stl", [0, 0, 0, 10, 10, 400])]);
  await prep.getByText(/\d+ models/).waitFor();
  await button("Slice").click();
  await prep.getByText("mast is too big for any printer here").waitFor();
  await picture("too-big");
  await prep.getByRole("button", { name: "Leave this" }).click();
  await prep.waitFor({ state: "detached" });
  step("supports, stopping, and a model that is too big");

  // A broken model does no harm.
  await app.locator("#files").setInputFiles([{ name: "broken.stl", mimeType: "model/stl", buffer: Buffer.from("not a model at all") }]);
  await prep.getByText("broken.stl could not be opened").waitFor({ timeout: 60000 });
  await picture("broken");
  step("a file that is no model is said to be none");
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
