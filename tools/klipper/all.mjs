// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Takes every printer.cfg that comes with Klipper as somebody would who keeps the printer's own
// board, through the app and into the firmware's own reading of it, and says which are refused.
//
//   node tools/klipper/all.mjs <the example `reads` of hs-boards> [part of a name] [-v]

import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = new URL("../..", import.meta.url).pathname;
await import(`${root}web/shop-app/setup.js`);
const { parse, wire, write } = globalThis.hsSetup;
const [reads, ...more] = process.argv.slice(2), tells = more.includes("-v"), part = more.find((one) => one !== "-v") ?? "";
const from = join(process.env.KLIPPER ?? `${root}target/klipper`, "config"), to = mkdtempSync(join(tmpdir(), "all-"));

const names = readdirSync(from).filter((name) => /^(printer|generic|kit|example)-.*\.cfg$/.test(name) && name.includes(part));
const left = new Map();
for (const name of names) {
  const config = parse(readFileSync(join(from, name), "utf8"), true);
  // Which wire each of its boards is on.
  const boards = Object.keys(config).filter((section) => /^mcu(\s|$)/.test(section));
  boards.forEach((board, i) => { if (!config[board].canbus_uuid) config[board].serial = ["uart1", "uart2", "usb"][i]; });
  left.set(name, wire(config, false).map(([what, why]) => `${what} (${why})`));
  // What a person is asked, as nobody can know it from such a file.
  config.home_secure = { filament_path: "100", ...(Number(config.stepper_z?.position_max) >= 10000 ? { belt_clear: "100" } : {}) };
  const text = write(config);
  writeFileSync(join(to, name), text);
  if (tells) console.log(text);
}
const said = execFileSync(reads, names.map((name) => join(to, name)), { encoding: "utf8" }).trim().split("\n");
rmSync(to, { recursive: true });
let refused = 0;
for (const line of said) {
  const [path, what, why] = line.split("\t"), name = path.split("/").pop();
  if (what !== "ok") { refused += 1; console.log(`${name}: [${what}] ${why}`); }
  if (left.get(name).length) console.log(`${name}: left out: ${left.get(name).join(", ")}`);
}
console.log(`${names.length} printers, ${refused} refused`);
