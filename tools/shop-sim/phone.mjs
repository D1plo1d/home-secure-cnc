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

import { check, file, picture, start, step, visit } from "./harness.mjs";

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
  let page, app;
  ({ browser, page, app } = await visit(running, () => { failed = true; }, `${here}/${link}`, hear));
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  await card("Router").waitFor({ timeout: 30000 });
  await picture(page, "phone");
  step("the music sets it up, and the phone finds it on the network and shows its machines");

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
