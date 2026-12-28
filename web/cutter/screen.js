// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A laser cutter's slicer: from drawings (SVG) to G-code. It speaks to the app as every slicer
// does (`docs/slicer.md`, `web/slicer/frame.js`), and has an engine that is called as Cura's is
// (`worker.js`). Either somebody says on its screen what becomes of a drawing, or it gets many
// parts at once, lays them out on sheets, and asks only for what it does not know: how strong
// and how fast this laser cuts such a sheet.
//
// `web/slicer/pack.py` puts this into one page with `drawing.js`, `web/slicer/engine.js`,
// `unpack.js` and `frame.js`.

const $ = (id) => document.getElementById(id);
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const many = (n, one, more = one + "s") => `${n} ${n === 1 ? one : more}`;
const number = (v) => String(+v.toFixed(3));
function toast(text) { const t = $("toast"); t.textContent = text; t.classList.add("on"); setTimeout(() => t.classList.remove("on"), 4000); }
const nameOf = (file) => file.replace(/\.(svg|dxf)$/i, "").replace(/_+/g, " ").trim();

/** The engine, started once. */
let engine = null;
async function ready(host) {
  if (engine && !engine.dead) return engine;
  if (!ready.module) {
    const pieces = [];
    for await (const piece of host.pack()) pieces.push(piece);
    const all = new Uint8Array(await new Blob(pieces).arrayBuffer());
    // length[4] ‖ {"name": [length of each block..]..} ‖ blocks, as `pack.py` has it.
    let from = 4 + new DataView(all.buffer).getUint32(0);
    const parts = JSON.parse(new TextDecoder().decode(all.subarray(4, from))), blocks = parts["engine.wasm"].map((size) => unlzma(all.subarray(from, from += size)));
    ready.module = await WebAssembly.compile(await new Blob(blocks).arrayBuffer());
    ready.address = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
  }
  engine = new Engine(ready.address);
  await engine.call("load", { module: ready.module });
  return engine;
}

// ---------------------------------------------------------------- sheets
//
// How strong and how fast is what a person has found out about one sheet on one laser. It is
// kept with the machine.

const isLaser = (machine) => (machine.tools || [machine.kind]).includes("laser");
function sheetsOf(machine) { try { const { sheets } = JSON.parse(machine.profile || "{}"); return Array.isArray(sheets) ? sheets : []; } catch { return []; } }
async function keepSheet(host, i, sheet) {
  let all = {}; try { all = JSON.parse(host.machines()[i].profile || "{}"); } catch { /* Nothing that is worth keeping. */ }
  // A mill on the same machine has its own beside them.
  const sheets = [sheet, ...sheetsOf(host.machines()[i]).filter((s) => s.name !== sheet.name)], text = () => JSON.stringify({ ...all, sheets });
  // It takes 3,000 bytes. What was not used for longest goes.
  while (sheets.length && new TextEncoder().encode(text()).length > 2700) sheets.pop();
  await host.keep(text(), i);
}
const EMPTY = () => ({ cut: ["", "", 1], mark: ["", "", 1], area: ["", "", 0.1], kerf: 0 });
const NAMES = { cut: "Cut through", mark: "Mark a line", area: "Engrave" };
const COUNT = { cut: ["Times", 1, 20], mark: ["Times", 1, 20], area: ["Lines apart, mm", 0.02, 2] };
const ORDER = ["area", "mark", "cut"];
/** What is wrong with the numbers for a sheet, if anything: where, and in words. */
function wrongIn(values, used) {
  for (const what of used) {
    const range = [[1, 100, "The power is from 1 to 100%"], [0.1, 1000, "The speed is from 0.1 to 1000 mm/s"], [COUNT[what][1], COUNT[what][2], `“${COUNT[what][0]}” is from ${COUNT[what][1]} to ${COUNT[what][2]}`]];
    for (const [k, [low, high, says]] of range.entries()) {
      const v = Number(values[what][k]);
      if (values[what][k] === "" || !(v >= low && v <= high) || k === 2 && what !== "area" && v % 1) return [`${what}-${k}`, `${NAMES[what]}: ${says}.`];
    }
  }
  if (used.includes("cut") && !(Number(values.kerf || 0) >= 0 && Number(values.kerf || 0) <= 2)) return ["kerf", "A cut is from 0 to 2 mm wide."];
  return null;
}
/** The same as the engine takes them. What is not used has something that makes sense. */
const settingsOf = (values, used) => ({ ...Object.fromEntries(ORDER.map((what) => [what, used.includes(what) ? values[what].map(Number) : [1, 1, 1]])), kerf: used.includes("cut") ? Number(values.kerf || 0) : 0 });
/** The part of the screen that asks for them. */
function sheetFields(values, used, missed, field) {
  return `${used.map((what) => { const [p, v, n] = values[what]; return `<div><p>${NAMES[what]}</p><div class="three" style="margin-top:.4rem">${field(`${what}-0`, "Power, %", p, missed === `${what}-0`)}${field(`${what}-1`, "Speed, mm/s", v, missed === `${what}-1`)}${field(`${what}-2`, COUNT[what][0], n, missed === `${what}-2`)}</div></div>`; }).join("")}
    ${used.includes("cut") ? `<div>${field("kerf", "How wide a cut is, mm", values.kerf ?? 0, missed === "kerf")}<p class="small muted" style="margin-top:.4rem">So much goes up in smoke. With it, what is cut out has the size that was drawn, and what plugs together fits. Cut a square of 50 mm out with 0 here: what it lacks of 50 mm is how wide the cut is.</p></div>` : ""}`;
}
const advice = (type) => `<p class="small muted">Nobody can say power and speed for your laser and your sheet, so they are left to you. Many makers have a table to begin with. Try them on a piece that you can throw away; they are remembered for the next time.</p><p class="small muted">${{ diode: "Light from a blue diode goes through clear plastic, and burns what is behind it.", co2: "Bare metal does not take a CO₂ laser's light, and throws it back." }[type] || ""} Never cut vinyl or PVC: its fumes are poisonous, and eat the machine.</p>`;
const chip = (what, value, label, on) => `<button data-${what}="${esc(value)}" aria-pressed="${on}">${esc(label)}</button>`;
const fieldOf = (id, label, value, wrong) => `<label><span>${label}</span><input type="text" inputmode="decimal" id="cut-${id}" value="${esc(value)}" autocomplete="off" ${wrong ? 'aria-invalid="true"' : ""}></label>`;
const typed = (id) => { const at = $(`cut-${id}`); return at ? at.value.trim().replace(",", ".") : null; };
function gatherSheet(values, used) {
  for (const what of used) for (let k = 0; k < 3; k += 1) { const v = typed(`${what}-${k}`); if (v !== null) values[what][k] = v; }
  const kerf = typed("kerf"); if (kerf !== null) values.kerf = kerf;
}

/** Shapes as the engine takes them, of what is done with each colour. An edge of an area is closed. */
const shapesOf = (drawing, does) => drawing.layers.filter((l) => does(l) !== "none").flatMap((l) => l.shapes.map((shape) => ({ does: does(l), evenodd: shape.evenodd, lines: shape.lines.map((line) => (l.kind === "area" ? { ...line, closed: true } : line)) })));

const STYLE = `<style>
  #cut { position: fixed; inset: 0; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
  #cut > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(2rem + env(safe-area-inset-bottom)); }
  #cut .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; } #cut .big { margin: 0; overflow-wrap: anywhere; }
  #cut canvas { display: block; width: 100%; margin-top: .9rem; border-radius: 1rem; background: var(--surface); border: 1px solid var(--line); }
  #cut .two, #cut .three { display: grid; gap: .6rem; align-items: end; grid-template-columns: 1fr 1fr; } #cut .three { grid-template-columns: repeat(3, 1fr); }
  #cut label > span { display: block; color: var(--muted); font-size: .88rem; margin-bottom: .2rem; }
  #cut .kinds { margin: .5rem 0 0; } #cut .layer { display: flex; align-items: center; gap: .6rem; } #cut .dot { width: 1.4rem; height: 1.4rem; }
  #cut input[aria-invalid="true"] { outline: 2px solid var(--brick); outline-offset: 2px; }
</style><div></div>`;
/** An empty screen, and what takes it away. */
function newScreen(title) {
  const root = document.createElement("div");
  root.id = "cut"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", title);
  root.innerHTML = STYLE;
  document.body.append(root);
  return { root, body: root.lastElementChild };
}
/** Draws lines and areas, `[{ shape, does, at(x, y) }]`, in a room of so many millimetres. */
function paint(canvas, things, [w, h], edge = 16) {
  const pen = canvas.getContext("2d"), scale = Math.min((canvas.width - 2 * edge) / (w || 1), (canvas.height - 2 * edge) / (h || 1)), x0 = (canvas.width - w * scale) / 2, y0 = (canvas.height + h * scale) / 2;
  const trace = ({ shape, at }) => { for (const { points, closed } of shape.lines) { points.forEach((p, k) => { const [x, y] = at ? at(p) : p; pen[k ? "lineTo" : "moveTo"](x0 + x * scale, y0 - y * scale); }); if (closed) pen.closePath(); } };
  const ink = getComputedStyle(document.body).getPropertyValue("--ink");
  pen.lineJoin = pen.lineCap = "round";
  for (const pass of ORDER) {
    const some = things.filter((t) => t.does === pass);
    // What is engraved is as dark as it gets on wood, whatever its colour.
    if (pass === "area") { pen.fillStyle = "#8a5a34"; pen.globalAlpha = 0.75; for (const t of some) { pen.beginPath(); trace(t); pen.fill(t.shape.evenodd ? "evenodd" : "nonzero"); } pen.globalAlpha = 1; continue; }
    pen.strokeStyle = pass === "cut" ? ink : "#8a5a34"; pen.lineWidth = pass === "cut" ? 3 : 1.5; pen.setLineDash(pass === "cut" ? [] : [6, 5]);
    pen.beginPath(); some.forEach(trace); pen.stroke(); pen.setLineDash([]);
  }
}

// --------------------------------------------------------------- a drawing

/** Has a person say what to do with drawings, one after the other, and puts them in the queue. */
function openDrawings(host) {
  const waiting = [];
  let showing = null, count = 0;
  const next = () => {
    const file = waiting.shift();
    if (!file) { host.closed(showing?.say); showing = null; return; }
    showDrawing(host, file).then((say) => { showing = { say }; next(); }, (e) => { showing = { say: `${file.name}: ${e.message}` }; if (waiting.length) toast(showing.say); next(); });
  };
  return {
    add(files) {
      const all = [...files], drawings = all.filter((f) => /\.(svg|dxf)$/i.test(f.name));
      if (drawings.length < all.length) toast("A laser takes drawings: SVG or DXF");
      waiting.push(...drawings); count += drawings.length;
      if (!showing && count) { showing = {}; next(); } else if (!count) host.closed("A laser takes drawings: SVG or DXF");
    },
  };
}
async function showDrawing(host, file) {
  const drawing = read(await file.text()), name = nameOf(file.name), known = host.machines().map((station, i) => ({ station, i })).filter(({ station }) => isLaser(station));
  if (!known.length) throw new Error("There is no laser here");
  const made = { i: known[0].i, width: drawing.size[0], sheet: null, title: "", values: null, does: new Map(drawing.layers.map((l) => [l.key, usualFor(l)])), problem: "", busy: 0 };
  const choose = (sheet) => { made.sheet = sheet; made.title = sheet?.name || ""; made.values = sheet ? structuredClone({ ...EMPTY(), ...sheet }) : EMPTY(); };
  const machine = () => host.machines()[made.i];
  choose(sheetsOf(machine())[0] || null);
  const { root, body } = newScreen(`Cut ${name}`), OF = { line: ["cut", "mark", "none"], area: ["area", "cut", "mark", "none"] };
  const used = () => ORDER.filter((what) => [...made.does.values()].includes(what));
  const size = () => { const share = made.width / drawing.size[0]; return drawing.size.map((v) => v * share); };
  // Something only as wide as a line, or as high, has no size in the other direction.
  const wide = drawing.size[0] > 0.01;

  function render() {
    const station = machine(), sheets = sheetsOf(station), [w, h] = size(), { left } = drawing;
    const fits = w <= station.size[0] + 0.01 && h <= station.size[1] + 0.01;
    const notes = [left.text && `${many(left.text, "piece")} of text ${left.text === 1 ? "is" : "are"} left out: turn text into paths in the program that you draw with.`, left.pictures && `${many(left.pictures, "picture")} in it ${left.pictures === 1 ? "is" : "are"} left out.`, left.others && `${many(left.others, "thing")} in it that this cannot read ${left.others === 1 ? "is" : "are"} left out.`, left.unit && "The drawing does not say in which unit it is. Millimetres are assumed: look at its width."].filter(Boolean);
    body.innerHTML = `<div class="top"><h3 class="big">${esc(name)}</h3><button class="side" data-leave>Cancel</button></div>
      <canvas width="640" height="${Math.round(Math.min(640, Math.max(160, 640 * (h || 1) / (w || 1))))}" aria-label="What is cut and engraved"></canvas>
      ${notes.length ? `<div class="needs"><p class="small">${notes.join(" ")}</p></div>` : ""}
      ${known.length > 1 ? `<div class="kinds" role="group" aria-label="On which laser">${known.map((l) => chip("laser", l.i, l.station.name, l.i === made.i)).join("")}</div>` : ""}
      <div class="group"><div><div class="two">${fieldOf("width", "Width, mm", number(wide ? w : 0))}${fieldOf("height", "Height, mm", number(h))}</div>${fits ? "" : `<p class="small danger" style="margin-top:.4rem">${esc(station.name)} cuts ${Math.round(station.size[0])} × ${Math.round(station.size[1])} mm at most.</p>`}</div></div>
      <div class="group">${drawing.layers.map((l) => `<div><div class="layer"><i class="dot" style="background:${l.kind === "area" ? l.colour : "transparent"};border:${l.kind === "area" ? "1px" : "4px"} solid ${l.kind === "area" ? "var(--line)" : l.colour}"></i><span>${l.name ? `Layer “${esc(l.name)}”` : `${l.kind === "area" ? "Areas" : "Lines"} of this colour`} <span class="muted small">(${l.shapes.length})</span></span></div>
        <div class="kinds" role="group" aria-label="What to do with ${l.name ? `layer ${esc(l.name)}` : `${l.kind === "area" ? "areas" : "lines"} in ${l.colour}`}">${OF[l.kind].map((v) => `<button data-do="${v}" data-layer="${esc(l.key)}" aria-pressed="${made.does.get(l.key) === v}">${NAMES[v] ? (v !== "area" && l.kind === "area" ? `${NAMES[v]} round it` : NAMES[v]) : "Leave out"}</button>`).join("")}</div></div>`).join("")}</div>
      <div class="group"><div><p>What is the sheet?</p>${sheets.length ? `<div class="kinds" role="group" aria-label="Sheets">${sheets.map((s, k) => chip("sheet", k, s.name, made.sheet?.name === s.name)).join("")}${chip("sheet", "new", "Another", !made.sheet)}</div>` : ""}
        ${made.sheet ? "" : `<label style="display:block;margin-top:.6rem"><span>What it is, and how thick</span><input type="text" id="cut-title" value="${esc(made.title)}" maxlength="40" placeholder="Birch plywood, 3 mm"></label>`}</div>
        ${sheetFields(made.values, used(), made.missed, fieldOf)}${advice(station.laser?.type)}</div>
      <p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p>
      <div class="actions"><button class="main" data-cut ${made.busy || !fits || !used().length ? "disabled" : ""}>${made.busy ? `Sending… ${Math.floor(made.busy * 100)}%` : "Add to the queue"}</button></div>`;
    paint(body.querySelector("canvas"), drawing.layers.flatMap((l) => l.shapes.map((shape) => ({ shape, does: made.does.get(l.key) }))), drawing.size);
  }
  /** Takes what is typed, whether all of it is there or not. */
  function gather() {
    const width = Number(typed("width")), height = Number(typed("height")), [w, h] = size();
    if (wide && width > 0 && number(width) !== number(w)) made.width = width; else if (height > 0 && h > 0 && number(height) !== number(h)) made.width *= height / h;
    const title = $("cut-title"); if (title) made.title = title.value.trim();
    gatherSheet(made.values, used());
  }
  /** Whether all of it is there and makes sense. */
  function whole() {
    [made.missed, made.problem] = wrongIn(made.values, used()) || ["", made.title ? "" : "Say what the sheet is, so that these are found again."];
    return !made.problem;
  }
  async function put() {
    const station = machine(), share = made.width / drawing.size[0];
    made.busy = 0.001; render();
    try {
      const cutter = await ready(host);
      await cutter.call("printer", { scale: station.scale });
      await cutter.call("changes", settingsOf(made.values, used()));
      const { id } = await cutter.call("add", { shapes: shapesOf(drawing, (l) => made.does.get(l.key)) });
      await cutter.call("slice", [[id, [share, 0, 0, 0, share, 0, 0, 0, share, 0, 0, 0]]]);
      const bytes = await cutter.call("gcode", { name, sheet: made.title });
      await cutter.call("remove", id);
      const file = await host.send(`${name}.gcode`, bytes, (some) => { made.busy = some; const button = body.querySelector("[data-cut]"); if (button) button.textContent = `Sending… ${Math.floor(some * 100)}%`; }, [made.i]);
      if (!root.isConnected) return;
      await host.queue({ name, copies: 1, parts: [{ name, copies: 1, files: [file] }] });
    } finally { made.busy = 0; }
    const { cut, mark, area, kerf } = { ...EMPTY(), ...made.sheet, ...Object.fromEntries(used().map((what) => [what, made.values[what].map(Number)])), kerf: Number(made.values.kerf || 0) };
    // It is in the queue already, and what is remembered is only for the next time.
    await keepSheet(host, made.i, { name: made.title, cut, mark, area, kerf }).catch(() => {});
    leave();
  }
  let leave;
  const done = new Promise((resolve) => { leave = (say) => { root.remove(); resolve(say); }; });
  root.addEventListener("click", async (e) => {
    const b = e.target.closest("button"); if (!b || b.disabled) return;
    const d = { ...b.dataset };
    if ("leave" in d) return leave();
    gather(); made.problem = "";
    if (d.do) made.does.set(d.layer, d.do);
    if (d.laser) { made.i = +d.laser; choose(sheetsOf(machine())[0] || null); }
    if (d.sheet) choose(d.sheet === "new" ? null : sheetsOf(machine())[+d.sheet]);
    if ("cut" in d && whole()) { try { return await put(); } catch (error) { made.problem = error.message; } }
    render();
    if (made.missed) $(`cut-${made.missed}`)?.focus();
  });
  // The other side follows the one that was typed.
  root.addEventListener("change", (e) => { if (/^cut-(width|height)$/.test(e.target.id)) { gather(); render(); } });
  root.addEventListener("keydown", (e) => { if (e.key === "Escape") leave(); });
  render();
  return done;
}

// ---------------------------------------------------------- many parts at once

/** What there is between two pieces on a sheet, and to its edge, besides the cut itself. */
const GAP = 2;
/**
 * Cuts parts of an assembly: `docs/slicer.md`, "Many parts at once". Those that say the same in
 * `with` share sheets. A part is one sheet, or several that are alike.
 */
const doesOf = (what) => { const [is] = [what].flat(); if (is === "pocket") throw new Error("It has pockets, which a laser does not cut"); return is; };
async function openJobs(host, { models, jobs }) {
  const parts = [], left = [], known = new Map(), lots = new Map();
  for (const job of jobs) {
    try {
      const model = models[job.model], drawing = known.get(job.model) || read(new TextDecoder().decode(model.data));
      known.set(job.model, drawing);
      const does = (l) => doesOf(job.settings?.does?.[l.name] ?? job.settings?.does?.[l.colour] ?? usualFor(l)), shapes = shapesOf(drawing, does);
      if (!shapes.length) throw new Error("There is nothing to cut in it");
      const key = JSON.stringify([job.with ?? job.id, job.on]);
      if (!lots.has(key)) lots.set(key, { on: job.on, jobs: [] });
      lots.get(key).jobs.push({ job, drawing, shapes });
    } catch (e) { left.push({ job: job.id, why: e.message }); }
  }
  // First everything that has to be asked, so that somebody can go away afterwards.
  for (const lot of lots.values()) {
    lot.used = ORDER.filter((what) => lot.jobs.some(({ shapes }) => shapes.some((s) => s.does === what)));
    lot.ways = [];
    for (const { machine: i, sheet, size } of lot.on) {
      const station = host.machines()[i], room = station.size.slice(0, 2).map((v, k) => Math.min(v, size?.[k] ?? v));
      const same = sheetsOf(station).find((s) => s.name.toLowerCase() === sheet.toLowerCase());
      let values = same && { ...EMPTY(), ...same };
      if (!values || wrongIn(values, lot.used)) values = await askSheet(host, i, sheet, lot, values);
      if (values) lot.ways.push({ i, station, sheet, room, values, kerf: lot.used.includes("cut") ? Number(values.kerf || 0) : 0 });
    }
  }
  const cutter = await ready(host), all = [...lots.values()].reduce((n, lot) => n + lot.ways.length, 0);
  let done = 0;
  for (const { on, jobs: some, used, ways } of lots.values()) {
    if (!ways.length) { some.forEach(({ job }) => left.push({ job: job.id, why: "left out" })); continue; }
    const pieces = some.flatMap((one) => Array.from({ length: one.job.count }, () => one));
    // Every laser gets the same on each of its sheets: what fits on all of them.
    const kerf = Math.max(...ways.map((w) => w.kerf)), room = [0, 1].map((k) => Math.min(...ways.map((w) => w.room[k])));
    const layout = async (list, within) => cutter.call("nest", { room: within, gap: GAP + kerf, pieces: list.map(({ drawing }) => drawing.size) });
    const put = await layout(pieces, room), laid = [];
    for (const [k, one] of pieces.entries()) {
      if (!put[k]) { if (!left.some((l) => l.job === one.job.id)) left.push({ job: one.job.id, why: "size" }); continue; }
      (laid[put[k].sheet] ||= []).push({ one, at: put[k] });
    }
    // Of sheets that are the same one file does.
    const like = new Map();
    for (const sheet of laid) { const key = JSON.stringify(sheet.map(({ one, at: { x, y, turned } }) => [one.job.id, x, y, turned])); if (!like.has(key)) like.set(key, []); like.get(key).push(sheet); }
    const alike = [...like.values()], sheets = alike.map(([sheet]) => sheet);
    const names = [];
    for (const [n, sheet] of sheets.entries()) {
      const title = [...new Set(sheet.map(({ one }) => one.job.name))], name = `${title.length > 1 ? on[0].sheet : title[0]}${sheets.length > 1 ? `, sheet ${n + 1}` : ""}`;
      names[n] = { name, copies: alike[n].length, files: [], holds: [...new Set(sheet.map(({ one }) => one))].map((one) => ({ job: one.job.id, count: sheet.filter((p) => p.one === one).length })) };
    }
    const ids = new Map();
    for (const one of some) ids.set(one, (await cutter.call("add", { shapes: one.shapes })).id);
    for (const { i, station, sheet, values } of ways) {
      await cutter.call("printer", { scale: station.scale });
      await cutter.call("changes", settingsOf(values, used));
      for (const [n, on] of sheets.entries()) {
        await cutter.call("slice", on.map(({ one, at: { x, y, turned } }) => [ids.get(one), turned ? [0, -1, 0, 1, 0, 0, 0, 0, 1, x + one.drawing.size[1], y, 0] : [1, 0, 0, 0, 1, 0, 0, 0, 1, x, y, 0]]));
        const bytes = await cutter.call("gcode", { name: names[n].name, sheet });
        names[n].files.push(await host.send(`${names[n].name} ${station.name}.gcode`, bytes, (some) => host.doing((done + (n + some) / sheets.length) / all), [i]));
      }
      done += 1; host.doing(done / all);
    }
    for (const id of ids.values()) await cutter.call("remove", id);
    parts.push(...names);
  }
  host.made({ parts, left });
  host.closed();
}

/** Asks how a laser cuts a sheet that it does not know. Answers with the numbers, or with nothing if this laser is to be left out. */
function askSheet(host, i, title, lot, before) {
  const station = host.machines()[i], { root, body } = newScreen(title), others = sheetsOf(station), { used } = lot;
  let values = structuredClone(before || EMPTY()), from = null, missed = "", problem = "";
  host.shown(true);
  const render = () => {
    const names = [...new Set(lot.jobs.map(({ job }) => job.name))], [w, h] = lot.jobs.reduce(([a, b], { drawing: { size } }) => [a + size[0] + 8, Math.max(b, size[1])], [-8, 0]);
    body.innerHTML = `<div class="top"><h3 class="big">${esc(title)}</h3><button class="side" data-leave>Cancel</button></div>
      <p class="muted">${esc(station.name)} has not cut this yet. For ${esc(names.slice(0, 3).join(", "))}${names.length > 3 ? ` and ${names.length - 3} more` : ""}.</p>
      <canvas width="640" height="${Math.round(Math.min(420, Math.max(120, 640 * (h || 1) / (w || 1))))}" aria-label="What is cut and engraved"></canvas>
      ${others.length ? `<div class="group"><div><p>Is it like one that it knows?</p><div class="kinds" role="group" aria-label="Sheets">${others.map((s, k) => chip("sheet", k, s.name, from === k)).join("")}</div></div></div>` : ""}
      <div class="group">${sheetFields(values, used, missed, fieldOf)}${advice(station.laser?.type)}</div>
      <p class="danger" role="alert" style="margin-top:.8rem">${esc(problem)}</p>
      <div class="actions"><button class="main" data-go>Go on</button><button class="side" data-skip>${lot.on.length > 1 ? `Not on ${esc(station.name)}` : "Leave these parts out"}</button></div>`;
    let x = 0;
    paint(body.querySelector("canvas"), lot.jobs.flatMap(({ shapes, drawing }) => { const dx = x; x += drawing.size[0] + 8; return shapes.map((shape) => ({ shape, does: shape.does, at: ([a, b]) => [a + dx, b] })); }), [w, h]);
  };
  render();
  return new Promise((resolve, reject) => {
    const over = (f, value) => { root.remove(); host.shown(false); f(value); };
    root.addEventListener("click", (e) => {
      const b = e.target.closest("button"); if (!b) return;
      const d = { ...b.dataset };
      if ("leave" in d) return over(reject, new Error(""));
      if ("skip" in d) return over(resolve, null);
      gatherSheet(values, used); [missed, problem] = ["", ""];
      if (d.sheet) { from = +d.sheet; values = structuredClone({ ...EMPTY(), ...others[from] }); }
      if ("go" in d) {
        const wrong = wrongIn(values, used);
        if (!wrong) {
          const kept = { name: title, ...Object.fromEntries(ORDER.map((what) => [what, used.includes(what) ? values[what].map(Number) : EMPTY()[what]])), kerf: Number(values.kerf || 0) };
          // Before the next one is asked for, which may be as this one.
          b.disabled = true;
          return void keepSheet(host, i, kept).catch(() => {}).then(() => over(resolve, values));
        }
        [missed, problem] = wrong;
      }
      render();
      if (missed) $(`cut-${missed}`)?.focus();
    });
  });
}

const OPENS = {
  models: (host) => openDrawings(host),
  jobs: (host, m) => { openJobs(host, m).catch((e) => { document.getElementById("cut")?.remove(); host.closed(e.message); }); },
};
const ACCEPT = ".svg,.dxf,image/svg+xml";
