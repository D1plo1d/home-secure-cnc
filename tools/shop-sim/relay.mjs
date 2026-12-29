// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers that keep their maker's firmware, in a real Chrome: a Snapmaker on the USB cable and
// a Bambu Lab on the Wi-Fi are set up, get their files, and are lost and found again.
//
//   tools/printers/run.sh node tools/shop-sim/relay.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// The servers that it speaks to are real ones, and the printers behind them are not:
// see tools/printers/run.sh.

import { check, dir, file, picture as shoot, start, step, visit } from "./harness.mjs";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const picture = (name) => shoot(page, `relay-${name}`);
const place = process.env.PRINTERS;
check(place, "tools/printers/run.sh starts what this needs");

/** G-code as slicers for these printers write it. */
function gcode(model, material, layers = 30, special = "") {
  const out = [`; printer_model = ${model}`, `; filament_type = ABS;${material}`, "; filament_colour = #000000;#FFFFFF", "; layer_height = 0.2", "; nozzle_diameter = 0.4", "; total filament length [mm] : 1500.00", "; model printing time: 5m 2s; total estimated time: 11m 7s", "T1", "G28", "G90", "M83", "G1 X-20 Y250 E5 F3000"];
  for (let layer = 0; layer < layers; layer += 1) {
    out.push(`;LAYER:${layer}`, `G1 Z${(0.2 * (layer + 1)).toFixed(2)} F600`);
    for (let i = 0; i < 80; i += 1) out.push(`G1 X${(100 + 20 * Math.cos(i / 12)).toFixed(3)} Y${(100 + 20 * Math.sin(i / 12)).toFixed(3)} E0.1 F3000`);
    if (layer === 4 && special) out.push(special);
  }
  return [...out, ""].join("\n");
}
/** As Bambu Studio exports a sliced plate. */
function packed(text) {
  const from = join(dir, "plate.gcode"), to = join(dir, "sliced.3mf");
  writeFileSync(from, text);
  execFileSync("python3", ["-c", "import sys, zipfile\nz = zipfile.ZipFile(sys.argv[2], 'w', zipfile.ZIP_DEFLATED)\nz.write(sys.argv[1], 'Metadata/plate_1.gcode')\nz.writestr('3D/3dmodel.model', '<model/>')\nz.close()", from, to]);
  return readFileSync(to);
}

const env = { SHOP_MACHINES: "", SHOP_SPEED: "1", SHOP_RELAYS: "4", SHOP_SCREEN: "none", SHOP_PORTS: "7125:17125,8883:18883,990:10990", SHOP_MAKER: join(import.meta.dirname, "../../crates/hs-relay/tests/maker.bin") };
let running, browser, page, failed = false;
try {
  running = await start(0, [], "", env);
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const sheet = app.locator("#sheet");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 30000 });
  const about = (name) => card(name).getByRole("button", { name: /More about/ }).click();

  await picture("empty");
  await tap(app.locator("#more"), "Set up a printer");
  await sheet.getByText("Which printer is it?").waitFor();
  await picture("which");
  await tap(sheet, "U1");
  await picture("how");
  await tap(sheet, "With a USB cable", { exact: false });
  check(await sheet.getByRole("button", { name: "Add it" }).isDisabled(), "nothing is made up about it");
  await tap(sheet, "0.4 mm");
  await picture("cable");
  await tap(sheet, "Add it");
  await sheet.getByText("U1 is there").waitFor({ timeout: 20000 });
  await picture("found");
  await tap(sheet, "Done", { exact: true });
  step("a Snapmaker on the USB cable is found");

  await tap(app.locator("#more"), "Add a machine");
  await tap(sheet, "P1S");
  await sheet.locator("#re-host").fill("127.0.0.1");
  await sheet.locator("#re-code").fill("11112222");
  await sheet.locator("#re-serial").fill("01p00a000000001");
  await tap(sheet, "0.4 mm");
  await picture("wifi");
  await tap(sheet, "Add it");
  await sheet.getByText("It does not accept the access code.").waitFor({ timeout: 20000 });
  await picture("refused");
  await tap(sheet, "Look at its settings");
  check(await sheet.locator("#re-serial").inputValue() === "01P00A000000001", "what was said about it is still there");
  await sheet.locator("#re-code").fill("12345678");
  await tap(sheet, "Save");
  await sheet.getByText("P1S is there").waitFor({ timeout: 30000 });
  await tap(sheet, "Done", { exact: true });
  step("a Bambu Lab is found once its access code is right");

  await tap(app.locator("#more"), "Add a machine");
  await tap(sheet, "U1");
  check(await sheet.getByRole("button", { name: /With a USB cable/ }).isDisabled(), "there is one cable");
  await tap(sheet, "Back");
  await tap(sheet, "Cancel");

  // Each says once that its bed is empty, and what is in it.
  for (const name of ["U1", "P1S"]) {
    await tap(card(name), "It is empty");
  }
  // They say themselves what is in them, as far as they know.
  await about("P1S");
  await sheet.getByText("AMS A3").waitFor();
  await sheet.getByText("white PLA").waitFor();
  await picture("slots");
  await tap(sheet, "Done");
  await about("U1");
  await sheet.getByText("Something nobody has said").waitFor();
  await tap(sheet, "Change Head 4");
  await sheet.getByText("What is in Head 4?").waitFor();
  await tap(sheet, "green");
  await picture("said");
  await tap(sheet, "green PLA is in it");
  await about("U1");
  await sheet.getByText("green PLA").waitFor();
  await tap(sheet, "Done");
  await picture("both");
  step("what is in each of their places they say, and otherwise somebody does");

  const both = gcode("Bambu Lab P1S", "PLA");
  await app.locator("#files").setInputFiles([file("Hook.gcode", gcode("Snapmaker U1", "PLA")), { name: "Clip.gcode.3mf", mimeType: "model/3mf", buffer: packed(both) }]);
  await sheet.getByRole("button", { name: /^Make 2 parts/ }).waitFor();
  await picture("files");
  await sheet.getByRole("button", { name: /^Make 2 parts/ }).click();
  await card("U1").getByText(/Printing|Sending the file/).first().waitFor({ timeout: 20000 });
  await card("P1S").getByText("Printing").first().waitFor({ timeout: 20000 });
  await picture("printing");
  await card("U1").getByText("Hook is done").waitFor({ timeout: 60000 });
  await card("P1S").getByText("Clip is done").waitFor({ timeout: 60000 });
  await picture("done");
  check(readFileSync(join(place, "bambu/printed"), "utf8") === both, "the printer got all of its file");
  const asked = JSON.parse(readFileSync(join(place, "bambu/printed.json"), "utf8"));
  check(asked.use_ams && asked.ams_mapping[1] === 2, `and takes the white that is in it (${asked.ams_mapping})`);
  for (const name of ["U1", "P1S"]) await tap(card(name), "It came out well");
  step("each gets the file that was sliced for it, and prints it");

  // Two colours, each from where it is, whatever the slicer's order.
  const two = gcode("Bambu Lab P1S", "PLA", 10, "T0").replace("ABS;PLA", "PLA;PLA").replace("#000000;#FFFFFF", "#FAFAFA;#1010F0");
  await app.locator("#files").setInputFiles([{ name: "Flag.gcode.3mf", mimeType: "model/3mf", buffer: packed(two) }, file("Sign.gcode", two.replace("Bambu Lab P1S", "Snapmaker U1").replace("#FAFAFA", "#309048"))]);
  await sheet.getByRole("button", { name: /^Make 2 parts/ }).click();
  await card("P1S").getByText("Flag is done").waitFor({ timeout: 60000 });
  await card("U1").getByText("Sign is done").waitFor({ timeout: 60000 });
  const mapped = JSON.parse(readFileSync(join(place, "bambu/printed.json"), "utf8")).ams_mapping;
  check(JSON.stringify(mapped) === "[2,0]", `the white from the third slot, the blue from the first (${mapped})`);
  const heads = JSON.parse(readFileSync(join(place, "moonraker/heads.json"), "utf8"));
  check(heads[0] === 3 && heads[1] === 2 && heads.used === "2,3", `the green from the fourth head, the blue from the third (${JSON.stringify(heads)})`);
  for (const name of ["U1", "P1S"]) await tap(card(name), "It came out well");
  step("and prints in two colours");

  // One of them is on the holder, where a person changes it: only once somebody has agreed to that.
  const soft = two.replace("PLA;PLA", "TPU;PLA").replace("#FAFAFA", "#000000");
  await about("P1S");
  await tap(sheet, "Change Holder");
  await tap(sheet, "black");
  await tap(sheet, "black TPU is in it");
  await app.locator("#files").setInputFiles([{ name: "Hinge.gcode.3mf", mimeType: "model/3mf", buffer: packed(soft) }]);
  await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
  const package_ = app.locator(".package", { hasText: "Hinge" }).first();
  await picture("holder");
  await package_.getByRole("button", { name: /^Use the holder: / }).click();
  await card("P1S").getByText(/^Push the filament/).first().waitFor({ timeout: 60000 });
  await card("P1S").getByText(/^Look whether filament/).first().waitFor({ timeout: 20000 });
  await picture("by-hand");
  await tap(card("P1S"), "Carry on");
  await card("P1S").getByText("Hinge is done").waitFor({ timeout: 60000 });
  const places = JSON.parse(readFileSync(join(place, "bambu/printed.json"), "utf8")).ams_mapping2.map((p) => `${p.ams_id}.${p.slot_id}`);
  check(places.join() === "255.0,0.0", `the black from the holder, the blue from the first slot (${places})`);
  await tap(card("P1S"), "It came out well");
  step("the holder goes together with the AMS, if somebody changes it by hand");

  // The device is off for a while, and the printer goes on by itself.
  await app.locator("#files").setInputFiles([{ name: "Long.gcode.3mf", mimeType: "model/3mf", buffer: packed(gcode("Bambu Lab P1S", "PLA", 30, ";WAIT")) }]);
  await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
  await card("P1S").getByText(/layer 5/).waitFor({ timeout: 30000 });
  await tap(card("P1S"), "Pause");
  await card("P1S").getByText("Paused").waitFor({ timeout: 20000 });
  await picture("paused");
  const port = running.manifest.control_port;
  running.device.kill("SIGKILL");
  await new Promise((r) => running.device.once("exit", r));
  running = await start(port, [], "", env);
  await page.goto(`http://localhost:${port}/?room=http://localhost:${port}`);
  await page.click("#unlock");
  await page.click("#device0");
  await card("P1S").getByText("Paused").waitFor({ timeout: 60000 });
  await tap(card("P1S"), "Carry on");
  await card("P1S").getByText("Long is done").waitFor({ timeout: 60000 });
  await tap(card("P1S"), "It came out well");
  step("a print goes on while the device is off, and is known again");

  // What the printer gives up, it says why.
  await app.locator("#files").setInputFiles([file("Bad.gcode", gcode("Snapmaker U1", "PLA", 10, ";BREAK"))]);
  await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
  if (await card("U1").getByText("Is the bed empty?").count()) await tap(card("U1"), "It is empty");
  await card("U1").getByText("Extrude below minimum temp").waitFor({ timeout: 60000 });
  await picture("gave-up");
  await tap(card("U1"), "It is empty");
  step("what a printer says is wrong is passed on");

  await about("U1");
  await picture("about");
  await tap(sheet, "Stop everything now");
  await card("U1").getByText("The printer has stopped").waitFor({ timeout: 20000 });
  await picture("stopped");
  await tap(card("U1"), "It is safe again");
  await card("U1").getByText("The printer has stopped").waitFor({ state: "detached", timeout: 20000 });
  step("everything can be switched off, and on again");
  // Another device, with a printer that nobody has heard of: Klipper with a changer.
  await browser.close();
  running.device.kill();
  running = await start(0, [], "vera-", { ...env, SHOP_PORTS: "7125:17127" });
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  {
    const sheet = app.locator("#sheet"), card = app.locator("#stations .card").first();
    await tap(app.locator("#more"), "Set up a printer");
    await sheet.getByText("It has Moonraker, as with Mainsail or Fluidd").click();
    await tap(sheet, "Over your Wi-Fi", { exact: false });
    for (const [key, value] of Object.entries({ host: "127.0.0.1", model: "Voron", wide: "250", deep: "250", high: "230", name: "Vera" })) await sheet.locator(`#re-${key}`).fill(value);
    await tap(sheet, "0.4 mm");
    await tap(sheet, "Add it");
    await sheet.getByText("Vera is there").waitFor({ timeout: 20000 });
    await tap(sheet, "Done", { exact: true });
    await tap(card, "It is empty");
    await card.getByRole("button", { name: /More about/ }).click();
    await sheet.getByText("Slot 3").waitFor();
    for (const [slot, colour] of [["Slot 1", "red"], ["Slot 3", "blue"]]) {
      await tap(sheet, `Change ${slot}`);
      await tap(sheet, "PLA");
      await tap(sheet, colour);
      await tap(sheet, `${colour} PLA is in it`);
      await card.getByRole("button", { name: /More about/ }).click();
    }
    await picture("changer");
    await tap(sheet, "Done");
    const flag = (tied) => gcode("Voron", "PLA", 10, "T0").replace("ABS;PLA", "PLA;PLA").replace("#000000;#FFFFFF", "#C8372D;#3565B5").replace("T1\nG28", `${tied ? "START_PRINT TOOL=1\n" : ""}T1\nG28`);
    await app.locator("#files").setInputFiles([file("Flag.gcode", flag(false))]);
    await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
    await card.getByText("Flag is done").waitFor({ timeout: 60000 });
    const sent = readFileSync(join(place, "changer/printed"), "utf8");
    check(sent.includes("\nT2\n") && sent.includes("\nT0\n") && !sent.includes("\nT1\n"), "the blue comes from the third slot");
    await tap(card, "It came out well");
    step("a printer with a changer prints in two colours");
    await app.locator("#files").setInputFiles([file("Tied.gcode", flag(true))]);
    await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
    await card.getByText("in Slot 2").waitFor({ timeout: 20000 });
    await picture("tied");
    step("one that tells a macro the number is asked for where the slicer has it");
  }
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.error(error.message);
  if (page) await page.screenshot({ path: join(dir, "failed.png") }).then(() => console.error(`see ${join(dir, "failed.png")}`));
  console.error(running?.said().slice(-2000));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
