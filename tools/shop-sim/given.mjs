// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The settings that a 3MF file brings along, in a real Chrome: files as PrusaSlicer, Bambu Studio and Cura write them.
// Which are used by themselves, that somebody can choose, and that no G-code of a file gets into a print.
//
//   node tools/shop-sim/given.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { writeFileSync } from "node:fs";
import { archive, box, doc, laid, mesh, RELS, sum } from "./files.mjs";
import { check, picture as shoot, publish, start, step, visit } from "./harness.mjs";

process.env.SHOP_MACHINES = "ada,cora";
const picture = (name) => shoot(page, `given-${name}`);
const near = (a, b, by) => Math.abs(a - b) <= by;

/** From PrusaSlicer: a plate, and a block that changes the infill in half of it. */
const prusa = () => {
  const plate = box([0, 0, 0], [40, 30, 6]), block = box([20, -1, -1], [30, 40, 10]);
  const volume = (from, to, name, type, more = "") => `<volume firstid="${from}" lastid="${to}"><metadata type="volume" key="name" value="${name}"/><metadata type="volume" key="volume_type" value="${type}"/><metadata type="volume" key="matrix" value="1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/>${more}</volume>`;
  const said = {
    layer_height: "0.24", first_layer_height: "0.3", perimeters: "4", top_solid_layers: "3", top_solid_min_thickness: "0.7", bottom_solid_layers: "2", fill_density: "12%", fill_pattern: "gyroid", fill_angle: "45", support_material: "0",
    brim_type: "outer_only", brim_width: "4", raft_layers: "0", seam_position: "rear", temperature: "245", first_layer_temperature: "250", bed_temperature: "85", first_layer_bed_temperature: "85", filament_type: "PETG", filament_colour: "#FF8000",
    perimeter_speed: "170", external_perimeter_speed: "50%", infill_speed: "0", nozzle_diameter: "0.4", printer_settings_id: "Original Prusa MK4", start_gcode: '"G28\\nM117 not for this printer\\nG1 X5 Y5 Z-3"', end_gcode: "", complete_objects: "0",
  };
  return archive("Bracket.3mf", {
    "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model">${mesh([...plate, ...block])}</object>`, '<item objectid="1" transform="1 0 0 0 1 0 0 0 1 100 100 0"/>'),
    "Metadata/Slic3r_PE_model.config": `<?xml version="1.0"?><config><object id="1"><metadata type="object" key="name" value="Bracket"/>${volume(0, 11, "Plate", "ModelPart")}${volume(12, 23, "Block", "ParameterModifier", '<metadata type="volume" key="fill_density" value="60%"/>')}</object></config>`,
    "Metadata/Slic3r_PE.config": Object.entries(said).map(([k, v]) => `; ${k} = ${v}\n`).join(""),
  });
};
/** From Bambu Studio, where everything is a list for each filament, with what somebody has changed. */
const bambu = () => archive("Hook.3mf", {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="2" type="model">${mesh(box([0, 0, 0], [20, 20, 5]))}</object>`, '<item objectid="2"/>').replace("<resources>", '<metadata name="Application">BambuStudio-01.10.01.50</metadata><resources>'),
  "Metadata/model_settings.config": '<?xml version="1.0"?><config><object id="2"><metadata key="name" value="Hook"/><metadata key="extruder" value="1"/></object><plate><metadata key="plater_id" value="1"/></plate></config>',
  "Metadata/project_settings.config": JSON.stringify({
    layer_height: "0.16", initial_layer_print_height: "0.2", wall_loops: "6", top_shell_layers: "5", bottom_shell_layers: "3", sparse_infill_density: "25%", sparse_infill_pattern: "3dhoneycomb", enable_support: "1", support_type: "tree(auto)", support_threshold_angle: "30",
    filament_colour: ["#2F6FC4"], filament_type: ["PLA"], nozzle_temperature: ["220"], curr_bed_type: "Textured PEI Plate", textured_plate_temp: ["65"], outer_wall_speed: ["200"], printer_model: "Bambu Lab X1 Carbon", machine_start_gcode: "M1002 gcode_claim_action",
    different_settings_to_system: ["wall_loops;detect_thin_wall", "", ""],
  }),
  "Metadata/custom_gcode_per_layer.xml": '<?xml version="1.0"?><custom_gcodes_per_layer><plate><plate_info id="1"/><layer top_z="2.4" type="1" extruder="1" color="" extra="" gcode="M400 U1"/><mode value="SingleExtruder"/></plate></custom_gcodes_per_layer>',
});
/** From Cura, whose names are the same here. */
const cura = () => archive("Vase.3mf", {
  "_rels/.rels": RELS, "3D/3dmodel.model": doc(`<object id="1" type="model"><metadatagroup><metadata name="cura:infill_sparse_density" type="xs:string">70</metadata><metadata name="cura:print_order" type="xs:string">1</metadata></metadatagroup>${mesh(box([0, 0, 0], [15, 15, 4]))}</object>`, '<item objectid="1"/>'),
  "Cura/Creality+Ender-3.global.cfg": "[general]\nversion = 6\nname = Creality Ender-3\nid = Creality Ender-3\n\n[metadata]\ntype = machine\n\n[containers]\n0 = Creality Ender-3_user\n",
  "Cura/Creality+Ender-3_user.inst.cfg": "[general]\nversion = 4\nname = Creality Ender-3_user\ndefinition = creality_ender3\n\n[metadata]\ntype = user\nmachine = Creality Ender-3\n\n[values]\nadhesion_type = none\nlayer_height = 0.12\nmachine_start_gcode = G28\n",
  "Cura/creality_base_extruder_0+%232_user.inst.cfg": "[general]\nversion = 4\nname = x\ndefinition = creality_ender3\n\n[metadata]\ntype = user\nposition = 0\n\n[values]\nwall_line_count = 5\nspeed_print = 90\ntop_thickness = =layer_height * 4\n",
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
  const open = async (file) => { await app.locator("#files").setInputFiles([file]); await button("Slice").waitFor({ timeout: 90000 }); await settle(); };
  const only = async (name) => { await group("Printer").getByRole("button", { name }).click(); await group("Printer").getByRole("button", { name, pressed: true }).waitFor(); await settle(); };
  const away = async () => { await prep.getByRole("button", { name: "Leave this" }).click({ timeout: 60000 }); await prep.waitFor({ state: "detached", timeout: 60000 }); };
  const line = prep.locator(".from"), sheet = async () => { await line.click(); await list.waitFor(); }, done = async () => { await list.getByRole("button", { name: "Done" }).click(); await settle(); };
  const flip = (name) => list.getByRole("switch", { name, exact: true });
  await card("Ada").waitFor({ timeout: 30000 });
  // What the slicer makes, without printing it.
  await app.locator("body").evaluate(() => { const send = putFile; globalThis.made = []; putFile = (name, data, ...more) => { made.push(new TextDecoder().decode(data)); return send(name, data, ...more); }; });
  let count = 0;
  const gcode = async () => {
    await button("Slice").click();
    await button("Print it").or(prep.getByRole("alert")).first().waitFor({ timeout: 180000 });
    check(!await prep.getByRole("alert").count(), await body.innerText());
    await button("Print it").click();
    await prep.waitFor({ state: "detached", timeout: 60000 });
    const [text] = await app.locator("body").evaluate(() => made.splice(0));
    if (process.env.TELL) writeFileSync(`/tmp/given-${count += 1}.gcode`, text);
    return text;
  };
  const heat = (text) => Math.max(...[...text.matchAll(/^M10[49] S(\d+)/gm)].map((m) => Number(m[1])));
  const layers = (text) => [...new Set(laid(text).filter((l) => l.kind).map((l) => l.z))].sort((a, b) => a - b);

  // What is about the part is used, what is about the printer is not, and neither is any G-code.
  await open(prusa());
  await only("Ada");
  await picture("line");
  console.log("    ", await line.innerText());
  check(/^From the file: \d+ settings used, \d+ left out$/.test(await line.innerText()), await line.innerText());
  await sheet();
  await picture("list");
  await list.locator("#given-list").evaluate((e) => { e.scrollTop = 1e6; });
  await picture("list-end");
  if (process.env.TELL) console.log((await list.innerText()).replace(/\n+/g, " | "));
  check(await flip("Walls").isChecked() && await flip("Infill, Block").isChecked() && !await flip("Nozzle, for PETG").isChecked(), "it is on what is about the part, and only that");
  check(/Start, end and other G-code/.test(await list.innerText()) && !await list.getByRole("switch", { name: /G-code/ }).count(), "G-code has no switch");
  check(/Made for “Original Prusa MK4”/.test(await list.innerText()), "it says which printer it was made for");
  await done();
  const first = await gcode(), z = layers(first);
  check(near(z[0], 0.3, 1e-6) && near(z[1] - z[0], 0.24, 1e-6), `the layers are the file's (${z.slice(0, 3)})`);
  check(heat(first) < 230 && !/not for this printer|Z-3\b/.test(first), `neither its heat (${heat(first)}) nor its G-code is there`);
  {
    const inside = laid(first).filter((l) => l.kind === "FILL"), low = Math.min(...laid(first).filter((l) => /WALL/.test(l.kind)).flatMap((l) => [l.x0, l.x1])), left = sum(inside.filter((l) => l.x < low + 20)), right = sum(inside.filter((l) => l.x > low + 20));
    console.log(`     infill: ${left.toFixed(0)} mm³ on the left, ${right.toFixed(0)} in the block`);
    check(right > 3 * left && left > 10, "the block has more infill, and the rest what the file says");
    const walls = laid(first).filter((l) => /WALL/.test(l.kind) && near(l.z, z[8], 1e-6) && near(l.x, low + 20, 0.6));
    check(!walls.length || walls.every((l) => Math.abs(l.x0 - l.x1) > 0.5), "and no wall runs round it");
  }
  step("what a file says of the part is used by itself, and its G-code never");

  // Somebody wants its heat too, and none of the rest.
  await open(prusa());
  await only("Ada");
  await sheet();
  await flip("Nozzle, for PETG").click();
  await flip("Nozzle, first layer, for PETG").click();
  await settle();
  await flip("All: About the part").click();
  await settle();
  check(!await flip("Walls").isChecked() && await flip("Nozzle, for PETG").isChecked(), "each can be chosen, and all at once");
  await picture("others");
  await done();
  await picture("line-others");
  const second = await gcode(), z2 = layers(second);
  check(heat(second) === 250 && near(z2[2] - z2[1], 0.2, 1e-6), `it has the file's heat and our layers (${heat(second)}, ${z2.slice(0, 3)})`);
  step("somebody can have what is about the printer, and leave out what is about the part");

  // What somebody chooses on the screen counts instead.
  await open(prusa());
  await only("Ada");
  await group("Strength").getByRole("button", { name: "Strong" }).click();
  await settle();
  await sheet();
  check(!await flip("Infill").isChecked() && /12%, yours 40%/.test(await list.innerText()), "what somebody has chosen counts before what the file says");
  await flip("Infill").click();
  await settle();
  await done();
  check(/12% infill/.test(await group("Strength").getByRole("button", { pressed: true }).innerText()), "and the other way round");
  await prep.locator("#prep-body").getByRole("button", { name: "ABS" }).click();
  await settle();
  // A second file does not change what is there.
  const [chooser] = await Promise.all([page.waitForEvent("filechooser"), button("Add a model").click()]);
  await chooser.setFiles([bambu()]);
  await prep.getByText("2 models").waitFor({ timeout: 30000 });
  await settle();
  check(/^From the files: /.test(await line.innerText()), await line.innerText());
  await sheet();
  await picture("two-files");
  check(await flip("Layers").nth(0).isChecked() && !await flip("Layers").nth(1).isChecked(), "of two files the first counts");
  await done();
  await away();
  step("what is chosen on the screen counts, and a second file changes nothing by itself");

  await open(bambu());
  await only("Ada");
  await sheet();
  await picture("bambu");
  if (process.env.TELL) console.log((await list.innerText()).replace(/\n+/g, " | "));
  {
    const text = await list.innerText();
    check(await flip("Supports").isChecked() && /Tree, yours Normal/.test(text) && /60°, yours/.test(text), "Bambu Studio's are read");
    for (const name of ["Pause 2.24 mm up", "Infill pattern: 3dhoneycomb", "Detect thin wall", "Made for “Bambu Lab X1 Carbon”"]) check(text.includes(name), `it says: ${name}`);
  }
  await done();
  await away();

  await open(cura());
  await sheet();
  await flip("Print Speed").click();
  await settle();
  check(/They count for whichever printer takes it: Ada or Cora\./.test(await list.innerText()), "it says that they count for every printer");
  await flip("Print Speed").click();
  await settle();
  await done();
  await only("Ada");
  await sheet();
  await picture("cura");
  if (process.env.TELL) console.log((await list.innerText()).replace(/\n+/g, " | "));
  check(await flip("Layer Height").isChecked() && await flip("Wall Line Count").isChecked() && !await flip("Print Speed").isChecked(), "Cura's are read");
  await done();
  const third = await gcode(), z3 = layers(third);
  check(near(z3[2] - z3[1], 0.12, 1e-6), `and used (${z3.slice(0, 3)})`);
  step("files of Bambu Studio and Cura are read too");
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
