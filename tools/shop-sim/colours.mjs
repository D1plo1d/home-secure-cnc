// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a model to a print in several colours, in a real Chrome: a model for each print head, one
// that is painted with a brush, and one whose filament somebody changes by hand. What the step
// pulses laid down is measured.
//
//   node tools/shop-sim/colours.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// See test.mjs for what of it is real.

import { writeFileSync } from "node:fs";
import { check, picture as shoot, publish, start, step, visit } from "./harness.mjs";

process.env.SHOP_MACHINES = "ida,cora,ada";
const picture = (name) => shoot(page, `colours-${name}`);

/** A binary STL of a box. */
function box(w, d, h) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], triangles = [];
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) triangles.push([a, b, c], [a, c, e]);
  const out = Buffer.alloc(84 + 50 * triangles.length);
  out.writeUInt32LE(triangles.length, 80);
  triangles.forEach((t, i) => t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * i + 12 + 4 * k)));
  return out;
}
const model = (name, ...size) => ({ name, mimeType: "model/stl", buffer: box(...size) });

let running, browser, page, failed = false;
try {
  running = await start(0, [], "", { SHOP_SPEED: "40" });
  let app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  await publish(page);
  const sheet = app.locator("#sheet"), port = running.manifest.control_port, slicer = app.frameLocator("#slicer"), prep = slicer.locator("#prepare");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const group = (name) => prep.getByRole("group", { name, exact: true }), button = (name) => prep.locator("#prep-actions").getByRole("button", { name });
  const tap = (where, name, more = {}) => where.getByRole("button", { name, exact: true, ...more }).click({ timeout: 90000 });
  const bed = async (i) => (await fetch(`http://localhost:${port}/bed/${i}`)).json();
  const tools = prep.locator("#tool-panel"), body = prep.locator("#prep-body");
  const open = async (...models) => { await app.locator("#files").setInputFiles(models); await button("Slice").waitFor({ timeout: 90000 }); await page.waitForTimeout(700); };
  const only = async (name) => { await group("Printer").getByRole("button", { name }).click(); await group("Printer").getByRole("button", { name, pressed: true }).waitFor(); await page.waitForTimeout(700); };
  const slice = async () => { await button("Slice").click(); await button("Print it").or(prep.getByRole("alert")).first().waitFor({ timeout: 180000 }); check(!await prep.getByRole("alert").count(), await body.innerText()); await page.waitForTimeout(700); };
  /** Does whatever a printer asks for, until it is at that. */
  const follow = async (name, until, before = 0) => {
    let last = "";
    for (let k = 0; k < 900 && !await card(name).getByText(until).count(); k += 1) {
      const main = sheet.locator("button.main"), mine = card(name).getByRole("button", { name: /^(Change the filament|Change it|Say what is in it)$/ });
      if (await main.count() && await main.first().isEnabled().catch(() => false)) await main.first().click({ timeout: 2000 }).catch(() => {});
      else if (await mine.count()) await mine.first().click({ timeout: 2000 }).catch(() => {});
      await page.waitForTimeout(300);
      if (process.env.TELL) { const now = (await card(name).innerText().catch(() => "")).replace(/\s+/g, " ").slice(0, 150); if (now !== last) console.log("   ", last = now); }
    }
    await card(name).getByText(until).waitFor({ timeout: 5000 });
  };
  await card("Ida").waitFor({ timeout: 30000 });
  // What the slicer makes is kept, to look at.
  await app.locator("body").evaluate(() => { const send = putFile; globalThis.made = []; putFile = (name, data, ...more) => { made.push(new TextDecoder().decode(data)); return send(name, data, ...more); }; });
  const gcode = async () => { const all = await app.locator("body").evaluate(() => made.splice(0)); if (process.env.TELL) all.forEach((text, i) => writeFileSync(`/tmp/made-${Date.now()}-${i}.gcode`, text)); return all; };

  if (!process.env.LATER) {
  // A model for each print head.
  await open(model("lid.stl", 14, 12, 1.4), model("base.stl", 16, 14, 1));
  await prep.getByText("2 models").waitFor();
  await picture("two-models");
  await only("Ida");
  await tap(group("Colour"), "Several");
  await picture("to-choose");
  await tap(tools, "red PLA");
  await picture("one-is-red");
  await tap(prep.locator("#prep-actions"), "Done");
  await group("Colours").waitFor({ timeout: 20000 });
  check(await group("Colours").getByRole("button").count() === 2, "it says which there are");
  await picture("both");
  await slice();
  await picture("sliced");
  const grams = [...(await body.innerText()).matchAll(/([\d.]+) g of/g)].map((m) => Number(m[1]));
  check(grams.length === 2 && grams.every((g) => g > 0.1), `it says how much of each (${grams})`);
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  const [text] = await gcode();

  await tap(card("Ida"), "It is empty");
  await follow("Ida", /is done/);
  const ida = await bed(0);
  check(!ida.bad && ida.second > 90 && ida.fed > 90, `both heads have printed (${ida.fed} and ${ida.second} mm)`);
  step("each of two models is printed by the head that has its colour");
  await tap(card("Ida"), "It came out well");
  }

  // One model, with something painted on it. The filaments that are loaded come first now.
  await open(model("sign.stl", 40, 40, 1));
  await only("Cora");
  await tap(group("Colour"), "Several");
  await tap(tools, "blue PLA");
  await tap(tools, "Brush");
  await page.waitForTimeout(700);
  await tap(tools, "white PLA");
  const canvas = await slicer.locator("#prep-view").boundingBox(), y = canvas.y + canvas.height * 0.3;
  const stroke = async (from, to) => { await page.mouse.move(...from); await page.mouse.down(); await page.mouse.move(...to, { steps: 12 }); await page.mouse.up(); };
  await stroke([170, y + 60], [230, y + 60]);
  await tap(tools, "red PLA");
  await stroke([180, y + 95], [215, y + 95]);
  await page.waitForTimeout(500);
  await picture("painted");
  await tap(prep.locator("#prep-actions"), "Done");
  check(await group("Colours").getByRole("button").count() === 3, "all three are used");
  await slice();
  await picture("painted-layers");
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  const [painted] = await gcode();
  check(/^M109[^]*\nT0\n[^]*\nG1 /m.test(painted) && ["T0", "T1", "T2"].every((t) => painted.includes(`\n${t}\n`)) && painted.endsWith(";filament_colour = #2f6fc4;#ffffff;#c8372d\n"), painted.slice(-200));
  await tap(card("Cora"), "It is empty");
  await picture("for-the-changer");
  await follow("Cora", /is done/);
  check(!(await bed(1)).bad, "no pulse is too short");
  step("a model that is painted with a brush is printed with a changer");
  await tap(card("Cora"), "It came out well");

  // With one place for filament somebody changes it, and is told so before.
  await open(model("tag.stl", 12, 12, 1), model("ring.stl", 10, 10, 1));
  await only("Ada");
  await tap(group("Colour"), "Several");
  await tap(tools, "green PLA");
  await tap(prep.locator("#prep-actions"), "Done");
  await prep.getByText("The printer stops for each change").waitFor();
  await picture("by-hand");
  await slice();
  await prep.getByText(/You change the filament \d+ times?: it stops and asks/).waitFor();
  await picture("by-hand-sliced");
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  await tap(card("Ada"), "It is empty");
  await card("Ada").getByText("needs it").waitFor({ timeout: 20000 });
  check(!await app.getByText("more filaments than a printer here has room for").count(), "nobody is asked once more");
  await follow("Ada", /Now \S+ PLA/);
  await picture("the-next-by-hand");
  step("with one place for filament somebody changes it, and knew that before");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  await picture("failure").catch(() => {});
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
