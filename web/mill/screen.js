// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The slicer for mills and routers: from models (STL, OBJ) and drawings (SVG, DXF) to G-code. It
// speaks to the app as every slicer does (`docs/slicer.md`, `web/slicer/frame.js`), and has an
// engine that is called as Cura's is (`worker.js`). Either somebody says on its screen how a
// thing is made and sees what comes out, or it gets many parts at once, lays them out on the
// stock, and asks only for what it does not know: which tools there are, and how fast they go
// through such a stock.
//
// `web/slicer/pack.py` puts this into one page with `models.js`, `web/cutter/drawing.js`,
// `web/slicer/engine.js`, `unpack.js` and `frame.js`.

const $ = (id) => document.getElementById(id);
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const many = (n, one, more = one + "s") => `${n} ${n === 1 ? one : more}`;
const number = (v) => String(+v.toFixed(3));
const nameOf = (file) => file.replace(/\.(svg|dxf|stl|obj)$/i, "").replace(/_+/g, " ").trim();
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

// ----------------------------------------------------- tools, and what is known of a stock
//
// Which tools somebody has, and how deep and how fast each goes through a stock on this machine.
// It is kept with the machine, beside what a laser of the same machine knows of its sheets.

const isMill = (machine) => (machine.tools || [machine.kind]).includes("mill");
const KIND = { flat: "End mill", ball: "Ball nose", vee: "V-bit" }, GIVEN = { under: 0.3, safe: 5, high: 1.5, wide: 5, apart: 120 };
const called = (t) => (t.kind === "vee" ? `V-bit, ${t.angle}°` : `${KIND[t.kind]}, ${number(Number(t.width))} mm`);
const EMPTY = (kind = "flat") => ({ kind, width: "", reach: "", angle: 60, depth: "", feed: "", plunge: "", turns: "", over: 40, fine: 10 });
function keptIn(machine) { try { return JSON.parse(machine.profile || "{}"); } catch { return {}; } }
/** `{ stocks: [{ name, tools }], how }` */
function known(machine) {
  const { mill = {} } = keptIn(machine), stocks = Array.isArray(mill.stocks) ? mill.stocks : [];
  return { how: { ...GIVEN, ...mill.how }, stocks: stocks.map(([name, tools]) => ({ name, tools: tools.map(([k, width, reach, angle, depth, feed, plunge, turns, over, fine]) => ({ kind: Object.keys(KIND)[k], width, reach, angle, depth, feed, plunge, turns, over, fine })) })) };
}
async function keepStock(host, i, stock, how) {
  const all = keptIn(host.machines()[i]), before = known(host.machines()[i]);
  const stocks = [stock, ...before.stocks.filter((s) => s.name.toLowerCase() !== stock.name.toLowerCase())].map((s) => [s.name, s.tools.map((t) => [Object.keys(KIND).indexOf(t.kind), ...["width", "reach", "angle", "depth", "feed", "plunge", "turns", "over", "fine"].map((k) => Number(t[k]))])]);
  const text = () => JSON.stringify({ ...all, mill: { stocks, how } });
  // It takes 3,000 bytes, and a laser may have some of them. What was not used for longest goes.
  while (stocks.length > 1 && new TextEncoder().encode(text()).length > 2700) stocks.pop();
  await host.keep(text(), i);
}
const FIELDS = {
  width: ["Width, mm", 0.1, 100], angle: ["Angle, °", 10, 170], reach: ["Cutting length, mm", 0.5, 300],
  depth: ["Depth of a pass, mm", 0.02, 50], feed: ["Feed, mm/min", 1, 50000], plunge: ["Plunge, mm/min", 1, 50000], turns: ["Turns a minute", 1, 100000],
  over: ["Lines apart, % of its width", 5, 65], fine: ["Finishing lines apart, %", 1, 50],
};
const HOW = { under: ["Below the stock, mm", 0, 5], safe: ["Travels above it, mm", 1, 100], high: ["Bridges: height, mm", 0, 50], wide: ["Bridges: width, mm", 0, 50], apart: ["Bridges: how far apart, mm", 10, 5000] };
/** What is wrong with the tools, if anything: which field, and in words. */
function wrongIn(tools, how, most) {
  if (!tools.length) return ["", "There has to be a tool."];
  for (const [n, t] of tools.entries()) for (const [key, [label, low, high]] of Object.entries(FIELDS)) {
    if (key === "angle" && t.kind !== "vee" || key === "fine" && t.kind === "vee") continue;
    const v = Number(t[key]), top = key === "turns" && most ? Math.min(high, most) : high;
    if (t[key] === "" || !(v >= low && v <= top)) return [`${n}-${key}`, `${t.width === "" ? KIND[t.kind] : called(t)}: “${label}” is from ${low} to ${top}.`];
  }
  for (const [key, [label, low, high]] of Object.entries(HOW)) if (how[key] === "" || !(Number(how[key]) >= low && Number(how[key]) <= high)) return [`how-${key}`, `“${label}” is from ${low} to ${high}.`];
  if (tools.every((t) => t.kind === "vee")) return ["", "A V-bit alone only cuts lines: add an end mill."];
  return null;
}
const forEngine = (t) => { const width = Number(t.width); return { kind: t.kind, width, reach: Number(t.reach), angle: Number(t.angle) || 60, depth: Number(t.depth), feed: Number(t.feed), plunge: Number(t.plunge), turns: Number(t.turns), over: width * Number(t.over) / 100, fine: width * Number(t.fine) / 100 }; };

const chip = (what, value, label, on) => `<button data-${what}="${esc(value)}" aria-pressed="${on}">${esc(label)}</button>`;
const fieldOf = (id, label, value, wrong, more = "") => `<label><span>${label}</span><input type="text" inputmode="decimal" id="mill-${id}" value="${esc(value)}" autocomplete="off" ${more} ${wrong ? 'aria-invalid="true"' : ""}></label>`;
const typed = (id) => { const at = $(`mill-${id}`); return at ? at.value.trim().replace(",", ".") : null; };
/** The part of the screen that asks for the tools. */
function toolFields(tools, how, missed, more) {
  const field = (n, key) => fieldOf(`${n}-${key}`, FIELDS[key][0], tools[n][key], missed === `${n}-${key}`);
  return `${tools.map((t, n) => `<div><div class="row"><div class="kinds grow" role="group" aria-label="What kind of tool" style="margin:0">${Object.entries(KIND).map(([k, label]) => `<button data-kind="${k}" data-tool="${n}" aria-pressed="${t.kind === k}">${label}</button>`).join("")}</div>${tools.length > 1 ? `<button class="side" data-drop="${n}" aria-label="Without this tool">Remove</button>` : ""}</div>
      <div class="two" style="margin-top:.6rem">${t.kind === "vee" ? field(n, "angle") : ""}${field(n, "width")}${field(n, "reach")}${field(n, "depth")}${field(n, "turns")}${field(n, "feed")}${field(n, "plunge")}${more ? field(n, "over") + (t.kind === "vee" ? "" : field(n, "fine")) : ""}</div></div>`).join("")}
    <div><button class="side" data-more-tools>Add a tool</button><p class="small muted" style="margin-top:.6rem">A large end mill clears, a smaller one goes where that does not fit, and a ball nose makes what is curved smooth. Cutting length is from the tip to where it gets wider or stops cutting.</p></div>
    <div><button class="link" data-more aria-expanded="${!!more}">${more ? "Fewer settings" : "More settings"}</button>${more ? `<div class="two" style="margin-top:.6rem">${Object.entries(HOW).map(([key, [label]]) => fieldOf(`how-${key}`, label, how[key], missed === `how-${key}`)).join("")}</div><p class="small muted" style="margin-top:.5rem">Parts hang on bridges until you cut them off. Without them (a height of 0) they come loose, so they have to be stuck down.</p>` : ""}</div>`;
}
function gatherTools(tools, how) {
  tools.forEach((t, n) => { for (const key of Object.keys(FIELDS)) { const v = typed(`${n}-${key}`); if (v !== null) t[key] = v; } });
  for (const key of Object.keys(HOW)) { const v = typed(`how-${key}`); if (v !== null) how[key] = v; }
}
/** What a tap on them does. Whether it was one of theirs. */
function toolTap(made, d) {
  if (d.kind) { made.tools[+d.tool].kind = d.kind; return true; }
  if (d.drop) { made.tools.splice(+d.drop, 1); return true; }
  if ("moreTools" in d) { made.tools.push(EMPTY(made.tools.some((t) => t.kind === "flat") ? "ball" : "flat")); return true; }
  if ("more" in d) { made.more = !made.more; return true; }
  return false;
}
const ADVICE = `<p class="small muted">How deep and how fast is up to your tool, your stock and how stiff your machine is, so it is left to you. Whoever makes the tool has a table to begin with. It is remembered for the next time.</p>`;

const STYLE = `<style>
  #mill { position: fixed; inset: 0; background: var(--ground); overflow: auto; overscroll-behavior: contain; }
  #mill > div { max-width: 34rem; margin: 0 auto; padding: calc(1rem + env(safe-area-inset-top)) 1rem calc(2rem + env(safe-area-inset-bottom)); }
  #mill .top { display: flex; justify-content: space-between; align-items: center; gap: 1rem; } #mill .big { margin: 0; overflow-wrap: anywhere; }
  #mill canvas { display: block; width: 100%; max-height: 24rem; object-fit: contain; margin-top: .9rem; border-radius: 1rem; background: var(--surface); border: 1px solid var(--line); padding: .8rem; }
  #mill .two, #mill .three { display: grid; gap: .6rem; align-items: end; grid-template-columns: 1fr 1fr; } #mill .three { grid-template-columns: repeat(3, 1fr); }
  #mill label > span { display: block; color: var(--muted); font-size: .88rem; margin-bottom: .2rem; }
  #mill .kinds { margin: .5rem 0 0; } #mill .layer { display: flex; align-items: center; gap: .6rem; } #mill .dot { width: 1.4rem; height: 1.4rem; }
  #mill .link { padding: 0; background: none; text-decoration: underline; }
  #mill input[aria-invalid="true"] { outline: 2px solid var(--brick); outline-offset: 2px; }
</style><div></div>`;
/** An empty screen. */
function newScreen(title) {
  const root = document.createElement("div");
  root.id = "mill"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", title);
  root.innerHTML = STYLE;
  document.body.append(root);
  return { root, body: root.lastElementChild };
}

// ------------------------------------------------------------------- what is cut

/** What is done with a layer of a drawing, unless somebody says otherwise. */
const usually = (l) => (l.kind === "area" ? { is: "pocket", deep: "" } : l.shapes.some((s) => s.lines.some((line) => line.closed)) ? { is: "cut" } : { is: "mark", deep: "" });
/** Shapes as the engine takes them. */
function shapesOf(drawing, does, thick) {
  return drawing.layers.flatMap((l) => {
    const { is, deep } = does(l);
    if (is === "none") return [];
    return l.shapes.flatMap(({ lines, evenodd }) => {
      const closed = lines.filter((line) => line.closed || l.kind === "area").map((line) => ({ ...line, closed: true })), open = lines.filter((line) => !line.closed && l.kind !== "area");
      if (is === "mark") return [{ does: "mark", deep: Number(deep), lines }];
      // Of what does not close there is no inside: the tool goes along it.
      return [...(closed.length ? [{ does: is, deep: is === "cut" ? 0 : Number(deep), evenodd: evenodd ?? true, lines: closed }] : []), ...(open.length ? [{ does: "mark", deep: is === "cut" ? thick : Number(deep), lines: open }] : [])];
    });
  });
}
/** How far apart parts lie on the stock: room for the tool round each, and something between that they hang on. */
const gapFor = (tools) => { const flat = tools.filter((t) => t.kind !== "vee").map((t) => Number(t.width)); return 2 * (Math.max(...flat) + 0.4) + 4; };
const QUARTER = [0, -1, 0, 1, 0, 0, 0, 0, 1], STRAIGHT = [1, 0, 0, 0, 1, 0, 0, 0, 1];

/**
 * Lays pieces, each `{ what: { triangles } or { shapes }, size, name }`, out on as few stocks as
 * it takes. Of stocks that are alike there is one, with how often it is needed.
 */
async function layOut(mill, pieces, room, gap) {
  // Between two parts there is room for the tool twice, and at the edge once.
  const put = (await mill.call("nest", { room: room.map((v) => v + gap), gap, pieces: pieces.map((p) => p.size.slice(0, 2)) })).map((at) => at && { ...at, x: at.x - gap / 2, y: at.y - gap / 2 }), all = [], lost = new Set(), like = new Map();
  pieces.forEach((piece, k) => { if (!put[k]) lost.add(piece); else (all[put[k].sheet] ||= []).push({ piece, at: put[k] }); });
  for (const one of all) { const key = JSON.stringify(one.map(({ piece, at: { x, y, turned } }) => [pieces.findIndex((p) => p.of === piece.of), x, y, turned])); if (!like.has(key)) like.set(key, []); like.get(key).push(one); }
  return { stocks: [...like.values()].map((same) => ({ on: same[0], copies: same.length })), lost };
}
/** Works one stock out. Its G-code is there for the asking afterwards. */
async function workOut(mill, ids, { on, size, thick, tools, how }) {
  const bridges = Number(how.high) > 0 && Number(how.wide) > 0 ? { high: Number(how.high), wide: Number(how.wide), apart: Number(how.apart) } : null;
  await mill.call("printer", { size: [size[0], size[1], thick], under: Number(how.under), safe: Number(how.safe), spare: 0.2, bridges });
  await mill.call("changes", tools.map(forEngine));
  return mill.call("slice", on.map(({ piece, at: { x, y, turned } }) => [ids.get(piece.of), [...(turned ? QUARTER : STRAIGHT), turned ? x + piece.size[1] : x, y, 0]]));
}
/** What there is to say of what comes out: what a person has to know first. */
function wordsFor(plan, tools) {
  const out = [], long = tools.map((t, n) => [t, plan.deep[n]]).filter(([t, deep]) => deep > Number(t.reach) + 0.01);
  if (long.length) out.push({ bad: true, text: long.map(([t, deep]) => `${called(t)} would go ${number(deep)} mm deep, and cuts only ${number(Number(t.reach))} mm.`).join(" ") + " Take a longer one, or a stock that is less thick." });
  if (plan.hidden > 0.5) out.push({ text: "Some of it hangs over: what is below that no tool gets to from above, and it stays. Another side up may be better." });
  if (plan.missed > 1) out.push({ text: `In red is what these tools do not get to, ${plan.missed < 100 ? Math.ceil(plan.missed) : Math.round(plan.missed / 10) * 10} mm² of it: corners that are tighter than the tools are round. A narrower tool gets further.` });
  return out;
}

// ------------------------------------------------------------- one model or drawing

function openThings(host) {
  const waiting = [];
  let showing = null, count = 0;
  const next = () => {
    const file = waiting.shift();
    if (!file) { host.closed(showing?.say); showing = null; return; }
    showThing(host, file).then((say) => { showing = { say }; next(); }, (e) => { showing = { say: `${file.name}: ${e.message}` }; if (waiting.length) toast(showing.say); next(); });
  };
  return {
    add(files) {
      const all = [...files], good = all.filter((f) => /\.(svg|dxf|stl|obj)$/i.test(f.name));
      if (good.length < all.length) toast("A mill takes models (STL, OBJ) and drawings (SVG, DXF)");
      waiting.push(...good); count += good.length;
      if (!showing && count) { showing = {}; next(); } else if (!count) host.closed("A mill takes models (STL, OBJ) and drawings (SVG, DXF)");
    },
  };
}
async function showThing(host, file) {
  const flat = /\.(svg|dxf)$/i.test(file.name), name = nameOf(file.name), mills = host.machines().map((station, i) => ({ station, i })).filter(({ station }) => isMill(station));
  if (!mills.length) throw new Error("There is no mill here");
  const drawing = flat ? read(await file.text()) : null, raw = flat ? null : modelOf(file.name, new Uint8Array(await file.arrayBuffer()));
  const made = { i: mills[0].i, turn: STRAIGHT, stock: null, title: "", thick: "", size: ["", ""], tools: [EMPTY()], how: { ...GIVEN }, copies: 1, does: new Map(drawing?.layers.map((l) => [l.key, usually(l)])), problem: "", missed: "", busy: null, plan: null, more: false };
  const machine = () => host.machines()[made.i];
  const choose = (stock) => { const { how, stocks } = known(machine()); made.stock = stock; made.title = stock?.name || ""; made.how = { ...how }; made.tools = structuredClone(stock?.tools || stocks[0]?.tools.map((t) => ({ ...t, depth: "", feed: "", plunge: "", turns: "" })) || [EMPTY()]); };
  choose(known(machine()).stocks[0] || null);
  let model = null;
  const turn = (by) => { made.turn = times(by, made.turn); model = turnedBy(raw, made.turn); made.thick = number(Math.ceil(model.high[2] * 100 - 0.01) / 100); };
  if (raw) turn(STRAIGHT);
  const sizes = () => (flat ? [...drawing.size, 0] : model.high);
  const { root, body } = newScreen(`Mill ${name}`), DO = { cut: "Cut out", pocket: "Pocket", mark: "Line", none: "Leave out" };

  function look(canvas) {
    if (made.plan) { const { nx, ny, step, left, goal } = made.plan.look; return relief(canvas, { nx, ny, step, left, goal }, Number(made.thick)); }
    if (model) return relief(canvas, heightsOf(model, Math.max(model.high[0], model.high[1]) / 420), model.high[2], [190, 190, 186]);
    const [w, h] = drawing.size, scale = 600 / Math.max(w, h, 1), pen = (canvas.width = Math.max(40, w * scale + 20), canvas.height = Math.max(40, h * scale + 20), canvas.getContext("2d"));
    const trace = (l) => { pen.beginPath(); for (const s of l.shapes) for (const { points, closed } of s.lines) { points.forEach(([x, y], k) => pen[k ? "lineTo" : "moveTo"](10 + x * scale, canvas.height - 10 - y * scale)); if (closed || l.kind === "area") pen.closePath(); } };
    for (const l of drawing.layers) { const { is } = made.does.get(l.key); if (is === "none") continue; trace(l); if (is === "pocket") { pen.globalAlpha = 0.35; pen.fillStyle = "#8a5a34"; pen.fill("evenodd"); pen.globalAlpha = 1; } pen.strokeStyle = is === "cut" ? getComputedStyle(document.body).getPropertyValue("--ink") : "#8a5a34"; pen.lineWidth = is === "cut" ? 3 : 1.5; pen.stroke(); }
  }
  function render() {
    const station = machine(), { stocks } = known(station), [w, d, h] = sizes(), left = drawing?.left || {};
    const notes = [left.text && `${many(left.text, "piece")} of text ${left.text === 1 ? "is" : "are"} left out: turn text into lines in the program that you draw with.`, left.pictures && `${many(left.pictures, "picture")} in it ${left.pictures === 1 ? "is" : "are"} left out.`, left.others && `${many(left.others, "thing")} in it that this cannot read ${left.others === 1 ? "is" : "are"} left out.`, left.unit && "The drawing does not say in which unit it is. Millimetres are assumed: look at its size."].filter(Boolean);
    if (made.plan) {
      const { plan } = made, words = wordsFor(plan, made.tools), stop = words.some((one) => one.bad);
      body.innerHTML = `<div class="top"><h3 class="big">${esc(name)}</h3><button class="side" data-change>Change</button></div>
        <canvas role="img" aria-label="What comes out, seen from above"></canvas>
        <p class="muted small" style="margin-top:.6rem">What comes out, seen from above. ${esc(made.title)}, ${number(Number(made.thick))} mm${made.plan.stocks.length > 1 || made.plan.stocks[0].copies > 1 ? `, the first of ${made.plan.stocks.reduce((n, s) => n + s.copies, 0)}` : ""}.</p>
        ${words.length ? `<div class="needs ${stop ? "bad" : ""}">${words.map((one) => `<p class="small">${esc(one.text)}</p>`).join("")}</div>` : ""}
        <div class="group"><div class="row"><div class="grow"><p>About ${spell(plan.time)}</p><p class="muted small">${plan.order.map((t, n) => `${n + 1}. ${esc(called(t))}`).join("<br>")}</p></div></div>
          <div><p>The stock is at least ${Math.ceil(plan.high[0] + plan.margin)} × ${Math.ceil(plan.high[1] + plan.margin)} mm</p><p class="muted small">Zero is at its front left corner, on top. Clamps have to stay out of what you see, and lower than ${number(Number(made.how.safe))} mm above the stock.</p></div></div>
        <p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p>
        <div class="actions"><button class="main" data-put ${made.busy || stop ? "disabled" : ""}>${made.busy ? `Sending… ${Math.floor(made.busy.part * 100)}%` : "Add to the queue"}</button></div>`;
      return look(body.querySelector("canvas"));
    }
    body.innerHTML = `<div class="top"><h3 class="big">${esc(name)}</h3><button class="side" data-leave>Cancel</button></div>
      <canvas role="img" aria-label="${flat ? "The drawing" : "The model, seen from above"}"></canvas>
      ${notes.length ? `<div class="needs"><p class="small">${notes.join(" ")}</p></div>` : ""}
      ${mills.length > 1 ? `<div class="kinds" role="group" aria-label="On which mill">${mills.map((l) => chip("mill", l.i, l.station.name, l.i === made.i)).join("")}</div>` : ""}
      <div class="group"><div><p>${number(w)} × ${number(d)}${flat ? "" : ` × ${number(h)}`} mm</p>${flat ? "" : `<p class="muted small">It is cut from above, so what counts has to look up.</p><div class="kinds" role="group" aria-label="Which way up">${chip("turn", "x", "Tip forward", false)}${chip("turn", "y", "Tip sideways", false)}${chip("turn", "z", "Turn round", false)}</div>`}</div>
        <div class="row"><div class="grow">How many</div><span class="stepper"><button data-count="-1" aria-label="Fewer">−</button><output>${made.copies}</output><button data-count="1" aria-label="More">+</button></span></div></div>
      ${flat ? `<div class="group">${drawing.layers.map((l, n) => { const { is, deep } = made.does.get(l.key), what = l.name ? `Layer “${esc(l.name)}”` : `${l.kind === "area" ? "Areas" : "Lines"} of this colour`; return `<div><div class="layer"><i class="dot" style="background:${l.kind === "area" ? l.colour : "transparent"};border:${l.kind === "area" ? "1px" : "4px"} solid ${l.kind === "area" ? "var(--line)" : l.colour}"></i><span>${what}</span></div>
        <div class="kinds" role="group" aria-label="What to do with ${l.name ? `layer ${esc(l.name)}` : l.colour}">${Object.entries(DO).map(([v, label]) => `<button data-do="${v}" data-layer="${n}" aria-pressed="${is === v}">${label}</button>`).join("")}</div>${is === "pocket" || is === "mark" ? `<div class="two" style="margin-top:.5rem">${fieldOf(`deep-${n}`, "How deep, mm", deep ?? "", made.missed === `deep-${n}`)}</div>` : ""}</div>`; }).join("")}</div>` : ""}
      <div class="group"><div><p>What is the stock?</p>${stocks.length ? `<div class="kinds" role="group" aria-label="Stocks">${stocks.map((s, k) => chip("stock", k, s.name, made.stock?.name === s.name)).join("")}${chip("stock", "new", "Another", !made.stock)}</div>` : ""}
        ${made.stock ? "" : `<label style="display:block;margin-top:.6rem"><span>What it is</span><input type="text" id="mill-title" value="${esc(made.title)}" maxlength="40" placeholder="Birch plywood" ${made.missed === "title" ? 'aria-invalid="true"' : ""}></label>`}
        <div class="three" style="margin-top:.6rem">${fieldOf("thick", "Thick, mm", made.thick, made.missed === "thick")}${fieldOf("wide", "Along X, mm", made.size[0], made.missed === "wide", 'placeholder="any"')}${fieldOf("long", "Along Y, mm", made.size[1], made.missed === "long", 'placeholder="any"')}</div></div>
        ${toolFields(made.tools, made.how, made.missed, made.more)}${ADVICE}</div>
      <p class="danger" role="alert" style="margin-top:.8rem">${esc(made.problem)}</p>
      <div class="actions"><button class="main" data-work ${made.busy ? "disabled" : ""}>${made.busy ? `Working it out… ${Math.floor(made.busy.part * 100)}%` : "See what comes out"}</button></div>`;
    look(body.querySelector("canvas"));
  }
  /** Takes what is typed, whether all of it is there or not. */
  function gather() {
    const title = $("mill-title"); if (title) made.title = title.value.trim();
    for (const [key, set] of [["thick", (v) => { made.thick = v; }], ["wide", (v) => { made.size[0] = v; }], ["long", (v) => { made.size[1] = v; }]]) { const v = typed(key); if (v !== null) set(v); }
    drawing?.layers.forEach((l, n) => { const v = typed(`deep-${n}`); if (v !== null) made.does.get(l.key).deep = v; });
    if (!made.plan) gatherTools(made.tools, made.how);
  }
  /** Where the stock ends on this machine, and in what was typed. */
  const room = () => machine().size.slice(0, 2).map((v, k) => (made.size[k] === "" ? v : Math.min(v, Number(made.size[k]))));
  function wrong() {
    const thick = Number(made.thick), h = sizes()[2], station = machine();
    if (drawing) for (const [n, l] of drawing.layers.entries()) { const { is, deep } = made.does.get(l.key); if ((is === "pocket" || is === "mark") && !(Number(deep) > 0)) return [`deep-${n}`, "Say how deep that is."]; }
    if (drawing && [...made.does.values()].every(({ is }) => is === "none")) return ["", "There is nothing left to cut."];
    if (!(thick > 0)) return ["thick", "Say how thick the stock is."];
    if (thick < h - 0.005) return ["thick", `The stock is less thick than the model is high: ${number(h)} mm.`];
    if (station.size[2] && thick > station.size[2]) return ["thick", `${station.name} goes ${Math.round(station.size[2])} mm up and down.`];
    if (!made.title) return ["title", "Say what the stock is, so that the tools' numbers are found again."];
    return wrongIn(made.tools, made.how, station.spindle);
  }
  async function work() {
    [made.missed, made.problem] = wrong() || ["", ""];
    if (made.problem) return;
    made.busy = { part: 0 }; render();
    let shapes = null;
    try {
      const mill = await ready(host), thick = Number(made.thick), size = sizes(), gap = gapFor(made.tools);
      shapes = flat ? shapesOf(drawing, (l) => made.does.get(l.key), thick) : null;
      const piece = { of: made, size, name }, { stocks, lost } = await layOut(mill, Array.from({ length: made.copies }, () => piece), room(), gap);
      if (lost.size) throw new Error(`It needs ${Math.ceil(size[0] + gap)} × ${Math.ceil(size[1] + gap)} mm with room for the tool round it, and there are ${room().map(Math.round).join(" × ")}.`);
      const { id } = await mill.call("add", flat ? { shapes } : { triangles: model.triangles });
      const ids = new Map([[made, id]]);
      said = (part) => { if (made.busy) { made.busy.part = part; const button = body.querySelector("[data-work]"); if (button) button.textContent = `Working it out… ${Math.floor(part * 100)}%`; } };
      const plan = await workOut(mill, ids, { on: stocks[0].on, size: room(), thick, tools: made.tools, how: made.how });
      const seen = await mill.call("look"), text = new TextDecoder().decode((await mill.call("gcode", { name })).subarray(0, 2000));
      const order = [...text.matchAll(/^; tool \d+ = (.*)$/gm)].map((m) => made.tools.find((t) => called(t).toLowerCase() === m[1].toLowerCase()) || { kind: "flat", width: 0 });
      made.plan = { ...plan, look: seen, stocks, ids, order, margin: gap / 2 };
    } finally { said = () => {}; made.busy = null; }
  }
  const forget = async () => { const { ids } = made.plan || {}; made.plan = null; if (ids && engine && !engine.dead) for (const id of ids.values()) await engine.call("remove", id).catch(() => {}); };
  async function put() {
    made.busy = { part: 0.001 }; render();
    try {
      const mill = await ready(host), { stocks, ids } = made.plan, parts = [], thick = Number(made.thick), sheet = `${made.title}, ${number(thick)} mm`;
      for (const [n, { on, copies }] of stocks.entries()) {
        if (n) await workOut(mill, ids, { on, size: room(), thick, tools: made.tools, how: made.how });
        const title = stocks.length > 1 ? `${name}, stock ${n + 1}` : name, bytes = await mill.call("gcode", { name: title, sheet });
        const id = await host.send(`${title}.gcode`, bytes, (some) => { made.busy.part = (n + some) / stocks.length; const button = body.querySelector("[data-put]"); if (button) button.textContent = `Sending… ${Math.floor(made.busy.part * 100)}%`; }, [made.i]);
        parts.push({ name: title, copies, files: [id] });
      }
      if (!root.isConnected) return;
      await host.queue({ name, copies: 1, parts });
    } finally { made.busy = null; }
    // It is in the queue already, and what is remembered is only for the next time.
    leave(await keepStock(host, made.i, { name: made.title, tools: made.tools }, made.how).then(() => undefined, () => `${name} is in the queue. The tools' numbers could not be kept for the next time`));
  }
  let leave;
  const done = new Promise((resolve) => { leave = (say) => { forget().catch(() => {}); root.remove(); resolve(say); }; });
  root.addEventListener("click", async (e) => {
    const b = e.target.closest("button"); if (!b || b.disabled) return;
    const d = { ...b.dataset };
    if ("leave" in d) return leave();
    if (made.busy) return;
    gather(); made.problem = ""; made.missed = "";
    try {
      if ("change" in d) await forget();
      else if ("put" in d) return await put();
      else if ("work" in d) await work();
      else if (d.do) { const l = drawing.layers[+d.layer], now = made.does.get(l.key); made.does.set(l.key, { is: d.do, deep: now.deep ?? "" }); }
      else if (d.turn) turn({ x: [1, 0, 0, 0, 0, -1, 0, 1, 0], y: [0, 0, 1, 0, 1, 0, -1, 0, 0], z: QUARTER }[d.turn]);
      else if (d.count) made.copies = Math.max(1, Math.min(200, made.copies + +d.count));
      else if (d.mill) { made.i = +d.mill; choose(known(machine()).stocks[0] || null); }
      else if (d.stock) choose(d.stock === "new" ? null : known(machine()).stocks[+d.stock]);
      else toolTap(made, d);
    } catch (error) { made.problem = error.message; }
    if (!root.isConnected) return;
    render();
    if (made.plan) root.scrollTo(0, 0);
    if (made.missed) $(`mill-${made.missed}`)?.focus();
  });
  root.addEventListener("keydown", (e) => { if (e.key === "Escape") leave(); });
  render();
  return done;
}

// ---------------------------------------------------------- many parts at once

/** What an assembly says of a layer: `cut`, `none`, `["pocket", 3]` or `["mark", 0.5]`. */
function saidOf(l, does) {
  const v = does?.[l.name] ?? does?.[l.colour] ?? usually(l);
  const [is, deep] = Array.isArray(v) ? v : typeof v === "string" ? [v] : [v.is, v.deep];
  if (is === "area") throw new Error("It has something to engrave, which takes a laser");
  if ((is === "pocket" || is === "mark") && !(Number(deep) > 0)) throw new Error(`It does not say how deep ${l.name ? `the layer “${l.name}”` : `what is ${l.colour}`} is cut`);
  return { is, deep };
}
/**
 * Mills parts of an assembly: `docs/slicer.md`, "Many parts at once". Those that say the same in
 * `with` share a stock. A part is one stock, or several that are alike.
 */
async function openJobs(host, { models, jobs }) {
  const parts = [], left = [], lots = new Map(), known_ = new Map();
  for (const job of jobs) {
    try {
      const model = models[job.model], thick = job.on[0].thick, what = {};
      if (/\.(svg|dxf)$/i.test(model.name)) {
        if (!known_.has(job.model)) known_.set(job.model, read(new TextDecoder().decode(model.data)));
        const drawing = known_.get(job.model);
        Object.assign(what, { shapes: shapesOf(drawing, (l) => saidOf(l, job.settings?.does), thick), size: [...drawing.size, 0] });
        if (!what.shapes.length) throw new Error("There is nothing to cut in it");
      } else {
        const { triangles, high } = turnedBy(modelOf(model.name, model.data), job.turn || STRAIGHT);
        if (high[2] > thick + 0.02) throw new Error(`It is ${number(high[2])} mm high, and the stock only ${number(thick)} mm thick`);
        Object.assign(what, { triangles, size: high });
      }
      const key = JSON.stringify([job.with ?? job.id, job.on]);
      if (!lots.has(key)) lots.set(key, { on: job.on, pieces: [] });
      lots.get(key).pieces.push({ of: job, name: job.name, ...what });
    } catch (e) { left.push({ job: job.id, why: e.message }); }
  }
  // First everything that has to be asked, so that somebody can go away afterwards.
  for (const lot of lots.values()) {
    lot.ways = [];
    for (const { machine: i, stock, thick, size } of lot.on) {
      const station = host.machines()[i], { stocks, how } = known(station), same = stocks.find((s) => s.name.toLowerCase() === stock.toLowerCase());
      let way = same && { tools: same.tools, how };
      if (!way || wrongIn(way.tools, way.how, station.spindle)) way = await askStock(host, i, stock, thick, lot, same);
      if (way) lot.ways.push({ i, station, stock, thick, room: station.size.slice(0, 2).map((v, k) => Math.min(v, size?.[k] ?? v)), ...way });
    }
  }
  const mill = await ready(host), all = [...lots.values()].reduce((n, lot) => n + lot.ways.length, 0);
  let done = 0;
  for (const { on, pieces, ways } of lots.values()) {
    if (!ways.length) { pieces.forEach(({ of }) => left.push({ job: of.id, why: "left out" })); continue; }
    // Every mill gets the same on each of its stocks: what fits on all of them.
    const room = [0, 1].map((k) => Math.min(...ways.map((w) => w.room[k]))), gap = Math.max(...ways.map((w) => gapFor(w.tools)));
    const { stocks, lost } = await layOut(mill, pieces.flatMap((p) => Array.from({ length: p.of.count }, () => p)), room, gap);
    lost.forEach(({ of }) => left.push({ job: of.id, why: "size" }));
    const names = stocks.map(({ on: some, copies }, n) => {
      const titles = [...new Set(some.map(({ piece }) => piece.name))];
      return { name: `${titles.length > 1 ? on[0].stock : titles[0]}${stocks.length > 1 ? `, stock ${n + 1}` : ""}`, copies, files: [], holds: [...new Set(some.map(({ piece }) => piece))].map((piece) => ({ job: piece.of.id, count: some.filter((p) => p.piece === piece).length })) };
    });
    const ids = new Map();
    for (const piece of pieces) if (!lost.has(piece)) ids.set(piece.of, (await mill.call("add", piece.triangles ? { triangles: piece.triangles } : { shapes: piece.shapes })).id);
    try {
      for (const { i, station, stock, thick, tools, how } of ways) {
        for (const [n, { on: some }] of stocks.entries()) {
          const share = (part) => host.doing((done + (n + part) / stocks.length) / all);
          said = (part) => share(0.8 * part);
          const plan = await workOut(mill, ids, { on: some, size: room, thick, tools, how }), [bad] = wordsFor(plan, tools).filter((one) => one.bad);
          if (bad) throw new Error(`${names[n].name}: ${bad.text}`);
          const bytes = await mill.call("gcode", { name: names[n].name, sheet: `${stock}, ${number(thick)} mm` });
          names[n].files.push(await host.send(`${names[n].name} ${station.name}.gcode`, bytes, (part) => share(0.8 + 0.2 * part), [i]));
        }
        done += 1; host.doing(done / all);
      }
      parts.push(...names);
    } catch (e) { pieces.forEach(({ of }) => { if (!left.some((l) => l.job === of.id)) left.push({ job: of.id, why: e.message }); }); }
    said = () => {};
    for (const id of ids.values()) await mill.call("remove", id);
  }
  host.made({ parts, left });
  host.closed();
}

/** Asks for the tools for a stock that a mill does not know. Answers with them, or with nothing if these parts are to be left out. */
function askStock(host, i, title, thick, lot, same) {
  return new Promise((resolve, reject) => {
    const station = host.machines()[i], { stocks, how } = known(station), { root, body } = newScreen(`How to mill ${title}`);
    const made = { tools: structuredClone(same?.tools || stocks[0]?.tools.map((t) => ({ ...t, depth: "", feed: "", plunge: "", turns: "" })) || [EMPTY()]), how: { ...how }, more: false };
    let missed = "", problem = "", from = null;
    const curved = lot.pieces.some((p) => p.triangles);
    host.shown(true);
    const render = () => {
      body.innerHTML = `<div class="top"><h3 class="big">${esc(title)}, ${number(thick)} mm</h3><button class="side" data-leave>Stop</button></div>
        <p style="margin-top:.6rem">${esc(station.name)} has not cut this yet. It is for ${esc([...new Set(lot.pieces.map((p) => p.name))].join(", "))}${curved ? ", which may be curved: a ball nose makes that smooth" : ""}.</p>
        ${stocks.length ? `<div class="kinds" role="group" aria-label="Begin with the numbers of another stock">${stocks.map((s, k) => chip("stock", k, `As ${s.name}`, from === k)).join("")}</div>` : ""}
        <div class="group">${toolFields(made.tools, made.how, missed, made.more)}${ADVICE}</div>
        <p class="danger" role="alert" style="margin-top:.8rem">${esc(problem)}</p>
        <div class="actions"><button class="main" data-go>Go on</button><button class="side" data-skip>Leave these parts out</button></div>`;
    };
    const over = (f, value) => { root.remove(); host.shown(false); f(value); };
    root.addEventListener("click", (e) => {
      const b = e.target.closest("button"); if (!b) return;
      const d = { ...b.dataset };
      if ("leave" in d) return over(reject, new Error(""));
      if ("skip" in d) return over(resolve, null);
      gatherTools(made.tools, made.how); [missed, problem] = ["", ""];
      if (d.stock) { from = +d.stock; made.tools = structuredClone(stocks[from].tools); }
      else if (!toolTap(made, d) && "go" in d) {
        const wrong = wrongIn(made.tools, made.how, station.spindle);
        // Kept before the next one is asked for, which may be as this one.
        if (!wrong) { b.disabled = true; return void keepStock(host, i, { name: title, tools: made.tools }, made.how).catch(() => {}).then(() => over(resolve, { tools: made.tools, how: made.how })); }
        [missed, problem] = wrong;
      }
      render();
      if (missed) $(`mill-${missed}`)?.focus();
    });
    render();
  });
}

const OPENS = {
  models: (host) => openThings(host),
  jobs: (host, m) => { openJobs(host, m).catch((e) => { document.getElementById("mill")?.remove(); host.closed(e.message); }); },
};
const ACCEPT = ".stl,.obj,.svg,.dxf,image/svg+xml";
