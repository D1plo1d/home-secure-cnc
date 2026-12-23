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

  const SECTIONS = ["printer", "stepper_x", "stepper_y", "stepper_z", "extruder", "heater_bed", "input_shaper", "safe_z_home", "spindle", "home_secure"];
  const DROP = /^(step_pin|enable_pin|sensor_pin|heater_pin|uart_pin|filament_diameter|max_extrude_cross_section|max_extrude_only_distance|smooth_time|extruder_type)$/;
  /** The settings that matter here, as sections of names and values. */
  function parse(text) {
    const out = {}; let section = null;
    for (const line of text.split(/\r?\n/)) {
      const head = /^\[([^\]]+)\]/.exec(line);
      if (head) { section = SECTIONS.includes(head[1].trim()) ? (out[head[1].trim()] ||= {}) : null; continue; }
      const found = section && /^(\w+)\s*[:=]\s*([^#;]*)/.exec(line);
      if (!found) continue;
      const key = found[1].toLowerCase(); let value = found[2].trim();
      if (DROP.test(key) || !value) continue;
      // Of a pin only whether it works the other way round: the rest is the board's.
      if (key === "dir_pin") { if (value.replace(/^[\^~]+/, "")[0] !== "!") { delete section[key]; continue; } value = "!"; }
      if (key === "endstop_pin") value = value.includes("virtual_endstop") ? "probe:z_virtual_endstop" : value.replace(/^[\^~]+/, "")[0] === "!" ? "^!" : "^";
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
  const NAMES = { stepper_x: "X", stepper_y: "Y", stepper_z: "Z", extruder: "The extruder", heater_bed: "The bed", printer: "The machine", input_shaper: "Input shaping", safe_z_home: "Homing Z", spindle: "The spindle", home_secure: "The filament's way" };
  function wrong(text) {
    const [section, key, why] = text.split("|"), who = NAMES[section] || section;
    if (why === "no switch") return `${who} finds its place with a probe. Only switches are supported so far: fit one, and give it position_endstop: 0.`;
    if (key === "kinematics") return "It moves in a way that is not supported yet. Printers with a motor for each axis, and CoreXY, are.";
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
      #setup .three { display: grid; grid-template-columns: repeat(3, 1fr); gap: .6rem; }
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
    const made = { cura: "", model: "", name: "", slicing: "", config: null, source: "", probe: false, nozzles: [] };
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
      if (of("machine_shape") === "elliptic") { problem = `${printer.name} has a round bed and three arms (a delta). Those are not supported yet.`; return draw(); }
      if (printer.belt) { problem = `${printer.name} has a belt for a bed. The slicer knows it, but the firmware does not yet.`; return draw(); }
      problem = "";
      made.cura = id; made.model = printer.name; made.nozzles = nozzlesOf(printer);
      made.name ||= id === "custom" ? "Printer" : printer.name.split("/")[0].trim();
      const known = klipper.configs[klipper.of[id]];
      const nozzle = Number(of("machine_nozzle_size")) || 0.4;
      made.config = known ? parse(known.settings) : usual({ size, bed: of("machine_heated_bed") !== false, nozzle });
      if (!known && made.nozzles.length && !made.nozzles.includes(nozzle)) made.config.extruder.nozzle_diameter = made.nozzles.includes(0.4) ? 0.4 : made.nozzles[0];
      // How far Cura pulls the filament back tells how it gets there: 6.5 mm unless
      // the printer says otherwise, for a long tube, and a millimetre or so without.
      const back = Number(of("retraction_amount") ?? 6.5);
      made.config.home_secure = { ...made.config.home_secure, filament_path: id !== "custom" && back > 3 ? "450" : "100" };
      made.probe = !!known?.probe;
      made.source = known ? "They are Klipper's for this printer." : "They are usual ones. Nobody has written down this printer's own, so compare them with what its maker says.";
      go("details");
    }
    function chooseMill() {
      problem = ""; made.cura = ""; made.model = ""; made.name ||= "Router"; made.config = mill(); made.source = "They are usual ones for a small router."; made.probe = false;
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
      const c = made.config, size = ["stepper_x", "stepper_y", "stepper_z"].map((s) => +(c[s].position_max - Math.min(0, c[s].position_min || 0)).toFixed(2));
      const nozzle = Number(c.extruder?.nozzle_diameter), tube = Number(c.home_secure?.filament_path ?? 100) > 200;
      const chips = (name, list, chosen) => `<div class="kinds" role="group">${list.map(([v, text]) => `<button data-set="${name}" data-v="${v}" aria-pressed="${v === chosen}">${text}</button>`).join("")}</div>`;
      const nozzles = [...new Set([...made.nozzles, nozzle])].sort((a, b) => a - b);
      return `<div class="top"><h3 class="big">${old ? esc(old.name) : esc(made.model || "Your machine")}</h3><button class="side" data-go="${old ? "close" : "which"}">${old ? "Cancel" : "Back"}</button></div>
        <div class="group"><label><span>What do you call it?</span><input type="text" id="su-name" maxlength="40" value="${esc(made.name)}"></label>
          <div><span class="muted small">How far it gets, in mm</span><div class="three" style="margin-top:.3rem">${["X", "Y", "Z"].map((a, k) => `<label><span>${a}</span><input type="text" inputmode="decimal" id="su-size${k}" value="${size[k]}"></label>`).join("")}</div></div>
          ${isMill() ? `<label><span>Fastest the spindle turns, turns a minute</span><input type="text" inputmode="numeric" id="su-spin" value="${esc(c.spindle.max_speed)}"></label>` : `<div><span class="muted small">Nozzle, in mm</span>${chips("nozzle", nozzles.map((n) => [n, n]), nozzle)}</div>
          <div><span class="muted small">How the filament gets there</span>${chips("tube", [[false, "Pushed in at the head"], [true, "Through a long tube"]], tube)}</div>`}</div>
        ${made.probe ? `<div class="needs"><h3>It finds Z with a probe</h3><p class="small">That is not supported yet. Fit a plain switch that is pressed when the nozzle just touches the bed.</p></div>` : ""}
        <div class="group"><details><summary>Motors, heaters and switches</summary><p class="small muted">${made.source} If this machine ran Klipper, paste its whole printer.cfg here: what matters is taken out of it.</p>
          <textarea id="su-config" spellcheck="false" autocapitalize="none" autocomplete="off" aria-label="Settings" style="margin:.6rem 0">${esc(write(c))}</textarea></details></div>
        <p class="danger" id="su-problem" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="main" data-save ${busy ? "disabled" : ""}>${old ? "Save" : "Set it up"}</button></div>`;
    }
    /** Takes what is typed on that screen into the settings. False if it makes no sense. */
    function take() {
      const text = $("su-config").value;
      if (text !== write(made.config)) {
        const pasted = parse(text);
        if (!pasted.printer || !pasted.stepper_x) { problem = "Those are not the settings of a machine: [printer] or [stepper_x] is missing."; return false; }
        // Bed and head are as they were typed there, not as in the fields above.
        made.config = pasted; made.source = "They are your own.";
        made.probe = false;
      } else {
        for (const [k, s] of ["stepper_x", "stepper_y", "stepper_z"].entries()) {
          const v = number(`su-size${k}`), section = made.config[s], low = Math.min(0, Number(section.position_min) || 0), before = +(section.position_max - low).toFixed(2);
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

    const seen = { off: [false, false, false], on: [false, false, false] };
    const moved = {}; // Axis -> "asked" | "ok"
    let measuring = null;
    const AXES = [["stepper_x", "X", "to the right"], ["stepper_y", "Y", "to the back, or the bed to the front"], ["stepper_z", "Z", "up, or the bed down"], ["extruder", "Filament", "in, towards the nozzle"]];
    function check() {
      const station = shop.stations[i]; if (!station) return "";
      const { live } = station;
      live.pressed.forEach((on, k) => { seen[on ? "on" : "off"][k] = true; });
      const room = (t) => t > 3 && t < 45, tick = `<span class="ok">✓</span>`;
      const warm = isMill() ? "" : `<div class="group">${[["Nozzle", 0], ["Bed", 1]].filter(([, k]) => k === 0 || made.config.heater_bed).map(([name, k]) => `<div class="row"><div class="grow"><p>${name}</p><p class="small muted figures">${Math.round(live.heat[k])} °C${room(live.heat[k]) || live.heat[k] > 45 && live.heat[k] < 300 ? "" : ". Check the sensor's wire"}</p></div>${room(live.heat[k]) ? tick : ""}</div>`).join("")}</div>`;
      const switches = AXES.slice(0, 3).map(([section, name], k) => {
        const on = live.pressed[k], both = seen.on[k] && seen.off[k];
        return `<div class="row"><div class="grow"><p>${name} switch</p><p class="small muted">${on ? "Pressed" : "Not pressed"}</p></div>${both ? tick : ""}<button class="side" data-flip="${section}">Wrong way round</button></div>`;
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
        ${warm}<h2>Press each switch by hand</h2><div class="group">${switches}</div>
        <h2>Move each motor</h2><p class="small muted">Push the head to the middle by hand first${isMill() ? "" : ", and take the filament out"}.</p><div class="group">${motors}</div>
        <p class="danger" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="foot"><button class="side" data-home ${live.state === "idle" && !live.moving ? "" : "disabled"}>${live.homed ? "Home again" : "Let it find its place"}</button><button class="main" data-go="close">${live.homed ? "It works" : "Done"}</button></div>`;
    }
    const stoppedWords = stopped;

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
    function close() {
      over = true; root.remove(); setup.redraw = null; look();
    }
    /** Does something as soon as the motors rest: people see which way it goes before it is there. */
    async function atRest(f) {
      for (let n = 0; ; n += 1) {
        try { return await f(); } catch (error) {
          if (!(error instanceof Refused && error.message === "busy" && n < 40)) throw error;
          await new Promise((r) => setTimeout(r, 250));
        }
      }
    }
    /** Something was changed on the last screen: the device has to know, or else it was not. */
    async function change(f) {
      const before = structuredClone(made.config), was = { ...moved };
      problem = ""; f();
      try { await atRest(save); } catch (error) { made.config = before; Object.assign(moved, was); throw error; }
    }
    root.addEventListener("click", async (e) => {
      const b = e.target.closest("button"); if (!b || b.disabled) return;
      const d = { ...b.dataset };
      try {
        if (d.model) return choose(d.model);
        if ("mill" in d) return chooseMill();
        if (d.go) { problem = ""; return d.go === "close" ? close() : go(d.go); }
        if (d.set) {
          if (!take()) return draw();
          problem = "";
          if (d.set === "nozzle") made.config.extruder.nozzle_diameter = d.v; else made.config.home_secure = { filament_path: d.v === "true" ? 450 : 100 };
          shown = ""; return draw();
        }
        if ("save" in d) {
          shown = ""; problem = "";
          if (!take()) return draw();
          b.disabled = true;
          const before = old && JSON.stringify(parse(new TextDecoder().decode(await ask(0x0f, i).ask())));
          await save();
          if (old) { toast(before === JSON.stringify(made.config) ? "Saved" : "Saved. Check its motors and switches if you changed them"); return close(); }
          return go("check");
        }
        if (d.nudge) { problem = ""; await atRest(() => command(i, 14, +d.nudge).f32(10).ask()); moved[d.nudge] = "asked"; }
        if (d.right) moved[d.right] = "ok";
        if (d.turn) await change(() => { const s = made.config[d.turn]; if (s.dir_pin) delete s.dir_pin; else s.dir_pin = "!"; moved[AXES.findIndex(([n]) => n === d.turn)] = ""; });
        if (d.flip) await change(() => { const s = made.config[d.flip]; s.endstop_pin = s.endstop_pin === "^!" ? "^" : "^!"; const k = AXES.findIndex(([n]) => n === d.flip); seen.on[k] = seen.off[k] = false; });
        if (d.measure) measuring = +d.measure;
        if (d.far) {
          const v = number("su-far"), s = made.config[AXES[d.far][0]];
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
