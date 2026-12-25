// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The camera: watching a print live, a time lapse of it that is kept on the card, watched as
// a video and saved, and one with a camera that makes JPEGs. The camera of the simulator
// draws what the pulses made, and encodes it as a real one would.
//
//   node tools/shop-sim/camera.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { check, dir, file, picture, start, step, visit } from "./harness.mjs";
import { readFileSync, statSync } from "node:fs";
import { execFileSync } from "node:child_process";

/** A twisted tower of so many layers. */
function tower(layers) {
  const out = ["; filament_type = PLA", "; layer_height = 0.6", "; nozzle_diameter = 0.4", "G28", "G90", "M83", "M109 S205"];
  for (let layer = 1; layer <= layers; layer += 1) {
    out.push(`;LAYER:${layer}`, `G1 Z${(0.6 * layer).toFixed(2)} F600`);
    for (let i = 0; i <= 5; i += 1) {
      const a = (i / 5) * 2 * Math.PI + layer * 0.05, r = 32 - 8 * Math.sin((layer / layers) * Math.PI);
      out.push(`G1 X${(110 + r * Math.cos(a)).toFixed(3)} Y${(110 + r * Math.sin(a)).toFixed(3)} ${i ? "E1.6 F4800" : "F9000"}`);
    }
  }
  return [...out, "G1 Z90 F600", "M104 S0", ""].join("\n");
}

let running, browser, page, app, failed = false;
const speed = process.env.SHOP_SPEED || "8";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function begin(camera, called) {
  running = await start(0, [], called, { SHOP_MACHINES: "ada", SHOP_CAMERA: camera, SHOP_SPEED: speed });
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
}
/** Says that there is PLA in it. */
async function loaded() {
  await app.locator("#stations").getByRole("button", { name: "Say what it is" }).click();
  await sheet().locator('[data-act="loaded"]').click();
  await app.locator("#stations").getByText("PLA").waitFor();
}
const sheet = () => app.locator("#sheet");
/** How many colours of the plastic there are on what is shown, and whether it changes. */
const looks = (what) => app.locator(what).evaluate(async (eye) => {
  const canvas = document.createElement("canvas"), seen = new Set();
  let plastic = 0;
  for (let i = 0; i < 12; i += 1) {
    Object.assign(canvas, { width: eye.videoWidth || eye.width, height: eye.videoHeight || eye.height });
    const pen = canvas.getContext("2d");
    pen.drawImage(eye, 0, 0);
    const { data } = pen.getImageData(0, 0, canvas.width, canvas.height);
    let sum = 0, orange = 0;
    for (let k = 0; k < data.length; k += 16) { sum = (sum * 31 + data[k]) >>> 0; if (data[k] > data[k + 2] + 60) orange += 1; }
    seen.add(sum); plastic = Math.max(plastic, orange);
    await new Promise((r) => setTimeout(r, 120));
  }
  return { size: `${canvas.width}x${canvas.height}`, changes: seen.size, plastic };
});

try {
  await begin("1280x720x15", "film");
  await app.locator("#stations").getByRole("button", { name: "It is empty" }).click();
  await loaded();
  // Filmed from the next print on.
  await app.getByRole("button", { name: "Camera" }).click();
  await sheet().locator("#eye").waitFor();
  const lapse = sheet().getByRole("switch", { name: "Time lapse of every print" });
  await lapse.click();
  await sheet().locator('[data-act="films"][aria-checked="true"]').waitFor();
  await sheet().getByRole("button", { name: "Time lapses" }).click();
  await sheet().getByText("The next print will be the first").waitFor();
  await sheet().getByRole("button", { name: "Done" }).click();
  await app.locator("#files").setInputFiles(file("tower.gcode", tower(60)));
  await sheet().getByRole("button", { name: /^Make 1 part/ }).click();
  await app.locator("[data-bar]").waitFor({ timeout: 60000 });
  await app.getByText(/layer (1\d|2\d)/).first().waitFor({ timeout: 90000 });
  await app.getByRole("button", { name: "Camera" }).click();
  await wait(1500);
  const live = await looks("#eye");
  check(live.size === "1280x720" && live.changes > 5 && live.plastic > 200, `what the camera sees moves (${JSON.stringify(live)})`);
  await picture(page, "live");
  // The print can be stopped for a moment from here, and the picture goes on.
  await sheet().getByRole("button", { name: "Pause" }).click();
  await sheet().getByText(/Waiting for you|Coming to a pause/).waitFor();
  await sheet().getByRole("button", { name: "Done" }).click();
  await app.locator("#stations").getByRole("button", { name: "Carry on" }).click();
  step("a print is watched live, at 720p");

  await app.locator("#stations").getByText("tower is done").waitFor({ timeout: 180000 });
  await app.locator("#stations").getByRole("button", { name: "More about Ada" }).click();
  await sheet().getByRole("button", { name: "Time lapses" }).click();
  const row = sheet().getByRole("button", { name: /tower/ });
  for (let i = 0; i < 60 && !(await row.count()); i += 1) {
    await wait(1000);
    await sheet().getByRole("button", { name: "Done" }).click();
    await wait(400);
    await app.locator("#stations").getByRole("button", { name: "More about Ada" }).click();
    await sheet().getByRole("button", { name: "Time lapses" }).click();
    await wait(300);
  }
  await picture(page, "time-lapses");
  const words = await row.textContent(), count = Number(words.match(/(\d+) pictures/)[1]);
  check(count >= 30 && count <= 75, `about a picture for each layer (${count})`);
  await row.click();
  await sheet().locator("video").waitFor({ timeout: 30000 });
  await wait(1200);
  const video = await looks("video");
  check(video.size === "1280x720" && video.changes > 5 && video.plastic > 200, `it is a video of the print (${JSON.stringify(video)})`);
  await picture(page, "time-lapse");
  const [download] = await Promise.all([page.waitForEvent("download"), sheet().getByRole("button", { name: "Save the video" }).click()]);
  const saved = await download.path();
  check(download.suggestedFilename() === "tower on Ada.mp4" && statSync(saved).size > 20000, `saved as ${download.suggestedFilename()}`);
  try {
    const frames = execFileSync("ffprobe", ["-v", "error", "-count_frames", "-show_entries", "stream=codec_name,nb_read_frames", "-of", "csv=p=0", saved]).toString().trim();
    check(frames === `h264,${count}`, `other programs can play it (${frames})`);
  } catch (e) { if (e.code !== "ENOENT") throw e; }
  step(`a time lapse of ${count} pictures is kept, watched and saved`);
  await sheet().getByRole("button", { name: "Delete" }).click();
  await sheet().getByRole("button", { name: "Yes, delete it everywhere" }).click();
  await sheet().getByText("None yet").waitFor();
  step("and is gone when somebody says so");
  await browser.close();
  running.device.kill();

  // A camera that makes JPEGs: the browser makes a video of them.
  await begin("640x360x8xjpeg", "jpeg");
  await app.locator("#stations").getByRole("button", { name: "It is empty" }).click();
  await loaded();
  await app.getByRole("button", { name: "Camera" }).click();
  await wait(1500);
  const jpegs = await looks("#eye");
  check(jpegs.size === "640x360", `JPEGs are shown too (${JSON.stringify(jpegs)})`);
  await sheet().getByRole("switch", { name: "Time lapse of every print" }).click();
  await sheet().locator('[data-act="films"][aria-checked="true"]').waitFor();
  await sheet().getByRole("button", { name: "Done" }).click();
  await app.locator("#files").setInputFiles(file("small.gcode", tower(20)));
  await sheet().getByRole("button", { name: /^Make 1 part/ }).click();
  await app.locator("#stations").getByText("small is done").waitFor({ timeout: 180000 });
  await wait(4000);
  await app.locator("#stations").getByRole("button", { name: "More about Ada" }).click();
  await sheet().getByRole("button", { name: "Time lapses" }).click();
  await sheet().getByRole("button", { name: /small/ }).click();
  await sheet().locator("video").waitFor({ timeout: 40000 });
  await wait(800);
  check((await looks("video")).size === "640x360", "and are a video afterwards");
  step("a camera that makes JPEGs does it too");
  check(!failed, "no errors in the page");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: `${dir}/failed.png` }).catch(() => {});
  console.log(`    ${dir}/failed.png`);
  if (app) console.log(`    ${(await app.locator("body").innerText().catch(() => "")).slice(0, 700)}`);
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
