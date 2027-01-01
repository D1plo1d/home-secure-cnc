// SPDX-License-Identifier: AGPL-3.0-or-later
//
// `./try-it.sh phone` as far as it goes without a phone: the workshop on the
// network, the link in its QR code, and the music that sets it up.
//
//   node tools/shop-sim/phone.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// Chrome stands in for the phone. It is sent where the code says, and what it
// plays goes into the simulator's pretend microphone. What is not tried: the air
// between them, a camera, and the app coming from its https address (it is the
// same one, served from here).

import { check, file, picture, pictures, start, step, visit } from "./harness.mjs";
import jsQR from "jsqr";
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const hosted = "https://app.example/home-secure";
const more = ["--lan", "--pretend-sound", "--no-speaker", "--app", hosted];
const code = "G28\nG90\nM83\nG1 X40 Y40 Z0.3 F6000\nG1 X60 E1 F1200\nG1 Z20 F600\n";
let running, browser, failed = false;
try {
  running = await start(0, more);
  const port = running.manifest.control_port, here = `http://localhost:${port}`;
  const link = running.said().match(new RegExp(`^\\s+${hosted}/(\\S+)$`, "m"))?.[1];
  check(link?.startsWith(`?at=${running.manifest.address}:`), `the link says where on the network the workshop is (${link})`);
  check(running.said().split("\n").filter((line) => line.endsWith("\u001b[0m")).length > 20, "it draws a QR code");
  check((await fetch(`${here}/qr.svg`)).ok, "and has it as a picture");
  step(`a QR code in the terminal leads to the workshop at ${running.manifest.address}`);

  // The printer's own screen has it too, and a reader that is not ours reads it there.
  const words = async () => (await (await fetch(`${here}/screen/words`)).json()).words.join(" ");
  const onScreen = async () => {
    const sent = new Uint8Array(await (await fetch(`${here}/screen/picture`)).arrayBuffer());
    const pixels = new Uint8ClampedArray(320 * 240 * 4);
    for (let i = 0; i < 320 * 240; i += 1) {
      const two = (sent[2 * i] << 8) | sent[2 * i + 1];
      pixels.set([(two >> 11) << 3, ((two >> 5) & 63) << 2, (two & 31) << 3, 255], 4 * i);
    }
    return (jsQR(pixels, 320, 240) || {}).data;
  };
  for (let i = 0; i < 100 && !(await words()).includes("Scan this"); i += 1) await new Promise((r) => setTimeout(r, 100));
  const read = await onScreen();
  check(read === `${hosted}/${link}`, `the printer's screen shows the same (${read})`);
  step("the printer's own screen shows the code, and it can be read there");

  const hear = (page) => page.addInitScript(() => {
    // What would come out of the phone's speaker goes to the device's ear.
    window.AudioContext = class extends AudioContext { constructor() { super({ sampleRate: 48000 }); } };
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...when) {
      const samples = Int16Array.from(this.buffer.getChannelData(0), (s) => s * 32767 * 0.5);
      fetch("/microphone", { method: "POST", body: samples.buffer });
      return start.apply(this, when);
    };
  });
  // What the screen shows meanwhile, to be drawn once the page has no more need to be in front.
  const pixels = async () => [...new Uint8Array(await (await fetch(`${here}/screen/picture`)).arrayBuffer())];
  const shown = { waiting: await pixels() };
  const draw = async (page, name, sent) => {
    const png = await page.evaluate((sent) => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 320, height: 240 });
      const context = canvas.getContext("2d"), image = context.createImageData(320, 240);
      for (let i = 0; i < 320 * 240; i += 1) {
        const two = (sent[2 * i] << 8) | sent[2 * i + 1];
        image.data.set([(two >> 11) << 3, ((two >> 5) & 63) << 2, (two & 31) << 3, 255], 4 * i);
      }
      context.putImageData(image, 0, 0);
      return canvas.toDataURL().split(",")[1];
    }, sent);
    writeFileSync(join(pictures, `setup-${name}.png`), Buffer.from(png, "base64"));
  };
  const watching = setInterval(async () => {
    try {
      if ((await words()).startsWith("I hear")) shown.hearing ||= await pixels();
    } catch {}
  }, 100);
  let page, app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }, `${here}/${link}`, hear));
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  await card("Router").waitFor({ timeout: 30000 });
  await picture(page, "phone");
  for (const [name, sent] of pictures ? Object.entries(shown) : []) await draw(page, name, sent);
  clearInterval(watching);
  check(shown.hearing, "its screen said that it hears the phone");
  check((await words()).includes("Ada") && !(await onScreen()), "with an owner there is no code on it any more");
  step("the music sets it up, and the phone finds it on the network and shows its machines");

  // Whoever has lost their phone asks the screen for a code: the same, without what sets the printer up.
  const press = async (label) => {
    const find = async () => (await (await fetch(`${here}/screen/words`)).json()).buttons.find((b) => b.label === label);
    for (let i = 0; i < 100 && !await find(); i += 1) await new Promise((r) => setTimeout(r, 100));
    await new Promise((r) => setTimeout(r, 450));
    const button = await find();
    await fetch(`${here}/screen/finger/${button.x}/${button.y}`);
    await fetch(`${here}/screen/finger`);
    await new Promise((r) => setTimeout(r, 400));
  };
  if (pictures) await draw(page, "owned", await pixels());
  await press("Lost your phone?");
  if (pictures) await draw(page, "lost", await pixels());
  const [before, whole] = read.split("#"), [there, bare] = (await onScreen()).split("#");
  const bytes = Buffer.from(whole, "base64url");
  check(there === before && bytes.subarray(1, 65).some(Boolean), "it leads to the same place");
  check(bare === bytes.fill(0, 1, 65).toString("base64url"), `and says which printer it is, with no secret (${bare})`);
  await press("Back");
  check(!(await onScreen()), "it goes away again");
  step("whoever has lost their phone gets a code for a new one from the screen");

  await card("Ada").getByRole("button", { name: "It is empty" }).click();
  await app.locator("#files").setInputFiles([file("line.gcode", code)]);
  await app.locator("#sheet").getByRole("button", { name: /^Make/ }).click({ timeout: 30000 });
  await card("Ada").getByText("line").waitFor({ timeout: 60000 });
  step("something is sent and made");

  // Started again, it is where it was.
  running.device.kill();
  await new Promise((r) => running.device.once("exit", r));
  running = await start(port, more);
  await page.goto(`${here}/`);
  await page.click("#unlock");
  await page.click("#device0");
  await card("Router").waitFor({ timeout: 60000 });
  step("after a restart the phone finds it again");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (running) console.log(running.said().split("\n").slice(-25).join("\n"));
  try { await picture(browser.contexts()[0].pages()[0], "failed"); } catch {}
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
