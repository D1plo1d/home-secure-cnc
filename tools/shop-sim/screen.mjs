// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The printer's own small touch screen: a print from the first question to the last, with a
// change of filament in it, by nothing but fingers on that screen. The app only brings the
// file, and says who may press what.
//
//   node tools/shop-sim/screen.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// Its pixels and what a finger does are the firmware's (crates/hs-screen). The display and its
// touch chip are not there: the page /screen of the simulator is.

import { check, dir, file, pictures, start, step, visit } from "./harness.mjs";
import { join } from "node:path";

/** A tube, 60 layers high. */
function tube(kind) {
  const out = [`; filament_type = ${kind}`, "; layer_height = 0.2", "; nozzle_diameter = 0.4", "M140 S60", "G28", "G90", "M83", "M190 S60", "M109 S205"];
  for (let layer = 1; layer <= 60; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`, "G1 X95 Y80 F9000", "G1 E1 F2100");
    for (let i = 1; i <= 60; i += 1) {
      const a = (i / 60) * 2 * Math.PI;
      out.push(`G1 X${(80 + 15 * Math.cos(a)).toFixed(3)} Y${(80 + 15 * Math.sin(a)).toFixed(3)} E0.14 F3000`);
    }
    out.push("G1 E-1 F2100");
  }
  return [...out, "G1 Z30 F600", "M104 S0", "M140 S0", ""].join("\n");
}

let running, browser, page, failed = false, shots = 0;
try {
  running = await start(0, [], "", { SHOP_MACHINES: "ada", SHOP_SPEED: process.env.SHOP_SPEED || "8" });
  const at = `http://localhost:${running.manifest.control_port}`;
  const get = async (path) => (await fetch(`${at}/screen/${path}`)).json();
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  /** Waits until the screen says this. */
  async function says(what, seconds = 30) {
    let now;
    for (const until = Date.now() + seconds * 1000; Date.now() < until; await wait(60)) {
      now = await get("words");
      const text = now.words.join(" ");
      if (what instanceof RegExp ? what.test(text) : text.includes(what)) return now;
    }
    throw new Error(`failed: the screen does not say ${what}, but ${JSON.stringify(now.words)}`);
  }
  /** Presses a button with a finger, once it is there and has been for a moment. */
  async function press(label, seconds = 30) {
    let now;
    for (const until = Date.now() + seconds * 1000; Date.now() < until; await wait(60)) {
      now = await get("words");
      if (now.buttons.some((b) => b.label === label)) {
        await wait(450);
        const button = (await get("words")).buttons.find((b) => b.label === label);
        if (!button) continue;
        await get(`finger/${button.x}/${button.y}`);
        await get("finger");
        return wait(200);
      }
    }
    throw new Error(`failed: there is no button ${label}, but ${JSON.stringify(now.buttons.map((b) => b.label))}`);
  }
  let screen;
  const picture = async (name) => {
    if (!pictures) return;
    await wait(400);
    await screen.locator("canvas").screenshot({ path: join(pictures, `screen-${String(++shots).padStart(2, "0")}-${name}.png`) });
  };

  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  screen = await page.context().newPage();
  await screen.setViewportSize({ width: 700, height: 620 });
  await screen.goto(`${at}/screen`);
  const sheet = app.locator("#sheet"), filament = () => fetch(`${at}/bed/0/filament`);
  const make = async (name, kind = "PETG") => {
    await app.locator("#files").setInputFiles([file(name, tube(kind))]);
    await sheet.getByRole("button", { name: /^Make/ }).click({ timeout: 30000 });
  };

  await says("Is the bed empty?");
  await picture("empty");
  await press("It is empty");
  await says("There is filament in it");
  await press("Say what it is");
  await picture("what");
  await press("PLA");
  await picture("colours");
  await press("white");
  await says("white PLA");
  await says("Ready");
  await picture("ready");
  step("it asks what it has to know, and is told by a few taps");

  // PETG is wanted, and PLA is in it.
  await make("lamp shade.gcode");
  await says("Load PETG");
  await picture("load");
  await press("Change the filament");
  await picture("goes-in");
  check((await get("words")).buttons.find((b) => !["Back", "Stop"].includes(b.label)).label === "PETG, for lamp shade", "what is wanted comes first");
  await press("PETG, for lamp shade");
  await says("Warming the nozzle");
  await picture("warming");
  const { words } = await says("Take the old spool away", 90);
  check(/Write [CDFHJKMNPRTWXY3479]{4} on it/.test(words.join(" ")), `the old roll has a name (${words})`);
  await picture("take-away");
  await press("It is out");
  await says("Push the PETG in", 90);
  await picture("push-in");
  await press("It is in");
  await says("Is it coming out clean?", 90);
  await picture("clean");
  await press("Push more");
  await says("Loading the PETG");
  await says("Is it coming out clean?", 90);
  await press("It is clean");
  step("it walks a person through changing the filament");

  await says(/\d+%/, 60);
  await says("Printing layer", 120);
  await picture("printing");
  const before = (await get("words")).sent;
  await wait(3000);
  const rows = ((await get("words")).sent - before) / 3;
  check(rows < 240 * 5, `it sends only what changes (${Math.round(rows)} rows a second)`);
  await press("Pause");
  await says("Paused", 60);
  await picture("paused");
  await press("Give up");
  await says("Give up lamp shade?");
  await picture("give-up");
  await press("No");
  await says("Paused");
  // Twice in a row does not press what comes to be there meanwhile.
  await press("Carry on");
  await says("Printing layer", 60);
  await filament();
  await says("The filament has run out", 90);
  await picture("ran-out");
  await press("New filament");
  await press("A roll that was on before");
  await picture("rolls");
  const old = (await get("words")).buttons.find((b) => b.label.includes("white PLA"));
  check(old, "the roll that came off is known");
  await press("Back"); await press("Back");
  await says("The filament has run out");
  await press("New filament");
  await press("More PETG");
  await says("Is anything left on the spool?", 90);
  await press("It is empty");
  await says("Its switch does not feel it yet", 90);
  await filament();
  await press("It is in");
  await press("It is clean", 90);
  await says("lamp shade is done", 240);
  await picture("done");
  await press("It is good");
  await says("Ready");
  step("a print is paused, goes on, gets another roll and is taken off");

  // Nobody but who has the app.
  await app.locator("#stations .card").first().getByRole("button", { name: /More about/ }).click();
  const lock = sheet.getByRole("switch", { name: "Buttons on its screen" });
  await lock.click();
  await sheet.locator('[aria-checked="false"][aria-label="Buttons on its screen"]').waitFor();
  await page.screenshot({ path: join(pictures || dir, "screen-lock.png") });
  await sheet.getByRole("button", { name: "Done", exact: true }).click();
  await says("Its buttons are locked");
  await make("vase.gcode");
  await says("Printing layer", 120);
  await picture("locked");
  let there = (await get("words")).buttons.map((b) => b.label);
  check(there.join() === "Stop", `only Stop can be pressed then (${there})`);
  await press("Stop");
  await says("Everything is off");
  await picture("stopped");
  check((await get("words")).buttons.every((b) => b.label === "Lost your phone?"), "and to go on takes the app");
  await app.locator("#stations").getByRole("button", { name: "It is safe again" }).click();
  await app.locator("#stations .card").first().getByRole("button", { name: /More about/ }).click();
  await lock.click();
  await sheet.getByRole("button", { name: "Done", exact: true }).click();
  // It could go on from there.
  await says("Go on with vase");
  await picture("go-on");
  await press("Give it up");
  await picture("give-up");
  await press("It is empty");
  await says("Ready");
  step("the app locks its buttons, and Stop works all the same");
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
