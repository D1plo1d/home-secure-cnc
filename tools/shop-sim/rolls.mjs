// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Rolls of filament in a real Chrome: how much is on each, the letters by which one is
// known again, what happens when there is too little, and when it runs out.
//
//   node tools/shop-sim/rolls.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { check, dir, file, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, `rolls-${name}`);

/** A tube, 60 layers high, that takes about 1.5 g. */
function tube() {
  const out = ["; filament_type = PLA", "; layer_height = 0.2", "; nozzle_diameter = 0.4", "M140 S60", "G28", "G90", "M83", "M190 S60", "M109 S205"];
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

let running, browser, page, failed = false;
try {
  running = await start();
  const port = running.manifest.control_port;
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const sheet = app.locator("#sheet");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 90000 });
  const about = (name) => card(name).getByRole("button", { name: /More about/ }).click();
  const filament = (i) => fetch(`http://localhost:${port}/bed/${i}/filament`);
  const bed = async (i) => (await fetch(`http://localhost:${port}/bed/${i}`)).json();
  await card("Router").waitFor({ timeout: 30000 });
  for (const name of ["Ada", "Bo"]) await tap(card(name), "It is empty");

  // A new roll, of which a person says how much is on it.
  await tap(card("Ada"), "Say what it is");
  await tap(sheet, "white");
  await tap(sheet, "1 kg");
  await picture("new");
  await tap(sheet, "It is in there already");
  await card("Ada").getByText("white PLA").waitFor();
  await about("Ada");
  await sheet.getByText("about 1 kg left").first().waitFor();

  // Whoever has a label printer says how large its labels are.
  await tap(sheet, "Rolls of filament", { exact: false });
  await tap(sheet, "Labels", { exact: false });
  check(await sheet.locator("img").count() === 0, "there are no labels at first");
  await tap(sheet, "50 × 30");
  await sheet.locator("img").waitFor();
  await picture("label-size");
  await tap(sheet, "Done");
  await about("Ada");
  await tap(sheet, "Change");
  await tap(sheet, "Only take out the white PLA");
  const tag = sheet.locator(".tag.large");
  await tag.waitFor({ timeout: 90000 });
  const letters = (await tag.innerText()).trim();
  check(/^[CDFHJKMNPRTWXY3479]{4}$/.test(letters), `it has a short name (${letters})`);
  await picture("label");
  await page.evaluate(() => { window.printed = 0; window.print = () => { window.printed += 1; }; });
  await tap(sheet, "Print a label");
  await page.waitForFunction(() => window.printed === 1, null, { timeout: 10000 });
  const [saved] = await Promise.all([page.waitForEvent("download"), tap(sheet, "Label as a picture")]);
  check(saved.suggestedFilename() === `Roll ${letters}.png`, `a label can be had as a picture (${saved.suggestedFilename()})`);
  const label = join(dir, "label.png");
  await saved.saveAs(label);
  await filament(0);
  await tap(sheet, "Done");
  await card("Ada").getByText("nothing loaded").waitFor();
  step("a roll that comes off is given a name to write on it");

  // On the other printer, by that name.
  // Its label says it as well.
  await tap(card("Bo"), "Say what it is");
  await sheet.locator("#scan").setInputFiles(label);
  await sheet.getByRole("button", { name: `Load ${letters}` }).waitFor({ timeout: 20000 });
  await tap(sheet, "It is another");
  await sheet.locator("#roll-id").fill(letters.toLowerCase());
  await sheet.getByRole("button", { name: `Load ${letters}` }).waitFor();
  await picture("known");
  await tap(sheet, `Load ${letters}`);
  await tap(sheet, "It is in");
  await tap(sheet, "It is clean");
  await card("Bo").getByText("white PLA").waitFor();
  await about("Bo");
  await sheet.getByText(letters).first().waitFor();
  step("typed in on another printer, it is known again");

  // The bed stays warm for a print that waits.
  await sheet.getByText("As warm as for the print, so that it does not come loose, for up to 24 hours.").waitFor();
  const kept = (name) => sheet.getByRole("group", { name: "Bed while a print waits" }).getByRole("button", { name });
  if (await kept("Stays warm").getAttribute("aria-pressed") !== "true") throw new Error("it is not warm at first");
  await picture("warm");
  const rests = sheet.getByRole("spinbutton", { name: "Bed while a print waits, °C" });
  const set = sheet.locator('[data-act="rests"]');
  await rests.fill("400"); await set.click();
  await app.getByText("That is hotter than allowed").waitFor();
  await rests.fill("45"); await set.click();
  await sheet.getByText("Rests at 45 °C after 10 minutes").waitFor();
  await picture("rests");
  await kept("Goes off").click();
  await sheet.getByText("Goes off after 10 minutes").waitFor();
  await kept("Stays warm").click();
  await sheet.getByText("As warm as for the print").waitFor();
  await rests.fill("45"); await set.click();
  await sheet.getByText("Rests at 45 °C after 10 minutes").waitFor();
  step("a person says how warm the bed stays while a print waits");

  // Somebody has weighed it.
  await tap(sheet, "Rolls of filament", { exact: false });
  await sheet.locator(".roll", { hasText: letters }).click();
  await sheet.locator("#roll-grams").fill("10");
  await picture("weigh");
  await tap(sheet, "Save");
  await sheet.getByText("about 10 g left").waitFor();
  await tap(sheet, "Done", { exact: true });
  await about("Ada");
  await sheet.getByRole("switch", { name: "Rest" }).click();
  await tap(sheet, "Done");

  // Too little for what comes next.
  await app.locator("#files").setInputFiles([file("tube.gcode", tube())]);
  await sheet.getByRole("button", { name: /^Make/ }).click({ timeout: 30000 });
  await card("Bo").getByText("Not enough on the roll").waitFor({ timeout: 30000 });
  await card("Bo").getByText(new RegExp(`${letters}\\) has about 10 g left`)).waitFor();
  await picture("short");
  step("a printer says so before it begins with too little");
  await tap(card("Bo"), "Start with this one");
  await card("Bo").getByText("Printing", { exact: false }).waitFor({ timeout: 90000 });
  await card("Bo").getByText(/layer ([4-9]|\d\d)/).waitFor({ timeout: 120000 });

  // It runs out.
  await filament(1);
  await card("Bo").getByText("The filament has run out").waitFor({ timeout: 60000 });
  await card("Bo").getByText("the bed rests at 45 °C").waitFor();
  const { at, min, max } = await bed(1);
  check(Math.hypot(at[0] - 80, at[1] - 80) > 60, `the nozzle waits next to the print (${at.map(Math.round)})`);
  check(at[0] < min[0] + 3 || at[0] > max[0] - 3, "in a corner");
  await picture("out");
  await tap(card("Bo"), "Change the filament");
  await tap(sheet, "red");
  await tap(sheet, "250 g");
  await tap(sheet, "Load red PLA");
  await sheet.getByRole("button", { name: "It is empty" }).waitFor({ timeout: 90000 });
  await picture("empty");
  await tap(sheet, "There is some left");
  check((await tag.innerText()).trim() === letters, "and if there is, it has its name");
  await tap(sheet, "It is out");
  await sheet.getByRole("button", { name: "It is in", exact: true }).waitFor({ timeout: 90000 });
  await filament(1);
  await tap(sheet, "It is in");
  await sheet.getByText("pull off what hangs from the nozzle").waitFor({ timeout: 90000 });
  await picture("clean");
  await tap(sheet, "It is clean");
  await card("Bo").getByText("tube.gcode is done").or(card("Bo").getByText("tube is done")).waitFor({ timeout: 180000 });
  check((await bed(1)).bad === 0, "every pulse was one that a motor driver can follow");
  await about("Bo");
  await sheet.getByText("about 250 g left").waitFor();
  await tap(sheet, "Done");
  step("another roll goes on in the middle of the print, and it goes on by itself");

  // Pulled out without a word.
  await filament(1);
  await card("Bo").getByText("The filament was taken out").waitFor({ timeout: 20000 });
  await picture("pulled");
  await tap(card("Bo"), "It is on it");
  await about("Bo");
  await tap(sheet, "Rolls of filament", { exact: false });
  await sheet.locator(".roll", { hasText: "red PLA" }).waitFor();
  await picture("all");
  // One that nobody has any more.
  const known = await sheet.locator(".roll").count();
  await sheet.locator(".roll", { hasText: letters }).click();
  await sheet.locator('[data-act="roll-forget"]').click();
  await sheet.locator('[data-act="roll-forget"]').click();
  // Its own page has none of them on it, until the list is there again.
  await sheet.locator(".roll", { hasText: "red PLA" }).waitFor();
  await sheet.locator(".roll", { hasText: letters }).waitFor({ state: "detached" });
  check(await sheet.locator(".roll").count() === known - 1, "only that one is forgotten");
  step("a roll that somebody pulls out keeps what is on it");
  await tap(sheet, "Done");

  // Every print waits for a person, if they want that.
  await tap(card("Bo"), "It came out well");
  await filament(1);
  await tap(card("Bo"), "Say what it is");
  await sheet.locator(".roll", { hasText: "red PLA" }).click();
  await tap(sheet, "It is in there already");
  await about("Bo");
  await tap(sheet, "When I press Print");
  await sheet.getByText("Every print waits for you").waitFor();
  await picture("by-hand");
  await tap(sheet, "Done");
  await app.locator("#files").setInputFiles([file("cup.gcode", tube())]);
  await sheet.getByRole("button", { name: /^Make/ }).click({ timeout: 30000 });
  await card("Bo").getByText("Next: cup").waitFor({ timeout: 30000 });
  await page.waitForTimeout(3000);
  await picture("next");
  await tap(card("Bo"), "Print");
  await card("Bo").getByText("Printing", { exact: false }).waitFor({ timeout: 90000 });
  step("a printer can wait for somebody to press Print");

  // A spool with a tag, in front of a printer that can read it.
  const begins = async (more) => {
    await browser.close();
    running.device.kill();
    running = await start(0, [], "tags", { SHOP_MACHINES: "ada", ...more });
    ({ browser, page, app } = await visit(running, () => { failed = true; }));
    return { sheet: app.locator("#sheet"), ada: app.locator("#stations .card").first(), put: () => fetch(`http://localhost:${running.manifest.control_port}/bed/0/tag`) };
  };
  const { sheet: box, ada, put } = await begins({});
  await tap(ada, "It is empty");
  await put();
  await page.waitForTimeout(3000);
  await tap(ada, "Say what it is");
  await box.getByText("Prusament PETG Jet Black").waitFor();
  await box.getByText("about 750 g left").waitFor();
  await picture("tag");
  // Somebody has a look at another colour, and takes what the tag says after all.
  await tap(box, "red");
  await tap(box, "It is this one");
  await tap(box, "It is in there already");
  await ada.getByText("PETG").first().waitFor();
  await ada.getByRole("button", { name: /More about/ }).click();
  await box.getByText("about 750 g left").first().waitFor();
  await tap(box, "Rolls of filament", { exact: false });
  await box.locator(".roll", { hasText: "Prusament PETG Jet Black" }).waitFor();
  step("what is on a spool is read from its tag");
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
