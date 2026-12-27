// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A printer of which hardly anything is known is measured with the app's help. The
// simulated one has motors, switches and a wheel that the app knows nothing about, and
// somebody reads a ruler that is as good as a ruler is.
//
//   node tools/shop-sim/measure.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, picture as shoot, start, step, visit } from "./harness.mjs";
import { rmSync } from "node:fs";
import { join } from "node:path";

const TURNS = [40, -32, 8, -23.6], ENDS = [-6.5, 3];
let ends = ENDS; // Where its switches are, if they are not at the edges of the bed.
let delta = false; // Whether what moves are the carriages of one.
let running, browser, page, app, port, failed = false;
const picture = (name) => shoot(page, name);
const button = (name) => app.getByRole("button", { name });
const setup = () => app.locator("#setup");
const settings = () => app.locator("body").evaluate(async () => await ask("settings", { machine: 0 }));
const live = () => app.locator("body").evaluate(() => shop.stations[0].live);
const bed = async () => (await fetch(`http://localhost:${port}/bed/0`)).json();
/** Where something is, by eye: to half a millimetre. */
const ruler = async (k) => { const b = await bed(); return Math.round((k === 3 ? 200 - b.fed : 500 + (delta ? b.carriages : b.at)[k]) * 2) / 2; };
/** Until it says that it rests, and whoever looks sees that too. */
const rests = async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  await wait(400);
  for (let was = "", same = 0; same < 4; ) {
    const { at, carriages, fed } = await bed(), now = JSON.stringify([at, carriages, fed]);
    same = now === was && !(await live()).moving ? same + 1 : 0; was = now; await wait(100);
  }
};
const gauge = async (what) => { await app.locator(`[data-gauge="${what}"]:enabled`).click({ timeout: 30000 }); };
/** Where X and Y have been, in all of it, and how often a motor went as far as its switch. */
let lowest = 0, highest = 0, found = 0;
/** Lets it find its place, tapping again if that was just too early. */
async function home() {
  for (let n = 0; n < 5 && !(await live()).homed; n += 1) {
    await app.locator("[data-home]:enabled").click();
    for (let k = 0; k < 900; k += 1) {
      const { homed, state } = await live(); if (homed || k > 20 && state !== "homing") break;
      await new Promise((r) => setTimeout(r, 100));
    }
  }
  check((await live()).homed, "it has found its place"); await rests();
}

/** The hand on the switches is pressing them for a while. */
async function letsGo() { await new Promise((r) => setTimeout(r, 500)); while ((await live()).pressed.some(Boolean)) await new Promise((r) => setTimeout(r, 100)); }

/** Measures motor `k` as a person would, by what is on the screen. */
async function measure(k, { shots = false, high = false, finds = k < 3 } = {}) {
  await app.locator(`[data-measured="${k}"]:enabled`).click({ timeout: 30000 });
  await app.locator('[data-gauge="little"]').waitFor();
  if (shots) await picture(`motor-${k}`);
  const away = (at) => { if (k < 2) { lowest = Math.min(lowest, at - 500); highest = Math.max(highest, at - 500); } return at; };
  let before = await ruler(k), went = 0, there = true;
  await gauge("little");
  for (let n = 0; ; n += 1) {
    check(n < 8, "it goes on turning");
    await rests();
    const now = away(await ruler(k)); went = Math.abs(now - before); there = k === 3 ? now < before : now > before; before = now;
    if (went >= 5) break;
    await gauge("more");
  }
  check(went <= 11, `what is not known goes no more than twice as far as before (${went} mm)`);
  await gauge("seen"); await gauge((finds && !high ? !there : there) ? "right" : "wrong");
  await app.locator("#su-rough").fill(String(Math.round(went))); await gauge("rough");
  if (finds) {
    if (shots) await picture(`motor-${k}-find`);
    // Somebody is not sure, and stops it on the way.
    if (shots && !k) { await gauge("find"); await app.locator('[data-gauge="halt"]').click(); await rests(); check((await live()).found === undefined, "it has stopped before its switch"); }
    await gauge("find");
    await app.locator("#su-from").waitFor({ timeout: 90000 });
    check((await live()).found === k, "it says that it has found its switch"); found += 1;
    const b = await bed(), at = delta ? b.carriages[k] : b.at[k], end = k < 2 && !delta && ends ? ends[k] : 0;
    if (!high) check(at - end > 1 && at - end < 12, `it is next to its switch (${at})`);
  }
  await app.locator("#su-from").fill(String(await ruler(k)));
  if (shots) await picture(`motor-${k}-from`);
  await gauge("long"); await rests();
  await app.locator("#su-to").fill(String(away(await ruler(k)))); await gauge("done");
  await app.locator('[data-gauge="like"], [data-gauge="keep"]').first().waitFor();
  if (shots) await picture(`motor-${k}-result`);
  const like = app.locator('[data-gauge="like"]');
  if (await like.count()) await like.click(); else await gauge("keep");
}

/** Says what the first screen needs, and nothing that it does not. */
async function basicsOf(basics) {
  const asked = [];
  for (let n = 0; n < 60; n += 1) {
    const next = await app.locator("#su-needs").evaluate((needs) => { const at = [...needs.querySelectorAll('[id^="su-"]')].find((at) => (at.matches("input, select") ? !at.value : !at.querySelector('[aria-pressed="true"]'))); return at && { id: at.id.slice(3), kind: at.tagName }; });
    if (!next) break;
    check(basics[next.id] !== undefined, `it asks for ${next.id}`); asked.push(next.id);
    const at = app.locator(`#su-${next.id}`), v = String(basics[next.id]);
    if (next.kind === "INPUT") await at.fill(v); else if (next.kind === "SELECT") await at.selectOption(v); else await at.locator(`[data-v="${v}"]`).click();
  }
  return asked;
}

try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1", SHOP_TURNS: TURNS.join(), SHOP_ENDS: ENDS.join() });
  running = await start(); port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  page.setDefaultTimeout(30000);

  await button("Set up a printer").click();
  await app.locator("#su-find").fill("a6");
  await setup().getByRole("button", { name: "JGAurora A6", exact: true }).click();
  await app.locator("#su-name").fill("Flo");
  await app.locator('[data-set="how"][data-v="cartesian"]').click();
  await setup().getByText("how far each motor moves it, where its switches are, how its heaters are best driven, how much filament goes in, how far that is from the nozzle").waitFor();
  await picture("basics");
  // Only what it takes to move it safely is asked for.
  const basics = { microsteps: 16, "side-x": false, "side-y": false, feels: "switch", "end-z": false, speed: 200, accel: 1000, "speed-z": 5, "accel-z": 100, nozzle: 0.4, "sensor-nozzle": "Generic 3950", "max-nozzle": 260, heated: true, "sensor-bed": "Generic 3950", "max-bed": 110 };
  const asked = await basicsOf(basics);
  console.log(`    it asks for ${asked.length} things: ${asked.join(", ")}`);
  check(!asked.some((id) => /^turn|^end-[xy]|^path|^control|^steps/.test(id)), "and not for what is measured");
  await button("Set it up").click();
  await setup().getByText("Check Flo").waitFor();
  const raw = await settings();
  check(!/rotation_distance|filament_path|pid_k|position_endstop/.test(raw.replace(/\[stepper_z\][^[]*/, "")) && /unmeasured: /.test(raw), `nothing is made up (${raw})`);
  step("a printer that hardly anything is known of is set up with what it takes to move it");

  // The device itself refuses whatever could go too far.
  const refused = await app.locator("body").evaluate(async () => { const out = []; for (const go of [() => command(0, { home: 7 }), () => command(0, { nudge: { motor: 0, by: 10 } }), () => command(0, { jog: { x: 5, speed: 10 } }), () => command(0, { extrude: { by: 5, speed: 5 } })]) out.push(await go().then(() => "done", (e) => e.message)); return out; });
  check(refused.every((why) => why === "not measured"), `the device refuses to move it any other way (${refused})`);

  await fetch(`http://localhost:${port}/bed/0/switches`); await letsGo();
  await app.locator('[data-measured="0"]').waitFor();
  await picture("motors");
  await measure(0, { shots: true });
  await measure(1);
  await measure(2, { shots: true });
  await app.locator('[data-home]:enabled').waitFor();
  console.log(`    X and Y were from ${lowest} to ${highest} mm`);
  check(found === 3 && lowest > -10 && highest < 200, "each has found its switch, and never comes near the end that has none");
  const turn = async (s) => Number(new RegExp(`\\[${s}\\][^[]*rotation_distance: ([\\d.]+)`).exec(await settings())[1]);
  check([await turn("stepper_x"), await turn("stepper_y"), await turn("stepper_z")].join() === "40,32,8", `they are what they are (${await turn("stepper_x")}, ${await turn("stepper_y")}, ${await turn("stepper_z")})`);
  step("how far its motors move it is measured, from its switch, where the way is free");

  await home();
  await app.locator('[data-paper="start"]:enabled').click();
  await app.locator('[data-paper="set"]').waitFor();
  await new Promise((r) => setTimeout(r, 1200));
  for (let n = 0; n < 80; n += 1) {
    await rests(); const up = (await live()).pos[2]; if (up <= 0.05) break;
    await app.locator(`[data-lower="${up > 61 ? -50 : up > 13 ? -10 : up > 1.05 ? -1 : up > 0.12 ? -0.1 : -0.02}"]:enabled`).click();
  }
  await rests(); await app.locator('[data-paper="set"]:enabled').click();
  await app.locator('[data-step="height"] .ok').waitFor();

  // Where its switches are, with a ruler at a head that rests.
  for (const [k, word] of [[0, "end-x"], [1, "end-y"]]) {
    await home();
    await app.locator(`#su-past-${word}`).waitFor();
    if (!k) await picture("ends");
    const at = Math.round((await bed()).at[k] * 2) / 2;
    await app.locator(`#su-past-${word}`).fill(String(Math.abs(at)));
    await app.locator(`[data-past="${word}"][data-side="${at < 0 ? "beside" : "over"}"]`).click();
    await app.locator(`#su-past-${word}`).waitFor({ state: "detached" });
  }
  const placed = await settings(), end = (s) => Number(new RegExp(`\\[${s}\\][^[]*position_endstop: (-?[\\d.]+)`).exec(placed)[1]);
  check(Math.abs(end("stepper_x") + 6.5) <= 0.5 && Math.abs(end("stepper_y") - 3) <= 0.5, `its switches are where they are (${end("stepper_x")}, ${end("stepper_y")})`);
  step("where its switches are is measured while the head rests at them");

  for (const [k, word, to] of [[0, "tune-nozzle", 210], [1, "tune-bed", 60]]) {
    await app.locator('[data-step="heat"]').click().catch(() => {});
    await app.locator(`#su-${word}`).fill(k ? "105" : "255"); await app.locator(`[data-tune="${k}"]:enabled`).click();
    await setup().getByText(/That has to be from 40 to/).waitFor();
    await app.locator(`#su-${word}`).fill(String(to)); await app.locator(`[data-tune="${k}"]:enabled`).click();
    await app.locator('[data-tune="stop"]').waitFor();
    if (!k) await picture("heat");
    await app.locator("body").evaluate((_, word) => new Promise((done) => { const wait = async () => ((await ask("settings", { machine: 0 })).includes(word) ? setTimeout(wait, 300) : done()); wait(); }), word);
  }
  check((await settings()).match(/control: pid/g)?.length === 2, "both have PID numbers of their own");
  step("the printer finds out how its heaters behave");

  await app.locator('[data-step="filament"]').click().catch(() => {});
  await app.locator("#su-hot").fill("210"); await app.locator("[data-hot]").click();
  await measure(3, { shots: true });
  const one = await turn("extruder");
  check(Math.abs(one - 23.6) < 0.5, `how much filament goes in is measured (${one})`);
  await app.locator('[data-feed="go"]').click({ timeout: 60000 });
  await setup().getByText(/It has gone in \d\d mm/).waitFor();
  await picture("feed");
  await app.locator('[data-feed="out"]').click();
  await setup().getByText("All of it has been tried.").waitFor();
  const whole = await settings();
  check(/filament_path: \d+/.test(whole) && !/unmeasured|unchecked/.test(whole), "nothing is left");
  await picture("all");
  await button("It works").click();
  check(!(await app.locator("body").evaluate(() => shop.stations[0].unchecked)), "it can be given something to make");
  check((await bed()).bad === 0, "no pulse was bad");
  step("filament is measured with the nozzle hot, and then it is ready");

  // ---- a CoreXY and a delta, whose motors only move the head together

  for (const [how, turns, more] of [["corexy", "-40,-40,-8,23.6", { "side-x": true, "side-y": true, "end-z": true, size0: 300, size1: 250, size2: 280 }], ["delta", "-32,-32,-32,23.6", { size0: 200, size2: 260, arm: 215, radius: 105 }], ["hand", "40,-32,8,23.6", { "side-x": false, "side-y": true, "end-z": false, size0: 300, size1: 250, size2: 280 }]]) {
    // One without switches on X and Y, which somebody pushes to a corner.
    const hand = how === "hand";
    delta = how === "delta"; ends = null;
    await browser.close(); running.device.kill(); await new Promise((r) => running.device.once("exit", r));
    rmSync(join(dir, `${how}device.txt`), { force: true });
    running = await start(0, [], how, { SHOP_TURNS: turns, SHOP_ENDS: "" }); port = running.manifest.control_port;
    ({ browser, page, app } = await visit(running, () => { failed = true; }));
    page.setDefaultTimeout(30000);
    await button("Set up a printer").click();
    await setup().getByRole("button", { name: "Another 3D printer", exact: true }).click();
    await app.locator('[data-set="belt"][data-v="false"]').click();
    await app.locator(`[data-set="how"][data-v="${hand ? "cartesian" : how}"]`).click();
    await setup().getByText(/search for .* build volume/).first().waitFor();
    if (hand) await app.locator('[data-set="ends"][data-v="none"]').click();
    if (how === "corexy") await picture("bed-size");
    const { "side-x": _x, "side-y": _y, "end-z": _z, ...rest } = basics, asks = how === "delta" ? { ...rest, feels: undefined } : basics;
    await basicsOf({ ...asks, ...more, heated: false });
    await button("Set it up").click();
    await setup().getByText("Check Printer").waitFor();
    if (hand) {
      await setup().getByText("Z switch").waitFor();
      check(await setup().getByText("X switch").count() === 0 && await setup().getByText("Y switch").count() === 0, "only the switch that there is is tried");
    }
    await fetch(`http://localhost:${port}/bed/0/switches`); await letsGo();
    if (hand) {
      await measure(0, { finds: false }); await measure(1, { finds: false }); await measure(2);
      const far = [...(await settings()).matchAll(/\[stepper_\w\][^[]*?rotation_distance: ([\d.]+)/g)].map((m) => m[1]).join();
      check(far === "40,32,8", `by hand: ${far}`);
      await app.locator("[data-home]:enabled", { hasText: "It is there" }).waitFor();
      await setup().getByText("By hand, push the head to the back left corner.").waitFor();
      await picture("push-it");
      await fetch(`http://localhost:${port}/bed/0/corner`);
      await home();
      const at = (await bed()).at;
      check(Math.abs(at[0]) < 0.1 && Math.abs(at[1] - 250) < 0.1 && at[2] < 10, `it is in its corner, and Z at its switch (${at})`);
      continue;
    }
    await measure(0, { high: true });
    if (how === "corexy") await measure(2, { high: true });
    // The others are seen to go the right way.
    for (const k of how === "delta" ? [1, 2] : [1]) {
      await app.locator(`[data-nudge="${k}"]:enabled`).click(); await app.locator(`[data-right="${k}"]`).waitFor(); await rests();
      const s = ["stepper_x", "stepper_y", "stepper_z"][k];
      if (how === "delta") {
        // Only that motor was the wrong way round, as nobody has said yet.
        await app.locator(`[data-turn="stepper_${"abc"[k]}"]`).click();
        await app.locator(`[data-nudge="${k}"]:enabled`).click(); await app.locator(`[data-right="${k}"]`).waitFor(); await rests();
      }
      await app.locator(`[data-right="${k}"]`).click();
      if (s === "stepper_y") await app.locator('[data-step="motors"] .ok').waitFor().catch(() => {});
    }
    await app.locator("[data-home]:enabled").waitFor();
    const all = await settings(), far = [...all.matchAll(/\[stepper_\w\][^[]*?rotation_distance: ([\d.]+)/g)].map((m) => m[1]).join();
    check(far === (how === "corexy" ? "40,40,8" : "32,32,32"), `${how}: ${far}`);
    check((all.match(/dir_pin: !/g) || []).length === 3, `${how}: all three motors turn the other way (${all})`);
    await home();
    const at = (await bed()).at;
    if (how === "corexy") check(at[0] > 280 && at[1] > 230 && at[2] > 260, `it is at its switches (${at})`);
    else check(Math.hypot(at[0], at[1]) < 2 && at[2] > 240, `its head is in the middle, at the top (${at})`);
    check((await bed()).bad === 0, "no pulse was bad");
  }
  step("so are a CoreXY and a delta, whose motors all turned the other way, and one that is pushed to its corner by hand");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (running) console.log(running.said().split("\n").slice(-4).join("\n"), JSON.stringify(await live().catch(() => "")));
  try { await picture("failed"); } catch {}
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
