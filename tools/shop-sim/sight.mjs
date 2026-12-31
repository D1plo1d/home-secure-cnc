// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A pick and place machine that finds its way by two cameras, in a real Chrome: a webcam plugged into it
// that looks down beside the needle, and Home Secure's own camera that looks up at it. They are chosen
// and set up as a person would do that, and then two boards that lie crooked get their parts, from tapes
// that lie crooked too, while the app is shut.
//
//   node tools/shop-sim/sight.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// What is on the table is not there, but the pictures of it are made and looked at in earnest
// (`tools/motion-sim/src/jig.rs`, `crates/hs-see` of Home Secure). CAMERA_SIM is as in `through.mjs`.

import { answer, check, dir, fillIn, picture as shoot, start, step, tryMotors, visit } from "./harness.mjs";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { createInterface } from "node:readline";

const program = process.env.CAMERA_SIM || fileURLToPath(new URL("../../home-safe/tools/device-sim/target/release/camera-sim", import.meta.url));
const sent = (name, text) => ({ name, mimeType: "application/octet-stream", buffer: Buffer.from(text) });
const picture = (name) => shoot(page, name), wait = (ms) => new Promise((r) => setTimeout(r, ms));
let machine, camera, browser, page, app, failed = false;

const FIDS = [["FID1", 3, 3], ["FID2", 37, 27]], PARTS = [["R1", "10k", "R_0603", 10, 8, 0], ["R2", "10k", "R_0603", 14, 8, 90], ["C1", "100n", "C_0402", 30, 8, 180], ["U1", "NE555", "SOIC", 12, 20, 270]];
const KICAD = `(kicad_pcb (version 20241229) (generator "pcbnew") (gr_rect (start 100 60) (end 140 90) (stroke (width 0.1)) (layer "Edge.Cuts"))
${FIDS.map(([ref, x, y]) => `(footprint "Fiducial:Fiducial_1mm_Mask2mm" (layer "F.Cu") (at ${100 + x} ${90 - y}) (property "Reference" "${ref}") (property "Value" "Fiducial") (attr smd exclude_from_pos_files) (pad "" smd circle (at 0 0) (size 1 1) (layers "F.Cu")))`).join("\n")}
${PARTS.map(([ref, value, name, x, y, turn]) => `(footprint "x:${name}" (layer "F.Cu") (at ${100 + x} ${90 - y} ${turn}) (property "Reference" "${ref}") (property "Value" "${value}") (attr smd) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))`).join("\n")})`;
const SIZE = { "10k R_0603": [1.6, 0.8, 0.45], "100n C_0402": [1, 0.5, 0.35], "NE555 SOIC": [5, 4, 1] };

try {
  machine = await start(0, [], "picker", { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "8", SHOP_TABLE: "-60", SHOP_CAMERA: "down" });
  const port = machine.manifest.control_port, origin = `http://localhost:${port}`;
  const get = async (path) => (await fetch(`${origin}${path}`)).json(), at = async () => (await get("/bed/0")).at;
  ({ browser, page, app } = await visit(machine, () => { failed = true; }));
  const sheet = app.locator("#sheet"), setup = app.locator("#setup"), board = app.frameLocator("#boarder").locator("#board"), card = app.locator("#stations .card", { hasText: "Picker" }).first();
  const state = () => app.locator("body").evaluate(() => shop.stations[0]);
  const until = async (what, test, seconds = 60) => { for (let k = 0; k < seconds * 5; k += 1) { if (await test()) return; await wait(200); } throw new Error(`never: ${what}; ${JSON.stringify(await state())}`); };

  // The camera that looks up, as a device of the same person's.
  const child = spawn(program, ["--no-speaker", "--state", join(dir, "camera.txt")], { env: { ...process.env, HS_CAMERA: "800x600x3", HS_CARD: join(dir, "camera.img"), HS_CARD_MB: "64", HS_LOOKS_AT: `127.0.0.1:${port}/eye/up.jpg` }, stdio: ["ignore", "pipe", "ignore"] });
  camera = { child, ...await new Promise((resolve, reject) => { createInterface({ input: child.stdout }).once("line", (line) => resolve(JSON.parse(line))); child.once("exit", (code) => reject(new Error(`the camera stopped (${code})`))); }) };
  await page.goto(`${origin}/?room=${encodeURIComponent(`http://127.0.0.1:${camera.control_port}`)}&at=127.0.0.1:${camera.udp_port}#${camera.pairing}`);
  await page.click("#unlock");
  await fillIn(page, "needle-eye");
  await page.frameLocator("#app").locator("#picture").waitFor({ timeout: 60000 });
  await page.goto(origin);
  await page.click("#unlock");
  await page.getByText("workshop", { exact: true }).click();

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A pick and place machine" }).click();
  await answer(app, { how: "corexy", ends: "none", top: "none", size0: 300, size1: 200, size2: 60, microsteps: 16, steps: "200", "turn-x": 40, "turn-y": 40, "turn-z": 8, speed: 200, accel: 2000, "speed-z": 40, "accel-z": 500, turns: "true", vacuum: "true" });
  await setup.locator("[data-save]").click();
  await setup.getByText("1. Move each motor").waitFor();
  await tryMotors(app, [0, 1, 2, 3]);
  await setup.getByRole("button", { name: "It works" }).click();
  await card.getByRole("button", { name: "It is empty" }).click();
  await get("/bed/0/corner");

  // ---- the camera that looks up

  const more = async () => { if (!await sheet.getByText("pick and place", { exact: false }).count()) await card.getByRole("button", { name: /More about/ }).click(); };
  await more();
  await picture("menu");
  await sheet.getByRole("button", { name: /Camera that looks up at the needle/ }).click();
  await sheet.getByText("Every part is held over it once").waitFor();
  await picture("why");
  await sheet.getByRole("button", { name: /A Home Secure camera/ }).click();
  await page.getByRole("heading", { name: "Which camera looks at Picker's needle?" }).waitFor();
  await sheet.evaluate((it) => { globalThis.gone = 0; new MutationObserver((all) => { for (const { removedNodes } of all) for (const old of removedNodes) if (old.id === "eye" || old.querySelector?.("#eye")) gone += 1; }).observe(it, { childList: true, subtree: true }); });
  await page.locator(".choice", { hasText: "needle-eye" }).click();
  await sheet.locator("#eye").waitFor({ timeout: 30000 });
  await sheet.getByRole("button", { name: "It is there" }).click();
  await until("it knows where it is", async () => (await state()).live.homed);
  // A sheet that is drawn anew loses what is pressed just then.
  check(await sheet.evaluate(() => gone) === 0, "the picture's sheet is drawn once and stays");
  await until("the machine reaches it", async () => (await state()).up?.sees === "well");
  /** Brings the needle there, as fast as the app would: what the pad does was tried in other tests. */
  // What it did before may take a moment to end.
  const go = async (to) => { await until("it rests", async () => (await state()).live.state === "idle"); for (const axes of [[2], [0, 1], [2]].slice(to[2] > (await at())[2] ? 0 : 1)) { const now = await at(), by = [0, 1, 2].map((k) => (axes.includes(k) ? to[k] - now[k] : 0)); if (by.every((v) => Math.abs(v) < 0.02)) continue; await app.locator("body").evaluate((_, by) => command(0, { jog: { x: by[0], y: by[1], z: by[2], speed: by[2] ? 30 : 100 } }), by); await until("it is there", async () => { const now = await at(); return axes.every((k) => Math.abs(now[k] - to[k]) < 0.06) && !(await state()).live.moving; }); } };
  await go([242.2, 60.1, 21 - 60]);
  await sheet.getByRole("switch", { name: "Vacuum" }).click();
  await sheet.locator('[aria-label="Vacuum"][aria-checked="true"]').waitFor();
  await wait(500);
  await get("/table/part/0.8,0.9,0,12,12,13,0,3,1");
  await wait(1500);
  await picture("dot-on-the-needle");
  await sheet.getByRole("button", { name: "Set it up", exact: true }).click();
  await app.getByText("Say how many mm that is").waitFor();
  await sheet.locator("#dot").fill("3");
  await sheet.getByRole("button", { name: "Set it up", exact: true }).click();
  await sheet.getByText("The machine moves by itself").waitFor({ timeout: 10000 });
  await sheet.getByText("It is ready").waitFor({ timeout: 120000 });
  await picture("up-ready");
  await sheet.getByRole("switch", { name: "Vacuum" }).click();
  await sheet.locator('[aria-label="Vacuum"][aria-checked="false"]').waitFor();
  await get("/table/clear");
  await sheet.getByRole("button", { name: /Back|Done/ }).first().click();
  step("a camera that is a device of its own learns how it sees the needle");

  // ---- the one beside the needle

  await more();
  await sheet.getByRole("button", { name: /Camera beside the needle/ }).click();
  await sheet.getByRole("button", { name: /The webcam plugged into it/ }).click();
  await sheet.getByText("1. Lay white paper").waitFor({ timeout: 30000 });
  await get("/table/flat/150,100,2,0,0,30"); await get("/table/flat/150,100,60,60,0,225");
  await go([150.1, 99.92, 5 - 60]);
  await sheet.locator("#dot").fill("2");
  await sheet.getByRole("button", { name: "Set it up", exact: true }).click();
  await app.getByText("First say when the tip is on the dot").waitFor();
  await sheet.getByRole("button", { name: "It is there", exact: true }).click();
  await sheet.getByText("It was there").waitFor();
  await go([150 - 31.7 + 1, 100 + 12.4 - 0.6, 19 - 60]);
  await wait(1000);
  await picture("dot-on-the-jig");
  await sheet.locator("#dot").fill("2");
  await sheet.getByRole("button", { name: "Set it up", exact: true }).click();
  await sheet.getByText("It is ready").waitFor({ timeout: 120000 });
  await get("/table/part/170,90,-54,5,4,4,1,0,0");
  await go([170.2, 89.9, 6 - 60]);
  await sheet.locator("#thick").fill("1");
  await sheet.getByRole("button", { name: "Check", exact: true }).click();
  await until("it looks", async () => (await state()).learns, 10);
  await until("it has looked", async () => !(await state()).learns, 120);
  check(!(await state()).blind, `both see the same: ${(await state()).blind}`);
  await picture("down-ready");
  await sheet.getByRole("button", { name: /Back|Done/ }).first().click();
  step("so does the webcam that is plugged in, and one is checked against the other");

  // ---- boards and tapes that lie crooked

  const zero = [20, 15, 5 - 60], turned = ([x, y], a) => { const r = a * Math.PI / 180; return [x * Math.cos(r) - y * Math.sin(r), x * Math.sin(r) + y * Math.cos(r)]; }, of = (o, a, p) => { const [x, y] = turned(p, a); return [o[0] + x, o[1] + y]; };
  const lay = (what, ...v) => get(`/table/${what}/${v.map((n) => +n.toFixed(4)).join(",")}`);
  await get("/table/clear");
  const bases = [[10, 10, 0], [100, 10, 90]], wants = [];
  for (const [k, [x, y, turn]] of bases.entries()) {
    const o = [zero[0] + x + [1.4, -1.1][k], zero[1] + y + [-0.9, 1.6][k]], a = turn + [1.3, -1.8][k];
    for (const [, x, y] of FIDS) await lay("flat", ...of(o, a, [x, y]), 1, 0, 0, 215);
    for (const [, value, name, x, y, t] of PARTS) wants.push({ size: SIZE[`${value} ${name}`], at: of(o, a, [x, y]), turn: a + t });
    await lay("flat", ...of(o, a, [20, 15]), 40, 30, a, 85);
  }
  // Which kind, where, how far apart, how wide the tape is, and how the parts lie in it.
  const tapes = [["10k R_0603", 140, 15, 4, 8, 90], ["100n C_0402", 140, 40, 2, 8, 90], ["NE555 SOIC", 140, 65, 8, 12, 0]];
  for (const [k, [name, x, y, apart, wide, lies]] of tapes.entries()) {
    const o = [zero[0] + x + [0.5, -0.6, 0.3][k], zero[1] + y + [-0.7, 0.4, 0.6][k]], a = [0.8, -0.7, 0.5][k], [long, deep, thick] = SIZE[name], hole = wide === 8 ? 3.5 : 5.5;
    for (let n = 0; n * 4 <= 14 * apart; n += 1) await lay("flat", ...of(o, a, [2 + 4 * n, hole]), 1.5, 0, 0, 40);
    for (let n = 0; n < 14; n += 1) {
      const p = of(o, a, [n * apart, 0]);
      await lay("flat", ...p, long + 0.3, deep + 0.3, a + lies, 120);
      // The second resistor is missing.
      if (k || n !== 1) await lay("part", p[0] + 0.08 * ((n % 3) - 1), p[1] + 0.06 * ((n % 2) - 0.5), zero[2] + 2, long, deep, a + lies + 5 * ((n % 3) - 1), thick, 0, 0);
    }
    await lay("flat", ...of(o, a, [7 * apart, 1]), 14 * apart + 20, 2 * hole + 3, a, 190);
  }
  const fill = async (values) => { for (const [id, value] of Object.entries(values)) await board.locator(`[data-at="${id}"]`).fill(String(value)); };
  const says = (text) => board.getByText(text).first().waitFor({ timeout: 60000 }), press = (name) => board.getByRole("button", { name, exact: true }).first().click();
  await app.locator("#files").setInputFiles(sent("blinky.kicad_pcb", KICAD));
  await says("4 parts of 3 kinds");
  await says("The file has two for that: FID1 and FID2.");
  check(await board.locator('[data-at="marks.1.x"]').inputValue() === "37" && await board.locator('[data-at="marks.1.wide"]').inputValue() === "1", "the marks are those of the file");
  await fill({ "bases.0.x": 10, "bases.0.y": 10, "bases.0.z": 1.6 });
  await press("Another board");
  await fill({ "bases.1.x": 100, "bases.1.y": 10, "bases.1.turn": 90 });
  await press("One for each of 3 kinds");
  for (let n = 0; n < 3; n += 1) {
    const name = await board.locator(`[data-at="tapes.${n}.name"]`).inputValue(), [, x, y, apart, wide, lies] = tapes.find((t) => t[0] === name);
    await fill({ [`tapes.${n}.x`]: x, [`tapes.${n}.y`]: y, [`tapes.${n}.z`]: 2, [`tapes.${n}.apart`]: apart, [`tapes.${n}.count`]: 14, [`tapes.${n}.thick`]: SIZE[name][2], [`tapes.${n}.lies`]: lies });
    await board.locator(`[data-tape="${n},${wide}"]`).click();
  }
  await fill({ "jig.safe": 25, "jig.fast": 9000, "jig.slow": 900, "jig.accel": 1500, "jig.hold": 250, "jig.settle": 250, "jig.press": 0.1, "jig.bx": 120, "jig.by": 80, "jig.bz": 12 });
  await board.getByRole("switch", { name: "Show every place first" }).click();
  await picture("marks-and-holes");
  await press("See what comes out");
  await says("finds every board by its marks and the tapes by their holes");
  await picture("by-sight");
  await press("Add to the queue");
  await board.waitFor({ state: "detached", timeout: 30000 });
  await card.getByText("Lay in what it says").waitFor({ timeout: 20000 });
  await go(zero);
  await app.locator("body").evaluate(() => command(0, { zero: 7 }));
  await card.getByRole("button", { name: "Start", exact: true }).click();
  await until("it has begun", async () => (await state()).work.is === "making", 20);
  step("the app reads the marks out of KiCad's file, and says what the cameras will do");

  // Nobody looks. Only the simulator is asked now and then what is on its table.
  await page.goto("about:blank");
  let put = [];
  for (let k = 0; k < 600 && put.length < 8; k += 1) { await wait(500); put = (await get("/table")).parts.filter((p) => p.put && p.is === "Lying"); }
  check(put.length === 8, `all eight are put on: ${put.length}`);
  await wait(3000);
  put = (await get("/table")).parts.filter((p) => p.put && p.is === "Lying");
  let worst = [0, 0];
  for (const { size, at, turn } of wants) {
    const part = put.reduce((a, b) => (Math.hypot(b.at[0] - at[0], b.at[1] - at[1]) < Math.hypot(a.at[0] - at[0], a.at[1] - at[1]) ? b : a)), whole = size[0] > 4 ? 360 : 180;
    check(part.size[0] === size[0], `the right part is at ${at}`);
    const lean = ((part.turn - turn) % whole + whole) % whole;
    worst = [Math.max(worst[0], Math.hypot(part.at[0] - at[0], part.at[1] - at[1])), Math.max(worst[1], Math.min(lean, whole - lean))];
  }
  check(worst[0] < 0.12 && worst[1] < 2, `they lie where they belong: off by up to ${worst[0].toFixed(3)} mm and ${worst[1].toFixed(2)}°`);
  await page.goto(origin);
  await page.click("#unlock");
  await page.getByText("workshop", { exact: true }).click();
  await card.getByText("Parts on blinky is done").waitFor({ timeout: 60000 });
  await picture("done");
  step(`with the app shut it puts eight parts on two crooked boards, to within ${worst[0].toFixed(3)} mm and ${worst[1].toFixed(1)}°`);
  check(!failed, "no errors in the page");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: `${dir}/failed.png` }).catch(() => {});
  console.log(`    ${dir}/failed.png`);
  if (app) console.log(`    ${(await app.locator("body").innerText().catch(() => "")).slice(0, 900)}`);
} finally {
  await browser?.close();
  machine?.device.kill();
  camera?.child.kill();
}
process.exit(failed ? 1 : 0);
