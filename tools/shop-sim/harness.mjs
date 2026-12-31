// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What the browser tests of the workshop share: the simulator, a real Chrome
// with a passkey, and setting the workshop up as a new device.

import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync } from "node:fs";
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
/** What is on the page is said, too, where a test has failed: whoever reads the log cannot see the picture. */
export const picture = async (page, name) => {
  if (/(^|-)failed$/.test(name)) for (const frame of page.frames()) {
    // One that is busy for good, or whose process is gone, does not answer: that is worth knowing, too.
    const is = await Promise.race([frame.evaluate(() => document.body.innerText).catch((error) => `(${error.message.split("\n")[0]})`), new Promise((ok) => setTimeout(ok, 3000, "(it does not answer)"))]);
    console.log(`--- on the page, ${frame.name() || frame.url().slice(0, 40)}: ${is.replace(/\s*\n\s*/g, " | ").slice(0, 2500)}`);
  }
  if (pictures) { await page.waitForTimeout(400); await page.screenshot({ path: join(pictures, `${String(++shots).padStart(2, "0")}-${name}.png`) }); }
};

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
 * Opens the page of a device that was off. In CI Chrome once waited without an end for one that had only just started, and
 * nobody knows why: then it is loaded once more, as a person would, and the test says that it was.
 */
export async function reopen(page, port) {
  const address = `http://localhost:${port}/?room=http://localhost:${port}`;
  try { await page.goto(address, { timeout: 15000 }); } catch (error) {
    if (!/Timeout/.test(error.message)) throw error;
    console.log("    the page did not come in 15 s, and is loaded once more");
    await page.goto(address);
  }
}

/**
 * Opens Chrome and sets the workshop up. `wrong(text)` hears of errors in the page.
 * `address` is what to open, if not what the simulator says for this computer;
 * `prepare(page)` is called before it is. No test reaches the internet: where the slicers are
 * published nothing answers, unless a test puts something there with `publish`.
 */
export async function visit(running, wrong, address, prepare) {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", args: ["--no-sandbox", "--enable-unsafe-swiftshader", "--no-proxy-server"] });
  const wide = process.env.WIDE ? { width: 1280, height: 800 } : { width: 390, height: 844 };
  const context = await browser.newContext({ viewport: wide, deviceScaleFactor: 1, colorScheme: process.env.SCHEME || "light", locale: process.env.LOCALE || "en-US" });
  // What the app says in passing, such as that something was refused, is gone by the time that a test finds nothing happened.
  await context.addInitScript(() => addEventListener("DOMContentLoaded", () => { const it = document.getElementById("toast"); if (it) new MutationObserver(() => console.info(`said: ${it.innerText}`)).observe(it, { childList: true }); }));
  await context.route(PUBLISHED, (r) => r.abort("internetdisconnected"));
  if (process.env.MISSED) await missed(context);
  const page = await context.newPage();
  page.on("crash", () => console.log("    the page's process is gone"));
  page.on("pageerror", (e) => { console.log(`    page exception: ${e.message}`); wrong(e.message); });
  page.on("console", (m) => { if (m.type() === "error" || m.text().startsWith("said: ")) console.log(`    console: ${m.text()}`); });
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
const PUBLISHED = /^https:\/\/(raw\.githubusercontent\.com|cdn\.jsdelivr\.net)\//;
/**
 * With `MISSED=<file>`: whatever is on a page during a test and has no translation is added to that file, and the page is left
 * as it is. All that these tests see is looked at so, the slicers' pages too, and what the firmware says.
 */
async function missed(context) {
  const root = join(import.meta.dirname, "../.."), read = (name) => readFileSync(join(root, name), "utf8"), known = new Set();
  const words = Object.fromEntries(read("words/de.tsv").split("\n").filter(Boolean).map((line) => line.split("\t")));
  await context.exposeBinding("hsMissed", (_, text) => { if (!known.has(text)) appendFileSync(process.env.MISSED, `${text}\n`); known.add(text); });
  await context.addInitScript(`${read("home-safe/web/words/units.js")}\n${read("home-safe/web/words/words.js")}
    { const into = hsWords({ words: ${JSON.stringify(words)}, names: () => new Set() }), told = new Set();
    setInterval(() => { if (document.documentElement?.lang !== "en" && document.documentElement?.lang) return; into.page(document.documentElement.cloneNode(true)); for (const it of into.missed) if (!told.has(it)) { told.add(it); hsMissed(it); } }, 300); }`);
}
export const RELEASES = join(import.meta.dirname, "../../web/slicer/releases");
/**
 * Has the slicers and lists of this repository be where they are published, or, by the name of
 * the file, what `other` says instead: bytes, or null for none. `on`: which hosts answer. What
 * is asked for is in the list that this returns; `shut()` cuts it off again.
 */
export async function publish(page, other = {}, on = /raw\.githubusercontent/) {
  const asked = [], cors = { "Access-Control-Allow-Origin": "*" };
  await page.unroute(PUBLISHED);
  await page.route(PUBLISHED, (r) => {
    const url = r.request().url(), [, place, name] = url.match(/([\d.]+)\/([^/]+)$/), at = join(RELEASES, place, name);
    asked.push(url);
    if (!on.test(url)) return r.abort("internetdisconnected");
    const body = name in other ? other[name] : existsSync(at) ? readFileSync(at) : null;
    return body ? r.fulfill({ body, headers: cors }) : r.fulfill({ status: 404, headers: cors });
  });
  asked.shut = () => page.unroute(PUBLISHED);
  return asked;
}
/** Fills in the network for a device that is being set up. */
export async function fillIn(page, name) {
  await page.fill("#name", name);
  // Asked once: after that the page has them.
  if (await page.isVisible("#network")) {
    await page.fill("#network", "Any Network");
    await page.fill("#password", "any password");
  }
  await page.click("#send");
}
export const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });

/**
 * Answers everything that the setup screen still needs: `answers` by what it asks, and
 * nothing else may be asked. What the printer would help to measure is said too if it is
 * among them. Returns what was asked.
 */
export async function answer(app, answers) {
  const asked = [];
  // What drives its motors has an answer already. It says what else is asked.
  const mains = app.locator(`#su-mains [data-v="${answers.mains}"][aria-pressed="false"]`);
  if (await app.locator("[data-typing]").count()) await app.locator("[data-typing]").click();
  for (let n = 0; n < 60; n += 1) {
    if (await mains.count()) await mains.click();
    const next = await app.locator("#setup").evaluate((root, given) => {
      for (const at of root.querySelectorAll('#su-needs [id^="su-"], #su-later [id^="su-"]')) {
        const id = at.id.slice(3);
        if (at.closest("#su-later") && !given.includes(id)) continue;
        // Whoever says where a switch is says by that at which end.
        if (id.startsWith("side-") && given.includes(id.replace("side", "end"))) continue;
        if (at.matches("input, select") ? !at.value : !at.querySelector('[aria-pressed="true"]')) return { id, kind: at.tagName };
      }
      return null;
    }, Object.keys(answers));
    if (!next) return asked;
    if (!(next.id in answers)) throw new Error(`failed: it asks for ${next.id}, which was not expected`);
    asked.push(next.id);
    const at = app.locator(`#su-${next.id}`), value = String(answers[next.id]);
    if (next.kind === "INPUT") await at.fill(value);
    else if (next.kind === "SELECT") await at.selectOption(value);
    else await at.locator(`[data-v="${value}"]`).click();
  }
  throw new Error("failed: it goes on asking");
}
/** Has each of these motors move, and says that it went the right way. */
export async function tryMotors(app, motors) {
  for (const k of motors) {
    const right = app.locator(`[data-right="${k}"]`);
    // A tap just as the last one still turns does nothing, and a person taps again.
    for (let n = 0; n < 5 && !await right.count(); n += 1) {
      await app.locator(`[data-nudge="${k}"]:enabled`).click({ timeout: 20000 });
      await right.waitFor({ timeout: 4000 }).catch(() => {});
    }
    await right.click({ timeout: 20000 });
  }
}
/** Tries the motors and switches of machine `i` as a person would, and lets it find its place. */
export async function tryOut(app, port, i, { motors = 4, right = [0, 1, 2, 3], paper = true } = {}) {
  await fetch(`http://localhost:${port}/bed/${i}/switches`);
  if (await app.locator("#setup").getByText("Filament switch").count()) for (let n = 0; n < 2; n += 1) {
    await fetch(`http://localhost:${port}/bed/${i}/filament`);
    await new Promise((r) => setTimeout(r, 1500));
  }
  // Until it has let go of them.
  await new Promise((r) => setTimeout(r, 2200));
  await tryMotors(app, right.filter((k) => k < motors));
  // A tap just as the last motor still turns does nothing, and a person taps again.
  for (let n = 0; n < 5; n += 1) {
    await app.locator("[data-home]:enabled").click({ timeout: 30000 });
    const goes = await app.locator("body").evaluate(async (_, i) => {
      for (let k = 0; k < 30; k += 1) {
        const { homed, state } = shop.stations[i].live;
        if (homed || state !== "idle") return true;
        await new Promise((r) => setTimeout(r, 100));
      }
      return false;
    }, i);
    if (goes) break;
  }
  await app.locator("[data-home]:enabled", { hasText: "Home again" }).waitFor({ timeout: 90000 }).catch(async (error) => {
    const live = await app.locator("body").evaluate((_, i) => JSON.stringify(shop.stations[i].live), i);
    throw new Error(`${error.message}: ${live}`);
  });
  if (!paper) return;
  await app.locator('[data-paper="start"]:enabled').click();
  await app.locator('[data-paper="set"]').waitFor({ timeout: 30000 });
  const live = () => app.locator("body").evaluate((_, i) => shop.stations[i].live, i);
  // It goes over the middle first, and only then listens.
  await new Promise((r) => setTimeout(r, 1200));
  for (let n = 0; ; n += 1) {
    if (n > 80) throw new Error("failed: it does not come down");
    let now = await live();
    for (; now.moving; now = await live()) await new Promise((r) => setTimeout(r, 60));
    const up = now.pos[2]; if (up <= 0.05) break;
    const by = up > 61 ? -50 : up > 13 ? -10 : up > 1.05 ? -1 : up > 0.12 ? -0.1 : -0.02;
    await app.locator(`[data-lower="${by}"]:enabled`).click({ timeout: 30000 });
    for (let k = 0; k < 30 && (now.moving || now.pos[2] > up + by / 2); k += 1) { await new Promise((r) => setTimeout(r, 60)); now = await live(); }
  }
  await app.locator('[data-paper="set"]:enabled').click();
  await app.locator('[data-step="height"] .ok').waitFor({ timeout: 20000 });
}
