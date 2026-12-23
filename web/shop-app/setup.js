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

  const SECTIONS = ["printer", "stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "extruder", "heater_bed", "input_shaper", "probe", "bltouch", "bed_mesh", "safe_z_home", "spindle", "home_secure"];
  const DROP = /^(step_pin|enable_pin|sensor_pin|heater_pin|uart_pin|filament_diameter|max_extrude_cross_section|max_extrude_only_distance|smooth_time|extruder_type)$/;
  /** The settings that matter here, as sections of names and values. */
  function parse(text) {
    const out = {}; let section = null;
    // What Klipper found out itself it keeps at the end, behind a mark.
    for (const line of text.replace(/^#\*# ?/gm, "").split(/\r?\n/)) {
      const head = /^\[([^\]]+)\]/.exec(line);
      if (head) { section = SECTIONS.includes(head[1].trim()) ? (out[head[1].trim()] ||= {}) : null; continue; }
      const found = section && /^(\w+)\s*[:=]\s*([^#;]*)/.exec(line);
      if (!found) continue;
      const key = found[1].toLowerCase(); let value = found[2].trim();
      if (section === out.probe && key === "pin") { section.pin = value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^"; continue; }
      if (DROP.test(key) || !value) continue;
      // Of a pin only whether it works the other way round: the rest is the board's.
      if (key === "dir_pin") { if (value.replace(/^[\^~]+/, "")[0] !== "!") { delete section[key]; continue; } value = "!"; }
      if (key === "endstop_pin") value = value.includes("z_virtual_endstop") ? "probe:z_virtual_endstop" : value.includes("virtual_endstop") ? "^!" : value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^";
      section[key] = value;
    }
    return out;
  }
  const write = (config) => SECTIONS.filter((s) => config[s]).map((s) => `[${s}]\n${Object.entries(config[s]).map(([k, v]) => `${k}: ${v}\n`).join("")}`).join("");

  /** Usual values, for a printer that nobody has written down. */
  function usual({ size, bed, nozzle }) {
    const motor = (turn, to, speed) => ({ microsteps: 16, rotation_distance: turn, endstop_pin: "^!", position_endstop: 0, position_max: to, homing_speed: speed });
    return {
      printer: { kinematics: "cartesian", max_velocity: 200, max_accel: 2000, max_z_velocity: 8, max_z_accel: 100 },
      stepper_x: motor(40, size[0], 40), stepper_y: motor(40, size[1], 40), stepper_z: motor(8, size[2], 5),
      extruder: { microsteps: 16, rotation_distance: 33.5, nozzle_diameter: nozzle, sensor_type: "EPCOS 100K B57560G104F", control: "pid", pid_kp: 21.5, pid_ki: 1.06, pid_kd: 109, min_temp: 0, max_temp: 250 },
      ...(bed ? { heater_bed: { sensor_type: "EPCOS 100K B57560G104F", control: "pid", pid_kp: 54, pid_ki: 0.77, pid_kd: 948, min_temp: 0, max_temp: 110 } } : {}),
    };
  }
  /** One with three arms: how long they are has to be measured. These are what is usual for a bed that wide. */
  function delta(like) {
    const { extruder, heater_bed } = usual(like), wide = like.size[0], tower = { microsteps: 16, rotation_distance: 40, endstop_pin: "^!" };
    return {
      printer: { kinematics: "delta", max_velocity: 200, max_accel: 2000, max_z_velocity: 100, delta_radius: Math.round(wide * 0.55), print_radius: wide / 2 },
      stepper_a: { ...tower, homing_speed: 40, position_endstop: like.size[2], arm_length: Math.round(wide * 1.15) }, stepper_b: { ...tower }, stepper_c: { ...tower },
      extruder, ...(heater_bed ? { heater_bed } : {}),
    };
  }
  /** One whose bed is a belt, without an end. */
  function belt(like) {
    const config = usual(like);
    Object.assign(config.printer, { kinematics: "corexy" });
    config.stepper_z = { microsteps: 16, rotation_distance: 8, position_endstop: 0, position_max: ENDLESS };
    config.home_secure = { belt_clear: 250 };
    return config;
  }
  const ENDLESS = 20000000;
  const isDelta = (config) => config.printer?.kinematics === "delta";
  const isBelt = (config) => Number(config.stepper_z?.position_max) >= 10000 || Number(config.home_secure?.belt_clear) > 0;
  /** What feels the bed: a section's name, or nothing. */
  const feeler = (config) => ["bltouch", "probe"].find((s) => config[s]);
  /** How wide, deep and high something gets. */
  function sizeOf(c) {
    // What a printer gets to before zero is beside its bed, or below it.
    const to = (s) => +(c[s].position_max - (c.spindle ? Math.min(0, c[s].position_min || 0) : 0)).toFixed(2);
    if (isDelta(c)) { const wide = 2 * (c.printer.print_radius || c.printer.delta_radius); return [wide, wide, Number(c.stepper_a.position_endstop)]; }
    return [to("stepper_x"), to("stepper_y"), isBelt(c) ? 0 : to("stepper_z")];
  }
  /** Where to measure a bed. */
  function meshOf(c) {
    const [w, d] = sizeOf(c), round = Math.round, fade = { fade_start: 1, fade_end: 10 };
    return isDelta(c) ? { mesh_radius: round(w * 0.42), round_probe_count: 5, ...fade }
      : { mesh_min: `${round(w * 0.1)}, ${round(d * 0.1)}`, mesh_max: `${round(w * 0.9)}, ${round(d * 0.9)}`, probe_count: "5, 5", ...fade };
  }
  /** Gives it something else to feel the bed with: `""` for a switch only. */
  function feelWith(c, what) {
    const before = c[feeler(c)] || {}, z = c.stepper_z;
    for (const s of ["probe", "bltouch", "bed_mesh"]) delete c[s];
    if (what) {
      c[what] = { x_offset: before.x_offset ?? 0, y_offset: before.y_offset ?? 0, z_offset: before.z_offset ?? 0, speed: 5, ...(what === "probe" ? { pin: "^!" } : {}) };
      c.bed_mesh = meshOf(c);
    }
    if (isDelta(c)) return;
    if (what) { z.endstop_pin = "probe:z_virtual_endstop"; delete z.position_endstop; z.position_min = Math.min(-2, Number(z.position_min) || 0); }
    else { z.endstop_pin = "^!"; z.position_endstop = 0; delete z.position_min; delete c.safe_z_home; }
  }
  const mill = () => {
    const { stepper_x, stepper_y, stepper_z } = usual({ size: [300, 200, 0], bed: false, nozzle: 0.4 });
    return {
      printer: { kinematics: "cartesian", max_velocity: 50, max_accel: 300, max_z_velocity: 15, max_z_accel: 150 },
      stepper_x: { ...stepper_x, rotation_distance: 8, homing_speed: 20 }, stepper_y: { ...stepper_y, rotation_distance: 8, homing_speed: 20 },
      stepper_z: { ...stepper_z, position_min: -80, position_max: 0, position_endstop: 0, homing_positive_dir: "true", homing_speed: 10 },
      spindle: { max_speed: 10000 },
    };
  };

  // What the device says is wrong, in words.
  const NAMES = { stepper_x: "X", stepper_y: "Y", stepper_z: "Z", stepper_a: "The left tower", stepper_b: "The right tower", stepper_c: "The back tower", probe: "The probe", bltouch: "The BLTouch", bed_mesh: "Measuring the bed", extruder: "The extruder", heater_bed: "The bed", printer: "The machine", input_shaper: "Input shaping", safe_z_home: "Homing Z", spindle: "The spindle", home_secure: "The filament's way" };
  function wrong(text) {
    const [section, key, why] = text.split("|"), who = NAMES[section] || section;
    if (why === "no switch") return `${who} finds its place in a way that is not supported. Fit a switch, and say where it is with position_endstop.`;
    if (key === "kinematics") return "It moves in a way that is not supported yet. Printers with a motor for each axis, CoreXY, deltas and belts are.";
    if (key === "sensor_type") return `${who} has a temperature sensor that is not supported.`;
    return `${who}: ${key} ${{ missing: "is missing", number: "is not a number that makes sense", clash: "does not go with the rest", unsupported: "is not supported" }[why]}.`;
  }

  // ------------------------------------------------------- the screens

  /** Sets up a new machine, or goes back to one (`i`), at `"details"` or `"check"`. */
  async function open(i = null, at = "which") {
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
      #setup .ok { color: var(--spruce); font-weight: 600; } #setup .kinds { margin: .3rem 0 0; }
      #setup .foot { display: flex; gap: .6rem; margin-top: 1.3rem; } #setup .foot .main { flex: 1; }
    </style><div></div>`;
    document.body.append(root);
    const body = root.lastElementChild;
    const book = await printerBook(), klipper = JSON.parse(await slicerText("klipper.json"));

    let over = false, screen = at, find = "", problem = "", busy = false, shown = "";
    // What is being set up.
    const made = { cura: "", model: "", name: "", slicing: "", config: null, source: "", stalls: [], nozzles: [] };
    const old = i === null ? null : shop.stations[i];
    if (old) {
      Object.assign(made, { cura: old.cura, model: old.model, name: old.name, slicing: old.slicing, config: parse(new TextDecoder().decode(await ask(0x0f, i).ask())) });
      made.nozzles = nozzlesOf(book.get(old.cura));
    }
    const isMill = () => !!made.config?.spindle;
    const number = (id) => { const v = Number($(id).value.trim().replace(",", ".")); return Number.isFinite(v) ? v : NaN; };

    function nozzlesOf(printer) {
      const all = (printer?.variants || []).map((v) => Number(v.values?.machine_nozzle_size)).filter((n) => n > 0);
      return [...new Set(all.length ? all : [0.2, 0.4, 0.6, 0.8])].sort((a, b) => a - b);
    }
    function choose(id) {
      const printer = book.get(id), of = (key) => { const v = printer.overrides?.[key]; const n = v?.default_value ?? v?.value; return typeof n === "string" && /^-?[\d.]+$/.test(n) ? Number(n) : n; };
      const size = ["machine_width", "machine_depth", "machine_height"].map((k) => (typeof of(k) === "number" ? of(k) : 200));
      problem = "";
      made.cura = id; made.model = printer.name; made.nozzles = nozzlesOf(printer);
      made.name ||= id === "custom" ? "Printer" : printer.name.split("/")[0].trim();
      const known = klipper.configs[klipper.of[id]];
      const nozzle = Number(of("machine_nozzle_size")) || 0.4;
      const round = of("machine_shape") === "elliptic", like = { size, bed: of("machine_heated_bed") !== false, nozzle };
      made.config = known ? parse(known.settings) : (round ? delta : printer.belt ? belt : usual)(like);
      // A probe that Z is found with can measure the bed as well. Those of deltas are
      // often clipped on for that, and not there otherwise.
      const feels = feeler(made.config);
      if (feels && !made.config.bed_mesh) { if (round) delete made.config[feels]; else made.config.bed_mesh = meshOf(made.config); }
      // Klipper's file may leave out how far from the middle there is still a bed. What
      // Cura starts with has to be within that too.
      if (isDelta(made.config)) {
        const first = String(of("machine_start_gcode") ?? "").matchAll(/^\s*G[0-3]\b[^;\r\n]*/gm);
        const far = [...first].map(([line]) => Math.hypot(...["X", "Y"].map((a) => Number(new RegExp(`${a}(-?[\\d.]+)`).exec(line)?.[1]) || 0)));
        made.config.printer.print_radius ||= Math.max(size[0] / 2, ...far);
      }
      if (!known && made.nozzles.length && !made.nozzles.includes(nozzle)) made.config.extruder.nozzle_diameter = made.nozzles.includes(0.4) ? 0.4 : made.nozzles[0];
      // How far Cura pulls the filament back tells how it gets there: 6.5 mm unless
      // the printer says otherwise, for a long tube, and a millimetre or so without.
      const back = Number(of("retraction_amount") ?? 6.5);
      made.config.home_secure = { ...made.config.home_secure, filament_path: id !== "custom" && back > 3 ? "450" : "100" };
      made.stalls = known?.stalls || [];
      made.source = known ? "They are Klipper's for this printer." : round ? "They are guesses from the size of its bed: measure its arms." : "They are usual ones. Nobody has written down this printer's own, so compare them with what its maker says.";
      go("details");
    }
    function chooseMill() {
      problem = ""; made.cura = ""; made.model = ""; made.name ||= "Router"; made.config = mill(); made.source = "They are usual ones for a small router."; made.stalls = [];
      go("details");
    }
    const go = (to) => { screen = to; shown = ""; draw(); root.scrollTop = 0; };

    // ---- which one

    function which() {
      const words = find.toLowerCase().split(/\s+/).filter(Boolean), groups = new Map();
      let count = 0;
      for (const [id, name, maker] of book.list) {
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
        <h2>Not in the list</h2><button data-model="custom">Another 3D printer</button><button data-mill>A CNC router or mill</button>`;
    }

    // ---- what is different about it

    function details() {
      const c = made.config, size = sizeOf(c), round = isDelta(c), endless = isBelt(c), feels = feeler(c);
      const field = (id, name, value) => `<label><span>${name}</span><input type="text" inputmode="decimal" id="${id}" value="${esc(value ?? 0)}"></label>`;
      const how = round ? "delta" : endless ? "belt" : c.printer.kinematics === "corexy" ? "corexy" : "cartesian";
      const nozzle = Number(c.extruder?.nozzle_diameter), tube = Number(c.home_secure?.filament_path ?? 100) > 200;
      const chips = (name, list, chosen) => `<div class="kinds" role="group">${list.map(([v, text]) => `<button data-set="${name}" data-v="${v}" aria-pressed="${v === chosen}">${text}</button>`).join("")}</div>`;
      const nozzles = [...new Set([...made.nozzles, nozzle])].sort((a, b) => a - b);
      return `<div class="top"><h3 class="big">${old ? esc(old.name) : esc(made.model || "Your machine")}</h3><button class="side" data-go="${old ? "close" : "which"}">${old ? "Cancel" : "Back"}</button></div>
        <div class="group"><label><span>What do you call it?</span><input type="text" id="su-name" maxlength="40" value="${esc(made.name)}"></label>
          ${made.cura === "custom" ? `<div><span class="muted small">How it moves</span>${chips("how", [["cartesian", "A motor for each axis"], ["corexy", "CoreXY"], ["delta", "Three arms (delta)"], ["belt", "A belt for a bed"]], how)}</div>` : ""}
          <div><span class="muted small">How far it gets, in mm</span><div class="three" style="margin-top:.3rem">${round ? field("su-size0", "Bed width", size[0]) + field("su-size2", "Height", size[2])
            : endless ? field("su-size0", "X", size[0]) + field("su-size1", "Up the frame", size[1]) + field("su-clear", "Belt, after a part", c.home_secure?.belt_clear ?? 250) : ["X", "Y", "Z"].map((a, k) => field(`su-size${k}`, a, size[k])).join("")}</div>
            ${endless ? `<p class="small muted" style="margin-top:.4rem">After a part the belt goes on that far, for it to fall off.</p>` : ""}</div>
          ${round ? `<div><span class="muted small">The arms, in mm</span><div class="three" style="margin-top:.3rem">${field("su-arm", "Length", c.stepper_a.arm_length)}${field("su-radius", "Middle to joints", c.printer.delta_radius)}</div><p class="small muted" style="margin-top:.4rem">Length: from joint to joint. Middle to joints: how far out from its lower joint an arm's upper joint is with the head in the middle. A millimetre wrong makes a print hollow or domed.</p></div>` : ""}
          ${isMill() ? `<label><span>Fastest the spindle turns, turns a minute</span><input type="text" inputmode="numeric" id="su-spin" value="${esc(c.spindle.max_speed)}"></label>` : `<div><span class="muted small">Nozzle, in mm</span>${chips("nozzle", nozzles.map((n) => [n, n]), nozzle)}</div>
          <div><span class="muted small">How the filament gets there</span>${chips("tube", [[false, "Pushed in at the head"], [true, "Through a long tube"]], tube)}</div>
          ${endless ? "" : `<div><span class="muted small">What feels the bed</span>${chips("feels", [["", round ? "Nothing" : "A switch"], ["probe", "A probe"], ["bltouch", "A BLTouch"]], feels || "")}
            ${feels ? `<div class="three" style="margin-top:.6rem">${field("su-px", "To the right", c[feels].x_offset)}${field("su-py", "To the back", c[feels].y_offset)}</div><p class="small muted" style="margin-top:.4rem">How far it is from the nozzle, in mm. To the left or the front is less than 0. With it the bed is measured, and the first layers follow it.</p>` : ""}</div>`}`}</div>
        ${made.stalls.length ? `<div class="needs"><h3>${made.stalls.join(" and ")} ${made.stalls.length > 1 ? "have" : "has"} no switch</h3><p class="small">This printer notices when it hits the end. That is not supported yet: fit a switch there.</p></div>` : ""}
        <div class="group"><details><summary>Motors, heaters and switches</summary><p class="small muted">${made.source} If this machine ran Klipper, paste its whole printer.cfg here: what matters is taken out of it.</p>
          <textarea id="su-config" spellcheck="false" autocapitalize="none" autocomplete="off" aria-label="Settings" style="margin:.6rem 0">${esc(write(c))}</textarea></details></div>
        <p class="danger" id="su-problem" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="main" data-save ${busy ? "disabled" : ""}>${old ? "Save" : "Set it up"}</button></div>`;
    }
    /** Takes what is typed on that screen into the settings. False if it makes no sense. */
    function take() {
      const text = $("su-config").value, pastes = text !== write(made.config);
      if (pastes) {
        const pasted = parse(text);
        if (!pasted.printer || !(pasted.stepper_x || pasted.stepper_a)) { problem = "Those are not the settings of a machine: [printer] or [stepper_x] is missing."; return false; }
        // Bed and head are as they were typed there, not as in the fields above.
        made.config = pasted; made.source = "They are your own.";
        made.stalls = [];
      } else if (isDelta(made.config)) {
        const { printer, stepper_a, stepper_b, stepper_c } = made.config, [wide, high, arm, radius] = ["su-size0", "su-size2", "su-arm", "su-radius"].map(number);
        if (!(wide >= 20 && high >= 10)) { problem = "How wide is the bed, and how high does it get?"; return false; }
        if (!(radius >= 10 && arm > radius)) { problem = "The arms have to be longer than it is from the middle to their joints."; return false; }
        const up = high - stepper_a.position_endstop;
        printer.print_radius = wide / 2; printer.delta_radius = radius; stepper_a.position_endstop = high;
        for (const s of [stepper_b, stepper_c]) {
          if (s.position_endstop !== undefined) s.position_endstop = +(Number(s.position_endstop) + up).toFixed(3);
          // Those that differ differ by as much as before.
          if (s.arm_length !== undefined) s.arm_length = +(s.arm_length - stepper_a.arm_length + arm).toFixed(3);
        }
        stepper_a.arm_length = arm;
      } else {
        if (isBelt(made.config)) {
          const v = number("su-clear");
          if (!(v >= 1 && v <= 5000)) { problem = "How far does the belt go on after a part?"; return false; }
          made.config.home_secure = { ...made.config.home_secure, belt_clear: v };
        }
        for (const [k, s] of ["stepper_x", "stepper_y", "stepper_z"].entries()) {
          if (k === 2 && isBelt(made.config)) continue;
          const v = number(`su-size${k}`), section = made.config[s], low = isMill() ? Math.min(0, Number(section.position_min) || 0) : 0, before = +(section.position_max - low).toFixed(2);
          if (!(v >= 10)) { problem = "How far it gets has to be at least 10 mm each way."; return false; }
          if (Math.abs(v - before) < 0.005) continue;
          // A router's Z goes down from zero.
          if (isMill() && k === 2) { section.position_min = -v; section.position_max = 0; } else {
            const top = Number(section.position_endstop) >= section.position_max - 1;
            section.position_max = v + low;
            if (top) section.position_endstop = section.position_max;
          }
        }
        if (isMill()) { const v = number("su-spin"); if (!(v >= 1)) { problem = "How fast does the spindle turn?"; return false; } made.config.spindle.max_speed = v; }
      }
      const feels = feeler(made.config);
      if (!pastes && feels && $("su-px")) {
        const [x, y] = [number("su-px"), number("su-py")];
        if (!(Math.abs(x) <= 200 && Math.abs(y) <= 200)) { problem = "How far is the probe from the nozzle?"; return false; }
        Object.assign(made.config[feels], { x_offset: x, y_offset: y });
      }
      made.name = $("su-name").value.trim();
      if (!made.name) { problem = "It needs a name."; return false; }
      return true;
    }
    /** Gives the settings to the device. */
    async function save() {
      const settings = write(made.config), long = (request, text) => { const b = new TextEncoder().encode(text); request.u16(b.length); request.out.push(...b); return request; };
      if (settings.length > 3000) throw new Error("Those are more settings than there is room for.");
      const request = ask(0x0d, i ?? 255).text(made.name).text(made.model).text(made.cura);
      const answer = await long(long(request, made.slicing), settings).ask();
      if (answer[0]) throw new Error(wrong(new TextDecoder().decode(answer.slice(1))));
      // This device's machines are numbered first.
      i ??= answer[1];
      await look();
    }

    // ---- does it do as it should

    const seen = { off: [], on: [] };
    const moved = {}; // Axis -> "asked" | "ok"
    let measuring = null;
    /** Its motors: the section, what it is called, and which way it should go. */
    const axes = () => [
      ...(isDelta(made.config) ? [["stepper_a", "Left tower", "up"], ["stepper_b", "Right tower", "up"], ["stepper_c", "Back tower", "up"]]
        : isBelt(made.config) ? [["stepper_x", "X", "to the right"], ["stepper_y", "Y", "up the frame"], ["stepper_z", "Belt", "forward, taking away what is on it"]]
          : [["stepper_x", "X", "to the right"], ["stepper_y", "Y", "to the back, or the bed to the front"], ["stepper_z", "Z", "up, or the bed down"]]),
      ["extruder", "Filament", "in, towards the nozzle"],
    ];
    /** Its switches: the section that says which way round one works, its name, whether it is pressed, and its number. */
    function switches(live) {
      const c = made.config, feels = feeler(c), out = [];
      axes().slice(0, 3).forEach(([section, name], k) => {
        if (k === 2 && isBelt(c)) return;
        if (String(c[section].endstop_pin).includes("virtual")) return feels === "probe" && out.push(["probe", "Probe", live.pressed[k], k]);
        out.push([section, `${name} switch`, live.pressed[k], k]);
      });
      if (feels === "probe" && !out.some(([s]) => s === "probe")) out.push(["probe", "Probe", !!live.felt, 3]);
      return out;
    }
    // Setting how high the nozzle is: "down" while somebody lowers it onto paper.
    let paper = "";
    const middleOf = (station) => [0, 1].map((k) => station.round ? 0 : station.min[k] + station.size[k] / 2);
    function check() {
      const station = shop.stations[i]; if (!station) return "";
      const { live } = station;
      const AXES = axes(), all = switches(live), feels = feeler(made.config);
      for (const [, , on, k] of all) seen[on ? "on" : "off"][k] = true;
      const room = (t) => t > 3 && t < 45, tick = `<span class="ok">✓</span>`;
      const warm = isMill() ? "" : `<div class="group">${[["Nozzle", 0], ["Bed", 1]].filter(([, k]) => k === 0 || made.config.heater_bed).map(([name, k]) => `<div class="row"><div class="grow"><p>${name}</p><p class="small muted figures">${Math.round(live.heat[k])} °C${room(live.heat[k]) || live.heat[k] > 45 && live.heat[k] < 300 ? "" : ". Check the sensor's wire"}</p></div>${room(live.heat[k]) ? tick : ""}</div>`).join("")}</div>`;
      const rows = all.map(([section, name, on, k]) => {
        const both = seen.on[k] && seen.off[k], probe = section === "probe";
        return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">${probe ? (on ? "Feels something" : "Feels nothing") : on ? "Pressed" : "Not pressed"}</p></div>${both ? tick : ""}<button class="side" data-flip="${section}">Wrong way round</button></div>`;
      }).join("");
      const motors = AXES.slice(0, isMill() ? 3 : 4).map(([section, name, way], k) => {
        const how = moved[k];
        if (measuring === k) return `<div><p>How far did it move?</p><div class="row" style="margin-top:.4rem"><input type="text" inputmode="decimal" id="su-far" aria-label="How far it moved, mm" placeholder="mm"><button class="side" data-far="${k}">Use it</button></div></div>`;
        return `<div><div class="row"><div class="grow"><p>${name}</p><p class="small muted">${how === "asked" ? `Did it go 10 mm ${way}?` : `Should go 10 mm ${way}`}</p></div>${how === "ok" ? tick : ""}<button class="side" data-nudge="${k}" ${live.moving || live.state !== "idle" ? "disabled" : ""}>Move</button></div>
          ${how === "asked" ? `<div class="actions" style="margin-top:.5rem"><button class="side" data-right="${k}">Yes</button><button class="side" data-turn="${section}">The other way</button><button class="side" data-measure="${k}">Another distance</button></div>` : ""}</div>`;
      }).join("");
      const stopped = live.state === "stopped";
      return `<div class="top"><h3 class="big">Check ${esc(station.name)}</h3><button class="side" data-go="close">${old ? "Done" : "Later"}</button></div>
        <p class="muted">Do this once, before anything is heated or made. Keep a hand near the switch at the wall.</p>
        ${stopped ? `<div class="needs bad"><h3>${stoppedWords(live, station)[0]}</h3><p class="small">${stoppedWords(live, station)[1]}</p><div class="actions"><button class="side" data-clear>It is safe again</button></div></div>` : ""}
        ${warm}<h2>Press each switch by hand</h2>${feels === "probe" ? `<p class="small muted">Hold what the bed is made of under the probe, or push it.</p>` : feels ? `<p class="small muted">The BLTouch cannot be tried by hand: watch its pin go out when it finds its place.</p>` : ""}<div class="group">${rows}</div>
        <h2>Move each motor</h2><p class="small muted">${isDelta(made.config) ? "Push the head to about half way up" : isBelt(made.config) ? "Push the head to the middle of the frame" : "Push the head to the middle"} by hand first${isMill() ? "" : ", and take the filament out"}.</p><div class="group">${motors}</div>
        ${isMill() || isBelt(made.config) ? "" : height(station)}
        <p class="danger" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="side" data-home ${paper !== "down" && live.state === "idle" && !live.moving ? "" : "disabled"}>${live.homed ? "Home again" : "Let it find its place"}</button><button class="main" data-go="close">${live.homed ? "It works" : "Done"}</button></div>`;
    }
    const stoppedWords = stopped;
    /** How high the nozzle is: a switch or a probe never says it well enough for a first layer. */
    function height(station) {
      const { live } = station, rests = live.state === "idle" && !live.moving, off = rests ? "" : "disabled";
      const by = (v) => `<button class="side" data-lower="${v}" ${off}>${v < 0 ? "−" : "+"}${Math.abs(v)}</button>`;
      const up = live.pos[2];
      const words = paper === "down" ? `<p>Lay a sheet of paper on the bed, and bring the nozzle down until the paper just drags.</p>
          <div class="actions" style="margin-top:.6rem">${(up > 60 ? [-50, -10, -1] : up > 12 ? [-10, -1, 10] : [-1, -0.1, -0.02, 0.1]).map(by).join("")}</div><p class="small muted figures" style="margin-top:.4rem">It thinks that it is ${up.toFixed(2)} mm up${isDelta(made.config) ? ". It may be wrong by a lot: look, and go down in small steps" : ""}</p>
          <div class="actions" style="margin-top:.6rem"><button class="main" data-paper="set" ${off}>It drags</button><button class="side" data-paper="stop">Leave it</button></div>`
        : `<div class="row"><div class="grow"><p>Nozzle over the bed</p><p class="small muted">${live.homed ? "Set it with a sheet of paper, with the nozzle clean" : paper === "done" ? "Set. Let it find its place again" : "First let it find its place"}</p></div>${paper === "done" ? `<span class="ok">✓</span>` : ""}<button class="side" data-paper="start" ${live.homed ? off : "disabled"}>Set</button></div>`;
      return `<h2>How high the nozzle is</h2><div class="group"><div>${words}</div></div>`;
    }
    /** Above the middle of the bed, near enough to go on by hand. */
    async function overBed(station) {
      const [x, y] = middleOf(station), { pos } = station.live;
      // How high a delta is nobody knows yet: a person brings it down.
      if (isDelta(made.config)) return atRest(() => command(i, 6).f32(x - pos[0]).f32(y - pos[1]).f32(0).f32(60).ask());
      if (pos[2] < 5) await atRest(() => command(i, 6).f32(0).f32(0).f32(5 - pos[2]).f32(20).ask());
      await atRest(() => command(i, 6).f32(x - pos[0]).f32(y - pos[1]).f32(pos[2] < 5 ? 0 : 5 - pos[2]).f32(60).ask());
    }
    /** The nozzle touches where the machine thinks that it is `up`: that is zero from now on. */
    function touches(up) {
      const c = made.config, less = (s, key) => { c[s][key] = +(Number(c[s][key]) - up).toFixed(3); };
      if (isDelta(c)) { for (const s of ["stepper_a", "stepper_b", "stepper_c"]) if (c[s].position_endstop !== undefined) less(s, "position_endstop"); return; }
      if (String(c.stepper_z.endstop_pin).includes("virtual")) return less(feeler(c), "z_offset");
      const z = c.stepper_z, top = Number(z.position_endstop) >= Number(z.position_max) - 1;
      less("stepper_z", "position_endstop");
      if (top) z.position_max = z.position_endstop; else z.position_min = Math.min(Number(z.position_min) || 0, z.position_endstop);
    }

    // ---- putting it on the screen

    function draw() {
      if (over) return;
      if (screen === "which") {
        if (!$("su-find")) {
          body.innerHTML = `<div class="top"><h3 class="big">Which one do you have?</h3><button class="side" data-go="close">Cancel</button></div>
            <input type="text" id="su-find" placeholder="Search ${book.list.length - 1} printers" autocomplete="off" autocapitalize="none" spellcheck="false" aria-label="Search printers"><p class="danger" id="su-problem" style="margin-top:.6rem"></p><div class="models"></div>`;
          $("su-find").value = find;
          $("su-find").oninput = () => { find = $("su-find").value; problem = ""; draw(); };
        }
        $("su-problem").textContent = problem;
        const html = which();
        if (shown !== html) { shown = html; body.querySelector(".models").innerHTML = html; }
        return;
      }
      const html = screen === "details" ? details() : check();
      // Not under somebody's typing.
      if (html === shown || (shown && screen === "check" && $("su-far"))) return;
      const opened = body.querySelector("details")?.open;
      // While it is being checked only what differs changes, under a finger too. The
      // other screen starts anew, with what was typed taken in.
      if (shown && screen === "check") refit(body, html);
      else body.innerHTML = html;
      shown = html;
      if (opened && screen === "details") body.querySelector("details").open = true;
    }
    /** Says what is wrong with what was typed, and leaves it there. */
    function amiss() { const at = $("su-problem"); at.textContent = problem; at.scrollIntoView({ block: "center" }); }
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
      const before = structuredClone(made.config), was = { ...moved };
      problem = ""; f();
      try { await atRest(save, true); } catch (error) { made.config = before; Object.assign(moved, was); throw error; }
    }
    root.addEventListener("click", async (e) => {
      const b = e.target.closest("button"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      try {
        if (d.model) return choose(d.model);
        if ("mill" in d) return chooseMill();
        if (d.go) { problem = ""; return d.go === "close" ? close() : go(d.go); }
        if (d.set) {
          if (!take()) return amiss();
          problem = "";
          if (d.set === "nozzle") made.config.extruder.nozzle_diameter = d.v; else if (d.set === "tube") made.config.home_secure = { ...made.config.home_secure, filament_path: d.v === "true" ? 450 : 100 };
          else if (d.set === "feels") feelWith(made.config, d.v);
          else {
            const c = made.config, was = sizeOf(c), like = { size: [was[0], was[1], was[2] || 250], bed: !!c.heater_bed, nozzle: c.extruder.nozzle_diameter };
            made.config = { ...(d.v === "delta" ? delta : d.v === "belt" ? belt : usual)(like), ...(c.input_shaper ? { input_shaper: c.input_shaper } : {}) };
            made.config.home_secure = { ...made.config.home_secure, filament_path: c.home_secure?.filament_path ?? 100 };
            if (d.v === "corexy") made.config.printer.kinematics = d.v;
          }
          shown = ""; return draw();
        }
        if ("save" in d) {
          problem = "";
          if (!take()) return amiss();
          shown = "";
          b.disabled = true;
          const before = old && JSON.stringify(parse(new TextDecoder().decode(await ask(0x0f, i).ask())));
          await save();
          if (old) { toast(before === JSON.stringify(made.config) ? "Saved" : "Saved. Check its motors and switches if you changed them"); return close(); }
          return go("check");
        }
        if (d.nudge) { problem = ""; await atRest(() => command(i, 14, +d.nudge).f32(10).ask()); moved[d.nudge] = "asked"; }
        if (d.right) moved[d.right] = "ok";
        if (d.turn) await change(() => { const s = made.config[d.turn]; if (s.dir_pin) delete s.dir_pin; else s.dir_pin = "!"; moved[axes().findIndex(([n]) => n === d.turn)] = ""; });
        if (d.flip) await change(() => { const s = made.config[d.flip], key = d.flip === "probe" ? "pin" : "endstop_pin"; s[key] = s[key] === "^!" ? "^" : "^!"; seen.on = []; seen.off = []; });
        if (d.lower) await atRest(() => (Math.abs(d.lower) > 1 ? command(i, 6).f32(0).f32(0).f32(+d.lower).f32(40) : command(i, 15).f32(+d.lower)).ask());
        if (d.paper === "start") { problem = ""; await overBed(shop.stations[i]); paper = "down"; }
        if (d.paper === "stop") paper = "";
        if (d.paper === "set") { const up = shop.stations[i].live.pos[2]; await change(() => touches(up)); paper = "done"; }
        if (d.measure) measuring = +d.measure;
        if (d.far) {
          const v = number("su-far"), s = made.config[axes()[d.far][0]];
          if (!(v > 0.1 && v < 200)) throw new Error("How many millimetres did it move?");
          measuring = null; shown = "";
          await change(() => { s.rotation_distance = +(s.rotation_distance * v / 10).toFixed(4); moved[d.far] = ""; });
        }
        if ("home" in d) await atRest(() => command(i, 5, 7).ask());
        if ("clear" in d) await command(i, 4).ask();
      } catch (error) { problem = error instanceof Refused ? REFUSAL[error.message] || error.message : error.message; }
      shown = ""; draw();
    });
    root.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Escape") close(); });
    setup.redraw = draw;
    draw();
  }

  const setup = { open, parse, write, redraw: null };
  return setup;
})();
