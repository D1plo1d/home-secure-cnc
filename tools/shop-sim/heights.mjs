// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What a 3MF file says of heights and of places on the model, in a real Chrome: pauses with a note, layers of different
// height, painted supports and painted seams. And pauses that somebody adds by hand.
//
//   node tools/shop-sim/heights.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { writeFileSync } from "node:fs";
import { archive, box, doc, laid, mesh, RELS, stl, sum } from "./files.mjs";
import { check, picture as shoot, publish, start, step, visit } from "./harness.mjs";

process.env.SHOP_MACHINES = "ada,cora";
const picture = (name) => shoot(page, `heights-${name}`);
const near = (a, b, by) => Math.abs(a - b) <= by;

/** From PrusaSlicer: one thing, with what is said of it and painted on it. */
const prusa = (name, triangles, { said = {}, paint = {}, files = {} } = {}) => archive(name, {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh(triangles, paint)}</object>`, '<item objectid="1" transform="1 0 0 0 1 0 0 0 1 100 100 0"/>'),
  "Metadata/Slic3r_PE_model.config": `<?xml version="1.0"?><config><object id="1"><metadata type="object" key="name" value="${name.split(".")[0]}"/><volume firstid="0" lastid="${triangles.length - 1}"><metadata type="volume" key="name" value="Part"/><metadata type="volume" key="volume_type" value="ModelPart"/></volume></object></config>`,
  "Metadata/Slic3r_PE.config": Object.entries({ layer_height: "0.2", first_layer_height: "0.2", nozzle_diameter: "0.4", perimeters: "2", brim_type: "no_brim", support_material: "0", ...said }).map(([k, v]) => `; ${k} = ${v}\n`).join(""),
  ...files,
});
const pauses = (...list) => ({ "Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml": `<?xml version="1.0" encoding="utf-8"?>\n<custom_gcodes_per_print_z>\n${list.map(([z, note]) => `<code print_z="${z}" type="1" extruder="1" color="" extra="${note}" gcode="M601"/>`).join("\n")}\n<mode value="SingleExtruder"/>\n</custom_gcodes_per_print_z>` });
const magnet = () => prusa("Magnet.3mf", box([0, 0, 0], [20, 20, 4]), { files: pauses([2.2, "Put in the magnet; north up"]) });
/** From Cura, which has its pauses from one of its scripts. */
const cura = () => archive("Nut.3mf", {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh(box([0, 0, 0], [15, 15, 4]))}</object>`, '<item objectid="1"/>'),
  "Cura/Ender.global.cfg": "[general]\nversion = 6\nname = Ender\nid = Ender\n\n[metadata]\ntype = machine\npost_processing_scripts = [PauseAtHeight]\\\\\\nenabled = True\\\\\\npause_at = height\\\\\\npause_height = 2.0\\\\\\ndisplay_text = Put in the nut\\\\\\n\\\\\\n\n\n[containers]\n0 = Ender_user\n",
  "Cura/Ender_user.inst.cfg": "[general]\nversion = 4\nname = Ender_user\ndefinition = creality_ender3\n\n[metadata]\ntype = user\nmachine = Ender\n\n[values]\nadhesion_type = none\nlayer_height = 0.2\nlayer_height_0 = 0.2\n",
});

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_SPEED: "40" });
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  await publish(page);
  const slicer = app.frameLocator("#slicer"), prep = slicer.locator("#prepare"), body = prep.locator("#prep-body"), list = prep.locator("#given");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const group = (name) => prep.getByRole("group", { name, exact: true }), button = (name) => prep.locator("#prep-actions").getByRole("button", { name });
  const settle = () => page.waitForTimeout(900);
  const open = async (...files) => { await app.locator("#files").setInputFiles(files); await button("Slice").waitFor({ timeout: 90000 }); await settle(); };
  const add = async (file, count) => { const [chooser] = await Promise.all([page.waitForEvent("filechooser"), button("Add a model").click()]); await chooser.setFiles([file]); await prep.getByText(`${count} models`).waitFor({ timeout: 30000 }); await settle(); };
  const only = async (name) => { await group("Printer").getByRole("button", { name }).click(); await group("Printer").getByRole("button", { name, pressed: true }).waitFor(); await settle(); };
  const away = async () => { await prep.getByRole("button", { name: "Leave this" }).click({ timeout: 60000 }); await prep.waitFor({ state: "detached", timeout: 60000 }); };
  const line = prep.locator(".from"), sheet = async () => { await line.click(); await list.waitFor(); }, done = async () => { await list.getByRole("button", { name: "Done" }).click(); await settle(); };
  const flip = (name) => list.getByRole("switch", { name });
  await card("Ada").waitFor({ timeout: 30000 });
  await app.locator("body").evaluate(() => { const send = putFile; globalThis.made = []; putFile = (name, data, ...more) => { made.push(new TextDecoder().decode(data)); return send(name, data, ...more); }; });
  let count = 0;
  const slice = async () => {
    await button("Slice").click();
    await button("Print it").or(prep.getByRole("alert")).first().waitFor({ timeout: 180000 });
    check(!await prep.getByRole("alert").count(), await body.innerText());
  };
  const print = async () => {
    await button("Print it").click();
    await prep.waitFor({ state: "detached", timeout: 60000 });
    const [text] = await app.locator("body").evaluate(() => made.splice(0));
    if (process.env.TELL) writeFileSync(`/tmp/heights-${count += 1}.gcode`, text);
    return text;
  };
  const gcode = async () => { await slice(); return print(); };
  const lines = (text) => laid(text).filter((l) => l.kind && l.kind !== "SKIRT"), tops = (text) => [...new Set(lines(text).map((l) => Math.round(l.z * 1000) / 1000))].sort((a, b) => a - b);
  /** Where a file waits: how high the layer below is and the one that comes, and what it says. */
  const waits = (text) => [...text.matchAll(/^M117 ?(.*)\nPAUSE$/gm)].map((m) => { const all = tops(text), before = tops(text.slice(0, m.index)); return [before.at(-1), all[all.indexOf(before.at(-1)) + 1], m[1]]; });
  /** Does what the printer asks for, until it says something. */
  const follow = async (what) => {
    for (let k = 0; k < 900 && !await card("Ada").getByText(what).count(); k += 1) {
      const main = app.locator("#sheet button.main"), mine = card("Ada").getByRole("button", { name: /^(Change the filament|Say what is in it)$/ });
      if (await main.count() && await main.first().isEnabled().catch(() => false)) await main.first().click({ timeout: 2000 }).catch(() => {}); else if (await mine.count()) await mine.first().click({ timeout: 2000 }).catch(() => {});
      await page.waitForTimeout(300);
    }
    await card("Ada").getByText(what).first().waitFor({ timeout: 5000 });
  };
  const carryOn = () => card("Ada").getByRole("button", { name: "Carry on" }).click();

  const notes = body.locator(".wait-row input");

  if (!process.env.LATER) {
  // A pause from PrusaSlicer's file, and one more by hand.
  await open(magnet());
  await only("Ada");
  await sheet();
  if (process.env.TELL) console.log((await list.innerText()).replace(/\n+/g, " | "));
  check(await flip("Pause 2 mm up").isChecked() && /Put in the magnet, north up/.test(await list.innerText()), "the file's pause is there and on");
  await picture("list");
  await done();
  await slice();
  check(await notes.count() === 1 && await notes.first().inputValue() === "Put in the magnet, north up", "what it waits for is shown before it is printed");
  await body.locator(".wait-row").getByText("Pause after layer 10, 2 mm up").waitFor();
  await picture("sliced");
  await prep.getByRole("button", { name: "Add a pause" }).click();
  check(await prep.locator("#pause-here").innerText() === "Pause after layer 10" && await prep.locator("#pause-here").isDisabled(), "it begins in the middle, where it waits already");
  await prep.locator("#core").focus();
  for (let i = 0; i < 5; i += 1) await page.keyboard.press("ArrowUp");
  await picture("where");
  check(await prep.locator("#pause-here").innerText() === "Pause after layer 15", await prep.locator("#pause-here").innerText());
  await prep.locator("#pause-here").click();
  await body.locator(".wait-row").getByText("Pause after layer 15, 3 mm up").waitFor();
  check(await notes.count() === 2 && await notes.nth(1).evaluate((e) => e === document.activeElement), "one can write at once what it is for");
  await notes.nth(1).fill("Lay in the {ribbon} (red)");
  await picture("by-hand");
  await body.evaluate((e) => { (e.closest("#prep-panel") ?? e).scrollTop = 0; });
  await picture("by-hand-top");
  const first = await print(), at = waits(first);
  console.log("    ", JSON.stringify(at));
  check(at.length === 2 && near(at[0][0], 2, 1e-3) && near(at[0][1], 2.2, 1e-3) && at[0][2] === "Put in the magnet, north up", "it waits after 2 mm");
  check(near(at[1][0], 3, 1e-3) && at[1][2] === "Lay in the {ribbon} (red)", "and after 3 mm");
  // The printer waits there, and says what for.
  if (await card("Ada").getByRole("button", { name: "It is empty" }).count()) await card("Ada").getByRole("button", { name: "It is empty" }).click();
  await follow("Put in the magnet, north up");
  await card("Ada").getByText("The print waits for you. After 10 minutes the nozzle goes off. The bed stays warm for 24 hours.").waitFor();
  await picture("waits");
  await carryOn();
  await follow("Lay in the {ribbon} (red)");
  await carryOn();
  await follow("is done");
  check(!/ribbon/.test(await card("Ada").innerText()), "and nothing stays of it");
  step("a print waits where the file says and where somebody wants it, and says what for");
  }

  // Cura's, and without it.
  await open(cura());
  await only("Ada");
  await slice();
  await body.locator(".wait-row").getByText("Pause after layer 10, 2 mm up").waitFor();
  check(await notes.first().inputValue() === "Put in the nut", "Cura's are read too");
  await body.getByRole("button", { name: "Do not pause there" }).click();
  await body.locator(".wait-row").waitFor({ state: "detached" });
  await prep.locator("#pause-here").waitFor();
  const without = await print();
  check(!/^PAUSE$/m.test(without), "and can be taken out");
  step("Cura's pauses are read, and can be taken out");

  // On another side its heights are not those of the file any more.
  await open(magnet());
  await only("Ada");
  const seen = await slicer.locator("#prep-view").boundingBox();
  await page.mouse.click(seen.x + seen.width / 2, seen.y + seen.height * 0.21);
  await prep.locator("#tools").getByRole("button", { name: "Turn" }).click();
  await prep.locator("#tool-panel").getByRole("button", { name: /^Turn around/ }).first().click();
  await settle();
  await slice();
  await body.getByText("Magnet lies on another side than in its file, so the layers and pauses that it has there are left out.").waitFor();
  await picture("turned");
  check(!/^PAUSE$/m.test(await print()), "a pause that no longer fits is left out");
  step("a model on another side has none of its file's heights, and the app says so");

  // Layers as PrusaSlicer has them, with a pause at one of those, and beside something else.
  const profile = [0, 0.2, 0.2, 0.2, 2, 0.2, 3, 0.1, 4, 0.1, 6, 0.3, 8, 0.3], layered = (name) => prusa(name, box([0, 0, 0], [15, 15, 8]), { files: { "Metadata/Slic3r_PE_layer_heights_profile.txt": `slic3r_layer_heights_profile=1\nobject_id=1|${profile.join(";")}\n` } });
  await open(layered("Dome.3mf"));
  await only("Ada");
  await sheet();
  check(await flip("Layers of different height").isChecked() && /0\.1 to 0\.3 mm/.test(await list.innerText()), "layers of different height are there and on");
  await picture("layers-list");
  await done();
  await slice();
  await picture("layers");
  const third = tops(await print());
  const thick = (z) => { for (let i = 2; i < profile.length; i += 2) if (z < profile[i]) return profile[i - 1] + (profile[i + 1] - profile[i - 1]) * (z - profile[i - 2]) / (profile[i] - profile[i - 2]); return profile.at(-1); };
  const wrong = third.slice(1).map((z, i) => [z, z - third[i], thick((z + third[i]) / 2)]).filter(([z, is, wanted]) => z > 0.5 && !near(is, wanted, 0.02));
  console.log(`     ${third.length} layers up to ${third.at(-1)} mm, ${wrong.length} not as wanted`);
  check(!wrong.length && near(third.at(-1), 8, 0.16) && third.length > 40, `each layer is as thick as the file says: ${JSON.stringify(wrong.slice(0, 4))}`);
  await open(layered("Dome.3mf"));
  await only("Ada");
  await add(stl("Post.stl", box([0, 0, 0], [10, 10, 12])), 2);
  const both = tops(await gcode()), steps = both.slice(1).map((z, i) => z - both[i]);
  console.log(`     beside a post: ${both.length} layers up to ${both.at(-1)} mm, ${Math.min(...steps).toFixed(3)} to ${Math.max(...steps).toFixed(3)} mm`);
  check(near(both.at(-1), 12, 0.16) && near(Math.min(...steps), 0.1, 0.02) && Math.max(...steps) < 0.21, "beside something else each layer is as thin as the most careful wants it");
  step("layers are as thick as the file says");

  // A table on one leg: only half of what hangs is painted.
  const table = [...box([16, 16, 0], [8, 8, 8]), ...box([0, 0, 8], [40, 40, 2])], under = { 12: 'slic3rpe:custom_supports="4"' };
  await open(prusa("Table.3mf", table, { said: { support_material: "1", support_material_auto: "0" }, paint: under }));
  await only("Ada");
  await sheet();
  if (process.env.TELL) console.log((await list.innerText()).replace(/\n+/g, " | "));
  check(await flip("Painted supports").isChecked(), "painted supports are there and on");
  await done();
  await picture("held");
  check(await group("Supports").getByRole("button", { name: "Only where painted" }).getAttribute("aria-pressed") === "true", "the choice says so");
  await slice();
  await picture("held-sliced");
  const held = (text) => laid(text).filter((l) => /SUPPORT/.test(l.kind)), sides = (all) => { const xs = lines(all).filter((l) => /WALL/.test(l.kind)).flatMap((l) => [l.x0, l.x1]), ys = lines(all).filter((l) => /WALL/.test(l.kind)).flatMap((l) => [l.y0, l.y1]), [x, y] = [Math.min(...xs), Math.min(...ys)]; const of = held(all); return [sum(of.filter((l) => l.x - x > l.y - y)), sum(of.filter((l) => l.x - x < l.y - y))].map(Math.round); };
  const some = sides(await print());
  console.log(`     painted: ${some} mm³ on either side`);
  check(Math.max(...some) > 300 && Math.min(...some) < 0.12 * Math.max(...some), "supports are only where they are painted");
  // Everywhere but where they are not wanted.
  await open(prusa("Table.3mf", table, { said: { support_material: "1", support_material_auto: "1" }, paint: { 12: 'slic3rpe:custom_supports="8"' } }));
  await only("Ada");
  const but = sides(await gcode());
  console.log(`     kept free: ${but} mm³`);
  check(Math.max(...but) > 300 && Math.min(...but) < 0.12 * Math.max(...but) && (but[0] > but[1]) !== (some[0] > some[1]), "and not where they are painted away");
  await open(prusa("Table.3mf", table, { said: { support_material: "1", support_material_auto: "0" }, paint: under }));
  await only("Ada");
  await group("Supports").getByRole("button", { name: "None" }).click();
  await settle();
  check(!held(await gcode()).length, "with none there are none");
  step("supports are where they are painted");

  // A seam on one side of a block: triangles 8 and 9 are the one at its left.
  const seam = async (triangles) => {
    await open(prusa("Block.3mf", box([0, 0, 0], [20, 20, 5]), { paint: Object.fromEntries(triangles.map((t) => [t, 'slic3rpe:custom_seam="4"'])) }));
    await only("Ada");
    await sheet();
    check(await flip("Painted seams").isChecked(), "painted seams are there and on");
    await done();
    if (triangles[0] === 8) await picture("seam");
    const all = laid(await gcode()), outer = all.filter((l) => l.kind === "WALL-OUTER"), [x, X] = [Math.min(...outer.map((l) => l.x0)), Math.max(...outer.map((l) => l.x0))];
    const starts = all.filter((l, i) => l.kind === "WALL-OUTER" && all[i - 1]?.kind !== "WALL-OUTER" && l.z > 0.5);
    return [starts.filter((l) => near(l.x0, x, 0.1)).length, starts.filter((l) => near(l.x0, X, 0.1)).length, starts.length];
  };
  const left = await seam([8, 9]), right = await seam([10, 11]);
  console.log(`     seams: painted left ${left}, painted right ${right}`);
  check(left[0] === left[2] && !left[1] && right[1] === right[2] && !right[0] && left[2] > 15, "every seam is where it is painted");
  step("seams are where they are painted");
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
