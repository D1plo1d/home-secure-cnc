// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A printer with a board on its print head, on a CAN bus: its printer.cfg is pasted, it is
// tried and prints, and then the cable comes off. The board runs Klipper's own code, from
// `tools/head-board/build.sh`, which has to have been built.
//
//   node tools/shop-sim/head.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { existsSync } from "node:fs";
import { answer, check, picture as shoot, start, step, tryOut, visit } from "./harness.mjs";

const UUID = "ef8cf24c2b30";
const CFG = `[mcu]
serial: /dev/serial/by-id/usb-Klipper_stm32f446xx
[mcu EBB]
canbus_uuid: 0123456789ab
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 5000
max_z_velocity: 15
max_z_accel: 300
[stepper_x]
step_pin: PF13
dir_pin: PF12
enable_pin: !PF14
rotation_distance: 40
microsteps: 16
endstop_pin: ^EBB:PB6
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_y]
step_pin: PG0
dir_pin: PG1
enable_pin: !PF15
rotation_distance: 40
microsteps: 16
endstop_pin: ^PG9
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_z]
step_pin: PF11
dir_pin: PG3
enable_pin: !PG5
rotation_distance: 8
microsteps: 16
endstop_pin: probe:z_virtual_endstop
position_min: -2
position_max: 200
homing_speed: 8
[probe]
pin: ^EBB:PB8
z_offset: 1.5
x_offset: 0
y_offset: 20
speed: 5
[extruder]
step_pin: EBB:PD0
dir_pin: EBB:PD1
enable_pin: !EBB:PD2
microsteps: 16
gear_ratio: 50:10
rotation_distance: 22.6789511
nozzle_diameter: 0.4
filament_diameter: 1.75
heater_pin: EBB:PB13
sensor_type: ATC Semitec 104GT-2
sensor_pin: EBB:PA3
pullup_resistor: 2200
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: 0
max_temp: 290
[tmc2209 extruder]
uart_pin: EBB:PB9
run_current: 0.65
sense_resistor: 0.110
stealthchop_threshold: 0
[heater_bed]
heater_pin: PA1
sensor_type: Generic 3950
sensor_pin: PF3
control: watermark
min_temp: 0
max_temp: 120
[fan]
pin: EBB:PA0
[heater_fan hotend_fan]
pin: EBB:PA1
[fan_generic aux]
pin: PA8
[neopixel hotend]
pin: EBB:PD3
[temperature_sensor EBB]
sensor_type: temperature_mcu
sensor_mcu: EBB
`;

/** A square of twelve layers, and what melts it. */
function square() {
  const out = [";TYPE:SKIRT", "M140 S60", "M104 S205", "G28", "M109 S205", "G90", "M83", "G92 E0"];
  for (let layer = 0; layer < 12; layer += 1) {
    out.push(`;LAYER:${layer}`, `G1 X100 Y100 Z${(0.2 * layer + 0.2).toFixed(2)} F9000`);
    if (layer === 1) out.push("M106 S255");
    for (const [x, y] of [[130, 100], [130, 130], [100, 130], [100, 100]]) out.push(`G1 X${x} Y${y} E1 F4800`);
    out.push("G1 E-0.8 F2100", "G1 X90 Y90 F9000", "G1 E0.8 F2100");
  }
  return [...out, "M107", "G1 Z30 F600", "M104 S0", "M140 S0", ""].join("\n");
}

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
const button = (name) => app.getByRole("button", { name });
const setup = () => app.locator("#setup");
const card = () => app.locator("#stations .card", { hasText: "Voron" }).first();
const station = () => app.locator("body").evaluate(() => shop.stations[0]);
const settings = () => app.locator("body").evaluate(async () => await ask("settings", { machine: 0 }));
async function until(what, is, seconds = 60) {
  for (let n = 0; n < seconds * 10; n += 1) {
    if (is(await station())) return;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`failed: ${what}: ${JSON.stringify((await station()).live)}`);
}

try {
  if (!existsSync(process.env.HEAD_BOARD || "target/head-board/board")) throw new Error("failed: tools/head-board/build.sh first");
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1" });
  running = await start();
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));

  await button(/^(Set up a printer|Add a machine)$/).click();
  await setup().getByRole("button", { name: "Another 3D printer", exact: true }).click();
  await app.locator("#su-name").fill("Voron");
  await setup().getByText("All settings, or a printer.cfg").click();
  await app.locator("#su-config").fill(CFG);
  await app.locator("#su-name").click();
  await picture("head-pasted");
  console.log(`    asks for: ${await answer(app, { path: 60 })}`);
  await button("Set it up").click();
  await setup().getByText("Check Voron").waitFor();
  const kept = await settings();
  for (const line of ["[mcu EBB]", "step_pin: EBB:PD0", "[tmc2209 extruder]", "uart_pin: EBB:PB9"]) check(kept.includes(line), `kept: ${line}\n${kept}`);
  check(!kept.includes("PF13"), "pins of the old board are left out");
  check(kept.includes("[fan_generic aux]\npin: gpio") && !kept.includes("neopixel") && !kept.includes("sensor_mcu"), `what else is wired to the head is left out:\n${kept}`);
  await setup().getByText(/Left out: hotend, EBB/i).waitFor();
  step("a printer.cfg with a board on the head is pasted, and the head's pins are kept");

  // Its address is somebody else's: the board that is there says which one it is.
  await until("the board that is there is heard", (s) => s.live.headless && s.live.heard === UUID);
  await button("Later").click();
  await card().getByText(`the board that answers is ${UUID}`).waitFor();
  await picture("head-other");
  await card().getByRole("button", { name: /More about/ }).click();
  await app.locator("#sheet").getByRole("button", { name: /settings/i }).first().click();
  await setup().getByText("All settings, or a printer.cfg").click();
  const text = await app.locator("#su-config").inputValue();
  await app.locator("#su-config").fill(text.replace("0123456789ab", UUID));
  await button(/^(Set it up|Save)$/).click();
  await setup().getByText("Check Voron").waitFor();
  await until("the head is there", (s) => !s.live.headless);
  step("a wrong address is told together with the right one");

  await tryOut(app, port, 0);
  await button("It works").click();
  await picture("head-works");
  step("its motors, its switches and its probe work over the bus");

  // ---- a print

  const bed = async (press = "") => (await fetch(`http://localhost:${port}/bed/0${press}`)).json();
  const put = async (name) => {
    await app.locator("#files").setInputFiles([{ name: `${name}.gcode`, mimeType: "text/plain", buffer: Buffer.from(square()) }]);
    const make = app.locator("#sheet").getByRole("button", { name: /^Make/ });
    await make.click({ timeout: 30000 });
  };
  const sheet = () => app.locator("#sheet");
  await card().getByRole("button", { name: "It is empty" }).click();
  await card().getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: "Change", exact: true }).click();
  const white = sheet().getByRole("button", { name: "white", exact: true });
  if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
  await sheet().getByRole("button", { name: "It is in there already" }).click();
  await card().getByText("white PLA").waitFor();
  await put("square");
  await picture("head-prints");
  await card().getByText("square is done").waitFor({ timeout: 180000 });
  // But for where filament is only pushed back in.
  const { lines } = await bed(), all = Array.from({ length: lines.length / 5 }, (_, k) => lines.slice(5 * k, 5 * k + 5));
  const xs = all.filter(([, b]) => b > 95).flatMap(([a, , c]) => [a, c]);
  check(all.length > 40 && Math.abs(Math.max(...xs) - 130) < 0.1 && Math.abs(Math.min(...xs) - 100) < 0.1, `the square is 30 mm wide: ${Math.min(...xs)} to ${Math.max(...xs)}`);
  await picture("head-done");
  step("it prints, with the filament's motor, the heater and the fan on the bus");

  // ---- the cable comes off in the middle of another

  await card().getByRole("button", { name: "It came out well" }).click();
  await put("second");
  await until("it prints", (s) => s.live.layer >= 3, 120);
  await bed("/cable");
  await card().getByText("The print head does not answer").waitFor({ timeout: 20000 });
  const off = (await station()).live;
  check(off.why === "head lost" && off.want.join() === "0,0" && !off.moving, `everything is off: ${JSON.stringify(off)}`);
  await picture("head-lost");
  await bed("/cable");
  await until("it is found again", (s) => !s.live.headless);
  step("without its cable everything is off, and it is found again when that is back");
} catch (error) {
  failed = true;
  console.error(error);
  if (page) await picture("failed").catch(() => {});
  if (running) console.error(running.said().slice(-1500));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
