// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Circuit boards: from Gerber and drill files to the G-code of a mill, which cuts round the copper,
// drills and cuts the board out; and from a list of parts to that of a machine with a needle, which
// takes them from their tapes and puts them on. It speaks to the app as every slicer does
// (`docs/slicer.md`, `web/slicer/frame.js`), and has an engine that is called as Cura's is
// (`worker.js`). `docs/board.md` is about all of it.
//
// `web/slicer/pack.py` puts this into one page with `files.js`, `web/slicer/engine.js`, `unpack.js`
// and `frame.js`.

const $ = (id) => document.getElementById(id);
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const many = (n, one, more = one + "s") => `${n} ${n === 1 ? one : more}`;
const number = (v) => String(+Number(v).toFixed(3));
function toast(text) { const t = $("toast"); t.textContent = text; t.classList.add("on"); setTimeout(() => t.classList.remove("on"), 4000); }
const spell = (s) => (s < 90 ? `${Math.max(1, Math.round(s))} s` : s < 5400 ? `${Math.round(s / 60)} min` : `${Math.floor(s / 3600)} h ${Math.round(s % 3600 / 60)} min`);

/** The engine, started once. `said(part)` hears how far it is with what it works out. */
let engine = null, said = () => {};
async function ready(host) {
  if (engine && !engine.dead) return engine;
  if (!ready.module) {
    const pieces = []; let long = 0;
    for await (const piece of host.pack()) { pieces.push(piece); long += piece.length; }
    const all = new Uint8Array(long); let at = 0;
    for (const piece of pieces) { all.set(piece, at); at += piece.length; }
    // length[4] ‖ {"name": [length of each block..]..} ‖ blocks, as `pack.py` has it.
    let from = 4 + new DataView(all.buffer).getUint32(0);
    const parts = JSON.parse(new TextDecoder().decode(all.subarray(4, from))), blocks = parts["engine.wasm"].map((size) => unlzma(all.subarray(from, from += size)));
    ready.module = await WebAssembly.compile(await new Blob(blocks).arrayBuffer());
    ready.address = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
  }
  engine = new Engine(ready.address);
  engine.worker.addEventListener("message", ({ data }) => { if (data.said !== undefined) said(data.said); });
  await engine.call("load", { module: ready.module });
  return engine;
}

// ------------------------------------------------------- what is known of a machine

const has = (machine, tool) => (machine.tools || [machine.kind]).includes(tool);
function keptIn(machine) { try { return JSON.parse(machine.profile || "{}"); } catch { return {}; } }
// Nothing here is a tool's: how far something goes through, how high above it a tool travels.
const HOW = { under: 0.2, safe: 3, near: 0.1, high: 0.6, wide: 3, apart: 40, pin: "", deep: 4, feel: "no", finds: "camera" };
const COPPER = { kind: "vee", width: "", angle: "", depth: "", feed: "", plunge: "", turns: "", reach: "", wide: "", over: 50 };
const CUTTER = { width: "", depth: "", feed: "", plunge: "", turns: "", reach: "" };
const DRILL = { width: "", depth: "", plunge: "", turns: "", reach: "" };
const JIG = { safe: "", fast: "", slow: "", accel: "", hold: "", settle: "", press: 0, shows: true, bx: "", by: "", bz: "" };
const TAPE = { name: "", thick: "", even: false, x: "", y: "", z: "", way: 0, apart: 4, lies: 0, count: "", tape: 8, to: 2 };
const BASE = { x: "", y: "", z: "", turn: 0 };
/** What is kept beside what a laser and a mill of the same machine know of their sheets: they share 3,000 bytes. */
const board = (machine) => { const { board: b = {} } = keptIn(machine); return { thick: b.thick ?? "", copper: { ...COPPER, ...b.copper }, cutter: { ...CUTTER, ...b.cutter }, drills: b.drills?.length ? b.drills.map((d) => ({ ...DRILL, ...d })) : [{ ...DRILL }], how: { ...HOW, ...b.how } }; };
const FLAT = Object.keys(TAPE);
const place = (machine) => { const { place: p = {} } = keptIn(machine); return { jig: { ...JIG, ...p.jig }, tapes: (p.tapes || []).map((t) => Object.fromEntries(FLAT.map((key, k) => [key, key === "even" ? !!t[k] : t[k] ?? TAPE[key]]))), bases: p.bases?.length ? p.bases.map(([x, y, z, turn]) => ({ x, y, z, turn })) : [{ ...BASE }] }; };
/** Which cameras a machine finds its way by. */
const sees = (machine) => machine?.sees || {};
/** How far the middle of a part is from the holes of its tape, by how wide that is, in millimetres: always the same (EIA-481). */
const HOLES = { 8: 3.5, 12: 5.5, 16: 7.5, 24: 11.5 }, HOLE = 1.5;
/** Where the hole beside the next part is, seen from there; on the other side if the tape's width is below zero. */
const holeOf = (t) => { const across = HOLES[Math.abs(t.tape)]; return across ? [Number(t.to), Math.sign(t.tape) * across, HOLE] : null; };
/** The holes are four millimetres from each other: which of them is beside the part so many further on. */
const holeAfter = (t, used) => { const to = (((Number(t.to) - used * Number(t.apart)) % 4) + 4) % 4; return +(to > 2.5 ? to - 4 : to).toFixed(3); };
const worth = (v) => (v === "" || typeof v === "boolean" || !Number.isFinite(Number(v)) ? v : +Number(v).toFixed(3));
const neat = (some) => Object.fromEntries(Object.entries(some).map(([key, v]) => [key, worth(v)]));
async function keep(host, i, what) {
  const text = JSON.stringify({ ...keptIn(host.machines()[i]), ...what });
  if (new TextEncoder().encode(text).length > 2900) throw new Error("There is no room for so many tapes on the machine");
  await host.keep(text, i);
}

// ---------------------------------------------------------------------- the screen

const STYLE = `<style>
  #board { position: fixed; inset: 0; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
  #board > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(2rem + env(safe-area-inset-bottom)); }
  #board .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; } #board .big { margin: 0; overflow-wrap: anywhere; }
  #board canvas { display: block; width: 100%; max-height: 26rem; object-fit: contain; margin-top: .9rem; border-radius: 1rem; background: var(--surface); border: 1px solid var(--line); padding: .8rem; }
  #board .two, #board .three { display: grid; gap: .6rem; align-items: end; grid-template-columns: 1fr 1fr; margin-top: .6rem; } #board .three { grid-template-columns: repeat(3, 1fr); }
  #board label > span { display: block; color: var(--muted); font-size: .88rem; margin-bottom: .2rem; } #board .kinds { margin: .5rem 0 0; }
  #board select { font: inherit; color: inherit; background: var(--sunk); border: 0; border-radius: .7rem; padding: .55rem .6rem; max-width: 100%; }
  #board .file { display: flex; gap: .8rem; align-items: center; justify-content: space-between; } #board .file span { overflow-wrap: anywhere; }
  #board .link { padding: 0; background: none; text-decoration: underline; } #board [aria-invalid="true"] { outline: 2px solid var(--brick); outline-offset: 2px; }
</style><div></div>`;
const chip = (what, value, label, on) => `<button data-${what}="${esc(value)}" aria-pressed="${!!on}">${esc(label)}</button>`;
const reach = (made, path) => { const keys = path.split("."), last = keys.pop(); return [keys.reduce((at, key) => at?.[key], made), last]; };

/** Every number that is asked for: what it is called, and from where to where it may be. */
const ASKS = {
  thick: ["Thick, mm", 0.2, 10],
  "copper.width": ["Width at the tip, mm", 0, 3], "copper.angle": ["Angle, °", 5, 170], "copper.depth": ["How deep, mm", 0.01, 1], "copper.reach": ["Cutting length, mm", 0.05, 100],
  "copper.feed": ["Feed, mm/min", 1, 50000], "copper.plunge": ["Plunge, mm/min", 1, 50000], "copper.turns": ["Turns a minute", 1, 200000], "copper.wide": ["Bare round the copper, mm", 0, 100], "copper.over": ["Lines apart, % of what it cuts", 10, 90],
  "cutter.width": ["Width, mm", 0.1, 10], "cutter.depth": ["Depth of a pass, mm", 0.02, 10], "cutter.feed": ["Feed, mm/min", 1, 50000], "cutter.plunge": ["Plunge, mm/min", 1, 50000], "cutter.turns": ["Turns a minute", 1, 200000], "cutter.reach": ["Cutting length, mm", 0.5, 100],
  "drill.width": ["Width, mm", 0.1, 10], "drill.depth": ["At once, mm", 0.05, 20], "drill.plunge": ["Down, mm/min", 1, 50000], "drill.turns": ["Turns a minute", 1, 200000], "drill.reach": ["Length, mm", 0.5, 100],
  "how.under": ["Below the stock, mm", 0, 5], "how.safe": ["Travels above it, mm", 0.5, 100], "how.near": ["A drill may be off by, mm", 0, 0.5],
  "how.high": ["Bridges: height, mm", 0, 10], "how.wide": ["Bridges: width, mm", 0, 50], "how.apart": ["Bridges: how far apart, mm", 10, 1000],
  "how.pin": ["Width of the two holes, mm", 0.5, 10], "how.deep": ["Into what is below, mm", 0.5, 30],
  "jig.safe": ["Height to go across, mm", 1, 200], "jig.fast": ["Across, mm/min", 1, 100000], "jig.slow": ["The last bit down, mm/min", 1, 20000], "jig.accel": ["Speeding up, mm/s²", 1, 50000],
  "jig.hold": ["On a part before it takes it, ms", 0, 5000], "jig.settle": ["On the board before it leaves, ms", 0, 5000], "jig.press": ["Into the paste, mm", 0, 1], "jig.bx": ["X, mm", -2000, 2000], "jig.by": ["Y, mm", -2000, 2000], "jig.bz": ["Z, mm", -200, 200],
  "mark.x": ["X, mm", 0, 1000], "mark.y": ["Y, mm", 0, 1000], "mark.wide": ["Width, mm", 0.3, 6],
  "tape.thick": ["How thick a part is, mm", 0.05, 30], "tape.x": ["X, mm", -2000, 2000], "tape.y": ["Y, mm", -2000, 2000], "tape.z": ["Top of the part, Z", -200, 200], "tape.apart": ["To the next, mm", 0.5, 200], "tape.lies": ["Lies turned by, °", -360, 360], "tape.count": ["How many are left", 0, 100000], "tape.to": ["On to the nearest hole, mm", -2, 4],
  "base.x": ["X, mm", -2000, 2000], "base.y": ["Y, mm", -2000, 2000], "base.z": ["Top of it, Z", -200, 200], "base.turn": ["Turned by, °", -360, 360],
  "corner.0": ["X, mm", -5000, 5000], "corner.1": ["Y, mm", -5000, 5000], "size.0": ["Along X, mm", 1, 1000],
};
const askOf = (path) => ASKS[path] || ASKS[path.replace(/^drills\.\d+/, "drill").replace(/^tapes\.\d+/, "tape").replace(/^bases\.\d+/, "base").replace(/^marks\.\d+/, "mark")];
function field(made, path, more = "") {
  const [at, key] = reach(made, path);
  return `<label><span>${askOf(path)[0]}</span><input type="text" inputmode="decimal" data-at="${path}" value="${esc(at[key] ?? "")}" autocomplete="off" ${more} ${made.missed === path ? 'aria-invalid="true"' : ""}></label>`;
}
/** The first of these that is missing, or cannot be: which, and in words. */
function wrongIn(made, paths, of = "") {
  for (const path of paths) {
    const [at, key] = reach(made, path), [label, low, high] = askOf(path), v = Number(at[key]);
    if (at[key] === "" || !(v >= low && v <= high)) return [path, `${of ? `${of}: ` : ""}“${label}” is from ${low} to ${high}.`];
  }
  return null;
}

const SIDES = { front: "Front side", back: "Back side", edge: "Edge of the board", holes: "Holes", other: "Leave it out" };
const DEAD = [[0, 0, 0, 0], [184, 112, 56, 255], [226, 188, 146, 255], [52, 104, 78, 255], [20, 22, 24, 255], [226, 38, 28, 255]];

function openThings(host, files = null, i = null) {
  const root = document.createElement("div");
  root.id = "board"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", "Circuit board");
  root.innerHTML = STYLE;
  const body = root.lastElementChild;
  const made = { name: "Board", files: [], list: null, mode: "mill", i: 0, sides: "", copies: [1, 1], ...board({}), jig: { ...JIG }, tapes: [], bases: [{ ...BASE }], back: false, corner: ["", ""], size: ["", ""], marks: [], problem: "", missed: "", busy: null, plan: null, done: null, more: false, picking: files === null };
  const machine = () => host.machines()[made.i], those = (tool) => host.machines().map((station, i) => ({ station, i })).filter(({ station }) => has(station, tool));
  const choose = (i) => { made.i = i; const m = machine(); if (m && made.mode === "mill") Object.assign(made, board(m)); else if (m) Object.assign(made, place(m)); };
  let shown = false;

  // ------------------------------------------------------------ files

  async function add(some) {
    let first = "";
    try {
      const board = await ready(host), all = [];
      for (const file of some) {
        const data = new Uint8Array(await file.arrayBuffer());
        first ||= file.name;
        if (/\.zip$/i.test(file.name)) all.push(...(await unzip(data)).map((one) => ({ ...one, packed: true }))); else all.push({ name: file.name, data });
      }
      for (const { name, data, packed } of all) {
        const text = new TextDecoder().decode(data);
        if (isList(name, text)) { try { made.list = { name, ...partsOf(name, text) }; } catch (e) { if (!packed) throw new Error(`${name}: ${e.message}`); } continue; }
        try {
          const one = await board.call("read", data);
          one.is = one.what === "inner" ? "other" : one.what || (one.drill ? "holes" : byName(name));
          one.name = name; one.said = !!one.what;
          one.look = one.drill ? null : await board.call("seen", { id: one.id, most: 700 });
          made.files.push(one);
        // What else is in an archive is of no matter: drawings, and what a shop has to know.
        } catch (e) { if (!packed) throw new Error(`${name}: ${e.message}`); if (/gerber|\.g[a-z]{2}$|\.drl$/i.test(name)) toast(`${name}: ${e.message}`); }
      }
      if (!made.files.length && !made.list) throw new Error("There is nothing of a circuit board in it");
    } catch (e) { if (shown) return toast(e.message); return leave(`${first || "The file"}: ${e.message}`.replace(/^(.+?): \1/, "$1")); }
    made.name = first.replace(/\.[^.]+$/, "").replace(/[-_. ]*(F|B)?[_.]?(Cu|Edge_Cuts|PTH|NPTH|gerbers?)$/i, "").replace(/_+/g, " ").trim() || "Board";
    const mills = those("mill"), needles = those("needle"), copper = made.files.some((f) => ["front", "back", "edge", "holes"].includes(f.is));
    made.modes = [copper && mills.length && ["mill", "Mill the board"], made.list && needles.length && ["put", "Put its parts on"]].filter(Boolean);
    if (!made.modes.length) return leave(made.list && !copper ? "A list of parts is for a machine with a needle, and there is none here" : copper && !mills.length ? "Circuit boards are cut by a mill, and there is none here" : "There is no copper, no edge and no hole in it");
    if (!shown) { made.mode = made.modes[0][0]; choose(those(made.mode === "mill" ? "mill" : "needle")[0].i); }
    const is = (what) => made.files.some((f) => f.is === what);
    made.sides = is("front") && is("back") ? "back" : is("back") ? "back" : "front";
    if (made.list && !shown) {
      const { parts, corner, size } = made.list, edge = made.files.find((f) => f.is === "edge"), known = corner || edge?.middle[0], wide = size || (edge && [0, 1].map((k) => edge.middle[1][k] - edge.middle[0][k]));
      made.corner = known ? known.map(number) : ["", ""]; made.size = wide ? wide.map(number) : ["", ""];
      made.back = parts.filter((p) => p.smd && p.back).length > parts.filter((p) => p.smd && !p.back).length;
      findMarks();
    }
    if (!shown) { document.body.append(root); shown = true; }
    render();
  }
  /** The two marks that are furthest from each other: what says so in the list, or else holes. */
  function findMarks() {
    const wide = Number(made.size[0]) || 0, corner = made.corner.map(Number), side = (at) => { const x = at[0] - corner[0], y = at[1] - corner[1]; return [made.back ? wide - x : x, y]; };
    const said = made.list ? made.list.parts.filter((p) => p.mark && p.back === made.back).map((p) => ({ at: side(p.at), wide: p.mark, name: p.ref })) : [];
    const some = said.length > 1 ? said : holes().filter((h) => h.wide >= 0.5 && h.wide <= 5 && h.from.every((v, k) => v === h.to[k])).map((h) => ({ at: side(h.from), wide: h.wide, name: "" }));
    let best = null;
    for (const [k, a] of some.slice(0, 400).entries()) for (const b of some.slice(k + 1, 400)) { const far = Math.hypot(a.at[0] - b.at[0], a.at[1] - b.at[1]); if (far > (best?.far ?? 5)) best = { far, two: [a, b] }; }
    made.marked = best ? (said.length > 1 ? `The file has ${said.length === 2 ? "two" : many(said.length, "mark")} for that: ${best.two.map((m) => m.name).join(" and ")}.` : "The file has no marks for that, so these are two of its holes.") : "";
    made.marks = (best?.two || [{ at: ["", ""], wide: "" }, { at: ["", ""], wide: "" }]).map(({ at, wide }) => ({ x: at[0] === "" ? "" : number(at[0]), y: at[1] === "" ? "" : number(at[1]), wide: wide === "" ? "" : number(wide) }));
  }
  const idOf = (what) => made.files.find((f) => f.is === what)?.id || 0;
  const holes = () => made.files.filter((f) => f.is === "holes").flatMap((f) => f.holes);

  // ------------------------------------------------------- what it looks like

  /** The files on top of each other, before anything is worked out. */
  function drawn(canvas) {
    const shows = made.sides === "back" ? ["back"] : ["front"], some = made.files.filter((f) => [...shows, "edge"].includes(f.is) && f.look), all = [...some, ...made.files.filter((f) => f.is === "holes" && f.holes.length)];
    if (!all.length) return canvas.remove();
    const low = [0, 1].map((k) => Math.min(...all.map((f) => f.low[k]))), high = [0, 1].map((k) => Math.max(...all.map((f) => f.high[k]))), scale = 700 / Math.max(high[0] - low[0], high[1] - low[1], 1), w = canvas.width = Math.ceil((high[0] - low[0]) * scale) + 20, h = canvas.height = Math.ceil((high[1] - low[1]) * scale) + 20, pen = canvas.getContext("2d"), mirror = made.sides === "back";
    if (mirror) { pen.translate(w, 0); pen.scale(-1, 1); }
    const to = ([x, y]) => [10 + (x - low[0]) * scale, h - 10 - (y - low[1]) * scale];
    for (const { is, look } of some) {
      const [r, g, b] = is === "edge" ? [90, 96, 104] : DEAD[1], dots = new ImageData(look.nx, look.ny);
      look.dots.forEach((on, k) => { if (on) dots.data.set([r, g, b, 255], 4 * ((look.ny - 1 - Math.floor(k / look.nx)) * look.nx + k % look.nx)); });
      const one = document.createElement("canvas"); one.width = look.nx; one.height = look.ny; one.getContext("2d").putImageData(dots, 0, 0);
      const [x, y] = to([look.low[0], look.low[1] + look.ny * look.step]);
      pen.drawImage(one, x, y, look.nx * look.step * scale, look.ny * look.step * scale);
    }
    pen.lineCap = "round"; pen.strokeStyle = "rgb(20 22 24)";
    for (const { from, to: end, wide } of holes()) { pen.lineWidth = Math.max(1.5, wide * scale); pen.beginPath(); pen.moveTo(...to(from)); const [x, y] = to(end); pen.lineTo(x + 0.01, y); pen.stroke(); }
  }
  function pictured(canvas, { nx, ny, dots }) {
    canvas.width = nx; canvas.height = ny;
    const all = new ImageData(nx, ny);
    dots.forEach((dot, k) => all.data.set(DEAD[dot], 4 * ((ny - 1 - Math.floor(k / nx)) * nx + k % nx)));
    canvas.getContext("2d").putImageData(all, 0, 0);
  }

  // ----------------------------------------------------------------- milling

  const byEye = () => !!sees(machine()).down && made.how.finds !== "pins", isTwo = () => made.sides === "both", cuts = () => made.sides && made.sides !== "none";
  function millFields() {
    const sizes = new Map(); for (const h of holes()) { const key = `${number(h.wide)}${h.from.some((v, k) => v !== h.to[k]) ? " slot" : ""}`; sizes.set(key, (sizes.get(key) || 0) + 1); }
    const wanted = [...sizes].sort((a, b) => parseFloat(a[0]) - parseFloat(b[0])).map(([key, n]) => (key.endsWith("slot") ? `${many(n, "slot")} ${parseFloat(key)} mm wide` : `${n} of ${key} mm`)).join(", "), there = (what) => made.files.some((f) => f.is === what), c = made.copper;
    return `<div class="group">${made.files.map((f, k) => (f.is === "other" && f.said ? "" : `<div class="file"><span>${esc(f.name)}</span><select data-file="${k}" aria-label="What ${esc(f.name)} is">${Object.entries(SIDES).filter(([is]) => (f.drill ? ["holes", "other"] : ["front", "back", "edge", "other", ...(f.holes.length ? ["holes"] : [])]).includes(is)).map(([is, label]) => `<option value="${is}" ${f.is === is ? "selected" : ""}>${label}</option>`).join("")}</select></div>`)).join("")}</div>
      <div class="group"><div><p>Which copper is cut</p><div class="kinds" role="group" aria-label="Which copper is cut">${[["front", "The front"], ["back", "The back"], ["both", "Both sides"]].filter(([is]) => (is === "both" ? there("front") && there("back") : there(is))).map(([is, label]) => chip("sides", is, label, made.sides === is)).join("")}${chip("sides", "none", "None", made.sides === "none")}</div>
          ${made.sides === "back" ? `<p class="small muted" style="margin-top:.5rem">You see it from the back, as it lies on the machine: the other way round than in the program that it was drawn with.</p>` : ""}</div>
        ${["X", "Y"].map((axis, k) => `<div class="row"><div class="grow">How many along ${axis}</div><span class="stepper"><button data-copies="${k},-1" aria-label="Fewer along ${axis}">−</button><output>${made.copies[k]}</output><button data-copies="${k},1" aria-label="More along ${axis}">+</button></span></div>`).join("")}
        <div><p>The stock</p><div class="two">${field(made, "thick")}</div></div></div>
      ${cuts() ? `<div class="group"><div><p>What cuts the copper</p><div class="kinds" role="group" aria-label="What cuts the copper">${chip("copper", "vee", "V-bit", c.kind === "vee")}${chip("copper", "flat", "End mill", c.kind !== "vee")}</div>
          <div class="two">${(c.kind === "vee" ? ["width", "angle"] : ["width"]).concat("depth", "wide", "turns", "feed", "plunge", "reach", ...(made.more ? ["over"] : [])).map((key) => field(made, `copper.${key}`)).join("")}</div>
          <p class="small muted" style="margin-top:.6rem">${wideWords()}</p></div>
        <div><p>How even is it?</p><div class="kinds" role="group" aria-label="How even is it">${chip("feel", "no", "Even enough", made.how.feel === "no")}${chip("feel", "yes", "Touch it first", made.how.feel === "yes")}</div><p class="small muted" style="margin-top:.5rem">${made.how.feel === "yes" ? "Before it cuts, the tool touches the copper in many places, and follows it from then on. For that the touch plate's wire goes on the copper and the other one on the tool, and neither spindle nor stock may be connected to anything else." : "A cut 0.1 mm deep needs copper that is even to a few hundredths. Boards are not, unless they are held down flat."}</p></div></div>` : ""}
      ${wanted ? `<div class="group"><div><p>Drills</p><p class="small muted">The board has ${wanted}. A hole that none of these is right for is milled, if the end mill below is narrow enough.</p></div>
        ${made.drills.map((d, n) => `<div><div class="two" style="margin-top:0">${["width", "reach", "depth", "plunge", "turns"].map((key) => field(made, `drills.${n}.${key}`)).join("")}<button class="side" data-drop-drill="${n}">Without this one</button></div></div>`).join("")}
        <div><button class="side" data-more-drills>Add a drill</button></div></div>` : ""}
      <div class="group"><div><p>End mill</p><p class="small muted">It cuts the board out, and mills holes. Leave its width empty if there is none.</p><div class="two">${["width", "reach", "depth", "turns", "feed", "plunge"].map((key) => field(made, `cutter.${key}`)).join("")}</div></div>
        ${isTwo() ? `<div><p>Turning it over</p>${sees(machine()).down ? `<div class="kinds" role="group" aria-label="How it finds the board again">${chip("finds", "camera", "The camera finds it", byEye())}${chip("finds", "pins", "On pins", !byEye())}</div>` : ""}<p class="small muted" style="margin-top:.4rem">${byEye() ? "Two holes are drilled beside the board. Once it is turned over the camera looks where they are, and the back is cut where it belongs, however it lies. One of the drills has to be that wide, and wide enough to be seen: a millimetre is." : "Two holes beside the board, right through and into what is under it. One of the drills has to be as wide as your pins."}</p><div class="two">${field(made, "how.pin")}${byEye() ? "" : field(made, "how.deep")}</div></div>` : ""}
        <div><button class="link" data-more aria-expanded="${made.more}">${made.more ? "Fewer settings" : "More settings"}</button>${made.more ? `<div class="two">${["under", "safe", "near", "high", "wide", "apart"].map((key) => field(made, `how.${key}`)).join("")}</div><p class="small muted" style="margin-top:.5rem">The board hangs on bridges until you break it out. With a height of 0 there are none, and it has to be stuck down.</p>` : ""}</div></div>
      <p class="small muted" style="margin-top:.8rem">How deep and how fast is up to your tools and how stiff your machine is, so it is left to you. Whoever makes them has a table to begin with. Glass fibre dust is bad for the lungs: suck it away or keep it wet. All of this is remembered.</p>`;
  }
  /** How wide the tool cuts, once that is known. */
  function wideWords() {
    const { kind, width, angle, depth } = made.copper, all = [width, ...(kind === "vee" ? [angle, depth] : [])];
    if (all.some((v) => v === "" || !(Number(v) >= 0))) return kind === "vee" ? "A V-bit cuts wider the deeper it goes. The copper of most boards is 0.035 mm thick." : "The copper of most boards is 0.035 mm thick.";
    const cut = kind === "vee" ? Number(width) + 2 * Number(depth) * Math.tan(Number(angle) * Math.PI / 360) : Number(width);
    return `It cuts ${number(cut)} mm wide, so tracks have to be at least that far apart. “Bare” is how much goes round the copper that stays: 100 takes all of it away.`;
  }
  function wrongToMill() {
    const paths = [], some = holes().length > 0;
    if (!cuts() && !some && !idOf("edge")) return ["", "There is nothing left to cut."];
    const drills = some ? made.drills.map((d, n) => [d, n]).filter(([d]) => Object.values(d).some((v) => v !== "")) : [], cutter = made.cutter.width !== "";
    paths.push("thick");
    if (cuts()) paths.push(...["width", ...(made.copper.kind === "vee" ? ["angle"] : []), "depth", "wide", "turns", "feed", "plunge", "reach", "over"].map((key) => `copper.${key}`));
    for (const [, n] of drills) paths.push(...["width", "reach", "depth", "plunge", "turns"].map((key) => `drills.${n}.${key}`));
    if (cutter) paths.push(...Object.keys(CUTTER).map((key) => `cutter.${key}`));
    paths.push(...["under", "safe", "near", "high", "wide", "apart"].map((key) => `how.${key}`), ...(isTwo() ? ["how.pin", ...(byEye() ? [] : ["how.deep"])] : []));
    const bad = wrongIn(made, paths);
    if (bad) { if (/^how\.(under|safe|near|high|wide|apart)$/.test(bad[0])) made.more = true; return bad; }
    if (made.copper.kind !== "vee" && cuts() && Number(made.copper.width) < 0.05) return ["copper.width", "An end mill is at least 0.05 mm wide."];
    const most = machine().spindle;
    for (const path of paths.filter((p) => p.endsWith(".turns"))) { const [at, key] = reach(made, path); if (most && Number(at[key]) > most) return [path, `${machine().name} turns ${most} times a minute at most.`]; }
    if (!cuts() && !drills.length && !cutter) return ["cutter.width", "There has to be a tool."];
    if (isTwo() && !drills.some(([d]) => Math.abs(d.width - made.how.pin) < 0.01)) return ["how.pin", `One of the drills has to be as wide as the ${byEye() ? "two holes" : "pins"}.`];
    return null;
  }
  async function workOut() {
    const board = await ready(host), n = (some) => Object.fromEntries(Object.entries(some).map(([key, v]) => [key, key === "kind" ? v : Number(v)])), how = n({ ...made.how, feel: 0, finds: 0 });
    const plan = await board.call("mill", {
      front: ["front", "both"].includes(made.sides) ? idOf("front") : 0, back: ["back", "both"].includes(made.sides) ? idOf("back") : 0, edge: made.cutter.width === "" ? 0 : idOf("edge"), holes: made.files.filter((f) => f.is === "holes").map((f) => f.id),
      how: { thick: Number(made.thick), under: how.under, safe: how.safe, near: how.near, copies: made.copies }, bridges: how.high > 0 && how.wide > 0 ? how : null, pins: isTwo() ? { width: how.pin, deep: byEye() ? 0 : how.deep, seen: byEye() } : null,
      feels: cuts() && made.how.feel === "yes" ? [7, 7] : null, copper: cuts() ? { ...n(made.copper), wide: Number(made.copper.wide) >= 100 ? 1e6 : Number(made.copper.wide), over: Number(made.copper.over) / 100 } : null,
      cutter: made.cutter.width === "" ? null : n(made.cutter), drills: made.drills.filter((d) => d.width !== "").map(n),
    });
    const text = new TextDecoder().decode((await board.call("gcode", { name: made.name })).subarray(0, 4000));
    plan.names = [...text.matchAll(/^; tool \d+ = (.*)$/gm)].map((m) => m[1]);
    plan.looks = [await board.call("look", 0), await board.call("look", 1)];
    made.plan = plan;
  }
  function millWords() {
    const { plan } = made, out = [], short = plan.work.map((w, k) => [w, plan.names[k]]).filter(([w]) => w.deep > w.reach + 0.01), [w, h] = plan.stock, size = machine().size;
    if (short.length) out.push([true, `${short.map(([w, name]) => `The ${name} would go ${number(w.deep)} mm deep, and is ${number(w.reach)} mm long.`).join(" ")} Take a longer one.`]);
    if (w > size[0] || h > size[1]) out.push([true, `It takes ${Math.ceil(w)} × ${Math.ceil(h)} mm, and ${machine().name} goes ${Math.round(size[0])} × ${Math.round(size[1])} mm.`]);
    if (plan.joined.length) out.push([false, `In red: copper that should not be joined still is, ${plan.joined.length === 500 ? "in 500 places or more" : plan.joined.length === 1 ? "in one place" : `in ${plan.joined.length} places`}. The gaps there are narrower than what the tool cuts. Take a finer one, go less deep, or draw the tracks further apart.`]);
    if (plan.left.length) out.push([false, `Not made: ${plan.left.map(({ wide, count }) => `${many(count, "hole")} of ${number(wide)} mm`).join(", ")}. No drill is near enough, and the end mill does not fit.`]);
    if (plan.narrow) out.push([false, "Something that is cut out of the board is narrower than the end mill, and stays."]);
    if (!idOf("edge")) out.push([false, "None of the files says where the board ends, so it is not cut out."]); else if (made.cutter.width === "") out.push([false, "Without an end mill it is not cut out."]);
    return out;
  }
  const notes = (all) => (all.length ? `<div class="needs ${all.some(([bad]) => bad) ? "bad" : ""}">${all.map(([, text]) => `<p class="small">${esc(text)}</p>`).join("")}</div>` : "");
  function millDone() {
    const { plan } = made, words = millWords(), stop = words.some(([bad]) => bad), sides = plan.looks.map((look, k) => [look, k]).filter(([look]) => look);
    return `${sides.map(([, k]) => `<canvas role="img" data-look="${k}" aria-label="The ${k ? "back" : "front"} as it comes out"></canvas><p class="muted small" style="margin-top:.6rem">The ${k ? "back, seen from there" : "front"}. Dark copper stays, light copper is left over, green is laid bare.</p>`).join("")}
      ${notes(words)}
      <div class="group"><div><p>About ${spell(plan.time)}</p><p class="muted small">${plan.names.map((name, k) => `${k + 1}. ${esc(name)}`).join("<br>")}</p></div>
        <div><p>The stock is at least ${Math.ceil(plan.stock[0])} × ${Math.ceil(plan.stock[1])} mm</p><p class="muted small">Zero is at its front left corner, on the copper. Touch every tool off on the copper: a tenth of a millimetre too low cuts twice as wide.${made.copies[0] * made.copies[1] > 1 ? ` There are ${made.copies[0] * made.copies[1]} boards on it.` : ""}</p></div>
        ${plan.work.some((w) => w.turned) ? `<div><p>Two sides</p><p class="muted small">The front goes first. Then the machine waits: ${byEye() ? "turn the stock over like a page, from left to right, and fix it about where it was, to within 3 mm. Blow the dust out of the two holes at the middle of the front and back edge: the camera looks for them." : "put pins into the two holes at the middle of the front and back edge, turn the stock over like a page, from left to right, and push it onto them."} The zero in X and Y stays. Touch the tool off again.</p></div>` : ""}</div>`;
  }

  // ------------------------------------------------------------ putting parts on

  const needle = () => machine()?.needle || {}, wide = () => Number(made.size[0]) || 0;
  /** The parts of the side that is up, and what kinds there are. */
  function wants() {
    if (!made.list) return { parts: [], sorts: [] };
    const parts = seenFrom(made.list, made.back, made.corner.map(Number), wide());
    return { parts, sorts: sortsOf(parts) };
  }
  const here = (what) => (machine()?.at ? `<button class="side" data-here="${what}">Where the needle is now</button>` : "");
  function putFields() {
    const { sorts } = wants(), names = [...new Set([...sorts.map((s) => s.name), ...made.tapes.map((t) => t.name)])].filter(Boolean), need = new Map(sorts.map((s) => [s.name, s.refs.length * made.bases.length])), turns = needle().turns;
    const backs = made.list?.parts.some((p) => p.back && p.smd), fronts = made.list?.parts.some((p) => !p.back && p.smd), through = made.list?.parts.filter((p) => !p.smd && !p.mark).length || 0;
    const open = sorts.filter((s) => !made.tapes.some((t) => t.name === s.name));
    return `${made.list ? `<div class="group"><div><p>${many(sorts.reduce((n, s) => n + s.refs.length, 0), "part")} of ${many(sorts.length, "kind")}</p><p class="small muted">${sorts.slice(0, 40).map((s) => `${s.refs.length} × ${esc(s.name)}`).join("<br>")}${through ? `<br>${many(through, "other")} ${through === 1 ? "has" : "have"} legs or no pads, and ${through === 1 ? "is" : "are"} left to you.` : ""}</p>
          ${backs && fronts ? `<div class="kinds" role="group" aria-label="Which side is up">${chip("back", "", "Front up", !made.back)}${chip("back", "1", "Back up", made.back)}</div>` : ""}
          ${made.back && made.list.isTable ? `<p class="small muted" style="margin-top:.5rem">Programs differ in how they count the angle of what is on the back. Look at the first part of each kind before the paste is on.</p>` : ""}</div>
        <div><p>Front left corner of the board in the file</p><p class="small muted">Seen from the front. ${made.list.corner || made.files.some((f) => f.is === "edge") ? "It is where the edge of the board is drawn." : "The list does not say where the board is: look in the program that it was drawn with, or add the file with its edge."}</p><div class="three">${field(made, "corner.0")}${field(made, "corner.1")}${made.back ? field(made, "size.0") : ""}</div></div></div>` : ""}
      ${sees(machine()).down && made.list ? `<h4 style="margin-top:1.2rem">Marks</h4><p class="small muted">${made.marked || "The file has nothing that the camera could look for."} It finds two round marks or holes on every board, so that has to lie only about where you say, to within 3 mm. Leave them empty to have the boards lie exactly there.</p>
      <div class="group">${made.marks.map((_, n) => `<div><div class="three" style="margin-top:0">${["x", "y", "wide"].map((key) => field(made, `marks.${n}.${key}`)).join("")}</div></div>`).join("")}<p class="small muted">From the front left corner of the board, as it lies.</p></div>` : ""}
      <h4 style="margin-top:1.2rem">Boards</h4><p class="small muted">Everything here is measured from the zero of the jig, that is the plate that boards and tapes are fixed on: the needle on its front left corner, touching it.</p>
      <div class="group">${made.bases.map((b, n) => `<div><p>${made.bases.length > 1 ? `Board ${n + 1}: its` : "Its"} front left corner</p><div class="two">${["x", "y", "z", "turn"].map((key) => field(made, `bases.${n}.${key}`)).join("")}</div><div class="actions" style="margin-top:.6rem">${here(`bases.${n}`)}${made.bases.length > 1 ? `<button class="side" data-drop-base="${n}">Without this one</button>` : ""}</div></div>`).join("")}<div><button class="side" data-more-bases>Another board</button></div></div>
      <h4 style="margin-top:1.2rem">Tapes</h4><p class="small muted">Pieces of tape with the cover off, or parts laid out in a row. ${turns ? "" : "The needle of this machine does not turn, so each part has to lie as it is on the board. The same kind can be in several tapes, each turned another way."}</p>
      <div class="group">${made.tapes.map((t, n) => `<div><label><span>What is in it</span><select data-at="tapes.${n}.name" ${made.missed === `tapes.${n}.name` ? 'aria-invalid="true"' : ""}><option value="">Choose…</option>${names.map((name) => `<option ${t.name === name ? "selected" : ""} value="${esc(name)}">${esc(name)}${need.has(name) ? ` (${need.get(name)} needed)` : ""}</option>`).join("")}</select></label>
          <div class="three">${["x", "y", "z"].map((key) => field(made, `tapes.${n}.${key}`)).join("")}</div><p class="small muted" style="margin-top:.4rem">The middle of the next part, on top.</p><div class="actions" style="margin-top:.4rem">${here(`tapes.${n}`)}</div>
          <p style="margin-top:.7rem" class="small">The ones after that are</p><div class="kinds" role="group" aria-label="Where the next parts are">${[[0, "to the right"], [90, "behind"], [180, "to the left"], [270, "in front"]].map(([way, label]) => chip("way", `${n},${way}`, label, Number(t.way) === way)).join("")}</div>
          <div class="two">${["apart", "count", "thick", "lies"].map((key) => field(made, `tapes.${n}.${key}`)).join("")}</div>
          <div class="kinds"><button data-even="${n}" aria-pressed="${!!t.even}">The same after half a turn</button></div>
          ${sees(machine()).down ? `<p style="margin-top:.7rem" class="small">How wide the tape is, for the camera to look at its holes</p><div class="kinds" role="group" aria-label="How wide the tape is">${[8, 12, 16, 24, 0].map((w) => chip("tape", `${n},${w}`, w ? `${w} mm` : "No holes", Math.abs(Number(t.tape)) === w)).join("")}</div>${Number(t.tape) ? `<div class="kinds" role="group" aria-label="Where its holes are">${[[1, "left"], [-1, "right"]].map(([side, label]) => chip("side", `${n},${side}`, `Holes on the ${label}`, Math.sign(t.tape) === side)).join("")}</div><div class="two">${field(made, `tapes.${n}.to`)}</div><p class="small muted" style="margin-top:.4rem">Seen along the way to the next part. The hole nearest to the next part is 2 mm further on in a new tape.</p>` : ""}` : ""}<div class="actions" style="margin-top:.6rem"><button class="side" data-drop-tape="${n}">Without this one</button></div></div>`).join("")}
        <div><button class="side" data-more-tapes>Add a tape</button>${open.length > 1 ? ` <button class="side" data-all-tapes>One for each of ${open.length} kinds</button>` : ""}<p class="small muted" style="margin-top:.6rem">“Lies turned by” is how it lies compared with how the program that the board was drawn with has it at 0°, against the clock.</p></div></div>
      <div class="group"><div><p>How it goes</p><div class="two">${["safe", "fast", "slow", "accel", "hold", "settle", "press"].map((key) => field(made, `jig.${key}`)).join("")}</div>
          <p class="small muted" style="margin-top:.6rem">${needle().vacuum ? "The vacuum goes on above the tape, and off on the board." : "Nothing switches the vacuum here, so it is always on: turn it down until the paste holds a part better than the needle does."}</p></div>
        ${sees(machine()).up ? `<div><p>Where bad parts are dropped</p><p class="small muted">The camera looks at every part from below. What hangs wrong, or is another size than those before it, is dropped here, from this height. Without a place it stops and asks you.</p><div class="three">${["bx", "by", "bz"].map((key) => field(made, `jig.${key}`)).join("")}</div><div class="actions" style="margin-top:.4rem">${here("bin")}</div></div>` : ""}
        <div class="row"><div class="grow"><p>Show every place first</p><p class="small muted">It goes to the corner of each board and to each tape, and waits for you</p></div><button class="side" role="switch" aria-checked="${!!made.jig.shows}" aria-label="Show every place first" data-shows>${made.jig.shows ? "On" : "Off"}</button></div></div>`;
  }
  const isMarked = () => made.marks.some((m) => Object.values(m).some((v) => v !== "")), isBinned = () => [made.jig.bx, made.jig.by, made.jig.bz].some((v) => v !== "");
  function wrongToPut() {
    const paths = made.list ? ["corner.0", "corner.1", ...(made.back ? ["size.0"] : [])] : [];
    made.bases.forEach((_, n) => paths.push(...["x", "y", "z", "turn"].map((key) => `bases.${n}.${key}`)));
    const bad = wrongIn(made, paths);
    if (bad) return bad;
    for (const [n, t] of made.tapes.entries()) { if (!t.name) return [`tapes.${n}.name`, "Say what is in the tape."]; const bad = wrongIn(made, ["x", "y", "z", "apart", "count", "thick", "lies"].map((key) => `tapes.${n}.${key}`), t.name); if (bad) return bad; }
    if (made.list && !made.tapes.length) return ["", "There has to be a tape, or parts laid out in a row."];
    const seen = sees(machine());
    if (seen.down) for (const [n, t] of made.tapes.entries()) if (Number(t.tape)) { const bad = wrongIn(made, [`tapes.${n}.to`], t.name); if (bad) return bad; }
    if (seen.down && made.list && isMarked()) { const bad = wrongIn(made, made.marks.flatMap((_, n) => ["x", "y", "wide"].map((key) => `marks.${n}.${key}`)), "The marks"); if (bad) return bad; }
    return wrongIn(made, ["safe", "fast", "slow", "accel", "hold", "settle", "press", ...(seen.up && isBinned() ? ["bx", "by", "bz"] : [])].map((key) => `jig.${key}`));
  }
  async function putOut() {
    const seen = sees(machine()), marks = seen.down && isMarked() ? made.marks.map((m) => [m.x, m.y, m.wide].map(Number)) : [];
    const { parts, sorts } = wants(), names = [...new Set([...sorts.map((s) => s.name), ...made.tapes.map((t) => t.name)])], of = (name) => names.indexOf(name), jig = Object.fromEntries(Object.entries(made.jig).map(([key, v]) => [key, Number(v)]));
    const tapes = made.tapes.map((t) => ({ sort: of(t.name), at: [t.x, t.y, t.z].map(Number), way: Number(t.way), apart: Number(t.apart), lies: Number(t.lies), count: Math.floor(Number(t.count)), hole: seen.down ? holeOf(t) : null }));
    const job = { name: made.name, sorts: names.map((name) => { const t = made.tapes.find((t) => t.name === name); return { name, thick: Number(t?.thick || 0), even: !!t?.even }; }), tapes, bases: made.bases.map((b) => ({ at: [b.x, b.y, b.z].map(Number), turn: Number(b.turn), marks })), parts: parts.map((p) => ({ sort: of(p.sort), at: p.at, turn: p.turn })), jig: { ...jig, turns: !!needle().turns, switched: !!needle().vacuum, up: !!seen.up, down: !!seen.down, waste: seen.up && isBinned() ? [made.jig.bx, made.jig.by, made.jig.bz].map(Number) : null } };
    made.done = { ...await (await ready(host)).call("put", job), job, parts };
  }
  function putWords() {
    const { done } = made, out = [], size = machine().size, of = (why) => done.left.filter((l) => l.why === why), kinds = (some) => [...new Set(some.map((l) => done.parts[l.part].sort))];
    const none = of("none"), empty = of("empty"), turned = of("turned");
    if (!done.made) out.push([true, "None of the parts can be put on like this."]);
    if (done.high[0] - done.low[0] > size[0] || done.high[1] - done.low[1] > size[1]) out.push([true, `${machine().name} does not get that far: it goes ${Math.round(size[0])} × ${Math.round(size[1])} mm, and this takes ${Math.ceil(done.high[0] - done.low[0])} × ${Math.ceil(done.high[1] - done.low[1])}.`]);
    if (empty.length) out.push([false, `Not enough of ${kinds(empty).map((name) => `${name}: ${empty.filter((l) => done.parts[l.part].sort === name).length} missing`).join("; ")}.`]);
    if (turned.length) out.push([false, `They lie the wrong way round, and the needle does not turn: ${kinds(turned).map((name) => { const some = turned.filter((l) => done.parts[l.part].sort === name); return `${name} for ${[...new Set(some.map((l) => done.parts[l.part].ref))].slice(0, 6).join(", ")}, which takes a tape that lies turned by ${[...new Set(some.map((l) => number(((done.parts[l.part].turn + Number(made.bases[l.base].turn)) % 360 + 360) % 360)))].join("° or ")}°`; }).join("; ")}.`]);
    if (none.length) out.push([false, `In no tape, and left to you: ${kinds(none).join(", ")}.`]);
    return out;
  }
  function putDone() {
    const { done } = made, words = putWords();
    return `<canvas role="img" data-jig aria-label="Where parts come from and go to, seen from above"></canvas><p class="muted small" style="margin-top:.6rem">The jig from above, with its zero at the front left. In red is what is not put on.</p>${notes(words)}
      <div class="group"><div><p>${many(done.made, "part")} in about ${spell(done.time)}</p><p class="muted small">${done.used.map((n, k) => (n ? `${n} × ${esc(made.tapes[k].name)}` : "")).filter(Boolean).join("<br>")}</p></div>
        ${done.job.jig.up || done.job.jig.down ? `<div><p>By sight</p><p class="muted small">${[done.job.jig.down && `The camera beside the needle finds ${[done.job.bases[0]?.marks.length && "every board by its marks", done.job.tapes.some((t) => t.hole) && "the tapes by their holes"].filter(Boolean).join(" and ") || "nothing here: there are neither marks nor holes"}.`, done.job.jig.up && "The one that looks up sees every part, which is turned and moved until it hangs right."].filter(Boolean).join(" ")} You can close the app meanwhile.</p></div>` : ""}
        <div><p>The lowest parts go on first</p><p class="muted small">Zero is where the needle touches the front left corner of the jig. Once this is in the queue, the tapes here are counted on by what it takes. If you give it up half way, put the place of the next part and the number that is left right again.</p></div></div>`;
  }
  function jigged(canvas) {
    const { job, left } = made.done, turned = (b, [x, y]) => { const a = b.turn * Math.PI / 180; return [b.at[0] + x * Math.cos(a) - y * Math.sin(a), b.at[1] + x * Math.sin(a) + y * Math.cos(a)]; }, size = made.size.map(Number), dots = [[0, 0]];
    const boards = job.bases.map((b, n) => { const edge = size[0] && size[1] ? [[0, 0], [size[0], 0], size, [0, size[1]]].map((p) => turned(b, p)) : [b.at]; const parts = job.parts.map((p, k) => ({ at: turned(b, p.at), turn: b.turn + p.turn, bad: left.some((l) => l.base === n && l.part === k) })); dots.push(...edge, ...parts.map((p) => p.at)); return { edge, parts }; });
    const tapes = job.tapes.map((t) => { const a = t.way * Math.PI / 180, all = Array.from({ length: Math.min(t.count, 200) }, (_, k) => [t.at[0] + k * t.apart * Math.cos(a), t.at[1] + k * t.apart * Math.sin(a)]); dots.push(...all); return all; });
    const low = [0, 1].map((k) => Math.min(...dots.map((p) => p[k])) - 3), high = [0, 1].map((k) => Math.max(...dots.map((p) => p[k])) + 3), scale = 1000 / Math.max(high[0] - low[0], high[1] - low[1]), pen = (canvas.width = (high[0] - low[0]) * scale, canvas.height = (high[1] - low[1]) * scale, canvas.getContext("2d")), to = ([x, y]) => [(x - low[0]) * scale, canvas.height - (y - low[1]) * scale], colour = (name) => getComputedStyle(document.body).getPropertyValue(name);
    pen.lineWidth = 2; pen.strokeStyle = colour("--ink"); pen.beginPath(); pen.moveTo(...to([0, 6 / scale * 4])); pen.lineTo(...to([0, 0])); pen.lineTo(...to([6 / scale * 4, 0])); pen.stroke();
    for (const { edge, parts } of boards) {
      pen.beginPath(); edge.forEach((p, k) => pen[k ? "lineTo" : "moveTo"](...to(p))); pen.closePath(); pen.fillStyle = "rgb(52 104 78 / .25)"; pen.fill(); pen.strokeStyle = "rgb(52 104 78)"; pen.stroke();
      for (const { at, turn, bad } of parts) { const [x, y] = to(at), r = Math.max(4, 0.6 * scale), a = turn * Math.PI / 180; pen.strokeStyle = pen.fillStyle = bad ? colour("--brick") : colour("--ink"); pen.beginPath(); pen.arc(x, y, r / 2, 0, 7); pen.fill(); pen.beginPath(); pen.moveTo(x, y); pen.lineTo(x + 1.6 * r * Math.cos(a), y - 1.6 * r * Math.sin(a)); pen.stroke(); }
    }
    tapes.forEach((all, k) => { const used = made.done.used[k]; all.forEach((p, n) => { const [x, y] = to(p), r = Math.max(3, 0.5 * scale); pen.strokeStyle = colour("--ink"); pen.fillStyle = "rgb(184 112 56)"; pen.beginPath(); pen.rect(x - r, y - r, 2 * r, 2 * r); if (n < used) pen.fill(); pen.stroke(); }); });
  }

  // ------------------------------------------------------------------- all of it

  function render() {
    const at = root.scrollTop, done = made.plan || made.done, group = those(made.mode === "mill" ? "mill" : "needle"), busy = made.busy, stop = made.plan ? millWords().some(([bad]) => bad) : made.done && putWords().some(([bad]) => bad);
    body.innerHTML = made.picking ? `<div class="top"><h3 class="big">Tapes and boards</h3><button class="side" data-leave>Cancel</button></div>${putFields()}<p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p><div class="actions"><button class="main" data-save ${busy ? "disabled" : ""}>Save</button></div>`
      : done ? `<div class="top"><h3 class="big">${esc(made.name)}</h3><button class="side" data-change>Change</button></div>${made.plan ? millDone() : putDone()}<p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p><div class="actions"><button class="main" data-put ${busy || stop ? "disabled" : ""}>${busy ? `Sending… ${Math.floor(busy.part * 100)}%` : "Add to the queue"}</button></div>`
        : `<div class="top"><h3 class="big">${esc(made.name)}</h3><button class="side" data-leave>Cancel</button></div>
        ${made.modes?.length > 1 ? `<div class="kinds" role="group" aria-label="What to do">${made.modes.map(([mode, label]) => chip("mode", mode, label, made.mode === mode)).join("")}</div>` : ""}
        ${made.mode === "mill" ? `<canvas role="img" data-files aria-label="The board as it is drawn"></canvas>` : ""}
        ${group.length > 1 ? `<div class="kinds" role="group" aria-label="On which machine">${group.map((g) => chip("machine", g.i, g.station.name, g.i === made.i)).join("")}</div>` : ""}
        ${made.mode === "mill" ? millFields() : putFields()}
        <p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p><div class="actions"><button class="main" data-work ${busy ? "disabled" : ""}>${busy ? `Working it out… ${Math.floor(busy.part * 100)}%` : "See what comes out"}</button></div>`;
    const files = body.querySelector("[data-files]"); if (files) drawn(files);
    for (const canvas of body.querySelectorAll("[data-look]")) pictured(canvas, made.plan.looks[canvas.dataset.look]);
    const jig = body.querySelector("[data-jig]"); if (jig) jigged(jig);
    root.scrollTop = at;
  }
  /** Takes what is typed, whether all of it is there or not. */
  function gather() { for (const at of body.querySelectorAll("[data-at]")) { const [some, key] = reach(made, at.dataset.at); if (some) some[key] = at.tagName === "SELECT" ? at.value : at.value.trim().replace(",", "."); } }
  const kept = () => (made.mode === "mill" ? { board: { thick: worth(made.thick), copper: neat(made.copper), cutter: neat(made.cutter), drills: made.drills.filter((d) => d.width !== "").map(neat), how: neat(made.how) } }
    : { place: { jig: neat(made.jig), tapes: made.tapes.map((t) => FLAT.map((key) => (key === "even" ? +!!t.even : key === "name" ? t.name : worth(t[key])))), bases: made.bases.map((b) => [b.x, b.y, b.z, b.turn].map(worth)) } });
  async function work() {
    [made.missed, made.problem] = (made.mode === "mill" ? wrongToMill() : wrongToPut()) || ["", ""];
    if (made.problem) return;
    made.busy = { part: 0 }; render();
    said = (part) => { if (!made.busy) return; made.busy.part = part; const button = body.querySelector("[data-work]"); if (button) button.textContent = `Working it out… ${Math.floor(part * 100)}%`; };
    try { await (made.mode === "mill" ? workOut() : putOut()); } finally { said = () => {}; made.busy = null; }
  }
  async function put() {
    made.busy = { part: 0.001 }; render();
    try {
      const sent = (part) => { made.busy.part = part; const button = body.querySelector("[data-put]"); if (button) button.textContent = `Sending… ${Math.floor(part * 100)}%`; };
      const bytes = made.done ? made.done.gcode : await (await ready(host)).call("gcode", { name: made.name, sheet: `Copper-clad board, ${number(made.thick)} mm, ${Math.ceil(made.plan.stock[0])} × ${Math.ceil(made.plan.stock[1])} mm` });
      const name = made.done ? `Parts on ${made.name}` : made.name, id = await host.send(`${name}.gcode`, bytes, sent, [made.i]);
      if (!root.isConnected) return;
      await host.queue({ name, copies: 1, parts: [{ name, copies: 1, files: [id] }] });
    } finally { made.busy = null; }
    // The next part of each tape is where this leaves it.
    if (made.done) made.tapes.forEach((t, k) => { const a = Number(t.way) * Math.PI / 180, by = made.done.used[k] * Number(t.apart); Object.assign(t, { x: number(Number(t.x) + by * Math.cos(a)), y: number(Number(t.y) + by * Math.sin(a)), count: Number(t.count) - made.done.used[k], to: holeAfter(t, made.done.used[k]) }); });
    // It is in the queue already, and what is remembered is only for the next time.
    leave(await keep(host, made.i, kept()).then(() => undefined, (e) => `${made.name} is in the queue. What you typed is not kept: ${e.message}`));
  }
  const forget = () => { if (engine && !engine.dead) for (const { id } of made.files) engine.call("remove", id).catch(() => {}); };
  function leave(say) { forget(); root.remove(); host.closed(say); }
  function tap(d) {
    if (d.mode) { made.mode = d.mode; choose(those(d.mode === "mill" ? "mill" : "needle")[0].i); }
    else if (d.machine) choose(+d.machine);
    else if (d.sides) made.sides = d.sides;
    else if (d.copper) made.copper.kind = d.copper;
    else if (d.feel) made.how.feel = d.feel;
    else if (d.copies) { const [k, by] = d.copies.split(",").map(Number); made.copies[k] = Math.min(20, Math.max(1, made.copies[k] + by)); }
    else if (d.dropDrill) { made.drills.splice(+d.dropDrill, 1); if (!made.drills.length) made.drills.push({ ...DRILL }); }
    else if ("moreDrills" in d) made.drills.push({ ...made.drills.at(-1), width: "" });
    else if ("more" in d) made.more = !made.more;
    else if ("back" in d) { made.back = !!d.back; findMarks(); }
    else if (d.finds) made.how.finds = d.finds;
    else if (d.tape) { const [n, w] = d.tape.split(",").map(Number); made.tapes[n].tape = w * (Math.sign(made.tapes[n].tape) || 1); }
    else if (d.side) { const [n, side] = d.side.split(",").map(Number); made.tapes[n].tape = side * Math.abs(made.tapes[n].tape); }
    else if (d.dropBase) made.bases.splice(+d.dropBase, 1);
    else if ("moreBases" in d) made.bases.push({ ...made.bases.at(-1), x: "", y: "" });
    else if (d.dropTape) made.tapes.splice(+d.dropTape, 1);
    else if ("moreTapes" in d) made.tapes.push({ ...TAPE });
    else if ("allTapes" in d) made.tapes.push(...wants().sorts.filter((s) => !made.tapes.some((t) => t.name === s.name)).map((s) => ({ ...TAPE, name: s.name, even: s.even })));
    else if (d.way) { const [n, way] = d.way.split(",").map(Number); made.tapes[n].way = way; }
    else if (d.even) made.tapes[+d.even].even = !made.tapes[+d.even].even;
    else if ("shows" in d) made.jig.shows = !made.jig.shows;
    else if (d.here === "bin") { const now = machine()?.at; if (now) [made.jig.bx, made.jig.by, made.jig.bz] = now.map(number); }
    else if (d.here) { const [at, key] = reach(made, d.here), now = machine()?.at; if (now) Object.assign(at[key], { x: number(now[0]), y: number(now[1]), z: number(now[2]) }); }
  }
  root.addEventListener("click", async (e) => {
    const b = e.target.closest("button"); if (!b || b.disabled) return;
    const d = { ...b.dataset };
    if ("leave" in d) return leave();
    if (made.busy) return;
    gather(); made.problem = ""; made.missed = "";
    try {
      if ("work" in d) { await work(); if (made.plan || made.done) root.scrollTop = 0; } else if ("change" in d) { made.plan = made.done = null; } else if ("put" in d) return await put();
      else if ("save" in d) { [made.missed, made.problem] = wrongToPut() || ["", ""]; if (!made.problem) { await keep(host, made.i, kept()); return leave("The tapes and boards are kept"); } } else tap(d);
    } catch (error) { made.problem = error.message; }
    if (!root.isConnected) return;
    render();
    if (made.missed) body.querySelector(`[data-at="${made.missed}"]`)?.focus();
  });
  root.addEventListener("change", (e) => {
    const { file, at } = e.target.dataset;
    if (file !== undefined) {
      gather();
      const one = made.files[+file], is = e.target.value;
      // There is one of each, but for holes.
      if (is !== "holes" && is !== "other") for (const f of made.files) if (f.is === is) f.is = "other";
      one.is = is; one.said = false; render();
    } else if (at?.endsWith(".name")) { gather(); const t = reach(made, at)[0], sort = wants().sorts.find((s) => s.name === t.name); if (sort) t.even = sort.even; render(); } else if (/^copper\.(width|angle|depth)$/.test(at || "")) { gather(); const words = [...body.querySelectorAll("p")].find((p) => /copper of most boards|^It cuts/.test(p.textContent)); if (words) words.textContent = wideWords(); }
  });
  root.addEventListener("keydown", (e) => { if (e.key === "Escape") leave(); });
  if (files === null) { made.mode = "put"; choose(i); document.body.append(root); shown = true; render(); }
  // Files that come one after the other belong together, and those that come with it are there already.
  let last = Promise.resolve();
  return { add: (some) => { const all = [...some]; last = last.then(() => add(all)); } };
}

const OPENS = {
  models: (host) => openThings(host, []),
  profile: (host, m) => openThings(host, null, m.machine),
};
const ACCEPT = ".gbr,.ger,.gtl,.gbl,.gko,.gm1,.drl,.xln,.txt,.zip,.brd,.kicad_pcb,.pos,.csv";
