// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Nothing about a printer is made up. Every printer that the app knows is chosen on
// the real screen: each value that is filled in has to be in Klipper's settings for
// exactly that one, or in Cura's for it, and everything else has to be asked for.
//
//   node tools/shop-sim/presets.mjs <bootstrap dist dir> <shop-sim binary>

import { check, start, step, visit } from "./harness.mjs";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const web = join(dirname(fileURLToPath(import.meta.url)), "../../web");
const klipper = JSON.parse(readFileSync(join(web, "printers/klipper.json"), "utf8"));
const cura = JSON.parse(gunzipSync(readFileSync(join(web, "slicer/cura/printers.json.gz"))));
const says = (id, key) => { const v = cura[id]?.overrides?.[key], n = v?.default_value ?? v?.value; return typeof n === "string" && /^-?[\d.]+$/.test(n) ? Number(n) : n; };
const flat = (text) => { const out = {}; let s = ""; for (const line of text.split("\n")) { const head = /^\[(.+)\]/.exec(line), at = /^(\w+): (.*)$/.exec(line); if (head) s = head[1]; else if (at) out[`${s}.${at[1]}`] = at[2]; } return out; };

let running, browser, page, app, failed = false;
try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1" });
  running = await start();
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.locator("#su-find").waitFor({ timeout: 30000 });

  // What the screen has, and what it asks for, for each of them and each way to move.
  const all = await app.locator("body").evaluate(async () => {
    const root = document.getElementById("setup"), out = [], pause = () => new Promise((r) => setTimeout(r, 0));
    const tap = async (data) => { const b = document.createElement("button"); Object.assign(b.dataset, data); root.lastElementChild.append(b); b.click(); await pause(); };
    const seen = (more) => out.push({
      ...more, title: root.querySelector(".big").textContent, settings: document.getElementById("su-config").value, problem: document.getElementById("su-problem").textContent,
      asks: [...root.querySelectorAll('#su-needs [id^="su-"]')].filter((at) => (at.matches("input, select") ? !at.value : !at.querySelector('[aria-pressed="true"]'))).map((at) => at.id.slice(3)),
    });
    for (const [id] of (await printerBook()).list) {
      await tap({ model: id });
      const which = [...root.querySelectorAll("[data-which]")].map((b) => b.dataset.which);
      for (const k of which.length ? which : [""]) {
        if (which.length) { await tap({ model: id }); await tap({ which: k }); }
        const how = [...root.querySelectorAll('[data-set="how"]')].map((b) => b.dataset.v);
        seen({ id, which: k, how: "" });
        for (const v of how) { await tap({ set: "how", v }); seen({ id, which: k, how: v }); }
      }
    }
    return out;
  });
  check(all.length > 1500, `every printer was looked at (${all.length})`);

  const wrong = [], known = new Set(), few = [];
  for (const { id, which, how, settings, asks, problem } of all) {
    const has = flat(settings), files = klipper.of[id] || [], file = which === "none" ? undefined : files[Number(which) || 0], bad = (what) => wrong.push(`${id} ${which} ${how}: ${what}`);
    const [w, d, h] = ["machine_width", "machine_depth", "machine_height"].map((k) => says(id, k));
    if (problem) bad(problem);
    if (id === "custom") { if (!how && Object.keys(has).length) bad(`has ${JSON.stringify(has)}`); continue; }
    const from = file ? { ...flat(klipper.configs[file.config].settings), ...(file.set || {}) } : {};
    for (const [key, v] of Object.entries(has)) {
      const [section, name] = key.split(".");
      // What was in doubt is not filled in, and how the drivers are set nobody knows.
      if (file?.ask?.includes(key) || name === "microsteps") { bad(`${key} is filled in: ${v}`); continue; }
      if (from[key] === v) continue;
      const sourced = {
        "extruder.nozzle_diameter": !file && Number(v) === says(id, "machine_nozzle_size"),
        "stepper_x.position_max": !file && Number(v) === w, "stepper_y.position_max": !file && Number(v) === d,
        "stepper_z.position_max": !file && (Number(v) === h || !!cura[id].belt),
        "printer.kinematics": !file && v === how, "printer.print_radius": Number(v) >= w / 2,
        "home_secure.bed_size": v === String(w) || v.startsWith(`${w}, `),
      }[key];
      // These are found out on the machine itself before it gets anything to make.
      const tried = ["endstop_pin", "dir_pin"].includes(name) && !file || name === "z_offset" && v === "0";
      if (!sourced && !tried) bad(`${key} is made up: ${v}`);
    }
    // Whatever it needs is there or asked for.
    const there = (key, ...ids) => { if (!(key in has) && !ids.some((id) => asks.includes(id))) bad(`${key} is neither there nor asked for`); };
    if (!file && !how) { if (!asks.includes("how")) bad("does not ask how it moves"); continue; }
    const delta = has["printer.kinematics"] === "delta", belt = asks.includes("clear");
    for (const s of delta ? ["stepper_a"] : ["stepper_x", "stepper_y", "stepper_z"]) there(`${s}.rotation_distance`, `turn-${s.at(-1)}`);
    there("extruder.rotation_distance", "turn-e"); there("extruder.nozzle_diameter", "nozzle"); there("extruder.sensor_type", "sensor-nozzle"); there("extruder.max_temp", "max-nozzle"); there("extruder.control", "control-nozzle");
    there("home_secure.filament_path", "path"); there("printer.max_velocity", "speed"); there("printer.max_accel", "accel");
    if (!asks.includes("microsteps")) bad("does not ask for microsteps");
    if (!file && !asks.includes("steps")) bad("does not ask for the steps of its motors");
    if (delta) { there("stepper_a.arm_length", "arm"); there("printer.delta_radius", "radius"); there("printer.print_radius", "size0"); there("stepper_a.position_endstop", "size2"); } else {
      there("stepper_x.position_max", "size0"); there("stepper_y.position_max", "size1"); there("stepper_z.position_max", "size2"); there("printer.max_z_velocity", "speed-z");
      if (!asks.includes("size0")) there("stepper_x.position_endstop", "end-x");
      if (!asks.includes("size1")) there("stepper_y.position_endstop", "end-y");
      if (!belt && !has["stepper_z.endstop_pin"]) there("stepper_z.endstop_pin", "feels");
    }
    if (has["heater_bed.sensor_type"] === undefined && Object.keys(from).some((k) => k.startsWith("heater_bed."))) there("heater_bed.sensor_type", "sensor-bed");
    if (!file && says(id, "machine_heated_bed") === undefined && !asks.includes("heated")) bad("does not ask whether the bed is heated");
    if (file) { known.add(id); few.push(asks.length); }
  }
  for (const line of wrong.slice(0, 30)) console.log(`    ${line}`);
  check(!wrong.length, `${wrong.length} values without a source`);
  few.sort((a, b) => a - b);
  console.log(`    ${new Set(all.map((one) => one.id)).size} printers, ${known.size} with Klipper's settings, which ask for ${few[0]} to ${few.at(-1)} things, ${few[few.length >> 1]} on most; the others for ${Math.min(...all.filter((o) => o.how && o.id !== "custom").map((o) => o.asks.length))} to ${Math.max(...all.filter((o) => o.how).map((o) => o.asks.length))}`);
  step("no printer has a value that nobody wrote down for exactly that one, and what is missing is asked for");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
