// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What the browser tests of the workshop share: the simulator, a real Chrome
// with a passkey, and setting the workshop up as a new device.

import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

export const [dist, simulator, pictures] = process.argv.slice(2);
if (!dist || !simulator) {
  console.error("usage: node <test>  <bootstrap dist dir> <shop-sim binary> [pictures dir]");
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
export const check = (condition, what) => { if (!condition) throw new Error(`failed: ${what}`); };
export const step = (name) => console.log(`ok  ${name}`);
if (pictures) mkdirSync(pictures, { recursive: true });
let shots = 0;
export const picture = async (page, name) => { if (pictures) { await page.waitForTimeout(400); await page.screenshot({ path: join(pictures, `${String(++shots).padStart(2, "0")}-${name}.png`) }); } };

export const dir = mkdtempSync(join(tmpdir(), "shop-"));
/** Starts a device. `called` and `env` are for one of several. */
export async function start(port = 0, more = [], called = "", env = {}) {
  const device = spawn(simulator, ["--site", dist, "--state", join(dir, `${called}device.txt`), "--http-port", String(port), ...more], {
    stdio: ["pipe", "pipe", "pipe"],
    env: { ...process.env, SHOP_MACHINES: process.env.SHOP_MACHINES ?? "ada,bo,router", SHOP_SPEED: process.env.SHOP_SPEED || "15", SHOP_DIR: join(dir, `${called}shop`), ...env },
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

/**
 * Opens Chrome and sets the workshop up. `wrong(text)` hears of errors in the page.
 * `address` is what to open, if not what the simulator says for this computer;
 * `prepare(page)` is called before it is.
 */
export async function visit(running, wrong, address, prepare) {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", args: ["--no-sandbox", "--enable-unsafe-swiftshader", "--no-proxy-server"] });
  const wide = process.env.WIDE ? { width: 1280, height: 800 } : { width: 390, height: 844 };
  const context = await browser.newContext({ viewport: wide, deviceScaleFactor: 1, colorScheme: process.env.SCHEME || "light" });
  const page = await context.newPage();
  page.on("pageerror", (e) => { console.log(`    page exception: ${e.message}`); wrong(e.message); });
  page.on("console", (m) => { if (m.type() === "error") console.log(`    console: ${m.text()}`); });
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", ctap2Version: "ctap2_1", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true, hasPrf: true } });
  await prepare?.(page);
  await page.goto(address || running.said().match(/^\s+(http:\/\/localhost:\S+)$/m)[1]);
  await page.click("#passkey");
  await page.waitForSelector("#backupCode");
  await page.check("#savedCode");
  await page.click("#saved");
  await fillIn(page, "workshop");
  const app = page.frameLocator("#app");
  await app.locator("#stations .card, #more .card").first().waitFor({ timeout: address ? 60000 : 30000 });
  return { browser, page, app };
}
/** Fills in the network for a device that is being set up. */
export async function fillIn(page, name) {
  await page.fill("#network", "Any Network");
  await page.fill("#password", "any password");
  await page.fill("#name", name);
  await page.click("#send");
}
export const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
