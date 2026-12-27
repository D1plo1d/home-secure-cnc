// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers with a device each, one queue: three simulated devices, put in a group
// from the app of one, and all of them used through that one.
//
//   node tools/shop-sim/farm.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, file, fillIn, picture as shoot, start, step, visit } from "./harness.mjs";
import { zip } from "../assembly/pack.mjs";

let browser, page, app, failed = false;
const running = [];
const picture = (name) => shoot(page, name);
const button = (name) => app.getByRole("button", { name });
const card = (name) => app.locator("#stations .card", { hasText: name }).first();
const pack = (name) => app.locator(".package", { hasText: name }).first();
const shop = () => app.locator("body").evaluate(() => shop);
const its = (name) => app.locator("body").evaluate((_, name) => [...states.values()].map((s) => s.state).find((s) => s.stations[0].name === name), name);
const boot = (called, port = 0, slicer = "") => start(port, [], called, { SHOP_MACHINES: called, SHOP_MOST: "1", SHOP_SPEED: "15", SHOP_SLICER: slicer });
async function until(what, test, seconds = 60) {
  for (let i = 0; i < seconds * 4; i += 1) { if (await test()) return; await page.waitForTimeout(250); }
  throw new Error(`never: ${what}; ${JSON.stringify((await shop()).stations.map((s) => [s.name, s.work, s.live.state]))}`);
}
/** Something square, some minutes long. */
function print(name, layers) {
  let text = "; filament_type = PLA\n; layer_height = 0.2\n; nozzle_diameter = 0.4\nG28\nM83\nM140 S50\nM109 S200\n";
  for (let i = 0; i < layers; i += 1) text += `G1 Z${(0.2 * (i + 1)).toFixed(2)} F600\nG1 X60 Y60 F9000\n;TYPE:WALL-OUTER\nG1 X100 E2 F2400\nG1 Y100 E2\nG1 X60 E2\nG1 Y60 E2\n${"; a comment that makes the file longer\n".repeat(30)}`;
  return file(`${name}.gcode`, `${text}G1 Z60\n`);
}
async function send(what) {
  await app.locator("#files").setInputFiles(what);
  await button(/^Make \d+ part/).click({ timeout: 30000 });
}

try {
  for (const called of ["ada", "bo", "router"]) running.push(await boot(called, 0, called === "ada" ? "" : "none"));
  const [first] = running, origin = `http://localhost:${first.manifest.control_port}`;
  ({ browser, page, app } = await visit(first, () => { failed = true; }));
  const link = ({ manifest }) => `${origin}/?room=${encodeURIComponent(`http://127.0.0.1:${manifest.control_port}`)}&at=127.0.0.1:${manifest.udp_port}#${manifest.pairing}`;
  for (const [i, name] of [[1, "bench"], [2, "shed"]]) {
    await page.goto(link(running[i]));
    await page.click("#unlock");
    await fillIn(page, name);
    await app.locator("#stations .card").first().waitFor({ timeout: 30000 });
  }
  await page.goto(origin + `/?room=${encodeURIComponent(origin)}`);
  await page.click("#unlock");
  await page.locator(".devices li .open", { hasText: "workshop" }).click();
  await card("Ada").waitFor({ timeout: 30000 });
  check(await app.locator("#stations .card").count() === 1, "it is on its own");
  await button("Share the queue with another printer").click();
  for (const name of ["bench", "shed"]) {
    await page.getByRole("switch", { name: `Work together with ${name}` }).click();
    await page.getByText(`${name} and workshop work together now.`).waitFor({ timeout: 40000 });
  }
  await picture("choose");
  await page.click("#done");
  await card("Bo").waitFor({ timeout: 60000 });
  await card("Router").waitFor({ timeout: 60000 });
  await picture("together");
  step("two more devices join the queue from the app of the first, and their machines are there");

  // Everything about them is done from here.
  for (const name of ["Ada", "Bo"]) {
    await card(name).getByRole("button", { name: "It is empty" }).click();
    await card(name).getByRole("button", { name: /More about/ }).click();
    const sheet = app.locator("#sheet");
    await sheet.getByRole("button", { name: "Change", exact: true }).click();
    const white = sheet.getByRole("button", { name: "white", exact: true });
    if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
    await sheet.getByRole("button", { name: "1 kg", exact: true }).click();
    await sheet.getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText("white PLA").waitFor({ timeout: 20000 });
  }
  await until("Bo has the slicer from Ada", async () => (await its("Bo")).pack.here, 60);
  // What mills, and what reads STEP files, come the same way: whoever has a card keeps them for all.
  await until("the router has them all", async () => { const { pack, mills, reads } = await its("Router"); return pack?.here && mills?.here && reads?.here; }, 240);
  step("a printer without a slicer gets it from another, and the router the one that it cuts with");
  await send(print("tile", 60));
  await pack("tile").getByRole("button", { name: /More about/ }).click();
  for (let i = 0; i < 3; i += 1) await app.locator("#sheet").getByRole("button", { name: "More", exact: true }).first().click();
  await app.locator("#sheet").getByRole("button", { name: "Done" }).click();
  await until("both print", async () => (await shop()).stations.slice(0, 2).every((s) => s.work.is === "making"));
  await card("Bo").getByText("Printing").waitFor({ timeout: 90000 });
  await card("Ada").getByText("Printing").waitFor({ timeout: 90000 });
  await page.waitForTimeout(1500);
  await picture("printing");
  const [, bo] = (await shop()).stations;
  check(bo.work.name === "tile" && bo.work.home, "what Bo makes is Ada's");
  step("what is added on one printer is printed by both, and seen from one app");

  await card("Bo").getByRole("button", { name: "Pause" }).click();
  await card("Bo").getByText("Paused").waitFor({ timeout: 30000 });
  await card("Bo").getByRole("button", { name: "Carry on" }).click();
  await card("Bo").getByText("Paused").waitFor({ state: "detached", timeout: 30000 });
  step("another device's printer is paused and goes on");

  // Bo's device goes, in the middle of a print, and comes back.
  const port = running[1].manifest.control_port;
  running[1].device.kill();
  await new Promise((r) => running[1].device.once("exit", r));
  await app.getByText("Bo cannot be reached").waitFor({ timeout: 60000 });
  await pack("tile").getByText("Bo had begun on it").waitFor({ timeout: 20000 });
  await picture("gone");
  running[1] = await boot("bo", port, "none");
  // The part is still Bo's, and it can go on with it. (How high it is shown to be does not
  // matter here: tools/shop-sim/power.mjs.)
  await card("Bo").getByText("Go on with tile?").waitFor({ timeout: 90000 });
  for (const name of ["Go on", "It drags", "Carry on"]) await card("Bo").getByRole("button", { name, exact: true }).click({ timeout: 120000 });
  await until("Bo prints again", async () => (await shop()).stations.find((s) => s.name === "Bo")?.work.is === "making");
  check((await its("Bo")).pack.here, "the slicer is on Bo's card still");
  step("a device that goes away is said to be, and one that comes back goes on");

  // All of them, each once.
  for (let i = 0; i < 1200; i += 1) {
    const all = await shop();
    if (all.packages[0].made) break;
    for (const name of ["Ada", "Bo"]) {
      const good = card(name).getByRole("button", { name: "It came out well" });
      if (await good.count()) await good.click({ timeout: 10000 }).catch(() => {});
    }
    await page.waitForTimeout(250);
  }
  const done = (await shop()).packages[0];
  check(done.made && done.parts[0].made === 4 && done.parts[0].making === 0, `four are made (${done.copies} asked for: ${JSON.stringify(done.parts[0])})`);
  step("four are ordered, and four are made");

  // Ada's roll goes to Bo, whose device has never heard of it.
  {
    const sheet = app.locator("#sheet"), tap = (name) => sheet.getByRole("button", { name, exact: true }).click({ timeout: 90000 });
    const change = async (name) => { await card(name).getByRole("button", { name: /More about/ }).click(); await tap("Change"); };
    const { id, left } = (await shop()).stations[0].roll;
    check(left < 335000 && left > 330000, `what Ada printed is counted (${left} mm left)`);
    await change("Ada");
    await tap("Only take out the white PLA");
    check((await sheet.locator(".tag.large").innerText({ timeout: 90000 })).trim() === id, "it has its name written on it");
    await tap("Done");
    await card("Ada").getByText("nothing loaded").waitFor({ timeout: 20000 });
    await change("Bo");
    await sheet.locator("#roll-id").fill(id);
    await sheet.getByRole("button", { name: `Load ${id}` }).waitFor({ timeout: 20000 });
    await tap("It is in there already");
    await until("Bo has Ada's roll", async () => (await its("Bo")).stations[0].roll?.id === id);
    const now = (await its("Bo")).stations[0].roll.left;
    check(now > left && now < left + 300, `with what was left on it (${now} mm)`);
    await card("Bo").getByRole("button", { name: /More about/ }).click();
    await sheet.getByRole("button", { name: /^Rolls of filament/ }).click();
    await sheet.locator(".roll", { hasText: id }).waitFor();
    check(await sheet.locator(".roll", { hasText: id }).count() === 1, "and it is known once");
    await tap("Done");
    await change("Ada");
    // Still chosen from before.
    await sheet.getByRole("button", { name: "white", exact: true, pressed: true }).waitFor();
    await tap("It is in there already");
    await card("Ada").getByText("white PLA").waitFor({ timeout: 20000 });
  }
  step("a roll that moves to another device's printer is known there by its name");

  // An assembly that waits for a filament that is on neither.
  const wedge = Buffer.alloc(84 + 50 * 4);
  wedge.writeUInt32LE(4, 80);
  [[[0, 0, 0], [0, 15, 0], [20, 0, 0]], [[0, 0, 0], [20, 0, 0], [0, 0, 8]], [[0, 0, 0], [0, 0, 8], [0, 15, 0]], [[20, 0, 0], [0, 15, 0], [0, 0, 8]]].forEach((t, k) => t.flat().forEach((v, n) => wedge.writeFloatLE(v, 84 + 50 * k + 12 + 4 * n)));
  const stop = { assembly: "1.0", name: "Door stop", materials: { soft: { flexible: true } }, parts: { wedge: { name: "Wedge", file: "wedge.stl", material: "soft" } }, steps: [{ say: "Push it under the door.", add: [{ part: "wedge" }] }] };
  await app.locator("#files").setInputFiles([{ name: "stop.assembly", mimeType: "application/zip", buffer: zip([["assembly.json", Buffer.from(JSON.stringify(stop))], ["wedge.stl", wedge]]) }]);
  await app.locator("#kit").getByRole("switch", { name: "Ask for filament that is not on" }).click({ timeout: 30000 });
  await app.locator("#kit").getByRole("button", { name: "Make 1 part" }).click();
  await pack("Door stop").getByText("Waits until").waitFor({ timeout: 120000 });

  // From Bo's own app the queue is the same.
  await page.goto(origin + `/?room=${encodeURIComponent(origin)}`);
  await page.click("#unlock");
  await page.locator(".devices li .open", { hasText: "bench" }).click();
  await card("Bo").waitFor({ timeout: 30000 });
  await card("Ada").waitFor({ timeout: 30000 });
  await pack("tile").getByText("All made").waitFor({ timeout: 20000 });
  await picture("from-another");
  await pack("Door stop").getByRole("button", { name: "Instructions" }).click({ timeout: 30000 });
  await app.locator("#book").getByRole("button", { name: "Next" }).click({ timeout: 60000 });
  await app.locator("#book").getByText("0 of 1 made").waitFor();
  await app.locator("#book").getByRole("button", { name: "Close" }).click();
  await pack("Door stop").getByRole("button", { name: /More about/ }).click();
  await app.locator("#sheet").getByRole("button", { name: /^Remove/ }).first().click();
  step("the queue is the same from another printer's app, with the instructions of an assembly");

  // What is added on Bo's device does not need it any more.
  await until("both are free", async () => (await shop()).stations.filter((s) => s.work.is === "clear").length === 2);
  await send(print("hook", 60));
  await pack("hook").getByRole("button", { name: /More about/ }).click();
  await app.locator("#sheet").getByRole("button", { name: "More", exact: true }).first().click();
  await app.locator("#sheet").getByRole("button", { name: "Done" }).click();
  await until("both print again", async () => (await shop()).stations.filter((s) => s.work.is === "making").length === 2, 90);
  await page.goto(origin + `/?room=${encodeURIComponent(origin)}`);
  await page.click("#unlock");
  await page.locator(".devices li .open", { hasText: "workshop" }).click();
  await pack("hook").waitFor({ timeout: 30000 });
  const kill = async (one) => { one.device.kill(); await new Promise((r) => one.device.once("exit", r)); };
  await kill(running[1]);
  await app.getByText("Bo cannot be reached").waitFor({ timeout: 60000 });
  await pack("hook").getByRole("button", { name: "It is not being made" }).click({ timeout: 30000 });
  await card("Ada").getByRole("button", { name: "It came out well" }).click({ timeout: 240000 });
  await until("Ada prints the other", async () => {
    const all = await shop(), hook = all.packages.find((p) => p.name === "hook");
    return all.stations[0].work.is === "making" && hook.parts[0].made === 1 && hook.parts[0].making === 1;
  });
  step("the rest of the queue goes on without the device that it was added on");

  // One of three is not enough to go by.
  await kill(running[2]);
  await app.getByText("Nothing new is started from the shared queue").waitFor({ timeout: 90000 });
  await card("Ada").getByRole("button", { name: "It came out well" }).click({ timeout: 240000 });
  await send(print("cup", 20));
  await until("Ada prints what is its own", async () => (await shop()).stations[0].work.name === "cup");
  await pack("cup").getByText("The others do not know of it yet.").waitFor({ timeout: 20000 });
  await picture("apart");
  await app.getByRole("button", { name: "Go on without them" }).click({ timeout: 100000 });
  await page.getByRole("button", { name: /^Go on without/ }).waitFor({ timeout: 30000 });
  await page.waitForTimeout(1000);
  await picture("apart-page");
  step("cut off, it says so, makes only what is its own, and shows how to go on");

  // What it looks like when firmware is too far apart: `crates/hs-shop/tests/group.rs` has how
  // a printer finds that out.
  const [newer, older] = await app.locator("body").evaluate(() => ["newer", "older"].map((apart) => {
    const own = { ...shop, group: { me: "a0".repeat(8), decides: true, others: [{ id: "b0".repeat(8), up: false, linked: true, apart, names: ["Zed"] }] } };
    return together(own).gone.map((one) => [one.name, one.apart].join()).concat(((was) => { shop = together(own); draw(); shop = was; return document.body.innerText.match(/Zed .*/)?.[0]; })(shop));
  }));
  check(newer[1].startsWith("Zed has newer software, and this printer cannot talk to it. Update this printer."), String(newer));
  check(older[1].startsWith("Zed has older software, and this printer cannot talk to it. Update Zed."), String(older));
  step("printers whose software is too far apart are said to be, and which one to update");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  for (const one of running) console.log(one.said().split("\n").filter((l) => !/light:|arrived intact|saved/.test(l)).slice(-3).join("\n"));
  try { await picture("failed"); } catch {}
} finally {
  await browser?.close();
  running.forEach((one) => one.device.kill());
}
process.exit(failed ? 1 : 0);
