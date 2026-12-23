// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers of other kinds: a delta, one with a belt for a bed, and one that finds
// the bed with a probe. Each is set up in the app, and one model is sliced for all
// three and measured as the pulses made it.
//
//   node tools/shop-sim/kinds.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, picture as shoot, start, step, visit } from "./harness.mjs";

function box(w, d, h, name) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], out = Buffer.alloc(84 + 50 * 12);
  out.writeUInt32LE(12, 80);
  let n = 0;
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) {
    for (const t of [[a, b, c], [a, c, e]]) { t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * n + 12 + 4 * k)); n += 1; }
  }
  return { name, mimeType: "model/stl", buffer: out };
}

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
const button = (name) => app.getByRole("button", { name });
const card = (name) => app.locator("#stations .card", { hasText: name }).first();
const setup = () => app.locator("#setup"), sheet = () => app.locator("#sheet");
const shop = () => app.locator("body").evaluate(() => shop);
const settings = (i) => app.locator("body").evaluate(async (_, i) => new TextDecoder().decode(await ask(0x0f, i).ask()), i);
const nudge = async (k) => { await app.locator(`[data-nudge="${k}"]:enabled`).click({ timeout: 20000 }); await app.locator(`[data-right="${k}"]`).click({ timeout: 20000 }); };
const home = async () => {
  await app.locator("[data-home]:enabled").click({ timeout: 20000 });
  await app.locator('[data-home]:enabled', { hasText: "Home again" }).waitFor({ timeout: 60000 });
};
async function add(search, model, name) {
  await button(/^(Set up a printer|Add a machine)$/).click();
  await app.locator("#su-find").fill(search);
  await setup().getByRole("button", { name: model, exact: true }).click();
  await app.locator("#su-name").fill(name);
}
async function slice(file) {
  await app.locator("#files").setInputFiles([file]);
  await button("Slice").click({ timeout: 90000 });
  await button("Print it").waitFor({ timeout: 180000 });
}
const put = async () => { await button("Print it").click(); await app.locator("#prepare").waitFor({ state: "detached", timeout: 60000 }); };

try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "4" });
  running = await start();
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));

  // ---- a delta

  await add("flsun qq", "Flsun QQ-S", "Dee");
  check((await app.locator("#su-size0").inputValue()) === "250" && Number(await app.locator("#su-arm").inputValue()) === 280, "its size and its arms are Klipper's");
  await app.locator("#su-arm").fill("100");
  await button("Set it up").click();
  await setup().getByText("The arms have to be longer").waitFor();
  await app.locator("#su-arm").fill("280.4");
  await app.locator('[data-set="feels"][data-v="probe"]').click();
  await app.locator("#su-py").fill("3");
  await picture("delta");
  await button("Set it up").click();
  await setup().getByText("Check Dee").waitFor();
  for (const tower of ["Left tower switch", "Right tower switch", "Back tower switch", "Probe"]) await setup().getByText(tower, { exact: true }).waitFor();
  await nudge(0);
  await setup().locator('[data-flip="probe"]').click();
  await home();
  await picture("delta-check");

  // How high the nozzle is, with a sheet of paper.
  await app.locator('[data-paper="start"]:enabled').click();
  await setup().getByText("until the paper just drags").waitFor();
  const down = async (by) => {
    const before = (await shop()).stations[0].live.pos[2];
    await app.locator(`[data-lower="${by}"]:enabled`).click({ timeout: 30000 });
    await app.locator("body").evaluate((_, to) => new Promise((r) => { const wait = () => (!shop.stations[0].live.moving && Math.abs(shop.stations[0].live.pos[2] - to) < 0.01 ? r() : setTimeout(wait, 50)); wait(); }), before + by);
  };
  const height = async () => (await shop()).stations[0].live.pos[2];
  const top = await height();
  check(top > 340, `it begins at the top (${top})`);
  while (await height() > 61) await down(-50);
  while (await height() > 13) await down(-10);
  while (await height() > 0.95) await down(-1);
  await picture("paper");
  while (await height() > 0.4) await down(-0.1);
  await down(-0.02);
  const up = await height();
  await app.locator('[data-paper="set"]:enabled').click();
  await setup().getByText("Set. Let it find its place again").waitFor({ timeout: 20000 });
  const [, end] = /\[stepper_a\][^[]*position_endstop: ([\d.]+)/.exec(await settings(0));
  check(Math.abs(Number(end) - (370 - up)) < 0.002, `where it touched is zero from now on (${end}, after ${up})`);
  await home();
  await button("It works").click();
  step("a delta is set up, from its arms to a sheet of paper under its nozzle");

  // ---- a belt

  await add("cr-30", "Creality CR-30 (3DPrintMill)", "Bea");
  await setup().getByText("Up the frame").waitFor();
  await picture("belt");
  await button("Set it up").click();
  await setup().getByText("Check Bea").waitFor();
  check(!(await setup().getByText("Z switch").count()) && !(await setup().getByText("Belt switch").count()), "a belt has no switch");
  await nudge(2);
  await home();
  await button("It works").click();
  step("a printer with a belt is set up");

  // ---- a probe

  await add("sv06", "Sovol SV06", "Cora");
  check((await app.locator('[data-set="feels"][aria-pressed="true"]').innerText()) === "A probe", "it finds the bed with a probe");
  await button("Set it up").click();
  await home();
  await app.locator('[data-paper="start"]:enabled').click();
  await setup().getByText("until the paper just drags").waitFor();
  await app.locator('[data-lower="-1"]:enabled').click({ timeout: 30000 });
  await app.locator('[data-paper="stop"]').click();
  await button("It works").click();
  await card("Cora").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Measure" }).click();
  await sheet().getByText(/Uneven by 0\.\d+ mm/).waitFor({ timeout: 120000 });
  await picture("uneven");
  await sheet().getByRole("button", { name: "Done" }).click();
  step("a printer with a probe finds the bed and measures it");

  // ---- one with nothing known of it, that has a belt

  await add("", "Another 3D printer", "Eve");
  await app.locator('[data-set="how"][data-v="delta"]').click();
  await app.locator("#su-arm").waitFor();
  await app.locator('[data-set="how"][data-v="belt"]').click();
  await app.locator("#su-clear").fill("180");
  await button("Set it up").click();
  await setup().getByText("Check Eve").waitFor();
  await button("Later").click();
  check((await shop()).stations[3].belt === 180, "any printer may have a belt");
  await card("Eve").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("switch").click();
  await sheet().getByRole("button", { name: "Done" }).click();
  step("so is one that nobody has written down");

  // ---- one model for all

  for (const name of ["Dee", "Bea", "Cora"]) {
    await card(name).getByRole("button", { name: "It is empty" }).click();
    await card(name).getByRole("button", { name: /More about/ }).click();
    await sheet().getByRole("button", { name: "Change", exact: true }).click();
    const white = sheet().getByRole("button", { name: "white", exact: true });
    if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
    await sheet().getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText("white PLA").waitFor();
  }
  await slice(box(24, 16, 4, "clip.stl"));
  await app.getByText("On Dee, Bea, Cora or Eve, whichever is free first").waitFor();
  await picture("for-all");
  await app.locator("#prepare").getByRole("button", { name: "More", exact: true }).click();
  await app.locator("#prepare").getByRole("button", { name: "More", exact: true }).click();
  await put();
  await app.locator("body").evaluate(() => new Promise((r) => { const wait = () => (shop.stations.slice(0, 3).every((s) => s.work.is === "making") ? r() : setTimeout(wait, 100)); wait(); }));
  step("one model is sliced for a round bed, a belt and a square bed, and each has its own");

  // The belt takes it away by itself.
  await app.locator("body").evaluate(() => new Promise((r) => { const wait = () => (shop.stations[1].work.is === "clear" ? r() : setTimeout(wait, 100)); wait(); }));
  await card("Dee").getByRole("button", { name: "It came out well" }).waitFor({ timeout: 300000 });
  await card("Cora").getByRole("button", { name: "It came out well" }).waitFor({ timeout: 300000 });
  await picture("made");
  const measure = async (i) => {
    const bed = await (await fetch(`http://localhost:${port}/bed/${i}`)).json(), lines = [];
    for (let k = 0; k < bed.lines.length; k += 5) lines.push(bed.lines.slice(k, k + 5));
    check(bed.bad === 0, `${bed.name}: ${bed.bad} bad pulses`);
    // What is well above the bed is the model itself, without a skirt or what primes the nozzle.
    const model = lines.filter((l) => l[4] > 1.5), all = (axis) => model.flatMap((l) => [l[axis], l[axis + 2]]);
    const [x, y] = [all(0), all(1)], out = { wide: Math.max(...x) - Math.min(...x), deep: Math.max(...y) - Math.min(...y), high: Math.max(...model.map((l) => l[4])), x: (Math.max(...x) + Math.min(...x)) / 2, y: (Math.max(...y) + Math.min(...y)) / 2 };
    console.log(`    ${bed.name}: ${Object.entries(out).map(([k, v]) => `${k} ${v.toFixed(2)}`).join(", ")}`);
    return out;
  };
  // The outer lines run half a line inside the model.
  const near = (a, b, by) => Math.abs(a - b) < by;
  const [dee, bea, cora] = [await measure(0), await measure(1), await measure(2)];
  check(near(dee.wide, 23.6, 0.15) && near(dee.deep, 15.6, 0.15) && near(dee.high, 4, 0.1), "the delta's is as big as the model");
  check(near(dee.x, 0, 0.1) && near(dee.y, 0, 0.1), "and in the middle of its round bed");
  check(near(cora.wide, 23.6, 0.15) && near(cora.deep, 15.6, 0.15) && near(cora.high, 4, 0.35), "the probe's is");
  check(near(bea.wide, 23.6, 0.3) && near(bea.deep, 16, 0.6) && near(bea.high, 4, 0.4), "and the belt's is, as it lies on the belt");
  step("all three are as big as the model, and the belt has cleared itself");

  // ---- what only some have room for

  await slice(box(182, 182, 0.4, "tile.stl"));
  const who = await app.locator("#prepare").getByText(/^On .*(first|Cora)/).innerText();
  check(!who.includes("Dee") && who.includes("Cora"), `a square whose corners are over the edge is not for the round bed (${who})`);
  await picture("not-round");
  // Only for the belt, it is seen lying on it.
  await button("Change it").click();
  await app.locator("#prepare").getByRole("button", { name: "Bea", exact: true }).click();
  await picture("on-the-belt");
  await button("Slice").click({ timeout: 60000 });
  await app.locator("#prepare").getByText("On Bea", { exact: true }).waitFor({ timeout: 120000 });
  await picture("belt-layers");
  await app.locator("#prep-close").click();
  step("what has corners over the edge of the round bed is not sliced for it");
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
