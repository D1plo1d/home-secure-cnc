// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Machines without a print head: one with X, Y, Z and a bed that gets warm, and one of Klipper's `kinematics: none`,
// which has nothing but motors and pins that go by themselves. Their settings are pasted into the app, and files and
// lines make them do something.
//
//   node tools/shop-sim/bare.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, picture as shoot, start, step, tryOut, visit } from "./harness.mjs";

const MOVER = `
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 10
max_z_accel: 100
[stepper_x]
step_pin: PF0
dir_pin: PF1
enable_pin: !PD7
rotation_distance: 40
microsteps: 16
endstop_pin: ^PE5
position_endstop: 0
position_max: 200
[stepper_y]
step_pin: PF6
dir_pin: PF7
rotation_distance: 40
microsteps: 16
endstop_pin: ^PJ1
position_endstop: 0
position_max: 180
[stepper_z]
step_pin: PL3
dir_pin: PL1
rotation_distance: 8
microsteps: 16
endstop_pin: ^PD3
position_endstop: 0
position_max: 90
[heater_bed]
heater_pin: PH5
sensor_type: EPCOS 100K B57560G104F
sensor_pin: PK6
control: watermark
min_temp: 0
max_temp: 110
[mcu]
serial: /dev/ttyACM0
`;
const STILL = `
[printer]
kinematics: none
max_velocity: 300
max_accel: 3000
[manual_stepper arm]
step_pin: PF0
dir_pin: PF1
rotation_distance: 40
microsteps: 16
velocity: 20
accel: 500
[output_pin lamp]
pin: PH5
[temperature_sensor room]
sensor_type: DS18B20
serial_no: 28-0316a2794f1b
sensor_mcu: rpi
[temperature_sensor outside]
sensor_type: DS18B20
serial_no: 28-000005e2fdc3
[temperature_sensor nowhere]
sensor_type: DS18B20
serial_no: 12345678
[mcu]
serial: /dev/ttyACM0
`;

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "2" });
  running = await start();
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const setup = app.locator("#setup"), sheet = app.locator("#sheet"), button = (what) => app.getByRole("button", { name: what });
  const card = (name) => app.locator("#stations .card", { hasText: name }).first();
  const live = (i) => app.locator("body").evaluate((_, i) => shop.stations[i], i);
  const until = async (i, what, is) => { let now; for (let n = 0; n < 200; n += 1) { now = await live(i); if (is(now)) return now; await new Promise((r) => setTimeout(r, 100)); } throw new Error(`failed: ${what} (${JSON.stringify(now)})`); };
  const thing = (name) => (station) => (station.live.things || [])[station.things.findIndex((t) => t.is.endsWith(` ${name}`))] || [0, 0];
  const paste = async (name, text) => {
    await button(/^(Set up a printer|Add a machine)$/).click();
    await setup.getByRole("button", { name: "Another 3D printer", exact: true }).click();
    await app.locator("#su-name").fill(name);
    await setup.getByText("All settings, or a printer.cfg").click();
    await app.locator("#su-config").fill(text);
    await app.locator("#su-name").click();
    const asked = await answer(app, { mains: "here" });
    await setup.getByText("It has none of these").waitFor();
    await picture(`${name}-pasted`);
    await button("Set it up").click();
    await setup.getByText(`Check ${name}`).waitFor({ timeout: 20000 }).catch(async (error) => { throw new Error(`${error.message}: ${await app.locator("#su-problem").innerText().catch(() => "")}`); });
    return asked;
  };

  // ---- one that moves

  check(!(await paste("Mover", MOVER)).length, "nothing about a nozzle or filament is asked");
  check(await setup.getByText("Bed 2", { exact: false }).count() && !(await setup.getByText("Nozzle").count()) && !(await setup.getByText("Filament", { exact: true }).count()), "nor tried");
  await tryOut(app, port, 0, { motors: 3, paper: false });
  await button("It works").click();
  await picture("mover");
  await card("Mover").getByRole("button", { name: /More about/ }).click();
  check(!(await sheet.getByText("Rolls of filament").count()) && !(await sheet.getByText("Nozzle").count()), "its page has no filament");
  await sheet.locator("#heat1").fill("50");
  await sheet.getByRole("button", { name: "Set", exact: true }).click();
  await until(0, "the bed gets warm", (s) => s.live.want[1] === 50 && s.live.heat[1] > 30);
  await picture("mover-page");
  await sheet.getByRole("button", { name: "Done" }).click();
  step("a machine without a print head is set up, moves and heats its bed");

  // ---- one that nothing moves

  await paste("Still", STILL);
  check(!(await setup.locator("[data-home]").count()) && !(await setup.getByText("Move each motor").count()), "there is nothing to find");
  const wiring = await setup.locator("#su-wiring").innerText();
  check(/Room\s+its data wire on GPIO 7/.test(wiring) && /Outside\s+its data wire on GPIO 7/.test(wiring), `both sensors are on one wire (${wiring})`);
  check(/Left out: Nowhere\. A DS18B20 has a serial_no/.test(wiring), "and one whose number makes no sense is left out");
  await picture("Still-check");
  await button("It works").click();
  await card("Still").getByRole("button", { name: /More about/ }).click();
  await sheet.getByText("nothing for X, Y and Z").waitFor();
  await until(1, "the sensors say how warm it is", (s) => ["room", "outside"].every((name) => Math.abs(thing(name)(s)[0] - 22) < 1));
  await sheet.locator("#things .row", { hasText: "Room" }).getByText("22 °C").waitFor();
  check(!(await sheet.getByRole("button", { name: "Home", exact: true }).count()), "it has no buttons to move it");
  await sheet.getByRole("button", { name: /^Macros/ }).click();
  await sheet.locator("#say").fill("SET_PIN PIN=lamp VALUE=1");
  await page.keyboard.press("Enter");
  await until(1, "the lamp is on", (s) => thing("lamp")(s)[0] === 1);
  await sheet.locator("#say").fill("G1 X20 E5");
  await page.keyboard.press("Enter");
  await sheet.getByText(/cannot/).first().waitFor({ timeout: 10000 });
  await picture("still-page");
  await page.keyboard.press("Escape");
  step("one with nothing that moves it is set up, and does what a line says");

  // ---- a file for one of them

  await card("Still").getByRole("button", { name: "It is free" }).click();
  const moves = "G28\nG1 X20 Y20 Z10 F6000\nMANUAL_STEPPER STEPPER=arm MOVE=20\nSET_PIN PIN=lamp VALUE=0\nG4 P500\n";
  await app.locator("#files").setInputFiles([{ name: "wave.gcode", mimeType: "text/plain", buffer: Buffer.from(moves) }]);
  await app.getByRole("button", { name: "Make 1 part" }).click({ timeout: 20000 });
  await card("Still").getByText("wave is done").waitFor({ timeout: 60000 });
  await picture("still-done");
  await card("Still").getByRole("button", { name: "It may" }).click();
  check(thing("lamp")(await live(1))[0] === 0, "it did what the file says");
  step("a file makes it move what it has");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.log(error.stack);
  if (page) await picture("failed").catch(() => {});
  if (running) console.log(running.said().slice(-1500));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
