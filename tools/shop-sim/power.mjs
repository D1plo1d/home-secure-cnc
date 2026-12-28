// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The power goes in the middle of a print: the simulator is killed. When it is back, the app and
// the printer's screen ask before anything gets warm or moves, and the print goes on from there.
// What the pulses made of it in the end has to be whole.
//
//   node tools/shop-sim/power.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, file, picture as shoot, start, step, visit } from "./harness.mjs";

const LAYERS = 40;
/** A tube, and beside it a bar, in each layer. */
function tube() {
  const out = ["; filament_type = PLA", "; layer_height = 0.2", "; nozzle_diameter = 0.4", "M140 S60", "G28", "G90", "M83", "M190 S60", "M109 S205", "M106 S180"];
  for (let layer = 1; layer <= LAYERS; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`, "G1 X95 Y80 F9000", "G1 E1 F2100");
    for (let i = 1; i <= 60; i += 1) {
      const a = (i / 60) * 2 * Math.PI;
      out.push(`G1 X${(80 + 15 * Math.cos(a)).toFixed(3)} Y${(80 + 15 * Math.sin(a)).toFixed(3)} E0.14 F2400`);
    }
    out.push("G1 E-1 F2100", "G1 X120 Y70 F9000", "G1 E1 F2100", "G1 Y90 E0.9 F2400", "G1 E-1 F2100");
  }
  return [...out, "G1 Z30 F600", "M104 S0", "M140 S0", ""].join("\n");
}

const env = { SHOP_MACHINES: "ada", SHOP_SPEED: process.env.SHOP_SPEED || "8" };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let running, browser, page, app, failed = false;
try {
  running = await start(0, [], "", env);
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const picture = (name) => shoot(page, name);
  const card = app.locator("#stations .card").first(), sheet = app.locator("#sheet");
  const press = (name) => card.getByRole("button", { name, exact: true }).click({ timeout: 60000 });
  const live = () => app.locator("body").evaluate(() => shop.stations[0].live);
  const bed = async () => (await fetch(`http://localhost:${port}/bed/0`)).json();
  const words = async () => (await (await fetch(`http://localhost:${port}/screen/words`)).json());
  /** What lies on the bed: from, to, and how high. */
  const lines = async () => { const { lines: all } = await bed(), out = []; for (let i = 0; i < all.length; i += 5) out.push(all.slice(i, i + 5)); return out; };
  /** The power goes, without a word before, and comes back. */
  async function cut() {
    running.device.kill("SIGKILL");
    await new Promise((r) => running.device.once("exit", r));
    running = await start(port, [], "", env);
    await page.goto(`http://localhost:${port}/?room=http://localhost:${port}`);
    await page.click("#unlock");
    await page.click("#device0");
    await card.waitFor({ timeout: 30000 });
  }
  const until = async (layer) => {
    for (let n = 0; !((await live()).layer >= layer); n += 1) { if (n > 2000) throw new Error("failed: it does not get there"); await wait(50); }
  };

  const finger = async (label) => {
    for (let n = 0; n < 200; n += 1) {
      const button = (await words()).buttons.find((b) => b.label === label);
      if (button) { await wait(450); await fetch(`http://localhost:${port}/screen/finger/${button.x}/${button.y}`); await fetch(`http://localhost:${port}/screen/finger`); return wait(200); }
      await wait(60);
    }
    throw new Error(`failed: no button ${label}`);
  };

  for (const label of ["It is empty", "Say what it is", "PLA", "white"]) await finger(label);
  // The bed is to stay warm while a print waits.
  await card.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("spinbutton", { name: "Bed while a print waits, °C" }).fill("45");
  await sheet.getByRole("button", { name: "Keep it at that" }).click();
  await sheet.getByText("Rests at 45 °C after 10 minutes").waitFor();
  // And the nozzle goes off a print by itself unless it has cooled by more than this.
  await sheet.getByText("at most 30 °C below").waitFor();
  await sheet.getByRole("button", { name: "Leave it where it is" }).click();
  await sheet.getByText("It stays where it is until you say").waitFor();
  await sheet.getByRole("spinbutton", { name: /Nozzle after a power cut/ }).fill("25");
  await sheet.getByRole("button", { name: "Park it" }).click();
  await sheet.getByText("at most 25 °C below").waitFor();
  await picture("settings");
  await app.locator("body").evaluate(() => close());
  await app.locator("#files").setInputFiles([file("tube.gcode", tube())]);
  await sheet.getByRole("button", { name: /^Make/ }).click({ timeout: 30000 });
  await until(14);
  const before = await lines();
  await cut();

  await card.getByText("Go on with tube?").waitFor({ timeout: 30000 });
  await picture("asks");
  const left = await bed();
  await wait(2500);
  const now = await bed(), { want } = await live();
  check(now.at.join() === left.at.join() && want.join() === "0,45", `nothing moves before somebody has said so, and only the bed is warm (${want})`);
  await card.getByText("The bed is kept at 45 °C until then").waitFor();
  check((await words()).words.some((w) => w.startsWith("Go on with tube")), "the printer's own screen asks as well");
  check((await lines()).length >= before.length, "what was made is still on the bed");
  step("after a power cut it asks first, and nothing moves; only the bed is warm, as somebody wants it");

  // Not to be sent into the print, or have filament pushed onto it.
  const refused = await app.locator("body").evaluate(() => ask("command", { machine: 0, home: 7 }).then(() => "", (e) => String(e.message || e)));
  check(refused, "it does not home into the print");

  await press("Give it up");
  await card.getByText("Take off what there is").waitFor();
  await press("Back");
  await press("Go on");
  await card.getByText(/Warming up/).waitFor({ timeout: 20000 });
  await picture("warms");
  await card.getByText("How high is it?").waitFor({ timeout: 120000 });
  await picture("height");
  // A person goes down until the sheet drags.
  const there = await lines();
  for (let n = 0; ; n += 1) {
    if (n > 60) throw new Error("failed: it does not come down");
    const { at } = await bed();
    const under = Math.max(...there.filter(([a, b, c, d]) => Math.min(Math.hypot(a - at[0], b - at[1]), Math.hypot(c - at[0], d - at[1])) < 0.6).map((line) => line[4]));
    check(Number.isFinite(under), "it is over the print");
    const gap = at[2] - under - 0.1;
    check(gap > -0.03, `it does not touch the print by itself: ${gap}`);
    if (gap <= 0.015) break;
    await card.getByRole("button", { name: `${gap > 1 ? 1 : gap > 0.1 ? 0.1 : 0.02} mm down`, exact: true }).click({ timeout: 20000 });
    await wait(250);
  }
  await press("It drags");
  await card.getByText("Ready to go on").waitFor({ timeout: 120000 });
  await picture("ready");
  await press("Carry on");
  await card.getByText("tube is done").waitFor({ timeout: 180000 });
  await picture("done");

  // All of every layer, and at its height.
  const all = await lines(), layers = new Map();
  for (const [a, b, c, d, z] of all) {
    const k = Math.round(z / 0.2);
    check(Math.abs(z - 0.2 * k) < 0.04, `a line at ${z} mm`);
    if (!layers.has(k)) layers.set(k, { ring: new Set(), bar: 0 });
    const layer = layers.get(k), [x, y] = [(a + c) / 2, (b + d) / 2];
    if (x > 110) layer.bar = Math.max(layer.bar, Math.max(b, d) - 70);
    else layer.ring.add(Math.floor((Math.atan2(y - 80, x - 80) / Math.PI + 1) * 18));
  }
  for (let k = 1; k <= LAYERS; k += 1) {
    const layer = layers.get(k);
    check(layer && layer.ring.size >= 36 && layer.bar > 19, `layer ${k} is not whole: ${layer?.ring.size} of 36, ${layer?.bar}`);
  }
  step(`it goes on when somebody says so, and all ${LAYERS} layers are whole`);

  // Another, which somebody gives up on the printer's own screen.
  await press("Make it again");
  await app.getByRole("button", { name: /Try again/ }).click({ timeout: 5000 }).catch(() => {});
  await until(4);
  // This time it is back after five seconds, and the nozzle has not stuck yet.
  env.SHOP_OFF = "5";
  await cut();
  await card.getByText("The nozzle is off the print already").waitFor({ timeout: 30000 });
  const { at: parked } = await bed();
  check(parked[2] > 5 && Math.hypot(parked[0] - 80, parked[1] - 80) > 40, `it is beside the print: ${parked}`);
  check((await live()).want[0] === 0, "the nozzle stays off");
  await picture("parked");
  await press("Go on");
  await card.getByText("How high is it?").waitFor({ timeout: 120000 });
  check((await bed()).at[2] < 3, "it is over the print again");
  await press("Stop here");
  await card.getByText("Go on with tube?").waitFor({ timeout: 30000 });
  step("a nozzle that is still hot goes off the print by itself, and parks");
  await finger("Give it up");
  await finger("Let the bed cool");
  for (let n = 0; (await live()).want[1] !== 0; n += 1) { if (n > 100) throw new Error("failed: the bed stays warm"); await wait(100); }
  await finger("It is empty");
  await card.getByText("Go on with tube?").waitFor({ state: "detached", timeout: 20000 });
  step("or somebody gives it up, on the printer's own screen");
  check(!failed, "no errors in the page");
} catch (error) {
  console.error(error.message);
  if (page) await shoot(page, "failed").catch(() => {});
  if (app) console.error(await app.locator("#stations").innerText().catch(() => ""));
  process.exitCode = 1;
} finally {
  await browser?.close();
  running?.device.kill();
}
