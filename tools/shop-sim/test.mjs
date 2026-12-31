// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The whole workshop in a real Chrome: set it up as a new device, load it, send
// it files, and watch it make them.
//
//   node tools/shop-sim/test.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// What is real: Chrome, WebTransport, passkeys, the Home Secure page, the device
// core and its encryption, the app, the queue, the planner and the pulses. What
// is not: the room, the Wi-Fi, and the machines, which the pulses alone move.

import { reopen, check, dir, file, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, name);

// Rings of a small vase, as a slicer would write them.
function vase(kind, radius, layers, colour = "#ffffff") {
  const out = [`; filament_type = ${kind}`, "; layer_height = 0.2", "; nozzle_diameter = 0.4", `; filament_colour = ${colour}`,
    `; estimated printing time (normal mode) = ${layers}m 0s`, "M140 S60", "M104 S205", "G28", "G90", "M83", "M190 S60", "M109 S205"];
  for (let layer = 1; layer <= layers; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`);
    for (const r of [radius, radius - 0.5]) {
      for (let i = 0; i <= 90; i += 1) {
        const a = (i / 90) * 2 * Math.PI, wave = r + 1.5 * Math.sin(6 * a + layer * 0.1);
        out.push(`G1 X${(80 + wave * Math.cos(a)).toFixed(3)} Y${(80 + wave * Math.sin(a)).toFixed(3)}${i ? ` E${((2 * Math.PI * r) / 90 * 0.033).toFixed(5)} F4800` : " F9000"}`);
      }
    }
  }
  out.push("G1 E-1 F2400", "G1 Z30 F600", "M104 S0", "M140 S0");
  return out.join("\n") + "\n";
}
const plate = "G21 G90\nT1 M6\nM3 S12000\nG0 Z5\nG0 X10 Y0\nG1 Z-1 F300\nG2 X10 Y0 I-10 J0 F1200\nG0 Z5\nG0 X20 Y-15\nG1 Z-1 F300\nG1 Y15 F1200\nG1 X-20\nG1 Y-15\nG1 X20\nG0 Z5\nM5\nM30\n";

let running, browser, page, failed = false;
try {
  running = await start();
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const press = (name, label) => card(name).getByRole("button", { name: label }).click();
  await card("Router").waitFor({ timeout: 30000 });
  step("a new workshop is set up over the encrypted session and shows its three machines");
  await picture("new");

  await press("Ada", "It is empty");
  await press("Bo", "It is empty");
  // Ada has white PLA in already; Bo is loaded with it from scratch.
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  const sheet = app.locator("#sheet");
  await sheet.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "white" }).click();
  await picture("choose-material");
  await sheet.getByRole("button", { name: "It is in there already" }).click();
  await card("Ada").getByText("white PLA").waitFor();

  await card("Bo").getByRole("button", { name: /More about/ }).click();
  await picture("machine");
  await sheet.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "blue" }).click();
  await sheet.getByRole("button", { name: "Load blue PLA" }).click();
  await sheet.getByText("Getting ready for blue PLA").waitFor();
  await picture("warming");
  await sheet.getByRole("button", { name: "It is in", exact: true }).click({ timeout: 60000 });
  await sheet.getByRole("button", { name: "It is clean" }).waitFor({ timeout: 60000 });
  await picture("clean");
  await sheet.getByRole("button", { name: "It is clean" }).click();
  await card("Bo").getByText("blue PLA").waitFor();
  step("a person is walked through loading a printer");

  // A lamp: a base and two shades, twice over.
  await app.locator("#files").setInputFiles([file("lamp base.gcode", vase("PLA", 14, 70)), file("lamp shade.gcode", vase("PLA", 10, 90))]);
  const go = sheet.getByRole("button", { name: /^Make \d/ });
  await go.waitFor({ timeout: 30000 });
  check(await sheet.locator("#pack-name").inputValue() === "lamp", "it finds a name for the assembly");
  await sheet.locator(".row", { hasText: "lamp shade" }).getByRole("button", { name: "More" }).click();
  await sheet.locator(".row", { hasText: "How many" }).getByRole("button", { name: "More" }).click();
  await sheet.getByRole("button", { name: /^Make 6 parts/ }).waitFor();
  await picture("assembly");
  await go.click();
  await card("Ada").getByText("Printing").waitFor({ timeout: 60000 });
  await card("Bo").getByText("Printing").waitFor({ timeout: 60000 });
  await picture("printing");

  step("an assembly is sent, and both printers start on it by themselves");

  // Ada is paused, and Bo runs out in the middle, both at once.
  await press("Ada", "Pause");
  await fetch(`http://localhost:${port}/bed/1/filament`);
  await card("Ada").getByText("Paused").waitFor({ timeout: 20000 });
  await card("Bo").getByText("The filament has run out").waitFor({ timeout: 30000 });
  await picture("waiting");
  await press("Bo", "Change the filament");
  await sheet.getByRole("button", { name: "Load blue PLA" }).click();
  await sheet.getByRole("button", { name: "It is empty" }).click({ timeout: 60000 });
  await sheet.getByRole("button", { name: "It is in", exact: true }).waitFor({ timeout: 60000 });
  await fetch(`http://localhost:${port}/bed/1/filament`);
  await sheet.getByRole("button", { name: "It is in", exact: true }).click();
  await sheet.getByRole("button", { name: "It is clean" }).click({ timeout: 60000 });
  await card("Bo").getByText(/^Printing|is done/).first().waitFor({ timeout: 60000 });
  step("filament that runs out is replaced, and the print goes on by itself");
  await press("Ada", "Carry on");
  await card("Ada").getByText("Paused").waitFor({ state: "detached" });
  step("a print is paused and goes on");

  // Take parts off as they are done, until both lamps are whole.
  for (let taken = 0; taken < 6;) {
    const done = app.locator("#stations").getByRole("button", { name: "It came out well" }).first();
    await done.waitFor({ timeout: 120000 });
    if (taken === 0) await picture("done");
    // On a slow computer the same one is there for a while yet, and is not another.
    const which = +(await done.getAttribute("data-i"));
    await done.click();
    await app.locator(`#stations [data-act="clear"][data-good="1"][data-i="${which}"]`).waitFor({ state: "detached", timeout: 30000 });
    taken += 1;
  }
  await app.getByText("All made").waitFor({ timeout: 10000 });
  for (const i of [0, 1]) {
    const bed = await (await fetch(`http://localhost:${port}/bed/${i}`)).json();
    check(bed.bad === 0, "every pulse was one a motor driver can follow");
  }
  step("six parts make two whole lamps, and not one pulse was bad");

  // A part in another material asks for it; a file nobody can make says why.
  await app.locator("#files").setInputFiles([file("clip.gcode", vase("PETG", 8, 2)), file("huge.gcode", "; filament_type = PLA\nG28\nM83\nG1 X900 E9 F3000\n")]);
  await go.waitFor({ timeout: 30000 });
  await sheet.getByRole("switch").click();
  await go.click();
  await card("Ada").getByText("Load PETG").waitFor({ timeout: 20000 });
  check(await app.getByText("Load PETG").count() === 1, "one clip needs only one printer changed");
  await app.getByText("Too big for any machine here").waitFor();
  await picture("needs-petg");
  step("a printer asks for the material the next part needs, and what cannot be made says why");
  const huge = app.locator(".package", { hasText: "huge" });
  await huge.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("button", { name: "Remove" }).click();
  await app.locator("#toast").getByRole("button", { name: "Undo" }).click();
  await huge.waitFor();
  step("something removed can be had back");

  // The mill.
  await press("Router", "It is empty");
  await app.locator("#files").setInputFiles([file("plate.nc", plate)]);
  await go.waitFor({ timeout: 30000 });
  await go.click();
  await press("Router", "Home");
  await card("Router").getByRole("button", { name: "Start cutting" }).waitFor({ timeout: 60000 });
  await card("Router").getByRole("button", { name: "Move or set the zero" }).click();
  await sheet.getByRole("button", { name: "by 10 mm" }).click();
  for (const way of ["X →", "↑ Y"]) { await sheet.getByRole("button", { name: way }).click(); await page.waitForTimeout(400); }
  await picture("mill");
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await page.waitForTimeout(500);
  await sheet.getByRole("button", { name: "Go", exact: true }).click();
  await sheet.getByText(/Z 5\.0/).waitFor({ timeout: 60000 }).catch(() => {});
  await page.waitForTimeout(1000);
  await sheet.getByRole("button", { name: "Done" }).click();
  await press("Router", "Start cutting");
  await card("Router").getByText("Put in tool 1").waitFor({ timeout: 60000 });
  await picture("tool");
  await press("Router", "Carry on");
  await card("Router").getByText("is done").waitFor({ timeout: 90000 });
  step("a mill is homed, zeroed and touched off, asks for its tool, and cuts");

  // A wire comes off while a printer is hot.
  await press("Ada", "Change the filament");
  await sheet.getByRole("button", { name: "Load PETG" }).click();
  await sheet.getByText(/Warming|Pushing|Take the old/).first().waitFor();
  await fetch(`http://localhost:${port}/bed/0/sensor`);
  await card("Ada").getByText("The nozzle sensor is not reading").waitFor({ timeout: 10000 });
  await app.locator("#layer").waitFor({ state: "hidden" });
  await picture("stopped");
  step("a sensor that comes loose turns everything off and says so");

  // Everything is as it was after a restart.
  const again = async (slot = "") => {
    running.device.kill();
    await new Promise((r) => running.device.once("exit", r));
    process.env.SHOP_CARD = slot;
    running = await start(port);
    await reopen(page, port);
    await page.click("#unlock");
    await page.click("#device0");
    await card("Router").waitFor({ timeout: 30000 });
  };
  const clip = app.locator(".package", { hasText: "clip" });
  await again();
  await app.getByText("All made").waitFor();
  await clip.waitFor();
  await card("Bo").getByText("blue PLA").waitFor();
  check(await app.locator("#card").innerText() === "", "nothing to say about the card");
  step("the queue, the files and what is loaded are still there after a restart");

  // Without the card the queue waits for it, and the printers still work.
  await again("none");
  await app.getByText("The SD card is not in").waitFor();
  await card("Bo").getByText("blue PLA").waitFor();
  check(await clip.count() === 0, "what is on the card is not offered");
  await picture("card-away");
  await press("Bo", "It is empty");
  await app.locator("#files").setInputFiles([file("ring.gcode", vase("PLA", 8, 60, "#2f6fc4"))]);
  await go.click({ timeout: 30000 });
  await card("Bo").getByText("Printing").waitFor({ timeout: 60000 });
  await app.getByRole("button", { name: "I no longer have it" }).click();
  await app.getByRole("button", { name: /^Yes, forget all/ }).waitFor();
  step("without the card, the queue is put aside and the printers still work");

  // With it, all is back, and a print from it goes until it is pulled out.
  await again();
  await clip.waitFor();
  await press("Bo", "It is empty");
  await app.locator("#files").setInputFiles([file("tower.gcode", vase("PLA", 14, 400, "#2f6fc4"))]);
  await go.click({ timeout: 60000 });
  await card("Bo").getByText("Printing").waitFor({ timeout: 60000 });
  await fetch(`http://localhost:${port}/bed/card`);
  await app.getByText("The SD card is gone").waitFor({ timeout: 60000 });
  await card("Bo").getByText("is not finished").waitFor({ timeout: 60000 });
  await picture("card-gone");
  await app.locator("#files").setInputFiles([file("late.gcode", vase("PLA", 8, 2))]);
  await sheet.getByText("The SD card is not in").waitFor();
  await sheet.getByRole("button", { name: "Cancel" }).click();
  await again();
  await clip.waitFor();
  await app.locator(".package", { hasText: "tower" }).waitFor();
  step("a card pulled out in the middle of a print stops it and says so, and nothing in the queue is lost");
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
