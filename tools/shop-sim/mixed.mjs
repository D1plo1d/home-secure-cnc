// SPDX-License-Identifier: AGPL-3.0-or-later
//
// One machine with several tools in a real Chrome: a person has a diode laser, adds a print head
// to it, prints a plate, and burns a line round it on the very same place.
//
//   node tools/shop-sim/mixed.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, dir, file, picture as shoot, pictures, start, step, tryOut, visit } from "./harness.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, name);
const OFFSET = [32, -8];

/** A plate of 30 mm with its corner at 100, 100, as a slicer writes it. */
const plate = ["; filament_type = PLA", "; layer_height = 0.2", "; nozzle_diameter = 0.4", "G28", "G90", "M83", "M140 S60", "M109 S205", "G1 Z0.2 F600", "G0 X100 Y100 F9000",
  "G1 X130 E1.5 F1800", "G1 Y130 E1.5", "G1 X100 E1.5", "G1 Y100 E1.5", "G1 Z20 F600", "M104 S0", "M140 S0", ""].join("\n");
/** A line round where that is, for the laser. */
const round = ["; LightBurn 1.7.03", "G21 G90", "M4", "G0 X100 Y100", "G1 X130 S600 F3000", "G1 Y130", "G1 X100", "G1 Y100", "M5", "M2", ""].join("\n");

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "8" });
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const bed = async (press = "") => (await fetch(`http://localhost:${port}/bed/0${press}`)).json();
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet"), setup = app.locator("#setup");
  const press = (label) => card.getByRole("button", { name: label }).click();
  /** What was made since, as the lowest and highest X and Y. */
  const made = async (from) => {
    const lines = (await bed()).lines.slice(from), of = (k) => lines.filter((_, i) => i % 5 === k || i % 5 === k + 2);
    return [0, 1].flatMap((k) => [Math.min(...of(k)), Math.max(...of(k))]);
  };
  const near = (got, want, what) => check(got.every((v, k) => Math.abs(v - want[k]) < 0.5), `${what}: ${got}, not ${want}`);

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A laser cutter" }).click();
  const asked = await answer(app, {
    how: "corexy", lifts: "false", ends: "xy", size0: 400, size1: 300, microsteps: 16, steps: "200", "turn-x": 40, "turn-y": 40, "end-x": 0, "end-y": 0,
    speed: 300, accel: 3000, type: "diode", cycle: "0.001", most: 100, lid: "^!", cooling: "none",
  });
  check(!asked.includes("least") && !asked.includes("laser-x"), `a diode alone is not asked how little lights a tube, nor where it is: ${asked}`);
  await setup.locator("[data-save]").click();
  await setup.getByText("Press each switch by hand").waitFor();
  check(await setup.getByText("Cooling").count() === 0, "what it has not got is not tried");
  await bed("/lid"); await setup.getByText("Open", { exact: true }).waitFor(); await bed("/lid");
  await tryOut(app, port, 0, { motors: 2, paper: false });
  await setup.getByRole("button", { name: "It works" }).click();
  step("a diode laser is set up, with a lid and no chiller");

  // ---- a print head on it

  await press("More about");
  await sheet.locator(`[data-act="setup"][data-at="details"]`).click();
  const tool = (name) => setup.getByRole("button", { name, exact: true });
  check(await tool("A laser").getAttribute("aria-pressed") === "true", "it has a laser");
  await tool("A laser").click();
  await setup.getByText("It has to have something to make things with").waitFor();
  await tool("A print head").click();
  await picture("adds-print-head");
  const more = await answer(app, {
    size2: 200, feels: "switch", "end-z": "false", microsteps: 16, steps: "200", "turn-z": 8, "turn-e": 33.5, "speed-z": 10, "accel-z": 100,
    "laser-x": OFFSET[0], "laser-y": OFFSET[1], nozzle: 0.4, path: 60,
    "sensor-nozzle": "EPCOS 100K B57560G104F", "max-nozzle": 290, "control-nozzle": "pid", "pid-p-nozzle": 21.5, "pid-i-nozzle": 1.06, "pid-d-nozzle": 109,
    heated: "true", "sensor-bed": "EPCOS 100K B57560G104F", "max-bed": 110, "control-bed": "pid", "pid-p-bed": 54, "pid-i-bed": 0.77, "pid-d-bed": 948,
  });
  check(!["size0", "turn-x", "type", "lid"].some((id) => more.includes(id)), `what is known stays: ${more}`);
  await picture("print-head-said");
  await setup.locator("[data-save]").click();
  await setup.getByText("Press each switch by hand").waitFor();
  await picture("tries-all");
  await bed("/lid"); await setup.getByText("Open", { exact: true }).waitFor(); await bed("/lid");
  await tryOut(app, port, 0);
  await setup.getByRole("button", { name: "It works" }).click();
  step("a print head is added to it: only what is new is asked for and tried");

  // ---- both jobs

  await press("It is empty");
  await card.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "white" }).click();
  await sheet.getByRole("button", { name: "It is in there already" }).click();
  await card.getByText("white PLA").waitFor();
  const add = async (...files) => {
    await app.locator("#files").setInputFiles(files);
    await sheet.getByRole("button", { name: /^Make / }).click({ timeout: 30000 });
  };
  await add(file("plate.gcode", plate));
  // A print begins by itself, and an open lid is nothing to it.
  await card.getByText("Printing").waitFor({ timeout: 60000 });
  await bed("/lid");
  await add(file("round.nc", round));
  let lit = false;
  for (let n = 0; n < 1500 && !await card.getByText("plate is done").count(); n += 1) { lit ||= (await bed()).lit; await page.waitForTimeout(40); }
  await card.getByText("plate is done").waitFor();
  check(!lit, "there is no light while it prints");
  near(await made(0), [100, 130, 100, 130], "the plate");
  await picture("printed");
  step("it prints by itself, with the lid open and in the dark");

  await press("It came out well");
  await card.getByText("Set up for round").waitFor({ timeout: 20000 });
  await card.getByText("the lid is open").waitFor();
  await picture("lid-is-open");
  await bed("/lid");
  const before = (await bed()).lines.length;
  await page.waitForTimeout(500);
  await press("Start cutting");
  await press("I am next to it: start");
  // The nozzle is hot from the print.
  await card.getByText("Letting the nozzle cool").waitFor({ timeout: 20000 });
  await page.waitForTimeout(800);
  const { at } = await bed();
  check(at[0] < 20 || at[0] > 380, `it cools at the side: ${at}`);
  await picture("cools");
  await card.getByText("Cutting").waitFor({ timeout: 120000 });
  await card.getByText("round is done").waitFor({ timeout: 120000 });
  // The head is where its beam is on the edge of the plate: that is to the right of the nozzle, and in front.
  const [dx, dy] = OFFSET;
  near(await made(before), [100 - dx, 130 - dx, 100 - dy, 130 - dy], "the line round it");
  await picture("cut");
  step("the nozzle cools at the side first, and then the laser goes round the very edge of the plate");

  await card.getByRole("button", { name: /More about/ }).click();
  await sheet.getByText("3D printer, laser cutter").waitFor();
  await picture("machine");
  check(!failed, "nothing went wrong in the page");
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
