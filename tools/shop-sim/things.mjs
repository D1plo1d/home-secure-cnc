// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What not every printer has, in a real Chrome: somebody pastes a printer.cfg with more fans,
// pins, lights, a servo, a chamber heater and sensors, is told which pins they go to, and
// switches them. Then the nozzle's thermistor has a loose plug, and the app says so.
//
//   node tools/shop-sim/things.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { answer, check, picture as shoot, start, step, visit } from "./harness.mjs";

const motor = (at, more) => `step_pin: PB${at}\ndir_pin: PC${at}\nenable_pin: !PD${at}\nmicrosteps: 16\nrotation_distance: ${more}\n`;
/** As it was on the printer's own board. */
const CONFIG = `[include mainsail.cfg]
[mcu]
serial: /dev/serial/by-id/usb-Klipper_stm32f446
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 15
max_z_accel: 100
[stepper_x]
${motor(1, 40)}endstop_pin: ^PA1
position_endstop: 250
position_max: 250
[stepper_y]
${motor(2, 40)}endstop_pin: ^PA2
position_endstop: 250
position_max: 250
[stepper_z]
${motor(3, 8)}endstop_pin: ^PA3
position_endstop: 0
position_min: -2
position_max: 230
[extruder]
${motor(4, 22.6)}nozzle_diameter: 0.4
heater_pin: PE1
sensor_type: ATC Semitec 104NT-4-R025H42G
sensor_pin: PF1
control: pid
pid_kp: 26
pid_ki: 1.3
pid_kd: 131
min_temp: 0
max_temp: 280
[heater_bed]
heater_pin: PE2
sensor_type: Generic 3950
sensor_pin: PF2
control: watermark
min_temp: 0
max_temp: 110
[verify_heater extruder]
max_error: 130
[fan]
pin: PE3
[heater_fan hotend_fan]
pin: PE4
heater: extruder
[controller_fan electronics]
pin: PE5
[fan_generic nevermore]
pin: PE6
[temperature_sensor board]
sensor_type: temperature_mcu
[temperature_sensor outside]
sensor_type: BME280
[heater_generic chamber]
heater_pin: PE7
sensor_type: Generic 3950
sensor_pin: PF3
control: watermark
min_temp: 0
max_temp: 70
[verify_heater chamber]
max_error: 400
check_gain_time: 600
[output_pin caselight]
pin: !PE8
[output_pin beeper]
pin: PE9
[static_digital_output usb_pullup_enable]
pins: !PA14
[neopixel status_leds]
pin: PE10
chain_count: 8
color_order: GRBW
[led logo]
red_pin: PE11
[servo nozzle_brush]
pin: PE12
[fan_generic exhaust]
pin: PE14
[fan_generic hall]
pin: PE15
[fan_generic one_too_many]
pin: PE13
[gcode_macro PREHEAT]
description: Gets warm
gcode:
    {% set T = params.TEMP|default(150)|float %}
    M104 S{T}
    M118 It gets {T|int} °C warm for {params.FOR|default('nobody')}
[gcode_macro _HIDDEN]
gcode:
    M117 hidden
[gcode_macro CASELIGHT_TOGGLE]
gcode:
    SET_PIN PIN=caselight VALUE={1 - printer['output_pin caselight'].value|int}
[gcode_macro RAISE]
gcode:
    SET_GCODE_OFFSET Z=0.25
    Z_OFFSET_APPLY_ENDSTOP
    SAVE_CONFIG
[display_template glow]
param_most: 1.0
text:
    {% set warm = printer.extruder.target > 0 %}
    { render('dim', param_by=param_most) if warm else '0, 0, 0.2' }
[display_template dim]
param_by: 0.0
text: {param_by / 2}, 0, 0
[delayed_gcode hello]
initial_duration: 1
gcode:
    RESPOND MSG="Good morning"
`;

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, name);
const setup = () => app.locator("#setup"), sheet = () => app.locator("#sheet"), card = () => app.locator("#stations .card").first();
const row = (name) => sheet().locator("#things .row", { hasText: name });
try {
  running = await start(0, [], "", { SHOP_MACHINES: "" });
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const live = () => app.locator("body").evaluate(() => shop.stations[0]);
  /** Until the device says that it is so. */
  const until = async (what, is) => { let now; for (let n = 0; n < 80; n += 1) { now = await live(); if (is(now)) return; await new Promise((r) => setTimeout(r, 100)); } throw new Error(`failed: ${what} (${JSON.stringify(now.live)})`); };
  const thing = (name) => (station) => (station.live.things || [])[station.things.findIndex((t) => t.is.endsWith(` ${name}`))] || [0, 0];

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.locator("#su-find").fill("custom");
  await setup().locator(".models button").first().click();
  await app.locator("#su-name").fill("Voron");
  await setup().getByText("All settings, or a printer.cfg").click();
  await app.locator("#su-config").fill(CONFIG);
  await app.locator("#su-name").click();
  await answer(app, { mains: "here" });
  await setup().locator("[data-save]").click();
  await app.locator('#su-mains [data-v="here"]').click();
  await setup().locator("[data-save]").click();
  await setup().getByText("Check Voron").waitFor({ timeout: 20000 }).catch(async (error) => { throw new Error(`${error.message}: ${await app.locator("#su-problem").innerText().catch(() => "")}`); });
  const wiring = await setup().locator("#su-wiring").innerText();
  await setup().locator("#su-wiring").scrollIntoViewIfNeeded();
  await picture("wiring");
  check(/Electronics\s+GPIO 56/.test(wiring) && /Chamber\s+the heater on GPIO 1, the thermistor on GPIO 54/.test(wiring) && /Caselight\s+GPIO 49/.test(wiring) && /Status leds\s+GPIO 42/.test(wiring), `each has a pin of this board (${wiring})`);
  check(/Left out: One too many\./.test(wiring) && /Left out: Outside\. A sensor like that/.test(wiring), `and what does not fit is said (${wiring})`);
  check(!/usb|beeper/i.test(wiring), "what is only its old board's business is not there");
  await app.getByRole("button", { name: "Later" }).click();
  step("a printer.cfg with all of these is taken in, and says where to wire them");

  await card().getByRole("button", { name: /More about/ }).click();
  await row("Nevermore").getByRole("button", { name: "More" }).click();
  await row("Nevermore").getByRole("button", { name: "More" }).click();
  await until("the fan goes", (s) => Math.abs(thing("nevermore")(s)[0] - 0.2) < 0.01);
  await row("Caselight").getByRole("switch").click();
  await until("the pin is on", (s) => thing("caselight")(s)[0] === 1);
  await row("Nozzle brush").locator("input").fill("90");
  await row("Nozzle brush").getByRole("button", { name: "Set" }).click();
  await until("the servo turns", (s) => Math.abs(thing("nozzle_brush")(s)[0] - 0.075) < 0.01);
  await row("Chamber").locator("input").fill("45");
  await row("Chamber").getByRole("button", { name: "Set" }).click();
  await until("the chamber gets warm", (s) => thing("chamber")(s)[1] === 45 && thing("chamber")(s)[0] > 25);
  // As soon as a heater is on so is the electronics' fan, by itself.
  await row("Logo").locator("input").evaluate((at) => { at.value = "#ff8000"; at.dispatchEvent(new Event("change", { bubbles: true })); });
  await row("Electronics").getByText("goes by itself").waitFor();
  await row("Board").getByText("°C").waitFor();
  await until("the light is on", (s) => thing("logo")(s)[0] > 0);
  await row("Chamber").scrollIntoViewIfNeeded();
  await picture("things");
  await row("Logo").getByRole("button", { name: "Off" }).click();
  await until("the light is off", (s) => thing("logo")(s)[0] === 0);
  await row("Chamber").locator("input").fill("99");
  await row("Chamber").getByRole("button", { name: "Set" }).click();
  await new Promise((r) => setTimeout(r, 800));
  check(thing("chamber")(await live())[1] === 45, "it cannot be set hotter than its settings allow");
  step("fans, pins, lights, a servo and a chamber heater can be switched");

  // Its macros: a person runs one, tells it something, and types a line.
  await page.keyboard.press("Escape");
  await card().getByRole("button", { name: /More about/ }).click();
  await sheet().getByRole("button", { name: /^Macros/ }).click();
  await sheet().getByText("Good morning").waitFor({ timeout: 20000 });
  const macro = (name) => sheet().locator("#macros > div", { hasText: name });
  check(await sheet().locator("#macros > div").count() === 3 && !(await sheet().getByText("Hidden").count()), "those that are for people are there");
  const lit = thing("caselight")(await live())[0];
  await macro("Caselight toggle").getByRole("button", { name: "Run" }).click();
  await until("the light has changed", (s) => thing("caselight")(s)[0] === 1 - lit);
  await macro("Preheat").getByRole("button", { name: "Temp, For" }).click();
  await macro("Preheat").locator("[data-takes=TEMP]").fill("80");
  await macro("Preheat").locator("[data-takes=FOR]").fill("Ada and Bo");
  await macro("Preheat").getByRole("button", { name: "Run" }).click();
  await until("the nozzle gets warm", (s) => s.live.want[0] === 80 && s.live.state === "idle");
  await sheet().getByText("It gets 80 °C warm for Ada and Bo").waitFor({ timeout: 10000 });
  await sheet().locator("#say").fill("M104 S0");
  await page.keyboard.press("Enter");
  await until("it goes off again", (s) => s.live.want[0] === 0);
  // A light that goes by a template, and something that is written down.
  const type = async (line) => { await sheet().locator("#say").fill(line); await page.keyboard.press("Enter"); };
  const blue = 51, red = 128 << 16;
  await type("SET_LED_TEMPLATE LED=logo TEMPLATE=glow");
  await until("the light goes by its template", (s) => thing("logo")(s)[0] === 0 || thing("logo")(s)[0] === blue);
  await type("M104 S60");
  await until("and by the heat", (s) => thing("logo")(s)[0] === red);
  await type("SET_LED_TEMPLATE LED=logo TEMPLATE=");
  await type("M104 S0");
  await macro("Raise").getByRole("button", { name: "Run" }).click();
  await sheet().getByText("Written down").waitFor({ timeout: 15000 });
  const kept = await app.locator("body").evaluate(() => ask("settings", { machine: 0 }));
  check(/\[stepper_z\][^[]*position_endstop: -0\.250/.test(kept) && /\[display_template glow\]/.test(kept), `the settings have it (${/\[stepper_z\][^[]*/.exec(kept)?.[0]})`);
  await sheet().locator("#say").fill("G1 X20");
  await page.keyboard.press("Enter");
  await sheet().getByText("press Home").waitFor({ timeout: 10000 });
  await picture("macros");
  step("a person runs a macro, and types a line of G-code; a light goes by a template, and SAVE_CONFIG keeps what was found");
  await page.keyboard.press("Escape");
  await card().getByRole("button", { name: /More about/ }).click();

  // One bad reading says nothing yet. A few do.
  const glitch = async () => { await fetch(`http://localhost:${port}/bed/0/glitch`); await new Promise((r) => setTimeout(r, 400)); };
  await sheet().getByRole("button", { name: "Set" }).first().waitFor();
  await glitch();
  await until("it is counted", (s) => s.live.glitches?.[0] >= 1);
  check(!(await sheet().getByText("thermistor wiring").count()), "one bad reading is no reason to worry anybody");
  await glitch(); await glitch();
  await until("they are counted", (s) => s.live.glitches?.[0] >= 3);
  await sheet().getByText("Check the nozzle's thermistor wiring").waitFor();
  check((await live()).live.state !== "stopped", "it goes on all the same");
  await sheet().getByText("Check the nozzle's thermistor wiring").scrollIntoViewIfNeeded();
  await picture("glitches");
  await page.keyboard.press("Escape");
  await card().getByText("Check the nozzle's thermistor wiring").waitFor();
  await picture("warned");
  step("a thermistor with a loose plug is noticed before it comes off");
  check(!failed, "nothing went wrong in the page");
} catch (error) {
  failed = true;
  console.log(error.stack);
  if (page) await picture("failed");
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
