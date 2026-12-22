// SPDX-License-Identifier: GPL-3.0-or-later
//
// The whole workshop in a real Chrome: set it up as a new device, load it, send
// it files, and watch it make them.
//
//   node tools/shop-sim/test.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// What is real: Chrome, WebTransport, passkeys, the Home Secure page, the device
// core and its encryption, the app, the queue, the planner and the pulses. What
// is not: the room, the Wi-Fi, and the machines, which the pulses alone move.

import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const [dist, simulator, pictures] = process.argv.slice(2);
if (!dist || !simulator) {
  console.error("usage: test.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]");
  process.exit(2);
}
function loadPlaywright() {
  for (const base of [import.meta.url, "file:///opt/npm-tools/node_modules/", "file:///usr/lib/node_modules/"]) {
    for (const name of ["playwright-core", "playwright"]) {
      try { return createRequire(base)(name); } catch {}
    }
  }
  throw new Error("Playwright not found: npm i playwright-core");
}
const { chromium } = loadPlaywright();
const check = (condition, what) => { if (!condition) throw new Error(`failed: ${what}`); };
const step = (name) => console.log(`ok  ${name}`);
if (pictures) mkdirSync(pictures, { recursive: true });
let shots = 0;
const picture = async (name) => { if (pictures) { await page.waitForTimeout(400); await page.screenshot({ path: join(pictures, `${String(++shots).padStart(2, "0")}-${name}.png`) }); } };

const dir = mkdtempSync(join(tmpdir(), "shop-"));
async function start(port = 0) {
  const device = spawn(simulator, ["--site", dist, "--state", join(dir, "device.txt"), "--http-port", String(port)], {
    stdio: ["pipe", "pipe", "pipe"],
    env: { ...process.env, SHOP_MACHINES: "ada,bo,router", SHOP_SPEED: process.env.SHOP_SPEED || "15", SHOP_DIR: join(dir, "shop") },
  });
  let said = "";
  device.stderr.on("data", (chunk) => { said += chunk; });
  const manifest = await new Promise((resolve, reject) => {
    createInterface({ input: device.stdout }).once("line", (line) => resolve(JSON.parse(line)));
    device.once("exit", (code) => reject(new Error(`the simulator stopped (${code}): ${said}`)));
  });
  await new Promise((r) => setTimeout(r, 200));
  return { device, manifest, said: () => said };
}

// Rings of a small vase, as a slicer would write them.
function vase(kind, radius, layers, colour = "#ffffff") {
  const out = [`; filament_type = ${kind}`, "; layer_height = 0.2", "; nozzle_diameter = 0.4", `; filament_colour = ${colour}`,
    `; estimated printing time (normal mode) = ${layers}m 0s`, "M140 S60", "M104 S205", "G28", "G90", "M83", "M190 S60", "M109 S205"];
  for (let layer = 1; layer <= layers; layer += 1) {
    out.push(";LAYER_CHANGE", `G1 Z${(0.2 * layer).toFixed(2)} F600`);
    for (const r of [radius, radius - 0.5]) {
      for (let i = 0; i <= 90; i += 1) {
        const a = (i / 90) * 2 * Math.PI, wave = r + 1.5 * Math.sin(6 * a + layer * 0.1);
        out.push(`G1 X${(80 + wave * Math.cos(a)).toFixed(3)} Y${(80 + wave * Math.sin(a)).toFixed(3)}${i ? ` E${((2 * Math.PI * r) / 90 * 0.033).toFixed(5)} F4800` : " F9000"}`);
      }
    }
  }
  out.push("G1 E-1 F2400", "G1 Z30 F600", "M104 S0", "M140 S0");
  return out.join("\n") + "\n";
}
const plate = "G21 G90\nT1 M6\nM3 S12000\nG0 Z5\nG0 X10 Y0\nG1 Z-1 F300\nG2 X10 Y0 I-10 J0 F1200\nG0 Z5\nG0 X20 Y-15\nG1 Z-1 F300\nG1 Y15 F1200\nG1 X-20\nG1 Y-15\nG1 X20\nG0 Z5\nM5\nM30\n";
const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });

const browser = await chromium.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", args: ["--no-sandbox"] });
let running, page, failed = false;
try {
  running = await start();
  const port = running.manifest.control_port;
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, colorScheme: process.env.SCHEME || "light" });
  page = await context.newPage();
  page.on("pageerror", (e) => { console.log(`    page exception: ${e.message}`); failed = true; });
  page.on("console", (m) => { if (m.type() === "error") console.log(`    console: ${m.text()}`); });
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", ctap2Version: "ctap2_1", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true, hasPrf: true } });
  await page.goto(running.said().match(/^\s+(http:\/\/localhost:\S+)$/m)[1]);
  await page.click("#passkey");
  await page.waitForSelector("#backupCode");
  await page.check("#savedCode");
  await page.click("#saved");
  await page.fill("#network", "Any Network");
  await page.fill("#password", "any password");
  await page.fill("#name", "workshop");
  await page.click("#send");
  let app = page.frameLocator("#app");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const press = (name, label) => card(name).getByRole("button", { name: label }).click();
  await card("Router").waitFor({ timeout: 30000 });
  step("a new workshop is set up over the encrypted session and shows its three machines");
  await picture("new");

  await press("Ada", "It is empty");
  await press("Bo", "It is empty");
  // Ada has white PLA in already; Bo is loaded with it from scratch.
  await card("Ada").getByRole("button", { name: /More about/ }).click();
  const sheet = app.locator("#sheet");
  await sheet.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "white" }).click();
  await picture("choose-material");
  await sheet.getByRole("button", { name: "It is in there already" }).click();
  await card("Ada").getByText("white PLA").waitFor();

  await card("Bo").getByRole("button", { name: /More about/ }).click();
  await picture("machine");
  await sheet.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "blue" }).click();
  await sheet.getByRole("button", { name: "Load blue PLA" }).click();
  await sheet.getByText("Getting ready for blue PLA").waitFor();
  await picture("warming");
  await sheet.getByRole("button", { name: "It is in" }).click({ timeout: 60000 });
  await sheet.getByRole("button", { name: "It is clean" }).waitFor({ timeout: 60000 });
  await picture("clean");
  await sheet.getByRole("button", { name: "It is clean" }).click();
  await card("Bo").getByText("blue PLA").waitFor();
  step("a person is walked through loading a printer");

  // A lamp: a base and two shades, twice over.
  await app.locator("#files").setInputFiles([file("lamp base.gcode", vase("PLA", 14, 70)), file("lamp shade.gcode", vase("PLA", 10, 90))]);
  const go = sheet.getByRole("button", { name: /^Make \d/ });
  await go.waitFor({ timeout: 30000 });
  check(await sheet.locator("#pack-name").inputValue() === "lamp", "it finds a name for the assembly");
  await sheet.locator(".row", { hasText: "lamp shade" }).getByRole("button", { name: "More" }).click();
  await sheet.locator(".row", { hasText: "How many" }).getByRole("button", { name: "More" }).click();
  await sheet.getByRole("button", { name: /^Make 6 parts/ }).waitFor();
  await picture("assembly");
  await go.click();
  await card("Ada").getByText("Printing").waitFor({ timeout: 60000 });
  await card("Bo").getByText("Printing").waitFor({ timeout: 60000 });
  await page.waitForTimeout(800);
  await picture("printing");
  let taken = 0;
  step("an assembly is sent, and both printers start on it by themselves");

  // Bo runs out in the middle.
  await fetch(`http://localhost:${port}/bed/1/filament`);
  await card("Bo").getByText("The filament has run out").waitFor({ timeout: 30000 });
  await picture("ran-out");
  await press("Bo", "Change the filament");
  await sheet.getByRole("button", { name: "Load blue PLA" }).click();
  await sheet.getByRole("button", { name: "It is in" }).waitFor({ timeout: 60000 });
  await fetch(`http://localhost:${port}/bed/1/filament`);
  await sheet.getByRole("button", { name: "It is in" }).click();
  await sheet.getByRole("button", { name: "It is clean" }).click({ timeout: 60000 });
  await card("Bo").getByText(/^Printing|is done/).first().waitFor({ timeout: 60000 });
  step("filament that runs out is replaced, and the print goes on by itself");

  // Pause and carry on.
  if (!await card("Ada").getByRole("button", { name: "Pause" }).isVisible()) {
    await press("Ada", "It came out well");
    taken += 1;
  }
  await press("Ada", "Pause");
  await card("Ada").getByText("Paused").waitFor({ timeout: 20000 });
  await picture("paused");
  await press("Ada", "Carry on");
  await card("Ada").getByText("Paused").waitFor({ state: "detached" });
  step("a print is paused and goes on");

  // Take parts off as they are done, until both lamps are whole.
  for (let first = true; taken < 6; first = false) {
    const done = app.locator("#stations").getByRole("button", { name: "It came out well" }).first();
    await done.waitFor({ timeout: 120000 });
    if (first) await picture("done");
    await done.click();
    taken += 1;
    await page.waitForTimeout(300);
  }
  await app.getByText("All made").waitFor({ timeout: 10000 });
  for (const i of [0, 1]) {
    const bed = await (await fetch(`http://localhost:${port}/bed/${i}`)).json();
    check(bed.bad === 0, "every pulse was one a motor driver can follow");
  }
  step("six parts make two whole lamps, and not one pulse was bad");

  // A part in another material asks for it; a file nobody can make says why.
  await app.locator("#files").setInputFiles([file("clip.gcode", vase("PETG", 8, 2)), file("huge.gcode", "; filament_type = PLA\nG28\nM83\nG1 X900 E9 F3000\n")]);
  await go.waitFor({ timeout: 30000 });
  await sheet.getByRole("switch").click();
  await go.click();
  await card("Ada").getByText("Load PETG").waitFor({ timeout: 20000 });
  check(await app.getByText("Load PETG").count() === 1, "one clip needs only one printer changed");
  await app.getByText("Too big for any machine here").waitFor();
  await picture("needs-petg");
  step("a printer asks for the material the next part needs, and what cannot be made says why");
  const huge = app.locator(".package", { hasText: "huge" });
  await huge.getByRole("button", { name: /More about/ }).click();
  await sheet.getByRole("button", { name: "Remove" }).click();
  await app.locator("#toast").getByRole("button", { name: "Undo" }).click();
  await huge.waitFor();
  step("something removed can be had back");

  // The mill.
  await press("Router", "It is empty");
  await app.locator("#files").setInputFiles([file("plate.nc", plate)]);
  await go.waitFor({ timeout: 30000 });
  await go.click();
  await press("Router", "Home");
  await card("Router").getByRole("button", { name: "Start cutting" }).waitFor({ timeout: 60000 });
  await card("Router").getByRole("button", { name: "Move or set the zero" }).click();
  await sheet.getByRole("button", { name: "by 10 mm" }).click();
  for (const way of ["X →", "↑ Y"]) { await sheet.getByRole("button", { name: way }).click(); await page.waitForTimeout(400); }
  await picture("mill");
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await page.waitForTimeout(500);
  await sheet.getByRole("button", { name: "Go", exact: true }).click();
  await sheet.getByText(/Z 5\.0/).waitFor({ timeout: 60000 }).catch(() => {});
  await page.waitForTimeout(1000);
  await sheet.getByRole("button", { name: "Done" }).click();
  await press("Router", "Start cutting");
  await card("Router").getByText("Put in tool 1").waitFor({ timeout: 60000 });
  await picture("tool");
  await press("Router", "Carry on");
  await card("Router").getByText("is done").waitFor({ timeout: 90000 });
  step("a mill is homed, zeroed and touched off, asks for its tool, and cuts");

  // A wire comes off while a printer is hot.
  await press("Ada", "Change the filament");
  await sheet.getByRole("button", { name: "Load PETG" }).click();
  await sheet.getByText(/Warming|Pushing|Take the old/).first().waitFor();
  await fetch(`http://localhost:${port}/bed/0/sensor`);
  await card("Ada").getByText("The nozzle sensor is not reading").waitFor({ timeout: 10000 });
  await app.locator("#layer").waitFor({ state: "hidden" });
  await picture("stopped");
  step("a sensor that comes loose turns everything off and says so");

  // Everything is as it was after a restart.
  running.device.kill();
  await new Promise((r) => running.device.once("exit", r));
  running = await start(port);
  await page.goto(`http://localhost:${port}/?room=http://localhost:${port}`);
  await page.click("#unlock");
  await page.click("#device0");
  await card("Router").waitFor({ timeout: 30000 });
  await app.getByText("All made").waitFor();
  await app.locator(".package", { hasText: "clip" }).waitFor();
  await card("Bo").getByText("blue PLA").waitFor();
  step("the queue, the files and what is loaded are still there after a restart");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: join(pictures || dir, "failure.png") }).catch(() => {});
  if (running) console.log(running.said().split("\n").slice(-6).join("\n"));
} finally {
  await browser.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
