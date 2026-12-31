// SPDX-License-Identifier: AGPL-3.0-or-later
//
// From a model to the queue: where it stands, what it is made of, how fine and
// how strong, then slicing, a look at the layers, and off it goes. Everything
// happens in the browser; only the G-code goes to the device.
//
// `web/slicer/pack.py` puts this behind Cura's modules in one page, and `frame.js` after it.

const MODEL = /\.(stl|obj|3mf)$/i;
// The slicer's name for each kind of filament.
const FILAMENTS = { PLA: "pla", PETG: "petg", ABS: "abs", ASA: "asa", TPU: "tpu", PA: "nylon", PC: "pc", PET: "petg", PCTG: "petg", TPE: "tpu", TPC: "tpu", PEBA: "tpu", CPE: "cpe", HIPS: "hips", PP: "pp", PVA: "pva", BVOH: "bvoh" };
// Those that are always offered; the others when they are loaded.
const USUAL = ["PLA", "PETG", "ABS", "ASA", "TPU", "PA", "PC"];
// What a filament that is loaded nowhere can be: colours that the app has a name for.
const COLOURS = { "#ffffff": "white", "#1a1a1a": "black", "#8d9299": "grey", "#c8372d": "red", "#e8782a": "orange", "#ecc531": "yellow", "#3f9b57": "green", "#2f6fc4": "blue", "#7a4fb3": "purple", "#e58fb1": "pink", "#8a5a34": "brown" };
const STRENGTHS = [[10, "Light"], [20, "Normal"], [40, "Strong"], [100, "Solid"]];

// ------------------------------------------------------------ the slicer

/** What every slicer is started from, fetched once. */
let files = null;
/**
 * Takes it apart: `pieces` gives the bytes as they come, and `web/slicer/pack.py` says
 * what is where. Each block is unpacked while the next is on its way, and the browser
 * makes the engine ready from what there is.
 */
async function fetchAll(pieces) {
  let all = new Uint8Array(1 << 20), have = 0;
  const need = async (to) => {
    while (have < to) {
      const { done, value } = await pieces.next();
      if (done) throw new Error("Some of the slicer is missing");
      if (have + value.length > all.length) { const more = new Uint8Array(2 * (have + value.length)); more.set(all); all = more; }
      all.set(value, have); have += value.length;
    }
  };
  await need(4);
  let at = 4 + new DataView(all.buffer).getUint32(0);
  await need(at);
  const parts = Object.entries(JSON.parse(new TextDecoder().decode(all.subarray(4, at)))), texts = {};
  let module;
  // What Cura says in other languages comes last, and nothing waits for it.
  const words = parts.filter(([name]) => name.startsWith("words"));
  for (const [name, sizes] of parts.slice(0, parts.length - words.length)) {
    const blocks = [];
    const next = async () => { const size = sizes[blocks.length]; if (!size) return null; await need(at + size); blocks.push(unlzma(all.subarray(at, at + size))); at += size; return blocks.at(-1); };
    if (name === "cura.wasm") {
      const stream = new ReadableStream({ async pull(to) { const block = await next(); if (block) to.enqueue(block); else to.close(); } });
      const type = { headers: { "Content-Type": "application/wasm" } };
      module = await WebAssembly.compileStreaming(new Response(stream, type)).catch(async (e) => {
        if (!(e instanceof TypeError)) throw e;
        // A browser that takes no stream there.
        while (await next());
        return WebAssembly.compile(await new Blob(blocks).arrayBuffer());
      });
    } else { while (await next()); texts[name] = await new Blob(blocks).text(); }
  }
  const said = (async () => {
    const mine = `words-${document.documentElement.lang}.json`, both = [];
    if (!words.some(([name]) => name === mine)) return null;
    for (const [name, sizes] of words) {
      for (const size of sizes) { if (both.length < 2 && (name === "words.json" || name === mine)) { await need(at + size); both.push(JSON.parse(new TextDecoder().decode(unlzma(all.subarray(at, at + size))))); } at += size; }
    }
    return new Map(both[0].map((whose, i) => [whose, both[1][i]]));
  })().catch(() => null);
  const base = texts["base.json"], materials = texts["materials.json"];
  return { printers: JSON.parse(texts["printers.json"]), address: URL.createObjectURL(new Blob([texts["worker.js"]], { type: "text/javascript" })), module, base, materials, said, list: JSON.parse(materials) };
}

/** A printer that Cura knows. What several have in common is only there once: `pack.py`. */
function printerOf(id) {
  const { t, p } = files.printers;
  const whole = (v) => (Array.isArray(v) ? v.map(whole) : v && typeof v === "object" ? Object.fromEntries(v.d.map((n) => [t[n][0], whole(t[n][1])])) : v);
  return p[id] && whole(p[id]);
}

/** Some of Cura's explanations are HTML with a list in it. */
const withoutTags = (text) => (text.includes("<") ? text.replace(/<li>/g, "\n• ").replace(/<br ?\/?>|<\/ul>/g, "\n").replace(/<\/?(html|ul|li|b)>/g, "").replace(/\s*\n\s*/g, "\n").trim() : text);

/** One slicer, in a worker of its own. It has one core: a frame like this one gets no shared memory. */
class Slicer extends Engine {
  constructor() { super(files.address); }
  async start() {
    await this.call("load", { threaded: false, module: files.module });
    await this.call("open", { base: files.base, materials: files.materials });
    // Cura's own G-code does not say what it is for, and the queue goes by that.
    await this.call("note", true);
    return this;
  }
  /** What it says of its settings comes in the language that the app is in, if Cura or `words` has it. */
  async call(name, args) {
    const is = await super.call(name, args);
    if (name !== "describe") return is;
    const said = await files.said, of = (whose, text) => said?.get(whose) ?? text;
    for (const s of is.settings) {
      s.label = of(`${s.key} label`, s.label);
      s.about = withoutTags(of(`${s.key} description`, s.about ?? ""));
      s.options &&= s.options.map(([k, text]) => [k, of(`${s.key} option ${k}`, text)]);
    }
    is.categories = is.categories.map(([key, label]) => [key, of(`${key} label`, label)]);
    return is;
  }
}

// ----------------------------------------------------------- the machines

/** What is always different for a machine: its slicing profile, as the device keeps it. */
function profileOf(station) {
  try { const { quality = null, changes = {} } = JSON.parse(station.profile || "{}"); return { quality, changes }; } catch { return { quality: null, changes: {} }; }
}

/** Machines that the same G-code will do for. */
function groupsOf(stations) {
  const groups = new Map();
  stations.forEach((s, i) => {
    if (s.kind !== "printer" || !s.cura) return;
    const own = profileOf(s), places = s.places?.length || 1, key = JSON.stringify([s.cura, s.model, s.nozzle, s.size, s.min, s.heat, s.round, s.belt, s.area, own, places, !!s.shares]);
    if (!groups.has(key)) {
      // Some get a little past the edge of the bed, or below it: that is no room to print on.
      const far = s.round ? [2 * s.round, 2 * s.round, s.size[2]] : s.size.map((v, k) => v + Math.min(0, s.min[k]));
      const [w, d, h] = far.map((v, k) => Math.min(v, s.area?.[k] ?? v));
      groups.set(key, { cura: s.cura, model: s.model, nozzle: s.nozzle / 1000, finest: s.finest / 1000, heated: s.heat[1] > 0, hot: s.heat, own, places, shares: !!s.shares, stations: [], machine: [w, d, h],
        // On a belt how high something may be is how far the head goes up its frame, which leans over.
        size: s.belt ? [w, LONGEST, d * Math.sin(LEAN)] : [w, d, h],
        bed: s.belt ? { x: [-w / 2, w / 2], y: [0, LONGEST], z: d, belt: LEAN, round: false } : { x: [-w / 2, w / 2], y: [-d / 2, d / 2], z: h, belt: 0, round: !!s.round } });
    }
    groups.get(key).stations.push(i);
  });
  // What stands on the smallest bed stands on all of them.
  return [...groups.values()].sort((a, b) => a.size[0] * a.size[1] - b.size[0] * b.size[1]);
}

/** How a belt's frame leans, and how long something on it may be, in mm: the device takes 15 m, and what leans over is longer. */
const LEAN = Math.PI / 4, LONGEST = 10000;
/** What a belt's machine does at the end: the belt goes on, as the head may be at the top of its frame. */
const LAST = "G91\nG1 E-3 F1800 ;let go of the filament\nG1 Z10 F600 ;away from the print\nG90\nM104 S0\nM140 S0\nM84 X Y E";

/** The printer that the slicer starts from. `count`: how many filaments it is to print with, whatever Cura thinks that it can. */
function definitionOf(group, count = 1) {
  const known = printerOf(group.cura), own = group.bed.belt && !known?.belt ? printerOf("belt_base") : known;
  while (own?.trains.length < count) own.trains.push({ ...own.trains[0], extruder_nr: { ...own.trains[0].extruder_nr, default_value: own.trains.length } });
  return JSON.stringify(own);
}

/** What the machine settles, whatever a person changes. */
const fixed = (group) => ({
  machine_name: group.model, machine_width: group.machine[0], machine_depth: group.machine[1],
  ...(group.bed.round ? { machine_shape: "elliptic", machine_center_is_zero: true } : {}),
  ...(group.bed.belt ? { machine_end_gcode: LAST } : {}),
  machine_nozzle_size: group.nozzle, machine_heated_bed: group.heated,
  // Cura's printer for "any other" takes thick filament, which would come out as less than half.
  material_diameter: 1.75,
});

/** What suits a printer that Cura does not know better than Cura's own choice: a brim on everything is a nuisance. */
const usual = (group) => (group.cura === "custom" && !group.bed.belt ? { adhesion_type: "skirt" } : {});

/** So much has to go through a nozzle until the next filament is all that comes out, in mm³: as PrusaSlicer has it for a changer. */
const PURGE = 140;
/** Whether a kind of machine can print with so many filaments. With one place a person changes them. */
const takes = (g, count) => count < 2 || g.places === 1 || g.places >= count;
/** What is different with several filaments. Where one nozzle prints them all, a tower takes what is left of the one before. */
function several(g, count, layer) {
  if (count < 2) return {};
  const one = g.places === 1 || g.shares ? { machine_extruders_share_nozzle: true, machine_extruders_share_heater: true, switch_extruder_retraction_amount: 0 } : {};
  // Whoever changes it by hand has pushed out what was left.
  if (g.places === 1) return { ...one, prime_tower_enable: false };
  if (!g.shares) return { prime_tower_enable: true };
  // On a belt it lies, and is half as round.
  const size = Math.ceil(Math.sqrt((g.bed.belt ? 8 : 4) * count * PURGE / Math.PI / layer)), most = g.bed.belt ? Math.min(g.size[0] * 0.6, 2 * g.size[2]) : Math.min(g.size[0], g.size[1]) / 3;
  return { ...one, prime_tower_enable: true, prime_tower_min_volume: PURGE, prime_tower_size: Math.min(size, Math.floor(most)) };
}

/** What is changed of Cura's settings, from what counts least to what counts most. */
const changesOf = (g, want, count, layer, more) => ({ ...usual(g), ...several(g, count, layer), ...g.own.changes, ...fixed(g), ...want.given, ...want.changes, ...more });
/** With what a filament has settings for itself, if there is only the one. */
const withOwn = (want, filaments) => (filaments.length === 1 && filaments[0].own ? { ...want, given: { ...want.given, ...filaments[0].own } } : want);

/**
 * Gets the slicer ready for a kind of machine and what is printed with. `want`: `{ kind, quality, changes }`.
 * `filaments`: a list of `{ kind }`, if there are several, each with settings of its `own`. What a file says is in `want.given`.
 */
async function tune(engine, g, want, more = {}, filaments = [want]) {
  want = withOwn(want, filaments);
  const count = filaments.length, definition = (g.definitions ??= [])[count] ??= definitionOf(g, count);
  if (!definition) throw new Error("The slicer does not know this printer.");
  await engine.call("printer", definition);
  if (count > 1) await engine.call("nozzles", count);
  await engine.call("changes", fixed(g));
  let d = await engine.call("describe");
  const variant = d.variants.find(([v]) => parseFloat(v) === g.nozzle)?.[0], out = new Set(d.exclude_materials);
  for (const [nozzle, { kind }] of filaments.entries()) {
    const name = `generic_${FILAMENTS[kind] || "pla"}`;
    const material = [name, `${name}_175`, "generic_pla", "generic_pla_175"].find((id) => !out.has(id) && files.list.some((m) => m.id === id));
    await engine.call("choose", { nozzle, material: material || "", ...(variant ? { variant } : {}) });
  }
  d = await engine.call("describe");
  const quality = [want.quality, g.own.quality].find((wanted) => d.qualities.some(([q]) => q === wanted)) ?? d.choice.quality;
  await engine.call("choose", { quality });
  let layer = 0;
  if (count > 1) {
    await engine.call("changes", changesOf(g, want, 1, 0, more));
    layer = (await engine.call("describe")).settings.find((s) => s.key === "layer_height").value;
    for (const [nozzle, f] of filaments.entries()) await engine.call("nozzleChanges", { nozzle, changes: f.own ?? {} });
  }
  await engine.call("changes", changesOf(g, want, count, layer, more));
  return engine.call("describe");
}
/** How thick each quality's layers are, which says more than its name: those that a printer can do. `d`: what the slicer said last. */
async function heightsOf(engine, g, d, changed = false) {
  const heights = [];
  for (const [q, name] of d.qualities) {
    await engine.call("choose", { quality: q });
    const height = (await engine.call("describe")).settings.find((s) => s.key === "layer_height");
    heights.push({ q, name: name.replace(/ quality$/i, ""), height: height?.original !== undefined && changed ? height.original : height?.value });
  }
  return heights.filter((h, i) => h.height >= g.finest - 1e-6 && h.height <= g.nozzle * 0.81 && heights.findIndex((o) => o.height === h.height) === i).sort((a, b) => a.height - b.height);
}
/** The one whose layers are nearest to so many mm. */
const nearest = (heights, aim) => heights.reduce((a, b) => (Math.abs(b.height - aim) < Math.abs(a.height - aim) - 1e-6 ? b : a)).q;

/** Which ways a model's outline is measured, and how far from the front of a belt it begins, in mm. */
const WAYS = Array.from({ length: 72 }, (_, i) => [Math.cos(i * Math.PI / 36), Math.sin(i * Math.PI / 36)]);
const FRONT = 5;

// ---------------------------------------------------- which filament goes where

/** Says when something was painted, once the brush rests. */
class Brush extends Painter {
  stop() { super.stop(); this.stopped?.(); }
  touch(hit) { super.touch(hit); clearTimeout(this.rests); this.rests = setTimeout(() => this.painted(), 200); }
  clear() { this.wipe(this.object); this.painted(); }
}

/** Cura's buttons for a model, with one for its filaments in place of Cura's own ways to paint. */
class Buttons extends Tools {
  // What gets the filament that is chosen: `all` of it, the `part` that is tapped or what the `brush` touches; and for the
  // latter two, which that is.
  way = "all"; dips = 0;
  /** `filaments`: `{ list(), index(kind, colour), of(o), set(o, k), parts(o) }`. */
  constructor(what) { super(what); this.filaments = what.filaments; }
  show(which) { super.show(which); this.open = which && this.view.selected ? which : null; this.shown?.(this.open); }
  _paint(o) {
    const p = this.painter, { list, index, of, set, parts } = this.filaments, now = this.way === "all" ? of(o) : this.dips;
    const again = () => { if (isOpen(o, this)) $("tool-panel").replaceChildren(...this._paint(o)); };
    const pressed = (b, on) => { b.setAttribute("aria-pressed", !!on); return b; };
    const row = el("div", { class: "kinds", role: "group", ariaLabel: "Filament" }, ...list().map((f) => pressed(el("button", {
      class: "colour", style: `background:${f.colour}`, ariaLabel: f.name, title: f.name,
      onclick: () => {
        const k = index(f.kind, f.colour);
        if (k === undefined) return;
        this.across = row.scrollLeft;
        if (this.way === "all") set(o, k); else { this.dips = k; if (this.way === "brush") p.set("filament", k + 1); }
        again();
      },
    }), f.k === now)));
    const way = (name, to) => pressed(el("button", {
      onclick: () => {
        if (this.way === to) return;
        const from = this.way;
        this.way = to;
        if (to !== "brush") p.stop();
        // The first that would be seen.
        if (to !== "all" && from === "all") { const other = list().find((f) => f.k !== of(o)); this.dips = index(other.kind, other.colour) ?? 0; }
        again();
      },
    }, name), this.way === to);
    requestAnimationFrame(() => { row.scrollLeft = this.across ?? 0; });
    const out = [row, el("div", { class: "kinds ways", role: "group", ariaLabel: "Where" }, way("All of it", "all"), parts(o) > 1 ? way("Parts", "part") : null, way("Brush", "brush"))];
    if (this.way === "part") return [...out, el("p", { class: "small muted" }, "Tap a part to give it this one")];
    if (this.way !== "brush") return out;
    p.set("filament", this.dips + 1);
    if (p.object !== o) p.start(o).catch((e) => { toast(e.message); this.way = "all"; again(); });
    const size = el("input", { type: "range", min: 1, max: 30, step: 1, value: p.size, ariaLabel: "How wide the brush is", oninput: () => { p.size = Number(size.value); wide.textContent = `${p.size} mm`; } });
    const wide = el("output", { class: "figures small" }, `${p.size} mm`);
    return [...out, el("div", { class: "brush" }, size, wide, el("button", { class: "quiet small", onclick: () => p.clear() }, "Clear"))];
  }
}
const isOpen = (o, tools) => tools.view.selected === o && !$("tool-panel").hidden;

/** Lines in the layer view are of the colour of their filament, for which these kinds of Cura's lines stand in. */
const STANDS = [1, 2, 3, 6, 7, 10, 5], AS_CURA = Object.fromEntries(STANDS.map((k) => [k, LINES[k]]));
/**
 * Has a path say which filament each of its lines is of, in place of what it is for. Only the G-code says so: the moves
 * of both go side by side. `seen`: where in the path a place of the machine is. Also gives how often the filament changes.
 */
function dye(path, gcode, seen) {
  const bits = new Uint32Array(path.buffer, path.byteOffset, path.length), points = path.length / 4, machine = [NaN, NaN, NaN];
  let at = [NaN, NaN];
  let k = 0, tool = 0, changes = -1;
  const near = (i) => Math.abs(path[4 * i] - at[0]) < 0.004 && Math.abs(path[4 * i + 1] - at[1]) < 0.004;
  const give = (to) => { for (; k < to; k += 1) { const kind = bits[4 * k + 3] & 255; if (kind && kind !== 8 && kind !== 9) bits[4 * k + 3] = bits[4 * k + 3] & ~255 | STANDS[tool % STANDS.length]; } };
  const word = (from, to) => { let v = ""; for (let i = from; i < to && gcode[i] > 32; i += 1) v += String.fromCharCode(gcode[i]); return Number(v); };
  for (let from = 0; from < gcode.length;) {
    let to = gcode.indexOf(10, from);
    if (to < 0) to = gcode.length;
    const first = gcode[from];
    if (first === 84) { // T
      const next = word(from + 1, to);
      if (Number.isInteger(next)) { if (changes < 0 || next !== tool) changes += 1; tool = next; }
    } else if (first === 71 && gcode[from + 2] === 32 && (gcode[from + 1] === 48 || gcode[from + 1] === 49)) { // G0 and G1
      let moves = false;
      for (let i = from + 3; i < to; i += 1) {
        if (gcode[i] === 59) break;
        if (gcode[i - 1] === 32 && gcode[i] >= 88 && gcode[i] <= 90) { machine[gcode[i] - 88] = word(i + 1, to); moves = true; }
      }
      if (moves) at = seen(...machine);
      // Some of either have nothing beside them in the other.
      if (moves) for (let i = k; i < Math.min(k + 6, points); i += 1) if (near(i)) { give(i + 1); break; }
    }
    from = to + 1;
  }
  give(points);
  return Math.max(changes, 0);
}

/**
 * Cura chooses the first filament before anything else. A changer would have to pull it in with a cold nozzle, and
 * maybe go somewhere before it knows where it is. So that comes once it is hot and has homed, or right before the first of
 * it is needed. Changes the bytes that it is given.
 */
function chooseLater(gcode) {
  const lines = new TextDecoder().decode(gcode.subarray(0, 1 << 14)).split("\n"), from = lines.findIndex((l) => /^T\d+$/.test(l));
  if (from < 0) return;
  let homed = false, hot = false, to = from + 1;
  for (; to < lines.length - 1; to += 1) {
    if ((homed && hot) || /^G[01] .*E/.test(lines[to]) || lines[to].startsWith(";LAYER:")) break;
    homed ||= /^G28\b/.test(lines[to]);
    hot ||= /^M109\b/.test(lines[to]);
  }
  const text = lines.slice(from, to), start = lines.slice(0, from).join("\n").length + (from ? 1 : 0);
  gcode.set(new TextEncoder().encode([...text.slice(1), text[0]].join("\n")), start);
}

// ------------------------------------------------------------- the screen

/**
 * Opens the screen with some models.
 * `host`: `pack(said)` gives the slicer in pieces, `machines()` tells what there is
 * to print on, `send(name, bytes, said, machines)` puts G-code on the device and gives its number,
 * `queue(package)` adds to the queue, and `closed()` hears that it is over.
 * Answers with `{ add(files), close() }`.
 */
function prepare(host) {
  const root = el("div", { id: "prepare" });
  root.innerHTML = PAGE;
  document.body.append(root);

  let stage = "loading", loaded = 0, trouble = "", since = 0, sent = 0, over = false;
  let engine = null, view, scene, tools, settings, core;
  let groups = groupsOf(host.machines()), group = groups[0], only = null; // `only`: one machine, by its number
  let about = null, heights = [], results = [], left = [], copies = 1; // `left`: kinds of machine that cannot, and why.
  const want = { kind: "PLA", colour: "", quality: null, changes: {} };
  // What is printed with: `want`, and what else somebody has chosen for a model, or a part of one. A model's `nozzle`,
  // and the paint on it, say which.
  const filaments = [want];
  // Our number -> `{ name, parts, files }`, with `files` if it was made out of several. A part is `{ name, file, data,
  // triangles, id, filament, role, picture }`: what the engine is given and its number there, the number of a filament or
  // null for that of the model on the bed, and what is painted on it (`parts.js`).
  // A part may have settings that its file has for it, in `given`, and may be there for these alone, if it is `only` that.
  const models = new Map();
  // What the files that were opened say of settings: `given3mf`, with `on` for each row that is used.
  let givens = [], forOne = null;
  // Where somebody has the print wait: `{ z, note, on }`, with how high it is then, and the numbers of the models that it is for.
  let pauses = [];
  let nextModel = 1;
  let plates = [[]], plate = 0;

  const printers = () => host.machines().filter((s) => s.kind === "printer");
  // What somebody has just put on is the likeliest to be wanted.
  const loadedIn = (s) => (s.places ? s.places.map((p) => p.loaded) : [s.loaded]).filter((l) => l && FILAMENTS[l.kind]);
  const on = printers().filter((s) => s.cura && loadedIn(s).length);
  const idle = on.find((s) => s.idle) || on[0];
  if (idle) want.kind = loadedIn(idle)[0].kind;

  // One thing after the other, each seeing what the one before did.
  let turn = Promise.resolve();
  const inTurn = (f) => (turn = turn.then(f).catch((e) => { if (!over && e.message !== "Stopped.") say(e.message); }));
  const say = (text) => { trouble = text || ""; draw(); };

  // ---- the slicer and its settings

  async function ready() {
    if (!files) {
      let got = 0;
      files = await fetchAll(host.pack((all, some) => { got += some; loaded = got / all; bar(); }));
    }
    if (engine && !engine.dead) return engine;
    engine = await new Slicer().start();
    for (const { parts, melted } of models.values()) { melted.clear(); for (const p of parts) await load(p); }
    if (group) await setUp(group);
    return engine;
  }
  const setUp = (g, more, some = usedOn(everything())) => tune(engine, g, want, more, takes(g, some.length) && some.length ? some.map((k) => filaments[k]) : [want]);
  async function describe(whole = false) {
    await ready();
    const inUse = new Set([...models.values()].map((m) => m.from));
    givens = givens.filter((g) => inUse.has(g));
    apply(false);
    about = await setUp(group);
    if (whole || !heights.length) {
      const before = heights.find((h) => h.q === want.quality)?.height;
      heights = await heightsOf(engine, group, about, "layer_height" in want.changes);
      if (!heights.some((h) => h.q === want.quality)) {
        // As thick as before on another printer. At first the usual one, or the nearest that this printer does.
        want.quality = !before && heights.some((h) => h.q === group.own.quality) ? group.own.quality : heights.length ? nearest(heights, before ?? group.nozzle / 2) : about.choice.quality;
      }
      about = await setUp(group);
    }
    if (givens.length) {
      await compare();
      apply(true);
      about = await setUp(group);
      for (const row of rowsOf().filter((x) => x.part)) judge(row, about.settings);
    }
    // What the machine settles is not a person's change.
    for (const s of about.settings) if (!(s.key in want.changes)) delete s.original;
    settings.show(about);
    marks();
    if ($("given").open) showGiven();
    view.bed = group.bed;
    view.steep = Math.sin((value("support_angle") ?? 50) * Math.PI / 180) + 0.001;
    dress();
    draw();
  }

  // ---- what files say of settings

  /** Shows on the models what counts of what is painted there. */
  function marks() { const bits = givens.reduce((n, g) => n | marked(g), 0); if (!view.brush) view.marks = (bits & 3 ? 1 : 0) | (bits & 12 ? 2 : 0); }
  const rowsOf = () => givens.flatMap((g) => g.rows);
  /** Which of the marks on a file's models count, as bits of a dot. */
  const marked = (from) => (from?.rows ?? []).reduce((bits, r) => bits | (MARKED[r.is] && r.on ? MARKED[r.is][0] : 0), 0);
  const heldRows = () => rowsOf().filter((r) => r.is === "held");
  const isActive = (row) => row.on && !row.why && (row.part || !Object.keys(row.sets).some((key) => key in want.changes));
  const setsOf = (rows) => Object.assign({}, ...rows.filter(isActive).map((r) => r.sets));
  /** Has the slicer go by those that are on, or by none. */
  function apply(yes) {
    const all = yes ? rowsOf().filter((r) => !r.part) : [];
    want.given = setsOf(all.filter((r) => r.filament === undefined));
    filaments.forEach((f, k) => { f.own = setsOf(all.filter((r) => r.filament === k)); });
  }
  /** Finds out of a row whether it can be used on this printer, and what it would be without. */
  function judge(row, list) {
    if (row.is) {
      // Of these there is nothing without the file.
      row.why = group.bed.belt && (row.is === "layers" || row.is === "pause") ? "A belt's layers lie at a slant" : "";
      Object.assign(row, { same: false, theirs: row.says, yours: "" });
      return;
    }
    const defs = Object.keys(row.sets).map((key) => list.find((s) => s.key === key)), [first] = defs;
    row.why = "";
    if (defs.some((s) => !s || s.idle || s.category === "machine_settings")) { row.why = "This slicer has no such setting"; row.name ||= inWords(Object.keys(row.sets)[0]); return; }
    row.name ||= first.label;
    row.group ||= isOfThePart(first) ? "part" : "machine";
    if (row.on === undefined) row.on = row.group === "part" && row.isFirst;
    for (const s of defs) { const v = asOf(s, row.sets[s.key]); if (v === undefined) row.why = "Your printer or Cura cannot have it like that"; else row.sets[s.key] = v; }
    if (row.part && defs.some((s) => !forOne.has(s.key))) row.why = "Cura has it for all of a print or not at all";
    const { layer_height: layer } = row.sets;
    if (layer && (layer > group.nozzle * 0.81 || layer < group.finest - 1e-6)) row.why = layer > group.nozzle ? "Too thick for your nozzle" : layer > group.nozzle * 0.81 ? "Too thick for your nozzle" : "Thinner than your printer can";
    row.same = defs.every((s) => isSame(row.sets[s.key], s.value));
    const shown = (row.say ?? [first.key]).map((key) => defs.find((s) => s.key === key));
    row.theirs = shown.map((s) => inShort(s, row.sets[s.key])).join(", ");
    row.yours = inShort(shown[0], shown[0].value);
  }
  /** Compares what the files say with what would be used without them. */
  async function compare() {
    forOne ??= new Set((await engine.call("describe", { object: { nozzle: 0, own: {} } })).settings.map((s) => s.key));
    const used = usedOn(everything()), several = used.length > 1 && takes(group, used.length), each = [];
    for (const row of rowsOf().filter((x) => !x.part)) {
      if (row.is) { judge(row); continue; }
      const nozzle = row.filament === undefined ? -1 : several ? used.indexOf(row.filament) : 0;
      judge(row, several && nozzle >= 0 ? each[nozzle] ??= (await engine.call("describe", { nozzle })).settings : about.settings);
      // A filament that nothing is printed with any more.
      if (row.filament !== undefined && !used.includes(row.filament)) row.same = true;
    }
  }
  const differ = (g) => g.rows.filter((r) => !r.same && !r.why), cannot = (g) => [...g.none, ...g.rows.filter((r) => r.why && !r.same).map((r) => ({ name: r.part ? `${r.name}, in ${r.part}` : r.name, why: r.why }))];
  /** Turns some of them on or off. */
  const use = (rows, yes) => inTurn(async () => {
    for (const row of rows) {
      row.on = yes;
      if (!yes || row.part) continue;
      // It counts instead of what somebody has set, and of what another file says.
      for (const key of Object.keys(row.sets)) delete want.changes[key];
      for (const other of row.is ? [] : rowsOf()) if (other !== row && !other.part && !rows.includes(other) && other.filament === row.filament && Object.keys(other.sets).some((key) => key in row.sets && key !== "acceleration_enabled")) other.on = false;
    }
    edit();
    await describe();
  });
  function givenLine() {
    if (!givens.length) return null;
    const used = givens.flatMap(differ).filter(isActive).length, left = givens.reduce((n, g) => n + differ(g).filter((r) => !isActive(r)).length + cannot(g).length + (g.code ? 1 : 0), 0);
    if (!used && !left) return null;
    return el("button", { class: "from", onclick: () => { $("given").showModal(); showGiven(); } }, `From the file${givens.length > 1 ? "s" : ""}: ${used || "no"} setting${used === 1 ? "" : "s"} used${left ? `, ${left} left out` : ""}`);
  }
  function showGiven() {
    const list = $("given-list"), at = list.scrollTop, names = (g) => (g.filament === undefined ? "" : usesSeveral() ? nameOf({ kind: filaments[g.filament].kind, colour: g.filament ? filaments[g.filament].colour : colour() }) : g.kind);
    const box = (label, on, act) => el("input", { type: "checkbox", role: "switch", ariaLabel: label, checked: on, onchange: (e) => act(e.target.checked) });
    const heading = (title, rows, note) => [el("div", { class: "row part" }, el("h4", { class: "grow" }, title), box(`All: ${title}`, rows.every(isActive), (yes) => use(rows, yes))), note ? el("p", { class: "small muted" }, note) : null];
    const line = (r) => {
      const whose = r.part ?? r.of ?? (names(r) || (r.plastic ? r.kind : "")), name = whose ? `${r.name}, ${r.part ?? r.of ? whose : `for ${whose}`}` : r.name;
      return el("label", { class: "row said" }, el("span", { class: "grow" }, el("span", {}, r.name), whose ? el("span", { class: "muted" }, ` ${r.part ?? r.of ? "in" : "for"} ${whose}`) : null, el("span", { class: "small muted figures" }, r.yours ? `${r.theirs}, yours ${r.yours}` : r.theirs)), box(name, isActive(r), (yes) => use([r], yes)));
    };
    const who = only === null ? takers().flatMap((g) => g.stations).map((i) => host.machines()[i].name) : [];
    list.replaceChildren(...givens.flatMap((g) => {
      const rows = differ(g), part = rows.filter((r) => r.group === "part"), machine = rows.filter((r) => r.group === "machine"), out = cannot(g);
      return [
        givens.length > 1 ? el("h3", {}, g.name) : null,
        ...(part.length ? heading("About the part", part, g.isFirst || part.every((r) => r.is) ? null : "What counts for everything on the bed is off.") : []), ...part.map(line),
        ...(machine.length ? heading("About the printer and filament", machine, `Made for ${g.printer ? `“${g.printer}”` : "another printer"}, so they may not suit yours.${who.length > 1 && machine.some(isActive) ? ` They count for whichever printer takes it: ${who.slice(0, -1).join(", ")} or ${who.at(-1)}.` : ""}`) : []), ...machine.map(line),
        ...(out.length || g.code ? [el("div", { class: "row part" }, el("h4", {}, "Cannot be used here"))] : []),
        ...out.map((n) => el("div", { class: "said" }, el("div", {}, n.name), el("div", { class: "small muted" }, n.why))),
        g.code ? el("div", { class: "said" }, el("div", {}, "Start, end and other G-code"), el("div", { class: "small muted" }, "These are commands for that printer. They can move the head anywhere and get around your printer's limits. To print with them, add G-code from the other program.")) : null,
      ].filter(Boolean);
    }));
    list.scrollTop = at;
  }

  const value = (key) => about?.settings.find((s) => s.key === key)?.value;
  const there = (kind) => printers().flatMap(loadedIn).find((l) => l.kind === kind && l.colour)?.colour;
  const colour = () => want.colour || there(want.kind) || "#d9a441";
  /** Shows everything in its colour. */
  function dress() { view.color = colour(); view.colors = filaments.map((f, k) => (k ? f.colour : view.color)); view.draw(); }
  const called = (hex) => { const name = host.colour(hex); return name === hex ? COLOURS[hex] ?? "" : name; };
  const nameOf = (f) => [called(f.colour), f.kind].filter(Boolean).join(" ");

  // ---- several filaments

  /** Which filaments some models are printed with, by their number. */
  function usedOn(objects) {
    const used = new Set();
    for (const o of objects) {
      const { parts } = models.get(o.model), picture = view.models.get(o.model)?.picture;
      if (parts.some((p) => p.filament === null)) used.add(o.nozzle);
      for (const p of parts) if (p.role && !p.only && p.filament !== null) used.add(p.filament);
      if (!picture) continue;
      if (picture.known !== picture.state || !picture.has) {
        picture.has = new Set(picture.data);
        picture.known = picture.state;
      }
      for (const dot of picture.has) if (dot >> 4) used.add((dot >> 4) - 1);
    }
    return [...used].sort((a, b) => a - b);
  }

  // ---- things of several parts

  /** Has the engine take a part, painted as it is. */
  async function load(p) {
    const plain = await engine.call("add", { name: p.file, data: p.data.slice(0) });
    p.id = plain.id;
    if (!p.picture) { p.triangles ??= plain.triangles; return; }
    p.id = (await engine.call("paintable", plain.id)).id;
    await engine.call("remove", plain.id);
  }
  const seen = (model) => model.parts.filter((p) => !p.role);
  /** What the view shows of a model: all of its parts in one, with a picture of which filament is where. */
  function present(key) {
    const parts = seen(models.get(key)), one = parts.length === 1 && parts[0].filament === null && !parts[0].picture;
    const picture = one ? undefined : pictureOf(parts, view.gl.getParameter(view.gl.MAX_TEXTURE_SIZE));
    // It counts how often it was painted on.
    if (picture) picture.state = 1;
    if (picture === null) throw new Error("It is too large to be painted.");
    if (view.models.has(key)) view.removeModel(key);
    view.addModel(key, parts.length === 1 ? parts[0].triangles : joined(parts.map((p) => p.triangles)), picture);
  }
  /** Keeps what is on that picture with the parts. */
  function remember(key) {
    const { picture } = view.models.get(key);
    if (picture) for (const p of seen(models.get(key))) {
      const dots = dotsOf(p, picture);
      if (p.picture) p.picture.data = dots; else p.filament = dots[0] ? (dots[0] >> 4) - 1 : null;
    }
  }
  function enter(name, parts, more = {}) { const key = nextModel++; models.set(key, { name, parts, melted: new Map(), ...more }); return key; }
  async function forget(key) {
    const { parts, melted } = models.get(key);
    models.delete(key);
    view.removeModel(key);
    for (const id of [...parts.map((p) => p.id), ...melted.values()]) await engine.call("remove", id);
  }
  /** Gives a model that is about to change parts of its own, if there is another one like it. */
  async function part(o) {
    if (!everything().some((p) => p !== o && p.model === o.model)) return;
    const was = models.get(o.model);
    remember(o.model);
    const parts = was.parts.map((p) => ({ ...p, picture: p.picture && { ...p.picture, data: p.picture.data.slice() } }));
    for (const p of parts) await load(p);
    const key = enter(was.name, parts, { files: was.files, from: was.from, rows: was.rows });
    for (const p of pauses) if (p.on.has(o.model)) p.on.add(key);
    present(key);
    o.model = key;
  }
  /** Makes a part one that can be painted. `paint`: what its file says, by the number of a triangle, with numbers of filaments. */
  async function primed(p, paint, marks = {}) {
    const from = paint?.size || marks.held?.size || marks.seamed?.size ? shortened(p.triangles) : null;
    if (from) p.data = stlOf(from.triangles);
    if (from) p.file = "part.stl";
    const plain = await engine.call("add", { name: p.file, data: p.data.slice(0) }), { id, triangles, ...picture } = await engine.call("paintable", plain.id), base = dotOf(p.filament);
    for (const old of [plain.id, p.id]) if (old !== undefined) await engine.call("remove", old);
    picture.data = new Uint8Array(picture.width * picture.height).fill(base);
    if (paint?.size) paintIn({ triangles, ...picture }, from, paint, (k) => (k < 0 ? base : dotOf(k)), 240, picture.data);
    for (const [kind, [mask, dots]] of Object.entries(MARKED)) if (marks[kind]?.size) paintIn({ triangles, ...picture }, from, marks[kind], dots, mask, picture.data);
    Object.assign(p, { id, triangles, picture });
  }
  const paintable = (o) => new Promise((ok, no) => inTurn(async () => {
    try {
      await part(o);
      const all = seen(models.get(o.model)), bare = all.filter((p) => !p.picture);
      if (bare.length) {
        remember(o.model);
        for (const p of bare) await primed(p);
        present(o.model);
      }
      ok();
    } catch (e) { no(e); }
  }));
  /** Gives some parts of a model a filament, and takes off what is painted there. */
  const fill = (o, k, which) => inTurn(async () => {
    if (!which && models.get(o.model).parts.every((p) => p.filament === null)) { o.nozzle = k; return; }
    await part(o);
    const { parts } = models.get(o.model), { picture } = view.models.get(o.model);
    parts.forEach((p, i) => {
      if (which && !which(p.role ? -1 : i)) return;
      p.filament = k;
      if (p.role) return;
      fillIn(picture, p.spot, dotOf(k));
    });
    picture.state += 1;
    view.showPicture(o.model);
  });
  /** Takes off what is painted on a model, so that each part is of its own filament again. */
  function wipe(o) {
    const { picture } = view.models.get(o.model);
    for (const { spot, filament } of seen(models.get(o.model))) fillIn(picture, spot, dotOf(filament));
    picture.state += 1;
    view.showPicture(o.model);
  }
  /** Which part of a model is at a spot on it: the one of the triangle that is closest. */
  function partAt(o, at) {
    const s = o.scale[0] ** 2, d = at.map((v, i) => v - o.at[i]), p = [0, 1, 2].map((c) => (o.turn[c] * d[0] + o.turn[3 + c] * d[1] + o.turn[6 + c] * d[2]) / s), { parts } = models.get(o.model);
    let best = -1, least = Infinity;
    parts.forEach(({ role, triangles: t }, i) => {
      if (role) return;
      for (let k = 0; k < t.length; k += 9) {
        const [a, b, c] = [0, 3, 6].map((j) => [t[k + j] - p[0], t[k + j + 1] - p[1], t[k + j + 2] - p[2]]), n = cross(sub(b, a), sub(c, a)), long = hypot(...n);
        if (!long) continue;
        // How far off its plane, and how far beyond its sides.
        const out = Math.max(0, ...[[a, b], [b, c], [c, a]].map(([x, y]) => { const m = cross(n, sub(y, x)), l = hypot(...m); return l ? (m[0] * x[0] + m[1] * x[1] + m[2] * x[2]) / l : 0; }));
        const far = Math.abs((n[0] * a[0] + n[1] * a[1] + n[2] * a[2]) / long) + out;
        if (far < least) { least = far; best = i; }
      }
    });
    return best;
  }
  /** What the engine is to print of a model, those first that have what others have too: the last in a file counts. */
  async function piecesOfModel(o, set) {
    const model = models.get(o.model), out = [], alike = new Map();
    remember(o.model);
    for (const [i, p] of model.parts.entries()) {
      const f = p.filament ?? o.nozzle, own = setsOf(p.given ?? []);
      if (p.only) {
        // It is of the filament of what it lies in. Where it changes nothing but infill, the walls go through it.
        const box = (p.box ??= boxOf(p.triangles)), lies = model.parts.find((x) => !x.role && [0, 1, 2].every((k) => (x.box ??= boxOf(x.triangles))[0][k] < box[1][k] && box[0][k] < x.box[1][k]));
        const inside = p.role === "fill" || Object.keys(own).every((key) => /^infill_/.test(key));
        if (lies && Object.keys(own).length) out.push({ last: -1 - i, id: p.id, nozzle: Math.max(0, set.indexOf(lies.filament ?? o.nozzle)), role: inside ? "fill" : p.role, own: inside ? { wall_line_count: 0, top_layers: 0, bottom_layers: 0, ...own } : own });
        continue;
      }
      if (p.role) { out.push({ last: -1 - i, id: p.id, nozzle: Math.max(0, set.indexOf(f)), role: p.role, own }); continue; }
      const rest = marked(model.from);
      if (p.picture && (set.length > 1 || rest)) {
        // Of the filaments only those of this bed have a number there.
        const own = dotOf(p.filament), data = p.picture.data.map((dot) => dot & rest | (dot >> 4 && (dot & 240) !== own ? (set.indexOf((dot >> 4) - 1) + 1) << 4 : 0));
        await engine.call("picture", { id: p.id, data });
        // One that is painted over as a whole would print nothing of its own.
        if (data.some(Boolean)) { out.push({ last: i, id: p.id, nozzle: Math.max(0, set.indexOf(f)), own }); continue; }
      }
      const kind = JSON.stringify([f, own]);
      if (!alike.has(kind)) alike.set(kind, { f, own, list: [] });
      alike.get(kind).list.push(i);
    }
    // What is of the same filament, with the same settings, is one, without walls where parts of it meet.
    for (const { f, own, list } of alike.values()) {
      let { id } = model.parts[list[0]];
      if (list.length > 1) {
        const key = list.join();
        if (!model.melted.has(key)) model.melted.set(key, (await engine.call("add", { name: "parts.stl", data: stlOf(joined(list.map((i) => model.parts[i].triangles))) })).id);
        id = model.melted.get(key);
      }
      out.push({ last: list.at(-1), id, nozzle: Math.max(0, set.indexOf(f)), own });
    }
    return out.sort((a, b) => b.last - a.last).map(({ id, nozzle, role, own }) => ({ model: id, place: [...o.turn, ...o.at], nozzle, own, name: o.name, ...(role ? { role } : {}) }));
  }

  /** Colours that are easy to tell from those that are there: loaded ones first. */
  function another(taken) {
    const far = (a, b) => hypot(...[1, 3, 5].map((i) => parseInt(a.slice(i, i + 2), 16) - parseInt(b.slice(i, i + 2), 16)));
    const good = (f) => taken.every((t) => far(t.colour, f.colour) > 60);
    return printers().flatMap(loadedIn).filter((f) => f.colour).find(good) ?? Object.keys(COLOURS).map((hex) => ({ kind: want.kind, colour: hex })).find(good) ?? { kind: want.kind, colour: "#8d9299" };
  }
  /**
   * Has the filaments of a file among ours: which of ours is each of its. With more than there can be, the nearest is taken for
   * those that there is the least of.
   */
  function takeOver(list, isFirst) {
    const used = list.map((f, i) => ({ ...f, i })).filter((f) => f.area > 0).sort((a, b) => b.area - a.area), of = new Map(list.map((_, i) => [i, 0]));
    if (used.length < 2 || !severalCan()) return { of, none: true };
    const parts = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)), room = 8 - (isFirst ? 0 : usedOn(everything()).length), kept = [];
    for (const f of used) {
      const kind = FILAMENTS[f.kind] ? f.kind : want.kind;
      if (kept.length < room) {
        const own = f.colour ? { kind, colour: f.colour } : another(kept);
        if (isFirst && !kept.length) Object.assign(want, own);
        const k = indexOf(own.kind, own.colour, kept.map((o) => o.k));
        if (k !== undefined) { kept.push({ ...own, k }); of.set(f.i, k); continue; }
      }
      const near = f.colour ? kept.map((o) => ({ k: o.k, far: hypot(...parts(o.colour).map((v, i) => v - parts(f.colour)[i])) })).sort((a, b) => a.far - b.far)[0] : null;
      of.set(f.i, near?.k ?? 0);
    }
    if (used.length > kept.length) toast(`It has ${used.length} colours: the nearest of ${kept.length} are used`);
    return { of };
  }
  /** Makes one thing out of some models on the bed, where each is as in its file. Every model after the first gets a filament of its own. */
  function join(list) {
    const [first] = list, taken = [], parts = [], from = list.map((o) => models.get(o.model).from).find(Boolean), rows = list.flatMap((o) => models.get(o.model).rows ?? []);
    for (const o of list) {
      const model = models.get(o.model);
      remember(o.model);
      if (severalCan() && taken.length && !usedOn([o]).some((k) => k)) { const next = another(taken); o.nozzle = indexOf(next.kind, next.colour, taken.map((t) => t.k)) ?? 0; }
      for (const k of usedOn([o])) taken.push({ k, kind: filaments[k].kind, colour: k ? filaments[k].colour : colour() });
      for (const p of model.parts) {
        const own = { ...p, name: p.name || model.name, filament: p.filament ?? o.nozzle };
        if (own.picture) own.picture = { ...own.picture, data: own.picture.data.map((dot) => (dot >> 4 ? dot : dot | dotOf(own.filament))) };
        parts.push(own);
      }
      models.delete(o.model);
      view.removeModel(o.model);
      for (const p of plates) if (p.includes(o)) p.splice(p.indexOf(o), 1);
    }
    if (usedOn(everything()).length || taken.length > 1) want.colour ||= there(want.kind) || "";
    const key = enter(list.map((o) => o.name).join(" and "), parts, { files: true, from, rows });
    present(key);
    scene.objects = view.objects = plates[plate] ?? (plates[plate] = []);
    const o = scene.add(key, list.length > 2 ? `${first.name} and ${list.length - 1} more` : `${first.name} and ${list[1].name}`, first);
    dress();
    return o;
  }
  /** Makes models of the files that one was made of again. */
  function apart(o) {
    const model = models.get(o.model);
    remember(o.model);
    for (const p of plates) if (p.includes(o)) { p.splice(p.indexOf(o), 1); scene.objects = view.objects = p; }
    for (const p of model.parts.filter((x) => !x.role)) {
      const own = dotOf(p.filament), one = { ...p, filament: null, picture: p.picture && { ...p.picture, data: p.picture.data.map((dot) => ((dot & 240) === own ? dot & REST : dot)) } }, key = enter(p.name, [one], { from: model.from });
      present(key);
      scene.add(key, p.name, { ...o, nozzle: p.filament ?? o.nozzle });
    }
    models.delete(o.model);
    view.removeModel(o.model);
  }
  /** The models that are in reach of each other in their files, so that they could be meant to be one thing. */
  function near() {
    const list = everything().filter((o, i, all) => all.findIndex((p) => p.model === o.model) === i);
    if (list.length < 2 || list.length > 30 || list.some((o) => models.get(o.model).files)) return [];
    const boxes = list.map((o) => boxOf(view.models.get(o.model).triangles)), found = [0];
    for (let i = 0; i < found.length; i += 1) list.forEach((_, j) => { if (!found.includes(j) && meets(boxes[found[i]], boxes[j])) found.push(j); });
    return found.length === list.length ? list : [];
  }
  const usesSeveral = () => usedOn(everything()).length > 1;
  /** Whether a printer here could: the app has to say how many places a printer has, which it does since 1.5. */
  const severalCan = () => host.has(1, 5);
  /** The number of a filament, which is a new one if it is not there yet. */
  function indexOf(kind, hex, held = []) {
    const known = filaments.findIndex((f, k) => f.kind === kind && (k ? f.colour : colour()) === hex);
    if (known >= 0) return known;
    const used = [...usedOn(everything()), ...held], free = filaments.findIndex((_, k) => k && !used.includes(k));
    if (free < 0 && filaments.length > 7) return void toast("Eight filaments are the most");
    const made = { kind, colour: hex };
    if (free > 0) filaments[free] = made;
    const k = free > 0 ? free : filaments.push(made) - 1;
    dress();
    return k;
  }
  /** What there is to choose from: what is loaded first, then what is used, then what could be loaded. */
  function choosable() {
    const all = [...printers().flatMap(loadedIn).filter((l) => l.colour), ...filaments.map((f, k) => ({ kind: f.kind, colour: k ? f.colour : colour() })), ...Object.keys(COLOURS).map((hex) => ({ kind: want.kind, colour: hex }))], seen = new Set();
    return all.filter((f) => { const key = `${f.kind} ${f.colour}`; return !seen.has(key) && seen.add(key); })
      .map(({ kind, colour: hex }) => { const k = filaments.findIndex((f, i) => f.kind === kind && (i ? f.colour : colour()) === hex); return { kind, colour: hex, k, name: nameOf({ kind, colour: hex }) }; });
  }
  /** After something is printed with another filament than before. */
  function mixed() {
    const all = everything(), used = usedOn(all);
    // Beside another it matters which one the first is.
    if (used.length > 1) want.colour ||= there(want.kind) || "";
    else if (used[0] > 0) {
      const { kind, colour: hex } = filaments[used[0]];
      Object.assign(want, { kind, colour: hex });
      // The other one is not used any more.
      for (const o of all) o.nozzle = 0;
      for (const [key, { parts }] of models) {
        const { picture } = view.models.get(key);
        for (const p of parts) if (p.filament !== null) p.filament = 0;
        if (picture) { picture.data = picture.data.map((dot) => dot & REST | (dot >> 4 ? dotOf(0) : 0)); picture.state += 1; view.showPicture(key); }
      }
    }
    dress();
    trouble = "";
    inTurn(async () => { edit(); await chooseGroup(); await describe(); });
  }
  /** How wide the tower is that cleans a machine's nozzle, or 0 without one. */
  function towerOn(g, count) {
    if (count < 2) return 0;
    const all = changesOf(g, want, count, (about && value("layer_height")) || g.nozzle / 2, {});
    return all.prime_tower_enable ? Number(all.prime_tower_size ?? 20) : 0;
  }
  /** How far ahead of the models it begins on a belt, until it is as wide as it has to be. */
  const leadOf = (g, wide) => (g.bed.belt && wide ? wide / 2 / Math.sin(LEAN) + 2 : 0);
  /** Where that tower goes, beside the models: its middle, or nothing if there is no room. On a belt it is as long as they are. */
  function towerAt(g, objects, wide) {
    const s = wide / 2 + margin(), it = { reach: [[-s, -s, 0], [s, s, 1]] }, was = view.bed;
    if (g.bed.belt) {
      const low = [0, 1].map((k) => Math.min(...objects.map((o) => o.low[k]))), high = Math.max(...objects.map((o) => o.high[0]));
      return low[1] < leadOf(g, wide) - 0.05 ? null : [high + GAP + s, low[0] - GAP - s].filter((x) => Math.abs(x) + s <= g.bed.x[1] + 0.05).map((x) => [x, low[1]])[0] ?? null;
    }
    view.bed = g.bed;
    const [x, y] = scene.room(it, objects);
    view.bed = was;
    const is = g.bed.round ? Math.hypot(x, y) + s <= g.bed.x[1] : Math.abs(x) + s <= g.bed.x[1] + 0.05 && Math.abs(y) + s <= g.bed.y[1] + 0.05;
    return is ? [x, y] : null;
  }
  const towerFor = (g, objects) => { const count = usedOn(objects).length; return towerOn(g, takes(g, count) ? count : 1); };
  /** Where the models on a belt begin. */
  const front = (g, objects) => FRONT + margin() + leadOf(g, towerFor(g, objects));
  const hasTower = (g, objects) => { const wide = towerOn(g, usedOn(objects).length); return !wide || !!towerAt(g, objects, wide); };
  const change = (key, v) => inTurn(async () => {
    if (key === null) want.changes = {}; else if (v === undefined) delete want.changes[key]; else want.changes[key] = v;
    edit();
    await describe();
  });

  // ---- models on beds

  const show = (i) => {
    plate = i;
    scene.objects = view.objects = plates[i];
    if (!plates[i].includes(view.selected)) pick(null);
  };
  /** How far what holds the models down reaches beyond them. A skirt holds nothing, and is left out where it has no room. */
  const margin = () => {
    const type = value("adhesion_type");
    return type === "brim" ? value("brim_width") : type === "raft" ? value("raft_margin") : 0;
  };
  /** Which of some models are not within reach of a kind of machine. `more`: room to leave around them. */
  const outside = (g, objects, more = margin()) => {
    const [was, before] = [view.bed, scene.objects], { x, y } = g.bed;
    view.bed = { ...g.bed, x: [x[0] + more, x[1] - more], y: [y[0] + more, y[1] - more] }; scene.objects = objects;
    const out = new Set(scene.outside());
    view.bed = was; scene.objects = before;
    // Of a round bed the corners are not there.
    if (g.bed.round) for (const o of objects) if (reach(o) + more > x[1] + 0.05) out.add(o);
    return objects.filter((o) => out.has(o));
  };
  /** How far from the middle of the bed a model goes. */
  const outlines = new Map(); // A model and how it is turned -> how far it goes each way from its own middle.
  function reach(o) {
    const key = [o.model, ...o.turn].join();
    let far = outlines.get(key);
    if (!far) {
      const t = view.models.get(o.model).triangles, m = o.turn;
      far = WAYS.map(() => -Infinity);
      for (let i = 0; i < t.length; i += 3) {
        const x = m[0] * t[i] + m[1] * t[i + 1] + m[2] * t[i + 2], y = m[3] * t[i] + m[4] * t[i + 1] + m[5] * t[i + 2];
        for (let k = 0; k < WAYS.length; k += 1) { const v = x * WAYS[k][0] + y * WAYS[k][1]; if (v > far[k]) far[k] = v; }
      }
      if (outlines.size > 60) outlines.clear();
      outlines.set(key, far);
    }
    return Math.max(...far.map((v, k) => v + o.at[0] * WAYS[k][0] + o.at[1] * WAYS[k][1]));
  }
  /** The same models where they would lie on another kind of machine: a belt's begin at its front, a bed's in the middle. */
  function placed(g, objects) {
    if (!g.bed.belt === !group.bed.belt || !objects.length) return objects;
    const low = Math.min(...objects.map((o) => o.low[1])), high = Math.max(...objects.map((o) => o.high[1])), by = g.bed.belt ? front(g, objects) - low : -(low + high) / 2;
    return objects.map((o) => { const copy = { ...o }; scene.move(copy, o.x, o.y + by); return copy; });
  }
  const holds = (g, objects) => !outside(g, placed(g, objects)).length;
  const size = (o) => [0, 1, 2].map((i) => o.reach[1][i] - o.reach[0][i]);
  const alone = (g, o) => { const more = 2 * margin(); return size(o).every((v, i) => v + (i < 2 ? more : 0) <= g.size[i] + 0.05) && (!g.bed.round || roundFits(g, o)); };
  const roundFits = (g, o) => { const copy = { ...o }; scene.move(copy, 0, 0); return reach(copy) + margin() <= g.bed.x[1] + 0.05; };
  const everything = () => plates.flat();
  /** Lays models out in rows on a kind of machine's beds, the deepest first, and moves each bed's lot to the middle. */
  function pack(g, objects) {
    // In a round bed, the largest square that there is room for.
    const [across, whole] = g.size.map((v) => (g.bed.round ? v * Math.SQRT1_2 : v) - 2 * margin() + 0.05), beds = [];
    // What cleans the nozzle stands behind them, or on a belt beside them.
    const tower = towerFor(g, objects), behind = tower && tower + 2 * margin() + GAP, [w, d] = g.bed.belt ? [across - behind, whole] : [across, whole - behind], start = g.bed.belt ? front(g, objects) : 0;
    for (const o of [...objects].sort((a, b) => size(b)[1] - size(a)[1] || size(b)[0] - size(a)[0])) {
      const [ow, od] = size(o);
      let row = beds.flatMap((b) => b.rows).find((r) => r.end + ow <= w);
      if (!row) {
        let bed = ow <= w && beds.find((b) => !b.full && b.end + od <= d);
        // What only fits by itself is alone.
        if (!bed) beds.push(bed = { rows: [], end: 0, full: ow > w });
        bed.rows.push(row = { y: bed.end, end: 0, on: [] });
        bed.end += od + GAP;
      }
      row.on.push([o, row.end + ow / 2, row.y + od / 2]);
      row.end += ow + GAP;
    }
    return beds.length ? beds.map(({ rows, end }) => rows.flatMap((r) => r.on.map(([o, x, y]) => {
      const widest = Math.max(...rows.map((q) => q.end)) - GAP;
      scene.move(o, x - (r.end - GAP) / 2 - (g.bed.belt ? Math.max(0, behind - (across - widest) / 2) : 0), g.bed.belt ? y + start : y - (end - GAP) / 2 - Math.max(0, behind - (whole - end + GAP) / 2));
      return o;
    }))) : [[]];
  }
  /** The kinds of machines that are asked: with several filaments those that need nobody to change them, if there are any. */
  function takers() {
    const all = only === null ? groups : groups.filter((g) => g.stations.includes(only)), count = Math.max(...plates.map((p) => usedOn(p).length)), can = all.filter((g) => takes(g, count));
    if (count < 2 || !can.length) return all;
    const alone = can.filter((g) => g.places > 1);
    return alone.length ? alone : can;
  }
  /**
   * The kind of machine to lay things out for: each model has to fit, on as few beds as can be, and of those the
   * smallest, as what stands on it stands on the others too.
   */
  async function chooseGroup() {
    const able = takers(), all = everything();
    const fits = (g) => all.every((o) => alone(g, o));
    if (about && able.includes(group) && fits(group) && plates.length === 1 && holds(group, plates[0])) return;
    let best = able.at(-1), fewest = Infinity;
    for (const g of able.filter(fits)) {
      const beds = pack(g, all.map((o) => ({ ...o }))).length;
      if (beds < fewest) { best = g; fewest = beds; }
      if (beds === 1) break;
    }
    if (best === group && about) return;
    if (group?.nozzle !== best.nozzle || group?.own.quality !== best.own.quality) want.quality = null;
    const other = !group?.bed.belt !== !best.bed.belt;
    group = best;
    view.bed = group.bed;
    if (all.length > 1 || other) arrange();
    await describe(true);
  }
  /** Moves what does not fit to other beds, and leaves the rest where it was put. */
  function spread() {
    for (const [i, on] of [...plates].entries()) {
      show(i);
      const out = outside(group, on).filter((o) => alone(group, o));
      if (on.length === 1 && out.length) { center(out[0]); continue; }
      if (!out.length) continue;
      plates[i] = on.filter((o) => !out.includes(o));
      for (const o of out) {
        const free = plates.some((other) => {
          scene.objects = other;
          scene.move(o, ...scene.room(o));
          other.push(o);
          if (!outside(group, other).includes(o)) return true;
          other.pop();
          return false;
        });
        if (!free) { center(o); plates.push([o]); }
      }
    }
    // Where people put things matters less than a bed that need not be emptied once more.
    if (plates.length > 1 && everything().every((o) => alone(group, o)) && pack(group, everything().map((o) => ({ ...o }))).length < plates.filter((p) => p.length).length) plates = pack(group, everything());
    settle();
  }
  function center(o) { scene.move(o, 0, group.bed.belt ? front(group, [o]) + size(o)[1] / 2 : 0); }
  function arrange() { plates = pack(group, everything()); settle(); }
  /** After things have changed beds: no empty ones, and the one with what is picked in view. */
  function settle() {
    plates = plates.filter((p) => p.length);
    if (!plates.length) plates = [[]];
    const at = plates.findIndex((p) => p.includes(view.selected));
    show(at >= 0 ? at : Math.min(plate, plates.length - 1));
  }
  async function add(list) {
    const good = [...list].filter((f) => MODEL.test(f.name));
    if (over) return;
    if (!good.length) return toast("Only models can be put here: STL, OBJ or 3MF");
    if (stage === "working") return toast("Not while it is slicing");
    const buffers = good.map((f) => f.arrayBuffer());
    inTurn(async () => {
      trouble = "";
      try { await ready(); } catch (e) { stage = "broken"; throw new Error(`The slicer could not be fetched. ${e.message}`); }
      if (stage === "loading") stage = "edit";
      edit();
      let last = null;
      const isFirst = !everything().length, single = [];
      for (const [i, file] of good.entries()) {
        const data = await buffers[i], name = file.name.replace(/\.[^.]+$/, "").replace(/_+/g, " ").trim();
        try {
          // One that cannot be read here may still be one for the engine, which looks for nothing but the solid.
          const known = /\.3mf$/i.test(file.name) && await read3mf(new Uint8Array(data)).catch(() => null);
          if (known) { last = await unpack(known, name, isFirst && !last); continue; }
          const one = { name, file: file.name, data, filament: null, role: "" };
          await load(one);
          if (!one.triangles.length) throw new Error("It has no surfaces in it.");
          const key = enter(name, [one]);
          present(key);
          last = scene.add(key, name);
          single.push(last);
        } catch (e) {
          if (engine.dead) throw new Error(`${file.name} is too much for this browser's memory.`);
          trouble = `${file.name} could not be opened. ${e.message}`;
        }
      }
      // Those that fit into each other are shown as one thing, and somebody says whether that is meant.
      const together = fitting(single);
      if (together.length) { last = join(together); stage = "fits"; }
      await chooseGroup();
      spread();
      // One model lies there to be looked at; its tools show at a tap.
      if (last && everything().length > 1) show(plates.findIndex((p) => p.includes(last)));
      view.frame();
      draw();
    });
  }
  /** How a thing's own heights are on the bed: how much of a millimetre one of the file is and where its bottom is, or nothing if it was laid on another side. */
  const upright = (o) => (Math.abs(o.turn[6]) < 1e-6 && Math.abs(o.turn[7]) < 1e-6 && o.turn[8] > 0 ? [o.turn[8], o.at[2]] : null);
  const rowsFor = (o, is) => (models.get(o.model).rows ?? []).filter((r) => r.is === is && isActive(r));
  /** Whether what a file says by the height does not go for a thing any more. */
  const isTurned = (o) => !upright(o) && (rowsFor(o, "pause").length > 0 || rowsFor(o, "layers").length > 0);
  /** Where the print of some models waits: `[{ z, note, row, own }]`, from below. */
  function waits(objects) {
    const out = new Map(), put = (z, note, more) => { const key = `${z.toFixed(2)} ${noteOf(note)}`; if (!out.has(key)) out.set(key, { z, note, ...more }); };
    for (const o of objects) { const by = upright(o); if (by) for (const row of rowsFor(o, "pause")) put(row.z * by[0] + by[1], row.note, { row }); }
    for (const own of pauses) if (objects.some((o) => own.on.has(o.model))) put(own.z, own.note, { own });
    return [...out.values()].sort((a, b) => a.z - b.z);
  }
  /**
   * How thick each layer after the first is to be, if a file says so of something on the bed: everything there has the same
   * layers, so each is as thin as the most careful of them wants it.
   */
  function layersFor(g, objects, first, usual) {
    if (g.bed.belt) return null;
    const own = objects.map((o) => ({ high: o.high[2], by: upright(o), layers: rowsFor(o, "layers").flatMap((r) => r.thing.layers) }));
    if (!own.some((o) => o.by && o.layers.length)) return null;
    const [most, least] = [g.nozzle * 0.8, Math.max(g.finest, 0.01)];
    const thick = (z) => Math.min(...own.filter((o) => o.high > z).flatMap(({ by, layers }) => (by && layers.length ? layers.map((l) => thickAt(l.profile, (z - by[1]) / by[0])) : [usual])), most);
    return layersBy((z) => Math.max(least, thick(z)), first, Math.max(...own.map((o) => o.high)), own.flatMap((o) => o.layers).reduce((n, l) => Math.min(n, l.least), 1));
  }
  /** Which of some models fit into each other as they are in their files. */
  function fitting(list) {
    if (list.length < 2 || list.length > 12) return [];
    const all = list.map((o) => view.models.get(o.model).triangles), boxes = all.map(boxOf), found = [];
    for (let i = 0; i < list.length && !found.length; i += 1) for (let j = 0; j < i; j += 1) if (fits(all[i], all[j], [boxes[i], boxes[j]])) { found.push(j, i); break; }
    for (let k = 0; k < found.length; k += 1) for (let j = 0; j < list.length; j += 1) if (!found.includes(j) && fits(all[found[k]], all[j], [boxes[found[k]], boxes[j]])) found.push(j);
    return found.sort((a, b) => a - b).map((i) => list[i]);
  }
  /** Puts what is in a 3MF file on the bed, each thing with its parts and their filaments. Gives the last. */
  async function unpack({ things, filaments: theirs, left, said }, name, isFirst) {
    const { of, none } = takeOver(theirs, isFirst), keys = [];
    const own = things.filter((t) => t.like === undefined), has = (kind) => own.some((t) => t.parts.some((p) => !p.role && p[kind]?.size));
    const more = [
      // They count if the file has supports at all.
      has("held") ? { is: "held", name: "Painted supports", says: "Where it is painted", isOff: said && !isHeldBy(said) } : null,
      has("seamed") ? { is: "seamed", name: "Painted seams", says: "Where it is painted" } : null,
      ...own.filter((t) => t.layers.length).map((t) => ({ is: "layers", thing: t, name: "Layers of different height", says: t.layers.map((l) => spanOfLayers(l.profile)).join(", "), ...(own.length > 1 ? { of: t.name } : {}) })),
      ...own.flatMap((t) => t.pauses.map((p) => ({ is: "pause", thing: t, ...p, name: `Pause ${plain(p.z, 2)} mm up`, says: noteOf(p.note) || "It waits for you", ...(own.length > 1 && own.some((o) => o !== t && o.pauses.length !== t.pauses.length) ? { of: t.name } : {}) }))),
    ].filter(Boolean).map((r) => ({ ...r, group: "part", sets: {} }));
    const from = said || more.length ? said ? given3mf(said, own.flatMap((t) => t.parts), theirs.length) : { by: "", printer: "", rows: [], none: [], code: false } : null;
    if (from) {
      from.rows.push(...more);
      // Of its filaments those count that something is printed with, by our numbers.
      const lone = theirs.findIndex((f) => f.area > 0), known = new Set();
      from.rows = from.rows.filter((r) => {
        if (r.plastic) r.kind = theirs[r.filament ?? Math.max(0, lone)]?.kind;
        Object.assign(r, { isFirst, on: r.group ? r.group === "part" && (isFirst || !!r.is) && !r.isOff : undefined });
        if (r.filament === undefined || r.part) return true;
        if (!(theirs[r.filament]?.area > 0)) return false;
        r.filament = none ? 0 : of.get(r.filament) ?? 0;
        const key = `${r.filament} ${Object.keys(r.sets)[0]}`;
        return !known.has(key) && known.add(key);
      });
      givens.push(Object.assign(from, { name, isFirst }));
    }
    let last = null;
    for (const [i, thing] of things.entries()) {
      const called = thing.name.replace(/\.[^.]+$/, "").trim() || name;
      if (thing.like === undefined) {
        let parts = thing.parts.filter((p) => !none || p.isOnlySaid || p.role !== "change").map((p) => ({ name: p.name, file: "part.stl", given: p.given, only: p.isOnlySaid, triangles: p.triangles, filament: none ? null : of.get(p.filament) ?? 0, role: p.role, held: p.held, seamed: p.seamed, paint: none ? new Map() : new Map([...p.paint].map(([t, pieces]) => [t, pieces.map((x) => ({ ...x, state: x.state < 0 ? -1 : of.get(x.state) }))])) }));
        // Without colours, or settings for one of them, it is one.
        const solid = parts.filter((p) => !p.role);
        if (none && !solid.some((p) => p.given?.length)) {
          // What is painted on them stays where it is.
          const starts = solid.map((_, i) => solid.slice(0, i).reduce((n, p) => n + p.triangles.length / 9, 0)), all = (kind) => new Map(solid.flatMap((p, i) => [...p[kind] ?? []].map(([t, pieces]) => [t + starts[i], pieces])));
          parts = [{ ...solid[0], triangles: joined(solid.map((p) => p.triangles)), held: all("held"), seamed: all("seamed") }, ...parts.filter((p) => p.role)];
        }
        for (const p of parts) {
          const { paint, held, seamed } = p;
          for (const kind of ["paint", "held", "seamed"]) delete p[kind];
          if (!p.role && (paint.size || held?.size || seamed?.size)) await primed(p, paint, { held, seamed }); else { p.data = stlOf(p.triangles); await load(p); }
        }
        keys[i] = enter(called, parts, { from, rows: more.filter((r) => r.thing === thing) });
        present(keys[i]);
      } else keys[i] = keys[thing.like];
      last = scene.add(keys[i], things.length > 1 || thing.name ? called : name);
    }
    if (left.length) toast(left.join(" "));
    dress();
    return last;
  }
  const hasFiles = () => everything().some((o) => models.get(o.model).files);
  /** Has files as one thing, as they are in there, or each as a model of its own. */
  const regroup = (yes) => { pick(null); return inTurn(async () => {
    if (stage === "fits") stage = "edit"; else edit();
    if (!yes) for (const o of everything().filter((p) => models.get(p.model).files)) apart(o); else if (!hasFiles()) join(near());
    await chooseGroup();
    arrange();
    await describe();
    view.frame();
    draw();
  }); };
  function remove(o) {
    for (const p of plates) if (p.includes(o)) p.splice(p.indexOf(o), 1);
    if (!everything().some((p) => p.model === o.model)) { const key = o.model; inTurn(() => forget(key)); }
    pick(null);
    if (!everything().length) return close();
    trouble = "";
    inTurn(async () => { await chooseGroup(); spread(); view.draw(); draw(); });
  }
  function pick(o) { if (o !== view.selected) tools.way = o && seen(models.get(o.model)).length > 1 ? "part" : "all"; view.selected = o; tools.update(); view.draw(); }

  /** Square millimetres that would be printed on air. */
  function hanging() {
    let area = 0;
    for (const o of plates[plate]) {
      const model = models.get(o.model), t = view.models.get(o.model).triangles, m = o.turn;
      // Where parts of it meet nothing hangs.
      model.rests ??= seen(model).length > 1 ? restsOf(seen(model).map((q) => q.triangles)) : () => 0;
      for (let i = 0; i < t.length; i += 9) {
        const p = [0, 3, 6].map((k) => [0, 3, 6].map((r) => m[r] * t[i + k] + m[r + 1] * t[i + k + 1] + m[r + 2] * t[i + k + 2]));
        const n = cross(sub(p[1], p[0]), sub(p[2], p[0])), twice = hypot(...n);
        if (twice && n[2] / twice < -view.steep && (p[0][2] + p[1][2] + p[2][2]) / 3 + o.at[2] > 0.3) area += twice / 2 * (1 - model.rests(i));
      }
    }
    return area;
  }

  // ---- slicing

  const names = () => {
    const all = [...new Set(everything().map((o) => o.name))];
    if (!all.length) return "Nothing";
    return `${all[0]}${all.length > 1 ? ` and ${all.length - 1} more` : ""}`;
  };
  async function slice() {
    const big = everything().find((o) => !alone(group, o));
    if (big) return say(`${big.name} is too big for ${only === null ? "any printer here" : host.machines()[only].name}. Turn it, or make it smaller under Size.`);
    const off = plates.findIndex((p) => !holds(group, p));
    if (off >= 0) {
      const [o] = outside(group, plates[off]);
      show(off); pick(o);
      return say(`${o.name} ${outside(group, [o], 0).length ? "is" : "with its brim or raft would be"} over the edge of the bed. Move it further in.`);
    }
    // The tower that cleans the nozzle needs a place of its own.
    if (!plates.every((p) => hasTower(group, p))) {
      arrange();
      if (!plates.every((p) => hasTower(group, p))) return say("Between two filaments the printer cleans its nozzle on a small tower, and beside this there is no room for it. Make it smaller, or print it in one colour.");
      toast("Moved a little: a tower that cleans the nozzle goes beside it");
    }
    pick(null);
    trouble = "";
    stage = "working";
    since = performance.now();
    draw();
    const ticking = setInterval(bar, 250);
    try {
      await turn;
      await ready();
      const asked = takers(), able = only === null ? asked.filter((g) => g === group || plates.every((p) => holds(g, p) && hasTower(g, placed(g, p)))) : [group];
      const sets = plates.map(usedOn), kinds = [...new Map(sets.flat().map((k) => [JSON.stringify([filaments[k].kind, filaments[k].own]), filaments[k]])).values()], count = Math.max(...sets.map((s) => s.length));
      const layer = value("layer_height");
      results = [];
      left = [];
      const more = (g) => (g === shown ? {} : { layer_height: layer }), shown = group, fit = [];
      if (count > 1) for (const g of groups) if (only === null && !asked.includes(g)) left.push([g, "has no room for so many filaments"]);
      for (const g of able) {
        // One that does not get hot enough, or prints nothing this thin, takes no part.
        let why = takes(g, count) ? "" : `has room for ${g.places} filaments`;
        for (const kind of kinds) {
          if (why) break;
          const told = await tune(engine, g, want, more(g), [kind]), of = (key) => told.settings.find((x) => x.key === key).value;
          const cold = Math.max(of("material_print_temperature"), of("material_print_temperature_layer_0")) > g.hot[0] || (g.heated && of("material_bed_temperature_layer_0") > g.hot[1]);
          why = cold ? `does not get hot enough for ${kind.kind}` : of("layer_height") < g.finest - 1e-6 ? "does no layers this thin" : of("layer_height") > g.nozzle * 0.81 + 1e-6 && "layer_height" in want.given ? "does no layers this thick" : "";
        }
        if (why) left.push([g, why]); else fit.push(g);
      }
      if (!fit.length) throw new Error(`${host.machines()[only ?? group.stations[0]].name} ${left.at(-1)[1]}.`);
      if (!fit.includes(group)) { group = fit[0]; view.bed = group.bed; }
      // The one shown comes last, so that the slicer is left as the screen says.
      for (const g of [...fit.filter((g) => g !== group), group]) {
        for (const [i, objects] of plates.entries()) {
          const set = sets[i], told = await setUp(g, more(g), set), on = placed(g, objects);
          const of = (key) => told.settings.find((x) => x.key === key).value, skirt = of("adhesion_type") === "skirt", changes = {};
          const things = on.map((o) => ({ low: o.low, high: o.high }));
          let at = null;
          const tower = set.length > 1 && of("prime_tower_enable") ? of("prime_tower_size") : 0;
          const middle = of("machine_center_is_zero") ? [0, 0] : [g.machine[0] / 2, g.machine[1] / 2];
          if (tower) {
            const [x, y] = towerAt(g, on, tower) ?? [0, 0], s = tower / 2;
            // Cura goes by its right and its front. A belt's layers run the other way across.
            Object.assign(changes, g.bed.belt ? { prime_tower_position_x: s - x } : { prime_tower_position_x: middle[0] + x + s, prime_tower_position_y: middle[1] + y - s });
            things.push(g.bed.belt ? { low: [x - s, y - leadOf(g, tower), 0], high: [x + s, Math.max(...on.map((o) => o.high[1])), s * Math.sin(LEAN)] } : { low: [x - s, y - s, 0], high: [x + s, y + s, 0] });
          }
          // As wide as it can get, with the lines that are added to use up the first plastic.
          const wide = skirt ? of("skirt_gap") + (of("skirt_line_count") + 6) * of("skirt_brim_line_width") : 0;
          const over = wide && (outside(g, on, wide).length || things.some(({ low, high }) => (g.bed.round ? Math.hypot(Math.max(-low[0], high[0]), Math.max(-low[1], high[1])) + wide > g.bed.x[1] : low[0] - wide < g.bed.x[0] || high[0] + wide > g.bed.x[1] || low[1] - wide < g.bed.y[0] || (!g.bed.belt && high[1] + wide > g.bed.y[1]))));
          if (over && (tower || outside(g, on, wide).length)) changes.adhesion_type = "none";
          // Parts may be in each other's way, and then the one before keeps what it has.
          if (on.some((o) => models.get(o.model).parts.length > 1)) Object.assign(changes, { carve_multiple_volumes: true, alternate_carve_order: false });
          if (Object.keys(changes).length) await engine.call("changes", changesOf(g, withOwn(want, set.map((k) => filaments[k])), set.length, of("layer_height"), { ...more(g), ...changes }));
          if (tower) at = things.at(-1);
          const pieces = [];
          for (const o of on) pieces.push(...await piecesOfModel(o, set));
          const layers = layersFor(g, on, of("layer_height_0"), of("layer_height"));
          // Cura leaves a thin rim of supports where somebody has painted that there be none, and has seams only at corners.
          const { files: [file] } = await engine.call("slice", { objects: pieces, layers: layers ?? [], free: 0.4, seams: true });
          const made = { ...file, ...await engine.call("path", 0) };
          made.gcode = await engine.call("gcode");
          // Those of a raft are not counted, and lift the rest.
          made.lifts = of("layer_height_0");
          if (set.length > 1) {
            const flip = g.bed.belt && of("machine_belt_flip_x") ? 1 : -1, half = g.machine[0] / 2;
            made.changes = dye(made.path, made.gcode, g.bed.belt ? (x, up, along) => [flip * (x - half), along - up * Math.cos(LEAN)] : (x, y) => [x - middle[0], y - middle[1]]);
            if (g.shares) chooseLater(made.gcode);
            // Cura has names of its own for some, and knows no colours. The queue goes by the last that is said.
            const some = set.map((k) => filaments[k]), end = new TextEncoder().encode(`;filament_type = ${some.map((f) => f.kind).join(";")}\n;filament_colour = ${some.map((f) => f.colour).join(";")}\n`), all = new Uint8Array(made.gcode.length + end.length);
            all.set(made.gcode); all.set(end, made.gcode.length);
            made.gcode = all;
          }
          if (g !== group) delete made.path;
          made.height = Math.max(of("layer_height"), ...layers ?? []);
          results.push({ ...made, group: g, plate: i, set, tower: at });
        }
      }
      stage = "done";
      look(plate);
      frameAll();
    } catch (e) {
      if (over) return;
      stage = "edit";
      if (e.message !== "Stopped.") trouble = engine?.dead ? "The slicer ran out of memory. Try fewer or simpler models." : e.message;
    } finally {
      clearInterval(ticking);
      if (!over) draw();
    }
  }
  /** Brings everything on the bed into view, with the tower that cleans the nozzle once it is there. */
  function frameAll() {
    const { tower } = results.find((r) => r.group === group && r.plate === plate) ?? {}, all = view.objects;
    if (tower) view.objects = [...all, tower];
    view.frame();
    view.objects = all;
  }
  /** Shows the layers of a bed. */
  function look(i) {
    show(i);
    const made = results.find((r) => r.group === group && r.plate === i);
    for (const [k, kind] of STANDS.entries()) LINES[kind] = made.set.length > 1 && made.set[k] !== undefined ? ["", view.colors[made.set[k]]] : AS_CURA[kind];
    view.setPath(made.path, made.pathLayers, made.height);
    $("scrub").hidden = false;
    room();
    core.load(made.path, made.pathLayers, made.height);
  }
  const layersOf = (r) => (r.layersIn ??= layersIn(r.gcode));
  /** Before which layers of a file it waits: `[{ layer, note, … }]`. One above the last layer comes to nothing. */
  function pausesOf(r) {
    const layers = layersOf(r), raised = (layers[0]?.top ?? 0) - r.lifts;
    return waits(plates[r.plate]).map((p) => ({ ...p, layer: layerOver(layers, p.z + raised) })).filter((p) => p.layer > 0);
  }
  const shownNow = () => results.find((r) => r.group === group && r.plate === plate);
  /** Says at the layers where it waits, and keeps the button that adds one up to date. */
  function markPauses() {
    const r = shownNow(), all = stage === "done" && r ? pausesOf(r) : [];
    for (const old of [...$("scrub").querySelectorAll(".wait")]) old.remove();
    for (const p of all) $("scrub").append(el("i", { class: "wait", style: `bottom:${100 * p.layer / core.count}%` }));
    if (stage === "done" && r) $("core").setAttribute("aria-valuetext", `Layer ${core.layer + 1} of ${core.count}, ${plain(layersOf(r)[core.layer]?.top ?? 0, 2)} mm`);
    const b = $("pause-here");
    if (!b || !r) return;
    const next = core.layer + 1, isInside = next < layersOf(r).length;
    b.disabled = isInside ? all.some((p) => p.layer === next) : layersOf(r).length < 2;
    b.textContent = isInside ? `Pause after layer ${next}` : "Add a pause";
    $("pause-how").hidden = !isInside || b.disabled;
  }
  function addPause() {
    const r = shownNow(), layers = layersOf(r), { top } = layers[core.layer];
    // Above the last there is nothing to wait for: it begins with one in the middle.
    if (core.layer + 1 >= layers.length) { core.set(Math.floor(layers.length / 2) - 1); return; }
    const p = { z: top - (layers[0].top - r.lifts), note: "", on: new Set(plates[plate].map((o) => o.model)) };
    pauses.push(p);
    draw();
    const field = document.querySelector(`[data-pause="${pauses.length - 1}"]`);
    field?.focus({ preventScroll: true });
    field?.scrollIntoView({ block: "nearest" });
  }
  /** What the print waits for, below what it takes: each can be told what to do then, or taken out. */
  function pausesShown(rs) {
    const all = rs.flatMap((r) => pausesOf(r).map((p) => ({ ...p, r }))), many = plates.length > 1;
    const ids = only !== null ? [only] : [...new Set(results.map((r) => r.group))].flatMap((g) => g.stations), beds = ids.filter((i) => groups.find((g) => g.stations.includes(i))?.heated).map((i) => host.machines()[i]);
    const cold = beds.filter((m) => !m.rests);
    return [
      el("div", { class: "waits" }, ...all.map((p) => {
        const time = duration(layersOf(p.r)[p.layer].time), where = `${many ? `Bed ${p.r.plate + 1}, ` : ""}after layer ${p.layer}, ${plain(p.z, 2)} mm up, ${time} in`;
        const field = el("input", { type: "text", maxLength: 80, value: noteOf(p.note), placeholder: "What to do then: put in a magnet", ariaLabel: `What to do ${where}`, onchange: (e) => { const note = noteOf(e.target.value); if (p.row) { p.row.note = note; p.row.says = note || "It waits for you"; } else p.own.note = note; } });
        if (p.own) field.dataset.pause = pauses.indexOf(p.own);
        return el("div", { class: "wait-row" }, el("div", { class: "grow" }, el("p", { class: "small" }, `Pause ${where}`), field), el("button", { class: "round small", ariaLabel: "Do not pause there", onclick: () => { if (p.row) p.row.on = false; else pauses = pauses.filter((x) => x !== p.own); draw(); } }, "×"));
      })),
      all.length && value("material_bed_temperature") > 0 && cold.length ? el("p", { class: "small muted" }, `If nobody comes within 10 minutes, the nozzle goes off, and the bed${cold.length < beds.length ? ` of ${cold.map((m) => m.name).join(" and ")}` : ""} with it. A part can come loose from a cold bed. ${host.has(1, 6) ? " To keep it warm, set “Bed while a print waits” in the printer's menu." : ""}`) : null,
      ...[...new Set(rs.flatMap((r) => waits(plates[r.plate]).length - pausesOf(r).length > 0 ? [r.plate] : []))].map(() => el("p", { class: "small muted" }, "A pause above the last layer is left out.")),
      el("div", { class: "actions" }, el("button", { class: "quiet small", id: "pause-here", onclick: addPause }, "Add a pause")),
      el("p", { class: "small muted", id: "pause-how" }, "Slide on the left to another layer."),
    ];
  }
  /** Back to the models: what was sliced no longer holds. */
  function edit() {
    if (stage !== "done") return;
    stage = "edit";
    results = [];
    view.setPath(null);
    $("scrub").hidden = true;
  }
  function stop() {
    // With one core it cannot be told, only ended. It starts again when needed.
    engine?.end();
    inTurn(ready);
  }

  /** By hand if there is no other way: that is said right above "Print it". */
  const byHand = () => results.some((r) => r.set.length > 1) && results.every((r) => r.group.places === 1);
  /** What a bed is to be made of. With several filaments the G-code says that itself. */
  function wishOf(i) {
    const { set } = results.find((r) => r.plate === i), { kind, colour: hex } = filaments[set[0]];
    return set.length > 1 ? { kind: "", colour: "", machine: only, byHand: byHand() } : { kind, colour: hex, machine: only };
  }
  async function make() {
    stage = "sending";
    sent = 0;
    draw();
    const name = names(), files = results.map((r) => woven(r.gcode, layersOf(r), pausesOf(r))), total = files.reduce((n, f) => n + f.length, 0);
    let before = 0;
    try {
      const parts = plates.map((_, i) => ({ name: plates.length > 1 ? `Bed ${i + 1} of ${plates.length}` : name, copies: 1, files: [], wish: wishOf(i) }));
      for (const [k, r] of results.entries()) {
        const title = `${name}${plates.length > 1 ? ` ${r.plate + 1}` : ""}${r.group.model ? ` ${r.group.model}` : ""}.gcode`;
        parts[r.plate].files.push(await host.send(title, files[k], (some) => { sent = (before + some * files[k].length) / total; bar(); }, only === null ? r.group.stations : [only]));
        before += files[k].length;
      }
      if (over) return;
      await host.queue({ name, copies, parts });
      close(`${name} is in the queue`);
    } catch (e) {
      if (over) return;
      stage = "done";
      say(e.message);
    }
  }

  // ---- what is on the screen

  const scrolled = new Map(); // How far each row of choices is scrolled, as they are drawn again and again.
  const chips = (label, list, chosen, act, note) => {
    const row = el("div", { class: "kinds", role: "group", ariaLabel: label, onscroll: () => scrolled.set(label, row.scrollLeft) }, ...list.map(([v, name, look]) => {
      const b = el("button", { onclick: () => act(v), ...(look || {}) }, name);
      b.setAttribute("aria-pressed", v === chosen);
      return b;
    }));
    return el("div", { class: "choose" }, el("span", {}, label), row, note ? el("p", { class: "small muted" }, note) : null);
  };
  const button = (label, act, main) => el("button", { class: main ? "main" : "side", onclick: act }, label);

  function bar() {
    const wait = $("prep-wait");
    if (!wait) return;
    if (stage === "loading") wait.firstChild.style.width = `${loaded * 100}%`;
    if (stage === "sending") wait.firstChild.style.width = `${sent * 100}%`;
    if (stage === "working") $("prep-time").textContent = `${Math.floor((performance.now() - since) / 1000)} s`;
  }
  const waiting = (title, text, unknown) => {
    const wait = el("div", { id: "prep-wait", class: unknown ? "unknown" : "" }, el("i"));
    return [el("h3", {}, title), el("p", { class: "muted small figures", id: "prep-time" }, text), wait];
  };

  function edits() {
    const loadedKinds = printers().flatMap(loadedIn), used = usedOn(everything()), many = used.length > 1;
    const kinds = [...new Set([...loadedKinds.map((m) => m.kind).filter((k) => FILAMENTS[k]), want.kind, ...USUAL])];
    const colours = [...new Set([...loadedKinds.filter((m) => m.kind === want.kind && m.colour).map((m) => m.colour), ...(want.colour ? [want.colour] : [])])];
    /** Opens the buttons for the filaments of a model. */
    const openColours = (o = view.selected || plates[plate][0]) => { pick(o); tools.show("paint"); room(); };
    const set = (f) => () => inTurn(async () => { f(); edit(); await describe(); });
    const infill = value("infill_sparse_density"), support = value("support_enable") === true, changed = Object.keys(want.changes).filter((k) => !["infill_sparse_density", "support_enable"].includes(k)).length;
    const air = support ? 0 : hanging();
    const thick = value("layer_height"), chosen = heights.find((h) => Math.abs(h.height - thick) < 1e-6)?.q;
    const lone = everything().length === 1 ? everything()[0] : null;
    const able = host.machines().map((s, i) => [i, s]).filter(([, s]) => s.kind === "printer" && s.cura);
    return [
      el("h3", {}, names()),
      el("p", { class: "muted small figures" }, lone ? `${[0, 1, 2].map((i) => plain(lone.high[i] - lone.low[i], 1)).join(" × ")} mm` : `${everything().length} models${plates.length > 1 ? ` on ${plates.length} beds` : ""}`),
      givenLine(),
      chips("Filament", kinds.map((k) => [k, k]), want.kind, (k) => set(() => { const was = want.kind; for (const f of filaments) if (f.kind === was) f.kind = k; for (const r of rowsOf()) if (r.plastic) r.on = false; if (!many) want.colour = ""; })()),
      many ? chips("Colours", used.map((k) => [k, "", { class: "colour", style: `background:${view.colors[k]}`, ariaLabel: nameOf({ kind: filaments[k].kind, colour: view.colors[k] }) }]), null, (k) => openColours(plates[plate].find((o) => usedOn([o]).includes(k))), severalNote())
        : colours.length || severalCan() ? chips("Colour", [["", "Any"], ...colours.map((c) => [c, "", { class: "colour", style: `background:${c}`, ariaLabel: host.colour(c) }]), ...(severalCan() ? [[null, "Several"]] : [])], want.colour, (c) => { if (c === null) return openColours(); want.colour = c; dress(); edit(); draw(); }) : null,
      heights.length ? chips("Layers", [...(chosen === undefined ? [[undefined, `${plain(thick, 2)} mm`]] : []), ...heights.map((h) => [h.q, `${plain(h.height, 2)} mm`, { title: h.name }])], chosen, (q) => q !== undefined && set(() => { want.quality = q; delete want.changes.layer_height; for (const r of rowsOf()) if ("layer_height" in r.sets) r.on = false; })(), chosen === heights[0].q && heights.length > 1 ? "Finest, and slowest" : null) : null,
      chips("Strength", STRENGTHS.some(([v]) => v === infill) ? STRENGTHS : [[infill, `${plain(infill, 1)}% infill`], ...STRENGTHS], infill, (v) => change("infill_sparse_density", v)),
      chips("Supports", [[false, "None"], [true, "Where it hangs"], ...(heldRows().length ? [["painted", "Only where painted"]] : [])], !support && heldRows().some((r) => r.on) ? "painted" : support, (v) => { for (const r of heldRows()) if (v !== true) r.on = v === "painted"; change("support_enable", v === true); }, air > 25 && !heldRows().some((r) => r.on) ? "The striped sides would be printed on air. Turn it, or add supports." : null),
      able.length > 1 ? chips("Printer", [[null, "First free"], ...able.map(([i, s]) => [i, s.name])], only, (i) => { only = i; inTurn(async () => { edit(); await chooseGroup(); arrange(); view.frame(); draw(); }); }) : null,
      el("div", { class: "actions" }, button(changed ? `More settings, ${changed} changed` : "More settings", () => settings.open()), everything().length > 1 ? button("Tidy up", () => { edit(); arrange(); view.frame(); draw(); }) : null,
        // Their files may know where they belong.
        hasFiles() ? button("Side by side", () => regroup(false)) : near().length > 1 ? button("One thing", () => regroup(true)) : null),
    ];
  }
  /** Who sees to it that the filament changes. */
  function severalNote() {
    const g = takers();
    if (g.some((x) => x.places > 1)) return null;
    return "The printer stops for each change, and asks for the next";
  }
  function summary() {
    const mine = results.filter((r) => r.group === group), sum = (k) => mine.reduce((n, r) => n + r[k], 0);
    const grams = sum("grams"), layers = Math.max(...mine.map((r) => r.layers));
    const ids = only !== null ? [only] : [...new Set(results.map((r) => r.group))].flatMap((g) => g.stations).sort((a, b) => a - b), who = ids.map((i) => host.machines()[i].name);
    const notes = [...new Set(mine.flatMap((r) => r.warnings))];
    const changes = byHand() ? sum("changes") * copies : 0;
    // How much of each.
    const each = mine.some((r) => r.set.length > 1) ? [...new Set(mine.flatMap((r) => r.set))].map((k) => [mine.reduce((n, r) => n + (r.set.length > 1 ? r.grams_each[r.set.indexOf(k)] ?? 0 : r.set[0] === k ? r.grams : 0), 0), k]) : [[grams, null]];
    const weighs = (g) => plain(g * copies, g < 10 ? 1 : 0);
    const step = (by) => () => { copies = Math.max(1, copies + by); draw(); };
    return [
      el("p", { class: "huge figures" }, duration(sum("time") * copies)),
      el("p", { class: "muted figures" }, `${each.map(([g, k]) => `${weighs(g)} g of ${k === null ? filaments[mine[0].set[0]].kind : nameOf({ kind: filaments[k].kind, colour: view.colors[k] })}`).join(", ")} · ${layers.toLocaleString()} ${layers === 1 ? "layer" : "layers"}`),
      el("p", { class: "muted small", style: "margin-top:.3rem" }, who.length > 1 ? `On ${who.slice(0, -1).join(", ")} or ${who.at(-1)}, whichever is free first` : `On ${who[0]}`),
      changes ? el("p", { class: "small", style: "margin-top:.4rem" }, `You change the filament ${changes === 1 ? "once" : `${changes} times`}: it stops and asks`) : null,
      ...left.map(([g, why]) => el("p", { class: "muted small" }, `Not on ${g.stations.map((i) => host.machines()[i].name).join(" or ")}: it ${why}`)),
      el("div", { class: "row", style: "margin-top:.7rem" }, el("div", { class: "grow" }, "How many"),
        el("span", { class: "stepper" }, el("button", { onclick: step(-1), ariaLabel: "Fewer" }, "−"), el("output", {}, String(copies)), el("button", { onclick: step(1), ariaLabel: "More" }, "+"))),
      ...notes.map((n) => el("p", { class: "small danger", style: "margin-top:.4rem" }, n)),
      ...everything().filter(isTurned).map((o) => el("p", { class: "small danger", style: "margin-top:.4rem" }, `${o.name} lies on another side than in its file, so the layers and pauses that it has there are left out.`)),
      ...(group.bed.belt ? [] : pausesShown(mine)),
    ];
  }
  function draw() {
    if (over) return;
    const put = (content, ...buttons) => {
      const at = $("prep-body").scrollTop;
      $("prep-body").replaceChildren(...content.filter(Boolean));
      $("prep-body").scrollTop = at;
      for (const row of $("prep-body").querySelectorAll(".kinds")) {
        const on = row.querySelector("[aria-pressed=true]"), before = scrolled.get(row.ariaLabel);
        // At first, what is chosen is in the middle; from then on it stays as it was put.
        row.scrollLeft = before ?? (on ? on.offsetLeft - row.offsetLeft - (row.clientWidth - on.offsetWidth) / 2 : 0);
      }
      // What is wrong is said where it cannot be scrolled out of sight.
      $("prep-actions").replaceChildren(...(trouble ? [el("p", { class: "danger", role: "alert" }, trouble)] : []), ...buttons);
    };
    if (stage === "loading") put([...waiting("Getting the slicer", "It comes from your printer. Your browser keeps it, so next time it is quicker.", false)]);
    else if (stage === "broken") put([el("h3", {}, "No slicer")], button("Close", () => close(), true));
    else if (stage === "working") put(waiting("Slicing", "0 s", true), button("Stop", stop));
    else if (stage === "sending") put(waiting("Sending it to the printer", "", false));
    else if (stage === "done") put(summary(), button("Change it", () => { edit(); view.frame(); draw(); }), button("Print it", make, true));
    else if (!about) put([trouble ? el("h3", {}, "That did not work") : el("h3", {}, "Opening it")], ...(trouble ? [button("Close", () => close(), true)] : []));
    else if (stage === "fits") put([el("h3", {}, "Do these belong together?"), el("p", { class: "muted small" }, "In their files they fit into each other.")], button("Side by side", () => regroup(false)), button("One thing", () => regroup(true), true));
    else if (colouring) put([], button("Done", () => pick(null), true));
    else put(edits(), button("Add a model", () => $("prep-file").click()), button("Slice", slice, true));
    bar();
    markPauses();
    $("beds").hidden = plates.length < 2;
    $("beds").replaceChildren(...plates.map((_, i) => {
      const b = el("button", { onclick: () => { if (stage === "done") look(i); else show(i); frameAll(); draw(); } }, `Bed ${i + 1}`);
      b.setAttribute("aria-pressed", i === plate);
      return b;
    }));
    room();
  }
  const wide = matchMedia("(min-width: 860px)");
  function room() {
    if (over) return;
    const panel = $("prep-panel").getBoundingClientRect(), under = wide.matches ? 0 : panel.height;
    root.style.setProperty("--under", `${under}px`);
    const left = stage === "done" ? (wide.matches ? 100 : 56) : 0;
    view.inset = wide.matches ? { left, right: panel.width, bottom: 0 } : { left, right: 0, bottom: under + ($("tools").hidden ? 0 : 70) };
    view.draw();
  }

  function close(said) {
    if (over) return;
    over = true;
    engine?.end();
    removeEventListener("resize", room);
    document.removeEventListener("keydown", keys);
    root.remove();
    host.closed(said);
  }
  function keys(e) {
    if (e.target.closest?.("input, textarea, select, dialog[open]") || !view.selected || stage !== "edit") return;
    if (e.key === "Delete" || e.key === "Backspace") remove(view.selected);
    if (e.key === "Escape") pick(null);
  }

  // ---- and begin

  view = new View($("prep-view"));
  scene = new Scene(view);
  scene.objects = view.objects = plates[0];
  if (group) view.bed = group.bed;
  settings = new Settings(change);
  core = new Core((l) => { view.layer = l; view.draw(); markPauses(); });
  const painter = new Brush(view, paintable);
  // Whoever paints wants to see what: the rest makes room.
  let colouring = false;
  const shown = (which) => { if (colouring === (which === "paint")) return; colouring = !colouring; root.classList.toggle("colouring", colouring); draw(); if (colouring) view.frame(); };
  painter.painted = mixed;
  painter.wipe = wipe;
  painter.stopped = marks;
  tools = new Buttons({
    view, scene, remove, pick, painter,
    filaments: { list: choosable, index: indexOf, of: (o) => { const used = usedOn([o]); return models.get(o.model).parts.some((p) => p.filament === null) ? o.nozzle : used.length === 1 ? used[0] : null; }, set: (o, k) => { fill(o, k); inTurn(mixed); }, parts: (o) => seen(models.get(o.model)).length },
    changed: (all) => {
      trouble = "";
      if (all) spread();
      inTurn(async () => { await chooseGroup(); if (all) { spread(); view.frame(); } draw(); });
    },
  });
  view.onPick = (hit) => {
    if (stage !== "edit") return;
    if (tools.flat) { if (hit) { tools.lay(hit); pick(hit.object); } return; }
    // With a filament in hand a tap on a part gives it that.
    if (hit && hit.object === view.selected && tools.open === "paint" && tools.way === "part") { const k = tools.dips, i = partAt(hit.object, hit.at); fill(hit.object, k, (n) => n === i); inTurn(mixed); return; }
    pick(hit?.object || null);
    room();
  };
  view.onMove = (o, x, y) => { if (stage !== "edit") return; if (view.selected !== o) pick(o); scene.move(o, x, y); };
  view.onMoved = () => say("");
  view.frame(true);
  tools.shown = shown;
  for (const b of $("tool-row").children) if (b.dataset.tool === "paint") b.style.display = severalCan() ? "" : "none";
  $("prep-close").onclick = () => close();
  $("prep-fit").onclick = () => frameAll();
  $("prep-file").accept = host.accept;
  $("given-close").onclick = () => $("given").close();
  $("settings-close").onclick = () => $("settings").close();
  addEventListener("resize", room);
  document.addEventListener("keydown", keys);
  if (!groups.length) { stage = "broken"; trouble = "None of the printers here says what it is, so there is nothing to slice for. G-code from a slicer still works."; }
  draw();
  return { add, close };
}

/**
 * Opens the slicing profile of one machine: what is always different when
 * something is sliced for it. `host`: as for `prepare`, and `save(text)` gives the
 * profile to the device.
 */
async function profile(host, i) {
  const station = host.machines()[i], [group] = groupsOf([station]), own = profileOf(station);
  const root = el("div", { id: "prepare" });
  root.innerHTML = PAGE;
  root.append(el("div", { id: "own" }));
  root.querySelectorAll("#prep-view, #prep-top, #tools, #scrub, #prep-panel").forEach((e) => { e.hidden = true; });
  document.body.append(root);
  const page = $("own");
  page.style.cssText = "position:absolute;inset:0;overflow:auto;background:var(--ground)";
  let engine = null, about = null, trouble = "", heights = [], turn = Promise.resolve(), over = false;
  const close = (said) => { over = true; engine?.end(); root.remove(); host.closed(said); };
  const settings = new Settings((key, v) => { turn = turn.then(async () => {
    if (key === null) own.changes = {}; else if (v === undefined) delete own.changes[key]; else own.changes[key] = v;
    await tell();
  }).catch(fail); });
  const fail = (e) => { if (!over) { trouble = e.message; draw(); } };
  async function tell() {
    await engine.call("changes", { ...usual(group), ...own.changes, ...fixed(group) });
    about = await engine.call("describe");
    for (const s of about.settings) if (!(s.key in own.changes)) delete s.original;
    // One that it does not have, or that is as Cura has it anyway.
    settings.show(about);
    draw();
  }
  function draw() {
    if (over) return;
    const button = (label, act, main) => el("button", { class: main ? "main" : "side", onclick: act }, label);
    const named = about ? Object.entries(own.changes).map(([key, v]) => [key, v, about.settings.find((s) => s.key === key)]).filter(([, , s]) => s) : [];
    const say = (s, v) => (s.options ? s.options.find(([k]) => k === v)?.[1] ?? v : v === true ? "On" : v === false ? "Off" : `${typeof v === "number" ? plain(v) : v}${s.unit ? ` ${s.unit}` : ""}`);
    page.replaceChildren(el("div", { style: "max-width:34rem;margin:0 auto;padding:calc(1rem + env(safe-area-inset-top)) 1rem 2rem" },
      el("div", { class: "row" }, el("h3", { class: "big grow", style: "margin:0" }, `Slicing for ${station.name}`), button("Cancel", () => close())),
      el("p", { class: "muted" }, `Everything that is sliced for it starts from here: Cura's own settings for ${station.cura === "custom" ? "any printer" : `the ${station.model}`} with a ${group.nozzle} mm nozzle, and your changes.`),
      trouble ? el("p", { class: "danger", style: "margin-top:.8rem" }, trouble) : null,
      ...(about ? [
        el("h2", {}, "Layers"),
        el("div", { class: "kinds", role: "group" }, ...heights.map((h) => {
          const b = el("button", { onclick: () => { turn = turn.then(async () => { own.quality = h.q; await engine.call("choose", { quality: h.q }); await tell(); }).catch(fail); } }, `${plain(h.height, 2)} mm`);
          b.setAttribute("aria-pressed", h.q === about.choice.quality);
          return b;
        })),
        el("h2", {}, "Your changes"),
        named.length ? el("div", { class: "group" }, ...named.map(([key, v, s]) => el("div", { class: "row" }, el("div", { class: "grow" }, s.label, el("p", { class: "muted small" }, say(s, v))), button("Undo", () => settings.change(key, undefined)))))
          : el("p", { class: "muted" }, "None yet."),
        el("div", { class: "actions" }, button("Change a setting", () => settings.open()), button("Save", async () => {
          try { await turn; await host.save(JSON.stringify({ ...(own.quality ? { quality: own.quality } : {}), changes: own.changes })); close("Saved. What is in the queue already stays as it was sliced"); } catch (e) { fail(e); }
        }, true)),
      ] : trouble ? [] : [el("p", { class: "muted", style: "margin-top:1rem" }, "Fetching the slicer…")])));
  }
  $("settings-close").onclick = () => $("settings").close();
  draw();
  try {
    files ??= await fetchAll(host.pack());
    engine = await new Slicer().start();
    const definition = definitionOf(group);
    if (!definition) throw new Error("The slicer does not know this printer.");
    await engine.call("printer", definition);
    await engine.call("changes", fixed(group));
    about = await engine.call("describe");
    const variant = about.variants.find(([v]) => parseFloat(v) === group.nozzle)?.[0];
    if (variant) await engine.call("choose", { variant });
    about = await engine.call("describe");
    for (const [q] of about.qualities) {
      await engine.call("choose", { quality: q });
      const height = (await engine.call("describe")).settings.find((s) => s.key === "layer_height").value;
      if (height >= group.finest - 1e-6 && height <= group.nozzle * 0.81 && !heights.some((h) => h.height === height)) heights.push({ q, height });
    }
    heights.sort((a, b) => a.height - b.height);
    const aim = group.nozzle / 2;
    const quality = about.qualities.some(([q]) => q === own.quality) ? own.quality : heights.length ? heights.reduce((a, b) => (Math.abs(b.height - aim) < Math.abs(a.height - aim) - 1e-6 ? b : a)).q : about.choice.quality;
    await engine.call("choose", { quality });
    await tell();
  } catch (e) { fail(e); }
}

// ---------------------------------------------------------- many parts at once

/** What a part of an assembly may say of how it is printed, in Cura's words. */
const SAYS = { infill: "infill_sparse_density", walls: "wall_line_count", supports: "support_enable", layer: "layer_height" };
/**
 * Slices the parts of an assembly: `docs/slicer.md`, "Many parts at once". Nobody is asked
 * anything. Parts that say the same in `with` share beds, and each bed is sliced for every kind
 * of printer that is named for them, with the filament that it says.
 */
async function batch(host, { models, jobs }) {
  files ??= await fetchAll(host.pack());
  const engine = await new Slicer().start(), parts = [], left = [], known = new Map(), lots = new Map();
  try {
    const leave = (job, why, machine) => { if (!left.some((l) => l.job === job.id && l.machine === machine)) left.push({ job: job.id, why, machine }); };
    for (const job of jobs) {
      try {
        const { name, data } = models[job.model];
        if (!known.has(job.model)) {
          const { id, triangles } = await engine.call("add", { name, data: data.slice().buffer });
          if (!triangles.length) throw new Error("It has no surfaces in it.");
          known.set(job.model, { id, triangles });
        }
        const key = JSON.stringify([job.with ?? job.id, job.on, job.settings || {}]);
        if (!lots.has(key)) lots.set(key, { on: job.on, settings: job.settings || {}, jobs: [] });
        lots.get(key).jobs.push({ job, ...known.get(job.model), ...reaches(known.get(job.model).triangles, job.turn || [1, 0, 0, 0, 1, 0, 0, 0, 1]) });
      } catch (e) {
        if (engine.dead) throw new Error("It is too much for this browser's memory.");
        leave(job, e.message);
      }
    }
    // What there is to do, so that it can be said how much of it is done.
    const work = [], machines = host.machines();
    for (const lot of lots.values()) {
      // A way to make it: a kind of printer, and what is on it.
      const ways = [];
      for (const { machine, kind } of lot.on) {
        const [group] = groupsOf([machines[machine]]);
        if (!group) { lot.jobs.forEach(({ job }) => leave(job, "It is not said what printer this is", machine)); continue; }
        const same = ways.find((w) => w.kind === kind && groupsOf([machines[w.stations[0]], machines[machine]]).length === 1);
        if (same) same.stations.push(machine); else ways.push({ group, kind, stations: [machine] });
      }
      for (const way of ways) {
        const want = way.want = { kind: way.kind, quality: null, changes: {} }, { settings } = lot;
        for (const [say, key] of Object.entries(SAYS)) if (settings[say] !== undefined) want.changes[key] = settings[say];
        if (settings.brim !== undefined) want.changes.adhesion_type = settings.brim ? "brim" : "skirt";
        let told = await tune(engine, way.group, want);
        const heights = await heightsOf(engine, way.group, told, true), { quality } = way.group.own;
        want.quality = settings.layer === undefined && heights.some((h) => h.q === quality) ? quality : heights.length ? nearest(heights, settings.layer ?? way.group.nozzle / 2) : null;
        told = way.told = await tune(engine, way.group, want);
        const of = way.of = (key) => told.settings.find((x) => x.key === key)?.value, { hot, heated, finest } = way.group;
        way.cannot = Math.max(of("material_print_temperature"), of("material_print_temperature_layer_0")) > hot[0] || (heated && of("material_bed_temperature_layer_0") > hot[1]) ? `does not get hot enough for ${way.kind}` : of("layer_height") < finest - 1e-6 ? "does no layers this thin" : "";
        const type = of("adhesion_type");
        way.margin = type === "brim" ? of("brim_width") : type === "raft" ? of("raft_margin") : 0;
        if (way.cannot) lot.jobs.forEach(({ job }) => way.stations.forEach((machine) => leave(job, way.cannot, machine)));
      }
      const able = ways.filter((w) => !w.cannot), beds = [];
      const lone = lot.jobs.length === 1 && !lot.jobs[0].job.with;
      const objects = lot.jobs.filter((one) => {
        const where = able.filter((w) => fitsAlone(w, one));
        able.filter((w) => !where.includes(w)).forEach((w) => w.stations.forEach((machine) => leave(one.job, "size", machine)));
        return where.length;
      });
      // What only some of them have room for is laid out by itself, so that the others get the rest.
      const sorts = new Map();
      for (const one of objects) { const where = able.filter((w) => fitsAlone(w, one)), key = where.map((w) => able.indexOf(w)).join(); if (!sorts.has(key)) sorts.set(key, { where, some: [] }); sorts.get(key).some.push(one); }
      for (const { where, some } of sorts.values()) {
        // By itself each copy is a bed of its own; and otherwise as few beds as the smallest printer can do with.
        const smallest = [...where].sort((a, b) => a.group.size[0] * a.group.size[1] - b.group.size[0] * b.group.size[1])[0];
        const all = lone ? [[some[0]]] : layOut(smallest, some.flatMap((one) => Array.from({ length: one.job.count }, () => one))).map((bed) => bed.map(({ one }) => one));
        for (const bed of all) {
          const holds = [...new Set(bed)].map((one) => ({ job: one.job.id, count: bed.filter((o) => o === one).length })), like = JSON.stringify(holds);
          const same = beds.find((b) => b.like === like);
          if (same) same.part.copies += 1; else beds.push({ like, bed, where, part: { name: "", copies: lone ? some[0].job.count : 1, files: [], holds } });
        }
      }
      for (const [n, bed] of beds.entries()) {
        const names = [...new Set(bed.bed.map((one) => one.job.name))];
        bed.part.name = names.length === 1 ? names[0] : `${names.slice(0, 2).join(", ")}${names.length > 2 ? ` and ${names.length - 2} more` : ""}`;
        if (beds.some((o, k) => k < n && o.part.name === bed.part.name)) bed.part.name += ` (${n + 1})`;
        for (const way of bed.where) work.push({ bed, way });
        parts.push(bed.part);
      }
    }
    for (const [n, { bed, way }] of work.entries()) {
      const { group: g, want, of } = way, laid = layOut(way, bed.bed);
      if (laid.length !== 1) { bed.bed.forEach((one) => way.stations.forEach((machine) => leave(one.job, "size", machine))); continue; }
      const skirt = of("adhesion_type") === "skirt", wide = skirt ? of("skirt_gap") + (of("skirt_line_count") + 6) * of("skirt_brim_line_width") : 0;
      // A skirt that would run off the bed is left out.
      await tune(engine, g, want, skirt && !hasRoom(g, laid[0], wide) ? { adhesion_type: "none" } : {});
      await engine.call("slice", laid[0].map(({ one, at }) => [one.id, [...one.turn, ...at]]));
      // Cura has names of its own for some filaments, and the queue goes by the last that is said.
      const gcode = await new Blob([await engine.call("gcode"), `;filament_type = ${way.kind}\n`]).arrayBuffer().then((b) => new Uint8Array(b));
      host.doing((n + 0.7) / work.length);
      bed.part.files.push(await host.send(`${bed.part.name}${g.model ? ` ${g.model}` : ""} ${way.kind}.gcode`, gcode, (some) => host.doing((n + 0.7 + 0.3 * some) / work.length), way.stations));
    }
    host.made({ parts: parts.filter((p) => p.files.length), left });
  } catch (e) {
    if (engine.dead) throw new Error("The slicer ran out of memory. Try fewer parts, or simpler ones.");
    throw e;
  } finally { engine.end(); }
}
/** How far a model reaches once it is turned: the lowest and the highest, and how far from its middle. */
function reaches(t, turn) {
  const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity], at = (i, r) => turn[r] * t[i] + turn[r + 1] * t[i + 1] + turn[r + 2] * t[i + 2];
  for (let i = 0; i < t.length; i += 3) for (let k = 0; k < 3; k += 1) { const v = at(i, 3 * k); if (v < low[k]) low[k] = v; if (v > high[k]) high[k] = v; }
  const x = (low[0] + high[0]) / 2, y = (low[1] + high[1]) / 2;
  let around = 0;
  for (let i = 0; i < t.length; i += 3) around = Math.max(around, Math.hypot(at(i, 0) - x, at(i, 3) - y));
  return { turn, low, high, around, size: low.map((v, k) => high[k] - v) };
}
const fitsAlone = ({ group: g, margin }, one) => one.size.every((v, k) => v + (k < 2 ? 2 * margin : 0) <= g.size[k] + 0.05) && (!g.bed.round || one.around + margin <= g.bed.x[1] + 0.05);
/** Lays things out in rows on a way's beds, the deepest first: for each bed a list of `{ one, at }`. */
function layOut({ group: g, margin }, objects) {
  // In a round bed, the largest square that there is room for.
  const [w, d] = g.size.map((v) => (g.bed.round ? v * Math.SQRT1_2 : v) - 2 * margin + 0.05), beds = [];
  for (const one of [...objects].sort((a, b) => b.size[1] - a.size[1] || b.size[0] - a.size[0])) {
    const [ow, od] = one.size;
    let row = beds.flatMap((b) => b.rows).find((r) => r.end + ow <= w);
    if (!row) {
      let bed = ow <= w && beds.find((b) => !b.full && b.end + od <= d);
      // What only fits by itself is alone.
      if (!bed) beds.push(bed = { rows: [], end: 0, full: ow > w });
      bed.rows.push(row = { y: bed.end, end: 0, on: [] });
      bed.end += od + GAP;
    }
    row.on.push([one, row.end + ow / 2, row.y + od / 2]);
    row.end += ow + GAP;
  }
  return beds.map(({ rows, end }) => rows.flatMap((r) => r.on.map(([one, x, y]) => {
    const [px, py] = [x - (r.end - GAP) / 2, g.bed.belt ? y + FRONT + margin : y - (end - GAP) / 2];
    return { one, at: [px - (one.low[0] + one.high[0]) / 2, py - (one.low[1] + one.high[1]) / 2, -one.low[2]] };
  })));
}
/** Whether there is so much room around everything on a bed. */
const hasRoom = (g, laid, wide) => laid.every(({ one, at }) => [0, 1].every((k) => { const [least, most] = k ? g.bed.y : g.bed.x; return one.low[k] + at[k] - wide >= least && one.high[k] + at[k] + wide <= most; }) && (!g.bed.round || Math.hypot(...[0, 1].map((k) => at[k] + (one.low[k] + one.high[k]) / 2)) + one.around + wide <= g.bed.x[1]));

const OPENS = {
  models: (host) => prepare(host),
  profile: (host, m) => { profile(host, m.machine); },
  jobs: (host, m) => { batch(host, m).then(() => host.closed(), (e) => host.closed(e.message)); },
};
const ACCEPT = ".stl,.obj,.3mf,model/stl,model/obj,model/3mf,application/octet-stream";
