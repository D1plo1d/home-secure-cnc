// SPDX-License-Identifier: AGPL-3.0-or-later
// Has printers print that were bought like that: with the settings and macros that their makers have
// published, read by the app as if somebody had pasted them, and with Klipper's own code on their
// boards (`tools/own-board/build.sh`), in simulation. The files are fetched, as they are not ours:
//   node tools/own-board/makers.mjs [--fetch]
// `--fetch` does no more than that. Needs `cargo build --release -p motion-sim --example own` before.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const only = process.argv[2] === "--fetch", kept = "target/makers";
(0, eval)(readFileSync("web/shop-app/setup.js", "utf8"));
const { parse, wire, write } = globalThis.hsSetup;

/** Squares on top of each other, as a slicer writes them, with a pause: `lines(layer)` has where the corners are. */
const print = (layers, lines) => Array.from({ length: layers }, (_, layer) => `${layer === 8 ? "PAUSE\n" : ""}${lines(layer).join("\n")}`).join("\n");
const PRINTERS = [
  {
    name: "Sovol SV08",
    from: ["https://github.com/Sovol3d/SV08.git", "a60644875f8c756d20b3828c9416518b414b5491"],
    files: ["printer", "Macro", "plr"].map((file) => `home/sovol/printer_data/config/${file}.cfg`),
    // The mainboard on a serial wire, and the head on the USB port. Which one that is the app asks.
    says: (c) => { c.mcu.serial = "uart1"; c.mcu.baud = 1000000; c["mcu extra_mcu"].serial = "usb"; c.home_secure = { filament_path: 60 }; },
    // How high the nozzle is, homing, levelling, measuring and heating are all in the maker's macros.
    job: `_CALIBRATION_ZOFFSET\nM140 S65\nM104 S200\nSTART_PRINT\nM83\nG92 E0\n${print(15, (layer) => [
      `G0 X150 Y150 Z${(0.2 * (layer + 1)).toFixed(2)} F18000`, "G1 E0.8 F1800",
      ...[[210, 150], [210, 210], [150, 210], [150, 150]].map(([x, y]) => `G1 X${x} Y${y} E2 F9000`), "G1 E-0.8 F1800"])}\nEND_PRINT\n`,
    shakes: "G28\nSHAPER_CALIBRATE\n",
  },
  {
    name: "IdeaFormer IR3 V2",
    from: ["https://github.com/dborio/Ideaformer-IR3v2.git", "2891de44b6a8c3199464d1fe8f72f33088d4cb3a"],
    files: ["stock-printer.cfg"],
    // How uneven the belt was of whom these are from is loaded as by Klipper, and says nothing of this one.
    says: (c) => { delete c["bed_mesh default"]; c.home_secure = { filament_path: 60, belt_clear: 100, canbus: "pins" }; },
    // Y goes away from the belt, and Z along it.
    job: `M140 S60\nM104 S200\nPRINT_START\nM109 S200\nM83\nG92 E0\n${print(20, (layer) => [
      `G1 Z${(0.283 * layer).toFixed(3)} F1200`, "G0 X40 Y0.2 F12000",
      ...[[200, 0.2], [200, 10], [40, 10]].map(([x, y]) => `G1 X${x} Y${y} E4 F6000`)])}\nPRINT_END\n`,
    shakes: "RESONANCE_COMPENSATION\n",
  },
];

let bad = 0;
for (const { name, from: [url, commit], files, says, job, shakes } of PRINTERS) {
  const at = join(kept, commit.slice(0, 12)), git = (...args) => execFileSync("git", ["-C", at, ...args], { stdio: ["ignore", "ignore", "inherit"] });
  if (!existsSync(join(at, files[0]))) {
    // Only these files: the rest is gigabytes.
    mkdirSync(at, { recursive: true });
    git("init", "--quiet"); git("fetch", "--quiet", "--depth", "1", "--filter=blob:none", url, commit);
    git("checkout", "--quiet", commit, "--", ...files);
  }
  if (only) continue;
  const config = parse(files.map((file) => readFileSync(join(at, file), "utf8")).join("\n"), true), left = wire(config, true);
  says(config);
  const text = write(config), again = parse(text); wire(again, false);
  if (write(again) !== text) { console.log(`${name}: what the app keeps is not what it reads`); bad += 1; }
  writeFileSync(join(at, "kept.cfg"), text); writeFileSync(join(at, "job.gcode"), job); writeFileSync(join(at, "shakes.gcode"), shakes);
  const run = spawnSync("target/release/examples/own", [join(at, "kept.cfg"), join(at, "job.gcode")], { encoding: "utf8" });
  const said = run.stdout.trim().split("\n");
  console.log(`${run.status ? "FAILED" : "ok"}  ${name}${left.length ? `, without ${JSON.stringify(left)}` : ""}\n    ${said.slice(run.status ? -25 : -5).join("\n    ")}${run.stderr}`);
  bad += run.status ? 1 : 0;
  // The simulated head rings at 52 Hz along X, and at 37 along Y.
  const shook = spawnSync("target/release/examples/own", [join(at, "kept.cfg"), join(at, "shakes.gcode")], { encoding: "utf8" });
  const found = [["X", 52], ["Y", 37]].map(([axis, hertz]) => { const at = new RegExp(`${axis}: (\\S+) at ([\\d.]+) Hz`).exec(shook.stdout); return at && Math.abs(at[2] / hertz - 1) < 0.1 ? at[0] : null; });
  const right = !shook.status && !found.includes(null);
  console.log(right ? `    ${found.join(", ")}` : `FAILED  ${name} does not find out how its head shakes\n${shook.stdout}`);
  bad += right ? 0 : 1;
}
process.exit(bad ? 1 : 0);
