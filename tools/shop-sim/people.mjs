// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Somebody else uses the printers, and what they may there is what their role says
// (crates/hs-shop/src/access.rs): two people, each with a browser of their own.
//
//   node tools/shop-sim/people.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, file, picture, start, step, visit } from "./harness.mjs";

let ann, sam, failed = false;
const people_ = {};
const without = (app) => app.locator("#may").evaluate((style) => style.textContent, null, { timeout: 5000 });
try {
  const running = await start(0, [], "", { SHOP_MACHINES: "ada", SHOP_SPEED: "15", SHOP_CAMERA: "1280x720x15" });
  ann = await visit(running, () => { failed = true; });
  const origin = `http://localhost:${running.manifest.control_port}`;
  const people = async () => {
    await ann.page.goto(`${origin}/?room=${encodeURIComponent(origin)}`);
    await ann.page.click("#unlock");
    await ann.page.click("#settings");
    await ann.page.click("#people");
    await ann.page.getByRole("heading", { name: "People" }).waitFor();
  };
  check(await without(ann.app) === "", "its owner is offered everything");

  // She lets Sam in.
  await people();
  await ann.page.click("#add");
  await ann.page.getByRole("button", { name: "Somebody close" }).click();
  await ann.page.fill("#me", "Ann");
  await ann.page.click("#next");
  await ann.page.getByRole("heading", { name: "Have them scan this" }).waitFor({ timeout: 30000 });
  const link = await ann.page.evaluate(() => window.homeSecure.counters.meetLink);
  const browser = ann.browser, context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage(), app = page.frameLocator("#app");
  page.on("pageerror", (e) => { console.log(`    Sam: page exception: ${e.message}`); failed = true; });
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", ctap2Version: "ctap2_1", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true, hasPrf: true } });
  sam = { page, app };
  await page.goto(link);
  await page.click("#passkey");
  await page.waitForSelector("#backupCode");
  await page.check("#savedCode");
  await page.click("#saved");
  await page.fill("#me", "Sam");
  await page.click("#next");
  await ann.page.getByRole("heading", { name: "in?" }).waitFor({ timeout: 30000 });
  await ann.page.click("#yes");
  await page.getByText("You can use Ann's devices now.").first().waitFor({ timeout: 60000 });
  await ann.page.getByText("Sam is in.").first().waitFor({ timeout: 60000 });
  const opens = async () => {
    await page.goto(origin);
    await page.click("#unlock");
    await page.locator(".devices li .open", { hasText: "workshop" }).click();
    await app.locator("#stations .card").first().waitFor({ timeout: 40000 });
  };
  await opens();
  check((await without(app)).includes('"setup"'), "a member is not offered to set it up");
  check(await app.locator("#add").isVisible(), "but to add things");
  await app.locator("#files").setInputFiles(file("ring.gcode", "; filament_type = PLA\n; nozzle_diameter = 0.4\nG28\nM83\nM109 S200\nG1 Z0.2 F600\nG1 X60 Y60 F9000\nG1 X100 E2 F2400\nG1 Z60\n"));
  await app.locator('[data-act="add-done"]:enabled').click();
  await app.locator(".package", { hasText: "ring" }).waitFor();
  await picture(page, "member");
  const says = (what) => app.locator("body").evaluate((_, what) => ask(...what).then(() => "done", (e) => e.message), what);
  const back = ["changePart", { package: 1, part: 1, takeBack: {} }];
  check(await says(back) === "may not", "a member does not take work back, whatever their app says");
  check(await says(["takeAway", { machine: 0 }]) === "may not", "or take the printer away");
  const css = () => without(app);
  check((await css()).includes('"take-back"') && !(await css()).includes('"hold"'), "and is not offered to");
  step("a member adds to the queue, and neither takes work back nor sets printers up");

  // She has members do that as well, and not change the queue.
  await people();
  await ann.page.locator("#roles .row", { hasText: "Members" }).click();
  await ann.page.getByRole("switch", { name: "Take work back from other printers" }).click();
  await ann.page.getByRole("switch", { name: "Change what is in the queue, and its order" }).click();
  await picture(ann.page, "may");
  await ann.page.click("#save");
  await ann.page.getByText("Saved.").first().waitFor({ timeout: 60000 });
  await opens();
  check(await says(back) !== "may not", "now they may");
  check(await says(["changePackage", { package: 1, hold: true }]) === "may not", "and no longer hold things back");
  check(!(await css()).includes('"take-back"') && (await css()).includes('"hold"'), "their app goes by that");
  step("what members may is changed on the People page");

  // Whoever asked for a print watches it, and nothing else there is.
  const big = (name) => file(`${name}.gcode`, `; filament_type = PLA\n; nozzle_diameter = 0.4\nG28\nM83\nM109 S200\n${Array.from({ length: 400 }, (_, i) => `G1 Z${(0.2 * (i + 1)).toFixed(2)} F600\nG1 X60 Y60 F3000\nG1 X100 E2 F600\nG1 Y100 E2\nG1 X60 E2\nG1 Y60 E2\n`).join("")}`);
  await ann.page.goto(`${origin}/?room=${encodeURIComponent(origin)}`);
  await ann.page.click("#unlock");
  await ann.page.locator(".devices li .open", { hasText: "workshop" }).click();
  await ann.app.locator("#stations .card").first().waitFor({ timeout: 40000 });
  await ann.app.locator("#files").setInputFiles(big("vase"));
  await ann.app.locator('[data-act="add-done"]:enabled').click();
  await ann.app.locator(".package", { hasText: "vase" }).locator('[data-act="package"]').first().click();
  await ann.app.getByRole("button", { name: "Let somebody watch" }).click();
  await ann.page.getByRole("heading", { name: "vase" }).waitFor({ timeout: 60000 });
  await picture(ann.page, "let-watch");
  const watch = await ann.page.evaluate(() => window.homeSecure.counters.meetLink);
  await ann.page.click("#back");
  await ann.app.locator("#stations .card").first().waitFor({ state: "visible" });
  const guest = await (await browser.newContext({ viewport: { width: 390, height: 844 } })).newPage(), print = guest.frameLocator("#app");
  guest.on("pageerror", (e) => { console.log(`    guest: page exception: ${e.message}`); failed = true; });
  people_.guest = guest;
  await guest.goto(watch);
  await guest.click("#open");
  await print.getByText("It waits its turn.").waitFor({ timeout: 30000 });
  await picture(guest, "watch-waits");
  const card = ann.app.locator("#stations .card").first(), sheet = ann.app.locator("#sheet");
  await card.getByRole("button", { name: "It is empty" }).click();
  await ann.app.locator("#stations").locator('[data-act="load-wanted"]').first().click();
  await sheet.locator('[data-act="loaded"]').click();
  // The ring that Sam added comes first.
  await card.getByRole("button", { name: "It came out well" }).click({ timeout: 60000 }).catch(() => {});
  await print.getByText("Being printed on").waitFor({ timeout: 60000 });
  await print.locator("canvas").waitFor({ timeout: 20000 });
  await guest.waitForTimeout(1500);
  await picture(guest, "watch");
  const sees = (what) => print.locator("body").evaluate((_, what) => askHere(...what).then((said) => said, (e) => e.message), what);
  const all = JSON.stringify(await sees(["look"]));
  check(!all.includes("ring") && !all.includes("stations"), `a guest learns of nothing else (${all.slice(0, 300)})`);
  for (const what of [["lapses"], ["rolls"], ["passOn", { device: new Uint8Array(8), request: new Uint8Array() }], ["changePackage", { package: 2, remove: {} }], ["command", { machine: 0, stop: {} }], ["readFile", { file: 1, at: 0 }], ["survey", {}]]) {
    check(await sees(what) === "may not", `a guest may not ask for ${what[0]}`);
  }
  step("somebody watches the one print that they were given a link to, and sees nothing else");

  // A code for one more of it.
  await people();
  await ann.page.click("#add");
  await ann.page.getByRole("button", { name: "A code for one thing" }).click();
  await ann.page.selectOption("#deed", { label: "workshop: make one more: vase" });
  await ann.page.getByText("As often as they like").click();
  await picture(ann.page, "code-again");
  await ann.page.getByRole("button", { name: "Make the code" }).click();
  await ann.page.getByText("Code, as often as they like").waitFor({ timeout: 60000 });
  await guest.goto("about:blank");
  await guest.goto(await ann.page.evaluate(() => window.homeSecure.counters.meetLink));
  await guest.click("#do");
  await guest.getByText("Done.").waitFor({ timeout: 30000 });
  await opens();
  check((await app.locator("body").evaluate(() => shop.packages)).find((p) => p.name.startsWith("vase")).copies === 2, "there is one more to make");
  step("a code on the shelf has one more made");
} catch (error) {
  failed = true;
  console.log(`\nFAILED: ${error.message}`);
  for (const [who, one] of [["ann", ann], ["sam", sam], ["guest", people_.guest && { page: people_.guest }]]) if (one) { await picture(one.page, `failed-${who}`); console.log(`  ${who}: ${(await one.page.textContent("body").catch(() => "")).replace(/\s+/g, " ").slice(0, 300)}`); }
}
await ann?.browser.close();
console.log(failed ? "" : "all steps passed");
process.exit(failed ? 1 : 0);
