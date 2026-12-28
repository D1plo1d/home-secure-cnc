// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Several things on one bed, in a real Chrome: one of them has come off, and somebody has the
// printer leave it out while the others go on.
//
//   node tools/shop-sim/parts.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, file, picture as shoot, start, step, visit } from "./harness.mjs";

/** Where they are, and what a slicer calls them. */
const THINGS = [["benchy.stl_id_0_copy_0", 40, 40], ["benchy.stl_id_0_copy_1", 110, 40], ["Größe.stl_id_1_copy_0", 75, 110]];
const LAYERS = 60;
function plate() {
  const out = ["; filament_type = PLA", "; layer_height = 0.2", "; nozzle_diameter = 0.4", "; filament_colour = #ffffff", "; estimated printing time (normal mode) = 60m 0s"];
  const corners = (x, y) => [[x, y], [x + 30, y], [x + 30, y + 30], [x, y + 30], [x, y]];
  for (const [name, x, y] of THINGS) out.push(`EXCLUDE_OBJECT_DEFINE NAME=${name} CENTER=${x + 15},${y + 15} POLYGON=[${corners(x, y).map((at) => `[${at}]`)}]`);
  out.push("M140 S60", "M104 S205", "G28", "G90", "M83", "M190 S60", "M109 S205");
  for (let layer = 1; layer <= LAYERS; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`);
    for (const [name, x, y] of THINGS) {
      out.push(`EXCLUDE_OBJECT_START NAME=${name}`);
      for (let within = 0; within < 6; within += 1) corners(x + within, y + within).forEach(([cx, cy], k) => {
        const [px, py] = [Math.min(cx, x + 30 - within), Math.min(cy, y + 30 - within)];
        out.push(`G1 X${px} Y${py}${k ? " E0.9 F2400" : " F9000"}`);
      });
      out.push(`EXCLUDE_OBJECT_END NAME=${name}`);
    }
  }
  out.push("G1 E-1 F2400", "G1 Z30 F600", "M104 S0", "M140 S0");
  return out.join("\n") + "\n";
}

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
const sheet = () => app.locator("#sheet"), card = () => app.locator("#stations .card", { hasText: "Ada" }).first();
try {
  running = await start(0, [], "", { SHOP_MACHINES: "ada" });
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const live = () => app.locator("body").evaluate(() => shop.stations[0].live);
  await card().getByRole("button", { name: "It is empty" }).click();
  await card().getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Change" }).click();
  await sheet().getByRole("button", { name: "white" }).click();
  await sheet().getByRole("button", { name: "It is in there already" }).click();
  await card().getByText("white PLA").waitFor();
  await app.locator("#files").setInputFiles([file("plate.gcode", plate())]);
  const go = sheet().getByRole("button", { name: /^Make/ }).last();
  await go.click({ timeout: 30000 });
  await card().getByText("Printing").waitFor({ timeout: 60000 });
  for (let n = 0; n < 200 && (await live()).object === undefined; n += 1) await page.waitForTimeout(100);
  await card().getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: /Leave something out/ }).click();
  await sheet().getByText("Being made right now").waitFor({ timeout: 20000 });
  const names = await sheet().locator("#parts .row p:first-child").allInnerTexts();
  check(JSON.stringify(names) === JSON.stringify(["Benchy 1", "Benchy 2", "Größe"]), `each has a name that a person would give it (${names})`);
  await picture("parts");
  step("it knows what is on the bed, and which it is at");

  // From the list, and by touching it on the bed. Both the same way back.
  const row = (name) => sheet().locator("#parts .row", { hasText: name });
  await row("Benchy 2").getByRole("button", { name: "Leave out" }).click();
  await row("Benchy 2").getByText("Left out").waitFor({ timeout: 10000 });
  await sheet().locator("polygon").nth(2).click();
  await row("Größe").getByText("Left out").waitFor({ timeout: 10000 });
  await picture("left-out");
  await row("Größe").getByRole("button", { name: "Make it again" }).click();
  await row("Größe").getByRole("button", { name: "Leave out" }).waitFor({ timeout: 10000 });
  check((await live()).leftOut.length === 1, "the other goes on");
  await page.keyboard.press("Escape");
  await card().getByRole("button", { name: "It came out well" }).waitFor({ timeout: 300000 });
  const bed = await (await fetch(`http://localhost:${port}/bed/0`)).json();
  check(bed.bad === 0, "every pulse was one a motor driver can follow");
  const lines = Array.from({ length: bed.lines.length / 5 }, (_, k) => bed.lines.slice(5 * k, 5 * k + 5));
  const high = ([, x, y]) => Math.max(0, ...lines.filter(([a, b]) => a > x - 1 && a < x + 31 && b > y - 1 && b < y + 31).map(([,,,, z]) => z));
  const [one, two, three] = THINGS.map(high);
  check(one > 11.5 && three > 11.5 && two < 11, `one of them is not as high as the others (${one}, ${two}, ${three})`);
  step("one that has come off is left out, and the others are made");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.log(error.stack);
  if (page) await picture("failed");
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
