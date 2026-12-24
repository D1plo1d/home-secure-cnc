// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The slicer in the app, in WebKit (Safari's engine) or Chromium, in a frame as
// locked down as the one it runs in. The device is a stand-in of a few lines:
// `tools/shop-sim/slice.mjs` has the real one, which WebKit cannot reach here.
//
//   cargo run --release -p hs-slicer --features pack --example files -- <dir>
//   BROWSER=webkit node web/slicer/test.mjs <dir> [pictures dir]

import { mkdirSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [dir, pictures] = process.argv.slice(2), name = process.env.BROWSER || "webkit";
function loadPlaywright() {
  for (const base of [import.meta.url, "file:///opt/npm-tools/node_modules/"]) {
    for (const from of ["playwright", "playwright-core"]) { try { return createRequire(base)(from); } catch {} }
  }
  throw new Error("Playwright not found: npm i playwright");
}
const check = (condition, what) => { if (!condition) throw new Error(`failed: ${what}`); };

const printer = (called, model, cura, size) => ({
  name: called, kind: "printer", model, cura, size, min: [0, 0, 0], nozzle: 400, finest: 80, heat: [290, 110], slicing: "", own: true, way: 100, resting: false, loaded: { kind: "PETG", colour: "#2f6fc4" }, work: { is: "clear" },
  live: { state: "idle", heat: [22, 22], want: [0, 0], homed: true, pos: [0, 0, 0], zero: [0, 0, 0], at: 0, len: 0, speed: 1, layer: 0, job: false, pressed: 0 },
});
const shop = { rev: 1, slicer: true, interfaces: ["1.0.0"], pack: { here: true, name: "Cura", version: "5", serial: 1, interface: "1.0.0", sha: "00".repeat(32), len: 9e5 }, most: 2, stations: [printer("Ada", "Creality Ender-3", "creality_ender3", [250, 250, 250]), printer("Bo", "Homemade", "custom", [180, 180, 180])], packages: [], files: [] };
const files = [], packages = [];
function device(request) {
  const r = Buffer.from(request), text = (at) => r.subarray(at + 1, at + 1 + r[at]).toString();
  const done = (...more) => [...Buffer.concat([Buffer.from([0]), ...more])];
  const u32 = (v) => { const b = Buffer.alloc(4); b.writeUInt32BE(v); return b; };
  switch (r[1]) {
    case 0: return done(Buffer.from(JSON.stringify(shop)));
    case 1: files.push({ name: text(6), bytes: Buffer.alloc(r.readUInt32BE(2)) }); return done(u32(files.length));
    case 2: r.copy(files[r.readUInt32BE(2) - 1].bytes, r.readUInt32BE(6), 10); return done();
    case 3: return done(Buffer.from("{}"));
    case 4: packages.push(r); return done(u32(1));
    case 16: return done(); // no barcode was ever learned
    case 11: { const all = readFileSync(join(dir, text(6))), at = r.readUInt32BE(2); return done(u32(all.length), all.subarray(at, at + 32768)); }
  }
  return [1];
}

function cube(w, d, h) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], out = Buffer.alloc(84 + 50 * 12);
  out.writeUInt32LE(12, 80);
  let n = 0;
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) {
    for (const t of [[a, b, c], [a, c, e]]) { t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * n + 12 + 4 * k)); n += 1; }
  }
  return out;
}

// The page around the app: what `home-safe`'s boot.js does with it, and no more.
const html = readFileSync(join(dir, "app.html"), "utf8");
const page = `<!doctype html><meta name="viewport" content="width=device-width"><style>body{margin:0}iframe{border:0;width:100vw;height:100vh}</style><iframe id="app" sandbox="allow-scripts"></iframe><script>
  const frame = document.getElementById("app");
  addEventListener("message", async (e) => {
    if (e.source !== frame.contentWindow || e.data?.homeSecure !== 1 || !e.data.id) return;
    // Nothing is kept here.
    if (!e.data.request) return frame.contentWindow.postMessage({ homeSecure: 1, id: e.data.id, response: null }, "*");
    frame.contentWindow.postMessage({ homeSecure: 1, id: e.data.id, response: new Uint8Array(await device([...e.data.request])) }, "*");
  });
  fetch("app.html").then((r) => r.text()).then((html) => { frame.srcdoc = html; });
</script>`;
const server = createServer((q, a) => { a.setHeader("Content-Type", "text/html; charset=utf-8"); a.end(q.url === "/app.html" ? html : page); });
await new Promise((r) => server.listen(0, "127.0.0.1", r));

const browser = await loadPlaywright()[name].launch(name === "chromium" && !process.env.CI ? { executablePath: "/usr/bin/google-chrome", args: ["--no-sandbox"] } : {});
let failed = false, tab;
try {
  tab = await (await browser.newContext({ viewport: { width: 390, height: 844 } })).newPage();
  tab.on("pageerror", (e) => { console.log(`    page exception: ${e.message}`); failed = true; });
  tab.on("console", (m) => { if (m.type() === "error") console.log(`    console: ${m.text()}`); });
  await tab.exposeFunction("device", device);
  await tab.goto(`http://127.0.0.1:${server.address().port}/`);
  const app = tab.frameLocator("#app"), prep = app.frameLocator("#slicer").locator("#prepare"), button = (label) => prep.locator("#prep-actions").getByRole("button", { name: label });
  await app.getByText(/Source: github.com\/\S+, version [0-9a-f]{12}/).waitFor({ timeout: 30000 });
  await app.getByText("Ready").first().waitFor({ timeout: 30000 });
  await app.locator("#files").setInputFiles({ name: "block.stl", mimeType: "model/stl", buffer: cube(20, 15, 6) });
  await button("Slice").waitFor({ timeout: 60000 });
  await prep.getByText("20 × 15 × 6 mm").waitFor();
  console.log(`ok  ${name}: the slicer runs in the app's locked frame, and opens a model`);
  await button("Slice").click();
  await button("Print it").waitFor({ timeout: 120000 });
  if (pictures) { mkdirSync(pictures, { recursive: true }); await tab.waitForTimeout(500); await tab.screenshot({ path: join(pictures, `${name}.png`) }); }
  await button("Print it").click();
  await prep.waitFor({ state: "detached", timeout: 60000 });
  check(files.length === 2 && packages.length === 1, "a file for each kind of printer, in one package");
  for (const model of ["Homemade", "Creality Ender-3"]) {
    const file = files.find((f) => f.name.includes(model)), gcode = file?.bytes.toString() ?? "";
    check(gcode.includes(`;TARGET_MACHINE.NAME:${model}\n`) && gcode.includes(";filament_type = PETG") && gcode.includes("M109 S") && gcode.trimEnd().endsWith(";End of Gcode"), `${model}: whole G-code for it`);
    const metres = +/;Filament used: ([\d.]+)m/.exec(gcode)[1];
    // 1.8 cm³ of which about half is plastic, as filament of 1.75 mm.
    check(metres > 0.2 && metres < 0.75, `${model}: ${metres} m of filament is about right`);
  }
  console.log(`ok  ${name}: it slices for both kinds of printer, and all of the G-code arrives`);
  await app.getByRole("button", { name: "More about Ada" }).click();
  await app.locator("#sheet").getByRole("button", { name: "Change", exact: true }).click();
  await app.locator("#scan").setInputFiles(join(dirname(fileURLToPath(import.meta.url)), "../../tools/shop-sim/pictures/spool-known.jpg"));
  await app.locator("#sheet").getByText("Prusament PLA Prusa Galaxy Black").waitFor({ timeout: 30000 });
  console.log(`ok  ${name}: a photo of a spool's barcode says what is on it`);
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (pictures) await tab?.screenshot({ path: join(pictures, `${name}-failure.png`) }).catch(() => {});
} finally {
  await browser.close();
  server.close();
}
process.exit(failed ? 1 : 0);
