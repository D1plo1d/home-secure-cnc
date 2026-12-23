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
  const isSensor = (name) => name.startsWith("thermistor ");
  // What is the board's, and not the machine's: this board has its own.
  const DROP = /^(step_pin|enable_pin|sensor_pin|heater_pin|uart_pin|pullup_resistor|inline_resistor|filament_diameter|max_extrude_cross_section|max_extrude_only_distance|smooth_time|extruder_type)$/;
  /** The settings that matter here, as sections of names and values. */
  function parse(text) {
    const out = {}; let section = null;
    // What Klipper found out itself it keeps at the end, behind a mark.
    for (const line of text.replace(/^#\*# ?/gm, "").split(/\r?\n/)) {
      const head = /^\[([^\]]+)\]/.exec(line);
      if (head) { const name = head[1].trim(); section = SECTIONS.includes(name) || isSensor(name) ? (out[name] ||= {}) : null; continue; }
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
  /** What is not known yet ("") is not written. */
  const known = (v) => v !== "" && v !== undefined;
  function write(config) {
    const names = [...SECTIONS.filter((s) => config[s]), ...Object.keys(config).filter(isSensor)];
    return names.map((s) => `[${s}]\n${Object.entries(config[s]).filter(([, v]) => known(v)).map(([k, v]) => `${k}: ${v}\n`).join("")}`).join("");
  }

  // Nothing about a machine is made up here. A setting that nobody has written down
  // for exactly this one is "", which is asked for before it can be set up. What
  // there is no writing down, a person finds out when it is checked: which way each
  // motor turns and each switch works, and how high the nozzle is.
  const ENDLESS = 20000000;
  const isDelta = (config) => config.printer?.kinematics === "delta";
  const isBelt = (config) => Number(config.stepper_z?.position_max) >= 10000 || known(config.home_secure?.belt_clear);
  const motorsOf = (config) => ["stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "extruder"].filter((s) => config[s]);
  /** What feels the bed: a section's name, or nothing. */
  const feeler = (config) => ["bltouch", "probe"].find((s) => config[s]);

  /** The motors and switches of a machine of which only the size is known, once it is known how it moves. */
  function frame(kinematics, endless, size, mill) {
    if (!kinematics) return {};
    const motor = { microsteps: "", full_steps_per_rotation: "", rotation_distance: "" };
    if (kinematics === "delta") {
      const tower = { ...motor, endstop_pin: "^!" };
      return { stepper_a: { ...tower, position_endstop: "", arm_length: "" }, stepper_b: { ...tower }, stepper_c: { ...tower } };
    }
    const axis = (k) => ({ ...motor, endstop_pin: "^!", position_endstop: "", position_max: size[k] });
    const z = mill ? { ...motor, endstop_pin: "^!", position_endstop: 0, position_min: known(size[2]) ? -size[2] : "", position_max: 0, homing_positive_dir: "true" }
      : endless ? { ...motor, position_max: ENDLESS } : { ...motor, endstop_pin: "", position_max: size[2] };
    return { stepper_x: axis(0), stepper_y: axis(1), stepper_z: z };
  }
  function rebuild(c, kinematics, endless, size, mill = false) {
    for (const s of ["stepper_x", "stepper_y", "stepper_z", "stepper_a", "stepper_b", "stepper_c", "probe", "bltouch", "bed_mesh", "safe_z_home"]) delete c[s];
    const { delta_radius, print_radius, ...printer } = c.printer;
    c.printer = { ...printer, kinematics };
    if (kinematics === "delta") {
      delete c.printer.max_z_velocity; delete c.printer.max_z_accel;
      Object.assign(c.printer, { delta_radius: "", print_radius: known(size[0]) ? size[0] / 2 : "" });
    } else if (kinematics) { c.printer.max_z_velocity ??= ""; c.printer.max_z_accel ??= ""; }
    Object.assign(c, frame(kinematics, endless, size, mill));
    c.home_secure = { ...c.home_secure }; delete c.home_secure.belt_clear;
    if (endless) c.home_secure.belt_clear = "";
  }
  const heaterOf = () => ({ sensor_type: "", control: "", max_temp: "" });
  /** What has to be known about any machine. `own`: these are somebody's own settings, and what they leave out is as Klipper has it then. */
  function complete(c, own) {
    const need = (s, ...keys) => { if (c[s]) for (const k of keys) c[s][k] ??= ""; };
    const c_ = c.home_secure ||= {};
    need("printer", "kinematics", "max_velocity", "max_accel");
    if (!own && !isDelta(c)) need("printer", "max_z_velocity", "max_z_accel");
    for (const s of motorsOf(c)) if (!known(c[s].step_distance)) need(s, "microsteps", "rotation_distance");
    if (isDelta(c)) { need("printer", "delta_radius"); if (!own) need("printer", "print_radius"); need("stepper_a", "arm_length", "position_endstop"); } else {
      need("stepper_x", "position_max", "position_endstop"); need("stepper_y", "position_max", "position_endstop"); need("stepper_z", "position_max");
      if (c.stepper_z && !isBelt(c) && !String(c.stepper_z.endstop_pin).includes("virtual")) need("stepper_z", "position_endstop");
    }
    if (c.spindle) return need("spindle", "max_speed");
    need("extruder", "nozzle_diameter"); need(feeler(c), "z_offset");
    for (const s of ["extruder", "heater_bed"]) { need(s, "sensor_type", "control", "max_temp"); if (c[s]?.control === "pid") need(s, "pid_kp", "pid_ki", "pid_kd"); }
    c_.filament_path ??= "";
    if (isBelt(c)) c_.belt_clear ??= "";
  }
  /** How wide, deep and high something gets. */
  function sizeOf(c) {
    if (isDelta(c)) { const r = known(c.printer.print_radius) ? c.printer.print_radius : known(c.printer.delta_radius) ? c.printer.delta_radius : ""; return [known(r) ? 2 * r : "", known(r) ? 2 * r : "", c.stepper_a.position_endstop]; }
    // What a printer gets to before zero is beside its bed, or below it. A router's Z goes down from zero.
    const to = (s) => { const { position_max: max, position_min: min } = c[s] || {}; return c.spindle && s === "stepper_z" ? (known(min) ? -min : "") : known(max) ? +(max - (c.spindle ? Math.min(0, min || 0) : 0)).toFixed(2) : ""; };
    return [to("stepper_x"), to("stepper_y"), isBelt(c) ? 0 : to("stepper_z")];
  }
  /** Where to measure a bed. */
  function meshOf(c) {
    const [w, d] = sizeOf(c), round = Math.round, fade = { fade_start: 1, fade_end: 10 };
    return isDelta(c) ? { mesh_radius: round(w * 0.42), round_probe_count: 5, ...fade }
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
      #setup input[aria-invalid="true"], #setup select[aria-invalid="true"], #setup .kinds[aria-invalid="true"] { outline: 2px solid var(--danger, #b3261e); outline-offset: 2px; border-radius: .6rem; }
      #setup select { width: 100%; font: inherit; color: inherit; background: var(--sunk); border: 0; border-radius: .7rem; padding: .7rem; min-height: 2.75rem; }
      #setup .ask { display: grid; gap: 1.1rem; margin-top: .4rem; } #setup .ask h4 { margin: .6rem 0 -.4rem; font-size: 1rem; } #setup .ask .small { margin-top: .35rem; }
      #setup .ok { color: var(--spruce); font-weight: 600; } #setup .kinds { margin: .3rem 0 0; }
      #setup .foot { display: flex; gap: .6rem; margin-top: 1.3rem; } #setup .foot .main { flex: 1; }
    </style><div></div>`;
    document.body.append(root);
    const body = root.lastElementChild;
    const book = await printerBook(), klipper = JSON.parse(await slicerText("klipper.json"));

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
      answers: new Map(),
    };
    const old = i === null ? null : shop.stations[i];
    if (old) {
      Object.assign(made, { cura: old.cura, model: old.model, name: old.name, slicing: old.slicing, config: parse(new TextDecoder().decode(await ask(0x0f, i).ask())) });
      made.nozzles = nozzlesOf(book.get(old.cura));
      made.unsure = new Set(String(made.config.home_secure?.unchecked || "").split(/\s+/).filter(Boolean));
      recognise(made.config);
    }
    /** What there is to know of settings that are there. */
    function recognise(c) {
      complete(c, true);
      Object.assign(made, { blank: !made.cura || made.cura === "custom", heated: !!c.heater_bed, endless: isBelt(c), size: sizeOf(c), hints: {}, far: new Set(), stalls: [] });
    }
    const isMill = () => !!made.config?.spindle;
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
      // Cura has one name for several: somebody has to say which of them this is.
      if (files[0]?.name && which === undefined) { made.which = { id, name: printer.name, files }; return go("exactly"); }
      const file = files[0]?.name ? files[which] : files[0], size = ["machine_width", "machine_depth", "machine_height"].map((k) => (id !== "custom" && typeof of(k) === "number" ? of(k) : ""));
      made.cura = id; made.model = printer.name; made.nozzles = nozzlesOf(printer);
      made.name ||= id === "custom" ? "Printer" : (file?.name || printer.name).split("/")[0].trim();
      Object.assign(made, { hints: {}, far: new Set(), stalls: [], size, marlin: file?.marlin || null, fine: {}, asked: new Set(), unsure: new Set(["motors", "switches", "height"]) });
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
          made.source = `Its size is Cura's, and how it moves is Marlin's for the ${file.name || printer.name}.`;
        }
      }
      if (made.endless === true) made.unsure.delete("height");
      go("details");
    }
    /** How far each axis goes in a turn, once it is known how fine the steps were that Marlin counts to a mm. */
    function turns() {
      const c = made.config, full = Number(c.stepper_x?.full_steps_per_rotation);
      if (!full || c.printer.kinematics !== made.marlin?.moves) return;
      (made.marlin.steps || []).forEach((steps, k) => { const fine = made.fine[k < 2 ? "xy" : "z"]; if (steps && fine) c[["stepper_x", "stepper_y", "stepper_z"][k]].rotation_distance = +(full * fine / steps).toFixed(4); });
    }
    /** Takes what Klipper has for exactly this printer, without what its file or another source puts in doubt. */
    function fromKlipper({ config, name, ask = [], set = {} }, size, of) {
      const { settings, stalls = [] } = klipper.configs[config], c = parse(settings);
      const put = (path, v) => { const [s, k] = path.split("."); if (c[s]) c[s][k] = v; };
      for (const [path, v] of Object.entries(set)) put(path, v);
      for (const path of ask) { put(path, ""); if (path.endsWith(".control")) for (const k of ["pid_kp", "pid_ki", "pid_kd"]) delete c[path.split(".")[0]][k]; }
      // How the drivers are set is not the printer's: its own board is gone.
      for (const s of motorsOf(c)) c[s].microsteps = "";
      // How high its probe is a person measures; until then it counts as touching with it.
      const feels = feeler(c); if (feels) c[feels].z_offset = 0;
      Object.assign(made, { config: c, stalls, blank: false, heated: !!c.heater_bed, endless: isBelt(c), source: `They are Klipper's for the ${name || made.model}.` });
      c.home_secure = { filament_path: "" };
      const differs = (a, b) => `Klipper's settings and Cura's do not agree: ${a} and ${b}. Measure it.`;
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
        if (ask.includes("printer.print_radius")) made.hints.width = "Klipper's settings and others do not agree. Measure it.";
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
    function chooseMill() {
      problem = "";
      Object.assign(made, { cura: "", model: "", marlin: null, name: made.name || "Router", source: "", stalls: [], blank: true, endless: false, heated: false, hints: {}, far: new Set(), size: ["", "", ""], asked: new Set(), unsure: new Set(["motors", "switches"]) });
      made.config = { printer: { kinematics: "", max_velocity: "", max_accel: "" }, spindle: { max_speed: "" }, home_secure: {} };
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

    /** Which of those that Cura has one name for. */
    function exactly() {
      const { name, files } = made.which;
      return `<div class="top"><h3 class="big">Which one exactly?</h3><button class="side" data-go="which">Back</button></div>
        <p class="muted">${esc(name)} is the name of more than one, and they differ inside.</p>
        <div class="models">${files.map((f, k) => `<button data-which="${k}">${esc(f.name)}</button>`).join("")}<button data-which="none">Another one, or I am not sure</button></div>`;
    }

    // ---- what there is to know about it

    const SENSORS = ["EPCOS 100K B57560G104F", "Generic 3950", "NTC 100K beta 3950", "ATC Semitec 104GT-2", "ATC Semitec 104NT-4-R025H42G", "Honeywell 100K 135-104LAG-J01", "NTC 100K MGB18-104F39050L32", "SliceEngineering 450", "TDK NTCG104LH104JT1"];
    /**
     * Everything that can be asked about this machine: `id`, the `part` of the
     * machine, `label` and `help`, how to `get` and `set` it, `pick` with what there is
     * to choose from or `min` and `max` of a number. `always`: also shown when known.
     * `free`: only a help to answer others.
     */
    function questions() {
      const c = made.config, all = [], mill = isMill(), delta = isDelta(c), endless = isBelt(c), feels = feeler(c), size = sizeOf(c);
      const add = (part, id, label, more) => all.push({ part, id, label, ...more });
      const at = (paths, more = {}) => {
        const [s, k] = paths[0].split(".");
        return { get: () => c[s]?.[k] ?? "", set: (v) => paths.forEach((p) => { const [s, k] = p.split("."); if (c[s]) c[s][k] = v; }), there: c[s]?.[k] !== undefined, ...more };
      };
      const number = (part, id, label, paths, min, max, more) => { const q = at(paths, { min, max, ...more }); if (q.there) add(part, id, label, q); };
      const pick = (part, id, label, paths, list, more) => { const q = at(paths, { pick: list, ...more }); if (q.there) add(part, id, label, q); };

      const moves = [["cartesian", "A motor for each axis"], ["corexy", "CoreXY: two motors move the head together"], ...(mill || made.endless ? [] : [["delta", "Three arms (delta)"]])];
      if (made.cura === "custom") add("How it moves", "belt", "What it prints on", { pick: [[false, "A bed"], [true, "A belt without an end"]], always: true, get: () => made.endless, set: (v) => { made.endless = v === "true"; if (made.endless && delta) c.printer.kinematics = ""; rebuild(c, c.printer.kinematics, made.endless, made.size); } });
      if (made.blank && (made.cura !== "custom" || made.endless !== "")) add("How it moves", "how", "How the head moves", { pick: moves, always: true, get: () => c.printer.kinematics, set: (v) => rebuild(c, v, made.endless === true, made.size, mill) });
      const moving = known(c.printer.kinematics), theirs = made.marlin && c.printer.kinematics === made.marlin.moves ? made.marlin : {}, counts = theirs.steps || [];

      // How big.
      const resize = (s, k) => (v) => {
        const section = c[s];
        if (mill && k === 2) { section.position_min = -v; return; }
        const low = mill ? Math.min(0, Number(section.position_min) || 0) : 0;
        // A switch at the far end stays there.
        const far = known(section.position_endstop) && known(section.position_max) && Number(section.position_endstop) >= section.position_max - 1;
        if (made.blank) made.size[k] = v;
        section.position_max = known(v) ? +v + low : v;
        if ((far || made.far.has(s)) && known(v)) section.position_endstop = section.position_max;
        if (far && !known(v)) made.far.add(s);
      };
      if (moving && delta) {
        add("How big it is", "size0", "Width of the bed, in mm", { min: 20, max: 1000, always: true, help: made.hints.width, get: () => (known(c.home_secure.bed_size) ? c.home_secure.bed_size : size[0]), set: (v) => { if (known(c.home_secure.bed_size) && known(v)) { c.home_secure.bed_size = v; c.printer.print_radius = Math.max(c.printer.print_radius, v / 2); } else c.printer.print_radius = known(v) ? v / 2 : ""; } });
        add("How big it is", "size2", "How high the nozzle is over the bed when its switches are pressed, in mm", { min: 10, max: 1000, always: true, help: "Measure it once with the head at the top. It is set exactly later, with a sheet of paper.", get: () => size[2], set: (v) => { const by = v - c.stepper_a.position_endstop; for (const s of ["stepper_b", "stepper_c"]) if (known(c[s].position_endstop) && known(v)) c[s].position_endstop = +(Number(c[s].position_endstop) + by).toFixed(3); c.stepper_a.position_endstop = v; } });
        number("The arms", "arm", "Length of an arm, from joint to joint, in mm", ["stepper_a.arm_length"], 20, 2000, { always: true, help: "Measure from the middle of one joint to the middle of the other, to a tenth of a millimetre if you can." });
        number("The arms", "radius", "From the middle to the joints, in mm", ["printer.delta_radius"], 10, 1000, { always: true, help: "With the head in the middle: how much further out an arm's upper joint is than its lower one, seen from above. A millimetre wrong makes prints hollow or domed." });
      } else if (moving) {
        const beside = known(c.home_secure.bed_size);
        if (beside) {
          const part = (k) => ({ min: 20, max: 1000, always: true, get: () => String(c.home_secure.bed_size).split(",")[k].trim(), set: (v) => { const both = String(c.home_secure.bed_size).split(","); both[k] = ` ${v}`; c.home_secure.bed_size = both.join(",").trim(); } });
          add("How big it is", "bed0", endless ? "Width of the belt that it prints on, in mm" : "Width of the bed, in mm", part(0));
          if (!endless) add("How big it is", "bed1", "Depth of the bed, in mm", part(1));
        }
        const names = beside ? ["How far X gets, in mm", endless ? "How far the head goes up its frame, in mm" : "How far Y gets, in mm", "How far Z gets, in mm"] : mill ? ["How far X goes, in mm", "How far Y goes, in mm", "How far Z goes, in mm"] : endless ? ["Width of the belt that it prints on, in mm", "How far the head goes up its frame, in mm", ""] : ["Width of the bed, in mm", "Depth of the bed, in mm", "How high it prints, in mm"];
        ["stepper_x", "stepper_y", "stepper_z"].forEach((s, k) => { if (k < 2 || !endless) add("How big it is", `size${k}`, names[k], { min: 10, max: 1000, always: true, help: made.hints[s], get: () => size[k], set: resize(s, k) }); });
        if (endless) number("How big it is", "clear", "How far the belt goes on after a part, in mm", ["home_secure.belt_clear"], 1, 5000, { always: true, help: "Far enough for the part to fall off: about from the nozzle to the end of the belt." });
      }

      // Motors.
      if (moving) {
        const motors = motorsOf(c), every = (key) => motors.map((s) => `${s}.${key}`), few = (list) => list.map((v) => [v, v]);
        const same = (key) => new Set(motors.map((s) => c[s][key])).size === 1;
        if (same("microsteps")) pick("The motors", "microsteps", "Microsteps", every("microsteps"), few([1, 2, 4, 8, 16, 32, 64, 128, 256]), { help: "What your motor drivers are set to, by their jumpers or switches." });
        if (same("full_steps_per_rotation")) pick("The motors", "steps", "Steps in one turn", every("full_steps_per_rotation"), [["200", "200 (1.8° each)"], ["400", "400 (0.9° each)"]], { help: "It is on the motors' labels.", set: (v) => { for (const s of motors) c[s].full_steps_per_rotation = v; turns(); } });
        // What Marlin counts says how far a turn goes only with how fine its board made the
        // steps, and that Marlin does not have unless it tells the drivers.
        if (!theirs.microsteps) for (const [id, name, of] of [["xy", "X and Y", counts.slice(0, 2)], ["z", "Z", counts.slice(2)]]) if (of.some(Boolean)) {
          add("The motors", `fine-${id}`, `Microsteps that its old board made for ${name}`, { free: true, pick: few([8, 16, 32, 64, 128]), get: () => made.fine[id] ?? "", set: (v) => { made.fine[id] = Number(v); turns(); }, help: `Marlin has ${[...new Set(of.filter(Boolean))].join(" and ")} steps per mm there. With this and the steps in one turn, the rest is worked out. Leave it if you are not sure, and measure instead.` });
        }
        const turn = "For a belt: how many teeth the motor's wheel has, times how far they are apart. For a screw: how far one turn moves it. Or work it out from the steps per mm in its old firmware (M503 shows them after M92): steps in one turn × microsteps there ÷ steps per mm.";
        const far = (id, name, list, help) => number("The motors", `turn-${id}`, `${name} moves in one turn of its motor, in mm`, list.map((s) => `${s}.rotation_distance`), 0.01, 1000, { help });
        if (delta) far("a", "A carriage", ["stepper_a", "stepper_b", "stepper_c"], turn);
        else { far("x", "X", ["stepper_x"], turn); far("y", "Y", ["stepper_y"]); far("z", endless ? "The belt" : "Z", ["stepper_z"], made.hints.turnz); }
        far("e", "Filament", ["extruder"], "Steps in one turn × microsteps ÷ steps per mm of the extruder, as above. Measure it to be exact: mark the filament, and see how much goes in.");
        // Switches.
        if (!delta) {
          // At which end it is Marlin knows, and not how far from the bed.
          const end = (k, low, high) => (theirs.ends?.[k] ? `It is at the ${theirs.ends[k] > 0 ? high : low}. ` : "");
          const side = (edge, past) => `0 if the nozzle is right at the ${edge} edge of the bed then, less than 0 if it is past it. ${past}`;
          number("The switches", "end-x", "Where X is when its switch is pressed, in mm", ["stepper_x.position_endstop"], -1000, 1000, { help: end(0, "left", "right") + side("left", "At the right edge it is the width of the bed.") });
          number("The switches", "end-y", "Where Y is when its switch is pressed, in mm", ["stepper_y.position_endstop"], -1000, 1000, { help: endless ? "0 if the nozzle just touches the belt then." : end(1, "front", "back") + side("front", "At the back edge it is the depth of the bed.") });
        }
        if (!mill && !endless) {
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
      if (mill) { number("The spindle", "spin", "Fastest it turns, in turns a minute", ["spindle.max_speed"], 1, 100000, { always: true }); return all; }

      // What is hot.
      const nozzle = c.extruder.nozzle_diameter, widths = [...new Set([...made.nozzles, ...(known(nozzle) ? [Number(nozzle)] : [])])].sort((a, b) => a - b);
      add("The nozzle", "nozzle", "Width of the nozzle, in mm", { always: true, pick: widths.map((n) => [n, n]), get: () => (known(nozzle) ? Number(nozzle) : ""), set: (v) => { c.extruder.nozzle_diameter = v; } });
      number("The nozzle", "path", "Filament from the extruder's wheels to the tip of the nozzle, in mm", ["home_secure.filament_path"], 1, 3000, { always: true, help: "The length of the tube and the hot end. It is pushed in and pulled out by that much." });
      const hot = (part, s, id, what) => {
        const own = Object.keys(c).filter(isSensor).map((name) => name.slice(11).trim()), now = c[s].sensor_type;
        pick(part, `sensor-${id}`, "Temperature sensor", [`${s}.sensor_type`], [...new Set([...own, ...(known(now) ? [now] : []), ...SENSORS])].map((v) => [v, v]), { help: "The part's name, from its manual or maker. A wrong one reads wrong temperatures." });
        number(part, `max-${id}`, `Hottest ${what} may get, in °C`, [`${s}.max_temp`], 30, 500, { help: "What its maker allows." });
        const control = `${s}.control`;
        pick(part, `control-${id}`, "How it is kept at a temperature", [control], [["pid", "With PID numbers"], ["watermark", "Only switched on and off"]], { set: (v) => { c[s].control = v; for (const k of ["pid_kp", "pid_ki", "pid_kd"]) if (v === "pid") c[s][k] ??= ""; else delete c[s][k]; }, help: `The numbers are in its old firmware: M503 shows them after ${id === "nozzle" ? "M301" : "M304"}. Without them, choose on and off: the temperature then goes up and down by a few degrees.` });
        for (const k of ["p", "i", "d"]) number(part, `pid-${k}-${id}`, `K${k}`, [`${s}.pid_k${k}`], 0, 100000);
      };
      hot("The nozzle", "extruder", "nozzle", "the nozzle");
      if (made.blank) add("The bed", "heated", "Is it heated?", { pick: [[true, "Yes"], [false, "No"]], get: () => made.heated, set: (v) => { made.heated = v === "true"; if (made.heated) c.heater_bed ||= heaterOf(); else delete c.heater_bed; } });
      if (c.heater_bed) hot(endless ? "The belt's heater" : "The bed", "heater_bed", "bed", endless ? "the belt" : "the bed");
      return all;
    }
    const blanks = (all) => all.filter((q) => !q.free && !known(q.get()));

    function details() {
      const c = made.config, all = questions(), open = blanks(all);
      for (const q of all) if (q.free || open.includes(q)) made.asked.add(q.id);
      const asked = all.filter((q) => made.asked.has(q.id)), rest = all.filter((q) => q.always && !made.asked.has(q.id));
      const one = (q) => {
        const now = q.get(), help = q.help ? `<p class="small muted">${esc(q.help)}</p>` : "", bad = made.missed === q.id ? `aria-invalid="true"` : "";
        if (!q.pick) return `<div><label><span>${esc(q.label)}</span><input type="text" inputmode="decimal" id="su-${q.id}" data-q="${q.id}" value="${esc(now)}" ${bad} autocomplete="off"></label>${help}</div>`;
        if (q.pick.length > 6) return `<div><label><span>${esc(q.label)}</span><select id="su-${q.id}" data-q="${q.id}" ${bad}><option value="">Choose…</option>${q.pick.map(([v, text]) => `<option value="${esc(v)}" ${String(v) === String(now) ? "selected" : ""}>${esc(text)}</option>`).join("")}</select></label>${help}</div>`;
        return `<div><span class="muted small">${esc(q.label)}</span><div class="kinds" role="group" id="su-${q.id}" ${bad}>${q.pick.map(([v, text]) => `<button data-set="${q.id}" data-v="${esc(v)}" aria-pressed="${String(v) === String(now)}">${esc(text)}</button>`).join("")}</div>${help}</div>`;
      };
      const parts = (list) => [...new Set(list.map((q) => q.part))].map((part) => `<h4>${esc(part)}</h4>${list.filter((q) => q.part === part).map(one).join("")}`).join("");
      return `<div class="top"><h3 class="big">${old ? esc(old.name) : esc(made.which?.chosen || made.model || "Your machine")}</h3><button class="side" data-go="${old ? "close" : made.which ? "exactly" : "which"}">${old ? "Cancel" : "Back"}</button></div>
        <div class="group"><label><span>What do you call it?</span><input type="text" id="su-name" maxlength="40" value="${esc(made.name)}"></label></div>
        ${asked.length ? `<div class="needs" id="su-needs"><h3>${open.length ? `Still needed: ${open.length}` : "That is all of it"}</h3><p class="small">${made.cura && made.cura !== "custom" ? "Nobody has written these down for exactly this printer, or it depends on yours." : "It is set up with what you say here."} A wrong value can damage it, so nothing is guessed. Look in its manual, ask its maker, or measure.</p><div class="ask">${parts(asked)}</div></div>` : ""}
        ${made.stalls.length ? `<div class="needs"><h3>${made.stalls.join(" and ")} ${made.stalls.length > 1 ? "have" : "has"} no switch</h3><p class="small">This printer notices when it hits the end. That is not supported yet: fit a switch there.</p></div>` : ""}
        ${rest.length ? `<div class="group"><div><p>What is known</p><p class="small muted">${esc(made.source)} Change what is different on yours.</p><div class="ask">${parts(rest)}</div></div></div>` : ""}
        <div class="group"><details><summary>All settings, or a printer.cfg</summary><p class="small muted">If this machine ran Klipper, paste its whole printer.cfg here: what matters is taken out of it.</p>
          <textarea id="su-config" spellcheck="false" autocapitalize="none" autocomplete="off" aria-label="Settings" style="margin:.6rem 0">${esc(write(c))}</textarea></details></div>
        <p class="danger" id="su-problem" role="alert" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="main" data-save ${busy ? "disabled" : ""}>${old ? "Save" : "Set it up"}</button></div>`;
    }
    /** Takes what is typed on that screen into the settings, whether it is all there or not. False if something of it makes no sense. */
    function gather() {
      made.name = $("su-name").value.trim(); made.missed = "";
      const text = $("su-config").value;
      if (text !== write(made.config)) {
        const pasted = parse(text);
        if (!pasted.printer || !(pasted.stepper_x || pasted.stepper_a)) { problem = "Those are not the settings of a machine: [printer] or [stepper_x] is missing."; return false; }
        // They are as they were typed there, not as in the fields above.
        const mill = isMill();
        for (const f of body.querySelectorAll("#su-needs [data-q]")) if (f.value.trim()) made.answers.set(f.dataset.q, f.value.trim().replace(",", "."));
        made.config = pasted; made.marlin = null; made.source = "They are your own."; made.asked = new Set();
        recognise(pasted);
        if (!old && mill !== isMill() && isMill()) made.cura = made.model = "";
        // The motors and switches are on another board now, whatever the settings say.
        if (!old) made.unsure = new Set(["motors", "switches", ...(isMill() || made.endless ? [] : ["height"])]);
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
      if (isDelta(c)) { if (!(Number(c.stepper_a.arm_length) > Number(c.printer.delta_radius))) return amiss("arm", "The arms have to be longer than it is from the middle to their joints."); } else {
        for (const [s, id, name] of [["stepper_x", "end-x", "X"], ["stepper_y", "end-y", "Y"]]) {
          const at = c[s], end = Number(at.position_endstop), max = Number(at.position_max), min = Number(at.position_min) || 0;
          if (end > min + (max - min) / 4 && end < max - (max - min) / 4) return amiss(id, `${name}'s switch is not near either end like that.`);
          // The head gets as far as the switch, past the edge of the bed or not.
          if (end < min) at.position_min = end;
          if (end > max) { c.home_secure.bed_size ??= `${c.stepper_x.position_max}, ${c.stepper_y.position_max}`; at.position_max = end; }
        }
        const z = c.stepper_z;
        if (known(z.homing_positive_dir) && !known(z.position_endstop)) z.position_endstop = z.homing_positive_dir === "true" ? z.position_max : 0;
      }
      if (feeler(c) && !c.bed_mesh) c.bed_mesh = meshOf(c);
      return true;
    }
    /** What still has to be tried goes with the settings: until then it gets nothing to make. */
    function note() {
      const c = made.config.home_secure ||= {};
      if (made.unsure.size) c.unchecked = [...made.unsure].join(" "); else delete c.unchecked;
    }
    /** Gives the settings to the device. */
    async function save() {
      note();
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
    /** Something was tried and is right. The device is told, as it gives the machine nothing to make before. */
    async function sure(what) {
      // Once is enough, and it is asked for at every look.
      if (telling.has(what) || !made.unsure.has(what)) return;
      telling.add(what);
      try { await change(() => { made.unsure.delete(what); }); } finally { telling.delete(what); }
    }
    const telling = new Set();
    const motorCount = () => (isMill() ? 3 : 4);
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
      if (made.unsure.has("switches") && !live.homed && live.state === "idle" && all.every(([, , , k]) => seen.on[k] && seen.off[k])) sure("switches").catch((error) => { problem = error.message; });
      const open = made.unsure, first = open.has("motors") || open.has("switches");
      const room = (t) => t > 3 && t < 45, tick = `<span class="ok">✓</span>`;
      const warm = isMill() ? "" : `<div class="group">${[["Nozzle", 0], ["Bed", 1]].filter(([, k]) => k === 0 || made.config.heater_bed).map(([name, k]) => `<div class="row"><div class="grow"><p>${name}</p><p class="small muted figures">${Math.round(live.heat[k])} °C${room(live.heat[k]) || live.heat[k] > 45 && live.heat[k] < 300 ? "" : ". Check the sensor's wire"}</p></div>${room(live.heat[k]) ? tick : ""}</div>`).join("")}</div>`;
      const rows = all.map(([section, name, on, k]) => {
        const both = seen.on[k] && seen.off[k] || !open.has("switches"), probe = section === "probe";
        return `<div class="row"><div class="grow"><p>${name}</p><p class="small muted">${probe ? (on ? "Feels something" : "Feels nothing") : on ? "Pressed" : "Not pressed"}</p></div>${both ? tick : ""}<button class="side" data-flip="${section}">Wrong way round</button></div>`;
      }).join("");
      const motors = AXES.slice(0, motorCount()).map(([section, name, way], k) => {
        const how = moved[k] || (open.has("motors") ? "" : "ok");
        if (measuring === k) return `<div><p>How far did it move?</p><div class="row" style="margin-top:.4rem"><input type="text" inputmode="decimal" id="su-far" aria-label="How far it moved, mm" placeholder="mm"><button class="side" data-far="${k}">Use it</button></div></div>`;
        return `<div><div class="row"><div class="grow"><p>${name}</p><p class="small muted">${how === "asked" ? `Did it go 10 mm ${way}?` : `Should go 10 mm ${way}`}</p></div>${how === "ok" ? tick : ""}<button class="side" data-nudge="${k}" ${live.moving || live.state !== "idle" ? "disabled" : ""}>Move</button></div>
          ${how === "asked" ? `<div class="actions" style="margin-top:.5rem"><button class="side" data-right="${k}">Yes</button><button class="side" data-turn="${section}">The other way</button><button class="side" data-measure="${k}">Another distance</button></div>` : ""}</div>`;
      }).join("");
      const stopped = live.state === "stopped";
      return `<div class="top"><h3 class="big">Check ${esc(station.name)}</h3><button class="side" data-go="close">${old ? "Done" : "Later"}</button></div>
        <p class="muted">${open.size ? "Do all of this once. It gets nothing to make before." : "All of it has been tried."} Keep a hand near the switch at the wall.</p>
        ${stopped ? `<div class="needs bad"><h3>${stoppedWords(live, station)[0]}</h3><p class="small">${stoppedWords(live, station)[1]}</p><div class="actions"><button class="side" data-clear>It is safe again</button></div></div>` : ""}
        ${warm}<h2>Press each switch by hand</h2>${feels === "probe" ? `<p class="small muted">Hold what the bed is made of under the probe, or push it.</p>` : feels ? `<p class="small muted">The BLTouch cannot be tried by hand: watch its pin go out when it finds its place.</p>` : ""}<div class="group">${rows}</div>
        <h2>Move each motor</h2><p class="small muted">${isDelta(made.config) ? "Push the head to about half way up" : isBelt(made.config) ? "Push the head to the middle of the frame" : "Push the head to the middle"} by hand first${isMill() ? "" : ", and take the filament out"}.</p><div class="group">${motors}</div>
        ${isMill() || isBelt(made.config) ? "" : height(station)}
        <p class="danger" style="margin-top:.8rem">${esc(problem)}</p>
        ${first ? `<p class="small muted">It can look for its place once every motor and every switch is right.</p>` : ""}
        <div class="foot"><button class="side" data-home ${!first && paper !== "down" && live.state === "idle" && !live.moving ? "" : "disabled"}>${live.homed ? "Home again" : "Let it find its place"}</button><button class="main" data-go="close" ${open.size ? "disabled" : ""}>It works</button></div>`;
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
        : `<div class="row"><div class="grow"><p>Nozzle over the bed</p><p class="small muted">${live.homed ? "Set it with a sheet of paper, with the nozzle clean" : paper === "done" || !made.unsure.has("height") ? "Set" : "First let it find its place"}</p></div>${!made.unsure.has("height") ? `<span class="ok">✓</span>` : ""}<button class="side" data-paper="start" ${live.homed ? off : "disabled"}>Set</button></div>`;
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
      const html = screen === "details" ? details() : screen === "exactly" ? exactly() : check();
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
      const before = structuredClone(made.config), was = { ...moved }, unsure = new Set(made.unsure);
      problem = ""; f();
      try { await atRest(save, true); } catch (error) { made.config = before; made.unsure = unsure; Object.assign(moved, was); throw error; }
    }
    root.addEventListener("click", async (e) => {
      const b = e.target.closest("button"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      try {
        if (d.model) { made.which = null; return choose(d.model); }
        if (d.which) { const k = d.which === "none" ? null : +d.which; made.which.chosen = k === null ? "" : made.which.files[k].name; return choose(made.which.id, k); }
        if ("mill" in d) return chooseMill();
        if (d.go) { problem = ""; return d.go === "close" ? close() : go(d.go); }
        if (d.set) {
          problem = "";
          // What is typed already stays, also if it is not all there yet.
          if (!gather()) return amiss();
          questions().find((q) => q.id === d.set)?.set(d.v);
          shown = ""; return draw();
        }
        if ("save" in d) {
          problem = "";
          if (!take()) return amiss();
          shown = "";
          b.disabled = true;
          const before = old && JSON.stringify(parse(new TextDecoder().decode(await ask(0x0f, i).ask())));
          await save();
          if (old && !made.unsure.size) { toast(before === JSON.stringify(made.config) ? "Saved" : "Saved. Check its motors and switches if you changed them"); return close(); }
          return go("check");
        }
        if (d.nudge) { problem = ""; await atRest(() => command(i, 14, +d.nudge).f32(10).ask()); moved[d.nudge] = "asked"; }
        if (d.right) {
          moved[d.right] = "ok"; shown = ""; draw();
          if (Array.from({ length: motorCount() }, (_, k) => moved[k] === "ok").every(Boolean)) await sure("motors");
        }
        if (d.turn) await change(() => { const s = made.config[d.turn]; if (s.dir_pin) delete s.dir_pin; else s.dir_pin = "!"; moved[axes().findIndex(([n]) => n === d.turn)] = ""; });
        if (d.flip) await change(() => { const s = made.config[d.flip], key = d.flip === "probe" ? "pin" : "endstop_pin"; s[key] = s[key] === "^!" ? "^" : "^!"; seen.on = []; seen.off = []; });
        if (d.lower) await atRest(() => (Math.abs(d.lower) > 1 ? command(i, 6).f32(0).f32(0).f32(+d.lower).f32(40) : command(i, 15).f32(+d.lower)).ask());
        if (d.paper === "start") { problem = ""; await overBed(shop.stations[i]); paper = "down"; }
        if (d.paper === "stop") paper = "";
        if (d.paper === "set") { const up = shop.stations[i].live.pos[2]; await change(() => { touches(up); made.unsure.delete("height"); }); paper = "done"; }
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
