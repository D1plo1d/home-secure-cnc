// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A router without a single switch in a real Chrome: a person sets it up, pushes it to its
// corner, has it cut, and is asked to push it again when it does not know any more.
//
//   node tools/shop-sim/by-hand.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, dir, file, picture as shoot, pictures, start, step, tryMotors, visit } from "./harness.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, name);
/** A square of 40 mm, 2 mm deep. */
const pocket = ["G21 G90", "M3 S8000", "G0 Z2", "G0 X10 Y10", "G1 Z-2 F300", "G1 X50 F900", "G1 Y50", "G1 X10", "G1 Y10", "G0 Z5", "M5", "M30", ""].join("\n");

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "8" });
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const bed = async (press = "") => (await fetch(`http://localhost:${port}/bed/0${press}`)).json();
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet"), setup = app.locator("#setup");
  const press = (label) => card.getByRole("button", { name: label }).click();
  const live = () => app.locator("body").evaluate(() => shop.stations[0].live);

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A CNC router or mill" }).click();
  const asked = await answer(app, {
    how: "cartesian", ends: "none", top: "none", size0: 300, size1: 180, size2: 45, microsteps: 16, steps: "200", "turn-x": 4, "turn-y": 4, "turn-z": 4,
    speed: 30, accel: 200, "speed-z": 10, "accel-z": 50, spin: 10000,
  });
  check(asked.includes("ends") && asked.includes("top") && !asked.some((id) => /^(side|end)-/.test(id)), `it asks whether there are switches, and not where none are: ${asked}`);
  await picture("no-switches");
  await setup.locator("[data-save]").click();
  await setup.getByText("1. Move each motor").waitFor();
  check(await setup.getByText("Press each switch by hand").count() === 0, "there is no switch to try");
  await tryMotors(app, [0, 1, 2]);
  await setup.getByRole("button", { name: "It works" }).click();
  step("a router without a switch is set up, and only its motors are tried");

  await press("It is empty");
  await app.locator("#files").setInputFiles([file("pocket.nc", pocket)]);
  await sheet.getByRole("button", { name: /^Make / }).click({ timeout: 30000 });
  await card.getByText("Where is it?").waitFor({ timeout: 20000 });
  await card.getByText("By hand, push the tool to the front left corner, and turn Z all the way up.").waitFor();
  await picture("where-is-it");
  check((await live()).lost === true, "it says that it does not know");
  const from = (await bed("/corner")).at;
  check(from.every((v) => Math.abs(v) < 0.01), `it could be pushed: ${from}`);
  await press("It is there");
  await card.getByText("Clamp the stock").waitFor({ timeout: 20000 });
  check((await bed()).steps.every((n) => n === 0 || Math.abs(n) < 100000) && (await live()).homed, "it knows where it is");
  // Its motors hold it now.
  const held = (await bed("/corner")).at;
  await press("Move or set the zero");
  await sheet.getByRole("button", { name: "X →" }).click();
  await page.waitForTimeout(600);
  await sheet.getByRole("button", { name: "Z ↓" }).click();
  await page.waitForTimeout(600);
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await sheet.getByRole("button", { name: "Z", exact: true }).click();
  await picture("moves");
  await sheet.getByRole("button", { name: "Done" }).click();
  await press("Start cutting");
  await card.getByText("pocket is done").waitFor({ timeout: 120000 });
  const lines = (await bed()).lines, of = (k) => lines.filter((_, i) => i % 5 === k || i % 5 === k + 2), box = [0, 1].flatMap((k) => [Math.min(...of(k)), Math.max(...of(k))]);
  check(box.every((v, k) => Math.abs(v - [20, 60, 10, 50][k]) < 0.6), `it cut where it should, from its corner: ${box} (${held})`);
  await picture("cut");
  step("pushed to its corner once, it goes where it should by itself");

  // ---- it does not know any more

  await press("It came out well");
  await card.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("button", { name: "Let go" }).click();
  await sheet.getByRole("button", { name: "It is there" }).waitFor();
  await picture("let-go");
  await bed("/corner");
  await sheet.getByRole("button", { name: "It is there" }).click();
  await sheet.getByRole("button", { name: "Let go" }).waitFor();
  await sheet.getByRole("button", { name: "Stop everything now" }).click();
  await press("It is safe again");
  await app.locator("#files").setInputFiles([file("again.nc", pocket)]);
  await sheet.getByRole("button", { name: /^Make / }).click({ timeout: 30000 });
  await card.getByText("Where is it?").waitFor({ timeout: 20000 });
  check(!(await live()).homed, "and nothing begins before");
  step("let go or stopped, it asks for a push again before anything else");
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
