// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What files know of themselves, in a real Chrome: the parts, colours and paint of a 3MF file, models
// that fit into each other, and several filaments on a belt. What the slicer makes is measured,
// and what the step pulses laid down.
//
//   node tools/shop-sim/threemf.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { writeFileSync } from "node:fs";
import { check, picture as shoot, publish, start, step, visit } from "./harness.mjs";

process.env.SHOP_MACHINES = "cora,eve";
const picture = (name) => shoot(page, `threemf-${name}`);

/** The 12 triangles of a box. */
function box([x, y, z], [w, d, h]) {
  const p = (i) => [x + (i & 1 ? w : 0), y + (i & 2 ? d : 0), z + (i & 4 ? h : 0)], out = [];
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) out.push([a, b, c], [a, c, e]);
  return out.map((t) => t.map(p));
}
/** A plate with a pocket from above: `at` and `size` of the plate, and of what goes into it. */
function pocket([x, y, z], [w, d, h], [px, py, pz], [pw, pd]) {
  const top = z + h, round = (x0, y0, x1, y1, at) => [[x0, y0, at], [x1, y0, at], [x1, y1, at], [x0, y1, at]], quad = (a, b, c, e) => [[a, b, c], [a, c, e]];
  const [low, high, rim, floor] = [round(x, y, x + w, y + d, z), round(x, y, x + w, y + d, top), round(px, py, px + pw, py + pd, top), round(px, py, px + pw, py + pd, pz)];
  const out = [...quad(low[0], low[3], low[2], low[1]), ...quad(...floor)];
  for (let k = 0; k < 4; k += 1) { const n = (k + 1) % 4; out.push(...quad(low[k], low[n], high[n], high[k]), ...quad(high[k], high[n], rim[n], rim[k]), ...quad(rim[k], rim[n], floor[n], floor[k])); }
  return out;
}
function stl(name, triangles) {
  const out = Buffer.alloc(84 + 50 * triangles.length);
  out.writeUInt32LE(triangles.length, 80);
  triangles.forEach((t, i) => t.flat().forEach((v, k) => out.writeFloatLE(v, 84 + 50 * i + 12 + 4 * k)));
  return { name, mimeType: "model/stl", buffer: out };
}
/** A 3MF file, as an archive without compression. */
function archive(name, files) {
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
const mesh = (triangles, paint = {}) => `<mesh><vertices>${triangles.flat().map(([x, y, z]) => `<vertex x="${x}" y="${y}" z="${z}"/>`).join("")}</vertices><triangles>${triangles.map((_, i) => `<triangle v1="${3 * i}" v2="${3 * i + 1}" v3="${3 * i + 2}" ${paint[i] ?? ""}/>`).join("")}</triangles></mesh>`;
const RELS = '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>';
const doc = (objects, build) => `<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:slic3rpe="http://schemas.slic3r.org/3mf/2017/06"><resources>${objects}</resources><build>${build}</build></model>`;

/** How PrusaSlicer says it: one mesh, whose triangles are of several parts, and what is painted beside each. */
const sign = () => {
  const plate = box([0, 0, 0], [30, 20, 1]), bar = box([5, 5, 1], [20, 4, 1]), dot = box([5, 12, 1], [4, 4, 1]);
  const volume = (from, to, name, more = "") => `<volume firstid="${from}" lastid="${to}"><metadata type="volume" key="name" value="${name}"/><metadata type="volume" key="volume_type" value="ModelPart"/>${more}</volume>`, by = (n) => `<metadata type="volume" key="extruder" value="${n}"/>`;
  return archive("Door sign.3mf", {
    "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh([...plate, ...bar, ...dot])}</object>`, '<item objectid="1" transform="1 0 0 0 1 0 0 0 1 100 100 0"/>'),
    "Metadata/Slic3r_PE_model.config": `<?xml version="1.0"?><config><object id="1" instances_count="1"><metadata type="object" key="name" value="Door sign"/><metadata type="object" key="extruder" value="1"/>${volume(0, 11, "Plate")}${volume(12, 23, "Bar", by(2))}${volume(24, 35, "Dot", by(3))}</object></config>`,
    "Metadata/Slic3r_PE.config": "; filament_colour = #2f6fc4;#ffffff;#c8372d\n; filament_type = PLA;PLA;PLA\n; extruder_colour = \"\";\"\";\"\"\n; layer_height = 0.2\n",
  });
};
/** The same without parts: the upper side of a plate is painted, one half of it with the second and a quarter of the other with the third. */
const painted = () => archive("Tile.3mf", {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh(box([0, 0, 0], [24, 24, 1]), { 2: 'slic3rpe:mmu_segmentation="8"', 3: 'slic3rpe:mmu_segmentation="0C0003"' })}</object>`, '<item objectid="1"/>'),
  "Metadata/Slic3r_PE_model.config": '<?xml version="1.0"?><config><object id="1"><metadata type="object" key="extruder" value="1"/><volume firstid="0" lastid="11"><metadata type="volume" key="name" value="Tile"/></volume></object></config>',
  "Metadata/Slic3r_PE.config": "; filament_colour = #2f6fc4;#ffffff;#c8372d\n; filament_type = PLA;PLA;PLA\n",
});

/** One whose filament changes at a height, as from a printer with one place for it. */
const striped = () => archive("Coaster.3mf", {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh(box([0, 0, 0], [16, 16, 2]))}</object>`, '<item objectid="1"/>'),
  "Metadata/Slic3r_PE.config": "; filament_colour = #2f6fc4\n; filament_type = PLA\n; layer_height = 0.2\n",
  "Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml": '<?xml version="1.0" encoding="utf-8"?><custom_gcodes_per_print_z><code print_z="1.2" type="0" extruder="1" color="#C8372D" extra="" gcode="M600"/><mode value="SingleExtruder"/></custom_gcodes_per_print_z>',
});

/** What each tool lays down: `[tool, height, x, y, mm³ of filament / its cross-section]` for the end of each line. */
function laid(text) {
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
const sum = (lines) => lines.reduce((n, l) => n + l.e, 0) * Math.PI * (1.75 / 2) ** 2;
const isOwn = (l) => !/PRIME-TOWER|SKIRT|SUPPORT/.test(l.kind);
// Where the bar is on the screen, and the plate in front of it, as shares of the view's width and height.
const BAR = [0.55, 0.417], LOW = [[0.42, 0.463], [0.6, 0.44]];
const near = (a, b, by) => Math.abs(a - b) <= by;

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_SPEED: "60" });
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  await publish(page);
  const port = running.manifest.control_port, slicer = app.frameLocator("#slicer"), prep = slicer.locator("#prepare"), sheet = app.locator("#sheet");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const group = (name) => prep.getByRole("group", { name, exact: true }), button = (name) => prep.locator("#prep-actions").getByRole("button", { name });
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 90000 });
  const body = prep.locator("#prep-body"), tools = prep.locator("#tool-panel");
  const open = async (...models) => { await app.locator("#files").setInputFiles(models); await button("Slice").or(button("One thing")).first().waitFor({ timeout: 90000 }); await page.waitForTimeout(700); };
  const only = async (name) => { await group("Printer").getByRole("button", { name }).click(); await group("Printer").getByRole("button", { name, pressed: true }).waitFor(); await page.waitForTimeout(700); };
  const slice = async () => { await button("Slice").click(); await button("Print it").or(prep.getByRole("alert")).first().waitFor({ timeout: 180000 }); check(!await prep.getByRole("alert").count(), await body.innerText()); await page.waitForTimeout(700); };
  const away = async () => { await tap(prep, "Leave this"); await prep.waitFor({ state: "detached", timeout: 60000 }); };
  const print = async () => { await button("Print it").click(); await prep.waitFor({ state: "detached", timeout: 60000 }); return gcode(); };
  const colours = async () => group("Colours").getByRole("button").evaluateAll((all) => all.map((b) => getComputedStyle(b).backgroundColor));
  await card("Cora").waitFor({ timeout: 30000 });
  await app.locator("body").evaluate(() => { const send = putFile; globalThis.made = []; putFile = (name, data, ...more) => { made.push(new TextDecoder().decode(data)); return send(name, data, ...more); }; });
  const gcode = async () => { const [text] = await app.locator("body").evaluate(() => made.splice(0)); if (process.env.TELL) writeFileSync(`/tmp/made-${Date.now()}.gcode`, text); return laid(text); };

  if (!process.env.LATER) {
  // A file with three parts, each of a colour of its own.
  await open(sign());
  await only("Cora");
  await picture("sign");
  check(await group("Colours").getByRole("button").count() === 3, `it has the three colours of its file (${await colours()})`);
  await slice();
  await picture("sign-sliced");
  {
    const all = (await print()).filter(isOwn), of = (k, over) => all.filter((l) => l.tool === k && (over ? l.z > 1.01 : l.z < 1.01)), share = (k, over) => sum(of(k, over));
    console.log("    ", [0, 1, 2].map((k) => `T${k}: ${share(k, false).toFixed(1)} below, ${share(k, true).toFixed(1)} above`).join("; "));
    check(share(0, false) > 200 && share(0, true) < 0.5, "the plate is all of the first");
    check(share(1, false) < 0.5 && near(share(1, true), 80, 15), "the bar on it is of the second");
    check(share(2, false) < 0.5 && near(share(2, true), 16, 5), "and the dot of the third");
    const mid = (list, k) => (Math.min(...list.map((l) => l[k])) + Math.max(...list.map((l) => l[k]))) / 2;
    check(near(mid(of(1, true), "x") - mid(of(2, true), "x"), 8, 0.4) && near(mid(of(2, true), "y") - mid(of(1, true), "y"), 7, 0.4), "each is where the file has it");
  }
  step("the parts of a 3MF file have the colours that they have there");

  // Its parts can be given others: one by one, with a brush, and all of it.
  await open(sign());
  await only("Cora");
  await group("Colours").getByRole("button").first().click();
  await tools.getByRole("button", { name: "Parts", pressed: true }).waitFor();
  await tap(tools, "red PLA");
  await picture("parts");
  const canvas = await slicer.locator("#prep-view").boundingBox(), on = (x, y) => [canvas.x + canvas.width * x, canvas.y + canvas.height * y];
  await page.mouse.click(...on(...BAR));
  await page.waitForTimeout(500);
  await picture("bar-is-red");
  await tap(tools, "Brush");
  await page.waitForTimeout(700);
  await tap(tools, "white PLA");
  await page.mouse.move(...on(...LOW[0])); await page.mouse.down(); await page.mouse.move(...on(...LOW[1]), { steps: 12 }); await page.mouse.up();
  await page.waitForTimeout(500);
  await picture("brushed");
  await tap(prep.locator("#prep-actions"), "Done");
  check(await group("Colours").getByRole("button").count() === 3, `the brush is of the third (${await colours()})`);
  await slice();
  await picture("brushed-sliced");
  {
    const text = await button("Print it").isVisible() && await body.innerText();
    console.log("    ", text.split("\n").find((l) => / g of /.test(l)));
  }
  await tap(prep.locator("#prep-actions"), "Change it");
  await group("Colours").getByRole("button").first().click();
  await tap(tools, "Brush");
  await tap(tools, "Clear");
  await tap(tools, "All of it");
  await tap(tools, "white PLA");
  await tap(prep.locator("#prep-actions"), "Done");
  await group("Colour").waitFor({ timeout: 10000 });
  await picture("all-white");
  await away();
  step("each part can be given another, as can what a brush touches, and all of it");

  // One whose surface is painted.
  await open(painted());
  await only("Cora");
  await picture("tile");
  check(await group("Colours").getByRole("button").count() === 3, "it has the colours that are painted");
  await slice();
  await picture("tile-sliced");
  {
    const all = (await print()).filter(isOwn), high = Math.max(...all.map((l) => l.z)), top = all.filter((l) => l.z === high), share = (k) => sum(top.filter((l) => l.tool === k)) / sum(top);
    console.log("    ", [0, 1, 2].map((k) => `T${k}: ${(share(k) * 100).toFixed(1)} %`).join(", "), "of the last layer");
    check(near(share(1), 0.5, 0.06) && near(share(2), 0.125, 0.04), "as much of the top is painted as in the file");
  }
  step("what is painted in a 3MF file is printed so");

  // One whose filament changes at a height.
  await open(striped());
  await only("Cora");
  await picture("coaster");
  check(await group("Colours").getByRole("button").count() === 2, "it has the colour that comes later");
  await slice();
  await picture("coaster-sliced");
  {
    const all = (await print()).filter(isOwn), below = all.filter((l) => l.z < 0.95), above = all.filter((l) => l.z > 1.15);
    check(below.length && above.length && below.every((l) => l.tool === below[0].tool) && above.every((l) => l.tool === 1 - below[0].tool), "below it is all of the one, and above of the other");
  }
  step("where the filament changes with the height, it does so here");

  // Two files that fit into each other.
  const plate = stl("plate.stl", pocket([0, 0, 0], [30, 20, 3], [5, 5, 1], [20, 10])), inlay = stl("inlay.stl", box([5, 5, 1], [20, 10, 2]));
  await open(plate, inlay);
  await prep.getByText("Do these belong together?").waitFor({ timeout: 5000 });
  await picture("fit");
  await tap(prep.locator("#prep-actions"), "One thing");
  await button("Slice").waitFor();
  await only("Cora");
  await picture("one-thing");
  check(await group("Colours").getByRole("button").count() === 2, "each has a filament of its own");
  await slice();
  await picture("one-thing-sliced");
  {
    const all = (await print()).filter(isOwn), used = [...new Set(all.map((l) => l.tool))], high = all.filter((l) => l.z > 1.05), ends = (list, a) => list.flatMap((l) => [l[`${a}0`], l[`${a}1`]]), span = (list, a) => [Math.min(...ends(list, a)), Math.max(...ends(list, a))];
    const inner = used.map((k) => ({ k, below: sum(all.filter((l) => l.tool === k && l.z < 0.95)), x: span(high.filter((l) => l.tool === k), "x") })).sort((a, b) => a.below - b.below);
    console.log("    ", JSON.stringify(inner));
    check(used.length === 2 && inner[0].below < 0.5, "what goes into the other begins where its pocket does");
    check(near((inner[0].x[0] + inner[0].x[1]) / 2, (inner[1].x[0] + inner[1].x[1]) / 2, 0.3) && near(inner[0].x[1] - inner[0].x[0], 19.6, 0.3), "and is in the middle of it");
  }
  step("two files that fit into each other are printed as one thing");
  await open(plate, inlay);
  await prep.getByText("Do these belong together?").waitFor({ timeout: 5000 });
  await tap(prep.locator("#prep-actions"), "Side by side");
  await prep.getByText("2 models").waitFor();
  await picture("side-by-side");
  await away();
  await open(stl("lid.stl", box([0, 0, 0], [14, 12, 1])), stl("base.stl", box([0, 0, 0], [16, 14, 2])));
  check(!await prep.getByText("Do these belong together?").count(), "nobody is asked of two that only begin at the same spot");
  await prep.getByText("2 models").waitFor();
  await away();
  step("or side by side, if somebody would rather, and others are not asked about");

  }

  // Several filaments on a belt.
  await open(sign());
  await only("Eve");
  await picture("belt");
  await slice();
  await picture("belt-sliced");
  const lines = await print();
  check([0, 1, 2].every((k) => lines.some((l) => l.tool === k && isOwn(l))) && lines.some((l) => /PRIME-TOWER/.test(l.kind)), "all three are used, with a tower beside");
  {
    const tower = lines.filter((l) => /PRIME-TOWER/.test(l.kind)), own = lines.filter((l) => /WALL|SKIN|FILL/.test(l.kind)), span = (list) => [Math.min(...list.map((l) => Math.min(l.x0, l.x1))), Math.max(...list.map((l) => Math.max(l.x0, l.x1)))], [a, b] = [span(tower), span(own)];
    check(a[0] > b[1] + 2 || a[1] < b[0] - 2, `the tower lies beside it (${a} and ${b})`);
    // What comes out after each change, until the first line of the sign itself.
    const after = [];
    lines.forEach((l, i) => { if (i && l.tool !== lines[i - 1].tool) { let n = i; while (n < lines.length && !isOwn(lines[n])) n += 1; after.push(sum(lines.slice(i, n))); } });
    console.log("    ", `${after.length} changes, with at least ${Math.min(...after).toFixed(0)} mm³ in the tower after each`);
    check(after.length > 5 && Math.min(...after) > 130, "the nozzle is clean before it goes on");
  }
  // Printing all of it takes the simulator some minutes.
  if (process.env.WHOLE) {
  await tap(card("Eve"), "It is empty");
  let last = "";
  for (let k = 0; k < 1500 && !await card("Eve").getByText(/is done|came out/).count(); k += 1) {
    const main = sheet.locator("button.main"), mine = card("Eve").getByRole("button", { name: /^(Change the filament|Change it|Say what is in it)$/ });
    if (await main.count() && await main.first().isEnabled().catch(() => false)) await main.first().click({ timeout: 2000 }).catch(() => {});
    else if (await mine.count()) await mine.first().click({ timeout: 2000 }).catch(() => {});
    await page.waitForTimeout(300);
    if (process.env.TELL) { const now = (await card("Eve").innerText().catch(() => "")).replace(/\s+/g, " ").slice(0, 150); if (now !== last) console.log("   ", last = now); }
  }
  await picture("belt-done");
  const bed = await (await fetch(`http://localhost:${port}/bed/1`)).json();
  check(!bed.bad && bed.lines.length > 1000, `it is printed (${bed.lines.length / 5} lines, ${bed.bad} bad pulses)`);
  }
  step("a belt prints with several filaments, and a tower that lies beside them");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  await picture("failure").catch(() => {});
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
