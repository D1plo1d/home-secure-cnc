// SPDX-License-Identifier: AGPL-3.0-or-later
//
// One queue over several groups (docs/fleet.md): three simulated devices, each in a group of
// its own, as a group is taken for full here with one. What is added on one is made by all, from
// the top of one list down, and all printers can be seen and seen to from any of them.
//
//   node tools/shop-sim/fleet.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { cpSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const site = mkdtempSync(join(tmpdir(), "fleet-"));
cpSync(process.argv[2], site, { recursive: true });
const page_ = readFileSync(join(site, "groups.js"), "utf8"), small = page_.replace("FULL = 12,", "FULL = 1,");
if (small === page_) throw new Error("groups.js has no FULL any more");
writeFileSync(join(site, "groups.js"), small);
process.argv[2] = site;
const { check, file, fillIn, picture: shoot, start, step, visit } = await import("./harness.mjs");

let browser, page, app, failed = false;
const running = [];
const picture = (name) => shoot(page, name);
const shop = () => app.locator("body").evaluate(() => shop);
const part = async (name) => (await shop()).packages.find((p) => p.name === name)?.parts[0];
async function until(what, test, seconds = 60) {
  for (let i = 0; i < seconds * 4; i += 1) { if (await test().catch(() => false)) return; await page.waitForTimeout(250); }
  throw new Error(`never: ${what}; ${JSON.stringify(await shop().then((s) => [s.group, s.packages, s.stations.map((t) => [t.name, t.work, t.live.state])], String))}`);
}
/** Something square, some minutes long. */
function print(name, layers) {
  let text = "; filament_type = PLA\n; layer_height = 0.2\n; nozzle_diameter = 0.4\nG28\nM83\nM140 S50\nM109 S200\n";
  for (let i = 0; i < layers; i += 1) text += `G1 Z${(0.2 * (i + 1)).toFixed(2)} F600\nG1 X60 Y60 F9000\n;TYPE:WALL-OUTER\nG1 X100 E2 F2400\nG1 Y100 E2\nG1 X60 E2\nG1 Y60 E2\n`;
  return file(`${name}.gcode`, `${text}G1 Z60\n`);
}
/** Opens one of the devices. */
async function open(name) {
  await page.goto(`${origin}/?room=${encodeURIComponent(origin)}`);
  await page.click("#unlock");
  await page.locator(".devices li .open", { hasText: name }).click();
  await app.locator("#stations .card").first().waitFor({ timeout: 40000 });
}
/** The printer of the open device has an empty bed and white filament. */
async function ready() {
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet");
  await card.getByRole("button", { name: "It is empty" }).click();
  await card.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("button", { name: "Change", exact: true }).click();
  const white = sheet.getByRole("button", { name: "white", exact: true });
  if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
  await sheet.getByRole("button", { name: "1 kg", exact: true }).click();
  await sheet.getByRole("button", { name: "It is in there already" }).click();
  await card.getByText("white PLA").waitFor({ timeout: 20000 });
}

let origin;
try {
  for (const [i, machine] of ["ada", "bo", "ada"].entries()) {
    running.push(await start(0, [], `d${i}`, { SHOP_MACHINES: machine, SHOP_MOST: "1", SHOP_SPEED: "15", SHOP_SLICER: i ? "none" : "" }));
  }
  origin = `http://localhost:${running[0].manifest.control_port}`;
  ({ browser, page, app } = await visit(running[0], () => { failed = true; }));
  await ready();
  const link = ({ manifest }) => `${origin}/?room=${encodeURIComponent(`http://127.0.0.1:${manifest.control_port}`)}&at=127.0.0.1:${manifest.udp_port}#${manifest.pairing}`;
  for (const [i, name] of [[1, "bench"], [2, "shed"]]) {
    await page.goto(link(running[i]));
    await page.click("#unlock");
    await fillIn(page, name);
    await app.locator("#stations .card").first().waitFor({ timeout: 40000 });
    await ready();
  }
  await open("workshop");
  await app.getByRole("button", { name: "Share the queue with another printer" }).click();
  for (const name of ["bench", "shed"]) {
    await page.getByRole("switch", { name: `Work together with ${name}` }).click();
    await page.getByText(`${name} and workshop work together now.`).waitFor({ timeout: 40000 });
  }
  await page.click("#done");
  await app.locator("#stations .card").first().waitFor({ timeout: 40000 });
  check(!(await shop()).group, "the others are in groups of their own");
  step("three printers work together, each in a group of its own");

  await app.locator("#files").setInputFiles(print("tile", 220));
  const more = app.locator("#sheet, body").getByRole("button", { name: /^Make \d+ part/ });
  await more.click({ timeout: 30000 });
  await app.locator(".package", { hasText: "tile" }).getByRole("button", { name: /More about/ }).click();
  for (let i = 0; i < 5; i += 1) await app.locator("#sheet").getByRole("button", { name: "More", exact: true }).first().click();
  await app.locator("#sheet").getByRole("button", { name: "Done", exact: true }).click();
  await until("others have some of it", async () => (await part("tile")).away >= 2, 150);
  await picture("given");
  check((await shop()).packages[0].copies === 6, "six of them");
  await app.locator(".package", { hasText: "tile" }).getByText(/of 6, making 3/).waitFor({ timeout: 30000 });
  step("groups that have nothing to do get some of what was added");

  const farm = app.locator("#farm .farm"), sheet = app.locator("#sheet");
  await farm.getByText(/3 at work/).waitFor({ timeout: 40000 });
  check(/^\s*All printers\s*3/.test(await farm.innerText()), "three printers");
  check(await app.locator("#stations .card").count() === 1, "only the one that is open is on the first screen");
  await picture("all-printers-card");
  await farm.click();
  await sheet.getByRole("button", { name: /3 at work/ }).waitFor({ timeout: 20000 });
  await until("all are listed", async () => await sheet.locator(".roll").count() === 3);
  await picture("all-printers");
  const names = await sheet.locator(".roll").evaluateAll((all) => all.map((one) => one.querySelector(".grow span").textContent));
  check(String(names) === "Ada,Ada,Bo", `by name: ${names}`);
  await sheet.locator("#farm-text").pressSequentially("bo");
  await until("one is found", async () => await sheet.locator(".roll").count() === 1 && /Bo/.test(await sheet.locator(".roll").innerText()));
  await picture("found");
  step("all printers are counted, listed and found by their names");

  await sheet.locator(".roll").click();
  await sheet.getByRole("button", { name: "Pause" }).click({ timeout: 40000 });
  await sheet.getByText("Paused").waitFor({ timeout: 40000 });
  await picture("far-printer");
  await sheet.getByRole("button", { name: "Carry on" }).click();
  await sheet.getByRole("button", { name: "Pause" }).waitFor({ timeout: 40000 });
  await sheet.getByRole("button", { name: /More about/ }).click();
  await sheet.getByText("Starting the next print").waitFor({ timeout: 10000 });
  await sheet.getByRole("button", { name: "Back" }).click();
  await sheet.getByRole("button", { name: "Pause" }).waitFor({ timeout: 10000 });
  await sheet.getByRole("button", { name: "All printers" }).click();
  await until("the list again, as it was", async () => await sheet.locator(".roll").count() === 1 && await sheet.locator("#farm-text").inputValue() === "bo", 20);
  await sheet.getByRole("button", { name: "Done", exact: true }).click();
  await sheet.waitFor({ state: "hidden" });
  step("a printer of another group can be seen to from here");

  await open("bench");
  await until("Bo prints it", async () => (await shop()).stations[0].work.is === "making", 120);
  const bo = await shop();
  check(bo.stations[0].name === "Bo" && bo.stations[0].work.name === "tile", "Bo has the file");
  check(bo.packages[0].guest, "it knows whose it is");
  // What is in its own queue is only some of it.
  await app.locator(".package", { hasText: "tile" }).getByText(/of 6, making 3 · PLA/).waitFor({ timeout: 40000 });
  check(await app.locator(".package").count() === 1, "it is there once");
  await picture("guest");
  step("a printer of another group prints it, with the file from there");

  const order = async (page_ = app) => page_.locator("#queue .package h3").allInnerTexts();
  for (const name of ["later", "urgent"]) {
    await app.locator("#files").setInputFiles(print(name, 40 + name.length));
    await app.getByRole("button", { name: /^Make \d+ part/ }).click({ timeout: 30000 });
    await app.locator(".package", { hasText: name }).waitFor({ timeout: 20000 });
  }
  check(String(await order()) === "tile,later,urgent", `the last one is last: ${await order()}`);
  await open("shed");
  await until("the same list on another one", async () => String(await order()) === "tile,later,urgent", 40);
  await picture("one-list");
  await app.getByRole("button", { name: "Make urgent next" }).click();
  await until("it is at the top", async () => String(await order()) === "urgent,tile,later", 20);
  await app.getByText("urgent is next").waitFor();
  await picture("moved-to-the-top");
  await app.getByRole("button", { name: "Undo" }).click();
  await until("it is back where it was", async () => String(await order()) === "tile,later,urgent", 20);
  await app.getByRole("button", { name: "Make urgent next" }).click();
  await until("it is at the top again", async () => String(await order()) === "urgent,tile,later", 20);
  await app.locator(".package", { hasText: "later" }).getByRole("button", { name: /More about/ }).click();
  await app.locator("#sheet").getByRole("button", { name: "Hold it back" }).click();
  await app.locator("#sheet").getByRole("button", { name: "Let it go ahead" }).waitFor({ timeout: 20000 });
  await picture("job");
  await app.locator("#sheet").getByRole("button", { name: "Done", exact: true }).click();
  await app.locator(".package", { hasText: "later" }).getByText(/held back/).waitFor({ timeout: 10000 });
  await open("bench");
  await until("everybody has heard", async () => String(await order()) === "urgent,tile,later", 40);
  step("there is one list, and what is moved to the top on any printer is at the top on all");

  const done = app.getByRole("button", { name: "It came out well" });
  await done.waitFor({ timeout: 400000 });
  await done.click();
  await until("Bo goes on with what is first now", async () => (await shop()).stations[0].work.name === "urgent", 60);
  await picture("next");
  step("the next printer that is free begins with that");
  await open("workshop");
  // Whoever is switched off is missed, and not only left out.
  running[2].device.kill();
  await app.locator("#farm .farm").getByText(/1 not answering/).waitFor({ timeout: 90000 });
  check(/^\s*All printers\s*3/.test(await app.locator("#farm .farm").innerText()), "three printers still");
  await picture("one-missing");
  await app.locator("#farm .farm").click();
  await app.locator("#sheet").getByText("1 printer does not answer.").waitFor({ timeout: 20000 });
  await picture("one-missing-all");
  await app.locator("#sheet").getByRole("button", { name: "Done", exact: true }).click();
  step("a printer that does not answer is missed");
  await until("it is counted where it was added", async () => (await part("tile")).made >= 1, 90);
  await picture("counted");
  step("what is made there counts here");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await picture("failed").catch(() => {});
  for (const one of running) console.log(one.said().split("\n").slice(-6).join("\n"));
} finally {
  await browser?.close();
  running.forEach((one) => one.device.kill());
}
process.exit(failed ? 1 : 0);
