// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Setting a machine up: which one it is, what is different about it, and a look at
// whether its switches and motors do as they should. Fetched from the device when
// somebody sets one up; it runs beside app.js and uses what is there.
//
// A machine's settings are the part of a `printer.cfg` that is about the machine
// (`hs_cnc::Settings` reads it), so one that ran Klipper brings its own.

globalThis.hsSetup = (() => {
  "use strict";

  // ------------------------------------------------------- the settings

  const SECTIONS = ["printer", "stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "stepper_left", "stepper_right", "stepper_bed", "stepper_arm", "extruder", "heater_bed", "input_shaper", "firmware_retraction", "probe", "bltouch", "bed_mesh", "safe_z_home", "spindle", "laser", "needle", "filament_switch_sensor filament", "filament_motion_sensor filament", "save_variables", "exclude_object", "force_move", "sdcard_loop", "skew_correction", "screws_tilt_adjust", "bed_tilt", "quad_gantry_level", "z_tilt", "probe_pressure", "z_offset_calibration", "resonance_tester", "display_status", "respond", "bed_screws", "axis_twist_compensation", "endstop_phase", "delta_calibrate", "homing_heaters", "fan", "idle_timeout", "palette2", "home_secure"];
  const FILAMENT = "filament_switch_sensor filament", WHEEL = "filament_motion_sensor filament";
  const isSensor = (name) => /^(thermistor|adc_temperature) /.test(name);
  /** What not every machine has: `hs_cnc::KINDS`, and what goes with that. People give these their names. */
  const EXTRA = /^(fan_generic|heater_fan|controller_fan|temperature_fan|output_pin|pwm_tool|pwm_cycle_time|static_digital_output|led|neopixel|dotstar|pca9533|pca9632|servo|heater_generic|temperature_sensor|temperature_probe|multi_pin|verify_heater|gcode_button)\s+\S|^filament_(switch|motion)_sensor\s+(?!filament$)\S|^(hall|tsl1401cl)_filament_width_sensor$|^z_thermal_adjust$/;
  /** Every motor but the first four: `hs_cnc::Profile::motors`. */
  const MOTOR = /^(stepper_[xyz][1-7]|stepper_[abc]1|stepper_[d-g]|extruder[1-3]|dual_carriage|(extruder_stepper|manual_stepper)\s+\S.*)$/;
  const isExtra = (name) => EXTRA.test(name) || MOTOR.test(name);
  /** What machines have that say of each motor what it goes by (`generic_cartesian`): carriages, and motors with any name. */
  const GOES = /^(carriage|extra_carriage|dual_carriage|stepper)\s+\S/;
  /** What measures how near the metal of the bed is, on a board of the printer's own. */
  const isCoil = (name) => /^probe_eddy_current(\s|$)/.test(name);
  /** What of a section is places, which may be on several lines. */
  const PLACES = { bed_tilt: /^points$/, z_tilt: /^(points|z_positions)$/, quad_gantry_level: /^(points|gantry_corners)$/, resonance_tester: /^probe_points$/ };
  /** Several pins may be, as well. */
  const placesOf = (name) => PLACES[name] ?? (isCoil(name) || /^angle\s/.test(name) ? /^calibrate$/ : /^temperature_probe\s/.test(name) ? /^drift_calibration$/ : /^bed_mesh\s/.test(name) ? /^points$/ : /^(static_digital_output|multi_pin)\s/.test(name) ? /^pins$/ : undefined);
  /** A skew that somebody has kept, with its name, how uneven the bed was, or where a motor is when its switch closes. */
  const isSkew = (name) => /^(skew_correction|bed_mesh|endstop_phase)\s+\S/.test(name);
  /** The pins that this board has for those: `hs_cnc::SPARE_PINS`, first what is a laser's if there is one, then what a probe and the filament have; `SENSE_PINS`, and `CHAIN_PIN`. */
  const PINS = { spare: [56, 57, 1, 49, 9, 8, 7, 55, 54], hears: [7, 8, 9, 49, 1, 57, 56], sense: [54, 55], chain: [42] };
  /** Those that nothing else of a machine needs. */
  const freePins = (c) => {
    const taken = [...(c.laser ? [54, 55, 56, 57, 1, 49] : []), ...(c.bltouch ? [9, 8] : c.probe ? [8] : []), ...(c[FILAMENT] || c[WHEEL] ? [7] : [])];
    return new Set([...PINS.spare, ...PINS.chain].filter((pin) => !taken.includes(pin)));
  };
  /** Of these only what the firmware knows is kept (`hs_cnc::Settings`): it is long enough as it is. */
  const ONLY = (name) => name === "fan" ? /^(max_power|kick_start_time|off_below|shutdown_speed)$/ : name === "idle_timeout" ? /^timeout$/ : null;
  // These are kept as they are written, line by line, but for what is only said about them.
  const isMacro = (name) => /^(gcode_macro|delayed_gcode|display_template)\s/.test(name) || name === "homing_override";
  /** What else has lines of G-code in it, and which of its settings do. */
  const SAYS = { idle_timeout: /^gcode$/, probe: /^(de)?activate_gcode$/, [FILAMENT]: /^(runout|insert)_gcode$/, [WHEEL]: /^(runout|insert)_gcode$/ };
  const saysOf = (name) => SAYS[name] ?? (/^(filament_(switch|motion)_sensor\s|hall_filament_width_sensor$)/.test(name) ? SAYS[FILAMENT] : undefined) ?? (name.startsWith("gcode_button ") ? /^(press|release)_gcode$/ : undefined);
  /** The longest settings that the device keeps: `hs_shop::LONGEST_SETTINGS`. */
  const LONGEST = 100000;
  // What is the board's, and not the machine's: this board has its own.
  const DROP = /^(step_pin|enable_pin|sensor_pin|heater_pin|uart_pin|pullup_resistor|inline_resistor|extruder_type)$/;
  // Boards that a printer has of its own are used as they are, with their own pins (`hs_boards::Wiring`).
  const isOwn = (name) => /^(mcu(\s+\S+)?|tmc\d+\s+\S.*|crash_detect\s+stepper_[xy]|smart_effector|load_cell_probe|load_cell(\s+\S.*)?|probe_eddy_current(\s+\S.*)?|stepper_[xyz][1-7]|board_pins(\s.*)?|(adxl345|lis2dw|lis3dh|bmi160|mpu9250|icm20948)(\s+\S.*)?|(ad5206|mcp4451|mcp4728|mcp4018|dac084S085|adc_scaled|ads1x1x|sx1509|samd_sercom|static_pwm_clock|angle)\s+\S.*)$/.test(name);
  /** What of a board's `serial` is a wire of this chip. */
  const isWire = (serial) => /^(uart[12]|usb(:\S+)?)$/.test(serial);
  const boardName = (section) => (section === "mcu" ? "mcu" : section.slice(4).trim());
  /** Where a pin is, or what else is meant by it. */
  const placeOf = (pin) => { const [at, name] = pin.replace(/^[\s^~!]+/, "").split(":"); return name === undefined ? "mcu" : at.trim(); };
  /** Whether a pin is on one of these boards. */
  const isOn = (boards, pin) => pin.trim() !== "" && !/^none$/i.test(pin.trim()) && boards.has(placeOf(pin));
  /** Whether a pin is on them, or all of several that go together are. */
  const isWhole = (config, boards, pin = "") => { const many = /multi_pin:\s*(\S+)/.exec(pin), pins = many ? config[Object.keys(config).find((s) => s.startsWith("multi_pin ") && s.slice(10).trim() === many[1])]?.pins ?? "" : pin; return pins !== "" && pins.split(",").every((one) => isOn(boards, one)); };
  /** What measures how the head shakes, and whether something is spoken to by two wires of a board of the printer's own. */
  const SHAKES = /^(adxl345|lis2dw|lis3dh|bmi160|mpu9250|icm20948)(\s|$)/, isPaired = (boards, { i2c_mcu: board = "mcu" }) => boards.has(board.trim());
  /** Whether the nozzle itself feels the belt that it prints on, and Y goes away from that. */
  const feelsBelt = (config) => isBelt(config) && /y_virtual_endstop/.test(config.stepper_y?.endstop_pin || "");
  /** Whether any board of its own is on a CAN bus. */
  const onBus = (config) => Object.keys(config).some((s) => /^mcu(\s|$)/.test(s) && known(config[s].canbus_uuid));
  /** The boards of its own that settings have. */
  const ownBoards = (config) => withScaled(new Set(Object.keys(config).filter((s) => /^mcu(\s|$)/.test(s)).map(boardName)), Object.keys(config).map((s) => [s, config[s].vref_pin]), Object.keys(config).map((s) => [s, config[s].i2c_mcu]));
  /** With what measures beside two pins of theirs (`[adc_scaled name]`), which has a name of its own before its pins. */
  function withScaled(boards, all, chips) {
    for (const [s, pin] of all) if (s.startsWith("adc_scaled ") && pin && boards.has(placeOf(pin))) boards.add(s.slice(11).trim());
    // Chips on two wires that measure, or have more pins.
    for (const [s, board = "mcu"] of chips) { const [, kind, of] = /^(ads1x1x|sx1509)\s+(\S.*)/.exec(s) || []; if (kind && boards.has(board.trim())) boards.add(kind === "sx1509" ? `sx1509_${of.trim()}` : of.trim()); }
    return boards;
  }
  /**
   * The same of settings that are still to be read: those on a CAN bus, or on a wire of this chip. With `own` all of
   * them, whatever they were wired to: they keep their motors, and are wired to this chip.
   */
  function boardsOf(text, own) {
    const out = new Set(), scaled = [], chips = {}; let section = "";
    for (const line of text.split(/\r?\n/)) {
      section = /^\[([^\]]+)\]/.exec(line)?.[1].trim() ?? section;
      const [, key, value] = /^(canbus_uuid|serial|vref_pin|i2c_mcu)\s*[:=]\s*([^#;]*)/.exec(line) || [];
      chips[section] = key === "i2c_mcu" ? value : chips[section];
      if (key === "vref_pin") scaled.push([section, value]);
      if (/^mcu(\s|$)/.test(section) && value?.trim() && (key === "canbus_uuid" || own || isWire(value.trim()))) out.add(boardName(section));
    }
    return withScaled(out, scaled, Object.entries(chips));
  }
  /** The settings that matter here, as sections of names and values. */
  function parse(text, own = false) {
    const out = {}, ends = {}; let section = null, only = null, macro = null, name = "", many = "", first;
    const all = text.replace(/^#\*# ?/gm, ""), boards = boardsOf(all, own), whole = boards.has("mcu");
    let pairs = null;
    // What Klipper found out itself it keeps at the end, behind a mark.
    for (const line of all.split(/\r?\n/)) {
      const head = /^\[([^\]]+)\]/.exec(line);
      // Klipper's people give what feels filament any name. The first of them has pins of its own.
      if (head) { name = head[1].trim(); if (/^filament_(switch|motion)_sensor\s/.test(name)) name = (first ??= name) === name ? name.replace(/\s.*/, " filament") : name.replace(/\s+filament$/, " filament_2"); section = SECTIONS.includes(name) || isSensor(name) || isMacro(name) || isExtra(name) || GOES.test(name) || isSkew(name) || (boards.size && isOwn(name) && (!/^mcu(\s|$)/.test(name) || boards.has(boardName(name)))) ? (out[name] ||= {}) : null; only = /^mcu(\s|$)/.test(name) ? /^(canbus_uuid|serial|baud)$/ : name === "fan" && boards.size ? null : ONLY(name); pairs = null; macro = section && isMacro(name) ? (section.lines ??= []) : null; continue; }
      if (macro) {
        // What is behind # or a space and ; is for people, and how far in a line begins says nothing more than that it goes on.
        const bare = line.replace(/#.*/, "").replace(/(^|\s);.*/, "").trimEnd();
        if (bare.trim() && !/^description\s*[:=]/i.test(bare)) macro.push(bare.replace(/^\s+/, " "));
        continue;
      }
      // What a board calls its pins may go on for many lines.
      if (section && name.startsWith("board_pins")) {
        const [, key, first] = /^(\w+)\s*[:=]\s*([^#;]*)/.exec(line) || [];
        if (key) section[pairs = key] = first.trim(); else if (pairs && /^\s+[^#;\s]/.test(line)) section[pairs] += line.replace(/[#;].*/, "").trim();
        continue;
      }
      // Places are often written each on a line of its own.
      const places = many && placesOf(name)?.test(many);
      if (places && /^\s+[-\w!^~]/.test(line)) { section[many] = [section[many], line.replace(/[#;].*/, "").trim().replace(/,$/, "")].filter(Boolean).join(", "); continue; }
      if (many && !places && /^\s/.test(line)) { const bare = line.replace(/#.*/, "").trim(); if (bare) section[many] = `${section[many] || ""}\n ${bare}`; continue; }
      const found = section && /^(\w+)\s*[:=]\s*([^#;]*)/.exec(line);
      if (line.trim()) many = found && (placesOf(name) || saysOf(name))?.test(found[1].toLowerCase()) ? found[1].toLowerCase() : "";
      if (many && !placesOf(name)) { if (found) section[many] = found[2].trim(); continue; }
      if (!found) continue;
      const key = found[1].toLowerCase(); let value = found[2].trim();
      if (key === "endstop_pin") ends[name] = value.replace(/\s+/g, "");
      // Which pin it is `wire` sees to.
      if (isExtra(name) || GOES.test(name) && !name.startsWith("carriage ")) { if (value) section[key] = value; continue; }
      // How it was wired to another computer says nothing here.
      if (/^mcu(\s|$)/.test(name)) { if (key === "canbus_uuid" || isWire(value)) section[key] = value; else if (key === "serial") section.serial = ""; else if (key === "baud") section[key] = value; continue; }
      if (/^tmc\d/.test(name)) { if (value) section[key] = value; continue; }
      // There is one USB port here.
      if (name === "palette2") { if (value) section[key] = key === "serial" ? "usb" : value; continue; }
      // What is on them is kept as it is, and what several pins do together, and what feels the end of an axis there.
      if (/_pins?$|^pins?$/.test(key) && (value.split(",").some((one) => isOn(boards, one)) || (boards.size && value.startsWith("multi_pin:")) || (key === "endstop_pin" && boards.size && (/^probe:[xy]_/.test(value) || (whole && /^tmc\w+\s*:\s*virtual_endstop/.test(value)))))) { section[key] = value.replace(/\s+/g, " ").replace(/\s*:\s*/g, ":"); continue; }
      if (boards.size && (section === out.extruder || section === out.heater_bed) && /^(pullup|inline)_resistor$/.test(key) && value) { section[key] = value; continue; }
      if (key === "step_pulse_duration" && boards.size) { section[key] = value; continue; }
      if ((section === out[FILAMENT] || section === out[WHEEL]) && /^(pause_on_runout|event_delay)$/.test(key)) { section[key] = value; continue; }
      if (section === out[FILAMENT]) { if (key === "switch_pin") section.switch_pin = value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^"; continue; }
      if (section === out[WHEEL]) { if (key === "switch_pin") section.switch_pin = "^"; else if (key === "detection_length") section[key] = value; continue; }
      // Only shut or not counts, and shut is connected to ground.
      if (section === out.laser && /^(lid|cooling)_pin$/.test(key)) { section[key] = value.toLowerCase() === "none" ? "none" : value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^"; continue; }
      if (section === out.probe && key === "pin") { section.pin = value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^"; continue; }
      if (DROP.test(key) || !value || (only && !only.test(key))) continue;
      // Of a pin only whether it works the other way round: the rest is the board's.
      if (key === "dir_pin") { if (value.replace(/^[\^~]+/, "")[0] !== "!") { delete section[key]; continue; } value = "!"; }
      if (key === "endstop_pin") value = value.toLowerCase() === "none" ? "none" : value.includes("z_virtual_endstop") ? "probe:z_virtual_endstop" : value.includes("virtual_endstop") ? "^!" : value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^";
      section[key] = value;
    }
    // A fan of pins that are not on the head is the board's here, too.
    if (out.fan?.pin && !isWhole(out, boards, out.fan.pin)) delete out.fan.pin;
    // So are a sensor's resistors, and what drives a motor that is wired to it.
    for (const s of ["extruder", "heater_bed"]) if (out[s] && !isWhole(out, boards, out[s].sensor_pin)) { delete out[s].pullup_resistor; delete out[s].inline_resistor; }
    const isThere = (s) => isWhole(out, boards, out[s]?.step_pin);
    // Which of these have pins of their own here is known once all of them are.
    for (const s of Object.keys(out).filter((s) => s.startsWith("stepper ") && !isThere(s))) {
      delete out[s].enable_pin;
      if (!firstsOf(out).includes(s)) continue;
      delete out[s].step_pin;
      if (/^[\^~ ]*!/.test(out[s].dir_pin ?? "")) out[s].dir_pin = "!"; else delete out[s].dir_pin;
    }
    // A motor that goes with others may have their switch, and one that feels its end does so with its driver.
    for (const s of Object.keys(out)) if (MOTOR.test(s) && !isThere(s)) { delete out[s].enable_pin; if (/virtual_endstop/.test(ends[s] ?? "") || ends[s] === ends[s.replace(/\d$/, "")]) delete out[s].endstop_pin; }
    for (const s of Object.keys(out)) if (/^(tmc\d|crash_detect\s)/.test(s) && !isThere(s.replace(/^\S+\s+/, "")) || (s === "smart_effector" || s === "probe_pressure") && !isWhole(out, boards, out[s].pin) || SHAKES.test(s) && !(out[s].cs_pin ? isWhole(out, boards, out[s].cs_pin) : isPaired(boards, out[s])) || /^load_cell(_probe$|\s|$)/.test(s) && !isWhole(out, boards, out[s].data_ready_pin ?? out[s].dout_pin) || isCoil(s) && !isPaired(boards, out[s]) || /^(ads1x1x|sx1509)\s/.test(s) && !isPaired(boards, out[s]) || s.startsWith("samd_sercom ") && !isWhole(out, boards, out[s].tx_pin) || s.startsWith("static_pwm_clock ") && !isWhole(out, boards, out[s].pin)) delete out[s];
    // Nothing measures how the head shakes but an accelerometer on such a board.
    if (!Object.keys(out).some((s) => SHAKES.test(s))) delete out.resonance_tester;
    if (out[WHEEL]) out[WHEEL].detection_length ??= "7";
    return out;
  }
  /** A pin the other way round. */
  const turned = (pin) => (pin.includes("!") ? pin.replace("!", "") : pin.replace(/^[\^~]*/, "$&!"));
  /** What is not known yet ("") is not written. */
  const known = (v) => v !== "" && v !== undefined;
  function write(config) {
    const names = [...SECTIONS.filter((s) => config[s]), ...Object.keys(config).filter((s) => isSensor(s) || isExtra(s) || GOES.test(s) || isSkew(s) || isOwn(s))];
    const macros = Object.keys(config).filter(isMacro).map((s) => `[${s}]\n${config[s].lines.join("\n")}\n`).join("");
    return macros + names.map((s) => `[${s}]\n${Object.entries(config[s]).filter(([, v]) => known(v)).map(([k, v]) => `${k}: ${v}\n`).join("")}`).join("");
  }

  /** The thermistors that the firmware knows by name. */
  const SENSORS = ["EPCOS 100K B57560G104F", "Generic 3950", "NTC 100K beta 3950", "ATC Semitec 104GT-2", "ATC Semitec 104NT-4-R025H42G", "Honeywell 100K 135-104LAG-J01", "NTC 100K MGB18-104F39050L32", "SliceEngineering 450", "TDK NTCG104LH104JT1"];
  /** And what is no thermistor: amplifiers and platinum, and chips that only a board of the printer's own can have. */
  const OTHERS = ["PT1000", "PT100 INA826", "AD595", "AD597", "AD8494", "AD8495", "AD8496", "AD8497"], CHIPS = /^MAX(31855|31856|31865|6675)$/;
  /** Those that measure the air around them and say so by two wires. */
  const PAIRED = /^(BME280|HTU21D|SI70(13|20|21)|SHT21|SHT3X|LM75|SGP40|AHT(10|[123]X))$/;
  /** Those that say it over one wire, which several may share: on a Raspberry Pi with Klipper, and on this board here. `28-…` is how Linux calls one. */
  const WIRED = "DS18B20", isWired = (config, s) => config[s].sensor_type === WIRED, NUMBER = /^([0-9a-f]{2}-[0-9a-f]{12}|any)$/i;
  /** Whether the firmware can read it. */
  const reads = (config, boards, section) => { const { sensor_type: type, sensor_pin: pin = "" } = section; return type === WIRED || SENSORS.includes(type) || OTHERS.includes(type) || Object.keys(config).some((s) => isSensor(s) && s.replace(/^\S+\s+/, "").trim() === type) || CHIPS.test(type) && isOn(boards, pin) || PAIRED.test(type) && isPaired(boards, section) || /^temperature_(mcu|host)$/.test(type) || type === "temperature_combined" && (section.sensor_list ?? "").split(",").every((one) => config[one.trim()]); };
  /** Lights that only a board of the printer's own can tell their colours, by two wires, and whether it does. */
  const LIGHTS = /^(dotstar|pca9533|pca9632)\s/, hasLights = (config, boards, s) => (s.startsWith("dotstar ") ? ["data_pin", "clock_pin"].every((key) => isWhole(config, boards, config[s][key])) : isPaired(boards, config[s]));
  /** Whether it is the nozzle's own fan, which has a pin of its own. */
  const isNozzleFan = (config, s) => s.startsWith("heater_fan ") && (config[s].heater ?? "extruder").split(",").some((one) => one.trim() === "extruder") && s === Object.keys(config).find((other) => other.startsWith("heater_fan ") && (config[other].heater ?? "extruder").split(",").some((one) => one.trim() === "extruder"));
  /** The pins of something, by what the settings call them. */
  const pinsOf = (config, s) => {
    const kind = s.split(/\s/)[0], section = config[s];
    // The first motors of the axes and the first switches have pins of their own.
    if (GOES.test(s)) return (kind === "stepper" ? firstsOf(config).includes(s) ? [] : [["step_pin", "spare"], ["dir_pin", "spare"]] : kind === "carriage" ? [] : [["endstop_pin", "hears"]]).filter(([key]) => section[key] !== undefined);
    if (isNozzleFan(config, s) || kind === "verify_heater" || LIGHTS.test(s)) return [];
    const all = Object.keys(section).filter((key) => /^((red|green|blue|white|heater)_)?pin$/.test(key) || key === "pins" && kind !== "output_pin" || key === "switch_pin" || /^adc[12]$/.test(key)).map((key) => [key, { neopixel: "chain", gcode_button: section.analog_range ? "sense" : "hears", filament_switch_sensor: "hears", filament_motion_sensor: "hears", hall_filament_width_sensor: "sense", tsl1401cl_filament_width_sensor: "sense" }[kind] ?? "spare"]);
    if (section.sensor_pin !== undefined && !/^temperature_(mcu|host)$/.test(section.sensor_type)) all.push(["sensor_pin", isWired(config, s) ? "hears" : "sense"]);
    if (MOTOR.test(s)) {
      all.push(["step_pin", "spare"], ["dir_pin", "spare"]);
      // One that goes with others may have the same switch.
      const first = config[s.replace(/\d$/, "")], end = section.endstop_pin;
      if (end && !end.includes("virtual_endstop") && end !== first?.endstop_pin) all.push(["endstop_pin", "hears"]);
    }
    return all.filter(([key]) => section[key] !== undefined);
  };
  /** How much of X, Y, Z and the second carriage such a motor goes by, as `x-0.5*y` says: `hs_cnc`'s `config/kinds.rs`. */
  function sharesOf(config, s) {
    const by = [0, 0, 0, 0], axis = (name) => {
      if (config[`dual_carriage ${name}`]) return 3;
      const at = config[`carriage ${name}`] ? config[`carriage ${name}`].axis ?? name : undefined;
      return at !== undefined ? "xyz".indexOf(at) : config[`extra_carriage ${name}`] ? axis(config[`extra_carriage ${name}`].primary_carriage) : -1;
    };
    for (const [, sign, factor, name] of String(config[s].carriages ?? "").replace(/\s/g, "").matchAll(/([+-]?)(?:([\d.]+)\*)?([^+*-]+)/g)) { const k = axis(name); if (k >= 0) by[k] += (sign === "-" ? -1 : 1) * Number(factor ?? 1); }
    return by;
  }
  /** The motors that X, Y and Z have pins for: the first three that move the head everywhere, each by the axis that it is most of. */
  function firstsOf(config) {
    const kinds = new Map(), abs = Math.abs; let best = [], most = 0;
    for (const s of Object.keys(config).filter((s) => s.startsWith("stepper "))) { const by = sharesOf(config, s), key = by.join(); if (!kinds.has(key)) kinds.set(key, [s, by]); }
    const all = [...kinds.values()].filter(([, by]) => by[3] === 0);
    for (const [a, p] of all) for (const [b, q] of all) for (const [c, r] of all) {
      const whole = p[0] * (q[1] * r[2] - q[2] * r[1]) - p[1] * (q[0] * r[2] - q[2] * r[0]) + p[2] * (q[0] * r[1] - q[1] * r[0]), own = abs(p[0]) + abs(q[1]) + abs(r[2]);
      if (a !== b && b !== c && a !== c && abs(whole) > 1e-3 && own > most + 1e-6) [best, most] = [[a, b, c], own];
    }
    return best;
  }
  /** What is a printer board's own business, and not the machine's: how strong its motors are, and the like. */
  const isBoards = (name) => /^(static_digital_output|output_pin)\s/.test(name) && /current|usb|pull_?up|vref|(^|[_ ])(ms|mode)\d*($|_)|micro_?step|driver|reset|stepper|enable_pin|beeper|daughterboard|_en$/i.test(name.replace(/^\S+\s+/, ""));
  /**
   * Gives everything with a pin of another board one of this one's. `foreign`: they all are.
   * Says what there was no pin for, or nothing to do it with, and takes that out.
   */
  function wire(config, foreign) {
    const free = freePins(config), left = [], got = new Map();
    for (const s of Object.keys(config).filter((s) => isExtra(s) && isWired(config, s))) {
      if (!NUMBER.test(config[s].serial_no ?? "")) { left.push([s, "number"]); delete config[s]; } else config[s].sensor_pin ??= "";
    }
    // The wire that all of those are on.
    let wire = null; const joins = (s, at) => wire !== null && isWired(config, s) && at.startsWith(`${s} sensor_pin`);
    // What is on boards of the printer's own is wired there already.
    const boards = ownBoards(config), isTheirs = (s) => LIGHTS.test(s) || pinsOf(config, s).length > 0 && pinsOf(config, s).every(([key]) => isWhole(config, boards, config[s][key]));
    for (const s of Object.keys(config).filter((s) => LIGHTS.test(s) && !hasLights(config, boards, s))) { left.push([s, "lights"]); delete config[s]; }
    for (const s of Object.keys(config).filter((s) => boards.size && (isExtra(s) || GOES.test(s) && pinsOf(config, s).length) && !isNozzleFan(config, s) && !isTheirs(s))) {
      if (pinsOf(config, s).some(([key]) => config[s][key].split(",").some((pin) => isOn(boards, pin)) || isWhole(config, boards, config[s][key]))) { left.push([s, "apart"]); delete config[s]; }
    }
    for (const s of Object.keys(config).filter((s) => isExtra(s) && isTheirs(s) && config[s].sensor_type !== undefined && !reads(config, boards, config[s]))) { left.push([s, "sensor"]); delete config[s]; }
    const all = Object.keys(config).filter((s) => (isExtra(s) || GOES.test(s) && pinsOf(config, s).length) && !isTheirs(s)).sort((a, b) => b.startsWith("multi_pin ") - a.startsWith("multi_pin "));
    const bare = (pin) => pin.trim().replace(/^[\^~! ]+/, ""), turned = (pin) => (/^[\^~ ]*!/.test(pin.trim()) ? "!" : "");
    const ours = (pin, from) => { const n = Number(/^gpio(\d+)$/.exec(bare(pin))?.[1] ?? NaN); return PINS[from].includes(n) && free.has(n) ? n : null; };
    /** What of a section needs a pin: each setting may name several. */
    const needs = (s) => pinsOf(config, s).flatMap(([key, from]) => config[s][key].split(",").map((pin, k) => ({ at: `${s} ${key} ${k}`, pin, from })).filter(({ pin }) => !pin.includes("multi_pin:")));
    const take = (at, pin) => { free.delete(pin); got.set(at, pin); };
    // What is not there any more, is another board's own business, or cannot be done.
    for (const s of [...all]) {
      const kind = s.split(/\s/)[0], of = s.replace(/^\S+\s+/, ""), sensor = config[s].sensor_type;
      if (foreign && !boards.has("mcu") && isBoards(s) || kind === "verify_heater" && !config[of] && !config[`heater_generic ${of}`]) delete config[s];
      else if (isNozzleFan(config, s)) { if (!isWhole(config, boards, config[s].pin)) delete config[s].pin; }
      else if (sensor !== undefined && !reads(config, boards, config[s])) { left.push([s, "sensor"]); delete config[s]; }
    }
    const there = all.filter((s) => config[s]);
    // What is right already stays where it is, and few pins can measure: those go first.
    if (!foreign) for (const s of there) for (const { at, pin, from } of needs(s)) { const n = ours(pin, from), is = isWired(config, s) && at.startsWith(`${s} sensor_pin`); if (n !== null) { take(at, n); if (is) wire = n; } else if (is && wire !== null && bare(pin) === `gpio${wire}`) got.set(at, wire); }
    // Buttons that shared a wire do so here, too.
    const shared = new Map(), shares = (s, pin) => (config[s].analog_range ? shared.get(bare(pin)) : undefined);
    for (const s of there) for (const { at, pin, from } of needs(s)) if (from === "sense") { const n = got.get(at) ?? shares(s, pin) ?? PINS.sense.find((pin) => free.has(pin)); if (n === undefined) continue; take(at, n); if (config[s].analog_range) shared.set(bare(pin), n); }
    for (const s of there) {
      const wanted = needs(s), before = there.slice(0, there.indexOf(s)).filter((other) => config[other]);
      for (const { at, from } of wanted) if (!got.has(at)) { const joined = joins(s, at), n = joined ? wire : PINS[from].find((pin) => free.has(pin)); if (n === undefined) continue; take(at, n); if (isWired(config, s) && at.startsWith(`${s} sensor_pin`)) wire = n; }
      const many = pinsOf(config, s).map(([key]) => /multi_pin:\s*(\S+)/.exec(config[s][key])?.[1]).filter(Boolean);
      if (wanted.some(({ at }) => !got.has(at)) || many.some((name) => !config[`multi_pin ${name}`]) || s.startsWith("servo ") && before.filter((other) => other.startsWith("servo ")).length >= 2) {
        for (const { at } of wanted) if (got.has(at)) { const n = got.get(at); got.delete(at); if (![...got.values()].includes(n)) free.add(n); if (wire === n && !free.has(n)) continue; if (wire === n) wire = null; }
        left.push([s, "pins"]); delete config[s];
        continue;
      }
      for (const [key] of pinsOf(config, s)) config[s][key] = config[s][key].split(",").map((pin, k) => (pin.includes("multi_pin:") ? pin.trim() : `${turned(pin)}gpio${got.get(`${s} ${key} ${k}`)}`)).join(", ");
      // The pull-ups are this board's.
      if (config[s].sensor_pin) { delete config[s].pullup_resistor; delete config[s].inline_resistor; }
    }
    // What puts a gantry straight needs all of its motors, and a motor that helps a print head needs that.
    const lifts = 1 + Object.keys(config).filter((s) => /^stepper_z\d$/.test(s)).length, places = (at = "") => at.split(",").length / 2;
    if (config.z_tilt && places(config.z_tilt.z_positions) !== lifts) { left.push(["z_tilt", "pins"]); delete config.z_tilt; }
    if (config.quad_gantry_level && lifts !== 4) { left.push(["quad_gantry_level", "pins"]); delete config.quad_gantry_level; }
    for (const s of Object.keys(config).filter((s) => s.startsWith("extruder_stepper "))) if (known(config[s].extruder) && !config[config[s].extruder]) { left.push([s, "pins"]); delete config[s]; }
    return left;
  }

  // Nothing about a machine is made up here. A setting that nobody has written down
  // for exactly this one is "", which is asked for before it can be set up. What
  // there is no writing down, a person finds out when it is checked: which way each
  // motor turns and each switch works, and how high the nozzle is.
  const ENDLESS = 20000000;
  /** The motor that moves the head together with the first, if there is one: both go by the same two axes. */
  const partnerOf = (config) => ({ corexy: "stepper_y", corexz: "stepper_z" })[config.printer?.kinematics];
  const isDelta = (config) => config.printer?.kinematics === "delta";
  /**
   * A machine that moves in a way that few do. They are taken as somebody has written them down. `motors`: the first
   * three, what they are called, which way each should go and which way that is; `ends`: the sections with their
   * switches, if they have any; `high`: whether that is at the far end; `size`, and whether that is `round`, or `hangs`
   * from what goes up and down.
   */
  function rareOf(config) {
    const c = config, n = (s, key, usual) => (known(c[s]?.[key]) ? Number(c[s][key]) : usual), far = (s) => n(s, "position_max", 0) - Math.min(0, n(s, "position_min", 0));
    const up = "up", z = ["stepper_z", "Z", "up, or the bed down"], y = ["stepper_y", "Y", "to the back, or the bed to the front"];
    const high = (s) => (known(c[s]?.homing_positive_dir) ? String(c[s].homing_positive_dir).toLowerCase() === "true" : n(s, "position_endstop", 0) > (n(s, "position_min", 0) + n(s, "position_max", 0)) / 2);
    const has = (s) => (c[s] && !isByHand(c, s) && !/virtual_endstop/.test(c[s].endstop_pin ?? "") ? s : null);
    switch (config.printer?.kinematics) {
      case "rotary_delta": {
        const all = ["stepper_a", "stepper_b", "stepper_c"], out = n("printer", "shoulder_radius", 0), of = (key) => all.map((s) => n(s, key, n("stepper_a", key, 0)));
        const reach = Math.floor(Math.min(...of("upper_arm_length").map((arm) => out + arm), ...of("lower_arm_length").map((arm) => arm - out)));
        return { motors: all.map((s, k) => [s, `The ${["first", "second", "third"][k]} arm`, up]), ends: all, high: [true, true, true], size: [2 * reach, 2 * reach, n("stepper_a", "position_endstop", "")], round: true, hangs: true, tops: all };
      }
      case "deltesian": {
        const all = ["stepper_left", "stepper_y", "stepper_right"], arm = n("stepper_left", "arm_length", 0), out = n("stepper_left", "arm_x_length", 0);
        return { motors: [["stepper_left", "The left carriage", up], y, ["stepper_right", "The right carriage", up]], ends: [all[0], has("stepper_y"), all[2]], high: [true, high("stepper_y"), true], size: [n("printer", "print_width", 2 * Math.floor(Math.min(out, Math.cos(n("printer", "min_angle", 5) * Math.PI / 180) * arm - out))), far("stepper_y"), n("stepper_left", "position_endstop", "")], hangs: true, tops: [all[0], all[2]] };
      }
      case "polar": return { motors: [["stepper_bed", "The bed", "round against the clock, seen from above"], ["stepper_arm", "The arm", "away from the middle"], z], ends: [has("stepper_arm"), null, has("stepper_z")], names: ["The arm", "", "Z"], high: [high("stepper_arm"), false, high("stepper_z")], size: [2 * n("stepper_arm", "position_max", 0), 2 * n("stepper_arm", "position_max", 0), far("stepper_z")], round: true, tops: [], z: "stepper_z" };
      case "winch": {
        const all = ["stepper_a", "stepper_b", "stepper_c"], at = (axis) => ["a", "b", "c", "d", "e", "f", "g"].filter((k) => c[`stepper_${k}`]).map((k) => n(`stepper_${k}`, `anchor_${axis}`, 0)), wide = (axis) => Math.max(...at(axis)) - Math.min(...at(axis));
        return { motors: all.map((s, k) => [s, `The ${["first", "second", "third"][k]} cable`, "out, so that it gets longer"]), ends: [null, null, null], high: [false, false, false], size: [wide("x"), wide("y"), Math.max(0, ...at("z"))], hangs: true, free: true, tops: [] };
      }
      case "generic_cartesian": {
        const carriages = ["x", "y", "z"].map((axis) => Object.keys(c).find((s) => s.startsWith("carriage ") && (c[s].axis ?? s.slice(9).trim()) === axis));
        // Which of the motors turns the wrong way round if an axis does is said by nobody.
        return { motors: [[null, "X", "to the right"], [null, "Y", y[2]], [null, "Z", z[2]]], ends: carriages.map(has), high: carriages.map(high), size: carriages.map(far), tops: [], z: carriages[2] };
      }
      // Klipper's for heaters, fans and motors that go by themselves. Moves only take as long as they would.
      case "none": return { motors: [[null, ""], [null, ""], [null, ""]], ends: [null, null, null], high: [false, false, false], size: ["", "", ""], tops: [], free: true, still: true };
      default: return null;
    }
  }
  const isBelt = (config) => Number(config.stepper_z?.position_max) >= 10000 || known(config.home_secure?.belt_clear);
  const motorsOf = (config) => rareOf(config) ? [...rareOf(config).motors.map(([s]) => s).filter(Boolean), ...Object.keys(config).filter((s) => s.startsWith("stepper ")), ...(config.extruder ? ["extruder"] : [])] : ["stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "extruder", "needle"].filter((s) => (s === "needle" ? isTurning(config) : config[s]));
  /** And those that not every machine has. */
  const allMotorsOf = (config) => [...motorsOf(config), ...Object.keys(config).filter((s) => MOTOR.test(s))];
  /** Whether a motor turns the needle: there is one for that and for filament. */
  const isTurning = (config) => !config.extruder && config.needle?.rotation_distance !== undefined;
  /** Whether Z goes down from zero, as on a router: above a table that things are fixed on. */
  const isDown = (config) => !!(config.spindle || config.needle) && !config.extruder;
  /** Whether it has nothing to make things with, but moves or heats something all the same. */
  const isBare = (config) => !["extruder", "laser", "spindle", "needle"].some((tool) => config[tool]);
  /** Whether an axis has no switch, so that a person pushes it to its end. */
  const isByHand = (config, s) => config[s]?.endstop_pin === "none";
  /** What feels the bed: a section's name, or nothing. */
  /** Whether an axis's motor feels that it cannot go on, and has no switch. */
  const stallsAt = (config, section) => /^tmc\d+_\S+\s*:\s*virtual_endstop/.test(String(config[section]?.endstop_pin).trim());
  const feeler = (config) => ["bltouch", "probe", "smart_effector", "load_cell_probe"].find((s) => config[s]) ?? Object.keys(config).find(isCoil);

  /** The motors and switches of a machine of which only the size is known, once it is known how it moves. */
  function frame(kinematics, endless, size, mill, flat, prints) {
    if (!kinematics) return {};
    const motor = { microsteps: "", full_steps_per_rotation: "", rotation_distance: "" };
    if (kinematics === "delta") {
      const tower = { ...motor, endstop_pin: "^!" };
      return { stepper_a: { ...tower, position_endstop: "", arm_length: "" }, stepper_b: { ...tower }, stepper_c: { ...tower } };
    }
    // Printers have switches, or are made to do without. Of the others many have none.
    const pin = prints ? "^!" : "", axis = (k) => ({ ...motor, endstop_pin: pin, position_endstop: "", position_max: size[k] });
    const z = mill ? { ...motor, endstop_pin: "", position_endstop: 0, position_min: known(size[2]) ? -size[2] : "", position_max: 0, homing_positive_dir: "true" }
      : endless ? { ...motor, position_max: ENDLESS } : { ...motor, endstop_pin: "", position_max: size[2] };
    return { stepper_x: axis(0), stepper_y: axis(1), ...(flat ? {} : { stepper_z: z }) };
  }
  function rebuild(c, kinematics, endless, size, mill = false, flat = false) {
    for (const s of ["stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "probe", "bltouch", "bed_mesh", "safe_z_home"]) delete c[s];
    const { delta_radius, print_radius, ...printer } = c.printer;
    c.printer = { ...printer, kinematics };
    if (kinematics === "delta") {
      delete c.printer.max_z_velocity; delete c.printer.max_z_accel;
      Object.assign(c.printer, { delta_radius: "", print_radius: known(size[0]) ? size[0] / 2 : "" });
    } else if (flat) { delete c.printer.max_z_velocity; delete c.printer.max_z_accel; } else if (kinematics) { c.printer.max_z_velocity ??= ""; c.printer.max_z_accel ??= ""; }
    Object.assign(c, frame(kinematics, endless, size, mill, flat, !!c.extruder));
    c.home_secure = { ...c.home_secure }; delete c.home_secure.belt_clear;
    if (endless) c.home_secure.belt_clear = "";
  }
  const heaterOf = () => ({ sensor_type: "", control: "", max_temp: "" });
  /** What has to be known about any machine. `own`: these are somebody's own settings, and what they leave out is as Klipper has it then. */
  function complete(c, own) {
    const need = (s, ...keys) => { if (c[s]) for (const k of keys) c[s][k] ??= ""; };
    const c_ = c.home_secure ||= {};
    need("printer", "kinematics", "max_velocity", "max_accel");
    for (const s of Object.keys(c)) if (/^mcu(\s|$)/.test(s) && !known(c[s].canbus_uuid)) need(s, "serial");
    if (onBus(c)) c_.canbus ??= "";
    if (!own && !isDelta(c) && c.stepper_z) need("printer", "max_z_velocity", "max_z_accel");
    for (const s of motorsOf(c)) if (!known(c[s].step_distance)) need(s, "microsteps", ...(known(c[s].gear_ratio) && rareOf(c) ? [] : ["rotation_distance"]));
    if (rareOf(c)) { /* The device says what is missing of these. */ } else if (isDelta(c)) { need("printer", "delta_radius"); if (!own) need("printer", "print_radius"); need("stepper_a", "arm_length", "position_endstop"); } else {
      need("stepper_x", "position_max", "position_endstop"); need("stepper_y", "position_max", "position_endstop"); need("stepper_z", "position_max");
      if (c.stepper_z && !isBelt(c) && !String(c.stepper_z.endstop_pin).includes("virtual")) need("stepper_z", "position_endstop");
    }
    // Where each tool is, seen from the first.
    const beside = (s, others) => (others ? need(s, "x_offset", "y_offset") : c[s] && (delete c[s].x_offset, delete c[s].y_offset));
    need("spindle", "max_speed"); beside("spindle", c.extruder);
    need("laser", "type", "cycle_time", "max_power", "lid_pin", "cooling_pin"); beside("laser", c.extruder || c.spindle);
    if (c.laser?.type === "co2") need("laser", "min_power");
    beside("needle", c.extruder || c.spindle || c.laser);
    if (c.extruder && c.needle) for (const key of Object.keys(c.needle)) if (!key.endsWith("_offset")) delete c.needle[key];
    const hot = () => { for (const s of ["extruder", "heater_bed"]) { need(s, "sensor_type", "control", "max_temp"); if (c[s]?.control === "pid") need(s, "pid_kp", "pid_ki", "pid_kd"); } };
    if (isBare(c)) hot();
    if (!c.extruder) return;
    need("extruder", "nozzle_diameter"); if (!isCoil(feeler(c) ?? "")) need(feeler(c), "z_offset");
    hot();
    c_.filament_path ??= "";
    if (isBelt(c)) c_.belt_clear ??= "";
  }
  /** How wide, deep and high something gets. */
  function sizeOf(c) {
    if (rareOf(c)) return rareOf(c).size;
    if (isDelta(c)) { const r = known(c.printer.print_radius) ? c.printer.print_radius : known(c.printer.delta_radius) ? c.printer.delta_radius : ""; return [known(r) ? 2 * r : "", known(r) ? 2 * r : "", c.stepper_a.position_endstop]; }
    // What a printer gets to before zero is beside its bed, or below it. A router's Z goes down from zero.
    const down = isDown(c), to = (s) => { const { position_max: max, position_min: min } = c[s] || {}; return down && s === "stepper_z" ? (known(min) ? -min : "") : known(max) ? +(max - (down ? Math.min(0, min || 0) : 0)).toFixed(2) : ""; };
    return [to("stepper_x"), to("stepper_y"), isBelt(c) ? 0 : to("stepper_z")];
  }
  /** Where to measure a bed. */
  function meshOf(c) {
    const [w, d] = sizeOf(c), round = Math.round, fade = { fade_start: 1, fade_end: 10 };
    return isDelta(c) || rareOf(c)?.round ? { mesh_radius: round(w * 0.42), round_probe_count: 5, ...fade }
      : { mesh_min: `${round(w * 0.1)}, ${round(d * 0.1)}`, mesh_max: `${round(w * 0.9)}, ${round(d * 0.9)}`, probe_count: "5, 5", ...fade };
  }
  /** Gives it something else to feel the bed with: `"switch"` for a switch, or nothing on a delta. */
  function feelWith(c, what) {
    const before = c[feeler(c)] || {}, z = c.stepper_z;
    for (const s of ["probe", "bltouch", "bed_mesh"]) delete c[s];
    // How high it feels the bed is measured with a sheet of paper, from zero on.
    if (what !== "switch") c[what] = { x_offset: before.x_offset ?? "", y_offset: before.y_offset ?? "", z_offset: 0, ...(what === "probe" ? { pin: "^!" } : {}) };
    if (isDelta(c)) return;
    delete z.position_endstop; delete z.homing_positive_dir; delete c.safe_z_home;
    if (what !== "switch") { z.endstop_pin = "probe:z_virtual_endstop"; z.position_min = Math.min(-2, Number(z.position_min) || 0); }
    else { z.endstop_pin = "^!"; z.homing_positive_dir = ""; delete z.position_min; }
  }

  // What the device says is wrong, in words.
  const NAMES = { stepper_x: "X", stepper_y: "Y", stepper_z: "Z", stepper_a: "The left tower", stepper_b: "The right tower", stepper_c: "The back tower", stepper_left: "The left carriage", stepper_right: "The right carriage", stepper_bed: "The bed that turns", stepper_arm: "The arm", carriage: "A carriage", stepper: "A motor", probe: "The probe", smart_effector: "The probe", load_cell_probe: "The nozzle's load cell", probe_eddy_current: "The probe", temperature_probe: "The probe's sensor", mcu: "A board of its own", heater_fan: "The nozzle's fan", fan: "The fan", filament_switch_sensor: "The filament's switch", bltouch: "The BLTouch", bed_mesh: "Measuring the bed", extruder: "The extruder", heater_bed: "The bed", printer: "The machine", input_shaper: "Input shaping", safe_z_home: "Homing Z", spindle: "The spindle", laser: "The laser", home_secure: "The filament's way" };
  function wrong({ section, key, why }) {
    const who = NAMES[section] || section;
    if (why === "no switch" && section === "stepper_z") return "Z needs a switch or a probe on a printer: how high the nozzle is cannot be set well enough by hand before every print.";
    if (why === "no switch") return `${who} finds its place in a way that is not supported. Fit a switch, and say where it is with position_endstop.`;
    if (key === "kinematics") return "It moves in a way that is not supported yet. Printers with a motor for each axis, CoreXY, CoreXZ, the hybrids of those, deltas, belts, and Klipper's rotary_delta, deltesian, polar, winch and generic_cartesian are. A machine without X, Y and Z has none there.";
    if (why === "macro") return `A macro does not work: ${key}`;
    if (section === "laser" && key === "type") return "What makes the laser's light has to be said: diode or co2.";
    if (key === "cooling_pin" && why === "missing") return "A CO₂ tube cracks within a minute without cooling, so something has to say that it is cooled: a flow switch, on cooling_pin. A diode without one says none.";
    if (key === "lid_pin" || key === "cooling_pin") return `${key} ${why === "missing" ? "is missing. Say none if there is no such switch" : "has to connect to ground while all is well (^!), so that a wire that has come off counts as open"}.`;
    if (key === "pwm_pin") return "A laser that is on while its wire is low would be on while this chip starts. It needs an inverter in between.";
    if (section === "mcu" && key === "serial" && why === "unsupported") return "There is one USB port here, for one board or for one adapter to the CAN bus. The others have to be on that bus or on a serial wire.";
    if (section === "palette2" && why === "clash") return "The Palette needs the USB port, and one of its own boards has that. That board has to be on a serial wire or on a CAN bus.";
    if (section === "mcu" && why === "clash") return key === "serial" ? "Two of its boards cannot be on one wire, and a wire takes the pins that a motor would have here: wire 1 those of X's, and wire 2 those of Y's. So those have to be on its own boards." : "The CAN bus takes the pins that the filament's motor would have here, so that has to be on one of its own boards.";
    if (key === "canbus_uuid") return why === "unsupported" ? "It can have eight boards of its own at most." : "The canbus_uuid of a board has twelve digits and letters. Klipper calls it that, too.";
    if (/^tmc/.test(section) && why === "unsupported") return `${who}: ${key} is wired in a way that is not supported.`;
    if (/_pin$|^pin$/.test(key) && why === "clash") return `${who}: ${key} has to be on the same board as the rest of it.`;
    if (/pin/.test(key) && why === "unsupported") return `${who}: ${key} is not a pin of this board that is free for that. There are ${PINS.spare.map((n) => `gpio${n}`).join(", ")}, but for what a laser, a probe and the filament's switch take, for thermistors ${PINS.sense.map((n) => `gpio${n}`).join(" and ")}, and for lights in a chain gpio${PINS.chain[0]}.`;
    if (/pin/.test(key) && why === "clash") return `${who}: ${key} is taken already.`;
    if (key === "sensor_type") return `${who} has a temperature sensor that is not supported here. A MAX6675, 31855, 31856 or 31865 has to be on a board of the printer's own.`;
    return `${who}: ${key} ${{ missing: "is missing", number: "is not a number that makes sense", clash: "does not go with the rest", unsupported: "is not supported" }[why]}.`;
  }

  // ------------------------------------------------------- the screens

  /** Sets up a new machine, or goes back to one (`i`), at `"details"` or `"check"`. */
  async function open(i = null, at = "which") {
    // One whose settings this page would not know what to do with.
    if (i !== null && shop.stations[i].model.startsWith("COREONE")) {
      const text = await ask("settings", { machine: i });
      if (/^\[puppybus\]/m.test(text)) return (await script("prusa.js", "hsPrusa")).change(i, text);
    }
    const root = document.createElement("div");
    root.id = "setup"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true");
    root.innerHTML = `<style>
      #setup { position: fixed; inset: 0; z-index: 2; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
      #setup > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(2rem + env(safe-area-inset-bottom)); }
      #setup .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; margin-bottom: .3rem; }
      #setup .big { margin: 0; }
      #setup .models { margin-top: .8rem; } #setup .models h2 { margin: 1.2rem 0 .3rem; }
      #setup .models button { display: block; width: 100%; text-align: left; padding: .75rem 0; border-top: 1px solid var(--line); min-height: 3rem; }
      #setup label > span { display: block; color: var(--muted); font-size: .88rem; margin-bottom: .2rem; }
      #setup .three { display: grid; grid-template-columns: repeat(3, 1fr); gap: .6rem; align-items: end; }
      #setup textarea { width: 100%; min-height: 16rem; font: .82rem/1.45 ui-monospace, Menlo, monospace; color: inherit; background: var(--sunk); border: 0; border-radius: .7rem; padding: .7rem; resize: vertical; }
      #setup summary { min-height: 2.75rem; display: flex; align-items: center; font-weight: 600; cursor: pointer; }
      #setup input[aria-invalid="true"], #setup select[aria-invalid="true"], #setup .kinds[aria-invalid="true"] { outline: 2px solid var(--danger, #b3261e); outline-offset: 2px; border-radius: .6rem; }
      #setup select { width: 100%; font: inherit; color: inherit; background: var(--sunk); border: 0; border-radius: .7rem; padding: .7rem; min-height: 2.75rem; }
      #setup .ask { display: grid; gap: 1.1rem; margin-top: .4rem; } #setup .ask h4 { margin: .6rem 0 -.4rem; font-size: 1rem; } #setup .ask .small { margin-top: .35rem; }
      #setup .ok { color: var(--spruce); font-weight: 600; } #setup .kinds { margin: .3rem 0 0; }
      #setup .stage { border-bottom: 1px solid var(--line); } #setup .stage button { display: flex; width: 100%; justify-content: space-between; gap: 1rem; text-align: left; padding: .75rem .2rem; min-height: 3rem; font-weight: 600; } #setup .stage button:disabled { opacity: .5; font-weight: 400; }
      #setup .now { margin: .8rem 0; } #setup .now h3 { margin: 0 0 .5rem; } #setup .rows > div { padding: .6rem 0; border-top: 1px solid var(--line); } #setup .rows { margin-top: .5rem; }
      #setup .foot { display: flex; gap: .6rem; margin-top: 1.3rem; } #setup .foot .main { flex: 1; }
    </style><div></div>`;
    document.body.append(root);
    const body = root.lastElementChild;
    let book = null, klipper = null, missing = "";
    /** The printers to begin with. Without that list one can still be set up, by saying more. */
    async function getBook() {
      body.innerHTML = `<div class="top"><h3 class="big">${i === null ? "Which one do you have?" : "One moment"}</h3><button class="side" data-early>Cancel</button></div><p class="muted" id="su-wait">${i === null ? "Getting the list of printers…" : ""}</p>`;
      body.querySelector("[data-early]").onclick = () => root.remove();
      missing = "";
      try { book = await printerBook(); } catch (e) {
        missing = wrongWith(e);
        book = { list: [["custom", "Custom printer", ""]], get: (id) => (id === "custom" ? { name: "Custom printer", overrides: {} } : undefined) };
      }
    }
    await getBook();
    klipper = JSON.parse(await slicerText("klipper.json"));
    // Nobody waited for it.
    if (!root.isConnected) return;

    let over = false, screen = at, find = "", problem = "", busy = false, shown = "";
    // What is being set up.
    const made = {
      cura: "", model: "", name: "", slicing: "", config: null, source: "", stalls: [], nozzles: [],
      // Nobody has written it down, so it is asked how it moves and whether its bed is
      // heated; whether it has a belt; how big it is; and what to say with a question.
      blank: false, heated: "", endless: false, size: ["", "", ""], hints: {}, which: null,
      // Axes whose switch is at the far end, wherever that is; what has to be tried on
      // the machine itself; and what was asked for on this screen, known by now or not.
      far: new Set(), unsure: new Set(), asked: new Set(),
      // What Marlin has for it, and how fine the steps were on the board that is for.
      marlin: null, fine: {},
      // What the printer helps to measure later (`turn-x`, `tune-bed`), what of it could
      // be, and whether a person wants to say it instead.
      todo: new Set(), could: new Set(), typing: false,
      // Motors that came with a tool that was added.
      late: new Set(),
      answers: new Map(),
      // Of what somebody pasted, what there was no pin for.
      left: [],
    };
    const old = i === null ? null : shop.stations[i];
    if (old) {
      Object.assign(made, { cura: old.cura, model: old.model, name: old.name, slicing: slicingWith(old), config: parse(await ask("settings", { machine: i })) });
      made.nozzles = nozzlesOf(book.get(old.cura));
      const words = (key) => new Set(String(made.config.home_secure?.[key] || "").split(/\s+/).filter(Boolean));
      made.unsure = words("unchecked"); made.todo = words("unmeasured");
      recognise(made.config);
    }
    /** What there is to know of settings that are there. */
    function recognise(c) {
      complete(c, true);
      Object.assign(made, { lifts: !!c.stepper_z, blank: !made.cura || made.cura === "custom", heated: !!c.heater_bed, endless: isBelt(c), size: sizeOf(c), hints: {}, far: new Set(), stalls: [] });
    }
    // Without a print head there is no filament, or anything hot.
    const isMill = () => !made.config?.extruder;
    const TOOLS = { extruder: "A print head", laser: "A laser", spindle: "A spindle", needle: "A needle that picks parts up" };
    /** Whether nothing need go up or down: only with a laser alone. */
    const isLaser = (c = made.config) => !!c?.laser && !c.extruder && !c.spindle && !c.needle;
    const newLaser = () => ({ type: "", cycle_time: "", max_power: "", scale: 1000, lid_pin: "", cooling_pin: "" });
    /** What nobody has said yet of a needle. */
    const newNeedle = () => { made.needle = { turns: "", vacuum: "" }; return {}; };
    const newExtruder = () => ({ microsteps: "", full_steps_per_rotation: "", rotation_distance: "", nozzle_diameter: "", ...heaterOf() });
    /** Gives the machine a tool, or takes one away. What there is to know about the rest of it stays. */
    function withTool(tool) {
      const c = made.config, had = new Set(motorsOf(c)), size = sizeOf(c), wasDown = isDown(c);
      if (c[tool]) {
        if (Object.keys(TOOLS).filter((t) => c[t]).length < 2) throw new Error("It has to have something to make things with");
        delete c[tool];
        if (tool === "extruder") { for (const s of ["heater_bed", FILAMENT, WHEEL, "probe", "bltouch", "bed_mesh"]) delete c[s]; delete c.home_secure.filament_path; made.cura = made.model = ""; made.heated = false; made.unsure.delete("height"); }
      } else {
        if (tool === "extruder" && isByHand(c, "stepper_z")) Object.assign(c.stepper_z, { endstop_pin: "", position_endstop: "" });
        c[tool] = tool === "laser" ? newLaser() : tool === "spindle" ? { max_speed: "" } : tool === "needle" ? newNeedle() : newExtruder();
        made.unsure.add("switches");
        if (tool === "extruder") {
          c.home_secure.filament_path = ""; made.cura ||= "custom"; made.model ||= book.get("custom").name; made.heated = ""; made.blank = true;
          made.nozzles = nozzlesOf(book.get("custom")); made.unsure.add("motors").add("height");
        }
      }
      // Up and down is another matter with a bed than on a router's table, and only a laser alone does without.
      const { printer: { kinematics }, stepper_x, stepper_y } = c, down = isDown(c), flat = isLaser(c) && !c.stepper_z;
      if (isDelta(c)) { if (!c.extruder) rebuild(c, "", false, size); } else if (known(kinematics) && (wasDown !== down || !flat && !c.stepper_z)) {
        rebuild(c, kinematics, false, [size[0], size[1], wasDown === down ? size[2] : ""], down, flat);
        Object.assign(c, { stepper_x, stepper_y });
      }
      for (const s of motorsOf(c)) if (!had.has(s)) made.late.add(s);
      if (isLaser(c)) made.lifts = !!c.stepper_z;
      complete(c, false);
      made.size = sizeOf(c);
    }
    const number = (id) => { const v = Number($(id).value.trim().replace(",", ".")); return Number.isFinite(v) ? v : NaN; };

    function nozzlesOf(printer) {
      const all = (printer?.variants || []).map((v) => Number(v.values?.machine_nozzle_size)).filter((n) => n > 0);
      return [...new Set(all.length ? all : [0.2, 0.4, 0.6, 0.8])].sort((a, b) => a - b);
    }
    /** What Cura says about a printer, if it does: what it has for all printers is not about this one. */
    const cura = (printer) => (key) => { const v = printer.overrides?.[key], n = v?.default_value ?? v?.value; return typeof n === "string" && /^-?[\d.]+$/.test(n) ? Number(n) : n; };
    function choose(id, which) {
      const printer = book.get(id), of = cura(printer), files = klipper.of[id] || [];
      problem = ""; made.answers.clear();
      Object.assign(made, { mains: "", pasted: "", again: null, left: [] });
      // Cura has one name for several: somebody has to say which of them this is.
      if (files[0]?.name && which === undefined) { made.which = { id, name: printer.name, files }; return go("exactly"); }
      const file = files[0]?.name ? files[which] : files[0], size = ["machine_width", "machine_depth", "machine_height"].map((k) => (id !== "custom" && typeof of(k) === "number" ? of(k) : ""));
      made.cura = id; made.model = printer.name; made.nozzles = nozzlesOf(printer);
      made.name ||= id === "custom" ? "Printer" : (file?.name || printer.name).split("/")[0].trim();
      Object.assign(made, { hints: {}, far: new Set(), stalls: [], size, marlin: file?.marlin || null, fine: {}, todo: new Set(), could: new Set(), typing: false, asked: new Set(), unsure: new Set(["motors", "switches", "height"]) });
      if (file?.config) fromKlipper(file, size, of); else {
        made.blank = true; made.endless = id === "custom" ? "" : !!printer.belt;
        const heated = of("machine_heated_bed"), nozzle = of("machine_nozzle_size");
        made.heated = typeof heated === "boolean" && id !== "custom" ? heated : "";
        made.config = {
          printer: { kinematics: "", max_velocity: "", max_accel: "" },
          extruder: { microsteps: "", full_steps_per_rotation: "", rotation_distance: "", nozzle_diameter: typeof nozzle === "number" && id !== "custom" ? nozzle : "", ...heaterOf() },
          ...(made.heated ? { heater_bed: heaterOf() } : {}), home_secure: { filament_path: "" },
        };
        made.source = id === "custom" ? "" : "Its size is Cura's. Nobody has written down the rest.";
        if (made.marlin) {
          const { moves, microsteps = "" } = made.marlin;
          if (moves) rebuild(made.config, moves, made.endless, size);
          made.fine = { xy: microsteps, z: microsteps };
          turns();
          made.source = `Its size is Cura's, and how it moves is Marlin's for the ${file.name || printer.name}.`;
        }
      }
      if (made.endless === true) made.unsure.delete("height");
      go("details");
    }
    /**
     * How far each axis goes in a turn, once it is known how fine the steps were that
     * Marlin counts to a mm. A turn is 200 steps unless somebody says that it is 400: only
     * how many there are to a mm matters, and that is the same either way.
     */
    function turns() {
      const c = made.config, full = Number(c.stepper_x?.full_steps_per_rotation) || 200;
      if (c.printer.kinematics !== made.marlin?.moves) return;
      (made.marlin.steps || []).forEach((steps, k) => { const fine = made.fine[k < 2 ? "xy" : "z"]; if (steps && fine) c[["stepper_x", "stepper_y", "stepper_z"][k]].rotation_distance = +(full * fine / steps).toFixed(4); });
    }
    /** Takes what Klipper has for exactly this printer, without what its file or another source puts in doubt. */
    function fromKlipper({ config, name, ask = [], set = {} }, size, of) {
      // As its own board is wired, if that stays.
      const { settings, wires = "", stalls = [] } = klipper.configs[config];
      made.mains = wires && (made.mains || "own"); made.pasted = wires && settings + wires;
      made.again = () => { fromKlipper({ config, name, ask, set }, size, of); made.asked.add("mains"); };
      const own = made.mains === "own", c = parse(made.pasted || settings, own);
      const put = (path, v) => { const [s, k] = path.split("."); if (c[s]) c[s][k] = v; };
      for (const [path, v] of Object.entries(set)) put(path, v);
      for (const path of ask) { put(path, ""); if (path.endsWith(".control")) for (const k of ["pid_kp", "pid_ki", "pid_kd"]) delete c[path.split(".")[0]][k]; }
      // How the drivers are set is not the printer's if its own board is gone.
      if (!own) for (const s of allMotorsOf(c)) c[s].microsteps = "";
      made.left = wire(c, true);
      // How high its probe is a person measures; until then it counts as touching with it.
      const feels = feeler(c); if (feels && !isCoil(feels)) c[feels].z_offset = 0;
      Object.assign(made, { config: c, stalls: own ? [] : stalls, blank: false, heated: !!c.heater_bed, endless: isBelt(c), source: `They are Klipper's for the ${name || made.model}.` });
      c.home_secure = { filament_path: "" };
      const differs = (a, b) => `Klipper's settings and Cura's do not agree: ${a} and ${b}. ${LOOK_UP()}`;
      const [w, d] = size;
      if (isDelta(c)) {
        const reach = c.printer.print_radius;
        // Klipper's file may leave out how wide the bed is. What Cura starts with is
        // beside it on some, and the head has to get there.
        if (reach === undefined && known(w)) {
          const first = String(of("machine_start_gcode") ?? "").matchAll(/^\s*G[0-3]\b[^;\r\n]*/gm);
          const far = Math.max(0, ...[...first].map(([line]) => Math.hypot(...["X", "Y"].map((a) => Number(new RegExp(`${a}(-?[\\d.]+)`).exec(line)?.[1]) || 0))));
          c.printer.print_radius = Math.max(w / 2, far);
          if (far > w / 2) c.home_secure.bed_size = w;
        } else if (known(reach) && known(w) && 2 * reach > w + 0.5) c.home_secure.bed_size = w;
        else if (known(reach) && known(w) && 2 * reach < w - 0.5) { made.hints.width = differs(2 * reach, w); c.printer.print_radius = ""; }
        if (ask.includes("printer.print_radius")) made.hints.width = `Klipper's settings and others do not agree. ${LOOK_UP()}`;
      } else {
        let wider = false;
        ["stepper_x", "stepper_y", "stepper_z"].forEach((s, k) => {
          const gets = Number(c[s].position_max), says = size[k];
          if (!known(says)) return;
          // On a belt only the width can be compared: Cura has how high it prints, and
          // Klipper how far the head goes up its leaning frame.
          if (made.endless) { if (k === 0 && gets > says + 0.5) c.home_secure.bed_size = `${w}, ${c.stepper_y.position_max}`; return; }
          if (gets < says - 0.5) {
            made.hints[s] = differs(gets, says);
            if (Number(c[s].position_endstop) >= gets - 1) { made.far.add(s); c[s].position_endstop = ""; }
            c[s].position_max = "";
          } else if (k < 2 && gets > says + 0.5) wider = true;
        });
        // The head gets further than there is a bed.
        if (wider) c.home_secure.bed_size = `${w}, ${d}`;
        if (ask.includes("stepper_z.rotation_distance")) made.hints.turnz = "It is 8 on some of these and 4 on others. Turn the screw once by hand, and measure how far it goes.";
      }
      if (made.endless) c.home_secure.belt_clear = "";
      complete(c, false);
    }
    /** Nobody finds out how big it is by moving its head to the edge: it could run into the frame. */
    const LOOK_UP = () => `Its maker says so, often as its build volume: look in the manual, or search for “${made.which?.chosen || (made.cura === "custom" ? "" : made.model) || "its name"} build volume”. Do not find out by moving the head.`;
    function chooseMill() {
      problem = "";
      Object.assign(made, { mains: "", pasted: "", again: null, left: [], cura: "", model: "", marlin: null, todo: new Set(), could: new Set(), typing: false, name: made.name || "Router", source: "", stalls: [], blank: true, endless: false, heated: false, hints: {}, far: new Set(), size: ["", "", ""], asked: new Set(), unsure: new Set(["motors", "switches"]) });
      made.config = { printer: { kinematics: "", max_velocity: "", max_accel: "" }, spindle: { max_speed: "" }, home_secure: {} };
      go("details");
    }
    function chooseLaser() {
      chooseMill();
      Object.assign(made, { name: made.name === "Router" ? "Laser" : made.name, lifts: "" });
      // What Grbl and LightBurn have for full power, and changed only by who knows better.
      made.config = { printer: { kinematics: "", max_velocity: "", max_accel: "" }, laser: newLaser(), home_secure: {} };
      go("details");
    }
    function chooseNeedle() {
      chooseMill();
      if (made.name === "Router") made.name = "Picker";
      made.config = { printer: { kinematics: "", max_velocity: "", max_accel: "" }, needle: newNeedle(), home_secure: {} };
      go("details");
    }
    const go = (to) => { screen = to; shown = ""; draw(); root.scrollTop = 0; };

    // ---- which one

    const OTHERS = `<button data-model="custom">Another 3D printer</button><button data-mill>A CNC router or mill</button><button data-laser>A laser cutter</button><button data-needle>A pick and place machine</button>`;
    // Those that Cura does not know, whose board keeps a Klipper of its own: prusa.js.
    const TAKEN = [["=one", "CORE One and One+, also Gen 2", "Prusa3D"], ["=onel", "CORE One L and L+", "Prusa3D"]];
    function which() {
      if (missing) return `<div class="needs bad"><p>The list of printers is not here</p><p class="small" style="margin-top:.3rem">${esc(missing)}</p></div>${forNextTime()}
        <div class="actions" style="margin-top:1rem"><button class="main" data-book style="text-align:center;border:0">Try again</button></div>
        <h2>Without the list</h2><p class="muted small">You are asked more about a printer: its size and how it moves. Or paste its Klipper settings.</p>${OTHERS}`;
      const words = find.toLowerCase().split(/\s+/).filter(Boolean), groups = new Map();
      let count = 0;
      for (const [id, name, maker] of [...book.list, ...TAKEN]) {
        if (id === "custom" || !words.every((w) => `${maker} ${name}`.toLowerCase().includes(w))) continue;
        if (words.length && ++count > 60) break;
        if (!groups.has(maker)) groups.set(maker, []);
        groups.get(maker).push([id, name]);
      }
      const makers = [...groups.keys()].sort((a, b) => a.localeCompare(b));
      const row = ([id, name]) => `<button data-model="${esc(id)}">${esc(name)}</button>`;
      return `${words.length
        ? makers.map((m) => `<h2>${esc(m)}</h2>${groups.get(m).map(row).join("")}`).join("") || `<p class="muted" style="padding:1rem 0">No printer has that name. Try a shorter word, or choose another one below.</p>`
        : makers.map((m) => `<details><summary>${esc(m)}</summary>${groups.get(m).map(row).join("")}</details>`).join("")}
        <h2>Not in the list</h2>${OTHERS}`;
    }

    /** Which of those that Cura has one name for. */
    function exactly() {
      const { name, files } = made.which;
      return `<div class="top"><h3 class="big">Which one exactly?</h3><button class="side" data-go="which">Back</button></div>
        <p class="muted">${esc(name)} is the name of more than one, and they differ inside.</p>
        <div class="models">${files.map((f, k) => `<button data-which="${k}">${esc(f.name)}</button>`).join("")}<button data-which="none">Another one, or I am not sure</button></div>`;
    }

    // ---- what there is to know about it

    /**
     * Everything that can be asked about this machine: `id`, the `part` of the
     * machine, `label` and `help`, how to `get` and `set` it, `pick` with what there is
     * to choose from or `min` and `max` of a number. `always`: also shown when known.
     * `free`: only a help to answer others.
     */
    function questions() {
      const c = made.config, all = [], bare = isBare(c), mill = !c.extruder && !bare, laser = isLaser(c), delta = isDelta(c), rare = rareOf(c), endless = isBelt(c), feels = feeler(c), size = sizeOf(c);
      const add = (part, id, label, more) => all.push({ part, id, label, ...more });
      const at = (paths, more = {}) => {
        const [s, k] = paths[0].split(".");
        return { get: () => c[s]?.[k] ?? "", set: (v) => paths.forEach((p) => { const [s, k] = p.split("."); if (c[s]) c[s][k] = v; }), there: c[s]?.[k] !== undefined, ...more };
      };
      const number = (part, id, label, paths, min, max, more) => { const q = at(paths, { min, max, ...more }); if (q.there) add(part, id, label, q); };
      const pick = (part, id, label, paths, list, more) => { const q = at(paths, { pick: list, ...more }); if (q.there) add(part, id, label, q); };

      const first = c.extruder || bare ? "the nozzle" : c.spindle ? "the spindle" : "the beam";
      const beside = (part, s, what) => { for (const [axis, where, less] of [["x", "to the right of", "to the left"], ["y", "behind", "in front"]]) number(part, `${s}-${axis}`, `How far ${where} ${first} ${what === "The beam" ? "the beam" : "its middle"} is, in mm`, [`${s}.${axis}_offset`], -500, 500, { always: true, help: `Less than 0 if it is ${less}.${axis === "x" ? " Make a mark with each of them without moving the machine, and measure from one to the other: what is cut on a print is off by as much as this is." : ""}` }); };
      const moves = [["cartesian", "A motor for each axis"], ["corexy", "CoreXY: two motors move the head together"], ...(mill || made.endless ? [] : [["delta", "Three arms (delta)"]])];
      if (made.cura === "custom") add("How it moves", "belt", "What it prints on", { pick: [[false, "A bed"], [true, "A belt without an end"]], always: true, get: () => made.endless, set: (v) => { made.endless = v === "true"; if (made.endless && delta) c.printer.kinematics = ""; rebuild(c, c.printer.kinematics, made.endless, made.size); } });
      if (made.blank && (made.cura !== "custom" || made.endless !== "")) add("How it moves", "how", "How the head moves", { pick: moves, always: true, get: () => c.printer.kinematics, set: (v) => rebuild(c, v, made.endless === true, made.size, mill && !laser, laser && made.lifts !== true) });
      if (laser && made.blank && known(c.printer.kinematics)) add("How it moves", "lifts", "Does a motor move the head or the table up and down?", { pick: [[false, "No"], [true, "Yes"]], always: true, help: "Many lasers are focused by hand.", get: () => made.lifts, set: (v) => { made.lifts = v === "true"; const keep = structuredClone(c); rebuild(c, c.printer.kinematics, false, made.size, false, !made.lifts); for (const s of ["stepper_x", "stepper_y"]) c[s] = keep[s]; } });
      if (made.pasted) add("Its own boards", "mains", "What drives its motors?", { pick: [["own", "The boards that it has"], ["here", "Drivers wired to this board"]], always: true, help: "Its own boards keep the Klipper that they have, and everything that is wired to them. This one takes the place of the computer that they were connected to.", get: () => made.mains, set: (v) => { made.mains = v; if (made.again) made.again(); else read(made.pasted); } });
      for (const s of Object.keys(c)) if (c[s].serial !== undefined) {
        add("Its own boards", `wire-${s.replace(/\W+/g, "-")}`, `How is ${s === "mcu" ? "the mainboard" : `its board ${boardName(s)}`} connected?`, { always: true, pick: [["usb", "USB"], ["uart1", "Serial wire 1"], ["uart2", "Serial wire 2"]], help: "Wire 1 is GPIO 14, to what the board hears on, and GPIO 15, from what it says on. Wire 2 is GPIO 16 and 17. For those its Klipper has to be made for that serial port, and as fast as it goes: 1000000 baud.", get: () => c[s].serial, set: (v) => { c[s].serial = v; if (v.startsWith("uart")) c[s].baud ??= 1000000; else delete c[s].baud; } });
      }
      if (onBus(c)) add("Its own boards", "canbus", "How is the CAN bus of its boards connected?", { always: true, pick: [["pins", "A transceiver on GPIO 12 and 13"], ["usb", "Over USB"]], help: "Over USB is with an adapter (candleLight, CANable, U2C), or a mainboard whose Klipper was made as a USB to CAN bus bridge.", get: () => c.home_secure.canbus, set: (v) => { c.home_secure.canbus = v; } });
      const moving = known(c.printer.kinematics), theirs = made.marlin && c.printer.kinematics === made.marlin.moves ? made.marlin : {}, counts = theirs.steps || [];

      // How big.
      const resize = (s, k) => (v) => {
        const section = c[s];
        if (mill && !laser && k === 2) { section.position_min = -v; return; }
        const low = mill && !laser ? Math.min(0, Number(section.position_min) || 0) : 0;
        // A switch at the far end stays there.
        const far = known(section.position_endstop) && known(section.position_max) && Number(section.position_endstop) >= section.position_max - 1;
        if (made.blank) made.size[k] = v;
        section.position_max = known(v) ? +v + low : v;
        if ((far || made.far.has(s)) && known(v)) section.position_endstop = section.position_max;
        if (far && !known(v)) made.far.add(s);
      };
      if (moving && delta) {
        add("How big it is", "size0", "Width of the bed, in mm", { min: 20, max: 1000, always: true, help: made.hints.width || (known(size[0]) ? "" : LOOK_UP()), get: () => (known(c.home_secure.bed_size) ? c.home_secure.bed_size : size[0]), set: (v) => { if (known(c.home_secure.bed_size) && known(v)) { c.home_secure.bed_size = v; c.printer.print_radius = Math.max(c.printer.print_radius, v / 2); } else c.printer.print_radius = known(v) ? v / 2 : ""; } });
        add("How big it is", "size2", "How high the nozzle is over the bed when its switches are pressed, in mm", { min: 10, max: 1000, always: true, help: "Measure it once with the head at the top. It is set exactly later, with a sheet of paper.", get: () => size[2], set: (v) => { const by = v - c.stepper_a.position_endstop; for (const s of ["stepper_b", "stepper_c"]) if (known(c[s].position_endstop) && known(v)) c[s].position_endstop = +(Number(c[s].position_endstop) + by).toFixed(3); c.stepper_a.position_endstop = v; } });
        number("The arms", "arm", "Length of an arm, from joint to joint, in mm", ["stepper_a.arm_length"], 20, 2000, { always: true, help: "Measure from the middle of one joint to the middle of the other, to a tenth of a millimetre if you can." });
        number("The arms", "radius", "From the middle to the joints, in mm", ["printer.delta_radius"], 10, 1000, { always: true, help: "With the head in the middle: how much further out an arm's upper joint is than its lower one, seen from above. A millimetre wrong makes prints hollow or domed." });
      } else if (moving && !rare) {
        const beside = known(c.home_secure.bed_size);
        if (beside) {
          const part = (k) => ({ min: 20, max: 1000, always: true, get: () => String(c.home_secure.bed_size).split(",")[k].trim(), set: (v) => { const both = String(c.home_secure.bed_size).split(","); both[k] = ` ${v}`; c.home_secure.bed_size = both.join(",").trim(); } });
          add("How big it is", "bed0", endless ? "Width of the belt that it prints on, in mm" : "Width of the bed, in mm", part(0));
          if (!endless) add("How big it is", "bed1", "Depth of the bed, in mm", part(1));
        }
        const names = beside ? ["How far X gets, in mm", endless ? "How far the head goes up its frame, in mm" : "How far Y gets, in mm", "How far Z gets, in mm"] : laser ? ["Width of what it cuts, in mm", "Depth of what it cuts, in mm", "How far it goes up and down, in mm"] : mill ? ["How far X goes, in mm", "How far Y goes, in mm", "How far Z goes, in mm"] : bare ? ["How far X goes, in mm", "How far Y goes, in mm", "How far Z goes, in mm"] : endless ? ["Width of the belt that it prints on, in mm", "How far the head goes up its frame, in mm", ""] : ["Width of the bed, in mm", "Depth of the bed, in mm", "How high it prints, in mm"];
        ["stepper_x", "stepper_y", "stepper_z"].forEach((s, k) => { if (c[s] && (k < 2 || !endless)) add("How big it is", `size${k}`, names[k], { min: 10, max: 1000, always: true, help: made.hints[s] || (known(size[k]) ? "" : LOOK_UP()), get: () => size[k], set: resize(s, k) }); });
        if (endless) number("How big it is", "clear", "How far the belt goes on after a part, in mm", ["home_secure.belt_clear"], 1, 5000, { always: true, help: "Far enough for the part to fall off: about from the nozzle to the end of the belt." });
      }

      // Motors.
      if (moving) {
        const motors = motorsOf(c), few = (list) => list.map((v) => [v, v]);
        const same = (key) => new Set(motors.map((s) => c[s][key])).size === 1;
        // Of those that came with another tool, if the ones that were there have something else.
        const late = motors.filter((s) => made.late.has(s)), those = (key) => (same(key) ? motors : late), of = (key) => (same(key) ? "" : ` of ${late.map((s) => ({ extruder: "the extruder", stepper_z: "Z", needle: "the needle" }[s] || s)).join(" and ")}`);
        if (those("microsteps").length) pick("The motors", "microsteps", `Microsteps${of("microsteps")}`, (same("microsteps") ? allMotorsOf(c) : late).map((s) => `${s}.microsteps`), few([1, 2, 4, 8, 16, 32, 64, 128, 256]), { help: "What your motor drivers are set to, by their jumpers or switches." });
        const turning = those("full_steps_per_rotation");
        if (turning.length) pick("The motors", "steps", `Steps in one turn${of("full_steps_per_rotation")}`, turning.map((s) => `${s}.full_steps_per_rotation`), [["200", "200 (1.8° each)"], ["400", "400 (0.9° each)"]], { help: "It is on the motors' labels.", set: (v) => { for (const s of turning) c[s].full_steps_per_rotation = v; turns(); } });
        // What Marlin counts says how far a turn goes only with how fine its board made the
        // steps, and that Marlin does not have unless it tells the drivers.
        if (!theirs.microsteps) for (const [id, name, of] of [["xy", "X and Y", counts.slice(0, 2)], ["z", "Z", counts.slice(2)]]) if (of.some(Boolean)) {
          add("The motors", `fine-${id}`, `Microsteps that its old board made for ${name}`, { free: true, pick: few([8, 16, 32, 64, 128]), get: () => made.fine[id] ?? "", set: (v) => { made.fine[id] = Number(v); turns(); }, help: `Marlin has ${[...new Set(of.filter(Boolean))].join(" and ")} steps per mm there. With this and the steps in one turn, the rest is worked out. Leave it if you are not sure, and measure instead.` });
        }
        const turn = "For a belt: how many teeth the motor's wheel has, times how far they are apart. For a screw: how far one turn moves it. Or work it out from the steps per mm in its old firmware (M503 shows them after M92): steps in one turn × microsteps there ÷ steps per mm.";
        const far = (id, name, list, help) => number("The motors", `turn-${id}`, `${name} moves in one turn of its motor, in mm`, list.map((s) => `${s}.rotation_distance`), 0.01, 1000, { help });
        if (delta) far("a", "A carriage", ["stepper_a", "stepper_b", "stepper_c"], turn);
        else if (rare) { /* These are asked for by nobody: they are in its settings. */ }
        else { far("x", "X", ["stepper_x"], turn); far("y", "Y", ["stepper_y"]); far("z", endless ? "The belt" : laser ? "What goes up and down" : "Z", ["stepper_z"], made.hints.turnz); }
        far("e", "Filament", ["extruder"], "Steps in one turn × microsteps ÷ steps per mm of the extruder, as above. Measure it to be exact: mark the filament, and see how much goes in.");
        // Switches.
        if (!delta && !rare && !endless) {
          const both = ["stepper_x", "stepper_y"], has = (s) => !isByHand(c, s), blank = both.some((s) => c[s].endstop_pin === "");
          add("The switches", "ends", "Which of X and Y have a switch at one end?", {
            always: true, pick: [["xy", "Both"], ["x", "Only X"], ["y", "Only Y"], ["none", "Neither"]],
            get: () => (blank ? "" : `${has("stepper_x") ? "x" : ""}${has("stepper_y") ? "y" : ""}` || "none"),
            set: (v) => both.forEach((s, k) => {
              const now = v.includes("xy"[k]), at = c[s];
              if (at.endstop_pin !== "" && now === has(s)) return;
              // Without one it is pushed to the front left corner, and that is zero. Where a printer's nozzle is there is measured.
              at.endstop_pin = now ? "^!" : "none"; delete at.homing_positive_dir; at.position_endstop = now || c.extruder ? "" : 0;
              made.far.delete(s); made.unsure.add("switches"); if (c.extruder) made.unsure.add("height");
            }),
            help: both.every(has) && !blank ? "" : "Without one, you push the head to its end by hand each time the machine is switched on or was stopped, and say so in the app. From then on it knows where it is, as others do.",
          });
        }
        if (mill && !laser && c.stepper_z) add("The switches", "top", "Is there a switch at the top of Z?", { always: true, pick: [["yes", "Yes"], ["none", "No"]], get: () => (c.stepper_z.endstop_pin === "" ? "" : isByHand(c, "stepper_z") ? "none" : "yes"), set: (v) => { c.stepper_z.endstop_pin = v === "yes" ? "^!" : "none"; made.unsure.add("switches"); }, help: "Without one, you turn it all the way up by hand each time." });
        if (!delta && !rare) {
          // At which end it is Marlin knows, and not how far from the bed.
          const end = (k, low, high) => (theirs.ends?.[k] ? `It is at the ${theirs.ends[k] > 0 ? high : low}. ` : "");
          const side = (edge, past) => `It is 0 if the nozzle is right at the ${edge} edge of the bed then, less than 0 if it is past it. ${past}`;
          for (const [s, id, name, low, high] of [["stepper_x", "x", "X", "left", "right"], ["stepper_y", "y", "Y", "front", "back"]]) {
            const k = id === "x" ? 0 : 1;
            const hand = isByHand(c, s);
            if (mill || endless && k || known(c[s].position_endstop) || c[s].position_endstop === undefined || made.far.has(s)) continue;
            // Only for finding it: how far it is from the bed is measured then.
            c[s].homing_positive_dir ??= theirs.ends?.[k] ? String(theirs.ends[k] > 0) : "";
            pick("The switches", `side-${id}`, hand ? `Which end you push ${name} to` : `Which end ${name}'s switch is at`, [`${s}.homing_positive_dir`], [["false", `The ${low}`], ["true", `The ${high}`]], { always: true });
          }
          const when = (s) => (isByHand(c, s) ? "you have pushed it to its end" : "its switch is pressed");
          if (!mill || !isByHand(c, "stepper_x")) number("The switches", "end-x", `Where X is when ${when("stepper_x")}, in mm`, ["stepper_x.position_endstop"], -1000, 1000, { help: laser ? "0 at the left, or the width of what it cuts at the right." : end(0, "left", "right") + side("left", "At the right edge it is the width of the bed.") });
          if (!mill || !isByHand(c, "stepper_y")) number("The switches", "end-y", `Where Y is when ${when("stepper_y")}, in mm`, ["stepper_y.position_endstop"], -1000, 1000, { help: laser ? "0 at the front, or the depth of what it cuts at the back." : endless ? "0 if the nozzle just touches the belt then." : end(1, "front", "back") + side("front", "At the back edge it is the depth of the bed.") });
        }
        if (laser && c.stepper_z) {
          c.stepper_z.homing_positive_dir ??= ""; c.stepper_z.endstop_pin ||= "^!";
          add("The switches", "end-z", "Where the switch of what goes up and down is", { pick: [["false", "Pressed when it is at 0"], ["true", "Pressed at the other end"], ["none", "There is none"]], get: () => (isByHand(c, "stepper_z") ? "none" : c.stepper_z.homing_positive_dir), set: (v) => { Object.assign(c.stepper_z, { endstop_pin: v === "none" ? "none" : "^!", homing_positive_dir: v === "none" ? "false" : v, position_endstop: v === "none" ? 0 : "" }); made.unsure.add("switches"); }, always: true, help: isByHand(c, "stepper_z") ? "Then you turn it to 0 by hand each time. Going up in Z has to take the head and the sheet away from each other." : "Going up in Z has to take the head and the sheet away from each other." });
        }
        if (!mill && !endless && !rare) {
          const unknown = !delta && c.stepper_z.endstop_pin === "";
          add("The switches", "feels", "What feels the bed", { always: true, pick: [["switch", delta ? "Nothing" : "A switch"], ["probe", "A probe"], ["bltouch", "A BLTouch"]], get: () => (unknown ? "" : feels || "switch"), set: (v) => { feelWith(c, v); if (v === "switch" && theirs.ends?.[2]) c.stepper_z.homing_positive_dir = String(theirs.ends[2] > 0); made.unsure.add("switches"); made.unsure.add("height"); }, help: feels ? "With it the bed is measured, and the first layers follow it." : "" });
          pick("The switches", "end-z", "Where Z's switch is", ["stepper_z.homing_positive_dir"], [["false", "Pressed when the nozzle is at the bed"], ["true", "Pressed at the other end"]], { always: true });
          if (feels) for (const [axis, where] of [["x", "to the right of"], ["y", "behind"]]) number("The switches", `probe-${axis}`, `How far ${where} the nozzle the probe is, in mm`, [`${feels}.${axis}_offset`], -200, 200, { always: true, help: axis === "x" ? "Less than 0 if it is to the left." : "Less than 0 if it is in front." });
        }
        // Speeds.
        const old = "M203 (speeds) and M201 (accelerations) in its old firmware, or its maker, say so.";
        number("Speeds", "speed", "Fastest it may move, in mm/s", ["printer.max_velocity"], 1, 100000, { help: old });
        number("Speeds", "accel", "Fastest it may speed up, in mm/s²", ["printer.max_accel"], 1, 100000);
        number("Speeds", "speed-z", `Fastest ${endless ? "the belt" : "Z"} may move, in mm/s`, ["printer.max_z_velocity"], 0.1, 100000);
        number("Speeds", "accel-z", `Fastest ${endless ? "the belt" : "Z"} may speed up, in mm/s²`, ["printer.max_z_accel"], 1, 100000);
      }
      if (c.laser) {
        const tube = c.laser.type === "co2";
        pick("The laser", "type", "What makes its light", ["laser.type"], [["diode", "Laser diodes"], ["co2", "A CO₂ tube"]], { always: true, set: (v) => { c.laser.type = v; if (v === "co2") c.laser.min_power ??= ""; else delete c.laser.min_power; }, help: "Small modules that shine blue have diodes. A CO₂ laser is a long glass or metal tube with mirrors, and its light cannot be seen." });
        beside("The laser", "laser", "The beam");
        pick("The laser", "cycle", "How fast its power input may be switched", ["laser.cycle_time"], [["0.001", "1 kHz"], ["0.0002", "5 kHz"], ["0.0001", "10 kHz"], ["0.00005", "20 kHz"]], { always: true, help: "Its manual, or that of its power supply, says so under PWM or TTL. The input has to be one that is off while it gets nothing." });
        add("The laser", "most", "The most power it may ever have, in %", { always: true, min: 1, max: 100, help: tube ? "What its maker allows for long. A tube wears out quickly at 100%." : "What its maker allows for long.", get: () => (known(c.laser.max_power) ? +(c.laser.max_power * 100).toFixed(1) : ""), set: (v) => { c.laser.max_power = known(v) ? +(v / 100).toFixed(4) : ""; } });
        if (tube) add("The laser", "least", "The least power that lights it, in %", { always: true, min: 0, max: 50, help: "A tube stays dark, or flickers, below about a tenth of its power. Find out where that ends with its own panel, or ask its maker. Where there is light at all there is never less. 0 if there is no such limit.", get: () => (known(c.laser.min_power) ? +(c.laser.min_power * 100).toFixed(1) : ""), set: (v) => { c.laser.min_power = known(v) ? +(v / 100).toFixed(4) : ""; } });
        number("The laser", "scale", "What S is full power in your files", ["laser.scale"], 1, 100000, { always: true, help: "1000 in LightBurn and Grbl, unless you changed it there ($30). With another number here everything is too strong or too weak." });
        const guards = (key, id, label, yes, help) => add("What keeps you safe", id, label, { always: true, pick: [["^!", yes], ["none", "No"]], get: () => c.laser[key], set: (v) => { c.laser[key] = v; made.unsure.add("switches"); }, help });
        guards("lid_pin", "lid", "Does it have a lid with a switch that this board can see?", "Yes", `Opened, the beam goes off at once and the job waits. That is for convenience and not enough for your eyes: the switch has to cut the laser's own power as well, whatever this chip does. Several switches, of a lid and a door, go one after the other on the same wire. ${tube ? "Without a lid, whoever is in the room needs goggles made for 10,600 nm, which is what a CO₂ laser has." : "Without a lid, whoever is in the room needs goggles made for the wavelength on its label."}`);
        guards("cooling_pin", "cooling", "Does something say that it is cooled, a flow switch or the chiller?", "Yes", tube ? "It has to: a tube without cooling cracks within a minute." : "One with only a fan of its own has nothing like that.");
      }
      if (c.spindle) { beside("The spindle", "spindle", "Its middle"); number("The spindle", "spin", "Fastest it turns, in turns a minute", ["spindle.max_speed"], 1, 100000, { always: true }); }
      if (c.needle) {
        beside("The needle", "needle", "Its middle");
        const vacuum = "output_pin vacuum", said = made.needle ||= { turns: String(isTurning(c)), vacuum: String(!!c[vacuum]) };
        if (mill) add("The needle", "turns", "Does a motor turn it?", { always: true, pick: [["true", "Yes"], ["false", "No"]], get: () => said.turns, set: (v) => { said.turns = v; if (v === "true") { c.needle = { ...c.needle, microsteps: "", full_steps_per_rotation: "", rotation_distance: "360" }; made.late.add("needle"); made.unsure.add("motors"); } else for (const key of Object.keys(c.needle)) if (!key.endsWith("_offset")) delete c.needle[key]; }, help: "It is wired to where a printer has its extruder. Without one, parts have to lie as they are to be on the board." });
        number("The needle", "round", "How far it turns in one turn of its motor, in degrees", ["needle.rotation_distance"], 1, 1000, { always: true, help: "360 if it sits on the motor's own shaft." });
        add("The needle", "vacuum", "Can this board switch its vacuum?", { always: true, pick: [["true", "Yes"], ["false", "No, it is always on"]], get: () => said.vacuum, set: (v) => { said.vacuum = v; if (v === "false") delete c[vacuum]; else if (!c[vacuum]) { const all = write(c), pin = [...freePins(c)].find((n) => !PINS.chain.includes(n) && !new RegExp(`gpio${n}\\b`).test(all)); if (pin === undefined) throw new Error("No pin of this board is left for it"); c[vacuum] = { pin: `gpio${pin}` }; } }, help: c[vacuum] ? `A pump or a valve on ${c[vacuum].pin.replace("gpio", "GPIO ")}, through a transistor.` : "A pump or a valve that is on while a part hangs on the needle. Without one the paste has to hold a part better than the needle does." });
      }
      if (mill) return all;

      // What is hot.
      const hot = (part, s, id, what) => {
        const own = Object.keys(c).filter(isSensor).map((name) => name.replace(/^\S+\s+/, "").trim()), now = c[s].sensor_type;
        pick(part, `sensor-${id}`, "Temperature sensor", [`${s}.sensor_type`], [...new Set([...own, ...(known(now) ? [now] : []), ...SENSORS, "PT1000"])].map((v) => [v, v]), { help: "The part's name, from its manual or maker. A wrong one reads wrong temperatures." });
        number(part, `max-${id}`, `Hottest ${what} may get, in °C`, [`${s}.max_temp`], 30, 500, { help: "What its maker allows." });
        const control = `${s}.control`;
        pick(part, `control-${id}`, "How it is kept at a temperature", [control], [["pid", "With PID numbers"], ["watermark", "Only switched on and off"]], { set: (v) => { c[s].control = v; for (const k of ["pid_kp", "pid_ki", "pid_kd"]) if (v === "pid") c[s][k] ??= ""; else delete c[s][k]; }, help: `The numbers are in its old firmware: M503 shows them after ${id === "nozzle" ? "M301" : "M304"}. Without them, choose on and off: the temperature then goes up and down by a few degrees.` });
        for (const k of ["p", "i", "d"]) number(part, `pid-${k}-${id}`, `K${k}`, [`${s}.pid_k${k}`], 0, 100000);
      };
      if (bare) { if (c.heater_bed) hot("The bed", "heater_bed", "bed", "the bed"); return all; }
      const nozzle = c.extruder.nozzle_diameter, widths = [...new Set([...made.nozzles, ...(known(nozzle) ? [Number(nozzle)] : [])])].sort((a, b) => a - b);
      add("The nozzle", "nozzle", "Width of the nozzle, in mm", { always: true, pick: widths.map((n) => [n, n]), get: () => (known(nozzle) ? Number(nozzle) : ""), set: (v) => { c.extruder.nozzle_diameter = v; } });
      number("The nozzle", "path", "Filament from the extruder's wheels to the tip of the nozzle, in mm", ["home_secure.filament_path"], 1, 3000, { always: true, help: "The length of the tube and the hot end. It is pushed in and pulled out by that much." });
      add("The filament", "sees", "What feels whether there is any", { always: true, pick: [["no", "Nothing"], ["switch", "A switch"], ["wheel", "A wheel it turns"]], get: () => (c[FILAMENT] ? "switch" : c[WHEEL] ? "wheel" : "no"), set: (v) => {
        if (v !== "switch") delete c[FILAMENT]; else c[FILAMENT] ||= { switch_pin: "^!" };
        // Klipper's own, which leaves room for most.
        if (v !== "wheel") delete c[WHEEL]; else c[WHEEL] ||= { switch_pin: "^", detection_length: "7" };
        if (v !== "no") made.unsure.add("switches");
      }, help: "With either, a print waits for another roll when the filament runs out. A wheel also notices when it hangs on its roll or the nozzle is blocked. With nothing, the print waits when the roll is empty by the count." });
      if (c[WHEEL]) number("The filament", "every", "After how much filament without a turn of the wheel something is wrong, in mm", [`${WHEEL}.detection_length`], 0.5, 200, { always: true, help: "Klipper's 7 does for most wheels. More if prints stop for no reason." });
      hot("The nozzle", "extruder", "nozzle", "the nozzle");
      if (made.blank) add("The bed", "heated", "Is it heated?", { pick: [[true, "Yes"], [false, "No"]], get: () => made.heated, set: (v) => { made.heated = v === "true"; if (made.heated) c.heater_bed ||= heaterOf(); else delete c.heater_bed; } });
      if (c.heater_bed) hot(endless ? "The belt's heater" : "The bed", "heater_bed", "bed", endless ? "the belt" : "the bed");
      return all;
    }
    /** What the machine helps to measure once it moves, if it is not known: which word stands for it, and which questions it answers. */
    function measurable() {
      // A mill's and a laser's settings are said, not measured.
      const c = made.config;
      if (isMill()) return isBare(c) && c.heater_bed ? { "tune-bed": ["control-bed"] } : {};
      const delta = isDelta(c), belt = isBelt(c), out = { "turn-e": ["turn-e"], path: ["path"], "tune-nozzle": ["control-nozzle"], ...(c.heater_bed ? { "tune-bed": ["control-bed"] } : {}) };
      if (delta) out["turn-a"] = ["turn-a"]; else if (c.stepper_x && !rareOf(c)) {
        Object.assign(out, { "turn-x": ["turn-x"], "turn-y": ["turn-y"], "turn-z": ["turn-z"] });
        if (!made.far.has("stepper_x")) out["end-x"] = ["end-x"];
        if (!belt && !made.far.has("stepper_y")) out["end-y"] = ["end-y"];
      }
      return out;
    }
    /** Of the questions, those that nobody has to answer because the machine helps with them. */
    function later(all) {
      const open = new Set(all.filter((q) => !known(q.get())).map((q) => q.id)), words = Object.entries(measurable()).filter(([, ids]) => ids.every((id) => open.has(id))).map(([word]) => word);
      // Both motors of a CoreXY move the head together, so they are measured together.
      const partner = partnerOf(made.config), turning = ["turn-x", `turn-${partner?.at(-1)}`];
      if (partner && turning.some((t) => words.includes(t)) && !turning.every((t) => words.includes(t))) return { words: words.filter((w) => !turning.includes(w)), ids: words.filter((w) => !turning.includes(w)).flatMap((w) => measurable()[w]) };
      const ids = words.flatMap((word) => measurable()[word]);
      // How many steps there are in a turn only matters to somebody who counts teeth.
      if (!["turn-x", "turn-y", "turn-z", "turn-a", "turn-e"].some((id) => all.some((q) => q.id === id && known(q.get()) && !made.marlin?.steps))) ids.push("steps");
      return { words, ids };
    }
    const blanks = (all) => { const { ids } = later(all); return all.filter((q) => !q.free && !known(q.get()) && !ids.includes(q.id)); };

    function details() {
      const c = made.config, all = questions(), open = blanks(all);
      const { ids } = later(all);
      for (const q of all) { if (open.includes(q)) made.asked.add(q.id); if (q.free || ids.includes(q.id)) made.could.add(q.id); }
      // What the printer helps with stays together, whether somebody says it or not.
      const could = all.filter((q) => made.could.has(q.id) && !open.includes(q)), asked = all.filter((q) => made.asked.has(q.id) && !could.includes(q)), rest = all.filter((q) => q.always && !made.asked.has(q.id) && !could.includes(q));
      const words = later(all).words, MEASURED = [[/^turn-[xyza]$/, "how far each motor moves it"], [/^end-/, "where its switches are"], [/^tune-/, "how its heaters are best driven"], [/^turn-e$/, "how much filament goes in"], [/^path$/, "how far that is from the nozzle"]].filter(([is]) => words.some((w) => is.test(w))).map(([, text]) => text);
      const one = (q) => {
        const now = q.get(), help = q.help ? `<p class="small muted">${esc(q.help)}</p>` : "", bad = made.missed === q.id ? `aria-invalid="true"` : "";
        if (!q.pick) return `<div><label><span>${esc(q.label)}</span><input type="text" inputmode="decimal" id="su-${q.id}" data-q="${q.id}" value="${esc(now)}" ${bad} autocomplete="off"></label>${help}</div>`;
        if (q.pick.length > 6) return `<div><label><span>${esc(q.label)}</span><select id="su-${q.id}" data-q="${q.id}" ${bad}><option value="">Choose…</option>${q.pick.map(([v, text]) => `<option value="${esc(v)}" ${String(v) === String(now) ? "selected" : ""}>${esc(text)}</option>`).join("")}</select></label>${help}</div>`;
        return `<div><span class="muted small">${esc(q.label)}</span><div class="kinds" role="group" id="su-${q.id}" ${bad}>${q.pick.map(([v, text]) => `<button data-set="${q.id}" data-v="${esc(v)}" aria-pressed="${String(v) === String(now)}">${esc(text)}</button>`).join("")}</div>${help}</div>`;
      };
      const parts = (list) => [...new Set(list.map((q) => q.part))].map((part) => `<h4>${esc(part)}</h4>${list.filter((q) => q.part === part).map(one).join("")}`).join("");
      return `<div class="top"><h3 class="big">${old ? esc(old.name) : esc(made.which?.chosen || made.model || "Your machine")}</h3><button class="side" data-go="${old ? "close" : made.which ? "exactly" : "which"}">${old ? "Cancel" : "Back"}</button></div>
        <div class="group"><label><span>What do you call it?</span><input type="text" id="su-name" maxlength="40" value="${esc(made.name)}"></label>
          <div><p>What it has</p><div class="kinds" role="group" aria-label="What it has" id="su-tools">${Object.entries(TOOLS).map(([tool, name]) => `<button data-tool="${tool}" aria-pressed="${!!c[tool]}">${name}</button>`).join("")}</div>
            <p class="small muted">${Object.keys(TOOLS).filter((t) => c[t]).length > 1 ? "One of them works at a time, by what a file is for." : isBare(c) ? "It has none of these, by its settings: files for it move, switch and heat what there is." : "Choose more than one if they are on the same machine."}</p></div></div>
        ${asked.length ? `<div class="needs" id="su-needs"><h3>${open.length ? `Still needed: ${open.length}` : "That is all of it"}</h3><p class="small">${made.cura && made.cura !== "custom" ? "Nobody has written these down for exactly this printer, or it depends on yours." : "It is set up with what you say here."} A wrong value can damage it, so nothing is guessed. Look in its manual, ask its maker, or measure.</p><div class="ask">${parts(asked)}</div></div>` : ""}
        ${could.length ? `<div class="group" id="su-later" data-words="${words.join(" ")}"><div><p>${words.length ? "Measured with the printer" : "Said, and not measured"}</p><p class="small muted">${words.length ? `Next, the app has the printer make small moves and tells you what to measure: ${MEASURED.join(", ")}.` : ""} ${made.typing ? "Say what you know already. What you leave empty is measured." : ""}</p>
          ${made.typing ? `<div class="ask">${parts(could)}</div>` : `<div class="actions" style="margin-top:.6rem"><button class="side" data-typing>I know some of it already</button></div>`}</div></div>` : ""}
        ${made.stalls.length ? `<div class="needs"><h3>${made.stalls.join(" and ")} ${made.stalls.length > 1 ? "have" : "has"} no switch</h3><p class="small">This printer notices when it hits the end. That is not supported yet: fit a switch there${made.stalls.includes("Z") ? "" : ", or say below that there is none, and push it to its end by hand each time"}.</p></div>` : ""}
        ${rest.length ? `<div class="group"><div><p>What is known</p><p class="small muted">${esc(made.source)} Change what is different on yours.</p><div class="ask">${parts(rest)}</div></div></div>` : ""}
        ${wiring(c)}
        <div class="group"><details><summary>All settings, or a printer.cfg</summary><p class="small muted">If this machine ran Klipper, paste its whole printer.cfg here, and behind it the files that it includes: what matters is taken out of them, macros too.</p>
          <textarea id="su-config" spellcheck="false" autocapitalize="none" autocomplete="off" aria-label="Settings" style="margin:.6rem 0">${esc(write(c))}</textarea></details></div>
        <p class="danger" id="su-problem" role="alert" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="main" data-save ${busy ? "disabled" : ""}>${old ? "Save" : "Set it up"}</button></div>`;
    }
    /** Which pin of the board everything that not every machine has goes to. */
    function wiring(c) {
      const WORDS = { pin: "", pins: "", heater_pin: "the heater", sensor_pin: "the thermistor", wire: "its data wire", red_pin: "red", green_pin: "green", blue_pin: "blue", white_pin: "white", step_pin: "its steps", dir_pin: "its direction", endstop_pin: "its switch" };
      const boards = ownBoards(c), rows = Object.keys(c).filter((s) => (isExtra(s) || GOES.test(s) && pinsOf(c, s).length) && !s.startsWith("multi_pin ") && !pinsOf(c, s).every(([key]) => isWhole(c, boards, c[s][key]))).map((s) => [s, pinsOf(c, s).map(([key]) => { const many = /multi_pin:\s*(\S+)/.exec(c[s][key]), pins = many ? c[Object.keys(c).find((m) => m.startsWith("multi_pin ") && m.slice(10).trim() === many[1])]?.pins || "" : c[s][key]; const word = WORDS[key === "sensor_pin" && isWired(c, s) ? "wire" : key]; return `${word ? `${word} on ` : ""}${pins.replace(/gpio/g, "GPIO ").replace(/!/g, "")}`; }).join(", ")]).filter(([, pins]) => pins);
      if (!rows.length && !made.left.length) return "";
      const left = (why) => made.left.filter(([, because]) => because === why).map(([s]) => esc(nameOf(s)));
      return `<div class="group" id="su-wiring"><div><p>What else it has</p><p class="small muted">${rows.length ? "Wire each to this pin of the board, through a transistor or a driver as its own board had. Lights in a chain and servos take the pin itself." : ""}</p></div>
        ${rows.map(([s, pins]) => `<div class="row"><div class="grow">${esc(nameOf(s))}</div><span class="muted small" style="max-width:65%;text-align:right">${esc(pins)}</span></div>`).join("")}
        ${rows.some(([s]) => isWired(c, s)) ? `<div><p class="small muted">A DS18B20 has three wires: ground, 3.3 V and data, with a 4.7 kΩ resistor from data to 3.3 V. Several of them go on the same three.</p></div>` : ""}
        ${left("number").length ? `<div><p class="small"><strong>Left out:</strong> ${left("number").join(", ")}. A DS18B20 has a serial_no like 28-0316a2794f1b, as Linux lists it under /sys/bus/w1/devices. If it is the only one, any does as well.</p></div>` : ""}
        ${left("apart").length ? `<div><p class="small"><strong>Left out:</strong> ${left("apart").join(", ")}. Some of its pins are on a board of the printer's own, and some are not.</p></div>` : ""}
        ${left("sensor").length ? `<div><p class="small"><strong>Left out:</strong> ${left("sensor").join(", ")}. A sensor like that is not supported.</p></div>` : ""}
        ${left("lights").length ? `<div><p class="small"><strong>Left out:</strong> ${left("lights").join(", ")}. Lights like these have to be on a mainboard that stays in the printer.</p></div>` : ""}
        ${left("pins").length ? `<div><p class="small"><strong>Left out:</strong> ${left("pins").join(", ")}. This board has ${PINS.spare.length} pins for such things, ${PINS.sense.length} of which can take a thermistor, and one more for lights in a chain. ${freePins(c).size > PINS.spare.length ? "" : "A laser, a probe and a switch for the filament take some of them. "}It can tell two servos where to go.</p></div>` : ""}</div>`;
    }
    /** Takes somebody's own settings. Whether they are any. */
    function read(text) {
      const pasted = parse(text, made.mains === "own"), mill = isMill();
      // What is still to be measured of it is missing there.
      if (pasted.home_secure) { delete pasted.home_secure.unmeasured; delete pasted.home_secure.unchecked; }
      if (!pasted.printer || !(pasted.stepper_x || pasted.stepper_a || rareOf(pasted))) return false;
      // Whose pins they are is said by whether there is a board that they are of.
      made.left = wire(pasted, /^\[mcu\]/m.test(text) && !/^\[home_secure\]/m.test(text));
      made.config = pasted; made.marlin = null; made.source = "They are your own."; made.asked = new Set(made.pasted ? ["mains"] : []); made.could = new Set();
      recognise(pasted);
      if (!old && mill !== isMill() && isMill()) made.cura = made.model = "";
      // The motors and switches are on another board now, whatever the settings say.
      if (!old) made.unsure = new Set([...(rareOf(pasted)?.still && isMill() ? [] : ["motors"]), "switches", ...(isMill() || made.endless && !feelsBelt(pasted) || rareOf(pasted)?.free ? [] : ["height"])]);
      return true;
    }
    /** Takes what is typed on that screen into the settings, whether it is all there or not. False if something of it makes no sense. */
    function gather() {
      made.name = $("su-name").value.trim(); made.missed = "";
      const text = $("su-config").value;
      if (text !== write(made.config)) {
        // What was answered to the text before that does not count for this one.
        const foreign = /^\[mcu\]/m.test(text) && !/^\[home_secure\]/m.test(text);
        made.pasted = foreign && !boardsOf(text).has("mcu") && /^step_pin\s*[:=]/m.test(text) ? text : ""; made.mains = made.pasted && "own"; made.again = null;
        // They are as they were typed there, not as in the fields above.
        for (const f of body.querySelectorAll("#su-needs [data-q], #su-later [data-q]")) if (f.value.trim()) made.answers.set(f.dataset.q, f.value.trim().replace(",", "."));
        if (!read(text)) { problem = "Those are not the settings of a machine: [printer] or its motors are missing."; return false; }
        if (made.pasted) made.asked.add("mains");
        // What was answered before counts for what is not in there.
        for (const [id, v] of made.answers) { const q = questions().find((q) => q.id === id); if (q && !known(q.get()) && (q.pick || Number(v) >= q.min && Number(v) <= q.max)) q.set(q.pick ? v : Number(v)); }
        return true;
      }
      const all = questions();
      for (const field of body.querySelectorAll("[data-q]")) {
        const q = all.find((q) => q.id === field.dataset.q), v = field.value.trim().replace(",", "."); if (!q || v === String(q.get())) continue;
        if (q.pick || !v) { q.set(v); continue; }
        if (!Number.isFinite(Number(v)) || Number(v) < q.min || Number(v) > q.max) { made.missed = q.id; problem = `${q.label}: that has to be a number from ${q.min} to ${q.max}.`; return false; }
        q.set(Number(v));
      }
      return true;
    }
    /** The same, and it has to be whole. */
    function take() {
      if (!gather()) return false;
      const amiss = (id, text) => { made.missed = id; problem = text; return false; };
      if (!made.name) return amiss("", "It needs a name.");
      const all = questions(), open = blanks(all);
      if (open.length) return amiss(open[0].id, `Still missing: ${open.slice(0, 3).map((q) => q.label.replace(/, in .*/, "").toLowerCase()).join("; ")}${open.length > 3 ? `; and ${open.length - 3} more` : ""}.`);
      const c = made.config;
      if (c.laser?.type === "co2" && c.laser.cooling_pin === "none") return amiss("cooling", "A CO₂ tube has to have something that says that it is cooled, such as a flow switch: without water it cracks within a minute.");
      if (known(c.laser?.min_power) && !(Number(c.laser.min_power) < Number(c.laser.max_power))) return amiss("least", "The least power has to be less than the most.");
      if (rareOf(c)) { /* The device looks at these. */ } else if (isDelta(c)) { if (!(Number(c.stepper_a.arm_length) > Number(c.printer.delta_radius))) return amiss("arm", "The arms have to be longer than it is from the middle to their joints."); } else {
        for (const [s, id, name] of [["stepper_x", "end-x", "X"], ["stepper_y", "end-y", "Y"]]) {
          if (!known(c[s].position_endstop)) continue;
          // Which end that is it says by itself.
          delete c[s].homing_positive_dir;
          const at = c[s], end = Number(at.position_endstop), max = Number(at.position_max), min = Number(at.position_min) || 0;
          if (end > min + (max - min) / 4 && end < max - (max - min) / 4) return amiss(id, `${name}'s ${isByHand(c, s) ? "place" : "switch"} is not near either end like that.`);
          reach(c, s);
        }
        const z = c.stepper_z;
        if (z && known(z.homing_positive_dir) && !known(z.position_endstop)) z.position_endstop = z.homing_positive_dir === "true" ? z.position_max : 0;
      }
      // The rest is measured. A heater is only switched on and off until then.
      made.todo = new Set([...later(all).words, ...[...made.todo].filter((word) => word.startsWith("tune-") && c[word === "tune-bed" ? "heater_bed" : "extruder"]?.control === "watermark")]);
      for (const [word, s] of [["tune-nozzle", "extruder"], ["tune-bed", "heater_bed"]]) if (made.todo.has(word) && c[s]) c[s].control = "watermark";
      if (feeler(c) && !c.bed_mesh) c.bed_mesh = meshOf(c);
      return true;
    }
    /** The head gets as far as the switch, past the edge of the bed or not. */
    function reach(c, s) {
      const at = c[s], end = Number(at.position_endstop);
      if (end < (Number(at.position_min) || 0)) at.position_min = end;
      if (end > Number(at.position_max)) { c.home_secure.bed_size ??= `${c.stepper_x.position_max}, ${c.stepper_y.position_max}`; at.position_max = end; }
    }
    /** What still has to be tried goes with the settings: until then it gets nothing to make. */
    function note() {
      const c = made.config.home_secure ||= {};
      if (made.todo.size) c.unmeasured = [...made.todo].join(" "); else delete c.unmeasured;
      if (made.unsure.size) c.unchecked = [...made.unsure].join(" "); else delete c.unchecked;
    }
    /** Gives the settings to the device. */
    async function save() {
      // A tool or a probe that was added since may need some of the pins.
      made.left.push(...wire(made.config, false));
      note();
      const settings = write(made.config);
      const size = new TextEncoder().encode(settings).length;
      if (size > LONGEST) throw new Error(`Those are ${size} bytes of settings, and there is room for ${LONGEST}. Leave out macros that no file calls.`);
      const answer = await setUp({ machine: i ?? undefined, name: short(made.name), model: short(made.model), cura: short(made.cura), slicing: made.slicing, settings });
      if (answer.why) throw new Error(wrong(answer));
      // This device's machines are numbered first.
      i ??= answer;
      await look();
    }

    // ---- does it do as it should

    const seen = { off: [], on: [] };
    let turned = null; // How often the wheel had moved when somebody began to look.
    const moved = {}; // Axis -> "asked" | "ok"
    /** Something was tried and is right. The device is told, as it gives the machine nothing to make before. */
    async function sure(what) {
      // Once is enough, and it is asked for at every look.
      if (telling.has(what) || !made.unsure.has(what)) return;
      telling.add(what);
      try { await change(() => { made.unsure.delete(what); }); } finally { telling.delete(what); }
    }
    const telling = new Set();
    /** The printer has found out how a heater behaves. */
    async function learn(word, s, found) {
      if (telling.has(word)) return;
      telling.add(word);
      const [pid_kp, pid_ki, pid_kd] = found.split(" ").map(Number);
      try { await change(() => { delete made.config[s].max_delta; Object.assign(made.config[s], { control: "pid", pid_kp, pid_ki, pid_kd }); made.todo.delete(word); }); } finally { telling.delete(word); }
    }
    /** All motors go the right way and as far as they should. */
    const motorsAreRight = () => headIsMeasured() && Array.from({ length: motorCount() }, (_, k) => moved[k] === "ok" || !axes()[k][1] || k === 3 && made.todo.has("turn-e")).every(Boolean);
    const reverse = (s) => { const at = made.config[s]; if (/\w/.test(at.dir_pin ?? "")) { for (const same of Object.keys(made.config).filter((o) => o === s || /\d$/.test(o) && o.slice(0, -1) === s)) made.config[same].dir_pin = turned(made.config[same].dir_pin); } else if (at.dir_pin) delete at.dir_pin; else at.dir_pin = "!"; };
    const partner = () => partnerOf(made.config);
    /** Where the head goes when it was to go to the side, and one of two motors that move it together turns the wrong way round. */
    const across = () => (partner() === "stepper_z" ? "Up or down" : "Forwards or back");
    const motorCount = () => (isMill() && !isTurning(made.config) ? axes().length - 1 : 4);
    let measuring = null;
    /** Its motors: the section, what it is called, and which way it should go. */
    const axes = () => [
      ...(rareOf(made.config) ? rareOf(made.config).motors : isDelta(made.config) ? [["stepper_a", "Left tower", "up"], ["stepper_b", "Right tower", "up"], ["stepper_c", "Back tower", "up"]]
        : isBelt(made.config) ? [["stepper_x", "X", "to the right"], ["stepper_y", "Y", "up the frame"], ["stepper_z", "Belt", "forward, taking away what is on it"]]
          : [["stepper_x", "X", "to the right"], ["stepper_y", "Y", "to the back, or the bed to the front"], ...(made.config.stepper_z ? [["stepper_z", "Z", "up, or the bed down"]] : [])]),
      isTurning(made.config) ? ["needle", "The needle", "against the clock, seen from above"] : ["extruder", "Filament", "in, towards the nozzle"],
    ];
    /** Its switches: the section that says which way round one works, its name, whether it is pressed, and its number. */
    function switches(live) {
      const c = made.config, feels = feeler(c), rare = rareOf(c), out = [];
      if (rare) rare.ends.forEach((s, k) => { if (s && !stallsAt(c, s)) out.push([s, `${(rare.names || rare.motors.map(([, name]) => name))[k]}: switch`, live.pressed[k], k]); });
      else       axes().filter(([section]) => !/^(extruder|needle)$/.test(section)).forEach(([section, name], k) => {
        if (k === 2 && isBelt(c) || isByHand(c, section)) return;
        // There is nothing to press where a motor feels its end, and the nozzle is what feels a belt.
        if (stallsAt(c, section)) return;
        if (k < 2 && /^probe:/.test(c[section].endstop_pin)) return out.push([feels, "Nozzle", live.pressed[k], k]);
        if (String(c[section].endstop_pin).includes("virtual")) return feels === "probe" && out.push(["probe", "Probe", live.pressed[k], k]);
        out.push([section, `${name} switch`, live.pressed[k], k]);
      });
      if (feels === "probe" && !out.some(([s]) => s === feels)) out.push(["probe", "Probe", !!live.felt, 3]);
      if (c.laser?.lid_pin === "^!") out.push(["lid", "Lid", !live.open, 5]);
      if (c.laser?.cooling_pin === "^!") out.push(["cooling", "Cooling", !live.uncooled, 6]);
      if (c[FILAMENT]) out.push([FILAMENT, "Filament switch", !!live.filament, 4]);
      if (c[WHEEL]) { turned ??= live.wheel; out.push([WHEEL, "Filament wheel", live.wheel !== undefined && live.wheel !== turned, 4]); }
      return out;
    }
    // Setting how high the nozzle is: "down" while somebody lowers it onto paper.
    let paper = "";
    const middleOf = (station) => [0, 1].map((k) => station.round ? station.moves === "polar" && k === 0 ? 15 : 0 : station.min[k] + station.size[k] / 2);
    // What is being measured, and how far that has got.
    let gauge = null;
    const TURNS_OF = ["turn-x", "turn-y", "turn-z"], wordOf = (k) => (k === 3 ? "turn-e" : isDelta(made.config) ? "turn-a" : TURNS_OF[k]);
    const headIsMeasured = () => ![...TURNS_OF, "turn-a"].some((word) => made.todo.has(word));
    // The step that somebody opened, instead of the first that is not done; and those done at the last look.
    let opened = null, were = new Set();
    /** All there is to do, in its order: `id`, `title`, whether it is `done`, and what is in it. */
    function steps(station) {
      const { live } = station, c = made.config, open = made.unsure, todo = made.todo, out = [], home = !open.has("motors") && !open.has("switches") && headIsMeasured();
      const add = (id, title, done, inside, can = true) => out.push({ id, title, done, inside, can });
      const lost = placeWords(station);
      if (switches(live).length) add("switches", "Press each switch by hand", !open.has("switches"), () => pressing(live));
      if (!rareOf(c)?.still || c.extruder) add("motors", isMill() || !todo.has("turn-e") ? "Move each motor" : "Move X, Y and Z", !open.has("motors") && headIsMeasured(), () => moving(live), !open.has("switches") || headIsMeasured());
      const goes = `It goes to its switches by itself, slowly. ${home ? "Keep a hand near the switch at the wall." : "It can do so once every motor and every switch is right."}`;
      if (rareOf(c)?.still) { /* There is nothing to find. */ } else if (!lost) add("home", "Let it find its place", !!live.homed, () => `<p class="small muted">${goes}</p>`, home);
      else add("home", "Push it to its place", !!live.homed, () => (live.lost || !live.homed ? `<p>${lost}</p><p class="small muted">Its motors are off until you say that it is there. ${axes().slice(0, 3).some(([s], k) => !/^(extruder|needle)$/.test(s) && hasSwitch(k)) ? `Then it finds the rest. ${goes}` : home ? "" : "It can do so once every motor is right."}</p>` : `<p class="small muted">It knows where it is, and its motors hold it there.</p><div class="actions" style="margin-top:.6rem"><button class="side" data-loose>Let go, to push it again</button></div>`), home);
      if (!isMill() && (!isBelt(c) || feelsBelt(c)) && !rareOf(c)?.free) add("height", "How high the nozzle is", !open.has("height"), () => height(station), home && live.homed);
      if (made.ends) add("ends", "How far it goes past the bed", !["end-x", "end-y"].some((w) => todo.has(w)), () => ends(), home && live.homed && !open.has("height"));
      if (made.tunes) add("heat", "How its heaters behave", !["tune-nozzle", "tune-bed"].some((w) => todo.has(w)), () => heaters(live));
      if (made.feeds) add("filament", "How filament moves", !["turn-e", "path"].some((w) => todo.has(w)), () => filament(live), !todo.has("tune-nozzle"));
      return out;
    }
    function check() {
      const station = shop.stations[i]; if (!station) return "";
      const { live } = station, all = switches(live);
      // They stay on the list when they are done.
      made.ends ||= ["end-x", "end-y"].some((w) => made.todo.has(w)); made.tunes ||= ["tune-nozzle", "tune-bed"].some((w) => made.todo.has(w)); made.feeds ||= ["turn-e", "path"].some((w) => made.todo.has(w));
      for (const [, , on, k] of all) seen[on ? "on" : "off"][k] = true;
      if (made.unsure.has("switches") && (!live.homed || rareOf(made.config)?.still) && live.state === "idle" && all.every(([, , , k]) => seen.on[k] && seen.off[k])) sure("switches").catch((error) => { problem = error.message; });
      const list = steps(station), left = list.filter((s) => !s.done), rests = live.state === "idle" && !live.moving;
      // Finding its place again after every change is not something left to do.
      const real = left.filter((s) => s.id !== "home");
      for (const s of list) if (s.done && !were.has(s.id) && opened === s.id) opened = null;
      were = new Set(list.filter((s) => s.done).map((s) => s.id));
      const homing = real.some((s) => s.id === "height" || s.id === "ends");
      const now = list.find((s) => s.id === opened) || (real.length ? left.find((s) => s.can && (s.id !== "home" || homing)) || left[0] : null);
      for (const [word, k, s] of [["tune-nozzle", 0, "extruder"], ["tune-bed", 1, "heater_bed"]]) if (live.tuned?.[k] && made.todo.has(word)) learn(word, s, live.tuned[k]).catch((error) => { problem = error.message; });
      const room = (t) => t > 3 && t < 45;
      const hot = [["Nozzle", 0, "extruder"], ["Bed", 1, "heater_bed"]].filter(([, , s]) => made.config[s]);
      const warm = !hot.length ? "" : `<p class="small muted figures" id="su-warm">${hot.map(([name, k]) => `${name} ${Math.round(live.heat[k])} °C${room(live.heat[k]) || live.heat[k] > 45 && live.heat[k] < 300 ? "" : ". Check the sensor's wire"}`).join(", ")}</p>`;
      const stopped = live.state === "stopped", homes = rareOf(made.config)?.still ? "" : `<button class="side" data-home ${!list.find((s) => s.id === "home").can || paper === "down" || gauge?.busy || !rests ? "disabled" : ""}>${live.lost ? "It is there" : live.homed ? "Home again" : "Let it find its place"}</button>`;
      return `<div class="top"><h3 class="big">Check ${esc(station.name)}</h3><button class="side" data-go="close">${old ? "Done" : "Later"}</button></div>
        <p class="muted">${real.length ? `${real.length === 1 ? "One thing" : `${real.length} things`} left to do. It gets nothing to make before.` : "All of it has been tried."} Keep a hand near the switch at the wall.</p>${warm}
        ${stopped ? `<div class="needs bad"><h3>${stoppedWords(live, station)[0]}</h3><p class="small">${stoppedWords(live, station)[1]}</p><div class="actions"><button class="side" data-clear>It is safe again</button></div></div>` : ""}
        <p class="danger" style="margin-top:.8rem">${esc(problem)}</p>${wiring(made.config)}
        ${list.map((s, n) => (s === now ? `<div class="group now" id="su-${s.id}"><div><h3>${n + 1}. ${s.title}</h3>${s.inside()}</div></div>`
          : `<div class="stage"><button data-step="${s.id}" ${s.can || s.done ? "" : "disabled"}><span>${n + 1}. ${s.title}</span>${s.done ? `<span class="ok">✓</span>` : ""}</button></div>`)).join("")}
        <div class="foot">${homes}<button class="main" data-go="close" ${real.length ? "disabled" : ""}>It works</button></div>`;
    }
    const stoppedWords = stopped;
    function pressing(live) {
      const feels = feeler(made.config), open = made.unsure, tick = `<span class="ok">✓</span>`;
      const rows = switches(live).map(([section, name, on, k]) => {
        const both = seen.on[k] && seen.off[k] || !open.has("switches"), nozzle = name === "Nozzle", probe = section === "probe" && !nozzle;
        return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">${probe || nozzle ? (on ? "Feels something" : "Feels nothing") : section === FILAMENT ? (on ? "There is filament" : "There is none") : section === WHEEL ? (on ? "It turns" : "It has not turned yet") : section === "lid" ? (on ? "Shut" : "Open") : section === "cooling" ? (on ? "It is cooled" : "It is not cooled") : on ? "Pressed" : "Not pressed"}</p></div>${both ? tick : ""}${[WHEEL, "lid", "cooling"].includes(section) ? "" : `<button class="side" data-flip="${section}">Wrong way round</button>`}</div>`;
      }).join("");
      const { laser } = made.config, guards = laser && [laser.lid_pin === "^!" && "Open the lid, and shut it.", laser.cooling_pin === "^!" && "Switch the cooling off for a moment, and on again."].filter(Boolean).join(" ");
      return `${guards ? `<p class="small muted">${guards} If one of them says the opposite of what is so, wire its switch the other way: it has to be closed while all is well.</p>` : ""}${switches(live).some(([, name]) => name === "Nozzle") ? `<p class="small muted">Push the nozzle with something of wood, away from the belt, while it is cold.</p>` : feels === "probe" ? `<p class="small muted">Hold what the bed is made of under the probe, or push it.</p>` : feels === "bltouch" ? `<p class="small muted">The BLTouch cannot be tried by hand: watch its pin go out when it finds its place.</p>` : ""}${made.config[FILAMENT] ? `<p class="small muted">Push a piece of filament into its switch, and pull it out again.</p>` : made.config[WHEEL] ? `<p class="small muted">Push some filament through its wheel by hand.</p>` : ""}<div class="rows">${rows}</div>`;
    }
    const button = (what, text, more = "", kind = "side") => `<button class="${kind}" data-gauge="${what}" ${more}>${text}</button>`;
    const typed = (id, label, unit = "mm") => `<label style="display:block;margin-top:.6rem"><span>${label}</span><input type="text" inputmode="decimal" id="${id}" autocomplete="off" placeholder="${unit}"></label>`;
    /** Turning one motor to measure it: first ever so little, then as far as is safe by what was seen. */
    function measuringOf(k, live) {
      const [, name, way] = axes()[k], e = k === 3, z = k === 2 && !isBelt(made.config), delta = isDelta(made.config), together = !!partner();
      const g = gauge, turns = live.moving || Date.now() < (g?.until || 0), still = live.state === "idle" && !turns, off = still ? "" : "disabled", acts = (html) => `<div class="actions" style="margin-top:.6rem">${html}</div>`;
      const halt = turns ? acts(button("halt", "Stop", "", "main")) : "";
      if (g?.at === "start") return `<p>${e ? "Put filament in until the wheels hold it." : delta ? "Push all three carriages up by hand, to about 5 cm under their switches." : !hasSwitch(k) && z ? "Turn the screw by hand until the nozzle is at least 5 cm above the bed, and at least 5 cm from the top." : z ? "Turn the screw by hand until the nozzle is a few centimetres above the bed. It moves a little first, to see which way." : hasSwitch(k) ? "It moves a little first, to see which way. Push it 2 cm away if it stands right at one of its ends." : "Push it to its middle by hand. It moves a little first, to see which way."}</p>${acts(button("little", e ? "It holds it. Turn a little" : hasSwitch(k) ? "Turn a little" : "It is there. Turn a little", off, "main"))}`;
      if (g?.at === "little") return `<p>${turns ? "It turns…" : e ? "Did the filament move, by about 5 mm or more?" : `Did ${delta ? "the left carriage" : name} move, by about 5 mm or more?`}</p>${halt || acts(`${button("seen", "Yes")}${Math.abs(g.turns) < (z || e ? 8 : 1) ? button("more", "Less, or not at all") : button("seen", "Only a little") + button("none", "It does not move")}`)}`;
      if (g?.at === "way") {
        const ways = hasSwitch(k) ? [["right", "Towards its switch"], ["wrong", "Away from it"], ...(together && k === 0 ? [["askew", across()]] : [])] : e ? [["right", "In, towards the nozzle"], ["wrong", "Out"]] : k < 2 ? [["right", k ? "To the back, or the bed to the front" : "To the right"], ["wrong", k ? "To the front, or the bed to the back" : "To the left"], ...(together && k === 0 ? [["askew", across()]] : [])] : isBelt(made.config) ? [["right", "Forward"], ["wrong", "Backward"]] : [["right", "Up, or the bed down"], ["wrong", "Down, or the bed up"]];
        return `<p>Which way did it go, the last time?${hasSwitch(k) ? " Look where the switch is: it is about to go there." : ""}</p>${acts(ways.map(([id, text]) => button(id, text)).join(""))}`;
      }
      if (g?.at === "rough") return `<p>About how far did it go, the last time?</p>${typed("su-rough", "Roughly, in mm")}${acts(button("rough", "Go on", "", "main"))}`;
      if (g?.at === "find") return `<p>${live.moving || g.looks ? `It goes to its switch, slowly. ${z && !isHigh(k) ? "Tap Stop if the nozzle touches the bed before that." : "Tap Stop if it goes the wrong way."}` : "Now it goes to its switch, slowly, and stops there. From there the whole way back is free."}</p>${g.looks ? acts(button("halt", "Stop", "", "main")) : acts(button("find", "Go to its switch", off, "main") + button("other", "It goes the other way"))}`;
      if (g?.at === "from") return `<p>${e ? `Mark the filament about 12 cm above where it goes in, and measure how far that is. It goes in by about ${g.go} mm.` : `Measure from something that stays where it is to ${delta ? "the left carriage" : z ? "the head, or the bed if that moves" : "what moves"}, as exactly as you can. It goes about ${g.go} mm ${hasSwitch(k) ? "away from its switch" : z ? "up, or the bed down" : k < 2 ? way : "back"}.`}</p>${typed("su-from", "How far it is now, in mm")}${acts(button("long", "Move it", off, "main"))}`;
      if (g?.at === "to") return `<p>${turns ? "It moves…" : `Measure ${e ? "to the mark" : "from the same place"} again.`}</p>${halt || `${typed("su-to", "How far it is now, in mm")}${acts(button("done", "That is it", "", "main"))}`}`;
      if (g?.at === "result") return `<p>It goes ${g.far} mm in one turn${g.just ? `, which is what ${g.just} makes` : ""}.${g.like ? ` That is close to ${g.like[0]} mm, which is what ${g.like[1]} makes. Is that what it has?` : ""}</p>${acts(`${g.like ? button("like", `Yes, ${g.like[0]} mm`, "", "main") + button("keep", `No, ${g.far} mm`) : button("keep", "Use it", "", "main")}${button("start", "Measure again")}`)}`;
      return "";
    }
    function moving(live) {
      const AXES = axes(), tick = `<span class="ok">✓</span>`, c = made.config, open = made.unsure, measured = headIsMeasured(), off = live.moving || live.state !== "idle" ? "disabled" : "";
      const rows = AXES.slice(0, motorCount()).map(([section, name, way], k) => {
        // Filament is measured warm, further down.
        if (!name || k === 3 && made.todo.has("turn-e")) return "";
        if (made.todo.has(wordOf(k))) {
          // One of a delta's stands for all, and one of a CoreXY for both.
          if (isDelta(c) && k > 0) return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">Once the left one is measured</p></div></div>`;
          if (partner() && axes()[k][0] === partner()) return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">Once X is measured</p></div></div>`;
          if (gauge?.k === k) return `<div><p class="small muted">${name}</p>${measuringOf(k, live)}</div>`;
          return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">Nobody knows how far it goes</p></div><button class="side" data-measured="${k}" ${off}>Measure</button></div>`;
        }
        const how = moved[k] || (open.has("motors") ? "" : "ok"), far = section === "needle" ? "20°" : section === "stepper_bed" ? "6°" : "10 mm";
        if (measuring === k) return `<div><p>How far did it move?</p><div class="row" style="margin-top:.4rem"><input type="text" inputmode="decimal" id="su-far" aria-label="How far it moved, mm" placeholder="mm"><button class="side" data-far="${k}">Use it</button></div></div>`;
        return `<div><div class="row"><div class="grow"><p>${name}</p><p class="small muted">${how === "asked" ? `Did it go ${far} ${way}?` : how === "ok" && !measured ? "Measured" : `Should go ${far} ${way}`}</p></div>${how === "ok" ? tick : ""}${measured || k === 3 ? `<button class="side" data-nudge="${k}" ${off}>Move</button>` : ""}</div>
          ${how === "asked" ? `<div class="actions" style="margin-top:.5rem"><button class="side" data-right="${k}">Yes</button>${section ? `<button class="side" data-turn="${section}">The other way</button>` : ""}${partner() && k === 0 ? `<button class="side" data-askew>${across()}</button>` : ""}${section === "needle" || rareOf(c) && k < 3 ? "" : `<button class="side" data-measure="${k}">Another distance</button>`}</div>${rareOf(c) && k < 3 ? `<p class="small muted">${section ? "If it goes another distance, its settings say something else than what is there." : "If not, one of the motors that it goes by turns the wrong way round, or goes another distance. Change that motor's dir_pin or rotation_distance in its settings."}</p>` : ""}` : ""}</div>`;
      }).join("");
      if (!measured && !isBelt(c)) return `<p class="small muted">${made.todo.has("turn-e") ? "" : "Take the filament out. "}Have a ruler at hand. ${[0, 1, 2].some(hasSwitch) ? "Each that has a switch goes there first, slowly, and is measured on its way back: the whole axis is free then." : ""}</p><div class="rows">${rows}</div>`;
      if (rareOf(c)?.still) return `<div class="rows">${rows}</div>`;
      return `<p class="small muted">${isDelta(c) || rareOf(c)?.hangs ? "Push the head to about half way up" : isBelt(c) ? "Push the head to the middle of the frame" : "Push the head to the middle"} by hand first${isMill() || made.todo.has("turn-e") ? "" : ", and take the filament out"}. ${measured ? "" : ""}</p><div class="rows">${rows}</div>`;
    }
    /** How high the nozzle is: a switch or a probe never says it well enough for a first layer. */
    function height(station) {
      const { live } = station, rests = live.state === "idle" && !live.moving, off = rests ? "" : "disabled";
      const by = (v) => `<button class="side" data-lower="${v}" ${off}>${v < 0 ? "−" : "+"}${Math.abs(v)}</button>`;
      const belt = isBelt(made.config), up = live.pos[belt ? 1 : 2];
      return paper === "down" ? `<p>Lay a sheet of paper on the ${belt ? "belt" : "bed"}, and bring the nozzle down until the paper just drags.</p>
          <div class="actions" style="margin-top:.6rem">${(up > 60 ? [-50, -10, -1] : up > 12 ? [-10, -1, 10] : [-1, -0.1, -0.02, 0.1]).map(by).join("")}</div><p class="small muted figures" style="margin-top:.4rem">It thinks that it is ${up.toFixed(2)} mm ${belt ? "away" : "up"}${isDelta(made.config) || rareOf(made.config)?.tops.length ? ". It may be wrong by a lot: look, and go down in small steps" : ""}</p>
          <div class="actions" style="margin-top:.6rem"><button class="main" data-paper="set" ${off}>It drags</button><button class="side" data-paper="stop">Leave it</button></div>`
        : `<div class="row"><div class="grow"><p>Nozzle over the ${belt ? "belt" : "bed"}</p><p class="small muted">${live.homed ? "Set it with a sheet of paper, with the nozzle clean" : paper === "done" || !made.unsure.has("height") ? "It is set" : "First let it find its place"}</p></div>${!made.unsure.has("height") ? `<span class="ok">✓</span>` : ""}<button class="side" data-paper="start" ${live.homed ? off : "disabled"}>Set</button></div>`;
    }
    /** With X and Y at their switches, a ruler says how far those are from the edges of the bed. The head goes nowhere for it. */
    function ends() {
      const at = [["end-x", "stepper_x", "left", "right"], ["end-y", "stepper_y", "front", "back"]].find(([word]) => made.todo.has(word));
      if (!at) return `<p class="small muted">Measured.</p>`;
      const [word, s, low, high] = at, edge = made.config[s].homing_positive_dir === "true" ? high : low;
      return `<p>${isByHand(made.config, s) ? "It rests where you pushed it." : "It rests next to its switches."} Measure from the tip of the nozzle to the <strong>${edge}</strong> edge of the bed${word === "end-x" ? ", left to right" : ", front to back"}.</p>${typed(`su-past-${word}`, "How far apart they are, in mm")}
        <div class="actions" style="margin-top:.6rem"><button class="side" data-past="${word}" data-side="beside">The nozzle is beside the bed</button><button class="side" data-past="${word}" data-side="over">It is over the bed</button></div>`;
    }
    /** The printer finds out by itself how its heaters behave, as Klipper does. */
    function heaters(live) {
      const at = [["tune-nozzle", 0, "nozzle", "print"], ["tune-bed", 1, "bed", "keep it"]].filter(([word]) => made.todo.has(word));
      if (!at.length) return `<p class="small muted">Found out.</p>`;
      const [word, k, name, verb] = at[0];
      if (live.tuning === k) return `<p>The ${name} is at <span class="figures">${Math.round(live.heat[k])} °C</span>. It is heated and left to cool a few times.</p><p class="small muted">That takes ${k ? "ten minutes or more" : "about five minutes"}. Stay near it.</p><div class="actions" style="margin-top:.6rem"><button class="side" data-tune="stop">Stop</button></div>`;
      return `<p>The printer heats the ${name} a few times and finds out how to keep it at a temperature. Nothing may touch it. ${k ? "" : "Take the filament out."}</p>${typed(`su-${word}`, `At how many °C do you mostly ${verb}?`, "°C")}
        <div class="actions" style="margin-top:.6rem"><button class="main" data-tune="${k}" ${live.state === "idle" && !live.moving ? "" : "disabled"}>Find out</button><button class="side" data-tune="skip">Leave it: only on and off</button></div><p class="small muted" style="margin-top:.4rem">Only switched on and off, it goes up and down by a few degrees.</p>`;
    }
    /** How far filament goes, with the nozzle hot, and how far it is to the nozzle. */
    // `cold`: it is, whatever was heard of it last.
    let hot = 0, hotAt = 0, feeding = null, cold = 0;
    function filament(live) {
      // It turns itself off when nobody does anything for a while.
      if (hot && !live.want[0] && Date.now() - hotAt > 4000) { hot = 0; gauge = null; feeding = null; }
      const wants = made.todo.has("turn-e") || made.todo.has("path"); if (!wants) return `<p class="small muted">Measured.</p>`;
      if (!hot) return `<p>The nozzle has to be hot for this. Have filament at hand.</p>${typed("su-hot", "At how many °C is it printed? The spool says so", "°C")}<div class="actions" style="margin-top:.6rem"><button class="main" data-hot ${live.state === "idle" ? "" : "disabled"}>Heat the nozzle</button></div>`;
      if (cold) return `<p>The nozzle warms up again, as the printer was changed. Do not touch it.</p>`;
      if (live.heat[0] < hot - 5) return `<p>The nozzle is at <span class="figures">${Math.round(live.heat[0])} °C</span> and goes to ${hot} °C. Do not touch it.</p><div class="actions" style="margin-top:.6rem"><button class="side" data-hot="off">Stop</button></div>`;
      const cool = `<div class="actions" style="margin-top:.6rem"><button class="side" data-hot="off">Stop, and let it cool</button></div>`;
      if (made.todo.has("turn-e")) return `<p class="small muted">The nozzle is hot.</p>${gauge?.k === 3 ? measuringOf(3, live) : `<div class="row"><div class="grow"><p>Filament</p><p class="small muted">Nobody knows how far it goes</p></div><button class="side" data-measured="3">Measure</button></div>`}${cool}`;
      return feeding === null ? `<p>Pull the filament back until the wheels only just hold its end. Then it goes in slowly, until you see it come out of the nozzle.</p><div class="actions" style="margin-top:.6rem"><button class="main" data-feed="go">It holds it. Push it in</button></div>${cool}`
        : `<p>It has gone in <span class="figures">${Math.round(feeding)} mm</span>. Tap as soon as it comes out of the nozzle.</p><div class="actions" style="margin-top:.6rem"><button class="main" data-feed="out">It comes out</button><button class="side" data-feed="stop">Stop</button></div>`;
    }
    async function heat(to) { hot = to; hotAt = Date.now(); await atRest(() => command(i, { heat: { which: 0, to } })); }
    /** Pushes filament in, a little at a time, until somebody says that it comes out. */
    async function feed() {
      feeding = 0;
      while (feeding !== null && !over) {
        if (feeding >= 2500) throw new Error("It should have come out long ago. Is the wheel turning, and is the way free?");
        await command(i, { extrude: { by: 5, speed: 5 } });
        if (feeding === null) return;
        feeding += 5; draw();
        await new Promise((r) => setTimeout(r, 980));
      }
    }
    /** Whether a switch stops an axis at one end. A belt has none, and a probe finds only the bed. */
    const hasSwitch = (k) => rareOf(made.config) ? !!rareOf(made.config).ends[k] : k < 3 && !isByHand(made.config, ["stepper_x", "stepper_y", "stepper_z"][k]) && !stallsAt(made.config, ["stepper_x", "stepper_y", "stepper_z"][k]) && !(k === 2 && !isDelta(made.config) && (isBelt(made.config) || String(made.config.stepper_z.endstop_pin).includes("virtual")));
    /** Whether that is at the right, at the back or at the top. */
    function isHigh(k) {
      if (rareOf(made.config)) return rareOf(made.config).high[k];
      if (isDelta(made.config)) return true;
      const at = made.config[["stepper_x", "stepper_y", "stepper_z"][k]], min = Number(at.position_min) || 0;
      return known(at.homing_positive_dir) ? String(at.homing_positive_dir) === "true" : Number(at.position_endstop) > (min + Number(at.position_max)) / 2;
    }
    /** Whoever does something else does not leave a motor turning, and can push the one that held. */
    async function letGo() {
      const { live } = shop.stations[i] || {}, was = gauge;
      gauge = null;
      if (live && (live.found !== undefined || was && live.moving || was?.looks)) await command(i, { turn: { motor: live.found ?? was.k } }).catch(() => {});
    }
    /** Waits until an axis has found its switch, and backs off so that what is loose in its belt or screw does not count. */
    async function looking(g) {
      // Somebody may stop it and send it off again before this has noticed.
      const run = g.run = (g.run || 0) + 1, mine = () => !over && gauge === g && g.looks && g.run === run;
      const live = () => shop.stations[i].live, wait = (ms) => new Promise((r) => setTimeout(r, ms));
      // What the device says next is about this.
      await wait(700);
      while (live().moving && mine()) await wait(100);
      if (!mine()) return;
      if (live().state !== "idle") { g.looks = false; return; }
      if (live().found !== g.k) throw new Error("It stopped before it found its switch. Did it go the right way, and is the switch's plug where it belongs?");
      await atRest(() => command(i, { turn: { motor: g.k, by: -g.toward * Math.min(1, Math.max(0.05, 5 / g.rough)), speed: Math.min(0.25, 4 / g.rough) } }));
      await wait(700);
      while (live().moving && mine()) await wait(100);
      if (mine()) { Object.assign(g, { looks: false, at: "from" }); shown = ""; draw(); }
    }
    /** One step on in measuring a motor. */
    async function gaugeOn(what) {
      const g = gauge, { k } = g, e = k === 3, z = k === 2 && !isBelt(made.config), delta = isDelta(made.config), live = () => shop.stations[i].live;
      // It takes a moment until the device says that it moves.
      const turn = async (turns, speed) => { await atRest(() => command(i, { turn: { motor: k, by: turns, speed } })); g.until = Date.now() + 600; setTimeout(draw, 650); };
      const num = (id, low, high, says) => { const v = number(id); if (!(v >= low && v <= high)) throw new Error(says); return v; };
      problem = "";
      if (what === "halt") { g.looks = false; await command(i, { turn: { motor: k } }); return; }
      if (what === "start") { gauge = g.toward ? { ...g, at: "find" } : { k, at: "start" }; return; }
      // Never more than twice as far as what was hardly seen, and to and fro, so that it
      // stays near where it is whatever somebody taps.
      if (what === "little" || what === "more") { const turns = what === "more" ? g.turns * (e ? 2 : -2) : 1 / 8; await turn(turns, Math.min(0.25, Math.abs(turns))); Object.assign(g, { turns, at: "little" }); return; }
      if (what === "none") { gauge = null; throw new Error("Switch it off, and check that motor's wire and its driver"); }
      if (what === "seen") { g.at = "way"; return; }
      if (what === "askew") { gauge = { k, at: "start" }; await change(() => reverse(partner())); return; }
      if (what === "other") { Object.assign(g, { toward: -g.toward, wrong: !g.wrong }); return; }
      if (what === "right" || what === "wrong") {
        const forward = (what === "right") !== (g.turns < 0);
        // Towards its switch is up from zero or down to it, by where that is.
        if (hasSwitch(k)) Object.assign(g, { toward: forward ? 1 : -1, wrong: forward !== isHigh(k) }); else g.wrong = !forward;
        g.at = "rough"; return;
      }
      if (what === "rough") {
        g.rough = num("su-rough", 1, 60, "Say about how many millimetres it went") / Math.abs(g.turns);
        // Next to its switch all of the axis is free, and somebody may have seen it go half as far as it did.
        const size = sizeOf(made.config)[k], found = hasSwitch(k), most = e || delta || isBelt(made.config) && k === 2 ? 50 : found ? Math.min(z ? 60 : 100, size / 3) : k < 2 ? Math.min(30, size * 0.15, g.rough) : Math.min(30, size * 0.15);
        g.go = Math.round(Math.min(most, g.rough * 20)); g.at = found ? "find" : "from"; return;
      }
      if (what === "find") {
        const far = (delta ? 100 : sizeOf(made.config)[k] * 1.2 + 30) / g.rough * 1.5, most = k === 2 ? 400 : 40;
        g.looks = true;
        await atRest(() => command(i, { find: { motor: k, by: g.toward * Math.min(most, far), speed: Math.min(1, (z ? 4 : 10) / g.rough) } }));
        looking(g).catch((error) => { if (gauge !== g) return; problem = error.message; g.looks = false; shown = ""; draw(); });
        return;
      }
      if (what === "long") {
        g.from = num("su-from", 0, 3000, "Say how many millimetres it is now");
        // Away from the switch; without one Z goes up, away from the bed, and filament in.
        const sign = hasSwitch(k) ? -g.toward : g.wrong ? -1 : 1;
        await turn(sign * Math.min(20, g.go / g.rough), Math.min(1, (e ? 2.5 : z ? 4 : 10) / g.rough)); g.at = "to"; return;
      }
      if (what === "done") {
        const far = Math.abs(num("su-to", 0, 3000, "Say how many millimetres it is now") - g.from), turned = Math.abs(live().turned || 0) / 1000, one = far / turned;
        if (!(turned > 0) || !(far >= 3)) { gauge = g.toward ? { ...g, at: "find" } : { k, at: "start" }; throw new Error("It hardly moved. Try it again"); }
        if (one > g.rough * 1.8 || one < g.rough / 1.8) throw new Error(`That does not go with what you saw before, about ${Math.round(turned * g.rough)} mm. Measure again, from the same place`);
        g.far = +one.toFixed(2); g.like = e ? null : likely(k, one); g.just = "";
        if (g.like?.[0] === g.far) { g.just = g.like[1]; g.like = null; }
        g.at = "result"; return;
      }
      if (what === "keep" || what === "like") {
        const far = what === "like" ? g.like[0] : g.far, c = made.config, both = partner() && k === 0, warm = e ? hot : 0, sections = delta && k < 3 ? ["stepper_a", "stepper_b", "stepper_c"] : both ? ["stepper_x", partner()] : [axes()[k][0]];
        gauge = null; hotAt = Date.now();
        cold = warm;
        try {
          await change(() => { for (const s of sections) c[s].rotation_distance = far; if (g.wrong) for (const s of both ? sections : [axes()[k][0]]) reverse(s); made.todo.delete(wordOf(k)); if (both) made.todo.delete("turn-y"); moved[k] = "ok"; });
          // A changed printer is cold. What it says next is how hot it is.
          if (warm) { await heat(warm); await new Promise((r) => setTimeout(r, 1200)); }
        } finally { cold = 0; }
        if (motorsAreRight()) await sure("motors");
      }
    }
    /** What a belt or a screw is made like, if that is close to what was measured. */
    function likely(k, far) {
      const near = (v) => Math.abs(far - v) <= 0.03 * v, screws = [[8, "a screw with 8 mm a turn"], [4, "a screw with 4 mm a turn"], [2, "a screw with 2 mm a turn"], [1.25, "an M8 rod"], [0.8, "an M5 rod"]];
      const screw = k === 2 && !isDelta(made.config) && !isBelt(made.config) && screws.find(([v]) => near(v)); if (screw) return screw;
      const teeth = Math.round(far / 2); return teeth >= 12 && teeth <= 60 && near(teeth * 2) ? [teeth * 2, `a belt with 2 mm between its teeth and a wheel with ${teeth}`] : null;
    }
    /** Above the middle of the bed, near enough to go on by hand. */
    async function overBed(station) {
      const [x, y] = middleOf(station), { pos } = station.live;
      if (isBelt(made.config)) return atRest(() => command(i, { jog: { x: x - pos[0], y: 5 - pos[1], speed: 60 } }));
      // How high a delta is nobody knows yet: a person brings it down.
      if (isDelta(made.config) || rareOf(made.config)?.hangs) return atRest(() => command(i, { jog: { x: x - pos[0], y: y - pos[1], speed: 60 } }));
      if (pos[2] < 5) await atRest(() => command(i, { jog: { z: 5 - pos[2], speed: 20 } }));
      await atRest(() => command(i, { jog: { x: x - pos[0], y: y - pos[1], z: pos[2] < 5 ? 0 : 5 - pos[2], speed: 60 } }));
    }
    /** The nozzle touches where the machine thinks that it is `up`: that is zero from now on. */
    function touches(up) {
      const c = made.config, lower = (coil) => { coil.calibrate = String(coil.calibrate ?? "").split(",").filter((pair) => pair.includes(":")).map((pair) => { const [z, hertz] = pair.split(":"); return `${(Number(z) - up).toFixed(6)}:${hertz.trim()}`; }).join(", "); }, less = (s, key) => { c[s][key] = +(Number(c[s][key]) - up).toFixed(3); };
      const rare = rareOf(c);
      if (rare?.tops.length) { for (const s of rare.tops) if (c[s].position_endstop !== undefined) less(s, "position_endstop"); return; }
      if (isDelta(c)) { for (const s of ["stepper_a", "stepper_b", "stepper_c"]) if (c[s].position_endstop !== undefined) less(s, "position_endstop"); return; }
      if (feelsBelt(c) || String(c[rare?.z || "stepper_z"].endstop_pin).includes("virtual")) return isCoil(feeler(c)) ? lower(c[feeler(c)]) : less(feeler(c), "z_offset");
      const z = c[rare?.z || "stepper_z"], top = Number(z.position_endstop) >= Number(z.position_max) - 1;
      less(rare?.z || "stepper_z", "position_endstop");
      if (top) z.position_max = z.position_endstop; else z.position_min = Math.min(Number(z.position_min) || 0, z.position_endstop);
    }

    // ---- putting it on the screen

    function draw() {
      if (over) return;
      if (screen === "which") {
        if (!$("su-find")) {
          body.innerHTML = `<div class="top"><h3 class="big">Which one do you have?</h3><button class="side" data-go="close">Cancel</button></div>
            <input type="text" id="su-find" ${missing ? "hidden" : ""} placeholder="Search ${book.list.length - 1} printers" autocomplete="off" autocapitalize="none" spellcheck="false" aria-label="Search printers"><p class="danger" id="su-problem" style="margin-top:.6rem"></p><div class="models"></div>`;
          $("su-find").value = find;
          $("su-find").oninput = () => { find = $("su-find").value; problem = ""; draw(); };
        }
        $("su-problem").textContent = problem;
        const html = which();
        if (shown !== html) { shown = html; body.querySelector(".models").innerHTML = html; }
        return;
      }
      const html = screen === "details" ? details() : screen === "exactly" ? exactly() : check();
      if (html === shown) return;
      const opened = body.querySelector("details")?.open;
      // While it is being checked only what differs changes, under a finger too, and what
      // somebody types stays. The other screen starts anew, with that taken in.
      if (screen === "check" && body.querySelector("[data-home]")) refit(body, html);
      else body.innerHTML = html;
      shown = html;
      if (opened && screen === "details") body.querySelector("details").open = true;
    }
    /** Says what is wrong with what was typed, and leaves it there. */
    function amiss() {
      shown = ""; draw();
      const at = made.missed && $(`su-${made.missed}`) || $("su-problem");
      at.scrollIntoView({ block: "center" });
      if (at.matches("input, select")) at.focus({ preventScroll: true });
    }
    function close() {
      over = true; root.remove(); setup.redraw = null; look();
    }
    /** Does something as soon as the motors rest: people see which way it goes before it is there. */
    async function atRest(f, now = false) {
      // Nor before it knows what was changed.
      if (!now) await changing;
      for (let n = 0; ; n += 1) {
        try { return await f(); } catch (error) {
          if (!(error instanceof Refused && error.message === "busy" && n < 40)) throw error;
          await new Promise((r) => setTimeout(r, 250));
        }
      }
    }
    /** Something was changed on the last screen: the device has to know, or else it was not. */
    let changing = Promise.resolve();
    function change(f) {
      const done = changing.then(() => changeNow(f));
      changing = done.catch(() => {});
      return done;
    }
    async function changeNow(f) {
      const before = structuredClone(made.config), was = { ...moved }, unsure = new Set(made.unsure), todo = new Set(made.todo);
      problem = ""; f();
      try { await atRest(save, true); } catch (error) { made.config = before; made.unsure = unsure; made.todo = todo; Object.assign(moved, was); throw error; }
    }
    root.addEventListener("click", async (e) => {
      const b = e.target.closest("button"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      try {
        if (d.model?.startsWith("=")) { close(); return (await script("prusa.js", "hsPrusa")).open(d.model.slice(1)); }
        if (d.model) { made.which = null; return choose(d.model); }
        if (d.which) { const k = d.which === "none" ? null : +d.which; made.which.chosen = k === null ? "" : made.which.files[k].name; return choose(made.which.id, k); }
        if ("mill" in d) return chooseMill();
        if ("laser" in d) return chooseLaser();
        if ("needle" in d) return chooseNeedle();
        if ("book" in d) { await getBook(); return root.isConnected && go("which"); }
        if (d.go) { problem = ""; if (screen === "check") await letGo(); return d.go === "close" ? close() : go(d.go); }
        if (d.set) {
          problem = "";
          // What is typed already stays, also if it is not all there yet.
          if (!gather()) return amiss();
          questions().find((q) => q.id === d.set)?.set(d.v);
          shown = ""; return draw();
        }
        if (d.tool) { problem = ""; if (!gather()) return amiss(); withTool(d.tool); shown = ""; return draw(); }
        if ("typing" in d) { if (!gather()) return amiss(); made.typing = true; shown = ""; return draw(); }
        if ("save" in d) {
          problem = "";
          if (!take()) return amiss();
          shown = "";
          b.disabled = true;
          const before = old && JSON.stringify(parse(await ask("settings", { machine: i })));
          await save();
          if (old && !made.unsure.size) { toast(before === JSON.stringify(made.config) ? "Saved" : "Saved. Check its motors and switches if you changed them"); return close(); }
          return go("check");
        }
        if (d.nudge) { problem = ""; await atRest(() => command(i, { nudge: { motor: d.nudge, by: +d.nudge === 3 && isTurning(made.config) ? 20 : 10 } })); moved[d.nudge] = "asked"; }
        if (d.right) {
          moved[d.right] = "ok"; shown = ""; draw();
          if (motorsAreRight()) await sure("motors");
        }
        if (d.turn) {
          // Both motors of a CoreXY move X, so both turn the other way for it.
          if (partner() && d.turn === partner()) throw new Error(`X is right and ${partner().at(-1).toUpperCase()} is not, so the plugs of those two motors are the wrong way round. Switch it off, swap them, and move both again`);
          await change(() => { reverse(d.turn); if (partner() && d.turn === "stepper_x") reverse(partner()); moved[axes().findIndex(([n]) => n === d.turn)] = ""; });
        }
        if ("askew" in d) await change(() => { reverse(partner()); moved[0] = moved[axes().findIndex(([n]) => n === partner())] = ""; });
        if (d.step) { await letGo(); opened = d.step; problem = ""; }
        if (d.measured) {
          problem = "";
          await letGo();
          gauge = { k: +d.measured, at: "start" };
        }
        if (d.gauge) await gaugeOn(d.gauge);
        if (d.past) {
          const v = number(`su-past-${d.past}`), c = made.config, k = d.past === "end-x" ? 0 : 1, s = ["stepper_x", "stepper_y"][k];
          if (!(v >= 0 && v <= 150)) throw new Error("How many millimetres are they apart?");
          const wide = known(c.home_secure.bed_size) ? Number(String(c.home_secure.bed_size).split(",")[k]) : Number(c[s].position_max), past = d.side === "beside" ? v : -v;
          const { live } = shop.stations[i], high = c[s].homing_positive_dir === "true";
          if (!live.homed || live.moving) throw new Error("Let it find its place first");
          // It has backed off a little, and thinks that the switch is right at the edge.
          const off = (high ? wide + past : -past) - live.pos[k];
          shown = "";
          await change(() => { c[s].position_endstop = +((high ? wide : 0) + off).toFixed(2); delete c[s].homing_positive_dir; reach(c, s); made.todo.delete(d.past); });
        }
        if (d.tune) {
          const at = made.todo.has("tune-nozzle") ? ["tune-nozzle", 0, "extruder"] : ["tune-bed", 1, "heater_bed"];
          problem = "";
          if (d.tune === "stop") await command(i, { heat: { which: at[1], to: 0 } });
          else if (d.tune === "skip") await change(() => { made.todo.delete(at[0]); });
          else {
            const v = number(`su-${at[0]}`), most = made.config[at[2]].max_temp - 10;
            if (!(v >= 40 && v <= most)) throw new Error(`That has to be from 40 to ${most} °C: it goes a little past it, and may get to ${made.config[at[2]].max_temp}`);
            shown = ""; await atRest(() => command(i, { tune: { which: at[1], to: v } }));
          }
        }
        if ("hot" in d) {
          problem = ""; feeding = null; gauge = null;
          if (d.hot === "off") { hot = 0; await command(i, { heat: { which: 0, to: 0 } }); } else {
            const v = number("su-hot"), most = Number(made.config.extruder.max_temp);
            if (!(v >= 170 && v <= most)) throw new Error(`That has to be from 170 to ${most} °C`);
            shown = ""; await heat(v);
          }
        }
        if (d.feed) {
          problem = "";
          if (d.feed === "go") feed().catch((error) => { feeding = null; problem = error instanceof Refused ? REFUSAL[error.message] || error.message : error.message; shown = ""; draw(); });
          else {
            const far = feeding; feeding = null; shown = "";
            if (d.feed === "out") { if (!(far >= 5)) throw new Error("That was too short. Pull it back and try again"); await change(() => { made.config.home_secure.filament_path = far; made.todo.delete("path"); }); hot = 0; }
          }
        }
        if (d.flip) await change(() => { const s = made.config[d.flip], key = ["probe", "smart_effector"].includes(d.flip) ? "pin" : d.flip === FILAMENT ? "switch_pin" : "endstop_pin"; s[key] = turned(s[key]); seen.on = []; seen.off = []; });
        if (d.lower) await atRest(() => command(i, Math.abs(d.lower) > 1 ? { jog: { [isBelt(made.config) ? "y" : "z"]: +d.lower, speed: 40 } } : { trim: +d.lower }));
        if (d.paper === "start") { problem = ""; await overBed(shop.stations[i]); paper = "down"; }
        if (d.paper === "stop") paper = "";
        if (d.paper === "set") { const up = shop.stations[i].live.pos[isBelt(made.config) ? 1 : 2]; await change(() => { touches(up); made.unsure.delete("height"); }); paper = "done"; }
        if (d.measure) measuring = +d.measure;
        if (d.far) {
          const v = number("su-far"), s = made.config[axes()[d.far][0]];
          if (!(v > 0.1 && v < 200)) throw new Error("How many millimetres did it move?");
          measuring = null; shown = "";
          await change(() => { s.rotation_distance = +(s.rotation_distance * v / 10).toFixed(4); moved[d.far] = ""; });
        }
        if ("home" in d) await atRest(() => command(i, shop.stations[i].live.lost ? { here: {} } : { home: 7 }));
        if ("loose" in d) await atRest(() => command(i, { letGo: {} }));
        if ("clear" in d) await command(i, { clear: {} });
      } catch (error) { problem = error instanceof Refused ? REFUSAL[error.message] || error.message : error.message; }
      shown = ""; draw();
    });
    root.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Escape") close(); });
    setup.redraw = draw;
    draw();
  }

  const setup = { open, parse, write, wire, redraw: null };
  return setup;
})();
