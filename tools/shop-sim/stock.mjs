// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Where the slicers and lists come from, in a real Chrome: a printer without an SD card and
// without the internet says what can be done about it; with the internet the browser gets them,
// and only takes what is whole and signed; from then on it has them. A printer with a card has
// it filled by the app, or by what flash-it.sh has put on it.
//
//   node tools/shop-sim/stock.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// `FILLED_CARD` is a card that `tools/flash-test.sh <file>` has left; without it that part is
// left out.

import { check, dir, fillIn, picture as shoot, publish, RELEASES, start, step, visit } from "./harness.mjs";
import { copyFileSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

function cube(w, d, h) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], out = Buffer.alloc(84 + 50 * 12);
  out.writeUInt32LE(12, 80);
  let n = 0;
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) {
    for (const t of [[a, b, c], [a, c, e]]) { t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * n + 12 + 4 * k)); n += 1; }
  }
  return out;
}
const model = { name: "cube.stl", mimeType: "model/stl", buffer: cube(20, 20, 5) };
const drawing = { name: "tag.svg", mimeType: "image/svg+xml", buffer: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><rect x="1" y="1" width="38" height="18" fill="none" stroke="red"/></svg>') };
const release = (name) => readFileSync(join(RELEASES, name === "cura" ? "1.0" : "1.2", `${name}.slicer`));

let running, other, browser, page, app, failed = false;
const picture = (name) => shoot(page, name), wrong = () => { failed = true; };
const inner = () => page.frames().find((f) => f.parentFrame() === page.mainFrame());
const roles = () => inner().evaluate(async () => { await look(); return Object.fromEntries(["pack", "mills", "reads", "cuts", "boards", "lists"].map((is) => [is, !!shop[is]?.here])); });
const all = async (what) => {
  for (let n = 0; n < 240; n += 1) {
    if (Object.values(await roles()).every(Boolean)) return;
    await page.waitForTimeout(500);
  }
  throw new Error(`failed: ${what}: ${JSON.stringify(await roles())}`);
};
const stop = async () => { await browser.close(); running.device.kill(); };
try {
  // ---- no card, no internet
  running = await start(0, [], "bare", { SHOP_CARD: "none", SHOP_SLICER: "none", SHOP_MACHINES: "ada,laser", SHOP_MOST: "3" });
  ({ browser, page, app } = await visit(running, wrong));
  const sheet = app.locator("#sheet"), put = (file) => app.locator("#files").setInputFiles([file]);
  await put(model);
  await sheet.getByText("This printer has no slicer yet").waitFor();
  await sheet.getByText("GitHub, where it is published, cannot be reached").waitFor();
  await sheet.getByText("Put an SD card, formatted as FAT32, into the printer").waitFor();
  await sheet.getByText("./flash-it.sh").waitFor();
  await picture("no-card-no-internet");
  step("without a card and without the internet it says what helps the next time");

  await sheet.getByRole("button", { name: "Close" }).click();
  await app.getByRole("button", { name: "Add a machine" }).click();
  const setup = app.locator("#setup");
  await setup.getByText("The list of printers is not here").waitFor();
  await picture("no-list");
  await setup.getByRole("button", { name: "Another 3D printer" }).click();
  await setup.getByRole("heading", { name: "Custom printer" }).waitFor();
  await setup.locator('[data-go="which"]').first().click();
  let asked = await publish(page);
  await setup.getByRole("button", { name: "Try again" }).click();
  await setup.locator("#su-find").fill("ender-3 pro");
  await setup.getByRole("button", { name: "Creality Ender-3 Pro" }).waitFor();
  check(asked.every((url) => url.endsWith("/lists.slicer")) && asked.at(-1).endsWith("/1.2/lists.slicer"), "only the lists were asked for");
  await setup.getByRole("button", { name: "Cancel" }).click();
  asked.shut();
  step("without the list of printers one can be set up by hand, and with the internet it is there");

  // ---- what is not right is not taken
  await put(model);
  await sheet.getByText("GitHub, where it is published, cannot be reached").waitFor();
  // Not at the same moment as the app looks for them by itself: that has a turn of its own below.
  await inner().evaluate(async () => { while (stocking) await pause(100); stocking = true; });
  const damaged = Buffer.from(release("cura")), forged = Buffer.from(damaged);
  damaged[damaged.length - 1000] ^= 1;
  forged[forged.readUInt16BE(0) - 100] ^= 1;
  await publish(page, { "cura.slicer": damaged });
  await sheet.getByRole("button", { name: "Try again" }).click();
  await sheet.getByText("The file is damaged").waitFor({ timeout: 30000 });
  await publish(page, { "cura.slicer": forged });
  await sheet.getByRole("button", { name: "Try again" }).click();
  await sheet.getByText("is not signed by whoever makes this printer's software, so it is not used").waitFor({ timeout: 30000 });
  await picture("not-signed");
  check(await app.locator("#slicer").count() === 0 && await inner().evaluate(() => isReady("print")) === false, "nothing of it was opened or kept");
  step("a file that is damaged or not signed is not used");

  // ---- GitHub does not answer, but the copy of it does
  asked = await publish(page, {}, /jsdelivr/);
  // Nobody presses anything: it comes in the background, and the app goes on by itself.
  await inner().evaluate(async () => { stocking = false; await bring("print"); });
  const prep = app.frameLocator("#slicer").locator("#prepare");
  await prep.getByText("20 × 20 × 5 mm").waitFor({ timeout: 60000 });
  check(asked.some((url) => url.startsWith("https://cdn.jsdelivr.net/")), "from the second place");
  check(!(await roles()).pack, "the printer has no room for it");
  await picture("sliced-in-the-browser");
  step("with the internet the browser gets it and goes on with the model");

  // The others come before anybody asks for them.
  await publish(page);
  await inner().evaluate(() => stock());
  for (let n = 0; ; n += 1) {
    const has = await inner().evaluate(async () => { for (const what of Object.keys(SLICERS)) { const pack = SLICERS[what].is(); if (!pack || !await kept(pack.sha)) return what; } return ""; });
    if (!has) break;
    check(n < 120, `it has ${has} too`);
    await page.waitForTimeout(500);
  }
  asked = await publish(page);
  asked.shut();
  const at = `http://localhost:${running.manifest.control_port}`;
  await page.goto(`${at}/?room=${at}`);
  await page.click("#unlock");
  await page.click("#device0");
  await app.locator("#stations .card").first().waitFor({ timeout: 30000 });
  await put(drawing);
  await app.frameLocator("#cutter").locator("#cut-width").waitFor({ timeout: 30000 });
  check(await app.frameLocator("#cutter").locator("#cut-width").inputValue() === "38", "it is as large as it was drawn");
  await picture("from-the-browser");
  check(!(await roles()).cuts, "the printer still has none of them");
  step("from then on the browser has all of them, without the internet and without a card");
  await stop();

  // ---- a card that the app fills
  running = await start(0, [], "card", { SHOP_SLICER: "none", SHOP_MACHINES: "ada" });
  ({ browser, page, app } = await visit(running, wrong, undefined, async (page) => { asked = await publish(page); }));
  await all("the app fills the card");
  check(["lists", "cura", "laser", "mill", "board", "step"].every((name) => asked.some((url) => url.endsWith(`/${name}.slicer`))), "each came from where it is published");
  await stop();
  step("the app fills an empty card by itself");

  // ---- no card and no internet, but another printer that has them
  running = await start(0, [], "lender", { SHOP_MACHINES: "ada", SHOP_MOST: "1" });
  other = await start(0, [], "borrower", { SHOP_CARD: "none", SHOP_SLICER: "none", SHOP_MACHINES: "bo", SHOP_MOST: "1" });
  ({ browser, page, app } = await visit(running, wrong));
  const origin = `http://localhost:${running.manifest.control_port}`, { control_port, udp_port, pairing } = other.manifest;
  await page.goto(`${origin}/?room=${encodeURIComponent(`http://127.0.0.1:${control_port}`)}&at=127.0.0.1:${udp_port}#${pairing}`);
  await page.click("#unlock");
  await fillIn(page, "attic");
  await app.locator("#stations .card", { hasText: "Bo" }).waitFor({ timeout: 30000 });
  await app.getByRole("button", { name: "Share the queue with another printer" }).click();
  await page.getByRole("switch", { name: "Work together with workshop" }).click();
  await page.getByText("workshop and attic work together now.").waitFor({ timeout: 40000 });
  await page.click("#done");
  await app.locator("#stations .card", { hasText: "Ada" }).waitFor({ timeout: 60000 });
  check(!Object.values(await roles()).some(Boolean), "it takes none that nobody has asked for");
  await inner().evaluate(async () => { for (let n = 0; n < 60 && !shop.pack.near; n += 1) { await pause(500); await look(); } });
  await put(model);
  await app.frameLocator("#slicer").locator("#prepare").getByText("20 × 20 × 5 mm").waitFor({ timeout: 90000 });
  check(!(await roles()).mills, "nor the others then");
  await stop();
  other.device.kill();
  step("without a card and without the internet another printer lends it");

  // ---- a card that was filled over the cable
  if (process.env.FILLED_CARD) {
    mkdirSync(join(dir, "filledshop"), { recursive: true });
    copyFileSync(process.env.FILLED_CARD, join(dir, "filledshop/card.img"));
    running = await start(0, [], "filled", { SHOP_SLICER: "none", SHOP_MACHINES: "ada" });
    ({ browser, page, app } = await visit(running, wrong));
    await all("the printer finds what is on its card");
    await app.locator("#files").setInputFiles([model]);
    await app.frameLocator("#slicer").locator("#prepare").getByText("20 × 20 × 5 mm").waitFor({ timeout: 60000 });
    step("a card that flash-it.sh has filled needs no internet at all");
  }
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  console.error(error.message);
  await picture("failure").catch(() => {});
  failed = true;
} finally {
  await browser?.close().catch(() => {});
  running?.device.kill();
  other?.device.kill();
}
process.exit(failed ? 1 : 0);
