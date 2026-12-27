// SPDX-License-Identifier: AGPL-3.0-or-later
//
// An assembly in a real Chrome: a person opens one, looks at how it is built, has two of it made
// on two printers and a laser cutter, and each print says which of the two it belongs to.
//
//   node tools/shop-sim/assembly.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, picture as shoot, pictures, start, step, visit } from "./harness.mjs";
import { zip } from "../assembly/pack.mjs";
import { readFileSync } from "node:fs";
import { join } from "node:path";

/** A plate of so many mm, as a binary STL. */
function plate(w, d, h) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].flatMap(([a, b, c, e]) => [[a, b, c], [a, c, e]]);
  const out = Buffer.alloc(84 + 50 * sides.length);
  out.writeUInt32LE(sides.length, 80);
  sides.forEach((t, k) => t.flatMap(p).forEach((v, n) => out.writeFloatLE(v, 84 + 50 * k + 12 + 4 * n)));
  return out;
}
const sheet = `<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><rect width="40" height="20" fill="none" stroke="#f00" stroke-width=".1"/><circle cx="10" cy="10" r="4" fill="none" stroke="#f00" stroke-width=".1"/></svg>`;
/** Something small enough to be made while somebody waits. */
const lamp = zip([["assembly.json", Buffer.from(JSON.stringify({
  assembly: "1.0", name: "Lamp", materials: { dark: { kind: ["PETG", "PLA"], colour: "black" }, red: { kind: "PLA", colour: "red" }, card: { sheet: "Card", thick: 1 } },
  parts: { foot: { name: "Foot", file: "foot.stl", material: "dark", count: 2 }, arm: { name: "Arm", file: "arm.stl", material: "red" }, shade: { name: "Shade", file: "shade.svg", material: "card", count: 2 } },
  steps: [{ say: "Lay the feet down.", add: [{ part: "foot" }, { part: "foot", at: [30, 0, 0] }] }, { say: "Put the arm on.", add: [{ part: "arm", at: [0, 0, 1] }] }, { add: [{ part: "shade", at: [0, 0, 2] }, { part: "shade", at: [0, 0, 5] }] }],
}))], ["foot.stl", plate(12, 10, 0.6)], ["arm.stl", plate(14, 8, 0.6)], ["shade.svg", Buffer.from(sheet)]]);

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
try {
  running = await start(0, [], "", { SHOP_MACHINES: "ada,bo,laser", SHOP_SPEED: process.env.SHOP_SPEED || "10" });
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const card = (name) => app.locator("#stations .card", { hasText: name }).first(), kit = app.locator("#kit"), book = app.locator("#book"), over = app.locator("#sheet"), queue = app.locator(".package");
  const inner = () => page.frames().find((f) => f.parentFrame() === page.mainFrame()), packages = () => inner().evaluate(() => shop.packages);
  const load = async (name, colour) => {
    await card(name).getByRole("button", { name: "It is empty" }).click();
    await card(name).getByRole("button", { name: /More about/ }).click();
    await over.getByRole("button", { name: "Change" }).click();
    await over.getByRole("button", { name: colour }).click();
    await over.getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText(`${colour} PLA`).waitFor();
  };
  const open = (name, buffer) => app.locator("#files").setInputFiles([{ name, mimeType: "application/octet-stream", buffer }]);
  await load("Ada", "black");

  // ---- the example: what it is, and how it is built

  await open("broken.assembly", Buffer.from("not an assembly"));
  await app.getByText("broken.assembly: The file is damaged, or is no assembly").waitFor({ timeout: 20000 });
  await open("pen-box.assembly", readFileSync(join(import.meta.dirname, "../../examples/pen-box.assembly")));
  await kit.waitFor({ timeout: 20000 });
  await kit.getByText("On Ada now").waitFor();
  check(await kit.getByText("On no printer").count() === 2, "what is on no printer is said");
  await kit.getByText("You are asked how strong and how fast Laser cuts it").waitFor();
  await kit.getByText("Screw, M3 × 16").waitFor();
  await kit.locator("canvas[data-drawn]").waitFor();
  await picture("opened");
  // Opened again, or in a window of another size, it is there once and not stretched.
  await open("pen-box.assembly", readFileSync(join(import.meta.dirname, "../../examples/pen-box.assembly")));
  await page.setViewportSize({ width: 700, height: 844 });
  await app.locator("body").evaluate(async () => { for (let n = 0; n < 40; n += 1) { const c = document.querySelector("#kit .look canvas"); if (document.querySelectorAll("#kit").length === 1 && c.dataset.drawn && Math.abs(c.width / c.height - c.clientWidth / c.clientHeight) < 0.02) return; await new Promise((ok) => { setTimeout(ok, 100); }); } throw new Error("the drawing is stretched"); });
  await page.setViewportSize({ width: 390, height: 844 });
  await kit.getByRole("button", { name: "Look at the instructions" }).click();
  /** What there is on a drawing: how much of it is ink, how much is a colour, and up to where. */
  const drawn = () => book.locator(".scene canvas").evaluate((canvas) => {
    const { width: w, height: h } = canvas, { data } = canvas.getContext("2d").getImageData(0, 0, w, h), out = { ink: 0, colour: 0, top: h };
    for (let k = 0; k < data.length; k += 4) { if (data[k + 3] < 128) continue; const most = Math.max(data[k], data[k + 1], data[k + 2]), least = Math.min(data[k], data[k + 1], data[k + 2]); if (most < 90) out.ink += 1; if (most - least > 25) { out.colour += 1; out.top = Math.min(out.top, Math.floor(k / 4 / w)); } }
    return { ink: out.ink / w / h, colour: out.colour / w / h, top: out.top / h };
  });
  const scene = async () => { await book.locator(".scene canvas[data-drawn]").waitFor({ timeout: 20000 }); return drawn(); };
  const whole = await scene();
  check(whole.ink > 0.004 && whole.colour > 0.05, `the whole of it is drawn: ${JSON.stringify(whole)}`);
  const next = () => book.getByRole("button", { name: "Next" }).click();
  await next();
  await book.getByText("From the shop").waitFor();
  await next();
  await book.getByText("Stand a post on each corner").waitFor();
  const first = await scene();
  await picture("step-1");
  await next(); await next();
  await book.locator(".number", { hasText: "3" }).waitFor();
  const apart = await scene();
  await picture("step-3");
  await book.locator(".scene canvas").click();
  await book.locator('.scene canvas[data-together="true"]').waitFor();
  await page.waitForTimeout(1200);
  const together = await drawn();
  check(apart.top < together.top - 0.08, `the sides go down into the posts: ${apart.top}, ${together.top}`);
  check(first.colour > 0.01 && first.ink > 0.004, "the first step is drawn too");
  // Turned round it is another picture.
  const box = await book.locator(".scene canvas").boundingBox();
  await page.mouse.move(box.x + 200, box.y + 150); await page.mouse.down(); await page.mouse.move(box.x + 90, box.y + 190, { steps: 6 }); await page.mouse.up();
  await page.waitForTimeout(300);
  await picture("step-3-turned");
  check(Math.abs((await drawn()).colour - together.colour) > 0.002, "it can be turned");
  await next(); await book.getByRole("button", { name: "Done" }).click();
  await book.waitFor({ state: "detached" });
  await kit.getByRole("button", { name: "Cancel" }).click();
  await kit.waitFor({ state: "detached" });
  step("an assembly says what it is made of and what of that is here, and how it is built, step by step");

  // ---- two lamps

  await open("lamp.assembly", lamp);
  await kit.waitFor();
  await kit.getByText("On Ada now").waitFor();
  // Red is on nothing. First nobody is to be asked for it.
  const asks = kit.getByRole("switch", { name: "Ask for filament that is not on" });
  check(await asks.getAttribute("aria-checked") === "true", "it asks if something is on no printer");
  await asks.click();
  await kit.getByText("these parts wait until somebody puts it on").waitFor();
  await kit.getByRole("button", { name: "More" }).click();
  await kit.getByRole("button", { name: "Make 2 · 10 parts" }).click();
  const cut = app.frameLocator("#cutter").locator("#cut");
  await cut.getByText("Laser has not cut this yet").waitFor({ timeout: 30000 });
  await cut.getByRole("button", { name: "Go on" }).click();
  await cut.getByText("The power is from 1 to 100%").waitFor();
  await cut.locator("#cut-cut-0").fill("60"); await cut.locator("#cut-cut-1").fill("40"); await cut.locator("#cut-kerf").fill("0,4");
  await picture("laser-asks");
  await cut.getByRole("button", { name: "Go on" }).click();
  await kit.waitFor({ state: "detached", timeout: 120000 });
  await app.getByText("Lamp is in the queue").waitFor();
  await queue.getByText("0 of 2 complete · 0 of 10 parts").waitFor();
  await picture("queued");
  const [pack] = await packages(), files = await inner().evaluate(() => shop.files);
  const holds = pack.parts.map((p) => [p.copies, ...p.pieces.map((x) => `${x.count} ${x.part}`)].join(" × "));
  check(JSON.stringify(holds.sort()) === JSON.stringify(["1 × 1 arm", "1 × 2 shade", "2 × 1 foot"]), `what each print is: ${holds}`);
  const foot = pack.parts.find((p) => p.name === "Foot"), arm = pack.parts.find((p) => p.name === "Arm"), shade = pack.parts.find((p) => p.name === "Shade");
  check(foot.files.length === 1 && files.find((f) => f.id === foot.files[0]).needs.material.kind === "PLA", "black PLA is on, so it is sliced for that and not for PETG");
  check(arm.files.length === 2 && arm.fit === "wait" && arm.wish.asLoaded, `red is sliced for both printers, and waits: ${arm.fit}`);
  await queue.getByText("Waits until").waitFor();
  check(files.find((f) => f.id === shade.files[0]).needs.sheet === "Card, 1 mm", "the laser's file says which sheet");
  step("both slicers make its G-code at once, each part for the machines that have what it takes, and it is one thing in the queue");

  // What is asked for goes to a printer that gets it, and any time somebody may be asked after all.
  await queue.getByRole("button", { name: "Have one ask for it" }).click();
  await card("Bo").getByRole("button", { name: "It is empty" }).click();
  await card("Bo").getByRole("button", { name: "Change the filament" }).waitFor({ timeout: 10000 });
  await card("Bo").getByText("Load").first().waitFor();
  await picture("asks-for-red");
  await card("Bo").getByRole("button", { name: /More about/ }).click();
  await over.getByRole("button", { name: "Change", exact: true }).click();
  await over.getByRole("button", { name: "red" }).click();
  await over.getByRole("button", { name: "It is in there already" }).click();

  // The laser waits for a person, who hears which sheet to lay in.
  await card("Laser").getByRole("button", { name: "It is empty" }).click();
  await card("Laser").getByRole("button", { name: "Home" }).click();
  await card("Laser").getByText("Lay the sheet in: Card, 1 mm").waitFor({ timeout: 30000 });
  await picture("laser-set-up");
  await card("Laser").getByRole("button", { name: "Start cutting" }).click();
  await card("Laser").getByRole("button", { name: "I am next to it: start" }).click();
  await card("Laser").getByText("Take it off the table and put it with Lamp no. 1 of 2").waitFor({ timeout: 120000 });
  const lines = (await (await fetch(`http://localhost:${port}/bed/2`)).json()).lines, zero = (await inner().evaluate(() => shop.stations[2].live.zero));
  const cuts = Array.from({ length: lines.length / 5 }, (_, k) => lines.slice(5 * k, 5 * k + 4).map((v, i) => v - zero[i % 2]));
  const xs = cuts.flatMap((l) => [l[0], l[2]]), ys = cuts.flatMap((l) => [l[1], l[3]]), near = (v, want, what) => check(Math.abs(v - want) < 0.25, `${what}: ${v}, not ${want}`);
  // Two of 40 by 20 mm, one behind the other or side by side, 2.4 mm apart and from the edge, with the beam 0.2 mm outside of them.
  near(Math.min(...xs), 2.2, "its left"); near(Math.min(...ys), 2.2, "its front");
  const size = [Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)].map((v) => v - 0.4);
  check([[82.4, 20], [40, 42.4], [42.4, 40], [20, 82.4], [62.4, 40], [40, 62.4]].some(([w, d]) => Math.abs(size[0] - w) < 0.3 && Math.abs(size[1] - d) < 0.3), `both are on the sheet, as large as they were drawn: ${size}`);
  await card("Laser").getByRole("button", { name: "It came out well" }).click();
  step("the laser cuts both shades out of one sheet, as large as they were drawn, and says which lamp they are for");

  // ---- each print knows which lamp it is for

  const heard = { Ada: [], Bo: [], Laser: [1] };
  let scrapped = false;
  for (let n = 0; n < 2400; n += 1) {
    for (const name of ["Ada", "Bo"]) {
      const text = await card(name).textContent(), which = /put it with Lamp no\. (\d) of 2/.exec(text)?.[1];
      if (!which) continue;
      heard[name].push(+which);
      if (heard.Ada.length === 1 && name === "Ada") await picture("done");
      await card(name).getByRole("button", { name: "It came out well" }).click();
      await card(name).getByText("How did it come out").waitFor({ state: "detached" });
    }
    const [now] = await packages(), at = (p) => now.parts.find((x) => x.name === p);
    if (!scrapped && at("Foot").sets[0] === 2 && at("Arm").sets[0] === 1) {
      // The first is whole, and somebody breaks one of its feet.
      check(at("Shade").sets[0] === 1 && now.whole === 1, "one lamp is whole");
      await queue.getByRole("button", { name: "No. 1: all made" }).click();
      await over.getByText("All of it is made").waitFor();
      await picture("first-is-whole");
      await over.locator(".row", { hasText: "Foot" }).getByRole("button", { name: "It is no good" }).click();
      await over.locator(".row", { hasText: "Foot" }).getByRole("button", { name: "Yes, make another" }).click();
      await over.getByText("4 of 5 parts made").waitFor();
      await over.getByRole("button", { name: "Instructions" }).click();
      await book.getByText("no. 1 of 2").waitFor({ timeout: 20000 });
      await next();
      await book.locator(".thing", { hasText: "Foot" }).getByText(/1 of 2 made/).waitFor();
      check(await book.locator(".thing", { hasText: "Arm" }).locator("em").textContent() === "made", "the instructions know what is there");
      await picture("what-is-there");
      await book.getByRole("button", { name: "Close" }).click();
      await over.getByRole("button", { name: "Done" }).click().catch(() => {});
      scrapped = true;
    }
    if (at("Foot").made === 4 && at("Arm").made === 2 && scrapped) break;
    await page.waitForTimeout(250);
  }
  const [end] = await packages();
  check(JSON.stringify(end.parts.find((p) => p.name === "Foot").sets) === "[2,2]", `each has its feet: ${JSON.stringify(end.parts.map((p) => [p.name, p.sets]))}`);
  heard.Ada.sort(); heard.Bo.sort();
  check(`${heard.Ada}` === "1,1,1,2,2" && `${heard.Bo}` === "1,2", `and each print said for which: ${JSON.stringify(heard)}`);
  step("every print says which of the two it belongs to, and a broken one is made again for the one that lacks it");

  // One more, in another colour, and without what the laser would cut.
  await card("Laser").getByText("Lay the sheet in: Card, 1 mm").waitFor({ timeout: 20000 });
  await open("lamp.assembly", lamp);
  await kit.waitFor();
  await kit.getByRole("button", { name: "Change" }).first().click();
  await kit.getByRole("button", { name: "red PLA" }).click();
  await kit.getByRole("switch", { name: "Several parts on a bed" }).click();
  await kit.getByText("On Bo now").first().waitFor();
  await picture("changed");
  await kit.getByRole("button", { name: "Make 5 parts" }).click();
  await cut.getByRole("button", { name: "Leave these parts out" }).click({ timeout: 30000 });
  await kit.waitFor({ state: "detached", timeout: 120000 });
  await queue.nth(1).waitFor();
  const again = (await packages()).at(-1), beds = again.parts.map((p) => p.pieces.map((x) => `${x.count} ${x.part}`).join(" and "));
  check(beds.sort().join() === "1 arm,2 foot", `parts of one material share a bed: ${beds}`);
  check(again.parts.find((p) => p.pieces[0].part === "foot").wish.any[0].colour === "#c8372d", "in the colour that somebody chose");
  step("colours can be changed, parts can share a bed, and what the laser would make can be left out");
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
