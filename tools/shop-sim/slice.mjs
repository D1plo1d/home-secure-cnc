// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a model to a printed part, in a real Chrome: drop STL files in, slice them
// in the browser, look at the layers, and let the simulated printers make them.
// What the step pulses laid down is then measured against the model.
//
//   node tools/shop-sim/slice.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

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
  // There is a router too, so that it is asked how a model is made.
  let how = "Print it";
  const asks = app.locator("#sheet").getByText("How is it made?");
  await page.addLocatorHandler(asks, () => app.locator("#sheet").getByRole("button", { name: how }).click());
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const slicer = app.frameLocator("#slicer"), prep = slicer.locator("#prepare"), group = (name) => prep.getByRole("group", { name, exact: true });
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
  const feed = "https://raw.githubusercontent.com/D1plo1d/home-secure-cnc/main/web/slicer/releases/1.0/cura.slicer", cors = { "Access-Control-Allow-Origin": "*" };
  const release = readFileSync(join(import.meta.dirname, "../../web/slicer/releases/1.0/cura.slicer")), wrong = Buffer.from(release);
  wrong[5000] ^= 1;
  await page.route("https://raw.githubusercontent.com/**", (r) => r.fulfill({ status: 404, headers: cors }));
  await sheet.getByRole("button", { name: "Get it from GitHub" }).click();
  await sheet.getByText("It is not to be had there just now").waitFor();
  const choose = async (buffer) => {
    const chooses = page.waitForEvent("filechooser");
    await sheet.getByRole("button", { name: "Choose a file" }).click();
    await (await chooses).setFiles({ name: "cura.slicer", mimeType: "application/octet-stream", buffer });
  };
  await choose(wrong);
  await sheet.getByText("The file is damaged").waitFor({ timeout: 30000 });
  const publish = async (buffer) => { await page.unroute("https://raw.githubusercontent.com/**"); await page.route(feed, (r) => r.fulfill({ body: buffer, headers: cors })); };
  await publish(release);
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
  await slicer.locator("#find-setting").fill("wall line count");
  await slicer.locator("#s-wall_line_count").fill("3");
  await slicer.locator("#s-wall_line_count").press("Enter");
  await slicer.locator("#changed").getByText("2 changed").waitFor();
  await picture("settings");
  await slicer.locator("#settings-close").click();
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
  const view = await slicer.locator("#prep-view").boundingBox();
  const middle = async () => { const panel = await slicer.locator("#prep-panel").boundingBox(); return panel.y > 100 ? [view.width / 2, (panel.y - view.y) / 2 + 20] : [panel.x / 2, view.height / 2]; };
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
  await prep.getByRole("button", { name: /Close|Leave this/ }).first().click();

  // How often the printer is asked for the slicer itself.
  const inner = () => page.frames().find((f) => f.parentFrame() === page.mainFrame());
  const count = () => inner().evaluate(() => { const was = globalThis.slicerPiece; globalThis.asked = 0; globalThis.slicerPiece = (name, at) => { if (name === "slicer.pack") globalThis.asked += 1; return was(name, at); }; });
  const opened = async (called) => {
    await app.locator("#files").setInputFiles(hook);
    await button("Slice").waitFor({ timeout: 60000 });
    await prep.getByRole("button", { name: "Leave this" }).click();
    await prep.waitFor({ state: "detached" });
    const asked = await inner().evaluate(() => globalThis.asked);
    console.log(`    ${called}: ${asked} pieces of it came from the printer`);
    return asked;
  };
  // As when the app is opened anew.
  await inner().evaluate(() => { benches.print.element.remove(); benches.print = null; });
  await count();
  check(await opened("opened anew") === 0, "the browser has kept the slicer");
  step("the slicer comes from the printer once, and then from the browser");

  // A newer one is published, signed by the same people: the printer's firmware stays as it is.
  const tool = (serial, version, pack, to, called = "Cura", of = "1.0.0") => {
    writeFileSync(join(dir, "pack"), pack);
    execFileSync("cargo", ["run", "--quiet", "--release", "--manifest-path", join(import.meta.dirname, "../../crates/hs-shop-device/Cargo.toml"), "--example", "release", "--", "prints", of, serial, called, version, join(dir, "pack"), join(dir, to)].map(String));
    return readFileSync(join(dir, to));
  };
  // The blocks at the end of it are not read any further than they go.
  const newer = tool(900, "9.0", Buffer.concat([release.subarray(2 + release.readUInt16BE(0)), Buffer.from("newer")]), "newer.slicer");
  const about = async () => {
    await card("Ada").getByRole("button", { name: /More about/ }).click();
    await sheet.getByRole("button", { name: /^Slicer/ }).click();
  };
  await about();
  await sheet.getByText("There is no newer one").waitFor();
  await picture("slicer");
  await sheet.getByRole("button", { name: "Done" }).click();
  await publish(newer);
  await about();
  await sheet.getByRole("button", { name: "Update to Cura 9.0" }).waitFor();
  await picture("slicer-newer");
  await sheet.getByRole("button", { name: "Update to Cura 9.0" }).click();
  await sheet.locator(".big", { hasText: "Cura 9.0" }).waitFor({ timeout: 30000 });
  await sheet.getByRole("button", { name: "Done" }).click();
  check(await opened("the newer one") === 0, "it was kept on its way to the printer");
  step("a newer slicer is taken without newer firmware");

  // As semantic versions have it: docs/slicer.md, "Which slicers run". What is published for an
  // interface that this one does not have is passed over for the newest that it can do with.
  const front3 = "https://raw.githubusercontent.com/D1plo1d/home-secure-cnc/main/web/slicer/releases/";
  await page.route(`${front3}*/cura.slicer`, (r) => r.fulfill({ status: 404, headers: cors }));
  for (const [place, needs] of [["1.3", "1.3.1"], ["1.2", "1.2.7"], ["1.0", "1.0.0"]]) {
    const body = tool(901, `for ${needs}`, Buffer.from("not opened"), `for-${needs}.slicer`, "Cura", needs);
    await page.route(`${front3}${place}/cura.slicer`, (r) => r.fulfill({ body, headers: cors }));
  }
  const semantic = await inner().evaluate(async () => {
    const was = shop.interfaces, runs = {}, found = {};
    for (const has of [["1.0.0"], ["1.3.0"], ["1.3.0", "2.1.0"]]) {
      shop.interfaces = has;
      runs[has] = ["0.9.0", "1.0.0", "1.0.1", "1.1.0", "1.2.9", "1.3.0", "1.3.1", "1.10.0", "2.0.0", "2.1.0", "2.2.0", "3.0.0"].filter((needs) => interfaceFor(needs)).join(" ");
      found[has] = [readSlicer(await fetchSlicer(true)).version, readSlicer(await fetchSlicer(false)).version].join();
    }
    shop.interfaces = was;
    return { runs, found };
  });
  check(JSON.stringify(semantic.runs) === JSON.stringify({ "1.0.0": "1.0.0", "1.3.0": "1.0.0 1.0.1 1.1.0 1.2.9 1.3.0", "1.3.0,2.1.0": "1.0.0 1.0.1 1.1.0 1.2.9 1.3.0 2.0.0 2.1.0" }), JSON.stringify(semantic.runs));
  check(JSON.stringify(semantic.found) === JSON.stringify({ "1.0.0": "for 1.0.0,for 1.0.0", "1.3.0": "for 1.2.7,for 1.2.7", "1.3.0,2.1.0": "for 1.2.7,for 1.2.7" }), JSON.stringify(semantic.found));
  step("slicers run by the rules of semantic versions, and the newest that does is found");

  // Any other slicer that speaks as docs/slicer.md says. This one makes a line of whatever it is given.
  const page2 = gzipSync(`<title>Lines</title><style>body { font: 1.2rem sans-serif; padding: 2rem }</style><h1>Lines</h1><p id="what"></p><button id="print">Print</button><button id="leave">Leave</button><script>
    addEventListener("message", (e) => {
      const [port] = e.ports, $ = (id) => document.getElementById(id), waiting = {};
      let next = 1, name, machines, rest = "";
      const ask = (what) => new Promise((ok, no) => { waiting[next] = [ok, no]; port.postMessage({ ask: next++, ...what }); });
      port.onmessage = async ({ data }) => {
        if (data.pack) rest += new TextDecoder().decode(data.pack);
        if (data.answer) waiting[data.answer][data.error ? 1 : 0](data.error || data.value);
        if (data.open) { machines = data.machines; port.postMessage({ opened: true }); }
        if (data.models) { name = data.models[0].name; $("what").textContent = name + " for " + machines.map((m) => m.name).join(" and ") + ", " + rest + ", by " + e.data.homeSecureSlicer; }
      };
      $("leave").onclick = () => port.postMessage({ closed: true });
      $("print").onclick = async () => {
        const outside = await fetch("https://example.com/").then(() => "open", () => "shut"), above = (() => { try { return parent.document ? "open" : "shut"; } catch { return "shut"; } })();
        const refused = await ask({ queue: { name: "Not mine", copies: 1, parts: [{ name: "x", copies: 1, files: [1] }] } }).catch((e) => e);
        const file = await ask({ send: { name: name + ".gcode", data: new TextEncoder().encode(";TIME:60\\nG28\\nG1 X10 Y10 Z5 F3000\\n"), machines: [1] } });
        await ask({ queue: { name: "A line", copies: 1, parts: [{ name: "A line", copies: 1, files: [file], wish: { machine: 1 } }] } });
        port.postMessage({ closed: true, say: "The net is " + outside + ", the app is " + above + ", " + refused });
      };
    }, { once: true });
  </script>`), front = Buffer.alloc(4);
  front.writeUInt32BE(page2.length);
  const other = tool(1, "0.1", Buffer.concat([front, page2, Buffer.from("and what else there is in the file")]), "lines.slicer", "Lines");
  other[200] ^= 1; // Nobody has signed that.
  await about();
  await choose(tool(2, "0.1", Buffer.concat([front, page2]), "later.slicer", "Lines", "1.3.0"));
  await sheet.getByText("needs newer printer software: version 1.3.0 of the slicer interface, and this printer has 1.2.0").waitFor();
  await choose(other);
  await sheet.getByText("It is not signed by whoever makes this printer's software").waitFor();
  await picture("slicer-unsigned");
  await sheet.getByRole("button", { name: "Use it" }).click();
  await sheet.locator(".big", { hasText: "Lines 0.1" }).waitFor({ timeout: 30000 });
  await sheet.getByRole("button", { name: "Done" }).click();
  await app.locator("#files").setInputFiles(hook);
  await slicer.getByText("coat_hook.stl for Ada and Bo and Router, and what else there is in the file, by 1.2.0").waitFor({ timeout: 30000 });
  await picture("another-slicer");
  await slicer.getByRole("button", { name: "Print" }).click();
  await app.locator("#toast").getByText("The net is shut, the app is shut, There is no such file").waitFor({ timeout: 30000 });
  await app.locator("body").getByText("A line").first().waitFor();
  step("another slicer takes Cura's place, and reaches nothing but the queue");

  // The mill has one of its own, which comes from the same place and is no other's.
  how = "Mill it";
  await app.locator("#files").setInputFiles(hook);
  await sheet.getByText("There is no slicer for mills here yet").waitFor();
  await choose(release);
  await sheet.getByText(/^Cura .* is for something else$/).waitFor({ timeout: 30000 });
  await page.route(`${front3}1.2/mill.slicer`, (r) => r.fulfill({ body: readFileSync(join(import.meta.dirname, "../../web/slicer/releases/1.2/mill.slicer")), headers: cors }));
  await sheet.getByRole("button", { name: "Get it from GitHub" }).click();
  await app.frameLocator("#miller").locator("#mill").getByText("24 × 16 × 5 mm").waitFor({ timeout: 30000 });
  await picture("mill");
  await app.frameLocator("#miller").getByRole("button", { name: "Cancel" }).click();
  await about();
  await sheet.locator(".big", { hasText: "Lines 0.1" }).waitFor();
  await sheet.getByRole("button", { name: "Done" }).click();
  step("a mill has a slicer of its own beside the one that prints");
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
