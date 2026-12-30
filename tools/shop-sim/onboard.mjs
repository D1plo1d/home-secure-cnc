// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a device that drives nothing yet to a print that suits its printer: setting
// one up, checking its motors, its slicing profile, what is on a spool by the
// barcode, and that a chip for one machine takes no second.
//
//   node tools/shop-sim/onboard.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, dir, picture as shoot, start, step, tryOut, visit } from "./harness.mjs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const photo = (name) => join(dirname(fileURLToPath(import.meta.url)), "pictures", name);
function box(w, d, h) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], out = Buffer.alloc(84 + 50 * 12);
  out.writeUInt32LE(12, 80);
  let n = 0;
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) {
    for (const t of [[a, b, c], [a, c, e]]) { t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * n + 12 + 4 * k)); n += 1; }
  }
  return { name: "clip.stl", mimeType: "model/stl", buffer: out };
}

let running, browser, page, app, failed = false;
const slicer = () => app.frameLocator("#slicer");
const picture = (name) => shoot(page, name);
const button = (name) => app.getByRole("button", { name });
const its = (name) => slicer().getByRole("button", { name });
const card = (name) => app.locator("#stations .card", { hasText: name }).first();
const setup = () => app.locator("#setup"), sheet = () => app.locator("#sheet");
// What the app was told last.
const shop = () => app.locator("body").evaluate(() => shop);
async function add(search, model, name) {
  await button(/^(Set up a printer|Add a machine)$/).click();
  await app.locator("#su-find").fill(search);
  await setup().getByRole("button", { name: model, exact: true }).click();
  await app.locator("#su-name").fill(name);
}
async function profile(name, change) {
  await card(name).getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: /Slicing profile/ }).click();
  await its("Change a setting").click({ timeout: 60000 });
  await slicer().locator("#find-setting").fill("wall line count");
  const field = slicer().getByRole("textbox", { name: "Wall Line Count", exact: true });
  await field.fill(String(change));
  await field.press("Enter");
  await slicer().locator("#settings-close").click();
  await slicer().locator("#own").getByText("Wall Line Count").waitFor();
  await picture(`profile-${name}`);
  await slicer().locator("#own").getByRole("button", { name: "Save" }).click();
  await slicer().locator("#own").waitFor({ state: "detached" });
}
async function slice() {
  await app.locator("#files").setInputFiles([box(16, 12, 2)]);
  await its("Slice").click({ timeout: 90000 });
  await its(/^(Print|Make|Cut)/).waitFor({ timeout: 120000 });
}
const put = async () => { await its(/^(Print|Make|Cut)/).click(); await slicer().locator("#prepare").waitFor({ state: "detached", timeout: 60000 }); };
// A file as the device has it.
const text = (id) => app.locator("body").evaluate(async (_, id) => {
  let out = "";
  for (;;) { const { data: piece } = await ask("readFile", { file: id, at: out.length }); if (!piece.length) return out; out += new TextDecoder("latin1").decode(piece); }
}, id);
/** Walls in a layer half way up: how often a line begins there that goes round. */
const walls = (gcode) => { const layer = gcode.split(";LAYER:4\n")[1].split(";LAYER:5\n")[0]; return (layer.match(/;TYPE:WALL-(INNER|OUTER)/g) || []).length; };

try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1" });
  running = await start();
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  await app.getByText("What does this device drive?").waitFor();
  check(!(await app.locator("#add").isVisible()), "there is nothing to add to a device that makes nothing");
  await picture("nothing");

  await button("Set up a printer").click();
  await app.locator("#su-find").waitFor({ timeout: 30000 });
  await picture("which");
  await app.locator("#su-find").fill("ender-3");
  await picture("search");
  await setup().getByRole("button", { name: "Creality Ender-3 / Ender-3 v2", exact: true }).click();
  // Cura has one name for two printers.
  await setup().getByText("Which one exactly?").waitFor();
  await picture("exactly");
  await setup().getByRole("button", { name: "Ender-3 V2", exact: true }).click();
  await app.locator("#su-name").fill("Ada");
  await picture("details");
  // What nobody has written down is not guessed, and it does not go on without.
  await button("Set it up").click();
  // Its own board drives its motors unless somebody says otherwise, and nobody else knows by which wire.
  await setup().getByText("Still missing: how is the mainboard connected?").waitFor();
  await app.locator('#su-mains [data-v="here"]').click();
  await button("Set it up").click();
  await setup().getByText("Still missing: microsteps.").waitFor();
  check((await shop()).stations.length === 0, "nothing is set up with something missing");
  await picture("missing");
  await app.locator("[data-typing]").click();
  await app.locator("#su-path").fill("far");
  await button("Set it up").click();
  await setup().getByText("that has to be a number from 1 to 3000").waitFor();
  await app.locator("#su-path").fill("");
  check((await answer(app, { mains: "here", microsteps: 16, path: 420 })).join() === "microsteps,path", "for an Ender-3 V2 that is one thing, and one that can be measured");
  // Something that makes no sense is said in words.
  await setup().getByText("All settings, or a printer.cfg").click();
  const macro = "[gcode_macro START_PRINT]\ndescription: never read\nvariable_x: 1 ; one\ngcode:\n    # home, and so on\n    {% if params.BED %}M140 S{params.BED}{% endif %}{x}\n\n      G28  # never read\n";
  const settings = app.locator("#su-config"), good = await settings.inputValue();
  await settings.fill(good.replace("kinematics: cartesian", "kinematics: hexapod"));
  await button("Set it up").click();
  await setup().getByText("not supported yet").waitFor();
  await picture("wrong");
  await settings.fill(`# My own\n[mcu]\nserial: /dev/x\n${good.replace("[extruder]", "[extruder]\nstep_pin: PB4\n")}\n[filament_switch_sensor runout]\npause_on_runout: False\nswitch_pin: !PC5\n${macro.replace("{% endif %}", "")}`);
  await button("Set it up").click();
  await setup().getByText("there is no endif").waitFor();
  await settings.fill((await settings.inputValue()).replace("BED}{", "BED}{% endif %}{"));
  const pasted = await settings.inputValue();
  check(pasted.includes("[gcode_macro START_PRINT]\nvariable_x: 1\ngcode:\n {% if params.BED %}M140 S{params.BED}{% endif %}{x}\n G28\n") && !pasted.includes("never read"), `macros are kept, and what is only said about them is not: ${pasted.slice(0, 300)}`);
  await button("Set it up").click();
  await setup().getByText("Check Ada").waitFor();
  step("a printer is found by its name, its settings are Klipper's, and what makes no sense is said in words");

  // The motors: one is right, one turns the other way, one goes too far.
  const move = async (k) => { await app.locator(`[data-nudge="${k}"]:enabled`).click({ timeout: 20000 }); };
  await app.locator('[data-step="motors"]').click();
  await move(0);
  await app.locator('[data-right="0"]').click({ timeout: 20000 });
  await move(1);
  await setup().locator('[data-turn="stepper_y"]').click({ timeout: 20000 });
  await move(2);
  await app.locator('[data-measure="2"]').click({ timeout: 20000 });
  await app.locator("#su-far").fill("20");
  await setup().getByRole("button", { name: "Use it" }).click();
  await app.locator("#su-far").waitFor({ state: "detached" });
  await setup().getByText("Nozzle").first().waitFor();
  await picture("check");
  // It does not look for its place, and gets nothing to make, until all is tried.
  check(await app.locator("[data-home]").isDisabled() && await button("It works").isDisabled(), "it has to be tried first");
  await button("Later").click();
  await card("Ada").getByText("Not tried yet").waitFor();
  check((await shop()).stations[0].unchecked === true, "the device knows");
  await picture("not-tried");
  await card("Ada").getByRole("button", { name: "Go on" }).click();
  // The filament's switch is one of those to try.
  await setup().getByText("There is filament", { exact: true }).waitFor();
  await fetch(`http://localhost:${port}/bed/0/filament`);
  await setup().getByText("There is none", { exact: true }).waitFor({ timeout: 20000 });
  await picture("switches");
  await fetch(`http://localhost:${port}/bed/0/filament`);
  await tryOut(app, port, 0);
  await button("It works").click();
  check(!(await shop()).stations[0].unchecked, "and that it was");
  await card("Ada").waitFor();
  const kept = await app.locator("body").evaluate(async () => await ask("settings", { machine: 0 }));
  check(/\[stepper_z\][^[]*rotation_distance: 16\n/.test(kept), `the distance it moved is taken in (${kept})`);
  check(/\[stepper_y\][^[]*dir_pin: !/.test(kept) && !/\[stepper_x\][^[]*dir_pin/.test(kept), "and the way it turned");
  check(/\[filament_switch_sensor filament\]\npause_on_runout: False\nswitch_pin: \^!\n/.test(kept), "there is a switch for the filament");
  check(!/step_pin|mcu|unchecked/.test(kept), "and nothing that is the board's");
  step("its motors and switches have to be tried, and what is wrong with them is put right");

  // A wheel that the filament turns, instead of a switch. It is on for the rest of this test.
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  await app.locator("#sheet").getByRole("button", { name: /^Settings/ }).click();
  await app.locator('#su-sees [data-v="wheel"]').click();
  check(await app.locator("#su-every").inputValue() === "7", "Klipper's length is there to begin with");
  await picture("wheel");
  await button("Save").click();
  await setup().getByText("It has not turned yet").waitFor({ timeout: 30000 });
  await fetch(`http://localhost:${port}/bed/0/push`);
  // Its motors have been tried.
  await tryOut(app, port, 0, { motors: 0, paper: false });
  await button("It works").click();
  const wheeled = await app.locator("body").evaluate(async () => await ask("settings", { machine: 0 }));
  check(/\[filament_motion_sensor filament\]\nswitch_pin: \^\ndetection_length: 7\n/.test(wheeled) && !/switch_sensor/.test(wheeled), `it has a wheel (${wheeled})`);
  step("a wheel that filament turns is asked for and tried as well");

  // One chip, one machine.
  check(!(await button("Add a machine").count()), "no second machine is offered");
  await app.getByText("just enough power for one machine").waitFor();
  const second = await app.locator("body").evaluate(async () => {
    return ask("setUp", { name: "Bo", cura: "custom", settings: await ask("settings", { machine: 0 }) }).then(() => "taken", (e) => e.message);
  });
  check(second === "one more", `the device itself refuses a second one (${second})`);
  await picture("one");
  step("a chip for one machine offers no second, and refuses one");

  await card("Ada").getByRole("button", { name: "It is empty" }).click();
  await profile("Ada", 5);
  check(JSON.parse((await shop()).stations[0].slicing.replace(/^Cura\n/, "")).changes.wall_line_count === 5, "the profile is on the device");
  step("it has a slicing profile of its own");

  // What is on a spool.
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Change", exact: true }).click();
  await app.locator("#scan").setInputFiles(photo("spool-known.jpg"));
  await sheet().getByText("Prusament PLA Prusa Galaxy Black").waitFor({ timeout: 30000 });
  // The table knows how much is on it, and what the roll weighs without.
  await sheet().getByRole("button", { name: "All 1 kg" }).waitFor();
  await picture("scanned");
  await app.locator("#scan").setInputFiles(photo("spool-new.jpg"));
  await sheet().getByText("A new one").waitFor({ timeout: 30000 });
  await picture("scanned-new");
  await sheet().getByRole("button", { name: "PETG" }).click();
  await sheet().getByRole("button", { name: "green", exact: true }).click();
  await sheet().getByRole("button", { name: "It is in there already" }).click();
  await card("Ada").getByText("green PETG").waitFor();
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Change", exact: true }).click();
  await app.locator("#scan").setInputFiles(photo("spool-new.jpg"));
  await sheet().getByRole("heading", { name: "green PETG" }).waitFor({ timeout: 30000 });
  await app.locator("#scan").setInputFiles(photo("spool-known.jpg"));
  await sheet().getByText("Prusament PLA Prusa Galaxy Black").waitFor({ timeout: 30000 });
  await sheet().getByRole("button", { name: "It is in there already" }).click();
  await card("Ada").getByText("PLA").waitFor();
  step("a spool's barcode says what is on it, and one that no list has is known from then on");

  await slice();
  await put();
  await card("Ada").getByText(/clip/).waitFor({ timeout: 60000 });
  const file = (await shop()).files[0], made = await text(file.id);
  check(/wall_line_count|WALL/.test(made) && walls(made) > 0, "it has walls");
  await card("Ada").getByRole("button", { name: "It came out well" }).click({ timeout: 180000 });
  step("a model is sliced for it, and made");

  // All of it is there after a restart.
  running.device.kill();
  await new Promise((r) => running.device.once("exit", r));
  running = await start(port);
  await page.goto(`http://localhost:${port}/?room=http://localhost:${port}`);
  await page.click("#unlock");
  await page.click("#device0");
  await card("Ada").getByText("PLA").waitFor({ timeout: 30000 });
  check((await shop()).stations[0].slicing.includes("wall_line_count"), "the profile is kept");
  step("after a restart the printer, its profile and what is loaded are still there");
  await browser.close();
  running.device.kill();
  await new Promise((r) => running.device.once("exit", r));

  // A device that can drive several: each its own profile, and one print for all.
  Object.assign(process.env, { SHOP_MOST: "3" });
  const { rmSync } = await import("node:fs");
  rmSync(join(dir, "device.txt")); rmSync(join(dir, "shop"), { recursive: true });
  running = await start();
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  for (const [i, [search, model, name]] of [["ender-3", "Creality Ender-3 / Ender-3 v2", "Ada"], ["ender-3", "Creality Ender-3 / Ender-3 v2", "Bea"], ["kingroon", /KP3S$/, "Cy"]].entries()) {
    await button(/^(Set up a printer|Add a machine)$/).click();
    await app.locator("#su-find").fill(search);
    await setup().getByRole("button", { name: model, ...(typeof model === "string" ? { exact: true } : {}) }).first().click();
    if (search === "ender-3") await setup().getByRole("button", { name: "Ender-3 V2", exact: true }).click();
    await app.locator("#su-name").fill(name);
    await answer(app, { mains: "here", microsteps: 16, path: 400 });
    await button("Set it up").click();
    await setup().getByText(`Check ${name}`).waitFor({ timeout: 20000 });
    await tryOut(app, running.manifest.control_port, i);
    await button("It works").click();
    await card(name).getByRole("button", { name: "It is empty" }).click();
  }
  check(!(await button("Add a machine").count()), "three is all it can drive");
  await profile("Bea", 6);
  for (const name of ["Ada", "Bea", "Cy"]) {
    await card(name).getByRole("button", { name: /More about/ }).click();
    await sheet().getByRole("button", { name: "Change", exact: true }).click();
    const white = sheet().getByRole("button", { name: "white", exact: true });
    if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
    await sheet().getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText("white PLA").waitFor();
  }
  await slice();
  await slicer().getByText("On Ada, Bea or Cy, whichever is free first").waitFor();
  await picture("for-all");
  await slicer().locator("#prepare").getByRole("button", { name: "More", exact: true }).click();
  await slicer().locator("#prepare").getByRole("button", { name: "More", exact: true }).click();
  await put();
  await app.locator("body").evaluate(() => new Promise((r) => { const wait = () => (shop.stations.every((s) => s.work.is === "making") ? r() : setTimeout(wait, 100)); wait(); }));
  const all = await shop(), work = all.stations.map((s) => s.work.file);
  check(new Set(work).size === 3 && all.files.length === 3, `each makes the file that was sliced for it (${work})`);
  const [ada, bea] = await Promise.all([text(work[0]), text(work[1])]);
  const inner = (g) => (g.match(/;TYPE:WALL-INNER\n(?:(?!;).*\n)*/g) || []).join("").split("\n").filter((l) => /^G1 .*E/.test(l)).length;
  check(inner(bea) > 1.5 * inner(ada), `Bea's has the walls of her profile (${inner(bea)} lines of inner wall, and Ada's ${inner(ada)})`);
  step("one model is sliced for every printer that can take it, each with its own profile, and each makes its own");
  await picture("three");

  // The open sheet follows the temperatures, twice a second. A finger that is on a
  // button meanwhile still presses it.
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  const rest = sheet().getByRole("switch", { name: "Rest" });
  await rest.evaluate((button) => button.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(500);
  const spot = await rest.boundingBox();
  for (const now of ["true", "false"]) {
    await page.mouse.move(spot.x + spot.width / 2, spot.y + spot.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(1500);
    await page.mouse.up();
    await app.locator(`#sheet [data-act="rest"][aria-checked="${now}"]`).waitFor({ timeout: 5000 });
  }
  await sheet().getByRole("button", { name: "Done" }).click();
  step("a button that is held while things change is still pressed");

  // More requests at once than the device has room for all get their answer.
  const missed = await app.locator("body").evaluate(async () => (await Promise.all(Array.from({ length: 60 }, () => ask("look").then(() => "", (e) => e.message)))).filter(Boolean));
  check(!missed.length, `60 requests at once: ${missed.length} got no answer (${missed[0]})`);
  step("many requests at once are all answered");

  // One that goes takes its place in the numbers with it, and nothing else.
  for (const name of ["Ada", "Bea", "Cy"]) await card(name).getByRole("button", { name: "It came out well" }).click({ timeout: 180000 });
  await card("Bea").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Take it away" }).click();
  await sheet().getByRole("button", { name: "Yes, take Bea away" }).click();
  await card("Bea").waitFor({ state: "detached", timeout: 20000 });
  check((await shop()).stations.map((s) => s.name).join() === "Ada,Cy", "the others stay");
  await button("Add a machine").waitFor();
  step("a printer is taken away, and there is room for another");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (running) console.log(running.said().split("\n").slice(-6).join("\n"));
  try { await picture("failed"); } catch {}
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
