// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Several filaments in a real Chrome: a print in two colours on a printer with two heads, in
// other colours than the slicer's, and one in three that somebody changes by hand.
//
//   node tools/shop-sim/several.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { check, file, picture as shoot, start, step, visit } from "./harness.mjs";

process.env.SHOP_MACHINES = "ida,ada";
const picture = (name) => shoot(page, `several-${name}`);
const NAMES = { "#c8372d": "red", "#3565b5": "blue", "#f4f4f2": "white" };

/** A few layers, each with a line in every colour. */
function flag(colours, layers = 3) {
  const out = [`; filament_type = ${colours.map(() => "PLA").join(";")}`, `; filament_colour = ${colours.join(";")}`, "; layer_height = 0.2", "; nozzle_diameter = 0.4", "G28", "G90", "M83"];
  out.push(...colours.map((_, k) => `M104 T${k} S205`), "M109 T0 S205");
  for (let layer = 1; layer <= layers; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`);
    const order = colours.map((_, k) => k);
    for (const k of layer % 2 ? order : order.reverse()) out.push(`T${k}`, `M109 T${k} S205`, `G1 X20 Y${40 + 20 * k} F9000`, `G1 X100 E${3 + k} F2400`);
  }
  return [...out, "G1 Z30 F600", ...colours.map((_, k) => `M104 T${k} S0`), ""].join("\n");
}

let running, browser, page, failed = false;
try {
  running = await start();
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const sheet = app.locator("#sheet"), port = running.manifest.control_port;
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 90000 });
  const about = (name) => card(name).getByRole("button", { name: /More about/ }).click();
  const bed = async (i) => (await fetch(`http://localhost:${port}/bed/${i}`)).json();
  const add = async (name, text) => {
    await app.locator("#files").setInputFiles([file(`${name}.gcode`, text)]);
    await sheet.getByRole("button", { name: /^Make 1 part/ }).waitFor();
    await picture(`file-${name}`);
    await sheet.getByRole("button", { name: /^Make 1 part/ }).click();
  };
  /** Does whatever the guide asks for, until the machine goes on. */
  const follow = async (name, until) => {
    for (let k = 0; k < 300 && !await card(name).getByText(until).count(); k += 1) {
      const main = sheet.locator("button.main");
      if (await main.count() && await main.first().isEnabled().catch(() => false)) await main.first().click({ timeout: 3000 }).catch(() => {});
      await page.waitForTimeout(300);
    }
  };
  await card("Ida").waitFor({ timeout: 30000 });
  await tap(card("Ida"), "It is empty");

  // Each head is asked for what it needs, one after the other.
  await add("Flag", flag(["#c8372d", "#3565b5"]));
  await card("Ida").getByText("in Head 1").waitFor({ timeout: 20000 });
  await picture("lacks-the-first");
  await tap(card("Ida"), "Change the filament");
  await sheet.getByText("What goes into Head 1?").waitFor();
  await tap(sheet, "1 kg");
  await picture("into-the-first");
  await tap(sheet, "It is in there already");
  await card("Ida").getByText("in Head 2").waitFor({ timeout: 20000 });
  await tap(card("Ida"), "Change the filament");
  await tap(sheet, "1 kg");
  await tap(sheet, "Load blue PLA");
  await sheet.getByText("Getting ready for blue PLA").waitFor({ timeout: 90000 });
  await picture("the-second-is-hot");
  step("each print head is asked for the filament that the file needs");
  await follow("Ida", /Printing|Flag is done/);
  await picture("prints");
  await card("Ida").getByText("Flag is done").waitFor({ timeout: 120000 });
  // The second was filled as well, which takes more than the print does.
  const { fed, second } = await bed(0);
  check(Math.abs(fed - 9) < 0.1 && second > 100, `each head has pushed its own (${fed} and ${second} mm)`);
  await about("Ida");
  await sheet.getByText("Head 2").waitFor();
  await picture("about");
  await tap(sheet, "Done");
  await tap(card("Ida"), "It came out well");
  step("it prints in two colours");

  // In what is there, rather than what the slicer drew.
  await add("Sign", flag(["#ffd400", "#3565b5"]));
  await card("Ida").getByText("needs it").waitFor({ timeout: 20000 });
  const sign = app.locator(".package", { hasText: "Sign" });
  await sign.getByRole("button", { name: /More about/ }).click();
  await picture("sign");
  await tap(sheet, "Its colours");
  await picture("colours");
  await sheet.locator('[data-act="wish-each"][data-colour="#c8372d"]').click();
  await sheet.locator('[data-act="wish-each"][data-colour="#c8372d"][aria-pressed="true"]').waitFor();
  await picture("in-red");
  await tap(sheet, "Done");
  await card("Ida").getByText("Sign is done").waitFor({ timeout: 120000 });
  await tap(card("Ida"), "It came out well");
  step("a colour can be another one than in the file");

  // More than either printer has room for, unless somebody is there.
  await add("Three", flag(["#c8372d", "#3565b5", "#f4f4f2"], 1));
  const three = app.locator(".package", { hasText: "Three" });
  await three.getByText("more filaments than a printer here has room for").waitFor({ timeout: 20000 });
  await picture("too-many");
  await tap(three, "Change them by hand, 2 times");
  await tap(card("Ada"), "It is empty");
  await card("Ada").getByText("needs it").waitFor({ timeout: 20000 });
  await tap(card("Ada"), "Change the filament");
  await tap(sheet, "It is in there already");
  for (const colour of ["blue", "white"]) {
    await card("Ada").getByText(`Now ${colour} PLA`).waitFor({ timeout: 90000 });
    await picture(`now-${colour}`);
    await tap(card("Ada"), "Change it");
    await picture(`changing-to-${colour}`);
    await follow("Ada", /Printing|Three is done/);
  }
  await card("Ada").getByText("Three is done").waitFor({ timeout: 120000 });
  await picture("three");
  step("and with one head somebody changes them by hand");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.error(error);
  if (page) await picture("failed").catch(() => {});
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
