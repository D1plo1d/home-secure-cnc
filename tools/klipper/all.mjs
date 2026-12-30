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

const names = readdirSync(from).filter((name) => /^(printer|generic|kit|example)-.*\.cfg$/.test(name));
/** Those that Klipper itself is tested with. */
const TESTS = "../test/klippy";
names.push(...readdirSync(join(from, TESTS)).filter((name) => name.endsWith(".cfg")).map((name) => `${TESTS}/${name}`));
/** What none of them has, put on one that comes with Klipper: what is taken away, and what is put there. */
const MORE = {
  "more-eddy.cfg": ["printer-biqu-b1-se-plus-2022.cfg", [/^\[(bltouch|probe)\][^[]*/gm], `
[probe_eddy_current btt_eddy]
sensor_type: ldc1612
i2c_mcu: mcu
i2c_software_scl_pin: PB8
i2c_software_sda_pin: PB9
descend_z: 0.5
x_offset: 0
y_offset: 21.42
reg_drive_current: 16
tap_threshold: 12000
[temperature_probe btt_eddy]
sensor_type: Generic 3950
sensor_pin: PA7
horizontal_move_z: 1
#*# <---------------------- SAVE_CONFIG ---------------------->
#*# [probe_eddy_current btt_eddy]
#*# calibrate =
#*# 	0.050000:3207826.512,0.090000:3204513.123,0.130000:3201343.434,
#*# 	0.170000:3198264.123,0.210000:3195269.989,0.930000:3150269.989
#*# [temperature_probe btt_eddy]
#*# calibration_temp = 31.25
#*# drift_calibration =
#*# 	3207826.512, -10.5, 0.12
#*# 	3190826.512, -9.5, 0.11
`],
  "more-chips.cfg": ["printer-biqu-b1-se-plus-2022.cfg", [], `
[pca9533 bar]
i2c_bus: i2c1_PB6_PB7
[pca9632 logo]
i2c_software_scl_pin: PB8
i2c_software_sda_pin: PB9
color_order: BGRW
[dotstar dots]
data_pin: PE1
clock_pin: PE2
chain_count: 7
[neopixel chain]
pin: PE3
chain_count: 3
color_order: GRB, GRBW, RGB
[sx1509 more]
[output_pin lamp]
pin: !sx1509_more:PIN_3
[ads1x1x volts]
chip: ADS1115
[temperature_sensor inlet]
sensor_type: Generic 3950
sensor_pin: volts:AIN0
[static_pwm_clock beat]
pin: PE5
frequency: 1000
[samd_sercom one]
sercom: sercom1
tx_pin: PE6
clk_pin: PE7
[gcode_button up]
pin: PA5
analog_range: 900, 1100
press_gcode: M117 up
[gcode_button down]
pin: PA5
analog_range: 2100, 2300
press_gcode: M117 down
`],
  "more-filament.cfg": ["printer-biqu-b1-se-plus-2022.cfg", [/^\[filament_[^[]*/gm], `
[filament_switch_sensor spool]
switch_pin: ^PE4
event_delay: 1
[filament_motion_sensor wheel]
switch_pin: ^PE5
detection_length: 7
extruder: extruder
runout_gcode:
  RESPOND MSG="stuck"
[filament_switch_sensor filament]
switch_pin: !PE6
pause_on_runout: False
runout_gcode: M117 soon
[hall_filament_width_sensor]
adc1: PA5
adc2: PA6
Raw_dia1: 9400
default_nominal_filament_diameter: 1.75
max_difference: 0.2
measurement_delay: 70
enable: True
`],
  // Small things that hardly anybody says.
  "more-settings.cfg": ["printer-artillery-sidewinder-x2-2022.cfg", [/^stow_on_each_sample.*$/m, /^max_extrude_only_distance.*$/m], `
[respond]
default_type: command
[endstop_phase stepper_z]
endstop_align_zero: true
[adxl345 head]
cs_pin: PB12
[resonance_tester]
accel_chip: adxl345 head
accel_chip_z: adxl345 head
max_freq_z: 80
accel_per_hz_z: 5
sweeping_accel_z: 20
probe_points: 100, 100, 20
[fan_generic side]
pin: PC4
shutdown_speed: 0.5
[temperature_sensor board]
sensor_type: temperature_mcu
gcode_id: C
sensor_temperature1: 25
sensor_adc1: 0.4
sensor_temperature2: 80
sensor_adc2: 0.6
`],
  // A bed at many places, with a magnet in it, and as Klipper itself writes down how it was.
  "more-bed.cfg": ["printer-artillery-sidewinder-x2-2022.cfg", [/^\[bed_mesh\]\n([^[]+\n)*/m], `
[bed_mesh]
mesh_min: 30, 20
mesh_max: 270, 250
probe_count: 9, 7
algorithm: bicubic
bicubic_tension: 0.3
mesh_pps: 2, 3
fade_end: 10
fade_target: 0
zero_reference_position: 150, 150
faulty_region_1_min: 100, 40
faulty_region_1_max: 120, 60

#*# <---------------------- SAVE_CONFIG ---------------------->
#*# DO NOT EDIT THIS BLOCK OR BELOW. The contents are auto-generated.
#*#
#*# [bed_mesh default]
#*# version = 1
#*# points =
#*# 	  0.032500, 0.037500, 0.020000
#*# 	  0.010000, 0.000000, -0.012500
#*# 	  -0.012500, 0.007500, 0.027500
#*# x_count = 3
#*# y_count = 3
#*# mesh_x_pps = 2
#*# mesh_y_pps = 2
#*# algo = lagrange
#*# tension = 0.2
#*# min_x = 30.0
#*# max_x = 270.0
#*# min_y = 20.0
#*# max_y = 250.0
`],
  // What hardly anybody has: several carriages on an axis, a sensor at a motor's shaft, and a Palette.
  "more-rare.cfg": [`${TESTS}/generic_cartesian_iqex.cfg`, [], `
[angle shaft]
sensor_type: tle5012b
cs_pin: PB12
stepper: stepper stepper_t0_x
calibrate:
	550.0,226.0,65439.0,65117.0,
	64793.0,64471.0,64147.0,63825.0
[palette2]
serial: /dev/serial/by-id/usb-Mosaic_Manufacturing_Palette_2-if00-port0
auto_cancel_variation: 0.1
`],
};
const texts = new Map(names.map((name) => [name, readFileSync(join(from, name), "utf8")]));
for (const [name, [base, gone, there]] of Object.entries(MORE)) {
  const text = gone.reduce((text, what) => text.replace(what, ""), readFileSync(join(from, base), "utf8"));
  names.push(name);
  texts.set(name, text + there);
}
const left = new Map(), wanted = names.filter((name) => name.includes(part));
/** What a file of that name is called here. */
const plain = (name) => name.replace(`${TESTS}/`, "test-");
for (const name of wanted) {
  const config = parse(texts.get(name), true);
  // Which wire each of its boards is on.
  const boards = Object.keys(config).filter((section) => /^mcu(\s|$)/.test(section));
  boards.forEach((board, i) => { if (!config[board].canbus_uuid) config[board].serial = ["uart1", "uart2", "usb"][i]; });
  left.set(plain(name), wire(config, false).map(([what, why]) => `${what} (${why})`));
  // What a person is asked, as nobody can know it from such a file.
  config.home_secure = { filament_path: "100", ...(Number(config.stepper_z?.position_max) >= 10000 ? { belt_clear: "100" } : {}) };
  const text = write(config);
  writeFileSync(join(to, plain(name)), text);
  if (tells) console.log(text);
}
const said = execFileSync(reads, wanted.map((name) => join(to, plain(name))), { encoding: "utf8" }).trim().split("\n");
rmSync(to, { recursive: true });
let refused = 0;
for (const line of said) {
  const [path, what, why] = line.split("\t"), name = path.split("/").pop();
  if (what !== "ok") { refused += 1; console.log(`${name}: [${what}] ${why}`); }
  if (left.get(name).length) console.log(`${name}: left out: ${left.get(name).join(", ")}`);
}
console.log(`${wanted.length} printers, ${refused} refused`);
