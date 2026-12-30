// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A Prusa CORE One that the device drives itself, in a real Chrome: each kind of it can be set up
// from the list of printers, and its settings are the ones that the tests of motion-sim use.
//
//   node tools/shop-sim/takeover.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// Whether such a printer then does what it should is for tools/motion-sim/tests: there is no board here.

import { check, dir, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { join } from "node:path";

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, `takeover-${name}`);
try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1", OWN_BOARD: "none" });
  const all = [];
  for (const size of ["CORE One and One+, also Gen 2", "CORE One L and L+"]) {
    for (const [tools, hot] of [["Nothing", "The usual one"], ["Nothing", "The one for 400 °C"], ["MMU3", "The usual one"], ["INDX, 4 tools"], ["INDX, 8 tools"]]) all.push({ size, tools, hot });
  }
  for (const { size, tools, hot } of all) {
    running = await start(0, [], `take${all.findIndex((a) => a.size === size && a.tools === tools && a.hot === hot)}`);
    ({ browser, page, app } = await visit(running, () => { failed = true; }));
    const sheet = app.locator("#sheet"), tap = (name) => sheet.getByRole("button", { name, exact: true }).click();
    await app.getByRole("button", { name: "Set up a printer" }).click();
    await app.locator("#su-find").fill("core one", { timeout: 30000 });
    const large = size.includes("L+");
    if (!large && tools === "Nothing") await picture("list");
    await app.locator(".models").getByRole("button", { name: size, exact: true }).click();
    await tap(tools);
    if (hot) await tap(hot);
    if (!large) await tap("Yes");
    if (tools === "Nothing") await picture(large ? "l" : "one");
    await tap("Add it");
    await sheet.getByRole("heading", { name: "What comes next" }).waitFor({ timeout: 20000 }).catch(async () => { throw new Error(await sheet.innerText()); });
    check((await sheet.innerText()).includes("pull the USB cable") === large, "with the bed of an L one is told to try that it goes off");
    if (large) await picture("next");
    await tap("Done");
    const station = await app.locator("body").evaluate(() => shop.stations[0]);
    const settings = await app.locator("body").evaluate(() => ask("settings", { machine: 0 }));
    const indx = tools.startsWith("INDX"), want = `CORE${large ? "ONEL" : "ONE"}${indx ? `_INDX${tools.match(/\d/)[0]}T` : tools === "MMU3" ? "MMU3" : ""}`;
    check(station.model === want, `it is a ${want} (${station.model})`);
    check(settings.includes("[indx_head]") === indx && settings.includes("[stock_mmu]") === (tools === "MMU3"), "it has what is on it");
    check(/^expansion_joints: 2/m.test(settings) !== large, "a Gen 2 has other joints");
    check(settings.includes("sensor_type: PT1000") === (hot === "The one for 400 °C"), "and the hotend that it has");
    const places = station.spots?.length || 1;
    check(places === (indx ? 8 : tools === "MMU3" ? 5 : 1), `filament comes from as many places as it has (${places})`);
    // Its name can be changed as with any other, and all else stays.
    await app.locator("#stations").getByRole("button", { name: /More about/ }).click();
    await sheet.locator('[data-act="setup"][data-at="details"]').click();
    await app.locator("#pr-name").fill("Ada", { timeout: 20000 });
    const typed = app.locator("#pr-text"), text = await typed.inputValue();
    check(text === settings, "its settings are there as they are");
    await typed.fill(text.replace("uneven_bed: 2", "uneven_bed: two"));
    await tap("Save");
    await sheet.getByRole("alert").waitFor({ timeout: 20000 });
    await typed.fill(text.replace("uneven_bed: 2", "uneven_bed: 3"));
    if (large && tools === "Nothing") await picture("change");
    await tap("Save");
    await app.locator("#stations").getByText("Ada").first().waitFor({ timeout: 20000 });
    const after = await app.locator("body").evaluate(() => ask("settings", { machine: 0 }));
    check(after === text.replace("uneven_bed: 2", "uneven_bed: 3"), "and only what somebody changes there is another");
    await browser.close();
    running.device.kill();
    step(`${want}${hot ? `, ${hot.toLowerCase()}` : ""}`);
  }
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
