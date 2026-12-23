// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers of other kinds: a delta, one with a belt for a bed, and one that finds
// the bed with a probe. Each is set up in the app, and one model is sliced for all
// three and measured as the pulses made it.
//
//   node tools/shop-sim/kinds.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, picture as shoot, start, step, tryOut, visit } from "./harness.mjs";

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
  check(Number(await app.locator("#su-arm").inputValue()) === 280, "how long its arms are Klipper and Marlin agree on");
  check((await app.locator("#su-radius").inputValue()) === "" && (await app.locator("#su-size0").inputValue()) === "", "what they do not agree on is not filled in");
  await picture("delta");
  check((await answer(app, { microsteps: 16, size0: 260, radius: 300, path: 300 })).join() === "size0,radius,microsteps,path", "it asks for four things");
  await button("Set it up").click();
  await setup().getByText("The arms have to be longer").waitFor();
  await app.locator("#su-radius").fill("140.8");
  await app.locator('[data-set="feels"][data-v="probe"]').click();
  await answer(app, { "probe-x": 0, "probe-y": 3 });
  await button("Set it up").click();
  await setup().getByText("Check Dee").waitFor();
  for (const tower of ["Left tower switch", "Right tower switch", "Back tower switch", "Probe"]) await setup().getByText(tower, { exact: true }).waitFor();
  await picture("delta-check");
  await tryOut(app, port, 0);
  const [, end] = /\[stepper_a\][^[]*position_endstop: ([\d.]+)/.exec(await settings(0));
  check(Math.abs(Number(end) - 370) < 0.06, `where it touched is zero from now on (${end})`);
  await button("It works").click();
  step("a delta is set up, from its arms to a sheet of paper under its nozzle");

  // ---- a belt

  await add("cr-30", "Creality CR-30 (3DPrintMill)", "Bea");
  check((await app.locator("#su-bed0").inputValue()) === "200", "its belt is as wide as Cura says");
  await picture("belt");
  check((await answer(app, { microsteps: 16, clear: 250, path: 400 })).join() === "clear,microsteps,path", "it asks how long the belt is");
  await button("Set it up").click();
  await setup().getByText("Check Bea").waitFor();
  check(!(await setup().getByText("Z switch").count()) && !(await setup().getByText("Belt switch").count()), "a belt has no switch");
  await tryOut(app, port, 1, { paper: false });
  await button("It works").click();
  step("a printer with a belt is set up");

  // ---- a probe

  await add("sv06", "Sovol SV06", "Cora");
  check((await app.locator('[data-set="feels"][aria-pressed="true"]').innerText()) === "A probe", "it finds the bed with a probe");
  await answer(app, { microsteps: 16, path: 60 });
  await button("Set it up").click();
  await setup().getByText("Check Cora").waitFor();
  await tryOut(app, port, 2);
  await button("It works").click();
  await card("Cora").getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Home", exact: true }).click();
  await sheet().getByRole("button", { name: "Measure" }).click({ timeout: 60000 });
  await sheet().getByText(/Uneven by 0\.\d+ mm/).waitFor({ timeout: 120000 });
  await picture("uneven");
  await sheet().getByRole("button", { name: "Done" }).click();
  step("a printer with a probe finds the bed and measures it");

  // ---- one with nothing known of it, that has a belt

  await add("", "Another 3D printer", "Eve");
  check((await app.locator("#su-config").inputValue()).replace(/\[\w+\]\n/g, "") === "", "nothing about it is made up");
  await app.locator('[data-set="belt"][data-v="false"]').click();
  await app.locator('[data-set="how"][data-v="delta"]').click();
  await app.locator("#su-arm").waitFor();
  await app.locator('[data-set="belt"][data-v="true"]').click();
  await app.locator('[data-set="how"][data-v="corexy"]').click();
  await picture("nothing-known");
  const asked = await answer(app, {
    size0: 220, size1: 240, clear: 180, microsteps: 32, steps: 200, "turn-x": 40, "turn-y": 40, "turn-z": 32, "turn-e": 22.5, "end-x": 0, "end-y": 0,
    speed: 200, accel: 1500, "speed-z": 10, "accel-z": 100, nozzle: 0.4, path: 80, "sensor-nozzle": "Generic 3950", "max-nozzle": 260, "control-nozzle": "watermark", heated: false,
  });
  check(asked.length === 21, `it asks for all of it (${asked.length}: ${asked})`);
  await picture("all-said");
  await button("Set it up").click();
  await setup().getByText("Check Eve").waitFor();
  await button("Later").click();
  await card("Eve").getByText("Not tried yet").waitFor();
  check((await shop()).stations[3].belt === 180, "any printer may have a belt");
  step("one that nobody has written down is asked about from beginning to end");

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

  await slice(box(190, 190, 0.4, "tile.stl"));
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
