// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers of Prusa's that keep their firmware, in a real Chrome: a CORE One L+, and one with
// the INDX and its eight tools. Each is set up from nothing with the two files that the app
// saves for its USB stick, and gets its files, packed as PrusaSlicer packs them.
//
//   node tools/shop-sim/prusa.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// The printers are made up after Prusa's firmware: tools/printers/prusa.py.

import { check, dir, file, picture as shoot, start, step, visit } from "./harness.mjs";
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { crc32 } from "node:zlib";

const picture = (name) => shoot(page, `prusa-${name}`);
const printers = [];

function gcode(model, tool, layers = 30, special = "") {
  const out = ["M862.3 P \"COREONE\"", tool ? `T${tool}` : "", "G28", "G90", "M83"];
  for (let layer = 0; layer < layers; layer += 1) {
    out.push(`;LAYER:${layer}`, `G1 Z${(0.2 * (layer + 1)).toFixed(2)} F600`);
    for (let i = 0; i < 80; i += 1) out.push(`G1 X${(100 + 20 * Math.cos(i / 12)).toFixed(3)} Y${(100 + 20 * Math.sin(i / 12)).toFixed(3)} E0.1 F3000`);
    if (layer === 4 && special) out.push(special);
  }
  const kinds = Array(tool + 1).fill("ABS").with(tool, "PLA").join(";");
  const about = { printer_model: model, filament_type: kinds, extruder_colour: Array(tool + 1).fill("#FFFFFF").join(";"), nozzle_diameter: "0.4", layer_height: "0.2", "filament used [mm]": "1500.00", "estimated printing time (normal mode)": "11m 7s" };
  return { code: `${out.filter(Boolean).join("\n")}\n`, about };
}
const asText = ({ code, about }) => code + Object.entries(about).map(([k, v]) => `; ${k} = ${v}\n`).join("");
/** The same as a .bgcode, with nothing in it made smaller. */
function binary({ code, about }) {
  const head = Buffer.alloc(10);
  head.write("GCDE"); head.writeUInt32LE(1, 4); head.writeUInt16LE(1, 8);
  const block = (kind, text) => {
    const data = Buffer.from(text), front = Buffer.alloc(10), sum = Buffer.alloc(4);
    front.writeUInt16LE(kind, 0); front.writeUInt32LE(data.length, 4);
    sum.writeUInt32LE(crc32(Buffer.concat([front, data])));
    return Buffer.concat([front, data, sum]);
  };
  const ini = (all) => Object.entries(all).map(([k, v]) => `${k}=${v}\n`).join("");
  return Buffer.concat([head, block(0, "Producer=PrusaSlicer 2.9.5\n"), block(3, ini(about)), block(4, ini(about)), block(2, ini(about)), block(1, code)]);
}

const env = { SHOP_MACHINES: "", SHOP_SPEED: "1", SHOP_RELAYS: "4", SHOP_SCREEN: "none" };
let running, browser, page, failed = false;
try {
  running = await start(0, [], "", env);
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const sheet = app.locator("#sheet");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 30000 });
  const about = (name) => card(name).getByRole("button", { name: /More about/ }).click();
  /** What somebody does with the stick. */
  async function stick(name, tools) {
    const folder = join(dir, name);
    mkdirSync(folder, { recursive: true });
    for (const one of ["prusa_printer_settings.ini", "connect.der"]) {
      const [saved] = await Promise.all([page.waitForEvent("download"), sheet.getByRole("button", { name: one }).click()]);
      check(saved.suggestedFilename() === one, `it is called ${one}`);
      await saved.saveAs(join(folder, one));
    }
    await sheet.getByText("✓ connect.der").waitFor();
    await picture(`stick-${name}`);
    const printer = spawn("python3", [join(import.meta.dirname, "../printers/prusa.py"), folder, join(folder, "printed"), String(tools)], { stdio: ["ignore", "inherit", "inherit"] });
    printers.push(printer);
    return folder;
  }

  await tap(app.locator("#more"), "Set up a printer");
  await tap(sheet, "CORE One L and L+");
  check(await sheet.getByRole("button", { name: "Add it" }).isDisabled(), "nothing is made up about it");
  await tap(sheet, "0.4 mm");
  await sheet.locator("#re-name").fill("CORE One L+");
  await picture("plain");
  await tap(sheet, "Add it");
  await sheet.getByText("Two files for a USB stick").waitFor({ timeout: 20000 });
  const plain = await stick("plain", 1);
  await sheet.getByText("CORE One L+ is there").waitFor({ timeout: 30000 });
  await tap(sheet, "Done");
  step("a CORE One L+ finds this device by what is on its USB stick");

  await tap(app.locator("#more"), "Add a machine");
  await tap(sheet, "CORE One INDX - 8T");
  await tap(sheet, "0.4 mm");
  await picture("indx");
  await tap(sheet, "Add it");
  await sheet.getByText("Two files for a USB stick").waitFor({ timeout: 20000 });
  const indx = await stick("indx", 8);
  await sheet.getByText("CORE One INDX - 8T is there").waitFor({ timeout: 30000 });
  await tap(sheet, "Done");
  step("so does one with eight tools, at a place of its own");

  for (const name of ["CORE One L+", "INDX"]) {
    await tap(card(name), "It is empty");
    // The printer says itself what is in it.
    await about(name);
    await sheet.getByText("white PLA").first().waitFor();
    if (name === "INDX") for (const what of ["Tool 1", "orange PLA", "Tool 3", "Tool 8"]) await sheet.getByText(what).first().waitFor();
    await picture(`loaded-${name === "INDX" ? "indx" : "plain"}`);
    await sheet.locator("[data-act=close]").first().click();
  }
  await picture("both");

  const hook = gcode("COREONEL", 0, 60), clip = gcode("COREONE_INDX8T", 2, 60);
  await app.locator("#files").setInputFiles([{ name: "Hook.bgcode", mimeType: "application/octet-stream", buffer: binary(hook) }, file("Clip.gcode", asText(clip))]);
  await sheet.getByRole("button", { name: /^Make 2 parts/ }).click({ timeout: 30000 });
  await card("INDX").getByText(/Printing|Sending the file/).first().waitFor({ timeout: 30000 });
  await picture("printing");
  await card("CORE One L+").getByText("Hook is done").waitFor({ timeout: 60000 });
  await card("INDX").getByText("Clip is done").waitFor({ timeout: 60000 });
  await picture("done");
  check(readFileSync(join(plain, "printed"), "utf8").includes(hook.code), "the printer got what was packed");
  check(readFileSync(join(indx, "printed"), "utf8") === asText(clip), "and the other all of its file");
  const { tool_mapping: mapped } = JSON.parse(readFileSync(join(indx, "printed.json"), "utf8"));
  check(JSON.stringify(mapped) === '{"3":[5]}', `the fifth tool has that filament, and prints what was sliced for the third (${JSON.stringify(mapped)})`);
  for (const name of ["CORE One L+", "INDX"]) await tap(card(name), "It came out well");
  step("each gets the file that was sliced for it, and prints it with the right tool");

  // Its settings are written again, and it does not need a new stick for them.
  await about("INDX");
  await sheet.getByRole("button", { name: /^Settings/ }).click();
  await tap(sheet, "Save");
  await sheet.getByText("CORE One INDX - 8T is there").waitFor({ timeout: 30000 });
  await tap(sheet, "Done");
  await app.locator("#files").setInputFiles([file("Long.gcode", asText(gcode("COREONE_INDX8T", 1, 30, ";WAIT")))]);
  await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
  await tap(card("INDX"), "Pause", { timeout: 30000 });
  await card("INDX").getByText("Paused").waitFor({ timeout: 20000 });
  await tap(card("INDX"), "Carry on");
  await card("INDX").getByText("Long is done").waitFor({ timeout: 60000 });
  step("it is known again after its settings have changed, waits, and goes on");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.error(error.message);
  console.error(await page?.frameLocator("#app").locator("body").innerText({ timeout: 5000 }).catch(() => ""));
  await picture("failed").catch(() => {});
  if (page) await page.screenshot({ path: join(dir, "failed.png") }).then(() => console.error(`see ${join(dir, "failed.png")}`));
  console.error(running?.said().slice(-2000));
} finally {
  await browser?.close();
  running?.device.kill();
  printers.forEach((printer) => printer.kill());
}
process.exit(failed ? 1 : 0);
