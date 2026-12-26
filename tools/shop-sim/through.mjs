// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A camera that is a device of its own, looking at a printer: chosen in the printer's app,
// watched there live, and a time lapse of a print taken through it. The camera is Home
// Secure's own, with a simulated eye.
//
//   node tools/shop-sim/through.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// CAMERA_SIM is home-safe's `camera-sim`, by default where its own build puts it.

import { check, dir, file, fillIn, picture, start, step, visit } from "./harness.mjs";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { createInterface } from "node:readline";

const program = process.env.CAMERA_SIM || fileURLToPath(new URL("../../home-safe/tools/device-sim/target/release/camera-sim", import.meta.url));
let printer, camera, browser, page, app, failed = false;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const sheet = () => app.locator("#sheet");
const shop = () => app.locator("body").evaluate(() => shop);
const more = () => app.locator("#stations").getByRole("button", { name: "More about Ada" }).click();
async function until(what, test, seconds = 60) {
  for (let i = 0; i < seconds * 4; i += 1) { if (await test()) return; await wait(250); }
  throw new Error(`never: ${what}; ${JSON.stringify((await shop()).through)}`);
}
/** Starts the camera, always the same one. */
async function look() {
  const child = spawn(program, ["--no-speaker", "--state", join(dir, "camera.txt")], { env: { ...process.env, HS_CAMERA: "640x360x15", HS_CARD: join(dir, "camera.img"), HS_CARD_MB: "300" }, stdio: ["ignore", "pipe", "ignore"] });
  const said = await new Promise((resolve, reject) => {
    createInterface({ input: child.stdout }).once("line", (line) => resolve(JSON.parse(line)));
    child.once("exit", (code) => reject(new Error(`the camera stopped (${code})`)));
  });
  return { child, ...said };
}
/** Some layers of a square that ends somewhere else on each. */
function print(name, layers) {
  let text = "; filament_type = PLA\n; layer_height = 0.6\n; nozzle_diameter = 0.4\nG28\nG90\nM83\nM109 S205\n";
  for (let i = 1; i <= layers; i += 1) text += `;LAYER:${i}\nG1 Z${(0.6 * i).toFixed(2)} F600\nG1 X80 Y80 F9000\nG1 X130 E2 F2400\nG1 Y130 E2\nG1 X80 E2\nG1 Y80 E2\nG0 X${90 + (i * 17) % 40} Y${90 + (i * 29) % 40} F9000\n`;
  return file(`${name}.gcode`, `${text}G1 Z60 F600\nM104 S0\n`);
}
/** The picture that is shown: how large, whether there is a house on it, and whether it changes. */
const looks = (what) => app.locator(what).evaluate(async (eye) => {
  const canvas = document.createElement("canvas"), seen = new Set();
  let house = false;
  for (let i = 0; i < 10; i += 1) {
    Object.assign(canvas, { width: eye.videoWidth || eye.width, height: eye.videoHeight || eye.height });
    const pen = canvas.getContext("2d");
    pen.drawImage(eye, 0, 0);
    const [red, green, blue] = pen.getImageData(Math.round(canvas.width * 0.1), Math.round(canvas.height * 0.25), 1, 1).data;
    house ||= red > 75 && red < 110 && red > blue + 15 && green < red;
    seen.add([...pen.getImageData(0, Math.round(canvas.height * 0.956), canvas.width, 1).data].reduce((sum, n) => (sum * 31 + n) >>> 0, 0));
    await new Promise((r) => setTimeout(r, 130));
  }
  return { size: `${canvas.width}x${canvas.height}`, house, changes: seen.size };
});

try {
  camera = await look();
  printer = await start(0, [], "ada", { SHOP_MACHINES: "ada", SHOP_MOST: "1", SHOP_SPEED: "4", SHOP_SLICER: "none" });
  const wrong = () => { failed = true; };
  ({ browser, page, app } = await visit(printer, wrong));
  const origin = `http://localhost:${printer.manifest.control_port}`;
  const link = (control, port, pairing) => `${origin}/?room=${encodeURIComponent(`http://127.0.0.1:${control}`)}&at=127.0.0.1:${port}#${pairing}`;
  await page.goto(link(camera.control_port, camera.udp_port, camera.pairing));
  await page.click("#unlock");
  await fillIn(page, "bench-camera");
  await page.frameLocator("#app").locator("#picture").waitFor({ timeout: 60000 });
  await page.goto(origin);
  await page.click("#unlock");
  await page.getByText("workshop", { exact: true }).click();
  await app.locator("#stations .card").first().waitFor({ timeout: 30000 });

  await more();
  await sheet().getByRole("button", { name: /Have a Home Secure camera look at it/ }).click();
  await page.getByRole("heading", { name: "Which camera looks at Ada?" }).waitFor();
  await page.locator(".choice", { hasText: "bench-camera" }).waitFor();
  await picture(page, "which-camera");
  await page.locator(".choice", { hasText: "bench-camera" }).click();
  await sheet().locator("#eye").waitFor({ timeout: 30000 });
  let live;
  await until("it is seen live", async () => { live = await looks("#eye"); return live.house && live.changes > 4; }, 30);
  check(live.size === "640x360", `as large as it is (${JSON.stringify(live)})`);
  await picture(page, "through-live");
  step("a camera is picked in the printer's app, and what it sees is there at once");

  await until("the printer reaches it too", async () => (await shop()).through?.sees === "well", 60);
  const { group } = await shop();
  check(!group || !group.others.length, `it is no printer of the group (${JSON.stringify(group)})`);
  await sheet().getByRole("switch", { name: "Time lapse of every print" }).click();
  await sheet().locator('[data-act="films"][aria-checked="true"]').waitFor();
  await sheet().getByRole("button", { name: "Done" }).click();
  await app.locator("#stations").getByRole("button", { name: "It is empty" }).click();
  await app.locator("#stations").getByRole("button", { name: "Say what it is" }).click();
  await sheet().locator('[data-act="loaded"]').click();
  await app.locator("#stations").getByText("PLA").waitFor();
  await app.locator("#files").setInputFiles(print("box", 40));
  await sheet().getByRole("button", { name: /^Make 1 part/ }).click();
  await app.locator("[data-bar]").waitFor({ timeout: 60000 });
  await app.locator("#stations").getByText("box is done").waitFor({ timeout: 240000 });
  await until("the time lapse is kept", async () => (await shop()).lapses === 1, 60);
  await more();
  await sheet().getByRole("button", { name: /^Time lapses/ }).click();
  const row = sheet().getByRole("button", { name: /box/ });
  await row.waitFor();
  const count = Number((await row.textContent()).match(/(\d+) pictures/)[1]);
  check(count >= 34 && count <= 42, `a picture for each layer (${count})`);
  await row.click();
  await sheet().locator("video").waitFor({ timeout: 40000 });
  await wait(1000);
  const video = await looks("video");
  check(video.size === "640x360" && video.house, `it is a video of what that camera saw (${JSON.stringify(video)})`);
  await picture(page, "through-lapse");
  await sheet().getByRole("button", { name: "Close" }).click();
  step(`a time lapse of ${count} pictures is taken through it, and the printer keeps it`);

  // Off for a while: the printer goes on, and says so.
  camera.child.kill();
  await until("it is missed", async () => (await shop()).through.sees === "away", 60);
  await app.locator("#stations").getByRole("button", { name: "It came out well" }).click();
  await app.locator("#files").setInputFiles(print("lid", 4));
  await sheet().getByRole("button", { name: /^Make 1 part/ }).click();
  await app.locator("#stations").getByText("lid is done").waitFor({ timeout: 120000 });
  await app.getByRole("button", { name: "Camera", exact: true }).click();
  await sheet().getByText("bench-camera cannot be reached by the printer").waitFor();
  await picture(page, "through-away");
  await sheet().getByRole("button", { name: "Done" }).click();
  step("with the camera switched off the printer goes on printing, and says what is missing");

  await more();
  await sheet().getByRole("button", { name: /^Camera/ }).click();
  await page.locator(".choice", { hasText: "None" }).click();
  await until("none", async () => !(await shop()).through, 20);
  step("and can do without it for good");
  check(!failed, "no errors in the page");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: `${dir}/failed.png` }).catch(() => {});
  console.log(`    ${dir}/failed.png`);
  if (page) console.log(`    ${(await page.locator("#panel").innerText().catch(() => "")).slice(0, 400)}`);
  if (app) console.log(`    ${(await app.locator("body").innerText().catch(() => "")).slice(0, 700)}`);
} finally {
  await browser?.close();
  printer?.device.kill();
  camera?.child.kill();
}
process.exit(failed ? 1 : 0);
