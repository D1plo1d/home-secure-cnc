// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The app of a workshop: 3D printers, CNC machines and laser cutters, what is loaded in them,
// and what there is to make. It runs in a sandboxed frame inside the Home
// Secure page and reaches the device only through it; every request travels
// inside the end-to-end session that page holds. The requests are in
// proto/shop.proto, and Home Secure's proto.js puts them into bytes.
"use strict";

// ------------------------------------------------------------ the device

const pending = new Map();
let nextId = 0;
// Asks something of the page around the app.
const askPage = (message) => new Promise((resolve, reject) => {
  const id = ++nextId;
  pending.set(id, { resolve, reject });
  parent.postMessage({ homeSecure: 1, id, ...message }, "*");
});
const send = (bytes) => askPage({ request: bytes });

class Refused extends Error {}
class NotUnderstood extends Error { constructor() { super("the device did not understand"); } }

// Home Secure hands on to the printer what begins with this.
const MACHINE = 0x60;
/** What an `Answer` says: nothing, a number, a text, what is in its JSON, a piece, or what is wrong. */
function heard(bytes) {
  let answer = {};
  // A page or a device from before this answers with other bytes.
  try { answer = decode(messages.Answer, bytes); } catch { /* It says nothing that is known here. */ }
  const [what, said] = Object.entries(answer)[0] || [];
  if (what === "refused") throw new Refused(said);
  if (!what || what === "notUnderstood") throw new NotUnderstood();
  return what === "json" ? JSON.parse(said) : what === "passedOn" ? heard(said) : what === "done" ? undefined : said;
}
// Asks this device something, whatever device it is about.
const askHere = async (what, about = {}) => heard(new Uint8Array(await send(joined([[MACHINE], encode(messages.Request, { [what]: about })]))));
/** Asks the device that it is about: a `Request` of `proto/shop.proto`, by the name of its field. */
/** Tells a device what a machine is. Settings that are longer than a request may be go there in pieces. */
async function setUp(all) {
  const PIECE = 24000, bytes = new TextEncoder().encode(all.settings), whole = new TextDecoder();
  let before = 0;
  // A letter may be several bytes: what is cut off of one goes with the next piece.
  for (let at = 0; bytes.length - at > PIECE; at += PIECE) {
    const settings = whole.decode(bytes.subarray(at, at + PIECE), { stream: true });
    await ask("setUp", { machine: all.machine, settings, more: true, before });
    before += new TextEncoder().encode(settings).length;
  }
  return ask("setUp", { ...all, settings: before ? new TextDecoder().decode(bytes.subarray(before)) : all.settings, before });
}
async function ask(what, about = {}) {
  const [device, exact] = addressed(about);
  if (!device) return askHere(what, exact);
  const answer = await askOther(device, what, exact);
  // It may have changed something there.
  const known = states.get(device);
  if (known && what !== "readFile") known.fresh = 0;
  return answer;
}
// Asks another device through this one, which gives a number to ask for the answer with.
async function askOther(device, what, about = {}) {
  const number = await askHere("passOn", { device: bytesOf(device), group: groupOf.get(device), request: encode(messages.Request, { [what]: about }) });
  for (let wait = 30; ; wait = Math.min(wait * 1.5, 400)) {
    await pause(wait);
    try { return await askHere("answerOf", { number }); } catch (e) { if (e.message !== "not yet") throw e; }
  }
}
// A name of 255 bytes at most, cut at a whole character.
function short(text) {
  const bytes = new TextEncoder().encode(text);
  let end = Math.min(bytes.length, 255);
  while ((bytes[end] & 0xc0) === 0x80) end -= 1;
  return new TextDecoder().decode(bytes.subarray(0, end));
}
const u32 = (bytes) => new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
const json = (bytes) => JSON.parse(new TextDecoder().decode(bytes));

// --------------------------------------------------------- several devices
//
// Printers with a device each can share a queue. The app talks to one of them,
// and through it to the others: a request is about a machine, a package or a file,
// and goes to the device that has it. Here all of them are one shop: machines are
// numbered through, this device's first, and the numbers of packages and files say
// which device they are of. The queue that they share every one of them has, so it is
// this device's that is shown, and of the others' only what nobody else has yet.

const PER_DEVICE = 2 ** 32; // Copies of what other devices have are numbered from 2 ** 31.
const devices = [""];   // Their names, in the order they were met; this one first.
const states = new Map(); // What each of the others last said of itself.
const groupOf = new Map(); // The groups of those that are further away.
const numbered = (device, id) => devices.indexOf(device) * PER_DEVICE + id;
const bytesOf = (device) => Uint8Array.from(device.match(/../g) || [], (pair) => parseInt(pair, 16));
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

// Which device a request is for, with the numbers put as that one has them.
function addressed(about) {
  if (about.machine !== undefined) {
    const station = shop?.stations[about.machine];
    return station ? [station.at.device, { ...about, machine: station.at.i }] : ["", about];
  }
  for (const what of ["package", "file"]) {
    if (about[what] !== undefined) return [devices[Math.floor(about[what] / PER_DEVICE)] || "", { ...about, [what]: about[what] % PER_DEVICE }];
  }
  return ["", about];
}

// How long what another device said of itself holds: it goes on saying how its
// machines stand for a minute after it was asked.
const FRESH = 40000;
// With a machine's slicing profile is what a person has found out about the sheets that its laser
// cuts, behind this.
const SHEETS = "\n\f";
function sheetsIn(slicing = "") { const at = slicing.startsWith('{"sheets"') ? 0 : slicing.indexOf(SHEETS); return at < 0 ? { slicing, sheets: "" } : { slicing: slicing.slice(0, at), sheets: slicing.slice(at).trimStart() }; }
/** The two together, as a device keeps them. */
const slicingWith = ({ slicing = "", sheets = "" }) => (sheets ? slicing + SHEETS + sheets : slicing);
const has = (station, tool) => station.tools.includes(tool);
/** Whether it has a print head, and so filament; and whether anything moves X, Y and Z. */
const hasHead = (station) => has(station, "printer") && (!!station.relay || station.nozzle > 0), isStill = (station) => station.moves === "none";
// What the job on it is made with, or what it is being set up for.
const toolOf = (station) => has(station, "printer") && !hasHead(station) ? "printer" : shop.files.find((f) => f.id === station.work.file)?.needs.kind || station.live.uses;
// One shop out of what every device says of itself.
function together(own) {
  const others = own.group?.others || [], all = { ...own, stations: [], packages: [], files: [], gone: [] };
  const add = (device, state) => {
    state.stations.forEach((s, i) => all.stations.push({
      ...s, ...sheetsIn(s.slicing),
      // Devices that do not say so yet have one tool.
      tools: s.tools || [s.kind], scale: s.scale ?? s.spindle, live: { uses: s.kind, ...s.live }, next: s.next && { ...s.next, file: numbered(device, s.next.file) },
      at: { device, i, no: s.no }, work: s.work.file === undefined ? s.work : { ...s.work, file: numbered(device, s.work.file) } }));
    all.files.push(...state.files.map((f) => ({ ...f, id: numbered(device, f.id) })));
    const known = new Set(all.packages.map((p) => p.key));
    all.packages.push(...state.packages.filter((p) => !device || p.share !== "group" && !known.has(p.key)).map((p) => ({ ...p, id: numbered(device, p.id), book: p.book && numbered(device, p.book), parts: p.parts.filter((part) => !p.guest || part.copies).map((part) => ({ ...part, files: part.files.map((f) => numbered(device, f)), sets: part.sets || [], taking: part.taking || [], pieces: part.pieces || [] })) })));
  };
  add("", own);
  for (const { id, up, names, apart } of others) {
    const state = states.get(id)?.state;
    if (up && state) add(id, state); else all.gone.push(...names.map((name) => ({ name, up, apart })));
  }
  all.own = own.stations.length; all.near = all.stations.length;
  // Somebody looks at one of another group. What that has in its queue is not shown here.
  const far = visiting && !others.some((o) => o.id === visiting.device) && states.get(visiting.device)?.state;
  if (far) add(visiting.device, { ...far, packages: [] });
  all.packages.sort((a, b) => a.rank - b.rank || (a.key < b.key ? -1 : 1));
  return all;
}

// ------------------------------------------------------------- who may what

// What each button takes, by what is to be allowed (`crates/hs-shop/src/access.rs`). The
// devices refuse whatever they are asked without it; here it is only not shown. What only
// looks at something is in no list.
const TAKES = {
  "printer.add": ["add-done"],
  "printer.queue": ["top", "first", "hold", "remove", "job-hold", "job-remove", "retry", "wish", "wish-each", "by-hand", "may-ask", "spoilt"],
  "printer.take-back": ["take-back", "unlend"],
  "printer.run": ["pause", "resume", "skip", "align", "cancel", "home", "here", "let-go", "level", "macros", "advance", "jog", "heat", "thing", "thing-by", "thing-switch", "light-off", "speed", "power", "frame", "laser-start", "zero", "touch", "touches", "setup-done", "clear", "clear-stop", "rest", "go-on", "give-up", "cool", "trim", "material", "load-wanted", "load", "loaded", "unload", "hand", "go", "swaps", "anyway", "carry-on", "off", "guide-next", "guide-more", "guide-stop", "films", "rests", "rests-off", "rests-own", "parks", "parks-off", "roll-left", "roll-forget", "recording-forget"],
  "printer.settings": ["setup", "slicing", "jig", "unset", "forget-away", "label-size", "label-other", "lock-screen", "tongue-set", "lapse-forget", "lapses-forget", "look-through", "sight"],
};
const COUNTS = ["copies", "part-copies", "job-copies"]; // Their number stays to be seen.
const may = (what) => !shop?.may || shop.may.includes(what);
function onlyWhatTheyMay() {
  const without = Object.entries(TAKES).flatMap(([what, acts]) => (may(what) ? [] : acts));
  if (!may("printer.queue")) without.push(...COUNTS);
  const rules = without.map((act) => `[data-act="${act}"]`);
  if (!may("printer.add")) rules.push(".dock");
  $("may").textContent = rules.length ? `${rules.join()}{display:none!important}` : "";
}

// ------------------------------------------------------------- the state

let shop = null;       // Everything, as the devices last told it.
let looking = null, after = null, lost = 0; // How often in a row the device was not reached.
/** Asks how everything stands. Done once that is known, and not as it was before this was called: whoever asks while it looks already waits for one look more. */
function look() {
  if (looking) return (after ||= looking.then(() => { after = null; return look(); }));
  return (looking = lookNow().finally(() => { looking = null; }));
}
let stocked = false; // Whether it has been begun to get the slicers that are not here.
async function lookNow() {
  try {
    const own = await ask("look");
    if (own.guest) { lost = 0; return void onePrint(own); }
    const here = own.group?.others.filter((o) => o.up) || [];
    for (const { id } of here) if (!devices.includes(id)) devices.push(id);
    await Promise.all(here.filter(({ id }) => !(Date.now() - (states.get(id)?.fresh || 0) < FRESH)).map(async ({ id }) => {
      try { states.set(id, { state: await askOther(id, "look"), fresh: Date.now() }); } catch (e) { if (!(e instanceof Refused || e instanceof NotUnderstood)) throw e; }
    }));
    await getLine(own.line);
    shop = together(own); lost = 0; onlyWhatTheyMay(); speak();
  } catch (e) {
    // It may only be busy, or the network slow. Whoever has a list on the screen is told after a while.
    lost += 1;
    if (lost > 2 || shop) toast(`Could not reach the device: ${e.message}`);
    if (lost < 8) setTimeout(look, Math.min(250 * 2 ** lost, 5000));
  }
  if (lost) return;
  draw(); $("files").accept = accept(); tellBench();
  if (!stocked) { stocked = true; setTimeout(stock, 3000); }
}
setInterval(() => { if (shop?.group || shop?.line) look(); }, FRESH / 2);

// ------------------------------------------------------------- one print

// Somebody has a link that lets them watch one print, and is shown that alone: how far it is,
// and what the camera sees while it is printed. The device tells them nothing else.
let follows = null; // Its screen, once there is one.
function onePrint({ print, on = [], elsewhere = [] }) {
  if (!follows) {
    $("may").textContent = ".dock,#farm,#stations,#more,#queue{display:none!important}";
    $("card").innerHTML = `<div class="card"><p id="one-says"></p><div class="bar"><i id="one-far"></i></div><p class="muted small figures" id="one-left"></p></div><div class="eye" id="one-eye" hidden><canvas width="1280" height="720" role="img" aria-label="What the camera sees now"></canvas></div>`;
    follows = { live: null };
    setInterval(look, 3000);
  }
  const [here] = on, there = elsewhere.find((one) => one.up);
  if (!here && there && follows.went !== there.device) {
    // Another printer makes it: that one can show it.
    follows.went = there.device;
    askPage({ go: there.device }).catch(() => {});
  }
  const far = here ? here.at / Math.max(1, here.len) : print?.made ? 1 : 0, minutes = here?.left;
  if (print) $("title").textContent = plain(print.name);
  speak();
  $("one-says").textContent = said(!print ? "It is not in the queue any more: done, or taken out." : print.made ? "It is done." : here ? `${here.goes ? "Being printed" : "Waiting"} on ${here.name}` : there ? `Being printed on ${there.name}` : print.held ? "It is held back for now." : "It waits its turn.");
  $("one-far").style.width = `${Math.round(far * 100)}%`;
  $("one-left").textContent = said([print?.copies > 1 && `${print.whole} of ${print.copies} done`, here && `${Math.round(far * 100)}%`, here && minutes !== undefined && `about ${duration(minutes * 60)} left`].filter(Boolean).join(" · "));
  // The printer's own camera, or one that is a device of its own.
  const eye = $("one-eye"), from = here?.through || (here?.seen ? "here" : "");
  eye.hidden = !from;
  const drop = () => { follows.live?.then((stop) => stop?.()); follows.live = null; };
  if (from !== follows.from) { drop(); Object.assign(follows, { from, wait: 6000 }); }
  // Between two copies the device stops showing it. A camera that cannot be reached is asked less and
  // less often.
  if (follows.live && !document.hidden && Date.now() > follows.last + follows.wait) { drop(); follows.wait = Math.min(300000, 2 * follows.wait); }
  if (from && !follows.live) {
    follows.last = Date.now();
    follows.live = script("film.js", "hsFilm").then(({ live }) => live(eye.querySelector("canvas"), () => {}, here.through), () => null);
  }
}

addEventListener("message", (e) => {
  if (e.source !== parent || e.data?.homeSecure !== 1) return;
  if (e.data.shown && follows) Object.assign(follows, { last: Date.now(), wait: 6000 });
  if (e.data.id) {
    const waiting = pending.get(e.data.id);
    pending.delete(e.data.id);
    if (e.data.error) waiting?.reject(new Error(e.data.error)); else waiting?.resolve(e.data.response);
  } else if (e.data.event) {
    const event = new Uint8Array(e.data.event);
    if (event[0] !== 77) return; // 'M'
    const { rev, i, live, from = "" } = json(event.slice(1));
    if (!shop) return;
    const station = shop.stations.find((s) => s.at.device === from && s.at.i === i), known = from ? states.get(from) : null;
    if (station) station.live = { uses: station.kind, ...live };
    if (known?.state.stations[i]) known.state.stations[i].live = live;
    if (from && known?.state.rev !== rev) { if (known) known.fresh = 0; look(); } else if (!from && rev !== shop.rev) look(); else draw();
  } else if (e.data.name) {
    $("title").textContent = e.data.name;
    if (typeof e.data.tongue === "string") { outside = e.data.tongue; speak(); }
  }
});

// ---------------------------------------------------------------- words

const $ = (id) => document.getElementById(id);
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const many = (n, one, more = one + "s") => `${n} ${n === 1 ? one : more}`;
const plain = (name) => name.replace(/\.(gcode|gco|g|nc|ngc|cnc|tap)$/i, "").replace(/[_]+/g, " ").trim();
function duration(seconds) {
  const minutes = Math.max(1, Math.round(seconds / 60));
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 && hours < 24 ? `${hours} h ${minutes % 60} min` : `${hours} h`;
}
const COLOURS = { "#ffffff": "white", "#1a1a1a": "black", "#8d9299": "grey", "#c8372d": "red", "#e8782a": "orange", "#ecc531": "yellow", "#3f9b57": "green", "#2f6fc4": "blue", "#7a4fb3": "purple", "#e58fb1": "pink", "#8a5a34": "brown", "#cfe3ea": "clear" };
const KINDS = ["PLA", "PETG", "ABS", "ASA", "TPU", "PA", "PC"];
// The nearest colour that has a name. One with hardly any colour in it is black,
// grey or white, however close brown may be.
function colourName(hex) {
  const parts = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  if (!/^#[0-9a-f]{6}$/i.test(hex || "")) return "";
  const mine = parts(hex);
  const far = (other) => parts(other).reduce((sum, v, i) => sum + (v - mine[i]) ** 2, 0);
  const bright = Math.max(...mine), plain = bright - Math.min(...mine) < 24;
  if (plain && !COLOURS[hex.toLowerCase()]) return bright < 90 ? "black" : bright > 215 ? "white" : "grey";
  return COLOURS[Object.keys(COLOURS).sort((a, b) => far(a) - far(b))[0]];
}
const colourOf = (hex) => /^#[0-9a-f]{6}$/i.test(hex || "") ? hex : "transparent";
const materialName = (m) => [m.finish, colourName(m.colour), m.kind].filter(Boolean).join(" ");
// What is special about how a filament looks, by its maker's name for it.
const FINISHES = { silk: /silk|satin/i, matte: /\bmatt?e?\b/i, clear: /transparent|translucent|\bclear\b|crystal/i, glow: /glow/i, sparkle: /sparkl|glitter|galaxy/i, wood: /wood/i, marble: /marble/i, carbon: /carbon|\bCF\b/i };
const finishOf = (name = "") => Object.keys(FINISHES).find((f) => FINISHES[f].test(name)) || "";
// The end of a roll that the device does not count on, in millimetres: END in crates/hs-shop.
const LAST = 3000;
// How much filament so many millimetres are, by what a metre of it weighs in grams.
function amount(mm, weight) {
  const grams = mm / 1000 * weight;
  if (!weight) return `${Math.round(mm / 1000)} m`;
  return grams >= 995 ? `${+(grams / 1000).toFixed(2)} kg` : `${grams >= 100 ? 10 * Math.round(grams / 10) : Math.round(grams)} g`;
}
const leftWords = (roll) => (roll?.left === undefined ? "" : `about ${amount(roll.left, roll.weight)} left`);
const material = (m) => `<span class="chip">${m.colour ? `<i class="dot" style="background:${colourOf(m.colour)}"></i>` : ""}${esc(materialName(m))}</span>`;

// Where a machine's filament comes from: most have one place, and that has no name.
const spotsOf = (s) => s.spots?.map((spot, k) => (k === s.live.feeds ? { ...spot, left: s.live.roll } : spot)) || [{ name: "", loaded: s.loaded, roll: s.roll, left: s.live.roll }];
const dots = (all) => `<span style="display:inline-flex;gap:.25rem;vertical-align:middle">${all.map((m) => `<i class="dot" style="background:${colourOf(m?.colour)}${m ? "" : ";opacity:.35;border-style:dashed"}" title="${m ? esc(materialName(m)) : "Empty"}"></i>`).join("")}</span>`;

const NEVER = {
  filaments: "Prints with more filaments than a printer here has room for",
  kind: "No machine here can make this kind of file", model: "Made for another model of machine", elsewhere: "Its machine cannot make it",
  size: "Too big for any machine here", nozzle: "Needs another nozzle", layer: "Its layers are too thin for any machine here",
  heat: "Needs more heat than any machine here has", spindle: "Needs a faster spindle", version: "Needs newer software than any machine here has", sliced: "Sliced for a printer that is not here. Add the model again", eyes: "It looks through a camera that no machine here has, or that has not learned yet how it sees it",
};
const TROUBLE = {
  unreadable: "a line of the file could not be read", "out of bounds": "the file goes outside the machine", "not homed": "the file moves before homing",
  cold: "the file pushes filament through a cold nozzle", "too hot": "the file wants more heat than allowed", cannot: "the file asks for something this machine cannot do",
  "no touch": "the probe touched nothing", pin: "the probe's pin does not move", pressed: "something pushed the probe before it went down", "too fast": "Z would have to go faster than max_z_accel and max_z_velocity allow", fades: "the bed is too uneven for what [bed_mesh] says of fade_end or fade_target", "too much": "the file pushes more filament at once than the settings allow", unsteady: "the probe felt the same place at heights that are too far apart", uneven: "the bed's screws need a turn", askew: "the motors that lift it could not put it straight", macro: "something that the machine itself has to work out did not come out", "no shake": "its accelerometer says nothing that anything can be made of", useless: "nothing was found that evens this motor out, so it stays as it was", nozzle: "the nozzle came off its head",
};
const REFUSAL = {
  "may not": "That is up to an admin",
  "old page": "The page around this app is too old for that. Close it and open it again", "no filament": "There is no filament in it: put some in first", gone: "It is not known any more", away: "It cannot be reached now", busy: "Not while it is doing something else", "not homed": "Home the machine first", "by hand": "Push it to its place by hand first, and say so", cold: "The nozzle is too cold", "too hot": "That is hotter than allowed",
  "out of bounds": "That is outside the machine", "no room": "There is no room for this file on the device", "queue full": "The queue is full: remove something first", "group full": "The shared queue is full: remove what is made first", apart: "Not while more than half of the devices that share the queue cannot be reached", "no card": "The SD card is not in", "one more": "This device cannot drive another machine", cannot: "This machine cannot do that", "not measured": "Somebody has to measure first how far its motors move it", unfinished: "Say first whether the print goes on",
  "old slicer": "The slicer here is from before assemblies. Update it first", "lid open": "It is open: shut the lid or the door first", "no board": "One of its own boards does not answer yet", "not cooled": "It is not cooled: look at the chiller or the pump", "no size": "Say how many mm that is", "no picture": "The camera shows nothing yet", "not touched": "First say when the tip is on the dot",
};
// Where a person pushes a machine that has no switches at the ends of some of its axes.
function placeWords({ corner: ends = [], tools, min }) {
  // One that hangs from cables has its zero somewhere in the middle, and not at an end.
  if (ends[0] && ends[1] && ends[2] && min[0] < -20) return "By hand, take the head to where X, Y and Z are all 0, and keep the cables tight.";
  const word = (k, low, high) => (ends[k] ? (ends[k] === "high" ? high : low) : ""), x = word(0, "left", "right"), y = word(1, "front", "back"), z = word(2, "down to where it is 0", "all the way up");
  const what = tools.includes("printer") || tools.includes("laser") ? "the head" : "the tool", to = x && y ? `to the ${y} ${x} corner` : x ? `all the way to the ${x}` : y && `all the way to the ${y}`;
  const push = [to && `push ${what} ${to}`, z && `turn Z ${z}`].filter(Boolean).join(", and ");
  return push && `By hand, ${push}.${y ? ` If ${tools.includes("mill") ? "the table" : "the bed"} moves instead, push that: ${what} has to end up over its ${to.replace(/^(to|all the way to) the /, "")}${x ? "" : " edge"}.` : ""}`;
}
/** What finds a switch on machines whose head hangs from something, or that turn their bed. */
const ENDS = { delta: ["The left tower", "The right tower", "The back tower"], rotary_delta: ["The first arm", "The second arm", "The third arm"], deltesian: ["The left carriage", "", "The right carriage"], polar: ["The arm"] };
/** `fan_generic chamber_fan`, as people say it. */
const nameOf = (section) => { const [kind, ...name] = section.split(/\s+/), words = name.join(" ").replace(/_/g, " "); if (section === "z_thermal_adjust") return "The frame"; if (/^stepper_[d-g]$/.test(section)) return `The ${["fourth", "fifth", "sixth", "seventh"]["defg".indexOf(section[8])]} cable`; if (/^(stepper|dual_carriage|extra_carriage) /.test(section)) return `The ${section.startsWith("stepper") ? "motor" : "carriage"} ${words}`; if (/^(stepper_|extruder\d|dual_carriage$)/.test(section)) return section === "dual_carriage" ? "The second carriage" : section.startsWith("extruder") ? `Print head ${Number(section.slice(8)) + 1}` : `${section.slice(8, -1).toUpperCase()}'s motor no. ${Number(section.slice(-1)) + 1}`; return kind === "verify_heater" ? `The heater ${words}` : words.replace(/^./, (c) => c.toUpperCase()); };
/** What a sensor belongs to: the nozzle, the bed, or something that not every machine has. */
const sensorOf = (station, which) => ["nozzle", "bed"][which] || esc(nameOf(station.things?.find((thing) => thing.sensor === which)?.is || "thing it").toLowerCase());
/** Sensors that have read nonsense now and then. One bad reading is passed over, so nobody would know. */
const GLITCHES = 3;
const glitching = (station) => (station.live.glitches || []).map((count, which) => [sensorOf(station, which), count]).filter(([, count]) => count >= GLITCHES);
/** What a printer's own board is called: `mcu` is Klipper's name for the first. */
const boardIs = (name) => (name === "mcu" ? "the mainboard" : `the board ${esc(name ?? "")}`);
function stopped(live, station) {
  const board = boardIs(live.board).replace(/^t/, "T");
  const heater = sensorOf(station, live.which), axis = "XYZ"[live.which], probe = station.levels && live.which === 2 && !station.round;
  return {
    pressed: ["Stopped", "Everything is off. Make sure that it is safe before going on."],
    sensor: [`The ${heater} sensor is not reading`, "Everything is off. Switch the machine off at the wall and check the sensor's wire."],
    "too hot": [`The ${heater} got too hot`, "Everything is off. It was hotter than allowed, or its sensor is shorted."],
    "not heating": [`The ${heater} is not getting hotter`, "Everything is off. The heater or its sensor may have come loose."],
    "losing heat": [`The ${heater} lost its heat`, "Everything is off. The heater or its sensor may have come loose."],
    switch: probe ? ["It did not find the bed", "Check that nothing is in the way and that the probe feels the bed."]
      : [`${ENDS[station.moves]?.[live.which] || axis} did not find its switch`, "Check that nothing is in the way and that the switch clicks."],
    "board lost": [`${board} does not answer`, "Everything is off. Check the cable to it."],
    "board sensor": [`A sensor on ${boardIs(live.board)} is not reading`, "Everything is off. Switch the machine off at the wall and check the wires of its sensors."],
    "board late": [`${board} was told too late`, "Everything is off. Check the cable to it, and if that is a CAN bus, that both of its ends have their resistor."],
    "board stopped": [`${board} stopped`, "Everything is off. Check the cable to it."],
    "board program": [`${board}: its Klipper does not suit`, live.lacks ? `It has no ${esc(live.lacks)}. If that is a pin, check it in the settings. If not, flash the board with a current Klipper.` : "Flash the board with a current Klipper, and check that the pins in the settings are its own."],
    "board driver": [`What drives a motor on ${boardIs(live.board)} does not answer`, "Everything is off. Check that the motors have power, and what the settings say of the drivers."],
    "board cell": [`The nozzle's load cell on ${boardIs(live.board)} is not right`, "It says nothing, or that the nozzle is pushed far too hard. Everything is off. Check that nothing pushes on the nozzle, and the cell's cable."],
    behind: behindIs(live.behind),
    phase: [`${ENDS[station.moves]?.[live.which] || axis}: its switch closed at the wrong place`, "It may be loose, or have been moved. If it is where it belongs, find its phase out anew: ENDSTOP_PHASE_CALIBRATE."],
    pin: ["The probe's pin does not move", "Everything is off. Look whether something is in its way, and at its cable."],
    door: ["The door was opened while something moved", "Everything is off. Shut it, and start again."],
    crashed: ["The head ran into something", "Everything is off. Take away what is in its way, and start the print again."],
    motion: ["The motors could not keep up", "Everything is off. This is a fault in the software: please report it."],
  }[live.why] || ["Stopped", "Everything is off."];
}

/** What is wrong with a board of Prusa's behind the printer's own, by `BoardFault::Behind`. */
function behindIs(what) {
  const off = "Everything is off. Switch the printer off at the wall.";
  return {
    255: ["The chamber's board does not answer", `${off} Check the cable to it, and that it still has Prusa's firmware.`],
    254: ["The bed's own board waits for its firmware's name", "It only listens to somebody who has the same Prusa firmware that this printer had last. Put that file on the card as PRUSA/FIRMWARE.BBF, and switch the printer off and on."],
    0: ["The bed's board has switched the mains off", `${off} Some of the current went elsewhere: the residual-current protection has tripped. Do not use the printer before somebody who knows about mains voltage has looked at it.`],
    1: ["The mains went away", "The bed's board says that the power failed."],
    3: ["The fan of the power supply does not turn", `${off} Check that nothing is in its way.`],
    6: ["The bed's sensor is not reading", `${off} Check its wire.`],
    7: ["The bed's sensor is shorted", `${off} Check its wire.`],
    10: ["A fan under the bed does not turn", `${off} Check that nothing is in its way.`],
    11: ["The other fan under the bed does not turn", `${off} Check that nothing is in its way.`],
    13: ["The mains are not right", "The bed's board says that their voltage or frequency is not what it should be."],
    14: ["The bed does not draw what it should", `${off} Its heater or the wire to that may be broken.`],
    16: ["The power supply is not right", off],
    17: ["The bed is not getting hotter as it should", `${off} Its heater or its sensor may have come loose.`],
    27: ["The bed's board is too hot", `${off} Let it cool down, and check its fan.`],
    28: ["The bed's board is too hot", `${off} Let it cool down, and check its fan.`],
    29: ["The bed's board was told nothing for too long", "It switched the bed off by itself, as it should."],
    30: ["The bed's board was told nothing for too long", "It switched the bed off by itself, as it should."],
    253: ["The print head does not answer", `${off} Check the cable to the head.`],
    252: ["The head does not see how hot the nozzle is", `It has put far more heat into it than it sees. ${off} Let it cool down, and look whether the nozzle sits right and what looks at it is clean.`],
    65: ["The nozzle is colder than it can be", `${off} The head's sensor for the nozzle may be broken or dirty.`],
    66: ["The head cannot read how hot the nozzle is", `${off} Look whether what looks at the nozzle is clean.`],
    67: ["The nozzle got too hot", `${off} Let it cool down. If it happens again, the head needs a repair.`],
    71: ["The head's load cell is not right", `${off} What it says does not come through whole. Check the head's cable.`],
    72: ["The print head has started anew by itself", "Everything is off. If it happens again, check the head's cable."],
    75: ["The print head is too cold", `${off} It is made for a warmer room, or its sensor is broken.`],
    76: ["The print head is too hot", `${off} Let it cool down, and check its fans. The chamber may be too warm.`],
    77: ["The print head is too cold", `${off} It is made for a warmer room, or its sensor is broken.`],
    78: ["The print head is too hot", `${off} Let it cool down, and check its fans. The chamber may be too warm.`],
  }[what] || (what >= 64 && what < 80 && ["The print head says that something is wrong", `${off} It says number ${what - 64}.`]) || ["The bed's board says that something is wrong", `${off} It says number ${what}.`];
}

// -------------------------------------------------------------- machines

function progress(station) {
  const { live, work } = station;
  const done = live.len ? live.at / live.len : 0;
  const left = live.left !== undefined && live.left > 0 ? live.left * 60 : (work.seconds || 0) * (1 - done);
  return { done, left };
}

/** What a printer with a firmware of its own says is wrong. */
const saysItself = (says) => esc(says) || "The printer gave it up. Its screen may say more";
function doing(station) {
  const { live, work } = station, { beyond } = live;
  if (beyond && !beyond.there) return beyond.never ? "Looking for it" : "Not reached";
  if (beyond?.sent !== undefined) return `Sending the file · ${Math.floor(100 * beyond.sent / live.len)}%`;
  if (beyond?.busy) return "Printing something that is not from here";
  switch (live.state) {
    case "homing": return live.shakes ? (live.shakes[1] ? `Shaking at ${Math.round(live.shakes[1])} Hz along ${"XY"[live.shakes[0]]}` : "Finding out how it shakes") : "Finding its place";
    case "errand": return "Running a macro";
    case "running": return live.heating ? "Warming up" : live.cools ? "Letting the nozzle cool, so that it does not drip" : live.uses === "printer" ? "Printing" : "Cutting";
    case "pausing": return "Coming to a pause";
    case "resuming": return live.heating ? "Warming up again" : "Going back to where it was";
    case "returning": return live.crashes ? "The head hit something. Finding its place again" : live.want.some((to, k) => to > live.heat[k] + 3) ? "Warming up" : live.want[0] ? "Finding its place" : "Reading how far it was";
    case "cancelling": return "Stopping";
    case "waiting": return "Waiting for you";
    case "stopped": return "Stopped";
  }
  if (station.guide) return "Changing material";
  if (work.is === "fetching") return `Getting ${esc(work.name || "the file")}${work.len ? ` · ${Math.floor(100 * work.got / work.len)}%` : ""}`;
  if (station.resting) return "Resting";
  if (work.is === "clear") return "Ready";
  return live.moving ? "Moving" : "";
}

// The laser's job that somebody has pressed Start for once.
let beside = null;
// What a machine needs of a person now, if anything: one thing at a time.
// As warm as the print had it: hotter than any bed gets.
const AS_PRINTED = 1000;
// What becomes of the bed while a print waits.
const bedWaits = ({ rests, heat, live, relay }) => (relay ? "" : live.cooled ? " The bed has gone off. See whether the print still sticks to it before it goes on."
  : ` After 10 minutes the nozzle goes off${!heat?.[1] ? "." : rests >= AS_PRINTED ? ". The bed stays warm for 24 hours." : rests ? `, and the bed rests at ${Math.round(rests)} °C.` : ", and the bed with it."}`);
// How thick a sheet of paper is, in mm; and whose prints somebody is about to give up.
const SHEET = 0.1, givingUp = new Set(), keyOf = (station) => `${station.at.device || ""}/${station.at.no}`;
/** What a mill's tools are called, in the order that a file wants them. */
const bitsOf = (needs) => (needs?.bits || "").split("\n").filter(Boolean);
function asks(station, i) {
  const { live, work, wants } = station, bed = station.kind === "printer" ? "bed" : "table";
  const act = (what, label, more = "", main = true) => `<button class="${main ? "main" : "side"}" data-act="${what}" data-i="${i}" ${more}>${label}</button>`;
  const box = (title, text, buttons, bad = false) => `<div class="needs${bad ? " bad" : ""}"><h3>${title}</h3>${text ? `<p class="small">${text}</p>` : ""}<div class="actions">${buttons}</div></div>`;
  if (live.beyond && !live.beyond.there && live.beyond.says) return box("It cannot be reached", `${esc(live.beyond.says)}${live.job ? " What it prints goes on without this device." : ""}`, (station.own ? act("setup", "Look at its settings", "", false) : "") + (live.job ? act("cancel", "Give this job up", "", false) : ""));
  if (live.state === "stopped") {
    const [title, text] = station.relay ? ["The printer has stopped", `${esc(live.beyond.says)} Everything is off. Make sure that it is safe before going on.`] : stopped(live, station);
    return box(title, text, act("clear-stop", "It is safe again"), true);
  }
  if (station.unchecked) return box("Not tried yet", "Somebody has to see that its motors and switches are right. It gets nothing to make before.", act("setup", "Go on", 'data-at="check"'));
  if (station.guide) return box("Changing the material", "", act("guide", "Go on"));
  // What a macro asks somebody: Klipper's action:prompt_begin.
  if (station.prompt) {
    const { title, texts, buttons } = station.prompt, first = Math.max(0, buttons.findIndex((b) => b.style === "primary")), no = live.state === "errand" ? "disabled" : "";
    return box(esc(title), texts.map(esc).join("<br>"), buttons.length ? buttons.map((b, k) => act("answer", esc(b.label), `data-k="${k}" ${no}`, k === first)).join("") : act("answer", "Close", "", true));
  }
  if (station.off) return box("The filament was taken out", `Write <strong class="tag">${esc(station.off.id)}</strong> on the roll. With that it is known again when you put it back on${station.off.left === undefined ? "" : `, with ${leftWords(station.off)}`}.`, act("off", "It is on it", 'data-empty="0"') + labelButtons(station.off) + act("off", "The roll is empty", 'data-empty="1"', false));
  if (live.state === "waiting") {
    const now = station.live.feeds || 0, on1 = spotsOf(station)[now], change = act("material", "Change the filament", `data-spot="${now}"`);
    if (station.live.due) return box(`Now ${material(station.live.due)}`, `The print goes on with that.${bedWaits(station)}`, act("next", "Change it") + act("material", "Another roll", "", false));
    if (live.why === "height") {
      const by = (v) => act("trim", `${v < 0 ? "−" : "+"}${Math.abs(v)}`, `style="flex:1 1 3.6rem;padding-inline:.4rem" data-by="${v}" ${live.moving ? "disabled" : ""} aria-label="${Math.abs(v)} mm ${v < 0 ? "down" : "up"}"`, false);
      return box("How high is it?", `Lay a sheet of paper on the print, under the nozzle. Bring the nozzle down, in mm, until the paper just drags. It is hot.`, `${[-1, -0.1, -0.02, 0.1].map(by).join("")}<span style="flex-basis:100%"></span>${act("touches", "It drags", live.moving ? "disabled" : "")}${act("cancel", "Stop here", "", false)}`);
    }
    if (live.uses === "printer" && !["ran out", "stuck", "low"].includes(live.why) && (!on1.loaded || live.filament === false) && !station.said) return box("There is no filament in it", `The print waits for it, with the nozzle out of the way.${bedWaits(station)}`, change);
    const on = (main) => act("resume", "Carry on", "", main);
    return {
      stuck: () => box("The filament does not move", `It has run out, hangs on its roll, or cannot get through the nozzle. The print waits, with the nozzle out of the way.${bedWaits(station)}`, change + act("resume", "It is free again: carry on", "", false) + act("carry-on", "Do not watch it in this print", "", false)),
      "ran out": () => box("The filament has run out", `The print waits, with the nozzle out of the way.${bedWaits(station)}`, change + act("carry-on", "It has not: carry on", "", false)),
      low: () => box("The roll is nearly empty", `By the count, ${on1.roll ? leftWords(on1.roll).replace(" left", " is left") : "hardly anything is left"}. The print waits, with the nozzle out of the way.${bedWaits(station)}`, change + act("carry-on", "There is more on it: carry on", "", false)),
      filament: () => box("Time for another filament", `The print asks for a change here.${bedWaits(station)}`, change + on(false)),
      tool: () => box(`Put in ${bitsOf(shop.files.find((f) => f.id === work.file)?.needs)[live.tool - 1] ? `the ${esc(bitsOf(shop.files.find((f) => f.id === work.file).needs)[live.tool - 1])}` : `tool ${live.tool}`}`, "Touch it off on the plate, on the stock's top where nothing was cut, then carry on.", on(true) + act("open", "Move or touch off", "", false)),
      lid: () => box("The lid was opened", "The beam went off at once, and the head came to rest a little further on. So a short piece of a line may not be cut. Shut the lid to carry on.", on(true) + act("cancel", "Give up", "", false)),
      cooling: () => box("The laser is not cooled", "Look at the chiller or the pump. The beam went off at once, and the head came to rest a little further on, so a short piece of a line may not be cut.", on(true) + act("cancel", "Give up", "", false), true),
      program: () => (station.blind ? box("It needs your eyes", esc(station.blind), on(true) + act("cancel", "Give up", "", false)) : live.uses === "printer" ? box(station.shows ? esc(station.shows) : "A pause was planned here", `${station.shows ? "The print waits for you." : "Do what you want to do, then carry on."}${bedWaits(station)}`, on(true)) : box("The file asks you to have a look", station.shows ? esc(station.shows) : "", on(true))),
      door: () => box("The door is open", "Shut it, and it carries on by itself.", act("cancel", "Give up", "", false)),
      power: () => box("The power is going", "Its nozzle is off the print. If the power stays after all, it goes on by itself in a few seconds. If not, it can go on once that is back.", act("cancel", "Give up", "", false)),
      sheet: () => box("Is there a sheet on the bed?", "The nozzle did not find one. Put one on, all of the way to the back, then carry on: it looks again.", on(true) + act("cancel", "Give up", "", false)),
      uneven: () => box("The bed leans", "It is higher on one side than on the other by more than the nozzle should have to follow. It can hang itself straight: it goes all of the way down until its motors slip, which is loud, and is measured again. Nothing may lie below it.", act("align", "Hang it straight") + on(false)),
      ceiling: () => box("Is there room above?", "The bed goes far up again to make the next thing. What is made already may run into the lid or the filament's tube. If there is room, or the lid is off, carry on.", on(true) + act("cancel", "Give up", "", false)),
      dirty: () => box("The nozzle is not clean", "It touched the bed again and again, and something still hangs on it. Wipe it with a brass brush, and mind that it is hot. Then carry on.", on(true) + act("cancel", "Give up", "", false)),
      nozzle: () => box("The head has lost its nozzle", "Or it could not take the right one. Look at the head and at the docks, and put the nozzle back into its own dock. It may be hot. Then carry on: the head takes it again by itself. If there is a nozzle in the head and the printer does not know which, say so first: Macros, under ⋯, INDX_HOLDS with its number, counted from 0.", on(true) + act("cancel", "Give up", "", false), true),
      "part fan": () => box("The fan for the print does not turn", "It gets power, and says that it stands still. Look whether something holds it, then carry on.", on(true) + act("cancel", "Give up", "", false), true),
      "nozzle fan": () => box("The nozzle's own fan does not turn", "Without it the filament melts above the nozzle and blocks it, so the nozzle is off. Look whether something holds the fan, then carry on.", on(true) + act("cancel", "Give up", "", false), true),
      crashed: () => box("The head runs into something", "Again and again. Take away what is in its way, such as a corner that has come up, then carry on.", on(true) + act("cancel", "Give up", "", false), true),
      returned: () => box("Ready to go on", `It knows where it was, and the nozzle is full again. ${live.in ? `${material(live.in)} has to come out of it.${spotsOf(station).length > 1 ? " If the changer was at work when the power went, bring it back first: Macros, under ⋯." : ""} ` : ""}Wipe it clean, then carry on.`, on(true) + act("material", "Change the filament", "", false) + act("cancel", "Give up", "", false)),
      asked: () => box("Paused", station.relay ? esc(live.beyond?.says || "") : live.cooled ? bedWaits(station) : "", on(true) + act("cancel", "Give up", "", false)),
    }[live.why]?.() || "";
  }
  if (work.is === "unknown" && has(station, "printer") && !hasHead(station)) return box("Is nothing in its way?", "It has just been switched on. Then it begins with what is in the queue for it.", act("clear", "It is free", 'data-good="1"'));
  if (work.is === "unknown") return box(`Is the ${station.belt ? "belt" : bed} empty?`, "It has just been switched on. Take off anything that is on it.", act("clear", "It is empty", 'data-good="1"'));
  if (work.is !== "done") givingUp.delete(keyOf(station));
  if (work.is === "done") {
    const thing = esc(work.name || "It");
    if (work.goes !== undefined && live && ["returning", "homing"].includes(live.state)) return box("One moment", "The nozzle is still hot, so the printer takes it off the print before it sticks.", "");
    if (work.goes !== undefined && givingUp.has(keyOf(station))) return box("Take off what there is", `It cannot go on afterwards.${work.aside ? "" : " If the nozzle sticks to it, warm that up first, under ⋯."}${work.keeps ? ` The bed is kept at ${Math.round(work.keeps)} °C.` : ""}`, act("clear", "It is empty", 'data-good="0"') + (work.keeps ? act("cool", "Let the bed cool", "", false) : "") + act("keep", "Back", "", false));
    if (work.goes !== undefined) return box(`Go on with ${esc(work.name || "the print")}?`, `It was cut short at ${Math.floor(work.goes * 100)}%. Have a look first: does it still stick to the bed, is nothing in the way, and is there filament? Then it warms up and finds its place.${work.aside ? " The nozzle is off the print already." : ""}${work.keeps ? ` The bed is kept at ${Math.round(work.keeps)} °C until then.` : ""}`, act("go-on", "Go on") + act("give-up", "Give it up", "", false));
    // Of several of the same thing, which one this is for.
    const whose = work.sets > 1 ? ` and put it with <strong>${esc(work.packageName)} no. ${work.set + 1}</strong> of ${work.sets}` : "";
    if (work.ended === "done" && has(station, "printer") && !hasHead(station)) return box(`${thing} is done`, "May the next thing begin? Say so once nothing is in its way.", act("clear", "It may", 'data-good="1"') + act("clear", "Make it again", 'data-good="0"', false));
    if (work.ended === "done") return box(`${thing} is done`, `Take it off the ${bed}${whose}${has(station, "printer") && has(station, "laser") ? ", or leave it there for the laser" : ""}. How did it come out?`, act("clear", "It came out well", 'data-good="1"') + act("clear", "Make it again", 'data-good="0"', false));
    const why = work.trouble === "itself" ? `${saysItself(work.said).replace(/\.$/, "")}.` : work.ended === "failed" ? `On line ${work.line}, ${TROUBLE[work.trouble] || "something was wrong"}${work.said ? `: ${esc(work.said).replace(/[.?!]$/, "")}` : ""}.` : "It was stopped before it was done.";
    return box(`${thing} is not finished`, `${why} ${station.belt ? "Free the nozzle if something sticks to it. Then the belt takes away what there is." : "Take off what there is."}`, act("clear", station.belt ? "Take it away" : "It is empty", 'data-good="0"'), work.ended === "failed");
  }
  if (live.lost && live.state === "idle" && (work.is === "setup" || station.next)) return box("Where is it?", `It has no switches there to find out by itself. ${placeWords(station)} Its motors are off until you say that it is there.`, act("here", "It is there"));
  if (work.is === "setup" && toolOf(station) === "laser") {
    const { needs } = shop.files.find((f) => f.id === work.file) || {}, title = `Set up for ${esc(work.name || "the next job")}`;
    if (!live.homed) return box(title, "First let the machine find its place.", act("home", "Home", 'data-axes="7"') + act("open", "Move or set the zero", "", false));
    const strongest = needs && station.scale ? ` Its strongest line has ${Math.round(100 * needs.spindle / station.scale)}% power.` : "", sure = beside === work.file;
    return box(title, `${has(station, "printer") ? "For something that was printed here, leave it where it is: the file cuts at the same place of the bed as a print has it. For a sheet, lay it in" : "Lay the sheet in"}${needs?.sheet ? `: <strong>${esc(needs.sheet)}</strong>. Then` : ","} take the head to where the file has its zero${needs?.sheet ? ", its front left" : ""}, and set it. The edge it shows without the beam. ${station.laser?.lid === false ? `Goggles on, everybody in the room: made for ${station.laser.type === "co2" ? "10,600 nm" : "the wavelength on the laser"}.` : "Then shut the lid."}${strongest}${live.heat[0] > 100 ? " The print head is still hot: it cools at the side first, so that it does not drip on the sheet." : ""}</p><p class="small"><strong>Stay with it while it cuts.</strong> What it cuts can catch fire, and an app cannot put that out.`,
      act("laser-start", sure ? "I am next to it: start" : "Start cutting", `data-file="${work.file}"`) + act("frame", "Show the edge", "", false) + act("open", "Move or set the zero", "", false));
  }
  if (work.is === "setup" && toolOf(station) === "needle") {
    const { needs } = shop.files.find((f) => f.id === work.file) || {};
    return box(`Set up for ${esc(work.name || "the next job")}`, live.homed ? `Lay in what it says: ${esc(needs?.sheet || "the boards and the tapes")}.${bitsOf(needs).length ? `</p><p class="small">${bitsOf(needs).map(esc).join("<br>")}</p><p class="small">` : " "}The zero is where the needle touches the front left corner of the jig.` : "First let the machine find its place.",
      (live.homed ? act("setup-done", "Start") : act("home", "Home", 'data-axes="7"')) + act("open", "Move or set the zero", "", false));
  }
  if (work.is === "setup") {
    const { needs } = shop.files.find((f) => f.id === work.file) || {}, [bit, ...later] = bitsOf(needs);
    return box(`Set up for ${esc(work.name || "the next job")}`, live.homed ? `Clamp the stock${needs?.sheet ? `: <strong>${esc(needs.sheet)}</strong>` : ""}${bit ? `, and put in the <strong>${esc(bit)}</strong>. The file has its zero at the front left corner of the stock, on top: set it there.${later.length ? ` Later it asks for the ${later.map(esc).join(", and the ")}.` : ""}` : ", and set the zero where the file has its own."}` : "First let the machine find its place.",
      (live.homed ? act("setup-done", "Start cutting") : act("home", "Home", 'data-axes="7"')) + act("open", "Move or set the zero", "", false));
  }
  if (wants?.short && live.filament !== false) {
    const { roll: on, loaded, name } = spotsOf(station)[wants.spot], need = wants.need;
    return box("Not enough on the roll", `${esc(wants.name || "The next part")} takes about ${amount(need, on?.weight)}, and the ${loaded ? material(loaded) : "roll"}${name ? ` in ${esc(name)}` : ""}${on ? ` (${esc(on.id)}) has ${leftWords(on)}` : ""}. The last ${amount(LAST, on?.weight)} of a roll are not relied on. Put on another roll, or start with this one: when it is empty the print waits for the next.`, act("load-wanted", "Put on another roll") + act("anyway", "Start with this one", "", false));
  }
  if (wants) {
    const { name } = spotsOf(station)[wants.spot];
    return box(`Load ${material(wants.material)}`, `${esc(wants.name || "The next part")} needs it${name ? `, in <strong>${esc(name)}</strong>` : ""}.`, act("load-wanted", station.said ? "Say what is in it" : "Change the filament"));
  }
  if (station.next) return box(`Next: ${esc(station.next.name || "what you added")}`, [station.next.packageName !== station.next.name && station.next.packageName && `For ${esc(station.next.packageName)}.`, station.next.seconds && `It takes about ${duration(station.next.seconds)}.`, station.pairs && `</p><p class="small">${station.pairs.map((k) => spotsOf(station)[k]).map((s) => `${material(s.loaded || {})} from ${esc(s.name)}`).join("<br>")}`].filter(Boolean).join(" "), act("go", !hasHead(station) && has(station, "printer") ? "Start" : shop.files.find((f) => f.id === station.next.file)?.needs.kind === "printer" ? "Print" : "Set it up"));
  if (live.filament && !station.loaded && !station.spots && live.state === "idle") return box("There is filament in it", "Say what it is, and it can print with it.", act("material", "Say what it is"));
  return "";
}

// Whether what is being made takes more than there is on the roll.
function runsOut(station) {
  const { live, work, roll } = station, needs = shop.files.find((f) => f.id === work.file)?.needs, need = needs?.filaments ? 0 : needs?.filament;
  const short = need - live.used - live.roll;
  return live.roll !== undefined && roll && short > 0 ? `<p class="small">About ${amount(short, roll.weight)} short: it will wait for another roll.</p>` : "";
}

// The camera that looks at this machine, if any: a device's looks at its first. One that is
// a device of its own (`id`) can be seen from here whichever printer it helps.
function watched(station, i) {
  if (!station.at.device) return i ? null : shop.through || shop.camera;
  return station.at.i ? null : states.get(station.at.device)?.state?.through;
}

function stationCard(station, i) {
  const { live, work } = station;
  const at = work.is === "making" && live.job;
  const { done, left } = at ? progress(station) : {};
  return `<div class="card"><div class="top"><h3>${esc(station.name)}</h3><button class="more" data-act="open" data-i="${i}" aria-label="More about ${esc(station.name)}">⋯</button></div>
    <p class="muted small figures" data-live="${i}">${liveLine(station)}</p>${glitching(station).map(([name]) => `<p class="small danger">Check the ${name}'s thermistor wiring</p>`).join("")}
    ${at ? `<div class="making"><canvas width="208" height="208" data-see="${i}" aria-hidden="true"></canvas><div class="grow"><p>${esc(work.name || "")}</p>
      ${work.packageName && work.packageName !== work.name ? `<p class="muted small">for ${esc(work.packageName)}</p>` : ""}
      <div class="bar"><i data-bar="${i}" style="width:${(done * 100).toFixed(1)}%"></i></div><p class="muted small figures" data-left="${i}">${leftLine(station)}</p>${station.shows && live.why !== "program" ? `<p class="muted small">${esc(station.shows)}</p>` : ""}${runsOut(station)}
      ${live.state === "running" ? `<button class="side" data-act="pause" data-i="${i}">Pause</button>${live.canSkip ? `<button class="side" data-act="skip" data-i="${i}">Do not wait for that</button>` : ""}` : live.state === "returning" ? `<button class="side" data-act="cancel" data-i="${i}">Stop here</button>` : ""}</div></div>` : ""}
    ${asks(station, i)}${watched(station, i) ? `<div class="actions"><button class="side" data-act="eye" data-i="${i}">Camera</button></div>` : ""}</div>`;
}
function leftLine(station) {
  const { done, left } = progress(station);
  const layer = station.live.layer ? ` · layer ${station.live.layer}` : "";
  return `${Math.floor(done * 100)}% · ${left > 0 && done < 1 ? `${duration(left)} left` : "nearly done"}${layer}`;
}
function liveLine(station) {
  const { live } = station;
  const parts = [doing(station)];
  const burns = has(station, "laser") && (live.uses === "laser" || !has(station, "printer"));
  if (has(station, "printer") && !hasHead(station)) {
    if (live.want[1] > 0) parts.push(`bed <span class="hot">${Math.round(live.heat[1])}${Math.abs(live.want[1] - live.heat[1]) > 3 ? ` → ${Math.round(live.want[1])}` : ""} °C</span>`);
  } else if (has(station, "printer") && !(burns && live.job)) {
    const nozzle = (live.nozzle || live.heat)[0], n = (live.nozzle || [0, live.want[0]])[1], bed = live.heat[1], b = live.want[1];
    if (n > 0) parts.push(`<span class="hot">${Math.round(nozzle)}${Math.abs(n - nozzle) > 3 ? ` → ${Math.round(n)}` : ""} °C</span>`);
    else if (nozzle > 50) parts.push(`${Math.round(nozzle)} °C, cooling`);
    if (b > 0) parts.push(`bed <span class="hot">${Math.round(bed)}${Math.abs(b - bed) > 3 ? ` → ${Math.round(b)}` : ""} °C</span>`);
    const all = spotsOf(station), one = all.length > 1 ? all[station.live.feeds] : all[0];
    parts.push(one?.loaded ? material(one.loaded) : one ? "nothing loaded" : dots(all.map((s) => s.loaded)));
  }
  if (live.looksFor !== undefined) parts.push(`<span class="hot">looking for ${boardIs(live.looksFor)}${live.heard ? `: the board that answers is ${live.heard}, and the settings have another canbus_uuid` : ""}</span>`);
  if (burns) {
    if (live.open) parts.push(`<span class="hot">the lid is open</span>`);
    if (live.uncooled) parts.push(`<span class="hot">it is not cooled</span>`);
  }
  if (live.doorOpen) parts.push(`<span class="hot">the door is open${(live.nozzle || live.heat)[0] >= 290 ? ": do not reach in, the nozzle burns badly" : ""}</span>`);
  if (live.chamberHot) parts.push(`<span class="hot">${live.chamberHot > 1 ? "the chamber is far too hot: everything that heats is off" : "the chamber is too hot: its fans go as fast as they can"}</span>`);
  if (live.still) parts.push(`<span class="hot">${live.still.map((name) => esc(name === "fan" ? "the fan for the print" : name === "nozzle fan" ? "the nozzle's own fan" : name.replace(/^\S+ /, "").replace(/_/g, " "))).join(", ")} ${live.still.length > 1 ? "do" : "does"} not turn</span>`);
  if (live.spin) parts.push(`${Math.round(Math.abs(live.spin))} turns/min`);
  return parts.filter(Boolean).join(" · ");
}

// -------------------------------------------------------------- the queue

/** To the top of the list with it, in one tap. */
const topButton = (name, data) => `<button class="more" data-act="top" ${data} data-name="${esc(name)}" aria-label="Make ${esc(name)} next"><svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 3h12M10 17V7M5.5 11.5 10 7l4.5 4.5"/></svg></button>`;
function packageCard(pack, isFirst = true, job = null) {
  const wanted = (part) => part.copies * pack.copies;
  // Several parts of an assembly may lie on one bed or sheet.
  const made = pack.parts.reduce((n, p) => n + Math.min(p.made, wanted(p)) * holds(p), 0), all = pack.parts.reduce((n, p) => n + wanted(p) * holds(p), 0);
  const lone = pack.parts.length === 1;
  const act = (what, label) => `<button class="side" data-act="${what}" data-id="${pack.id}">${label}</button>`;
  // Of several of the same, how each stands. More than this nobody can tell apart.
  const each = pack.copies > 1 && pack.copies <= 60 && !pack.guest ? `<div class="sets" role="group" aria-label="How each of them stands">${Array.from({ length: pack.copies }, (_, k) => { const [there, whole] = setStands(pack, k); return `<button data-act="set" data-id="${pack.id}" data-set="${k}" style="--part:${Math.floor(100 * there / whole)}%" class="${there >= whole ? "whole" : ""}" aria-label="No. ${k + 1}: ${there >= whole ? "all made" : `${there} of ${whole} made`}">${k + 1}</button>`; }).join("")}</div>` : "";
  const say = (part) => {
    if (part.made >= wanted(part)) return "";
    if (part.held) return `<p class="small"><span class="danger">Did not come out.</span> <button class="danger" data-act="retry" data-id="${pack.id}" data-part="${part.id}"><u>Try again</u></button></p>`;
    const gone = (part.lent || []).filter((l) => !l.up);
    if (gone.length) return `<p class="small muted">${esc([...new Set(gone.map((l) => l.name))].join(" and "))} had begun on it, and cannot be reached. <button data-act="unlend" data-id="${pack.id}" data-part="${part.id}"><u>It is not being made</u></button></p>`;
    if (part.away && part.away === part.making && part.fit !== "ready") return "";
    // Somebody could change filaments during the print: on a printer with one place for it all of
    // them, and on a Bambu Lab what is on its holder.
    const { needs } = (part.hand && shop.files.find((f) => f.id === part.files[0])) || {}, times = many(needs?.changes || 1, "time");
    const single = shop.stations.some((s) => has(s, "printer") && !s.relay && spotsOf(s).length === 1);
    const hand = part.hand ? ` <button data-act="by-hand" data-id="${pack.id}" data-part="${part.id}"><u>${single ? `Change them by hand, ${times}` : `Use the holder: ${needs?.changes > 1 ? "up to " : ""}${many(needs?.changes || 1, "change")} by hand`}</u></button>` : "";
    if (part.fit === "never" && part.why === "filaments") return `<p class="small danger">${NEVER.filaments}.${hand}</p>`;
    if (part.fit === "never") {
      const strong = part.why === "spindle" && shop.files.find((f) => f.id === part.files[0])?.needs;
      return `<p class="small danger">${strong?.kind === "laser" ? `Written for a laser whose full power is at least S${Math.round(strong.spindle)}, which is more than here. It would burn too much` : NEVER[part.why] || "No machine here can make it"}</p>`;
    }
    if (part.fit === "load" && !part.making) return `<p class="small muted">Waits for ${material(part.load)}${hand && `.${hand}`}</p>`;
    if (part.fit === "wait" && !part.making) return `<p class="small muted">Waits until ${material(part.load)} is on a printer. <button data-act="may-ask" data-id="${pack.id}" data-part="${part.id}"><u>Have one ask for it</u></button></p>`;
    return "";
  };
  // Of what all printers make, the line knows more than what is given out from here.
  const count = (part) => job && lone && part.made < wanted(part) ? jobCount(job) : part.made >= wanted(part) ? "done" : part.making ? `${part.made} of ${wanted(part)}${part.making > (part.away || 0) ? `, making ${part.making - (part.away || 0)}` : ""}${part.away ? `, ${part.away} given to other printers` : ""}` : `${part.made} of ${wanted(part)}`;
  return `<div class="card package"><div class="top"><h3 class="grow">${esc(pack.name)}</h3>${isFirst || pack.made ? "" : topButton(pack.name, `data-id="${pack.id}" data-key="${pack.key}"`)}<button class="more" data-act="package" data-id="${pack.id}" aria-label="More about ${esc(pack.name)}">⋯</button></div>
    <p class="muted small">${pack.made ? "All made" : lone ? count(pack.parts[0]) : pack.copies > 1 ? `${pack.whole} of ${pack.copies} complete · ${made} of ${many(all, "part")}` : `${made} of ${many(all, "part")}`}${pack.held ? " · held back" : ""}</p>
    ${pack.guest ? `<p class="small muted">Added on a printer further away.</p>` : ""}
    ${shop.group && !shop.group.decides && pack.share === "own" ? `<p class="small muted">The others do not know of it yet.</p>` : ""}
    ${all > 1 && !pack.made ? `<div class="bar"><i style="width:${(100 * made / all).toFixed(1)}%"></i></div>` : ""}${each}
    ${lone ? say(pack.parts[0]) : pack.parts.map((part) => `<div class="part"><div class="name">${esc(part.name)}${say(part)}</div><span class="count muted small">${count(part)}</span></div>`).join("")}${pack.book ? `<div class="actions">${act("book", pack.whole ? "Build it" : "Instructions")}</div>` : ""}</div>`;
}
const jobCount = (job) => `${figure(job.made)} of ${figure(job.wanted)}${job.making ? `, making ${figure(job.making)}` : ""}`;
/** A job that was added on a printer further away. */
function jobCard(job, isFirst) {
  const words = [job.made >= job.wanted ? "All made" : jobCount(job), job.kinds.join(" and "), job.held && "held back", job.changing && "one moment…"].filter(Boolean);
  return `<div class="card package"><div class="top"><h3 class="grow">${esc(job.name)}</h3>${isFirst || job.made >= job.wanted ? "" : topButton(job.name, `data-key="${job.key}"`)}<button class="more" data-act="job" data-key="${job.key}" aria-label="More about ${esc(job.name)}">⋯</button></div>
    <p class="muted small">${words.map(esc).join(" · ")}</p>
    ${job.wanted > 1 && job.made < job.wanted ? `<div class="bar"><i style="width:${(100 * job.made / job.wanted).toFixed(1)}%"></i></div>` : ""}
    ${job.stuck ? `<p class="small danger">Some of it did not come out. It waits for an answer on a printer next to the one that it was added on.</p>` : ""}</div>`;
}
/** What there is to make, from the top down, and what is made. */
function queueCards() {
  const open = shop.packages.filter((p) => !p.made && !(shop.line && p.guest)), made = shop.packages.filter((p) => p.made && !(shop.line && p.guest));
  const more = (list, all, what) => (list.length < all ? `<button class="side" style="width:100%" data-act="line-more" data-made="${+what}">Show ${figure(Math.min(LINE_PAGE, all - list.length))} more of ${figure(all - list.length)}</button>` : "");
  let cards = open.map((pack, k) => packageCard(pack, k === 0)), done = made.map((pack) => packageCard(pack)), hint = "";
  if (shop.line) {
    const { jobs, old } = line, ours = new Map(open.map((p) => [p.key, p]));
    cards = jobs.map((job, k) => { const pack = ours.get(job.key); ours.delete(job.key); return pack ? packageCard(pack, k === 0, job) : jobCard(job, k === 0); });
    // What the others do not know of yet comes last, and what is further down is there once somebody goes there.
    cards.push(...[...ours.values()].filter((p) => p.share === "own" || jobs.length >= shop.line.total).map((p) => packageCard(p, false)), more(jobs, shop.line.total, false));
    if (jobs.length > 1) hint = `<p class="muted small" style="margin:-.3rem 0 .7rem">From the top down: each goes to the next free printer that has the right material on.</p>`;
    const mine = new Set(made.map((p) => p.key)), others = shop.line.made - made.length;
    done.push(...old.filter((job) => !mine.has(job.key)).map((job) => jobCard(job, true)));
    if (others > 0 && !old.length) done.push(`<button class="side" style="width:100%" data-act="line-more" data-made="1">Show ${figure(others)} more</button>`); else if (old.length) done.push(more(old, shop.line.made, true));
  }
  return (cards.join("") ? `<h2>To make</h2>${hint}${cards.join("")}` : "") + (done.join("") ? `<h2>Made</h2>${done.join("")}` : "");
}
// How much of one of a package's copies is made, and of how much.
const holds = (part) => part.pieces.reduce((n, piece) => n + piece.count, 0) || 1;
const setStands = (pack, k) => pack.parts.reduce(([there, whole], p) => [there + Math.min(p.sets[k] || 0, p.copies) * holds(p), whole + p.copies * holds(p)], [0, 0]);

const last = {}, lines = [];
// Makes what is in `old` like what is in `now`, and leaves alone what is so already.
// A button never turns into one that does something else: it is another one then.
const does = (e) => JSON.stringify({ ...e.dataset });
function become(old, now) {
  const from = [...old.childNodes], to = [...now.childNodes];
  to.forEach((want, k) => {
    const have = from[k];
    if (!have) old.append(want);
    // What a script has drawn stays.
    else if (have.dataset?.keep !== undefined && want.dataset?.keep !== undefined) return;
    else if (have.isEqualNode(want)) return;
    else if (have.nodeName !== want.nodeName || have.id !== want.id || (have.nodeName === "BUTTON" && does(have) !== does(want))) have.replaceWith(want);
    else if (have.nodeType !== Node.ELEMENT_NODE) have.data = want.data;
    else {
      for (const { name } of [...have.attributes]) if (!want.hasAttribute(name)) have.removeAttribute(name);
      for (const { name, value } of want.attributes) if (have.getAttribute(name) !== value) have.setAttribute(name, value);
      become(have, want);
    }
  });
  for (const extra of from.slice(to.length)) extra.remove();
}
function refit(element, html) {
  const page = document.createElement("template");
  page.innerHTML = html;
  if (tongue) { alsoInEnglish(page.content); tongue.page(page.content); }
  become(element, page.content);
}
// Puts HTML somewhere if it has changed. What stays the same is not replaced, so
// that a finger on a button still presses it.
function put(id, html) {
  if (last[id] === html) return false;
  last[id] = html;
  refit($(id), html);
  return true;
}

// ------------------------------------------------------- other languages

// All of the app is written in English, and is put into another language as it gets onto the page: words.js, and
// words/README.md. Unless people have checked how a language is translated, whoever sees it is told so.
const TONGUES = { cs: "Čeština", de: "Deutsch", es: "Español", fr: "Français", it: "Italiano", ja: "日本語", pl: "Polski", uk: "Українська" };
let tongue = null;  // The one that is shown: { code, checked, all, page, text }, or none for English.
let offered = null; // The browser's own, if nobody has said yet what they want.
const tongues = {};
const note = (key, value) => { try { if (value === undefined) return localStorage.getItem(`printspool.${key}`); if (value === null) localStorage.removeItem(`printspool.${key}`); else localStorage.setItem(`printspool.${key}`, value); } catch { /* It is asked again next time. */ } return null; };
// What was chosen in this browser: a code, "" for English, or null for what the device has.
// `outside`: the same for the page that opened this, which remembers it for all apps. This one mostly has nowhere to.
let myTongue = note("tongue"), outside = null, warned = note("tongue-warned");
const mine = () => myTongue ?? outside;
const choose = (code) => { myTongue = code; note("tongue", code); return speak(); };
const said = (text) => (tongue ? tongue.text(text) : text);
const named = () => new Set([...shop?.stations.flatMap((s) => [s.name, s.work?.name]) || [], ...shop?.packages.flatMap((p) => [p.name, plain(p.name), ...p.parts.map((part) => part.name)]) || [], ...shop?.gone.map((one) => one.name) || [], adding?.name, plain(adding?.name || ""), ...(adding?.files || []).map((f) => plain(f.name || ""))].filter(Boolean));
const tongueOf = (code) => (tongues[code] ||= (async () => {
  const make = await script("words.js", "hsWords"), [english, { words: is, checked }] = (await Promise.all(["en", code].map((it) => slicerText(`words-${it}.json`)))).map((it) => JSON.parse(it));
  const all = { words: Object.fromEntries(english.map((it, i) => [it, is[i]])), joins: code === "ja" ? "" : " " };
  return { code, checked, all: is.length, says: all, ...make({ ...all, names: named }) };
})().catch((e) => { delete tongues[code]; throw e; }));
async function speak() {
  const want = mine() ?? shop?.tongue ?? "", code = TONGUES[want] ? want : "";
  try {
    if (code !== (tongue?.code ?? "")) {
      const next = code ? await tongueOf(code) : null;
      if ((mine() ?? shop?.tongue ?? "") !== want) return;
      tongue = next;
      document.documentElement.lang = code || "en";
      for (const key of Object.keys(last)) delete last[key];
      lines.length = 0;
      $("add").firstChild.data = said("Add something to make");
      draw();
    }
    const theirs = (navigator.languages || [navigator.language]).map((it) => it.slice(0, 2)).find((it) => it === "en" || TONGUES[it]);
    if (!tongue && !offered && mine() === null && theirs && theirs !== "en") { offered = await tongueOf(theirs); draw(); }
  } catch { /* It stays in English, and is tried again the next time. */ }
}
const doubt = (it) => `<p class="small" style="margin:.3rem 0">${it.checked ? "Only a part of it has been checked by people." : "This translation was made by a machine, and nobody has checked it."} Where it matters, as with heat, mains power and what moves, go by the English.</p>`;
const inIt = (it, html) => { const page = document.createElement("template"); page.innerHTML = html; it.page(page.content); return page.innerHTML; };
function tongueNotice() {
  if (tongue) {
    if (tongue.checked >= tongue.all) return "";
    const back = `<button class="side" data-act="tongue" data-code="">Show it in English</button>`;
    return warned === tongue.code ? `<div class="row" id="doubt"><p class="grow small muted">${tongue.checked ? "Only a part of it has been checked by people." : "This translation was made by a machine, and nobody has checked it."}</p>${back}</div>`
      : `<div class="needs" id="doubt" style="margin:0 0 .8rem">${doubt(tongue)}<p class="small muted">What is not translated yet is in English.</p><div class="actions"><button class="main" data-act="tongue-warned">I understand</button>${back}</div></div>`;
  }
  if (mine() === "" && TONGUES[shop?.tongue]) return `<div class="row" id="doubt"><div class="grow"></div><button class="side" lang="${shop.tongue}" data-act="tongue" data-code="${shop.tongue}">${TONGUES[shop.tongue]}</button></div>`;
  if (offered && mine() === null) return `<div class="card" id="doubt" lang="${offered.code}">${inIt(offered, `<p>This app can be in ${TONGUES[offered.code]}, too.</p>${offered.checked < offered.all ? doubt(offered) : ""}<div class="actions"><button class="main" data-act="tongue" data-code="${offered.code}">Use it</button><button class="side" data-act="tongue" data-code="">No, thanks</button></div>`)}</div>`;
  return "";
}
/** Why everything is off is there in English, too, for as long as people have not checked the other. */
function alsoInEnglish(page) {
  if (tongue.checked >= tongue.all) return;
  for (const bad of page.querySelectorAll(".needs.bad")) {
    const english = document.createElement("pre"), says = [...bad.children].filter((it) => it.matches("h3,p")).map((it) => it.textContent);
    Object.assign(english, { className: "small muted english", lang: "en", textContent: says.join(". ").replaceAll("..", ".") });
    bad.querySelector(".actions")?.before(english) ?? bad.append(english);
  }
}
let asksTongue = null; // The one that somebody may choose for the device.
function tonguesSheet() {
  const now = TONGUES[shop.tongue] ? shop.tongue : "", ask = asksTongue && tongues[asksTongue.code] && asksTongue;
  return `${heading("Language")}<p class="muted small" style="margin:.4rem 0 .8rem">Of this app, and of the screen on the printer</p>
    <div class="kinds" role="group" aria-label="Language">${[["", "English"], ...Object.entries(TONGUES)].map(([code, name]) => `<button data-act="tongue-pick" data-code="${code}" lang="${code || "en"}" aria-pressed="${code === (asksTongue ? asksTongue.code : now)}">${name}</button>`).join("")}</div>
    ${ask ? `<div class="needs" lang="${ask.code}">${inIt(ask, `${doubt(ask)}<p class="small muted">What is not translated yet is in English.</p>`)}<p class="small muted" lang="en" translate="no">${ask.checked ? "Only a part of it has been checked by people." : "This translation was made by a machine, and nobody has checked it."}</p><div class="actions"><button class="main" data-act="tongue-set" data-code="${ask.code}">${TONGUES[ask.code]}</button></div></div>` : ""}`;
}
async function setTongue(code) {
  await askHere("tongue", { code, seen: false });
  asksTongue = null;
  close();
  await choose(null);
  await look();
}

// What there is to say about where the files are kept.
let forgetting = false; // Asked once whether to give up what is on the card.
function cardNotice() {
  const box = (title, text, button = "", bad = false) => `<div class="needs${bad ? " bad" : ""}" style="margin:0 0 .8rem"><h3>${title}</h3><p class="small">${text}</p>${button}</div>`;
  if (shop.card === "lost") return box("The SD card is gone", "It was taken out, or it failed. Nothing can be made without it. Put it back in, then switch the device off and on: the queue will still be there.", "", true);
  if (shop.card === "away") return box("The SD card is not in", `${many(shop.away, "thing")} in the queue ${shop.away === 1 ? "is" : "are"} on it. Put it in, then switch the device off and on. What you add until then is forgotten when you do.`,
    `<div class="actions"><button class="side" data-act="forget-away">${forgetting ? `Yes, forget ${shop.away === 1 ? "it" : `all ${shop.away}`}` : "I no longer have it"}</button></div>`);
  const { group } = shop;
  if (!group || group.decides) apart = 0; else apart ||= Date.now();
  // For a moment that is so whenever a device is switched on.
  if (apart && Date.now() - apart < 8000) setTimeout(draw, 8100);
  else if (apart) {
    const gone = shop.gone.filter((one) => !one.up).map((one) => esc(one.name)), who = gone.length ? `${gone.join(" and ")} cannot be reached` : "Some of the devices that share the queue cannot be reached";
    return box("Nothing new is started from the shared queue", `${who}, and could be making the same thing. Printers only start what more than half of the devices agree on. What is being made goes on, and what you add now is made by this device alone.`,
      group.others.some((one) => !one.linked) ? `<div class="actions"><button class="side" data-act="share">Go on without them</button></div>` : `<p class="small muted">If they stay away, you can have this one go on without them in a minute or two.</p>`);
  }
  if (group?.full) return box("The shared queue is full", "Remove what is made, and there is room again. Until then this device makes by itself what you add.");
  return "";
}
let apart = 0; // Since when the group cannot decide anything.

// Another machine, if the device can drive one more.
function moreMachines() {
  const { most, group } = shop, stations = shop.stations.slice(0, shop.own), count = stations.length;
  const share = `<button class="side" style="width:100%;margin-top:.6rem" data-act="share">${group ? "Who shares the queue" : "Share the queue with another printer"}</button>`;
  const gone = shop.gone.map(({ name, up, apart }) => `<p class="muted small" style="padding:0 .2rem">${esc(name)} ${apart ? `has ${apart} software, and this printer cannot talk to it. Update ${apart === "newer" ? "this printer" : esc(name)}.` : up ? "is answering…" : "cannot be reached."}</p>`).join("");
  if (!count) return `<div class="card" style="text-align:center;padding:2rem 1rem"><h3 class="big">${shop.relays ? "Which printer is it for?" : "What does this device drive?"}</h3><p class="muted">${shop.relays ? "The printer keeps its own firmware. This device gives it what to print." : "Say which printer it is, and what is sliced here will suit it."}</p><div class="actions"><button class="main" data-act="setup">Set up a printer</button></div></div>`;
  if (count < most) return `${gone}<button class="side" style="width:100%" data-act="setup">Add a machine</button>${share}`;
  return stations.some((s) => s.own) ? `${gone}${group ? "" : `<p class="muted small" style="padding:0 .2rem">${most === 1 ? "This device has just enough power for one machine" : `This device drives ${most} machines at most`}. The next one needs a device of its own, and can share this queue.</p>`}${share}` : gone + share;
}

// While a finger is on something, nothing is drawn: a button that is replaced
// under it would not be pressed. What came meanwhile is drawn when it lifts.
// `down`: it has not lifted yet. An open sheet goes by that, as what a button does may draw it again at once.
let held = false, down = false, waiting = false, press = 0;
addEventListener("pointerdown", () => { held = down = true; press += 1; }, true);
for (const over of ["pointerup", "pointercancel"]) {
  // The press itself comes a moment after the finger has lifted.
  addEventListener(over, () => { const mine = press; down = false; setTimeout(() => { if (press !== mine) return; held = false; if (waiting) draw(); }, 60); }, true);
}

function draw() {
  if (!shop) return;
  waiting = held;
  if (held) return;
  // Where there are many, the others are behind "All printers".
  const shown = shop.stations.slice(0, shop.line ? shop.own : shop.near), cards = shown.map(stationCard);
  put("tongue", tongueNotice());
  put("farm", farmCard());
  // What only counts up is updated in place.
  const still = (html) => html.replace(/(<p[^>]*data-(live|left)="\d+">)[\s\S]*?<\/p>/g, "$1").replace(/(data-bar="\d+" style=")[^"]*/g, "$1");
  const shape = cards.map(still).join("");
  if (last.shape !== shape) { last.shape = shape; refit($("stations"), cards.join("")); }
  shown.forEach((station, i) => {
    const line = document.querySelector(`[data-live="${i}"]`), text = liveLine(station);
    if (line && (tongue ? lines[i] !== text || !line.firstChild : line.innerHTML !== text)) { lines[i] = text; refit(line, text); }
    const bar = document.querySelector(`[data-bar="${i}"]`);
    if (bar) { bar.style.width = `${(progress(station).done * 100).toFixed(1)}%`; document.querySelector(`[data-left="${i}"]`).textContent = said(leftLine(station)); }
    see(station, i);
  });
  put("card", cardNotice());
  put("more", moreMachines());
  $("add").parentElement.hidden = !shop.stations.length;
  const cards_ = queueCards();
  put("queue", (cards_ || shop.packages.length || shop.stations.some((s) => s.work.is === "making") || !shop.stations.length ? "" : `<p class="empty">Nothing to make yet. ${hasOne("laser") || hasOne("mill") ? `Add a drawing (SVG or DXF) for the ${hasOne("laser") ? "laser" : "mill"}. ` : ""}${shop.relays ? "Add the sliced file from the slicer for your printer, as G-code, .bgcode or .gcode.3mf." : `${shop.slicer ? "Add a model (STL, OBJ, 3MF or STEP), an assembly, or G-code" : "Add G-code"} from your slicer or CAM, one file or a whole assembly.`}</p>`)
    + cards_
    + (shop.card === "none" && shop.packages.length ? `<p class="muted small">There is no SD card in the device, so this list is forgotten when it is switched off.</p>` : ""));
  if (sheet) sheet();
  globalThis.hsSetup?.redraw?.(); globalThis.hsAssembly?.redraw();
}

// ------------------------------------------------- a look at what is made

// Paths of a file, by layer: what is drawn as a machine works through it.
const seen = new Map();
async function paths({ id, len, needs }) {
  if (seen.has(id)) return seen.get(id);
  const job = { layers: [], box: [1e9, 1e9, -1e9, -1e9], ready: false, parts: new Map() };
  seen.set(id, job);
  if (seen.size > 6) seen.delete(seen.keys().next().value);
  // Long files are not worth sending across again for a small picture.
  if (len > 12e6) return job;
  const read = reader(job, needs?.kind === "laser");
  try {
    for (let at = 0; at < len;) {
      const { data: piece } = await ask("readFile", { file: id, at });
      if (!piece.length) break;
      read(piece); at += piece.length;
    }
    job.ready = true;
  } catch { seen.delete(id); }
  return job;
}
/** The bytes that the reader below has made letters of, one each. */
const LETTERS = new Map([...new TextDecoder("latin1").decode(Uint8Array.from({ length: 256 }, (_, k) => k))].map((letter, k) => [letter, k]));
/** What a slicer says of each of the things on the bed: what it is called, and its outline. As the machine does, it takes a small letter for a capital. */
function part(job, words) {
  const said = /\sNAME=("[^"]*"|\S+)/i.exec(words)?.[1].replaceAll('"', "");
  if (!said || /^EXCLUDE_OBJECT_END/i.test(words)) return;
  const name = new TextDecoder().decode(Uint8Array.from(said, (letter) => LETTERS.get(letter))), key = name.replace(/[a-z]/g, (c) => c.toUpperCase());
  const outline = [...(/\sPOLYGON=(\S+)/i.exec(words)?.[1] || "").matchAll(/\[(-?[\d.]+),(-?[\d.]+)\]/g)].map(([, x, y]) => [+x, +y]);
  if (outline.length > 2 || !job.parts.has(key)) job.parts.set(key, { name, outline });
}
/** How the machine knows it: `hs_cnc::object`. */
function objectOf(name) {
  let mark = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(name)) mark = (mark ^ BigInt(byte)) * 0x100000001b3n & 0xffffffffffffffffn;
  return Number((mark >> 32n ^ mark) & 0xffffffffn);
}
/** As a person would call them: `benchy.stl_id_0_copy_1` is the second Benchy. */
function partNames(parts) {
  const plain = parts.map(({ name }) => name.replace(/_id_\d+_copy_\d+$/i, "").replace(/\.(stl|step|stp|3mf|obj)\b/i, "").replace(/_/g, " ").trim().replace(/^./, (c) => c.toUpperCase()) || name);
  return plain.map((name, k) => (plain.filter((other) => other === name).length > 1 ? `${name} ${plain.slice(0, k + 1).filter((other) => other === name).length}` : name));
}
function reader(job, laser = false) {
  const at = { X: 0, Y: 0, Z: 0, E: 0 };
  let relative = false, relativeE = false, line = "", offset = 0, motion = 0, layer = null, mill = false, power = 0;
  const text = new TextDecoder("latin1");
  const take = (words) => {
    const code = /^[GM]\d+(\.\d+)?/.exec(words)?.[0];
    if (code === "G90") relative = relativeE = false; else if (code === "G91") relative = relativeE = true;
    else if (code === "M82") relativeE = false; else if (code === "M83") relativeE = true; else if (code === "M3" || code === "M4") mill = true;
    // How much light there is on the next line. Of a laser only that is seen, and not where else it goes.
    if (code === "M5") mill = false;
    if (code !== "G4" && (!/^M/.test(code || "") || code === "M3" || code === "M4")) power = +(/S\s*([\d.]+)/.exec(words)?.[1] ?? power);
    if (code && code[0] === "M") return;
    if (/^G0*[0123]$/.test(code || "")) motion = +code.slice(1); else if (code && code !== "G92") return;
    const before = { ...at }; let arc = [0, 0];
    for (const [, letter, value] of words.matchAll(/([XYZEIJ])\s*(-?[\d.]+)/g)) {
      if (letter === "I") arc[0] = +value; else if (letter === "J") arc[1] = +value;
      else at[letter] = (letter === "E" ? relativeE : relative) && code !== "G92" ? at[letter] + +value : +value;
    }
    if (code === "G92" || (at.X === before.X && at.Y === before.Y && !(arc[0] || arc[1]))) return;
    const cuts = laser ? mill && motion > 0 && power > 0 : mill ? motion > 0 : at.E > before.E;
    if (!cuts) return;
    if (!layer || Math.abs(layer.z - at.Z) > (mill || laser ? 1e9 : 0.01)) job.layers.push(layer = { z: at.Z, lines: [] });
    const points = [[before.X, before.Y]];
    if (motion > 1) {
      const [cx, cy] = [before.X + arc[0], before.Y + arc[1]], radius = Math.hypot(...arc);
      const from = Math.atan2(-arc[1], -arc[0]); let sweep = Math.atan2(at.Y - cy, at.X - cx) - from;
      if (motion === 2) { while (sweep >= -1e-6) sweep -= 2 * Math.PI; } else while (sweep <= 1e-6) sweep += 2 * Math.PI;
      for (let k = 1; k < 24; k += 1) points.push([cx + radius * Math.cos(from + sweep * k / 24), cy + radius * Math.sin(from + sweep * k / 24)]);
    }
    points.push([at.X, at.Y]);
    for (let k = 1; k < points.length; k += 1) layer.lines.push(...points[k - 1], ...points[k], offset);
    for (const [x, y] of points) { job.box[0] = Math.min(job.box[0], x); job.box[1] = Math.min(job.box[1], y); job.box[2] = Math.max(job.box[2], x); job.box[3] = Math.max(job.box[3], y); }
  };
  return (bytes) => {
    line += text.decode(bytes);
    let from = 0;
    for (let end; (end = line.indexOf("\n", from)) >= 0; from = end + 1) {
      offset += end + 1 - from;
      const says = line.slice(from, end).split(";")[0].trim();
      if (/^EXCLUDE_OBJECT_/i.test(says)) part(job, says); else take(says.toUpperCase());
    }
    line = line.slice(from);
  };
}
async function see(station, i) {
  const canvas = document.querySelector(`canvas[data-see="${i}"]`);
  if (!canvas) return;
  const file = shop.files.find((f) => f.id === station.work.file);
  if (!file) return;
  const job = await paths(file);
  if (!job.layers.length || !canvas.isConnected) return;
  const at = station.live.at, pen = canvas.getContext("2d"), style = getComputedStyle(document.body);
  let now = job.layers.findIndex((l) => l.lines.at(-1) >= at);
  if (now < 0) now = job.layers.length - 1;
  const [x0, y0, x1, y1] = job.box, room = canvas.width - 24, scale = room / Math.max(x1 - x0, y1 - y0, 1);
  const px = (x) => 12 + (room - (x1 - x0) * scale) / 2 + (x - x0) * scale, py = (y) => canvas.height - 12 - (room - (y1 - y0) * scale) / 2 - (y - y0) * scale;
  pen.clearRect(0, 0, canvas.width, canvas.height); pen.lineCap = "round";
  const stroke = (lines, until, colour, width) => {
    pen.strokeStyle = colour; pen.lineWidth = width; pen.beginPath();
    for (let k = 0; k < lines.length && lines[k + 4] <= until; k += 5) { pen.moveTo(px(lines[k]), py(lines[k + 1])); pen.lineTo(px(lines[k + 2]), py(lines[k + 3])); }
    pen.stroke();
  };
  const faint = style.getPropertyValue("--line"), ink = style.getPropertyValue("--spruce");
  if (now > 0) stroke(job.layers[now - 1].lines, Infinity, faint, 2); else stroke(job.layers[now].lines, Infinity, faint, 1);
  stroke(job.layers[now].lines, at, ink, 2.2);
}

// ---------------------------------------------- one line for all printers
//
// Any number of groups can work off one line: docs/fleet.md. What there is to make is then not
// what this group has of it, but the line, a part at a time; and how all printers stand is asked
// of all of them while somebody looks.

const figure = (n) => n.toLocaleString("en");
const LINE_PAGE = 30, lineSize = { jobs: LINE_PAGE, old: 0 };
let line = { rev: null, jobs: [], old: [] };
const keyFrom = (key) => { const [home, number] = key.split("-"); return { home: bytesOf(home), number: +number }; };
const changeJob = (key, what) => askHere("changeJob", { job: keyFrom(key), ...what }).then(() => { line.rev = null; });
const findJob = (key) => [...line.jobs, ...line.old].find((job) => job.key === key);
async function getLine(now) {
  if (!now || line.rev === now.rev) return;
  const list = async (most, made) => {
    let jobs = [];
    while (jobs.length < most) {
      const page = await askHere("line", { skip: jobs.length, most: Math.min(100, most - jobs.length), made });
      jobs = jobs.concat(page.jobs);
      if (!page.jobs.length || jobs.length >= page.total) break;
    }
    return jobs;
  };
  line = { rev: now.rev, jobs: await list(lineSize.jobs, false), old: await list(lineSize.old, true) };
  // Until those that have to agree to it have.
  if (line.jobs.some((job) => job.changing)) { line.rev = null; setTimeout(look, 700); }
}
function jobSheet(key) {
  const job = findJob(key);
  if (!job) return null;
  return `${heading(esc(job.name))}<p class="muted small">Added on a printer further away.</p>
    <div class="group"><div class="row"><div class="grow">How many</div>${stepper(job.copies, "job-copies", `data-key="${key}"`)}</div></div>
    <div class="actions">${line.jobs[0]?.key === key || job.made >= job.wanted ? "" : `<button class="side" data-act="top" data-key="${key}" data-name="${esc(job.name)}">Make it first</button>`}<button class="side" data-act="job-hold" data-key="${key}">${job.held ? "Let it go ahead" : "Hold it back"}</button>
    <button class="side danger" data-act="job-remove" data-key="${key}">${dropping === key ? "Yes, remove it everywhere" : "Remove"}</button></div>`;
}

// How a machine stands, by its number in proto/shop.proto: `How`.
const HOWS = { free: [0], works: [1], needs: [2, 3, 4, 5], rests: [6] };
const PICKS = [["needs", "need you", "needs you"], ["works", "at work"], ["free", "free"], ["rests", "resting"]];
let counts = null, missing = 0, farmView = null, visiting = null, typed = 0;
const sumOf = (what, of = counts) => HOWS[what].reduce((n, k) => n + (of?.[k] || 0), 0);
const allOf = () => (counts || []).reduce((n, k) => n + k, missing);
/** Asks all printers. `said` hears what is known so far, again and again until all have answered. */
async function survey(about, said) {
  const number = await askHere("survey", about);
  for (;;) {
    await pause(250);
    const now = await askHere("surveyed", number);
    said(now);
    if (now.over) return;
  }
}
/** Counts them, and how many are known that do not answer. */
const countOnce = () => survey({}, (now) => { if (now.over || !counts) { counts = now.counts; missing = now.over ? now.missing || 0 : 0; draw(); } });
/** Counts them now and then while that is on the screen. */
let counting = false;
async function countAll() {
  if (counting) return;
  counting = true;
  try {
    while (shop?.line) {
      if (!document.hidden && !farmView) await countOnce().catch(() => {});
      await pause(20000);
    }
  } finally { counting = false; }
}
function farmBar() {
  const all = allOf() || 1;
  return `<div class="shares" aria-hidden="true">${PICKS.map(([what]) => (sumOf(what) ? `<i class="${what}" style="flex-grow:${sumOf(what) / all}"></i>` : "")).join("")}${missing ? `<i class="gone" style="flex-grow:${missing / all}"></i>` : ""}</div>`;
}
function farmCard() {
  if (!shop.line) return "";
  countAll();
  const words = PICKS.filter(([what]) => sumOf(what)).map(([what, several, one = several]) => `<span class="${what === "needs" ? "hot" : ""}">${figure(sumOf(what))} ${sumOf(what) === 1 ? one : several}</span>`).concat(missing ? `<span class="danger">${figure(missing)} not answering</span>` : []).join(" · ");
  return `<button class="card farm" data-act="farm"><span class="top"><strong>All printers</strong><span class="muted figures">${counts ? figure(allOf()) : ""}</span></span>${counts ? farmBar() : ""}<span class="muted small figures">${counts ? words : "Asking them…"}</span></button>`;
}
const farmStates = ({ pick, text }) => (text ? 127 : HOWS[pick].reduce((sum, k) => sum + (1 << k), 0));
const rowOrder = (row) => `${row.name.toLowerCase()}\n${row.device}\n${String(row.no).padStart(10, "0")}`;
/** Asks all printers for as long as this sheet is open. */
async function watchFarm() {
  const mine = farmView;
  // What needs somebody is what most people come for.
  if (counts) mine.pick = PICKS.find(([what]) => sumOf(what))?.[0];
  while (farmView === mine && sheet) {
    if (!document.hidden && !visiting) await Promise.all([askFarm(mine), countOnce()]).catch(() => {});
    for (let i = 0; i < 32 && farmView === mine && !mine.again; i += 1) await pause(250);
    mine.again = false;
  }
  if (farmView === mine) farmView = null;
}
async function askFarm(mine) {
  const { text, pick } = mine, isStill = () => farmView === mine && mine.text === text && mine.pick === pick;
  await survey({ states: pick || text ? farmStates(mine) : 0, text }, (now) => {
    counts ||= now.counts;
    if (!pick && !text) { if (now.over && isStill()) { mine.pick = PICKS.find(([what]) => sumOf(what))?.[0] || "free"; mine.again = true; } return; }
    if (!isStill() || !now.over && mine.looked) return;
    // Those that were shown further down stay there.
    const last = now.rows.at(-1), rest = last && now.found > now.rows.length ? mine.rows.filter((row) => rowOrder(row) > rowOrder(last)) : [];
    mine.rows = [...now.rows, ...rest]; mine.found = now.found; mine.looked ||= now.over;
    sheet?.();
  });
}
function pickFarm(what) {
  if (!farmView || Object.entries(what).every(([k, v]) => farmView[k] === v)) return;
  Object.assign(farmView, what, { rows: [], found: 0, looked: false, again: true });
  sheet?.();
  return askFarm(farmView).catch(() => {});
}
async function moreFarm() {
  const mine = farmView, last = mine.rows.at(-1);
  await survey({ states: farmStates(mine), text: mine.text, behind: { name: last.name, device: bytesOf(last.device), number: last.no } }, (now) => {
    if (!now.over || farmView !== mine || mine.rows.at(-1) !== last) return;
    mine.rows = [...mine.rows, ...now.rows]; sheet?.();
  });
}
function rowWords({ how, what, seconds }) {
  return [() => "Free", () => `${esc(what)}${seconds ? ` · ${duration(seconds)} left` : ""}`, () => `${esc(what) || "What it made"} is done: take it off`, () => `Needs filament${what ? ` for ${esc(what)}` : ""}`,
    () => "It has stopped", () => "Needs you to have a look", () => "Resting"][how]?.() || "";
}
function farmSheet() {
  const { pick, text, rows, found, looked } = farmView || {};
  if (!farmView) return null;
  return `<div class="farm-sheet">${heading("All printers")}${counts ? farmBar() : ""}
    <input type="search" id="farm-text" value="${esc(text)}" placeholder="Find one by its name" aria-label="Find a printer by its name" autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="search">
    ${text ? `<p class="small" style="margin:.8rem 0"></p>` : `<div class="kinds" role="group" aria-label="Which ones">${PICKS.filter(([what]) => counts && (sumOf(what) || pick === what)).map(([what, several, one = several]) => `<button data-act="farm-pick" data-pick="${what}" aria-pressed="${pick === what}"><span class="figures">${figure(sumOf(what))}</span> ${sumOf(what) === 1 ? one : several}</button>`).join("")}</div>`}
    ${missing && !text ? `<p class="small danger" style="margin:-.3rem 0 .9rem">${missing === 1 ? "1 printer does" : `${figure(missing)} printers do`} not answer. ${missing === 1 ? "It" : "They"} may be switched off, or out of reach of the network.</p>` : ""}
    ${rows.length ? `<div class="group">${rows.map((row, k) => `<button class="roll" data-act="printer" data-k="${k}" data-of="${row.device}/${row.no}"><span class="row"><span class="grow"><span>${esc(row.name)}</span><span class="small ${HOWS.needs.includes(row.how) ? row.how === 4 ? "danger" : "hot" : "muted"}" style="display:block">${rowWords(row)}</span></span>${row.how === 1 ? `<span class="muted small figures">${row.done}%</span>` : ""}<span class="muted" aria-hidden="true">›</span></span></button>`).join("")}</div>`
    : `<p class="empty">${!looked ? "Asking them…" : text ? "No printer is called that." : pick === "needs" ? "None needs you now." : "None now."}</p>`}
    ${found > rows.length ? `<div class="actions"><button class="side" style="width:100%" data-act="farm-more">Show more of ${figure(found)}</button></div>` : ""}</div>`;
}
farmSheet.stays = true;
/** Shows one of them, and has it do what the ones that are close by do. */
function visit(row) {
  const mine = visiting = { ...row, device: row.device === shop.line.me ? "" : row.device, wrong: "" };
  if (mine.device && !devices.includes(mine.device)) devices.push(mine.device);
  const near = !mine.device || shop.group?.others.some((o) => o.id === mine.device);
  if (!near) { groupOf.set(mine.device, row.group); states.delete(mine.device); keepLooking(mine); }
  const drawing = () => printerSheet(mine);
  drawing.stays = true;
  open(drawing);
}
async function keepLooking(mine) {
  while (visiting === mine) {
    if (!document.hidden) {
      try { states.set(mine.device, { state: await askOther(mine.device, "look"), fresh: Date.now() }); mine.wrong = ""; } catch (e) { mine.wrong = e.message; }
      if (visiting !== mine) break;
      await look();
    }
    for (let i = 0; i < 12 && visiting === mine && states.get(mine.device)?.fresh !== 0; i += 1) await pause(250);
  }
}
function printerSheet(mine) {
  const i = shop.stations.findIndex((s) => s.at.device === mine.device && s.at.no === mine.no), station = shop.stations[i];
  if (station) requestAnimationFrame(() => see(station, i));
  return `<button class="back" data-act="close">‹ All printers</button>${station ? stationCard(station, i) : `<h3 class="big">${esc(mine.name)}</h3><p class="muted">${mine.wrong ? "It cannot be reached now. Whoever is near it can see whether it is on." : "One moment…"}</p>`}`;
}

// --------------------------------------------------------------- sheets

let sheet = null; // Draws the open sheet again.
// What is drawn there, and the sheets that lead back: only those that somebody goes on from say that they stay.
let drawn_ = null, trail = [];
function open(drawing, back = false) {
  if (!sheet) trail = []; else if (!back && drawn_?.stays && drawn_ !== drawing) trail.push(drawn_);
  drawn_ = drawing;
  const render = () => {
    const html = drawing();
    if (html === null) return close();
    // Not under someone's typing.
    if ($("sheet").contains(document.activeElement) && document.activeElement.matches("input[type=text],input[type=number]")) return;
    put("sheet", html);
  };
  const fresh = !sheet;
  leaveEye();
  sheet = Object.assign(() => { if (down) waiting = true; else render(); }, { now: render }); following = false; last.sheet = null; $("sheet").innerHTML = "";
  document.activeElement?.blur?.();
  render();
  if (!sheet) return;
  $("layer").hidden = false;
  if (fresh) { $("sheet").scrollTop = 0; requestAnimationFrame(() => requestAnimationFrame(() => $("layer").classList.add("open"))); }
  $("sheet").focus({ preventScroll: true });
}
function close(all = false) {
  if (!sheet) return;
  if (all !== true && trail.length) return open(trail.pop(), true);
  trail = []; visiting = null;
  leaveEye();
  sheet = null; following = false; $("layer").classList.remove("open");
  setTimeout(() => { if (!sheet) { $("layer").hidden = true; put("sheet", ""); } }, 280);
}
/** Opens a sheet with a camera's picture. If it is the one that is open it stays, and with it what somebody is about to press. */
function openSeeing(of, drawing) {
  if (!sheet || drawn_.of !== of) return open(Object.assign(drawing, { of }));
  leaveEye();
  sheet.now();
}
const heading = (title, leave = trail.length ? "Back" : "Done") => `<div class="top"><h3 class="big" style="margin:0">${title}</h3><button class="side" data-act="close">${leave}</button></div>`;
const stepper = (value, act, more = "") => `<span class="stepper"><button data-act="${act}" data-by="-1" ${more} aria-label="Fewer">−</button><output>${value}</output><button data-act="${act}" data-by="1" ${more} aria-label="More">+</button></span>`;

let leaving = null; // The machine that somebody has asked once to take away.
function changesIn(slicing) {
  const [by, text] = profileBy(slicing), name = shop.pack?.name || "Cura";
  let count = 0;
  try { count = by === "Cura" ? Object.keys(JSON.parse(text || "{}").changes || {}).length : 0; } catch { /* None that can be read. */ }
  return text && by !== name ? `Made in ${esc(by)}, which is not the slicer here now` : count ? `Cura's own, with ${many(count, "change")}` : text && by !== "Cura" ? "Changed for this printer" : `${esc(name)}'s own for this printer`;
}
const slicerLine = (what = "print") => { const pack = SLICERS[what].is(); return !isReady(what) ? "Not here yet" : `${esc(slicerName(pack))}${pack.next ? `. ${esc(slicerName(pack.next))} ${pack.next.coming ? "is on its way" : "is there for it"}` : ""}`; };
const sizeWords = (s) => isStill(s) ? "nothing for X, Y and Z" : s.area && !s.round && !s.belt ? `${s.area.map(Math.round).join(" × ")} × ${Math.round(s.size[2] + Math.min(0, s.min[2]))} mm` : s.round ? `${Math.round(s.area ? s.area[0] : 2 * s.round)} mm round, ${Math.round(s.size[2])} mm high` : s.belt ? `${Math.round(s.size[0])} × ${Math.round(s.size[1])} mm, over a belt` : `${s.size.filter((v, k) => k < 2 || v > 0).map((v, k) => Math.round(s.kind === "printer" ? v + Math.min(0, s.min[k]) : v)).join(" × ")} mm`;
let reach = 10; // How far a tap on the pad moves, mm.
// Says so if the printer had more to do than it had time for. It never should.
function wiring(station) {
  return glitching(station).map(([name, count]) => `<div class="group"><div class="glitch"><p>Check the ${name}'s thermistor wiring</p><p class="muted small">It read nonsense ${many(count, "time")} since the last job began, for a moment each time. The heater was off for that moment, and nothing else happened. A plug or a wire that moves with the machine is often loose: if it comes off, everything stops.</p></div></div>`).join("");
}
/** What not every machine has: more fans, lights, heaters and the like. `hs_shop::Thing`. */
function things(station, i) {
  const rows = (station.things || []).map((thing, k) => {
    const [kind] = thing.is.split(" "), [now, to, power] = station.live.things?.[k] || [0, 0, 0], act = `data-i="${i}" data-which="${k}"`;
    const row = (says, control = "") => `<div class="row"><div class="grow"><p>${esc(nameOf(thing.is))}</p><p class="muted small figures">${says}</p></div>${control}</div>`;
    const share = (v) => `${Math.round(100 * v / thing.most)}%`, degrees = (v) => `${Math.round(v)} °C`;
    const field = (unit) => `<div style="width:5.5rem"><input type="number" inputmode="numeric" min="0" max="${thing.most}" id="thing${k}" placeholder="${unit}" aria-label="${esc(nameOf(thing.is))}, ${unit}"></div><button class="side" data-act="thing" ${act}>Set</button>`;
    switch (kind) {
      case "fan_generic": return row("Fan", stepper(share(now), "thing-by", act));
      case "heater_fan": case "controller_fan": return row(`Fan, goes by itself · ${now > 0 ? share(now) : "off"}`);
      case "temperature_fan": return row(`${degrees(now)}, cooled to ${degrees(to)} · fan ${power > 0 ? `${Math.round(100 * power)}%` : "off"}`, field("°C"));
      case "output_pin": case "pwm_tool": case "pwm_cycle_time": return thing.between ? row("Output", stepper(share(now), "thing-by", act)) : row("Output", `<button class="side" role="switch" aria-checked="${now > 0}" aria-label="${esc(nameOf(thing.is))}" data-act="thing-switch" ${act}>${now > 0 ? "On" : "Off"}</button>`);
      case "led": case "neopixel": case "dotstar": case "pca9533": case "pca9632": return row("Lamp", `<input type="color" value="#${kind === "led" && now ? now.toString(16).padStart(6, "0") : "ffffff"}" style="width:3.5rem;height:2.75rem;padding:.2rem" data-light="${k}" data-i="${i}" aria-label="Colour of ${esc(nameOf(thing.is))}"><button class="side" data-act="light-off" ${act}>Off</button>`);
      case "servo": return row("Servo", field("°"));
      case "heater_generic": return row(`${degrees(now)}${to ? `, set to ${degrees(to)}` : ""}`, field("°C"));
      case "temperature_sensor": case "temperature_probe": return row(degrees(now));
      default: return "";
    }
  }).join("");
  return rows && `<div class="group" id="things">${rows}</div>`;
}
/** What the last command that measures something found out. */
function found({ screws = [], screwTurn = 0.5, live: { told } }) {
  if (!told) return "";
  const mm = (v) => `${(v / 1000).toFixed(3)} mm`, box = (title, lines) => `<div class="group" id="told"><div><p>${title}</p>${lines.map((line) => `<p class="muted small figures">${line}</p>`).join("")}</div></div>`;
  if (told.probe) return box(`The bed is at ${mm(told.probe[2])}`, [`At X ${Math.round(told.probe[0] / 1000)}, Y ${Math.round(told.probe[1] / 1000)}`]);
  if (told.accuracy) return box(`The probe is off by ${mm(told.accuracy[4])}`, [`From ${mm(told.accuracy[1])} to ${mm(told.accuracy[0])}, ${mm(told.accuracy[2])} on average`]);
  if (told.offset !== undefined) return box(`The nozzle goes ${mm(Math.abs(told.offset))} ${told.offset < 0 ? "lower" : "higher"}`, ["That is what it found out about how high it is over its probe."]);
  if (told.evened) return box(`The motor of ${"XY"[told.axis]} is evened out`, [`It shakes ${Math.round(100 - told.evened[0])}% less forwards and ${Math.round(100 - told.evened[1])}% less backwards.`, "That counts while phase stepping is on. SAVE_CONFIG writes it into its settings."]);
  if (told.shaper) return box(`${"XY"[told.axis]}: ${told.shaper} at ${told.hertz.toFixed(1)} Hz`, [`That leaves ${told.left.toFixed(1)}% of the ringing, up to ${Math.round(told.accel / 100) * 100} mm/s².`, "It goes by that until it is switched off. SAVE_CONFIG writes it into its settings."]);
  if (told.tilt) return box("The bed leans", [`${mm(told.tilt[0] * 100)} for 100 mm to the right, ${mm(told.tilt[1] * 100)} for 100 mm to the back`, "The nozzle follows it until the machine is switched off. To keep that, write it into its settings:", `x_adjust: ${(told.tilt[0] / 1e6).toFixed(6)}, y_adjust: ${(told.tilt[1] / 1e6).toFixed(6)}, z_adjust: ${(told.tilt[2] / 1000).toFixed(4)}`]);
  if (told.skew) return box("How far its axes are from square", ["XY", "XZ", "YZ"].filter((_, k) => told.skew[k] || !k).map((name) => `${name}: ${(told.skew[["XY", "XZ", "YZ"].indexOf(name)] / 1e6).toFixed(6)}`));
  if (!told.screws) return "";
  // From above, as somebody sees a knob who bends over the bed.
  return box("The screws of its bed", told.screws.map((height, k) => {
    const turns = (told.base - height) / 1000 / screwTurn, round = Math.round(Math.abs(turns) * 24) / 24;
    const says = [Math.floor(round) && many(Math.floor(round), "turn"), round % 1 && `${Math.round(360 * (round % 1))}°`].filter(Boolean).join(" and ");
    return `${esc(screws[k] || `Screw ${k + 1}`)}: ${height === told.base ? "turn the others to this one" : round ? `${says} ${turns > 0 ? "clockwise" : "anticlockwise"}` : "is right"}`;
  }));
}
/** One of several things on the bed may have come off, while the others are fine. */
function partsRow(station, i) {
  const { live, work } = station, file = live.job && live.uses === "printer" && shop.files.find((f) => f.id === work.file);
  if (!file) return "";
  const known = seen.get(file.id);
  if (!known) { paths(file).then(() => sheet?.()); return ""; }
  const out = live.leftOut?.length || 0;
  return known.parts.size < 2 ? "" : `<button style="width:100%;text-align:left" data-act="parts" data-i="${i}">Leave something out<p class="muted small">${out ? `${out} of ${known.parts.size} ${out === 1 ? "is" : "are"} left out` : "If one of the things on the bed has come off, the others go on"}</p></button>`;
}
function partsSheet(i) {
  const station = shop.stations[i], { live } = station, job = seen.get(station.work.file);
  if (!job || !live.job) return `${heading("Leave something out")}<p class="muted">It is done.</p>`;
  const parts = [...job.parts.keys()], names = partNames([...job.parts.values()]), outlines = [...job.parts.values()].map(({ outline }) => outline);
  const isOut = (name) => (live.leftOut || []).includes(objectOf(name));
  const drawn = outlines.every((outline) => outline.length > 2), all = outlines.flat();
  const [x0, x1] = [Math.min(...all.map(([x]) => x)), Math.max(...all.map(([x]) => x))], [y0, y1] = [Math.min(...all.map(([, y]) => y)), Math.max(...all.map(([, y]) => y))], edge = 0.04 * Math.max(x1 - x0, y1 - y0);
  const map = drawn ? `<svg viewBox="${x0 - edge} ${-y1 - edge} ${x1 - x0 + 2 * edge} ${y1 - y0 + 2 * edge}" style="display:block;width:100%;max-height:40vh" role="group" aria-label="The bed from above">${parts.map((name, k) => `<polygon points="${outlines[k].map(([x, y]) => `${x},${-y}`).join(" ")}" data-act="part" data-i="${i}" data-k="${k}" aria-label="${esc(names[k])}" style="cursor:pointer;stroke-width:2;vector-effect:non-scaling-stroke;stroke:currentColor;fill:currentColor;fill-opacity:${isOut(name) ? 0 : objectOf(name) === live.object ? 0.45 : 0.18};${isOut(name) ? "stroke-dasharray:4 4;opacity:.5" : ""}" vector-effect="non-scaling-stroke"><title>${esc(names[k])}</title></polygon>`).join("")}</svg>` : "";
  return `${heading("Leave something out")}<p class="muted small">What is left out stops where it is, and the rest goes on. What the printer has read already is still made, which is up to ten seconds.</p>${map && `<div class="group"><div>${map}</div></div>`}
    <div class="group" id="parts">${parts.map((name, k) => `<div class="row"><div class="grow"><p>${esc(names[k])}</p><p class="muted small">${isOut(name) ? "Left out" : objectOf(name) === live.object ? "Being made right now" : "Goes on"}</p></div><button class="side" data-act="part" data-i="${i}" data-k="${k}">${isOut(name) ? "Make it again" : "Leave out"}</button></div>`).join("")}</div>`;
}
const setThing = (i, which, ...to) => command(i, { set: { which, to } });
function behind(live) {
  const late = live.waits ? `The head had to wait ${many(live.waits, "time")} for the next part of the file.` : "";
  const close = live.least < 4 ? `The motors were ${live.least} ms from running out of steps.` : "";
  return late || close ? `<div class="group"><div><p>It could not keep up</p><p class="muted small">${late} ${close} This can leave marks on the print.</p></div></div>` : "";
}

/** What is in it, for each place that filament comes from. */
function loadedRows(station, i) {
  const { live } = station, all = spotsOf(station);
  return all.map((s, k) => `<div class="row"><div class="grow"><p>${esc(s.name) || "Loaded"}</p><p class="muted small">${s.loaded ? material(s.loaded) : s.full ? "Something nobody has said" : "Nothing"}${s.roll ? ` · ${esc(s.roll.id)}` : ""}${s.left === undefined || !s.roll ? "" : ` · about ${amount(s.left, s.roll.weight)} left`}</p></div><button class="side" data-act="material" data-i="${i}" data-spot="${k}" ${live.state === "running" || all.length > 1 && live.job && k !== station.live.feeds ? "disabled" : ""} ${s.name ? `aria-label="Change ${esc(s.name)}"` : ""}>Change</button></div>`).join("");
}

/** A printer that keeps its own firmware: what it does itself has no buttons here. */
function relaySheet(station, i, heat) {
  const { live } = station;
  return `${heading(esc(station.name))}<p class="muted small">${esc(station.model)} · ${sizeWords(station)} · ${station.nozzle / 1000} mm nozzle · ${station.relay.cable ? "on the USB cable" : "over the network"}</p>
    <div class="group">${loadedRows(station, i)}
      <div><p>Starting the next print</p><div class="kinds" style="margin:.5rem 0" role="group" aria-label="Starting the next print">${[[0, "By itself"], [1, "When I press Print"]].map(([hand, words]) => `<button data-act="hand" data-i="${i}" data-hand="${hand}" aria-pressed="${station.hand === !!hand}">${words}</button>`).join("")}</div></div>
      <button style="width:100%;text-align:left" data-act="rolls">Rolls of filament<p class="muted small">What is left on each</p></button>${live.job || !live.beyond?.there ? "" : heat("Nozzle", 0) + heat("Bed", 1)}</div>
    ${live.job ? `<div class="group"><div class="row"><div class="grow">Speed</div>${stepper(`${Math.round(live.speed * 100)}%`, "speed", `data-i="${i}"`)}</div><button class="danger" style="width:100%;text-align:left" data-act="cancel" data-i="${i}">Give up ${esc(station.work.name || "this job")}</button></div>` : ""}
    <div class="group"><div class="row"><div class="grow"><p>Rest</p><p class="muted small">Gets nothing new to make</p></div><button class="side" role="switch" aria-checked="${station.resting}" aria-label="Rest" data-act="rest" data-i="${i}">${station.resting ? "On" : "Off"}</button></div></div>
    ${station.own ? `<div class="group"><button style="width:100%;text-align:left" data-act="setup" data-i="${i}">Settings<p class="muted small">Its name, nozzle, and where it is</p></button><button class="danger" style="width:100%;text-align:left" data-act="unset" data-i="${i}">${leaving === i ? `Yes, take ${esc(station.name)} away` : "Take it away"}</button></div>` : ""}
    ${live.state === "stopped" || !live.beyond?.there ? "" : `<button class="main stop" data-act="stop" data-i="${i}">${station.relay.speaks !== "moonraker" ? "Stop the print now" : "Stop everything now"}</button>`}`;
}

function stationSheet(i) {
  const station = shop.stations[i], { live } = station, prints = has(station, "printer"), mill = !hasHead(station), laser = has(station, "laser"), picks = has(station, "needle"), cuts = laser || has(station, "mill") || picks, flat = !station.size[2];
  const free = live.state === "idle" || (live.state === "waiting" && /mill|needle/.test(live.uses)), busy = !free || station.guide;
  const jog = (label, x, y, z) => `<button data-act="jog" data-i="${i}" data-by="${x},${y},${z}" ${busy || !live.homed ? "disabled" : ""}>${label}</button>`;
  const heat = (name, which) => `<div class="row"><div class="grow"><p>${name}</p><p class="muted small figures">${Math.round(live.heat[which])} °C${live.want[which] ? `, set to ${Math.round(live.want[which])}` : ""}</p></div>
    <div style="width:5.5rem"><input type="number" inputmode="numeric" min="0" max="300" id="heat${which}" placeholder="°C" aria-label="${name}, °C"></div><button class="side" data-act="heat" data-i="${i}" data-which="${which}">Set</button></div>`;
  if (station.relay) return relaySheet(station, i, heat);
  const place = live.pos.map((p, k) => (p - live.zero[k]).toFixed(1));
  return `${heading(esc(station.name))}<p class="muted small">${esc(station.tools.length < 2 && station.model || [prints && (mill ? "no print head" : "3D printer"), laser && "laser cutter", has(station, "mill") && "CNC machine", picks && "pick and place"].filter(Boolean).join(", ").replace(/^./, (c) => c.toUpperCase()))} · ${sizeWords(station)}${mill ? "" : ` · ${station.nozzle / 1000} mm nozzle`}</p>
    ${mill ? "" : `<div class="group">${loadedRows(station, i)}
      <div><p>Starting the next print</p><div class="kinds" style="margin:.5rem 0" role="group" aria-label="Starting the next print">${[[0, "By itself"], [1, "When I press Print"]].map(([hand, words]) => `<button data-act="hand" data-i="${i}" data-hand="${hand}" aria-pressed="${station.hand === !!hand}">${words}</button>`).join("")}</div>
        <p class="muted small">${station.belt ? (station.hand ? "Each print stays on the belt until you have seen it, and the next one waits for you." : "Each print goes off the end of the belt, and the next one starts. It needs you for filament when a roll is empty, and if something goes wrong.") : station.hand ? "Every print waits for you." : "The next one starts as soon as you say that the bed is empty."}</p></div>
      ${station.belt && !station.hand ? "" : `<div class="row"><div class="grow"><p>Change rolls in a print</p><p class="muted small">Starts with what is on, and waits for the next roll when it is empty</p></div><button class="side" role="switch" aria-checked="${station.swaps}" aria-label="Change rolls in a print" data-act="swaps" data-i="${i}">${station.swaps ? "On" : "Off"}</button></div>`}
      ${!station.heat?.[1] ? "" : `<div><p>Bed while a print waits</p><div class="kinds" style="margin:.5rem 0" role="group" aria-label="Bed while a print waits">${[["rests-own", "Stays warm", station.rests >= AS_PRINTED], ["rests-off", "Goes off", !station.rests]].map(([act, words, on]) => `<button data-act="${act}" data-i="${i}" aria-pressed="${on}">${words}</button>`).join("")}</div>
        <p class="muted small">${station.rests ? `${station.rests >= AS_PRINTED ? "As warm as for the print, so that it does not come loose," : `Rests at ${Math.round(station.rests)} °C after 10 minutes,`} for up to 24 hours. After a power cut it gets warm again by itself, until you say whether the print goes on.` : "Goes off after 10 minutes, and stays off after a power cut until you say that the print goes on. A print can come loose from a cold bed."}</p>
        <div class="row" style="padding:.6rem 0 0;border:0"><div class="grow"><input type="number" inputmode="numeric" min="0" max="300" id="rests" placeholder="Other, °C" aria-label="Bed while a print waits, °C"></div><button class="side" data-act="rests" data-i="${i}">Keep it at that</button></div></div>`}
      ${station.belt || station.corner ? "" : `<div><p>Nozzle after a power cut</p><p class="muted small">${station.parks ? `If the power comes back in the middle of a print and the nozzle is at most ${Math.round(station.parks)} °C below the print's temperature, the printer takes it off the print and parks it, before it sticks. Nobody is asked first, so keep your hands away.` : "It stays where it is until you say that the print goes on, and may stick to it."}</p>
        <div class="row" style="padding:.6rem 0 0;border:0"><div class="grow"><input type="number" inputmode="numeric" min="0" max="100" id="parks" placeholder="°C below" aria-label="Nozzle after a power cut, °C below the print's"></div><button class="side" data-act="parks" data-i="${i}">Park it</button></div>
        ${station.parks ? `<div class="actions"><button class="side" data-act="parks-off" data-i="${i}">Leave it where it is</button></div>` : ""}</div>`}
      <button style="width:100%;text-align:left" data-act="rolls">Rolls of filament<p class="muted small">What is left on each</p></button>${heat("Nozzle", 0)}${heat("Bed", 1)}</div>`}
    ${prints && mill && station.heat[1] > 0 ? `<div class="group">${heat("Bed", 1)}</div>` : ""}${found(station)}${things(station, i)}${wiring(station)}${behind(live)}${live.job ? `<div class="group"><div class="row"><div class="grow">Speed</div>${stepper(`${Math.round(live.speed * 100)}%`, "speed", `data-i="${i}"`)}</div>${live.uses === "laser" ? `<div class="row"><div class="grow"><p>Power</p><p class="muted small">Of what the file says, from now on</p></div>${stepper(`${Math.round(live.power * 100)}%`, "power", `data-i="${i}"`)}</div>` : ""}${partsRow(station, i)}<button class="danger" style="width:100%;text-align:left" data-act="cancel" data-i="${i}">Give up ${esc(station.work.name || "this job")}</button></div>` : ""}
    ${live.job && !free || isStill(station) ? "" : `<div class="group"><div><div class="row"><div class="grow"><p>Move</p><p class="muted small figures">${live.homed ? `X ${place[0]} · Y ${place[1]}${flat ? "" : ` · Z ${place[2]}`}` : live.lost ? placeWords(station) : "It does not know where it is yet"}</p></div>${live.lost ? `<button class="side" data-act="here" data-i="${i}" ${busy ? "disabled" : ""}>It is there</button>` : station.corner && live.homed ? `<button class="side" data-act="let-go" data-i="${i}" ${busy || live.job ? "disabled" : ""}>Let go</button>` : ""}${live.lost || station.corner?.every(Boolean) ? "" : `<button class="side" data-act="home" data-axes="7" data-i="${i}" ${busy ? "disabled" : ""}>Home</button>`}</div>
      <div class="pad">${jog("← X", -1, 0, 0)}${jog("X →", 1, 0, 0)}${flat ? "" : jog("Z ↑", 0, 0, 1) + jog("Z ↓", 0, 0, -1)}${jog("↑ Y", 0, 1, 0)}${jog("Y ↓", 0, -1, 0)}<button data-act="reach" style="grid-column:span ${flat ? 4 : 2}">by ${reach} mm</button></div></div>
      ${station.levels ? `<div class="row"><div class="grow"><p>Bed</p><p class="muted small">${live.bed ? `Uneven by ${(live.bed[1] - live.bed[0]).toFixed(2)} mm. The first layers follow it` : "It is measured before the next print"}</p></div><button class="side" data-act="level" data-i="${i}" ${busy || live.job || !live.homed ? "disabled" : ""}>Measure</button></div>` : ""}
      ${station.belt ? `<div class="row"><div class="grow"><p>Belt</p><p class="muted small">Goes on by ${Math.round(station.belt)} mm after each part</p></div><button class="side" data-act="advance" data-i="${i}" ${busy || live.job ? "disabled" : ""}>Go on</button></div>` : ""}
      ${cuts ? `<div class="row"><div class="grow"><p>Zero here</p><p class="muted small">${prints ? `For what it cuts. It is set already so that a file cuts at the same place of the bed as a print has it` : "Where the file has its own zero"}</p></div><button class="side" data-act="zero" data-axes="3" data-i="${i}" ${busy || !live.homed ? "disabled" : ""}>X, Y</button>${flat ? "" : `<button class="side" data-act="zero" data-axes="4" data-i="${i}" ${busy || !live.homed ? "disabled" : ""}>Z</button>`}</div>
      ${!has(station, "mill") ? "" : `<div class="row"><div class="grow"><p>Touch off</p><p class="muted small">Lay the plate on the stock, under the tool</p></div><div style="width:5rem"><input type="number" inputmode="decimal" id="plate" value="10" aria-label="Thickness of the plate, mm"></div><button class="side" data-act="touch" data-i="${i}" ${busy || !live.homed ? "disabled" : ""}>Go</button></div>`}` : ""}</div>`}
    <div class="group"><div class="row"><div class="grow"><p>Rest</p><p class="muted small">Gets nothing new to make</p></div><button class="side" role="switch" aria-checked="${station.resting}" aria-label="Rest" data-act="rest" data-i="${i}">${station.resting ? "On" : "Off"}</button></div>
      ${shop.screen && !station.at.device ? `<div class="row"><div class="grow"><p>Buttons on its screen</p><p class="muted small">${shop.screen === "open" ? laser && !prints ? "Whoever stands there can start, pause and stop it" : "Whoever stands there can pause a print and change the filament" : "Only Stop works there"}</p></div><button class="side" role="switch" aria-checked="${shop.screen === "open"}" aria-label="Buttons on its screen" data-act="lock-screen" data-lock="${+(shop.screen === "open")}">${shop.screen === "open" ? "On" : "Off"}</button></div>` : ""}
      ${station.at.device ? "" : `<button style="width:100%;text-align:left" data-act="tongues">Language<p class="muted small" translate="no">${TONGUES[shop.tongue] || "English"}</p></button>`}</div>
    ${sightRows(station, i)}${!station.at.device && i === 0 || shop.lapses && !station.at.device ? `<div class="group">${!station.at.device && i === 0 ? `<button style="width:100%;text-align:left" data-act="look-through" data-i="${i}">Camera<p class="muted small">${shop.through ? esc(shop.through.name) : shop.camera ? "The one plugged into it" : "Have a Home Secure camera look at it"}</p></button>` : ""}${prints && !station.at.device && watched(station, i) ? filmed(station, i) : ""}${prints || shop.lapses ? `<button style="width:100%;text-align:left" data-act="lapses">Time lapses<p class="muted small">${shop.lapses ? many(shop.lapses, "print") : "None yet"}</p></button>` : ""}</div>` : ""}
    ${shop.slicer && !station.at.device ? `<div class="group">${[!mill && ["print", "Slicer"], laser && ["cut", "Slicer for the laser"], has(station, "mill") && ["mill", "Slicer for the mill"], (picks || has(station, "mill")) && ["board", "Circuit boards"], !(cuts && !prints && !has(station, "mill")) && ["step", "STEP files"], ["lists", "Printers and filaments"]].filter(Boolean).map(([what, label]) => `<button style="width:100%;text-align:left" data-act="slicer" data-what="${what}">${label}<p class="muted small">${slicerLine(what)}</p></button>`).join("")}</div>` : ""}
    ${prints && live.state !== "stopped" ? `<div class="group"><button style="width:100%;text-align:left" data-act="macros" data-i="${i}">Macros<p class="muted small">${station.macros ? "Run one of its macros, or a line of G-code" : "Run a line of G-code"}</p></button>${shop.recordings && !station.at.device ? `<button style="width:100%;text-align:left" data-act="recordings">Recordings<p class="muted small">What its sensors measured, for another computer</p></button>` : ""}</div>` : ""}
    ${station.own ? `<div class="group">${picks && shop.slicer && !station.at.device ? `<button style="width:100%;text-align:left" data-act="jig" data-i="${i}">Tapes and boards<p class="muted small">Where the needle finds them</p></button>` : ""}${station.cura && shop.slicer ? `<button style="width:100%;text-align:left" data-act="slicing" data-i="${i}">Slicing profile<p class="muted small">${changesIn(station.slicing)}</p></button>` : ""}
      <button style="width:100%;text-align:left" data-act="setup" data-i="${i}" data-at="details">Settings<p class="muted small">${mill ? "Name, size and motors" : "Name, size, nozzle, motors and heaters"}. A print head, a laser or a spindle can be added</p></button>
      ${station.model.startsWith("COREONE") && station.macros ? "" : `<button style="width:100%;text-align:left" data-act="setup" data-i="${i}" data-at="check">Check its motors and switches</button>`}
      <button class="danger" style="width:100%;text-align:left" data-act="unset" data-i="${i}">${leaving === i ? `Yes, take ${esc(station.name)} away` : "Take it away"}</button></div>` : ""}
    ${live.state === "stopped" ? "" : `<button class="main stop" data-act="stop" data-i="${i}">Stop everything now</button>`}`;
}

// ---------------------------------------------------------- the camera
//
// What the device's camera sees is only sent while somebody looks. Time lapses are files on
// the printers' cards, of which other printers of the group keep copies; home-safe's film.js
// makes videos of them.

let watching = null; // Stops what is shown now.
let eyeSays = "";
function leaveEye() { watching?.(); watching = null; eyeSays = ""; if (film) { URL.revokeObjectURL(film.address); film.over = true; film = null; } }
const filmed = (station, i, { keeps } = watched(station, i)) => `<div class="row"><div class="grow"><p>Time lapse of every print</p><p class="muted small">${keeps ? "A picture as each layer begins, kept on the SD card" : "Needs an SD card in the printer"}</p></div><button class="side" role="switch" aria-checked="${station.films}" aria-label="Time lapse of every print" data-act="films" data-i="${i}" ${keeps || station.films ? "" : "disabled"}>${station.films ? "On" : "Off"}</button></div>`;
// Why nothing is to be seen through a camera that is a device of its own.
const BLIND = { away: "cannot be reached by the printer. Is it on?", off: "is switched off, in its own app.", nothing: "sees nothing. Its own app says why." };
let blind = false;
function eyeSheet(i) {
  const station = shop.stations[i], camera = watched(station, i), eye = $("eye");
  if (!camera) return null;
  // Once it sees again, so does whoever is looking.
  if (blind && !BLIND[camera.sees]) queueMicrotask(() => openEye(i));
  blind = Boolean(BLIND[camera.sees]);
  const says = BLIND[camera.sees] ? `${camera.name} ${BLIND[camera.sees]}` : eyeSays, size = { width: 1280, height: 720, ...(camera.id ? {} : camera) };
  // The canvas is as large as what is shown on it.
  return `${heading(esc(station.name))}<div class="eye"><canvas id="eye" width="${eye?.width || size.width}" height="${eye?.height || size.height}" role="img" aria-label="What the camera sees now"></canvas>${says ? `<p>${esc(says)}</p>` : ""}</div>
    <p class="muted small figures">${doing(station)}${station.live.job ? ` · ${leftLine(station)}` : ""}</p>
    ${station.live.state === "stopped" || !station.live.job && station.live.state === "idle" ? "" : `<div class="actions">${station.live.state === "running" ? `<button class="side" data-act="pause" data-i="${i}">Pause</button>` : ""}<button class="side danger" data-act="stop" data-i="${i}">Stop everything now</button></div>`}
    ${station.at.device || !has(station, "printer") ? "" : `<div class="group">${filmed(station, i)}<button style="width:100%;text-align:left" data-act="lapses">Time lapses<p class="muted small">${shop.lapses ? many(shop.lapses, "print") : "None yet"}</p></button></div>`}`;
}
// The page has the person's list of devices: it asks which of them it is to be.
async function lookThrough(i) {
  const picked = await askPage({ camera: { of: shop.stations[i].name, now: shop.through?.id || "" } });
  if (!picked) return;
  if (picked.id === undefined) throw new Refused("old page");
  await askHere("lookThrough", { camera: bytesOf(picked.id), name: picked.name });
  await look();
  if (picked.id) await openEye(i); else close();
}
async function openEye(i) {
  blind = false;
  openSeeing(`eye ${i}`, () => eyeSheet(i));
  const mine = $("eye"), { live } = await script("film.js", "hsFilm");
  // It may have been closed again meanwhile.
  if (mine && $("eye") === mine && !watching) watching = live(mine, (why) => { eyeSays = why; sheet?.(); }, watched(shop.stations[i], i)?.id);
}

// ---- Cameras that a machine finds its way by (`docs/camera.md`): one that looks up at what hangs on
// the needle, and one beside the needle or the spindle that looks down. What they see is looked at by
// the camera or the printer itself; this is only for showing them their place once.

const needles = (station) => has(station, "needle"), tipOf = (station) => (needles(station) ? "needle" : "tool");
const SIGHT = { up: (s) => `Camera that looks up at the ${tipOf(s)}`, down: (s) => `Camera beside the ${needles(s) ? "needle" : "spindle"}` };
const eyeName = (eye) => (eye.usb ? "The one plugged into it" : eye.name), knows = (eye) => eye?.learned && !eye.learned.rough;
function sightRows(station, i) {
  if (station.at.device || !needles(station) && !has(station, "mill")) return "";
  const line = (which) => { const eye = station[which]; return !eye ? (which === "up" ? "Puts every part straight before it goes on" : needles(station) ? "Finds boards and tapes, wherever they lie" : "Finds a board again that was turned over") : `${esc(eyeName(eye))} · ${BLIND[eye.sees] ? "nothing to be seen" : knows(eye) ? "ready" : "not set up yet"}`; };
  return `<div class="group">${(needles(station) ? ["up", "down"] : ["down"]).map((which) => `<button style="width:100%;text-align:left" data-act="sight" data-i="${i}" data-eye="${which}">${SIGHT[which](station)}<p class="muted small">${line(which)}</p></button>`).join("")}</div>`;
}
const eyesOf = (place, there = shop.webcam) => `<div class="group"><button style="width:100%;text-align:left" data-act="sight-is" data-usb="1" ${place} ${there ? "" : "disabled"}>The webcam plugged into it<p class="muted small">${there ? "On its USB port" : "None is plugged in"}</p></button><button style="width:100%;text-align:left" data-act="sight-is" ${place}>A Home Secure camera<p class="muted small">A device of its own, wherever it is fixed</p></button></div>`;
let choosing = false, again = false, touched = false; // Whether somebody sets it up anew, and has said that the tip is on the dot.
function sightSheet(i, which) {
  const station = shop.stations[i], eye = station[which], title = heading(esc(SIGHT[which](station))), pump = (station.things || []).findIndex((thing) => thing.is === "output_pin vacuum"), { live } = station, tip = tipOf(station), up = which === "up";
  const place = `data-i="${i}" data-eye="${which}"`, busy = live.state !== "idle" || station.learns, still = busy || !live.homed ? "disabled" : "";
  if (!eye) return `${title}<p class="muted" style="margin:.8rem 0">${up ? "It stands on the jig and looks up. Every part is held over it once: it is turned and moved until it hangs right, and what is not a good part is dropped." : needles(station) ? "It is fixed beside the needle and looks down. It finds two marks on every board and the holes in the tapes, so none of them has to lie exactly." : "It is fixed beside the spindle and looks down. A board with copper on both sides needs no pins: once it is turned over, the camera finds two of its holes, and the back is cut where it belongs."}</p>
    <p class="muted small" style="margin-bottom:.8rem">It takes a webcam that is plugged in here, or a Home Secure camera, that can be sharp from a few centimetres. The looking is done by the ${up || needles(station) ? "machine" : "mill"} or the camera itself: nobody has to have this app open.</p>${eyesOf(place)}`;
  if (choosing) return `${title}<p class="muted" style="margin:.8rem 0">Which one is it? It learns anew what it sees.</p>${eyesOf(place)}<div class="actions"><button class="side" data-act="sight-keep" ${place}>Keep ${esc(eye.usb ? "the webcam" : eye.name)}</button></div>`;
  if (blind && !BLIND[eye.sees]) queueMicrotask(() => openSight(i, which));
  blind = Boolean(BLIND[eye.sees]);
  const shown = $("eye"), says = blind ? `${eye.usb ? "The webcam" : eye.name} ${BLIND[eye.sees]}` : eyeSays, [x, y] = eye.learned?.dot || [0.5, 0.5], set = knows(eye) && !again;
  const jog = (label, x, y, z) => `<button data-act="jog" data-i="${i}" data-by="${x},${y},${z}" ${still}>${label}</button>`, step = (n, words, more = "") => `<div><p>${n}. ${words}</p>${more}</div>`;
  const wide = (id, label, act, button) => `<div class="row" style="padding:.6rem 0 0;border:0"><div class="grow"><input type="number" inputmode="decimal" min="0.1" max="20" step="any" id="${id}" placeholder="mm" aria-label="${label}, mm"></div><button class="side" data-act="${act}" ${place} ${still}>${button}</button></div>`;
  const compare = station.up?.learned && station.down?.learned && needles(station) && pump >= 0 && (set || eye.learned) ? `<div><p>Check one camera against the other</p><p class="muted small">${station.up.learned.rough ? "The needle does not turn, so this is needed before it can place anything." : "Better than you can see where the tip is."} Lay a flat part on something flat and bring the needle down until it touches it. It is picked up, looked at from below, put back and looked at from above.</p>${wide("thick", "How thick the part is", "sight-exact", "Check")}</div>` : "";
  return `${title}<div class="eye stays"><canvas id="eye" width="${shown?.width || 800}" height="${shown?.height || 600}" role="img" aria-label="What the camera sees now"></canvas><i class="cross" style="left:${100 * x}%;top:${100 * y}%"></i>${says ? `<p>${esc(says)}</p>` : ""}</div>
    ${station.learns ? `<div class="needs"><p>It is looking</p><p class="small" style="margin-top:.3rem">The machine moves by itself for a minute or so. Keep your hands away.</p></div>` : station.blind && !live.job ? `<div class="needs bad"><p>That did not work</p><p class="small" style="margin-top:.3rem">${esc(station.blind)}</p></div>` : set ? `<div class="group"><div><p>It is ready</p><p class="muted small">What it saw while it learned was at most ${eye.learned.off < 0.01 ? "0.01" : eye.learned.off} mm off. If the camera is moved, set it up again.</p></div></div>` : ""}
    ${live.homed ? "" : `<div class="group"><div class="row"><div class="grow"><p>It does not know where it is yet</p>${live.lost ? `<p class="muted small">${placeWords(station)}</p>` : ""}</div>${live.lost ? `<button class="side" data-act="here" data-i="${i}" ${busy ? "disabled" : ""}>It is there</button>` : `<button class="side" data-act="home" data-axes="7" data-i="${i}" ${busy ? "disabled" : ""}>Home</button>`}</div></div>`}
    <div class="group"><div><p class="muted small figures">X ${live.pos[0].toFixed(1)} · Y ${live.pos[1].toFixed(1)} · Z ${live.pos[2].toFixed(1)}</p><div class="pad">${jog("← X", -1, 0, 0)}${jog("X →", 1, 0, 0)}${jog("Z ↑", 0, 0, 1)}${jog("Z ↓", 0, 0, -1)}${jog("↑ Y", 0, 1, 0)}${jog("Y ↓", 0, -1, 0)}<button data-act="reach" style="grid-column:span 2">by ${reach} mm</button></div></div>
      ${pump >= 0 ? `<div class="row"><div class="grow">Vacuum</div><button class="side" role="switch" aria-checked="${live.things?.[pump]?.[0] > 0}" aria-label="Vacuum" data-act="thing-switch" data-i="${i}" data-which="${pump}">${live.things?.[pump]?.[0] > 0 ? "On" : "Off"}</button></div>` : ""}
      ${set ? "" : up ? step(1, "Print a dark round dot, 2 to 5 mm wide, on white paper. Cut it out with a wide margin and hang it on the needle, the dot below and a millimetre beside its middle") + step(2, "Bring it over the camera, until the dot is near the middle and sharp") + step(3, "How wide is the dot?", wide("dot", "How wide the dot is", "sight-learn", "Set it up"))
        : step(1, `Lay white paper with a dark round dot on it, 1 to 4 mm wide, flat on the ${needles(station) ? "jig" : "table"}. Bring the tip of the ${tip} onto its middle, until it touches`, `<div class="actions" style="margin-top:.5rem"><button class="side" data-act="sight-touch" ${place} ${still}>${touched ? "It was there ✓" : "It is there"}</button></div>`) + step(2, "Go up, and bring the camera over the dot, until that is near the middle and sharp") + step(3, "How wide is the dot?", wide("dot", "How wide the dot is", "sight-learn", "Set it up"))}
      ${compare}</div>
    <div class="group">${set ? `<button style="width:100%;text-align:left" data-act="sight-again" ${place}>Set it up again</button>` : ""}<button style="width:100%;text-align:left" data-act="sight-other" ${place} ${busy ? "disabled" : ""}>Another camera</button><button class="danger" style="width:100%;text-align:left" data-act="sight-none" ${place} ${busy ? "disabled" : ""}>Do without it</button></div>
    ${busy && live.state !== "stopped" ? `<button class="main stop" data-act="stop" data-i="${i}">Stop everything now</button>` : ""}`;
}
async function openSight(i, which) {
  blind = false; choosing = false; again = false; touched = false;
  openSeeing(`${which} ${i}`, () => sightSheet(i, which));
  const mine = $("eye"), { live } = await script("film.js", "hsFilm");
  if (mine && $("eye") === mine && !watching) watching = live(mine, (why) => { eyeSays = why; sheet?.(); }, shop.stations[i][which]?.id);
}
const tellSight = (d, what) => askHere("sight", { machine: +d.i, eye: d.eye === "up" ? 0 : 1, ...what });
async function pickSight(d) {
  const station = shop.stations[d.i], picked = d.usb ? { id: "", name: "" } : await askPage({ camera: { of: `${station.name}'s ${tipOf(station)}`, now: "" } });
  if (!picked) return;
  if (picked.id === undefined) throw new Refused("old page");
  await tellSight(d, { is: { camera: bytesOf(picked.id), name: picked.name } });
  leaveEye();
  await look();
  await openSight(+d.i, d.eye);
}
/** A length that somebody has typed. */
function lengthIn(id) { const mm = Number($(id).value.replace(",", ".")); if (!(mm > 0 && mm <= 20)) throw new Refused("no size"); $(id).blur(); return mm; }

let lapses = null, dropping = null; // The list, and the one that somebody may take away.
async function getLapses() {
  const list = await askHere("lapses");
  // This printer's first, and of each the newest.
  lapses = [...list.filter((l) => !l.device), ...list.filter((l) => l.device)];
  sheet?.();
}
/** What sensors have measured, sample by sample, until the device restarts: crates/hs-shop/src/tape.rs. */
let tapes = null, saving = null; // The list, and what is being fetched: { id, part, tables, problem, over }.
async function getTapes() { tapes = (await askHere("recordings")).map((t) => ({ ...t, hertz: +t.hertz })); sheet?.(); }
const tapeWords = (t) => (!t.ready ? t.hertz ? "One moment…" : "Goes on until it is told to end" : `${esc(t.of)} · ${t.count / t.hertz < 90 ? `${Math.round(t.count / t.hertz)} s` : duration(t.count / t.hertz)} · ${figure(Math.round(t.hertz))} a second${t.cut ? " · there was no room for the rest" : ""}`);
function tapesSheet() {
  const row = (t) => `<button style="width:100%;text-align:left" data-act="recording" data-id="${t.id}" ${t.ready ? "" : "disabled"}>${esc(t.name)}<p class="muted small">${tapeWords(t)}</p></button>`;
  return `${heading("Recordings")}${!tapes ? `<p class="empty">One moment…</p>` : tapes.length ? `<div class="group">${tapes.map(row).join("")}</div>` : `<p class="empty">None. ACCELEROMETER_MEASURE begins one and ends it, and TEST_RESONANCES makes one of each test.</p>`}
    <p class="muted small" style="margin-top:.6rem">What its sensors measured, for programs on another computer. They are gone when the printer restarts.</p>`;
}
function tapeSheet(id) {
  const t = tapes?.find((t) => t.id === id), mine = saving?.id === id ? saving : null;
  if (!t) return tapesSheet();
  const save = (what, words) => `<button class="${what === "table" ? "main" : "side"}" data-act="recording-save" data-id="${id}" data-what="${what}">${words}</button>`;
  return `${heading(esc(t.name), "Close")}<p class="muted small">${esc(t.machine)} · ${tapeWords(t)}</p>
    ${mine?.problem ? `<p class="danger small">${esc(mine.problem)}</p>` : !mine?.tables ? `<p class="muted small figures">Getting it${mine?.part ? ` · ${Math.floor(100 * mine.part)}%` : "…"}</p>` : `<div class="actions">${save("table", "Save every sample")}${mine.tables.spectrum ? save("spectrum", "Save its frequencies") : ""}</div>
    <p class="muted small" style="margin-top:.6rem">Tables (CSV) as Klipper writes them${t.map ? ", for its calibrate_shaper.py and others" : ": how far the motor had turned, in 65,536ths of a turn"}.</p>`}
    <div class="actions"><button class="side danger" data-act="recording-forget" data-id="${id}">Delete</button></div>`;
}
async function openTape(id) {
  open(() => tapeSheet(id));
  if (saving?.id === id && saving.tables) return;
  const mine = saving = { id, part: 0 }, t = tapes.find((t) => t.id === id), REEL = 262144;
  try {
    const file = new Uint8Array(t.len);
    let next = 0, got = 0;
    await Promise.all(Array.from({ length: 4 }, async () => {
      while (next < file.length && saving === mine) {
        const at = next;
        next += 32768;
        const { data } = await askHere("readFile", { file: t.files[Math.floor(at / REEL)], at: at % REEL });
        if (!data?.length) throw new Error("The printer cannot read it");
        file.set(data.subarray(0, file.length - at), at);
        mine.part = (got += data.length) / file.length;
        sheet?.();
      }
    }));
    if (saving !== mine) return;
    const { table, spectrum } = await script("tapes.js", "hsTapes");
    mine.tables = { table: table(t, file), spectrum: t.map && t.count > t.hertz ? spectrum(t, file) : null };
  } catch (error) { mine.problem = REFUSAL[error.message] || error.message; }
  if (saving === mine) sheet?.();
}
const lapseName = (l) => esc(plain(l.name) || "A print");
function lapsesSheet() {
  const row = (l) => `<button style="width:100%;text-align:left" data-act="lapse" data-id="${l.id}">${lapseName(l)}<p class="muted small">${esc(l.machine)} · ${many(l.pictures, "picture")}${l.here ? "" : l.up ? " · on that printer" : " · kept by other printers"}</p></button>`;
  const any = shop.stations.some((s) => s.films);
  return `${heading("Time lapses")}${!lapses ? `<p class="empty">One moment…</p>` : lapses.length ? `<div class="group">${lapses.map(row).join("")}</div>`
    : `<p class="empty">${any ? "None yet. The next print will be the first." : "None yet. Turn them on under Camera, and every print makes one."}</p>`}
    <p class="muted small" style="margin-top:.6rem">The printer keeps its last 40. Printers that share a queue keep copies of each other's.</p>`;
}

let film = null; // The one that is open: { id, part, address, video, problem, over }.
function lapseSheet(id) {
  const lapse = lapses?.find((l) => l.id === id);
  if (!lapse) return lapsesSheet();
  const at = film?.address ? "" : film?.problem ? esc(film.problem) : `${film?.says || "Getting it"}${film?.part ? ` · ${Math.floor(100 * film.part)}%` : "…"}`;
  const mine = !lapse.device, may = mine || lapse.up;
  return `${heading(lapseName(lapse), "Close")}<div class="eye">${film?.address ? `<video src="${film.address}" controls autoplay loop muted playsinline></video>` : `<p>${at}</p>`}</div>
    <p class="muted small">${esc(lapse.machine)} · ${many(lapse.pictures, "picture")}${film?.address ? ` · ${(film.video.length / 1e6).toFixed(1)} MB` : ""}</p>
    <div class="actions">${film?.address ? `<button class="main" data-act="lapse-save" data-id="${id}">Save the video</button>` : ""}
      ${may ? `<button class="side danger" data-act="lapse-forget" data-id="${id}">${dropping === id ? "Yes, delete it everywhere" : "Delete"}</button>` : `<button class="side danger" data-act="lapses-forget" data-device="${lapse.device}">${dropping === lapse.device ? `Yes, delete all of ${esc(lapse.machine)}'s` : `Delete all of ${esc(lapse.machine)}'s`}</button>`}</div>`;
}
async function openLapse(id) {
  dropping = null;
  open(() => lapseSheet(id));
  const mine = film = { id, part: 0 }, told = (part, says) => { Object.assign(mine, { part, says }); if (!mine.over) sheet?.(); };
  told(0);
  try {
    let lapse = lapses.find((l) => l.id === id);
    if (!lapse.here) await askHere("fetchLapse", id);
    for (let waited = 0; !lapse.here; waited += 1) {
      if (mine.over) return;
      if (lapse.missing || waited > 1800) throw new Error("No printer that has it can be reached now");
      told((lapse.got || 0) / lapse.len, "Getting it from another printer");
      await pause(500);
      lapse = (await askHere("lapses")).find((l) => l.id === id);
      if (!lapse) throw new Error("It is gone");
    }
    const file = new Uint8Array(lapse.len);
    let next = 0, got = 0;
    // Several pieces at a time, as each has to go there and back.
    await Promise.all(Array.from({ length: 4 }, async () => {
      while (next < file.length && !mine.over) {
        const at = next;
        next += 32768;
        const { data } = await askHere("readFile", { file: id, at });
        if (!data?.length) throw new Error("The printer cannot read it");
        file.set(data, at);
        told((got += data.length) / file.length, "Getting it");
      }
    }));
    if (mine.over) return;
    const { video } = await script("film.js", "hsFilm");
    // Ten seconds or so, if there is enough for that.
    const rate = Math.min(30, Math.max(8, Math.round(lapse.pictures / 10)));
    mine.video = await video(file, Math.round(1000 / rate), (part) => told(part, "Making a video"));
    if (mine.over) return;
    mine.address = URL.createObjectURL(new Blob([mine.video], { type: "video/mp4" }));
  } catch (error) { mine.problem = REFUSAL[error.message] || error.message; }
  if (!mine.over) sheet?.();
}

// Rolls of filament: every device knows those that were on its printers last.
let rolls = [];
async function getRolls() {
  const here = shop.group?.others.filter((o) => o.up).map((o) => o.id) || [];
  const all = await Promise.all(["", ...here].map(async (device) => {
    try { return (await (device ? askOther(device, "rolls") : askHere("rolls"))).map((roll) => ({ ...roll, device })); } catch { return []; }
  }));
  // Last used, first in the list.
  rolls = all.flatMap((of) => of.reverse());
  sheet?.();
}
// Asks the device that knows a roll something about it.
const askRoll = (roll, what, more = {}) => (roll.device ? askOther(roll.device, what, { id: roll.id, ...more }) : askHere(what, { id: roll.id, ...more }));
const rollRow = (roll, act, more = "") => `<button class="row roll" data-act="${act}" data-roll="${esc(roll.id)}" data-device="${roll.device}" ${more}><i class="dot" style="background:${colourOf(roll.colour)}"></i><span class="grow">${esc(materialName(roll))}<span class="muted small">${[roll.name && esc(roll.name), leftWords(roll)].filter(Boolean).map((t) => `<br>${t}`).join("")}</span></span><strong class="tag">${esc(roll.id)}</strong></button>`;
const findRoll = (d) => rolls.find((r) => r.id === d.roll && r.device === d.device);
function rollsSheet() {
  return `${heading("Rolls of filament")}<p class="small muted">What is on each is counted as it is used. Write its letters on a roll when you take it off, and it is known again.</p>
    ${rolls.length ? `<div class="group">${rolls.map((r) => rollRow(r, "roll")).join("")}</div>` : `<p class="empty">None yet. A roll is known from when it is put on.</p>`}
    <div class="group"><button style="width:100%;text-align:left" data-act="labels">Labels<p class="muted small">${shop.label ? `${shop.label.join(" × ")} mm` : "For those with a label printer"}</p></button></div>`;
}
// Labels for rolls. Somebody with a printer for them says how large they are, and is
// offered one from then on.
const SIZES = [[62, 29], [57, 32], [50, 30], [40, 30], [89, 28]];
let drawn = null; // The label that is shown, as a picture.
/** The label of a roll as a PNG. */
async function labelOf(roll, [w, h] = shop.label) {
  const { label } = await script("scan.js", "hsScan");
  const canvas = label({ id: roll.id, lines: [materialName(roll), roll.name, roll.full ? amount(roll.full, roll.weight) : ""] }, w, h);
  const blob = await new Promise((r) => canvas.toBlob(r, "image/png"));
  return { bytes: new Uint8Array(await blob.arrayBuffer()), address: canvas.toDataURL() };
}
const labelButtons = (roll) => (shop.label && roll ? ["print", "save"].map((how) => `<button class="side" data-act="label" data-how="${how}" data-roll="${esc(roll.id)}" data-device="${roll.device ?? "?"}">${how === "print" ? "Print a label" : "Label as a picture"}</button>`).join("") : "");
async function putLabel({ how, roll: id, device }) {
  // One that is just coming off is known to its machine first.
  const near = shop.stations.flatMap((s) => [s.guide?.old, s.off, ...spotsOf(s).map((spot) => spot.roll)]).find((r) => r?.id === id), roll = findRoll({ roll: id, device }) || near;
  if (!roll) return;
  const [width, height] = shop.label, { bytes } = await labelOf(roll);
  const answer = await askPage({ picture: bytes, name: `Roll ${id}`, width, height, how });
  // One that does not know this asks the device about nothing.
  if (answer?.length) throw new Refused("old page");
}
function labelSheet() {
  const now = shop.label, custom = now && !SIZES.some(([w, h]) => w === now[0] && h === now[1]);
  const size = (w, h, words) => `<button data-act="label-size" data-w="${w}" data-h="${h}" aria-pressed="${w === (now?.[0] || 0) && h === (now?.[1] || 0)}">${words}</button>`;
  const example = rolls[0] || { id: "K7QM", kind: "PLA", colour: "#c8372d", name: "", full: 0 };
  if (now && drawn?.of !== `${now} ${example.id}`) { drawn = { of: `${now} ${example.id}` }; labelOf(example).then(({ address }) => { drawn.address = address; sheet?.(); }).catch(() => {}); }
  return `${heading("Labels for rolls")}<p class="small muted">For a label printer. When a roll comes off, you are offered one with its letters, what it is, and bars to scan instead of typing.</p>
    <p class="small muted" style="margin-top:.8rem">How large are they, in mm?</p><div class="kinds">${size(0, 0, "No labels")}${SIZES.map(([w, h]) => size(w, h, `${w} × ${h}`)).join("")}${custom ? size(...now, now.join(" × ")) : ""}</div>
    <div class="row">${["width", "height"].map((what) => `<label class="field grow"><span>Another ${what}</span><input type="number" inputmode="numeric" id="label-${what}" min="10" max="200"></label>`).join("")}<button class="side" data-act="label-other">Set</button></div>
    ${now && drawn?.address ? `<img src="${drawn.address}" alt="A label for ${esc(example.id)}" style="width:100%;border:1px solid var(--line);border-radius:.4rem">` : ""}
    ${now && rolls[0] ? `<div class="actions">${labelButtons(rolls[0])}</div>` : ""}`;
}
let forgettingRoll = false;
function rollSheet(d) {
  const roll = findRoll(d);
  if (!roll) return rollsSheet();
  return `${heading(`${material(roll)} <span class="tag">${esc(roll.id)}</span>`)}<p class="small muted">${[roll.name && esc(roll.name), roll.full ? `${amount(roll.full, roll.weight)} when full` : "", leftWords(roll) || "Nobody has said how much is left", roll.on ? "on a printer now" : ""].filter(Boolean).join(" · ")}</p>
    ${roll.weight ? `<label class="field"><span>What is left on it, in grams, if you know better</span><input type="number" inputmode="numeric" id="roll-grams" min="0" max="50000"></label><div class="actions"><button class="main" data-act="roll-left" data-roll="${esc(roll.id)}" data-device="${roll.device}">Save</button></div>` : ""}
    ${shop.label ? `<div class="actions">${labelButtons(roll)}</div>` : ""}
    ${roll.on ? "" : `<div class="actions"><button class="side danger" data-act="roll-forget" data-roll="${esc(roll.id)}" data-device="${roll.device}">${forgettingRoll ? "Yes, forget it" : "Forget it"}</button></div>`}`;
}

// Changing the filament: one step on the screen at a time. The machine takes
// some by itself; for the others the person says when.
// `size` is how much is on a new roll, in grams, "other" for what a person types in, or
// nothing if nobody says; `roll` is one that is known already.
let choice = { kind: "PLA", colour: "", size: null, roll: null };
let into = 0; // Which of a machine's places it is for.
let keeps = false; // There is something left on a roll that was thought to be empty.
// What a metre of 1.75 mm weighs of what most of a kind are, by `usual` in web/filament.
const DENSE = { PLA: 1.24, PETG: 1.27, ABS: 1.05, ASA: 1.07, TPU: 1.21, PA: 1.15, PC: 1.2 };
const weightOf = (kind) => (DENSE[kind] || 0) * Math.PI / 4 * 1.75 ** 2;
let scanned = null; // What the last barcode said: { code, found, busy, problem }.
async function scan(photo) {
  scanned = { busy: true }; sheet?.();
  try {
    const reader = await script("scan.js", "hsScan");
    const code = await reader.read(photo);
    if (!code) scanned = { problem: "No barcode to be seen. Fill the picture with it, in good light and without glare." };
    else {
      const ours = reader.rollOf(code);
      if (ours) {
        // One of our own labels.
        await getRolls();
        const roll = rolls.find((r) => r.id === ours && !r.on);
        scanned = roll ? null : { problem: `No roll is known by ${ours}, or it is on a printer.` };
        if (roll) choice.roll = roll;
        return sheet?.();
      }
      // What somebody has said of it here comes before what a table says.
      let found = await ask("barcode", { code }).catch(() => null);
      if (found) found.grams = Math.round(found.full / 1000 * found.weight);
      else {
        // Without the list a person says what it is, and the printer remembers that.
        const all = reader.isOpen() || await listOf("filaments.json").catch(() => null);
        if (Array.isArray(all) || all?.constructor === Object) reader.open(all);
        found = reader.isOpen() ? reader.look(code) : null;
      }
      scanned = { code, found };
      if (found) choice = { kind: found.kind, colour: found.colour, finish: found.finish || finishOf(found.name), size: found.grams || null, roll: null, wanted: choice.wanted };
    }
  } catch (e) { scanned = { problem: `That picture could not be read: ${e.message}` }; }
  sheet?.();
}
const typedGrams = (id) => { const grams = Number($(id)?.value.replace?.(",", ".")); return grams > 0 ? grams : null; };
// The new roll that a person has described: how much is on it, in millimetres, and what
// a metre of it weighs, in grams.
function newRoll() {
  if (choice.tag) { const { brand, name, full = 0, weight = 0, left, hot, uid } = choice.tag; return { name: [name.startsWith(brand) ? "" : brand, name].filter(Boolean).join(" "), full, weight: weight || weightOf(choice.kind), left, tag: uid, hot }; }
  const found = scanned?.found, weight = found?.kind === choice.kind && found.weight || weightOf(choice.kind);
  const empty = typedGrams("scale"), left = choice.size === "other" ? (empty && found?.empty ? Math.max(0, empty - found.empty) : typedGrams("grams")) : choice.size;
  const full = found?.grams || left, mm = (grams) => (grams === null || !weight ? null : grams / weight * 1000);
  return { name: found ? [found.brand, found.name].filter(Boolean).join(" ") : "", full: mm(full) || 0, weight, left: mm(left) };
}
// The roll that is chosen, for a machine: as its device knows it, or with all that there is
// to say of it.
function chosen(i) {
  const { roll } = choice, { kind, colour, finish = "" } = roll || choice, { id, name = "", full, weight, left, tag = "", hot } = roll || newRoll();
  const material = { kind, colour, finish };
  return roll && roll.device === shop.stations[i].at.device ? { material, known: id } : { material, new: { id, name: short(name), size: { full, weight }, left, tag: bytesOf(tag), hot } };
}
// What the printer's reader has in front of it: the roll that this is, if it is known, or what its tag says.
function ofTag(i) {
  const { tag } = shop.stations[i];
  if (!tag?.kind) return null;
  const roll = rolls.find((r) => r.tag === tag.uid && !r.on);
  return roll ? { roll } : { roll: null, tag, kind: tag.kind, colour: tag.colour || "", finish: tag.finish, size: null };
}
// Once it is known which rolls there are: the one in front of the reader, unless something else was said meanwhile.
function takesTag(i) {
  const mine = choice;
  if (!into) Object.assign(choice, ofTag(i));
  getRolls().then(() => { if (!into && choice === mine && choice.tag) { Object.assign(choice, ofTag(i)); sheet?.(); } }).catch(() => {});
}
const isTag = (i) => { const { tag } = shop.stations[i]; return !!tag && (choice.tag?.uid || choice.roll?.tag) === tag.uid; };
function tagLine(i) {
  const { tag } = shop.stations[i];
  if (!tag || into) return "";
  if (!tag.kind) return `<p class="small muted">There is a tag in front of the printer's reader that says nothing about filament.</p>`;
  const left = leftWords(tag);
  return `<div class="needs" style="margin:.6rem 0"><h3>${esc([tag.name.startsWith(tag.brand) ? "" : tag.brand, tag.name].filter(Boolean).join(" ") || materialName(tag))}</h3><p class="small">${material(tag)}${left ? ` · ${left}` : ""}<br>That is what the tag of the spool in front of the printer says.${left ? " What is used is counted on it, too." : ""}</p></div>${isTag(i) ? "" : `<div class="actions" style="margin:.4rem 0 1rem"><button class="side" data-act="tag" data-i="${i}">It is this one</button></div>`}`;
}
async function putOn(i, what) {
  const { roll } = choice, to = { ...chosen(i), spot: into };
  await learn();
  const id = await filament(i, { [what]: to });
  if (roll && roll.device !== shop.stations[i].at.device) {
    // From now on this printer's device counts it.
    await askRoll(roll, "forgetRoll").catch(() => {});
    if (id !== roll.id) toast(`There is another ${roll.id} here. Write ${id} on this one instead`);
  }
}
// Remembers what a barcode is that no table knows, or says something else of.
async function learn() {
  const { code, found } = scanned || {};
  if (code && !choice.roll && !(found && found.kind === choice.kind && found.colour === choice.colour)) { const { full, weight } = newRoll(); await ask("barcode", { code, material: { kind: choice.kind, colour: choice.colour, finish: choice.finish }, size: { full, weight } }).catch(() => {}); }
  scanned = null;
}
function scanLine() {
  const { busy, problem, code, found } = scanned || {};
  const button = `<label class="side" style="display:flex;align-items:center;justify-content:center" tabindex="0">${scanned && !busy ? "Scan again" : shop.label ? "Scan the barcode or its label" : "Scan the barcode on the spool"}<input type="file" id="scan" accept="image/*" capture="environment" hidden></label>`;
  if (busy) return `<p class="muted" style="margin:.8rem 0">Reading the barcode…</p>`;
  const say = problem ? `<p class="small danger">${esc(problem)}</p>`
    : found ? `<h3>${esc([found.brand, found.name].filter(Boolean).join(" ") || materialName(found))}</h3><p class="small">${material(found)}${found.grams ? ` · ${amount(1000 * found.grams, 1)}` : ""}${found.thick ? `<br><span class="danger">It is 2.85 mm thick. Most printers, and the slicer here, take 1.75 mm.</span>` : ""}</p>`
    : code ? `<h3>A new one</h3><p class="small">No list has ${esc(code)}. Say below what it is, and it will be known here from now on.</p>` : "";
  return `${say ? `<div class="needs" style="margin:.6rem 0">${say}</div>` : ""}<div class="actions" style="margin:.4rem 0 1rem">${button}</div>${found?.brand ? `<p class="small muted" style="margin:-.6rem 0 1rem">Filament data from the Open Filament Database and OpenPrintTag</p>` : ""}`;
}
// The rolls that are not on a printer: by the letters typed in, or those that will do.
function rollList() {
  const typed = ($("roll-id")?.value || "").trim().toUpperCase(), fits = (r) => +(r.kind === choice.wanted?.kind) + +(r.colour === choice.wanted?.colour && !!r.colour);
  const free = rolls.filter((r) => !r.on && r.id.startsWith(typed)).sort((a, b) => fits(b) - fits(a)).slice(0, typed ? 6 : 3);
  return free.map((r) => rollRow(r, "roll-pick", `aria-pressed="${choice.roll?.id === r.id && choice.roll.device === r.device}"`)).join("") || (typed ? `<p class="small danger">No roll is known by ${esc(typed)}${shop.gone.length ? ". It may be known to a printer that cannot be reached now" : ""}.</p>` : "");
}
function sizes() {
  const full = scanned?.found?.grams, { empty } = scanned?.found || {}, chips = full ? [full] : [1000, 750, 500, 250], pick = (size, words) => `<button data-act="size" data-size="${size}" aria-pressed="${choice.size === size}">${words}</button>`;
  const field = (id, label) => `<label class="field"><span>${label}</span><input type="number" inputmode="decimal" id="${id}" min="0" max="50000"></label>`;
  return `<p class="small muted">How much is on it? It is counted from then on.</p><div class="kinds">${chips.map((g) => pick(g, `${full ? "All " : ""}${amount(1000 * g, 1)}`)).join("")}${pick("other", full ? "Not all of it" : "Another amount")}</div>
    ${choice.size === "other" ? field("grams", "What is on it, in grams") + (empty ? field("scale", `Or what a scale says for the whole roll, in grams. An empty one weighs ${Math.round(empty)} g.`) : "") : ""}`;
}
let following = false; // The open sheet has shown a change that was going on.
function materialSheet(i) {
  const station = shop.stations[i], { guide, live, said } = station, { name, loaded } = spotsOf(station)[guide?.spot ?? into] || spotsOf(station)[0];
  if (live.state === "stopped") return null;
  if (!guide && following) {
    toast(loaded ? `${materialName(loaded)} is loaded` : "It is out");
    return null;
  }
  following = !!guide;
  if (!guide) {
    // Its switch feels some that nobody has said anything about.
    const { roll } = choice, inside = said || live.filament && !loaded && !into, there = (kind) => `<button class="${kind}" data-act="loaded" data-i="${i}">It is in there already</button>`;
    return `${heading(said ? `What is in ${esc(name) || "it"}?` : name ? `What goes into ${esc(name)}?` : "What are you loading?", "Cancel")}
      ${tagLine(i)}
      ${rolls.some((r) => !r.on) ? `<label class="field"><span>A roll that was on before: the letters on it</span><input type="text" id="roll-id" maxlength="4" autocapitalize="characters" autocomplete="off" spellcheck="false"></label><div id="roll-list" class="group">${rollList()}</div>${roll ? "" : `<p class="small muted" style="margin-top:1rem">Or a new one</p>`}` : ""}
      ${roll ? `<div class="actions"><button class="side" data-act="roll-none">It is another</button></div>` : `${shop.slicer ? scanLine() : ""}<div class="kinds">${[...new Set([...KINDS, choice.kind])].map((k) => `<button data-act="kind" data-kind="${k}" aria-pressed="${choice.kind === k}">${k}</button>`).join("")}</div>
      <p class="small muted">Colour</p><div class="kinds">${Object.entries({ ...(choice.colour && !COLOURS[choice.colour] ? { [choice.colour]: colourName(choice.colour) } : {}), ...COLOURS }).map(([hex, name]) => `<button class="colour" style="background:${hex}" data-act="colour" data-colour="${hex}" aria-pressed="${choice.colour === hex}" aria-label="${name}"></button>`).join("")}</div>
      ${choice.wanted?.finish || choice.finish ? `<p class="small muted">How it looks</p><div class="kinds">${["", ...new Set([choice.wanted?.finish, choice.finish].filter(Boolean))].map((f) => `<button data-act="finish" data-finish="${esc(f)}" aria-pressed="${(choice.finish || "") === f}">${f ? esc(f.replace(/^./, (c) => c.toUpperCase())) : "Plain"}</button>`).join("")}</div>` : ""}
      ${choice.tag?.full ? "" : sizes()}`}
      <div class="actions">${said ? "" : `<button class="${inside ? "side" : "main"}" data-act="load" data-i="${i}">Load ${roll ? esc(roll.id) : esc(materialName(choice))}</button>`}${said ? there("main").replace("It is in there already", `${roll ? esc(roll.id) : esc(materialName(choice))} is in it`) : inside ? there("main") : ""}</div>
      <div class="actions">${inside ? "" : there("side")}${loaded ? `<button class="side" data-act="unload" data-i="${i}">${said ? "Nothing is in it" : `Only take out the ${esc(materialName(loaded))}`}</button>` : ""}</div>`;
  }
  const steps = guide.to ? ["take-away", "push-in", "load", "look"] : ["take-away"];
  const reached = { "heat-old": 0, unload: 0, "take-away": 0, "heat-new": 1, "push-in": 1, load: 2, look: 3 }[guide.step];
  const to = guide.to ? esc(materialName(guide.to)) : "";
  const heat = `<p class="muted figures">${Math.round((live.nozzle || live.heat)[0])} of ${Math.round(guide.hot)} °C</p><div class="bar"><i style="width:${Math.min(100, 100 * (live.nozzle || live.heat)[0] / guide.hot)}%"></i></div>`;
  // What to write on the roll that comes off, unless there is nothing on it.
  const { old, spent } = guide, asksEmpty = spent && !keeps;
  const tag = old && !asksEmpty ? ` Write this on it. Type it in when you put the roll back on, and what is left is still known.<strong class="tag large">${esc(old.id)}</strong>${old.left === undefined || spent ? "" : `${esc(materialName(old))}, ${leftWords(old)}.`}` : "";
  const taken = asksEmpty ? `<button class="main" data-act="guide-next" data-empty="1" data-i="${i}">It is empty</button><button class="side" data-act="guide-keep">There is some left</button>` : old ? `<button class="main" data-act="guide-next" data-empty="0" data-i="${i}">${guide.to ? "It is out" : "Done"}</button>` : "";
  const [title, text, buttons] = {
    "heat-old": ["Warming the nozzle", `So that it lets go of what is in it. ${heat}`, ""],
    unload: ["Pushing the old filament out", "Keep a hand on the spool so that it does not tangle.", ""],
    "take-away": ["Take the old spool away", `${asksEmpty ? "Pull out the piece that is left in the machine. Is anything left on the spool?" : "Pull the filament the rest of the way out, and fix its end so that it does not tangle."}${tag}`, ["next", guide.to ? "It is out" : "Done"]],
    "heat-new": [`Getting ready for ${to}`, heat, ""],
    "push-in": [`Push the ${to} in`, `Cut the end at a slant, and push until the machine grips it or it stops.${live.filament === false ? " Its switch does not feel it yet." : ""}`, ["next", "It is in"]],
    load: [`Loading the ${to}`, "It comes out of the nozzle in a moment. Mind your fingers: it is hot.", ""],
    look: ["Is it coming out clean?", `It should be ${to} all through, with nothing of the last one.${live.state === "waiting" ? " Then pull off what hangs from the nozzle: it goes straight back to the print." : ""}`, ["next", "It is clean"]],
  }[guide.step];
  return `<div class="steps">${steps.map((_, k) => `<i class="${k <= reached ? "on" : ""}"></i>`).join("")}</div><p class="big">${title}</p><div class="muted">${text}</div>
    <div class="actions">${guide.step === "take-away" && taken ? taken : buttons ? `<button class="main" data-act="guide-${buttons[0]}" data-i="${i}">${buttons[1]}</button>` : ""}${guide.step === "look" ? `<button class="side" data-act="guide-more" data-i="${i}">Push more through</button>` : ""}${guide.step === "take-away" && tag ? labelButtons(old) : ""}<button class="side" data-act="guide-stop" data-i="${i}">Leave it</button></div>`;
}

function packageSheet(id) {
  const place = shop.packages.findIndex((p) => p.id === id), pack = shop.packages[place];
  if (!pack) return null;
  const making = pack.parts.some((p) => p.making > (p.away || 0)), away = pack.parts.filter((p) => p.away), lone = pack.parts.length === 1;
  return `${heading(esc(pack.name))}${pack.guest ? `<p class="muted">Somebody added this on a printer further away, and that one keeps count of it. If you remove it here, others make it.</p>` : ""}<div class="group"><div class="row"><div class="grow">How many</div>${pack.guest ? pack.copies : stepper(pack.copies, "copies", `data-id="${id}"`)}</div>
      ${pack.parts.length > 1 ? pack.parts.map((p) => `<div class="row"><div class="grow">${esc(p.name)}<p class="muted small">in each</p></div>${stepper(p.copies, "part-copies", `data-id="${id}" data-part="${p.id}"`)}</div>`).join("") : ""}</div>
    <div class="group">${pack.parts.map((p) => { const file = shop.files.find((f) => f.id === p.files[0]); return file ? `<div class="row"><div class="grow"><p>${esc(p.name)}</p><p class="muted small">${needsLine(file.needs)}</p></div>${file.needs.kind === "printer" ? `<button class="side" data-act="wish" data-id="${id}" data-part="${p.id}" ${file.needs.filaments ? 'aria-label="Its colours"' : ""}>${file.needs.filaments ? dots(strandsOf(p)) : p.wish.any?.[0].colour || p.wish.colour || p.wish.kind ? material({ kind: file.needs.material.kind, ...(p.wish.any?.[0] || { kind: p.wish.kind || file.needs.material.kind, colour: p.wish.colour }) }) : "Any colour"}</button>` : ""}</div>` : ""; }).join("")}</div>
    ${away.map((p) => `<div class="group"><div class="row"><div class="grow"><p>${many(p.away, "print")}${lone ? "" : ` of ${esc(p.name)}`} given to other printers</p><p class="muted small">${may("printer.take-back") ? "Take them back only if those printers are gone for good. What they have begun would be made twice." : "If those printers are gone for good, an admin can take them back."}</p></div><button class="side" data-act="take-back" data-id="${id}" data-part="${p.id}">Take back</button></div></div>`).join("")}
    <div class="actions">${shop.shares && !pack.guest && !pack.made ? `<button class="side" data-act="let-watch" data-id="${id}">Let somebody watch</button>` : ""}${place > 0 ? `<button class="side" data-act="first" data-id="${id}">Make it first</button>` : ""}<button class="side" data-act="hold" data-id="${id}">${pack.held ? "Let it go ahead" : "Hold it back"}</button>
    <button class="side danger" data-act="remove" data-id="${id}" ${making ? "disabled" : ""}>Remove</button></div>`;
}
/** One of a package's copies: what there is of it, and what is still to come. */
function setSheet(id, k) {
  const pack = shop.packages.find((p) => p.id === id);
  if (!pack || k >= pack.copies) return null;
  const [there, whole] = setStands(pack, k), work = (p) => shop.stations.filter(({ work: w }) => w.is !== "clear" && w.set === k && w.name === p.name && w.packageName === pack.name).map((s) => esc(s.name));
  return `${heading(`${esc(pack.name)} no. ${k + 1}`)}<p class="muted">${there >= whole ? "All of it is made." : `${there} of ${many(whole, "part")} made.`}</p>
    <div class="group">${pack.parts.map((p) => { const made = Math.min(p.sets[k] || 0, p.copies), coming = p.taking.filter((t) => t === k).length, on = work(p); return `<div class="row"><div class="grow"><p>${p.copies > 1 ? `${p.copies} × ` : ""}${esc(p.name)}</p><p class="muted small">${made >= p.copies ? "Made" : `${made ? `${made} made, ` : ""}${coming ? `${coming > 1 ? `${coming} ` : ""}being made${on.length ? ` on ${on.join(" and ")}` : ""}` : "still to come"}`}</p></div>${made ? `<button class="side" data-act="spoilt" data-id="${id}" data-part="${p.id}" data-set="${k}">${spoiling === `${id} ${p.id} ${k}` ? "Yes, make another" : "It is no good"}</button>` : ""}</div>`; }).join("")}</div>
    ${pack.book ? `<div class="actions"><button class="main" data-act="book" data-id="${id}" data-set="${k}">${there >= whole ? "Build it" : "Instructions"}</button></div>` : ""}`;
}
let spoiling = null; // What somebody has said once to be no good.
/** What a part is printed with: each filament of the file, or what somebody wants in its place. */
const strandsOf = (part) => (shop.files.find((f) => f.id === part.files[0])?.needs.filaments || []).map((m, k) => (part.wish.each?.[k]?.kind ? { ...m, ...part.wish.each[k] } : m));
let strand = 0; // Which of them somebody looks at.
function strandSheet(id, part) {
  const own = shop.files.find((f) => f.id === part.files[0]).needs.filaments, now = strandsOf(part), at = Math.min(strand, own.length - 1);
  // What is on a printer comes first, after what the slicer had.
  const on = shop.stations.flatMap((s) => spotsOf(s).map((spot) => spot.loaded)).filter((m) => m?.kind === own[at].kind && m.colour).map((m) => m.colour);
  const all = [...new Set([own[at].colour, ...on, ...Object.keys(COLOURS)].filter(Boolean))];
  return `${heading(`${esc(part.name)}: colours`, "Done")}<div class="group">${now.map((m, k) => `<button class="row roll" data-act="strand" data-k="${k}" aria-pressed="${k === at}"><i class="dot" style="background:${colourOf(m.colour)}"></i><span class="grow">${esc(materialName(m))}</span><span class="muted small">${amount(own[k].length, weightOf(own[k].kind))}</span></button>`).join("")}</div>
    <div class="kinds" role="group" aria-label="Print it in">${all.map((hex) => `<button class="colour" style="background:${colourOf(hex)}" data-act="wish-each" data-id="${id}" data-part="${part.id}" data-colour="${hex}" aria-pressed="${now[at].colour === hex}" aria-label="${esc(colourName(hex))}"></button>`).join("")}</div>`;
}
function wishSheet(id, partId) {
  const part = shop.packages.find((p) => p.id === id)?.parts.find((p) => p.id === partId);
  if (!part) return null;
  if (strandsOf(part).length) return strandSheet(id, part);
  return `${heading(`${esc(part.name)}: colour`)}<div class="kinds"><button data-act="wish-set" data-id="${id}" data-part="${partId}" data-colour="" aria-pressed="${!part.wish.colour}">Any</button>${Object.entries(COLOURS).map(([hex, name]) => `<button class="colour" style="background:${hex}" data-act="wish-set" data-id="${id}" data-part="${partId}" data-colour="${hex}" aria-pressed="${part.wish.colour === hex}" aria-label="${name}"></button>`).join("")}</div>`;
}
const needsLine = (n) => [n.lit && `${Math.round(n.lit[2] - n.lit[0])} × ${Math.round(n.lit[3] - n.lit[1])} mm${n.sheet ? ` of ${n.sheet}` : ""}, for a laser`, n.filaments ? `${[...new Set(n.filaments.map((m) => m.kind))].filter(Boolean).join(" and ") || "Filament"} from ${many(n.filaments.length, "roll")}, ${many(n.changes, "change")}` : n.material.kind, n.layer && `${n.layer / 1000} mm layers`, n.tools > 1 && many(n.tools, "tool"), n.seconds && duration(n.seconds)].filter(Boolean).join(" · ");

// --------------------------------------------------------- adding files

const GCODE = ".gcode,.gco,.g,.nc,.ngc,.cnc,.tap", MODELS = ".stl,.obj,.3mf,.step,.stp";
// Phones that do not know these endings go by the kind of file.
const hasOne = (tool) => !!shop?.stations.some((s) => has(s, tool));
const BOARD = /\.(gbr|ger|pho|g[tb][lspo]|gko|gm[l\d]?|cmp|sol|drl|drd|xln|exc|brd|kicad_pcb|pos|csv)$/i;
const accept = () => (shop?.relays ? ".3mf,model/3mf," : "") + (hasOne("mill") || hasOne("needle") ? ".gbr,.ger,.gtl,.gbl,.gko,.gm1,.drl,.xln,.brd,.kicad_pcb,.pos,.csv," : "") + (hasOne("laser") || hasOne("mill") ? ".svg,.dxf,image/svg+xml,image/vnd.dxf," : "") + (shop?.slicer && !shop.relays ? `.assembly,application/zip,${MODELS},${GCODE},model/stl,model/obj,model/3mf,application/octet-stream,text/plain` : GCODE);

// A machine by its number here, as devices name it to each other.
const which = (i) => { const { device, no: number } = shop.stations[i].at; return { device: bytesOf(device || shop.group?.me || "0".repeat(16)), number }; };
// Puts a file on the device in pieces, and gives its number there. `going`
// says whether it is still wanted.
async function putFile(name, bytes, said, going, stations = [], book = false) {
  const id = await ask("beginFile", { name: short(name), len: bytes.length, only: stations.map(which), book });
  const piece = 12 * 1024;
  for (let at = 0; at < bytes.length; at += piece) {
    if (!going()) return id;
    await ask("filePiece", { file: id, at, data: bytes.subarray(at, at + piece) });
    said(Math.min(1, (at + piece) / bytes.length));
  }
  return id;
}
async function putPackage({ name, copies, parts, book }) {
  await ask("add", { name: short(name), copies, book: book ? book % PER_DEVICE : undefined, parts: parts.map((p) => ({
    name: short(p.name), copies: p.copies, files: p.files, pieces: p.pieces,
    wish: { kind: p.wish?.kind, any: p.wish?.any, near: p.wish?.near, asLoaded: p.wish?.asLoaded, each: p.wish?.each, byHand: p.wish?.byHand, colour: p.wish?.colour, machine: p.wish?.station === undefined || p.wish.station === null ? undefined : which(p.wish.station) },
  })) });
}

// Models go through a slicer first. It and the other large files are only fetched once
// they are needed.
const slicerFiles = new Map();
// Two pieces at a time in all: the device is small, and only takes so much at once.
const lanes = [Promise.resolve(), Promise.resolve()];
let lane = 0;
function slicerPiece(name, at) {
  const mine = lane++ % lanes.length;
  const answer = lanes[mine].then(() => ask("readPart", { name, at }));
  lanes[mine] = answer.catch(() => {});
  return answer.then(({ size, data }) => [size, data]);
}
function slicerFile(name, said = () => {}) {
  if (!slicerFiles.has(name)) {
    const get = async () => {
      const [all, first] = await slicerPiece(name, 0), out = new Uint8Array(all), size = first.length;
      out.set(first); said(all, size, true);
      const rest = [];
      for (let at = size; at < all; at += size) rest.push(slicerPiece(name, at).then(([, piece]) => { out.set(piece, at); said(all, piece.length, false); }));
      await Promise.all(rest);
      return out;
    };
    slicerFiles.set(name, get().catch((e) => { slicerFiles.delete(name); throw e; }));
  }
  return slicerFiles.get(name);
}
/** What the slicer is, in pieces as they come: `[of how many bytes, some]`. The browser keeps it, so it only comes from the printer when that has another one. */
async function* slicerPack(what) {
  const { is, part } = SLICERS[what], { sha, here } = is(), had = await kept(sha);
  if (had) { yield [had.length, had]; return; }
  if (!here) throw new Error("It is not here any more");
  const [all, first] = await slicerPiece(part, 0), size = first.length, rest = [], whole = new Uint8Array(all);
  if (!size) throw new Error("The printer's SD card cannot be read");
  whole.set(first);
  yield [all, first];
  for (let at = size; at < all; at += size) {
    const piece = slicerPiece(part, at).then(([, bytes]) => { whole.set(bytes, at); return bytes; });
    piece.catch(() => {});
    rest.push(piece);
  }
  for (const piece of rest) yield [all, await piece];
  keepPack(whole);
}
const keepPack = (bytes) => askPage({ keep: bytes }).catch(() => {});
const unzipped = async (bytes) => new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"))).text();
const slicerText = async (name) => unzipped(await slicerFile(name));
// One of the scripts that the device only gives out when they are needed.
async function script(name, global) {
  if (globalThis[global]) return globalThis[global];
  const code = document.createElement("script");
  code.textContent = await slicerText(name);
  document.head.append(code);
  return globalThis[global];
}
// Every printer that Cura knows, from the lists: docs/slicer.md. What several have in common is only there once.
let book = null;
function printerBook() {
  return book ||= (async () => {
    const { t, p } = await listOf("printers.json"), known = new Map();
    const whole = (v) => (Array.isArray(v) ? v.map(whole) : v && typeof v === "object" ? Object.fromEntries(v.d.map((n) => [t[n][0], whole(t[n][1])])) : v);
    const list = Object.entries(p).map(([id, { d }]) => { const of = (key) => t[d.find((n) => t[n][0] === key)]?.[1]; return [id, of("name"), of("manufacturer") || "Others"]; });
    return { list, get: (id) => { if (p[id] && !known.has(id)) known.set(id, whole(p[id])); return known.get(id); } };
  })().catch((e) => { book = null; throw e; });
}

// ---- which slicer
//
// A slicer is not part of what a printer is made with, but a file that can be newer, and so are
// the lists of printers and filaments: docs/slicer.md. A printer with an SD card keeps them
// there, and gets what it has not got from the owner's other printers, or from this app, which
// gets it from where it is published. Without a card every browser keeps them itself. Either way
// the printer looks at who has signed one, before anything here does something with it.

const SLICER_FROM = ["SLICER_FROM"]; // Where they are published, the best place first. The build fills this in.
// One for prints, one for mills, one that does not slice but reads STEP files as models, one for lasers, and the lists.
const SLICERS = {
  print: { role: 0, is: () => shop.pack, part: "slicer.pack", file: "cura", id: "slicer", none: "This printer has no slicer yet", does: "The slicer makes a model into something to print.", called: "The slicer" },
  mill: { role: 1, is: () => shop.mills, part: "mill.pack", file: "mill", id: "miller", none: "There is no slicer for mills here yet", does: "It makes models and drawings into something that a mill can cut.", called: "The slicer for mills" },
  step: { role: 2, is: () => shop.reads, part: "reader.pack", file: "step", id: "reader", none: "What reads STEP files is not here yet", does: "It makes a STEP file into a model that can be printed or milled.", called: "What reads STEP files" },
  cut: { role: 3, is: () => shop.cuts, part: "laser.pack", file: "laser", id: "cutter", none: "There is no slicer for lasers here yet", does: "It makes drawings into something that a laser can cut.", called: "The slicer for lasers" },
  lists: { role: 4, is: () => shop.lists, part: "lists.pack", file: "lists", id: "lists", none: "The lists are not here yet", does: "They are the printers that a setup can begin with, and the filaments that have a barcode.", called: "Printers and filaments" },
  board: { role: 5, is: () => shop.boards, part: "board.pack", file: "board", id: "boarder", none: "What makes circuit boards is not here yet", does: "It makes the files of a circuit board into something that a mill can cut, and lists of parts into something that a needle can put on.", called: "The slicer for circuit boards" },
};
const packs = new Map(); // What this browser has, by its SHA-256, as far as it has been looked at.
/** Looks whether the browser has kept it from another time. */
async function kept(sha) {
  if (!packs.has(sha)) {
    const had = await askPage({ kept: sha }).catch(() => null);
    // A page from before this answers with a word.
    if (had?.length > 1000) packs.set(sha, had);
  }
  return packs.get(sha);
}
const isReady = (what) => { const pack = SLICERS[what].is(); return !!pack && (pack.here || packs.has(pack.sha)); };
let getting = null; // The sheet about it: what is to be done once it is there, and how far it is.
const slicerName = (s) => `${s.name} ${s.version}`;
/** Whether there is one. If not, gets it, and does `then` once it is there. */
function hasSlicer(then, what = "print") {
  if (isReady(what)) return true;
  const pack = SLICERS[what].is();
  (pack ? kept(pack.sha) : Promise.resolve()).then((had) => (had ? then() : aboutSlicer(then, what)));
  return false;
}
async function aboutSlicer(then = null, what = "print") {
  const pack = SLICERS[what].is();
  if (pack && !pack.here) await kept(pack.sha);
  const mine = getting = { then, what, part: null, wrong: "", lost: false, doubt: null, there: null };
  open(slicerSheet);
  watchSlicer(mine);
  if (!isReady(what)) { if (!pack?.next?.coming) getSlicer(); } else if (SLICER_FROM.length) lookForSlicer(mine);
}
/** It may come meanwhile from another printer, or because this app gets all of them (`stock`). */
async function watchSlicer(mine) {
  while (getting === mine && sheet) {
    await pause(1000);
    if (getting !== mine || mine.part !== null) continue;
    if (mine.then && isReady(mine.what)) return slicerCame(mine);
    if (isReady(mine.what) && !SLICERS[mine.what].is().next) continue;
    await look().catch(() => {});
    if (getting !== mine || mine.part !== null) continue;
    if (mine.then && isReady(mine.what)) return slicerCame(mine);
    sheet?.();
  }
}
function slicerCame(mine) {
  if (getting !== mine || !sheet) return;
  if (!mine.then) { mine.there = null; sheet(); return; }
  getting = null; close();
  mine.then();
}
const publishedAt = () => SLICER_FROM.length && new URL(SLICER_FROM[0]).hostname.replace("raw.githubusercontent.com", "GitHub");
/** What to do so that they are there the next time. */
function forNextTime() {
  const card = shop.card === "in", from = publishedAt(), online = "with an internet connection";
  const ways = [
    from && (card ? `Open this app once ${online}. The printer then keeps everything on its SD card, for all who use it.` : `Put an SD card, formatted as FAT32, into the printer before you switch it on, and open this app once ${online}. The printer then keeps everything on the card, for all who use it.`),
    from && !card && `Or open this app once ${online} on this phone or computer: the browser keeps it too.`,
    `Without the internet a computer that has this printer's source can put everything on the card: ./flash-it.sh with the printer connected, or ./flash-it.sh --card with the card in the computer.`,
  ];
  return `<h4 style="margin:1rem 0 .3rem">So that it is there next time</h4><ul class="small" style="margin:0;padding-left:1.1rem;display:grid;gap:.4rem">${ways.filter(Boolean).map((way) => `<li>${way}</li>`).join("")}</ul>`;
}
function slicerSheet() {
  if (!getting) return null;
  const { part, wrong, lost, doubt, there, what } = getting, { is, none, does, called, file } = SLICERS[what], pack = is(), ready = isReady(what), next = pack?.next, coming = part === null && next?.coming;
  const size = pack ? `${(pack.len / 1e6).toFixed(pack.len < 1e6 ? 2 : 1)} MB` : "", card = shop.card === "in", from = publishedAt();
  const bar = part !== null || coming ? `<p class="small muted" style="margin-top:1rem">${coming ? `${esc(slicerName(next))} is coming from another printer` : ready ? "One moment" : `It comes from ${from ? esc(from) : "the file"}`}</p><div class="bar"><i style="width:${Math.round(100 * (coming ? next.got / next.len : part))}%"></i></div>` : "";
  const trouble = wrong ? `<p class="danger" role="alert" style="margin-top:1rem">${esc(wrong)}</p>${lost ? forNextTime() : ""}` : "";
  const other = there?.name && !there.newest ? `<button class="main" data-act="slicer-new">${there.name === pack?.name ? "Update to" : "Change to"} ${esc(slicerName(there))}</button>` : "";
  const buttons = doubt ? `<div class="needs bad"><p>${esc(slicerName(doubt.info))}</p><p class="small" style="margin-top:.3rem">${doubt.why === "not newer" ? `This would take the place of ${esc(slicerName(pack))}, and is not a newer version of it.` : "It is not signed by whoever makes this printer's software. It could send anything to your printers that a file you add could. Use it only if you trust where it is from."}</p></div>
      <div class="actions" style="margin-top:1rem"><button class="main" data-act="slicer-anyway">Use it</button><button class="side" data-act="slicer-leave">Leave it</button></div>`
    : `<div class="actions" style="margin-top:1rem">${ready ? other : from ? `<button class="main" data-act="slicer-get">Try again</button>` : ""}<button class="side" data-act="slicer-file">Choose a file</button></div>
      <p class="small muted" style="margin-top:.75rem">${what === "lists" || !ready ? `The file is ${file}.slicer, in web/slicer/releases of this printer's source: the one with the highest number up to ${newestInterface().replace(/\.\d+$/, "")}.` : "A file can be another slicer too."}</p>`;
  if (!ready) return `${heading(none, "Close")}
    <p>${does}${size ? ` ${what === "lists" ? "They are" : "It is"} ${size}.` : ""}</p>${bar || trouble + buttons}`;
  const news = there === null ? "" : there === "looking" ? "Looking for a newer one…" : there.newest ? "There is no newer one." : there.name ? "" : there;
  const where = !card ? "This printer has no SD card to keep it on, so each browser that needs it gets it once and keeps it." : pack.here ? "This printer keeps it on its SD card, and your browser keeps it too, so that it only comes from the printer when that has another one." : "Your browser has it, and gives it to the printer for its SD card when nothing is being made.";
  return `${heading(called)}<p class="big">${esc(slicerName(pack))}</p>
    <p class="muted">${size}. ${where}</p>
    ${news && !doubt ? `<p style="margin-top:.8rem">${esc(news)}</p>` : ""}${bar || trouble + buttons}`;
}
/** A file for printers: length[2] ‖ a `Release` ‖ its signature ‖ the slicer. What that says, for whoever looks at it. */
function readSlicer(file) {
  try {
    const end = 2 + new DataView(file.buffer, file.byteOffset).getUint16(0), release = file.subarray(2, end - SIGNATURE), said = decode(messages.Release, release);
    if (file.length < end || !said.name || said.sha.length !== 32) return null;
    return { ...said, sha: [...said.sha].map((b) => b.toString(16).padStart(2, "0")).join(""), needs: [said.major, said.minor, said.patch].join("."), release, signature: file.subarray(end - SIGNATURE, end), pack: file.slice(end) };
  } catch { return null; }
}
const SIGNATURE = 2420; // ML-DSA-44.
// The interface between this app and a slicer has a semantic version: a slicer runs if this app
// has the same major version of it, and at least the minor and patch that the slicer needs.
const numbers = (version) => version.split(".").map(Number);
const byVersion = (a, b) => { const [x, y] = [numbers(a), numbers(b)]; return x[0] - y[0] || x[1] - y[1] || x[2] - y[2]; };
/** The version that this app has of the interface that such a slicer needs, if it runs here. */
const interfaceFor = (needs) => shop.interfaces.find((has) => numbers(has)[0] === numbers(needs)[0] && byVersion(has, needs) >= 0);
const newestInterface = () => [...shop.interfaces].sort(byVersion).at(-1);
/** The newest slicer that this printer can do with, from where they are published. `head`: only what it is. */
async function fetchSlicer(head, { file, role } = SLICERS[getting?.what || "print"], said = () => {}) {
  // There is a directory for each interface that a slicer has needed, so the first that is there is the newest.
  const places = [...shop.interfaces].sort(byVersion).reverse().flatMap((has) => { const [major, minor] = numbers(has); return Array.from({ length: minor + 1 }, (_, less) => `${major}.${minor - less}`); });
  for (const from of SLICER_FROM) {
    try {
      for (const place of places) {
        const answer = await fetch(`${from}${place}/${file}.slicer`, { credentials: "omit", referrerPolicy: "no-referrer" });
        if (!answer.ok) continue;
        const reader = answer.body.getReader(), parts = [], all = Number(answer.headers.get("content-length")) || 4e6;
        let got = 0;
        const until = async (size) => { while (got < size) { const { done, value } = await reader.read(); if (done) break; parts.push(value); got += value.length; if (!head) said(Math.min(1, got / all)); } return joined(parts); };
        const info = readSlicer(await until(4096)), fits = info && info.role === role && interfaceFor(info.needs);
        if (fits && !head) return await until(Infinity);
        reader.cancel().catch(() => {});
        if (fits) return joined(parts);
      }
    } catch { /* That place cannot be reached, or no more of it. Perhaps the next can. */ }
  }
  throw Object.assign(new Error(head ? "Whether there is a newer one could not be found out just now." : SLICER_FROM.length ? `${publishedAt()}, where it is published, cannot be reached. Is this phone or computer on the internet?` : "It is not here."), { isLost: true });
}
async function lookForSlicer(mine) {
  mine.there = "looking"; sheet?.();
  try {
    const { name, version, serial } = readSlicer(await fetchSlicer(true, SLICERS[mine.what])) || {}, pack = SLICERS[mine.what].is();
    mine.there = name ? { name, version, newest: name === pack.name && serial <= pack.serial } : "Whether there is a newer one could not be found out just now.";
  } catch (e) { mine.there = e.message; }
  if (getting === mine) sheet?.();
}
/** Whether all of a file is there, as its release says. */
async function isWhole({ sha, pack }) {
  // The page around this calls what it keeps by that, for a browser that does not reckon it in here.
  if (!globalThis.crypto?.subtle) { await keepPack(pack); return !!await kept(sha); }
  const sum = new Uint8Array(await crypto.subtle.digest("SHA-256", pack));
  return [...sum].map((b) => b.toString(16).padStart(2, "0")).join("") === sha;
}
const taken = new Map(); // What this app has got and the printer said yes to, by its role: for the printer's card.
/**
 * Takes a file in: is it whole, and does the printer, which knows whose signature to trust, say yes
 * to it? From then on it can be used here. Whether the printer wants it for its card.
 */
async function takeIn(what, file, approved = false) {
  const info = readSlicer(file), { role } = SLICERS[what], { release, signature, sha, pack } = info || {};
  const no = (e) => Object.assign(e, { info });
  if (!info) throw new Error("This is not a slicer for a printer");
  if (info.role !== role) throw new Error(`${slicerName(info)} is for something else`);
  if (!await isWhole(info)) throw new Error("The file is damaged");
  for (let tries = 0; ; tries += 1) {
    try {
      const wanted = await ask("offerSlicer", { release, signature, approved });
      packs.set(sha, pack); keepPack(pack.slice());
      if (wanted) taken.set(what, { ...info, approved });
      await look();
      return !!wanted;
    } catch (e) {
      // It copies what somebody has put on its card, which may be just this.
      if (!(e instanceof Refused && e.message === "busy") || tries > 60) throw no(e);
      await pause(1000);
    }
  }
}
/** Gives the printer what it wants for its card. */
async function hand(what, said = () => true) {
  const { release, signature, approved, pack } = taken.get(what), piece = 12 * 1024;
  if (await ask("offerSlicer", { release, signature, approved })) {
    for (let at = 0; at < pack.length; at += piece) {
      if (said(at / pack.length) === false) return;
      await ask("giveSlicer", { at, data: pack.subarray(at, at + piece) });
    }
  }
  taken.delete(what);
  await look();
}
const bringing = {};
/** Gets one that is not here: from where it is published, or else from another printer. */
function bring(what, said = () => {}, near = true) {
  return bringing[what] ||= (async () => {
    const { is, role } = SLICERS[what];
    if (isReady(what) || is() && await kept(is().sha)) return;
    try { await takeIn(what, await fetchSlicer(false, SLICERS[what], said)); } catch (e) {
      if (!near || !is()?.near) throw e;
      // Without a card the printer has room for it in its memory for a while.
      await askHere("getSlicer", role);
      for (let last = 0, still = 0; !is().here; still += 1) {
        const got = is().next?.got || 0;
        if (got > last) { last = got; still = 0; }
        if (still > 40) throw e;
        said(got / is().len);
        await pause(700); await look();
      }
      for await (const piece of slicerPack(what)) if (!piece) break;
    }
  })().finally(() => { delete bringing[what]; });
}
/** What is wrong, in words. */
function wrongWith(e) {
  const why = e instanceof Refused ? e.message : "", { info } = e;
  return { "not it": "The file is damaged", "no room": "There is no room for it on this printer", owner: "Only the owner of this printer can have it use a slicer that is not signed", interface: info && `This slicer needs ${byVersion(info.needs, newestInterface()) > 0 ? "newer" : "older"} printer software: version ${info.needs} of the slicer interface, and this printer has ${shop.interfaces.join(" and ")}`, "not signed": `What ${publishedAt()} has is not signed by whoever makes this printer's software, so it is not used` }[why] || REFUSAL[why] || e.message;
}
/** Gets what the open sheet is about. */
async function getSlicer() {
  const mine = getting;
  if (!mine || mine.part !== null) return;
  Object.assign(mine, { part: 0, wrong: "", lost: false, doubt: null }); sheet?.();
  try { await bring(mine.what, (part) => { if (part - mine.part > 0.01) { mine.part = part; if (getting === mine) sheet?.(); } }); } catch (e) { mine.wrong = wrongWith(e); mine.lost = !!e.isLost; }
  mine.part = null;
  if (!mine.wrong) { slicerCame(mine); stock(); } else if (getting === mine) sheet?.();
}
/** Gives the printer the slicer, which `from` has. `approved`: a person has said that this one it shall be. */
async function giveSlicer(from, approved = false) {
  const mine = getting;
  if (!mine || mine.part !== null) return;
  Object.assign(mine, { part: 0, wrong: "", lost: false, doubt: null }); sheet?.();
  let file;
  try {
    file = await from();
    // Somebody who has something to make need not wait until the printer has it on its card.
    if (await takeIn(mine.what, file, approved) && !mine.then) await hand(mine.what, (part) => { if (getting !== mine) return false; mine.part = part; sheet?.(); });
    mine.part = null;
    slicerCame(mine);
    stock();
  } catch (e) {
    mine.part = null;
    if (e.info && e instanceof Refused && ["not signed", "not newer"].includes(e.message)) mine.doubt = { why: e.message, info: e.info, file };
    else { mine.wrong = wrongWith(e); mine.lost = !!e.isLost; }
    if (getting === mine) sheet?.();
  }
}
let stocking = false;
/**
 * Gets what is not here yet before anybody needs it, while there is nothing else to do: for the
 * printer's card, or without one for this browser. Whatever goes wrong with that, nobody is told:
 * it is tried again when the app is opened, or when somebody needs it.
 */
async function stock() {
  if (stocking || !shop?.slicer || !SLICER_FROM.length) return;
  stocking = true;
  const quiet = async () => { while (document.hidden || typeof getting?.part === "number" || shop.stations.some((s) => !s.at.device && !["idle", "waiting", "stopped"].includes(s.live.state))) await pause(3000); };
  try {
    // First those that are here already.
    for (const what of new Set([...taken.keys(), "lists", "print", "cut", "mill", "step", "board"])) {
      const { is } = SLICERS[what];
      for (let tries = 0; tries < 3; tries += 1) {
        await quiet();
        await look();
        if (is()?.here || is()?.next?.coming) break;
        if (shop.card !== "in") { await bring(what, () => {}, false).catch((e) => { if (e.isLost) throw e; }); break; }
        try {
          if (!taken.has(what) && !await takeIn(what, await fetchSlicer(false, SLICERS[what]))) break;
          await hand(what, () => typeof getting?.part !== "number");
        } catch (e) {
          if (e.isLost) throw e;
          // Somebody else gave it another one meanwhile.
          if (!(e instanceof Refused) || e.message !== "order") break;
          await pause(2000);
        }
      }
    }
  } catch { /* Not now. */ } finally { stocking = false; }
}
/** One of the lists: the printers, or the filaments. */
let lists = null;
function listOf(name) {
  lists ||= (async () => {
    await bring("lists");
    const pieces = [];
    for await (const [, piece] of slicerPack("lists")) pieces.push(piece);
    // length[4] ‖ {"name": [length of each block..]..} ‖ blocks
    const all = joined(pieces), parts = {};
    let at = 4 + u32(all);
    for (const [part, sizes] of Object.entries(JSON.parse(new TextDecoder().decode(all.subarray(4, at))))) parts[part] = sizes.map((size) => all.subarray(at, at += size));
    return parts;
  })().catch((e) => { lists = null; throw e; });
  return lists.then(async (parts) => JSON.parse((await Promise.all(parts[name].map(unzipped))).join("")));
}
function chooseSlicer() {
  const input = document.createElement("input");
  input.type = "file"; input.id = "slicer-file"; input.hidden = true;
  input.onchange = (e) => { e.stopPropagation(); const file = input.files[0]; input.remove(); if (file) giveSlicer(async () => new Uint8Array(await file.arrayBuffer())); };
  document.getElementById("slicer-file")?.remove();
  document.body.append(input);
  input.click();
}

// ---- the slicer at work
//
// It is a page of its own, in a frame that reaches neither the network nor anything here but
// what is said through one port: docs/slicer.md. The frame stays when it is done with, as it
// takes a moment to unpack.

const FENCE = `<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval' blob:; worker-src blob:; style-src 'unsafe-inline'; img-src data: blob:; font-src data: blob:; connect-src data: blob:">`;
/** For its page, which is in English: what puts it into the language that the app is in (words.js). It needs to know nothing of that. */
async function inTongue() {
  if (!tongue) return "";
  const plainly = (text) => text.replaceAll("</script", "<\\/script"), as = (it) => JSON.stringify(it).replaceAll("<", "\\u003c");
  return `<script>${plainly(await slicerText("words.js"))}
{ const names = new Set(${as([...named()])}), add = (it) => { names.add(it); it = it.replace(/\\.[^.]+$/, ""); names.add(it.trim()).add(it.replace(/_+/g, " ").trim()); }, files = (some) => { for (const it of some ?? []) add(it.name); };
addEventListener("message", ({ source, data }) => { if (source === parent) data?.names?.forEach?.(add); });
addEventListener("change", (e) => files(e.target.files), true); addEventListener("drop", (e) => files(e.dataTransfer?.files), true);
document.documentElement.lang = "${tongue.code}"; globalThis.hsTongue = hsWords({ ...${as(tongue.says)}, names: () => new Set(names) }); hsTongue.watch(document); }</script>`;
}
const benches = { print: null, cut: null, mill: null, step: null, board: null }; // The frame, which slicer is in it, and what it is open for.
function newBench(what) {
  benches[what]?.element.remove();
  const { sha, name, interface: needs } = SLICERS[what].is(), element = document.createElement("iframe"), { port1: port, port2 } = new MessageChannel();
  const mine = benches[what] = { what, sha, name, tongue: tongue?.code, element, port, open: null, run: 0, sent: new Set(), spoilt: false };
  Object.assign(element, { id: SLICERS[what].id, className: "slicer", title: name, hidden: true });
  element.setAttribute("sandbox", "allow-scripts");
  port.onmessage = ({ data }) => hear(mine, data).catch(() => {});
  mine.ready = (async () => {
    const pieces = slicerPack(what);
    let front = new Uint8Array(0), all = 0;
    const until = async (size) => {
      while (front.length < size()) {
        const { done, value } = await pieces.next();
        if (done) throw new Error("Some of it is missing");
        all = value[0]; front = joined([front, value[1]]);
      }
    };
    // length[4] ‖ the page, by gzip ‖ what it goes on from, in its own way
    await until(() => 4);
    await until(() => 4 + u32(front));
    const end = 4 + u32(front);
    element.srcdoc = FENCE + await inTongue() + await unzipped(front.subarray(4, end));
    const loaded = new Promise((ok) => { element.onload = ok; });
    $("toast").before(element);
    await loaded;
    element.contentWindow.postMessage({ homeSecureSlicer: interfaceFor(needs) }, "*", [port2]);
    const hand = (bytes) => port.postMessage({ pack: bytes, size: all - end });
    hand(front.slice(end));
    (async () => { for await (const [, bytes] of pieces) hand(bytes); hand(null); })()
      .catch((e) => { mine.spoilt = true; port.postMessage({ failed: e.message }); });
  })();
  mine.ready.catch(() => { if (benches[what] === mine) benches[what] = null; element.remove(); });
  return mine;
}
// What a slicer hears of each machine, and in what words, is part of the interface.
const loadedWords = (m) => (m ? { kind: m.kind, colour: m.colour, called: colourName(m.colour) } : undefined);
const machines = (by) => shop.stations.map((s) => ({
  name: s.name, kind: s.kind, tools: s.tools, scale: s.scale, spindle: s.spindle, laser: s.laser, model: s.model, cura: s.cura, size: s.size, min: s.min, area: s.area, round: s.round, belt: s.belt, nozzle: s.nozzle, finest: s.finest, heat: s.heat, rests: s.rests || 0,
  idle: s.live.state === "idle", loaded: spotsOf(s).map((spot) => loadedWords(spot.loaded)).find(Boolean),
  places: s.spots?.map((spot) => ({ name: spot.name, loaded: loadedWords(spot.loaded) })), shares: !!s.spots && !s.heads,
  needle: has(s, "needle") ? { turns: !!s.turns, vacuum: !!s.things?.some((thing) => thing.is === "output_pin vacuum") } : undefined,
  // Which cameras it can find its way by.
  sees: has(s, "needle") || has(s, "mill") ? { up: !!knows(s.up), down: !!knows(s.down) } : undefined,
  // From its zero, if it knows where it is and has the tool that this is about in use.
  at: s.live.homed && s.live.uses === (has(s, "needle") ? "needle" : s.kind) ? s.live.pos.map((p, k) => p - s.live.zero[k]) : undefined,
  profile: /^(Laser|Mill|Boards)$/.test(by) ? s.sheets : profileBy(s.slicing)[0] === by ? profileBy(s.slicing)[1] : "",
}));
// Every slicer has its own way to say how a machine is sliced for, so its name is in front: that was Cura before there were others.
function profileBy(slicing = "") { const at = slicing.indexOf("\n"); return at < 0 ? ["Cura", slicing] : [slicing.slice(0, at), slicing.slice(at + 1)]; }
function tellBench() { for (const mine of Object.values(benches)) if (mine?.open) mine.port.postMessage({ machines: machines(mine.name) }); }
const benchFor = (what) => { const mine = benches[what]; return mine?.sha === SLICERS[what].is().sha && mine.tongue === tongue?.code && !mine.spoilt ? mine : newBench(what); };
async function openBench(what, open, more = {}, move = []) {
  close();
  const mine = benchFor(what);
  if (!mine.open) toast("One moment…");
  try { await mine.ready; } catch (e) { return toast(`The slicer could not be fetched: ${e.message}`); }
  $("toast").classList.remove("on");
  if (mine.open) { if (mine.open.ok) return toast("The slicer is at work on an assembly"); mine.port.postMessage(more, move); return; }
  mine.open = { ...open, heard: false }; mine.sent.clear();
  const run = ++mine.run;
  mine.element.hidden = false;
  if (tongue) mine.element.contentWindow.postMessage({ names: [...named(), ...(more.models ?? []).map((it) => it.name)] }, "*");
  mine.port.postMessage({ ...open, ...more, machines: machines(mine.name) }, move);
  mine.element.focus();
  // One that shows nothing cannot be left by its own button either.
  setTimeout(() => {
    if (mine.run !== run || !mine.open || mine.open.heard) return;
    leaveBench(mine); mine.element.remove(); benches[what] = null;
    toast(`${mine.name} does not answer`);
  }, 20000);
}
/**
 * Has a slicer make the G-code of many parts at once, without anybody seeing it unless it has to
 * ask something: docs/slicer.md, "Many parts at once". `doing(part)` hears how far it is.
 */
async function runJobs(what, { models, jobs }, doing = () => {}) {
  const to = jobs ? "jobs" : "read";
  const mine = benchFor(what);
  try { await mine.ready; } catch (e) { throw new Error(`The slicer could not be fetched: ${e.message}`); }
  if (mine.open) throw new Error("The slicer is at work on something else");
  return new Promise((ok, no) => {
    mine.open = { open: to, heard: false, made: null, ok, no, doing }; mine.sent.clear();
    const run = ++mine.run;
    mine.element.classList.add("quiet"); mine.element.hidden = false;
    mine.port.postMessage({ open: to, models, jobs, machines: machines(mine.name) });
    setTimeout(() => { if (mine.run === run && mine.open && !mine.open.heard) { stopJobs(what); no(new Error(`${mine.name} does not answer`)); } }, 20000);
  });
}
/** What is in STEP files, `[{ name, data }]`: for each its bodies, with a name and triangles. */
async function readStep(models) {
  toast("Reading the STEP file…");
  const { models: read, left } = await runJobs("step", { models });
  if (left.length) throw new Error(left.map(({ name, why }) => `${name}: ${why}`).join(" "));
  $("toast").classList.remove("on");
  return read;
}
/** Ends that, wherever it is: a slicer cannot be told, only taken away. */
function stopJobs(what) {
  const mine = benches[what];
  if (!mine?.open?.ok) return;
  const { no } = mine.open;
  leaveBench(mine); mine.element.remove(); benches[what] = null;
  no(new Error("Stopped"));
}
function leaveBench(mine) { mine.open = null; mine.run += 1; mine.element.hidden = true; mine.element.classList.remove("quiet"); }
async function hear(mine, m) {
  if (!mine.open) return;
  if (m.opened) mine.open.heard = true;
  if (mine.open.ok) {
    const { ok, no, made, doing } = mine.open;
    // One from before there were assemblies says nothing of what it can be opened for.
    if (m.opened && !m.can?.includes(mine.open.open)) { stopJobs(mine.what); return no(Object.assign(new Error(REFUSAL["old slicer"]), { isOld: true })); }
    if (typeof m.doing === "number") doing(Math.min(1, m.doing));
    if ("shown" in m) mine.element.classList.toggle("quiet", !m.shown);
    if (m.made) mine.open.made = m.made;
    if (m.closed) {
      const all = made && (made.models || made.parts.every((p) => p.files.length && p.files.every((id) => mine.sent.has(id))));
      leaveBench(mine);
      return all ? ok(made) : no(new Error(m.say || "It was left"));
    }
  }
  if (m.closed) { leaveBench(mine); if (m.say) toast(String(m.say).slice(0, 200)); return; }
  if (!m.ask) return;
  const run = mine.run, answer = (what) => { if (mine.run === run) mine.port.postMessage({ answer: m.ask, ...what }); };
  try { answer({ value: await serve(mine, m, () => mine.run === run) }); } catch (e) { answer({ error: e instanceof Refused ? REFUSAL[e.message] || e.message : e.message }); }
}
async function serve(mine, m, going) {
  const text = (v) => String(v ?? ""), known = (i) => { if (!shop.stations[i]) throw new Error("There is no such machine"); return i; };
  if (m.send) {
    const { name, data, machines: on = [] } = m.send;
    if (!(data instanceof Uint8Array)) throw new Error("That is not a file");
    try {
      const id = await putFile(text(name), data, (part) => mine.port.postMessage({ sent: m.ask, part }), going, on.map(known));
      if (going()) await ask("endFile", { file: id });
      mine.sent.add(id);
      return id;
    } catch (e) {
      if (e instanceof Refused && e.message === "no room") throw new Error(`There is no room for this on the device: it is ${(data.length / 1e6).toFixed(1)} MB. Thicker layers make it smaller.`);
      throw e;
    }
  }
  if (m.queue) {
    const parts = m.queue.parts.map((p) => {
      if (!p.files.every((id) => mine.sent.has(id))) throw new Error("There is no such file");
      return { name: text(p.name), copies: p.copies, files: p.files, wish: { kind: text(p.wish?.kind), colour: text(p.wish?.colour), byHand: p.wish?.byHand === true, station: p.wish?.machine == null ? null : known(p.wish.machine) } };
    });
    await putPackage({ name: text(m.queue.name), copies: m.queue.copies, parts });
    return look();
  }
  const machine = m.machine === undefined ? mine.open.machine : known(m.machine);
  if (typeof m.keep === "string" && machine !== undefined) {
    const { name, model, cura, slicing, sheets } = shop.stations[machine], settings = await ask("settings", { machine });
    // What each slicer knows of a machine is its own.
    await setUp({ machine, name, model, cura, slicing: slicingWith(mine.what !== "print" ? { slicing, sheets: m.keep } : { slicing: m.keep && `${mine.name}\n${m.keep}`, sheets }), settings });
    return look();
  }
  throw new Error("The app does not know what that is");
}

/** How models are sliced for one printer, whatever they are. */
function profile(i, what = "print") { if (hasSlicer(() => profile(i, what), what)) return openBench(what, { open: "profile", machine: i }); }
async function prepare(files, what = "print") {
  if (!hasSlicer(() => prepare(files, what), what)) return;
  let models = await Promise.all(files.map(async (f) => ({ name: f.name, data: new Uint8Array(await f.arrayBuffer()) })));
  if (what === "mill" && models.some((m) => /\.3mf$/i.test(m.name))) {
    const { asStl, threeMf } = await script("assembly.js", "hsAssembly");
    models = await Promise.all(models.map(async (m) => (/\.3mf$/i.test(m.name) ? { name: m.name.replace(/3mf$/i, "stl"), data: asStl(await threeMf(m.data)) } : m)));
  }
  return openBench(what, { open: "models" }, { models }, models.map((m) => m.data.buffer));
}
/** STEP files as models that everything here reads, all that is in one of them as one. */
async function converted(files, then) {
  if (!hasSlicer(() => converted(files, then).catch((e) => toast(e.message)), "step")) return;
  const { asStl } = await script("assembly.js", "hsAssembly"), read = await readStep(await Promise.all(files.map(async (f) => ({ name: f.name, data: new Uint8Array(await f.arrayBuffer()) }))));
  return then(read.map(({ name, bodies }) => new File([asStl(joinedUp(bodies))], name.replace(/step|stp$/i, "stl"))));
}
const joinedUp = (bodies) => { const all = new Float32Array(bodies.reduce((n, b) => n + b.triangles.length, 0)); let at = 0; for (const { triangles } of bodies) { all.set(triangles, at); at += triangles.length; } return all; };
let making = null; // Files that could be made in several ways, until somebody says how.
/** Has files made by the machines that can: `ways` has the slicer for each kind, and what to call it. If there are several a person says which. */
function makeWith(files, ways, none) {
  if (!files.length) return;
  if (!ways.length) return toast(none);
  // With one of them open they go there.
  const [what] = ways.find(([one]) => benches[one]?.open?.open === "models") || (ways.length === 1 ? ways[0] : []);
  if (what) return prepare(files, what);
  making = { files, ways };
  open(() => making && `${heading("How is it made?", "Cancel")}<p class="muted">${making.files.map((f) => esc(f.name)).join(", ")}</p><div class="actions" style="margin-top:1rem">${making.ways.map(([what, label], k) => `<button class="${k ? "side" : "main"}" data-act="make-with" data-what="${what}">${label}</button>`).join("")}</div>`);
}

let adding = null;
async function add(list) {
  let every = [...list].filter((f) => f.size > 0);
  // Slicers for Bambu Lab's printers pack their G-code.
  const packed = shop?.relays ? every.filter((f) => /\.gcode\.3mf$/i.test(f.name)) : [];
  if (packed.length) {
    const { plates } = await script("relay.js", "hsRelay");
    every = every.filter((f) => !packed.includes(f));
    for (const file of packed) try { every.push(...await plates(file)); } catch (error) { toast(`${file.name}: ${error.message}`); }
  }
  // PrusaSlicer writes its own kind, unless it is told not to.
  const binary = every.filter((f) => /\.bgcode$/i.test(f.name));
  if (binary.length) {
    const { toText } = await script("bgcode.js", "hsBgcode");
    every = every.filter((f) => !binary.includes(f));
    for (const file of binary) try { every.push(new File(await toText(new Uint8Array(await file.arrayBuffer())), file.name.replace(/\.bgcode$/i, ".gcode"))); } catch (error) { toast(`${file.name}: ${error.message}`); }
  }
  const makes = hasOne("mill") || hasOne("needle"), boards = [], kits = [];
  for (const f of every) {
    // An archive is an assembly if it says so, and else what a program for circuit boards has written.
    const packed = /\.(assembly|zip)$/i.test(f.name), kit = packed && (!makes || /assembly$/i.test(f.name) || new TextDecoder("latin1").decode(await f.arrayBuffer()).includes("assembly.json"));
    if (kit) kits.push(f); else if (packed || makes && (BOARD.test(f.name) || /\.txt$/i.test(f.name) && every.some((other) => BOARD.test(other.name)))) boards.push(f);
  }
  const all = every.filter((f) => !kits.includes(f) && !boards.includes(f));
  if (boards.length) await makeWith(boards, [["board"]]);
  if (kits.length) {
    try { await (await script("assembly.js", "hsAssembly")).open(kits[0]); if (kits.length > 1) toast("One assembly at a time: add the other afterwards"); } catch (error) { toast(`${kits[0].name}: ${error.message}`); }
  }
  const of = (kinds) => all.filter((f) => kinds.test(f.name)), models = of(/\.(stl|obj|3mf)$/i), steps = of(/\.(step|stp)$/i), drawings = of(/\.(svg|dxf)$/i);
  const shape = [hasOne("printer") && ["print", "Print it"], hasOne("mill") && ["mill", "Mill it"]].filter(Boolean), flat = [hasOne("laser") && ["cut", "With the laser"], hasOne("mill") && ["mill", "With the mill"]].filter(Boolean);
  const shapes = (some) => makeWith(some, shape, "There is neither a printer nor a mill here");
  if (models.length + steps.length && shop?.relays) toast("Slice it first, with the slicer for that printer, and add the sliced file");
  else if (models.length + steps.length && !shop?.slicer) toast("This device takes G-code, not models");
  else if (steps.length) await converted(steps, (more) => shapes([...models, ...more]));
  else shapes(models);
  await makeWith(drawings, flat, "A drawing is for a laser cutter or a mill, and there is none here");
  const files = all.filter((f) => ![...models, ...steps, ...drawings].includes(f));
  if (!files.length) return;
  adding ||= { files: [], copies: 1, together: true, name: "", sending: 0 };
  const fresh = files.map((file) => ({ file, name: plain(file.name), copies: 1, sent: 0, id: 0, needs: null, wrong: "" }));
  adding.files.push(...fresh);
  adding.name ||= common(adding.files.map((f) => f.name));
  open(addSheet);
  for (const item of fresh) {
    try {
      const buffer = new Uint8Array(await item.file.arrayBuffer());
      item.id = await putFile(item.file.name, buffer, (some) => { item.sent = some; sheet?.(); }, () => adding?.files.includes(item));
      if (!adding?.files.includes(item)) continue;
      item.needs = await ask("endFile", { file: item.id });
    } catch (e) { item.wrong = e instanceof Refused ? REFUSAL[e.message] || e.message : e.message; }
    sheet?.();
  }
}
// What file names have in common at the front, as a name for all of them.
function common(names) {
  let same = names[0];
  for (const name of names) while (!name.toLowerCase().startsWith(same.toLowerCase())) same = same.slice(0, -1);
  same = same.replace(/[\s\-–(]+$/, "").trim();
  return names.length === 1 ? names[0] : same.length > 2 ? same : "Assembly";
}
function addSheet() {
  if (!adding) return null;
  const { files, copies, together } = adding, good = files.filter((f) => !f.wrong), ready = good.length > 0 && good.every((f) => f.needs);
  const several = good.length > 1, total = good.reduce((n, f) => n + f.copies * (together || !several ? 1 : 1), 0) * (together && several ? copies : 1);
  const time = good.reduce((n, f) => n + (f.needs?.seconds || 0) * f.copies, 0) * (together && several ? copies : 1);
  return `<div class="top"><h3 class="big" style="margin:0">${several ? many(good.length, "file") : "Add to the queue"}</h3><button class="side" data-act="add-stop">Cancel</button></div>
    <div class="group">${files.map((f, k) => `<div class="row"><div class="grow"><p style="overflow-wrap:anywhere">${esc(f.name)}</p>${f.wrong ? `<p class="small danger">${esc(f.wrong)}</p>` : f.needs ? `<p class="muted small">${esc(needsLine(f.needs))}</p>` : `<div class="bar"><i style="width:${f.sent * 100}%"></i></div>`}</div>${f.wrong ? "" : stepper(f.copies, "file-copies", `data-k="${k}"`)}</div>`).join("")}</div>
    ${several ? `<div class="group"><div class="row"><div class="grow"><p>Parts of one thing</p><p class="muted small">Each one is finished before the next is begun</p></div><button class="side" role="switch" aria-checked="${together}" data-act="together">${together ? "Yes" : "No"}</button></div>
      ${together ? `<div class="row"><label class="grow"><span class="small muted">What is it?</span><input type="text" id="pack-name" value="${esc(adding.name)}" maxlength="60"></label></div><div class="row"><div class="grow">How many</div>${stepper(copies, "pack-copies")}</div>` : ""}</div>` : ""}
    <div class="actions"><label class="side" style="display:flex;align-items:center" tabindex="0">More files<input type="file" id="more-files" multiple accept="${GCODE}" hidden></label><button class="main" data-act="add-done" ${ready ? "" : "disabled"}>${ready ? `Make ${many(total, "part")}${time ? ` · ${duration(time)}` : ""}` : "Sending…"}</button></div>`;
}
// The same part sliced for different models of machine is one part that any of
// those machines can make.
function parts(files) {
  const found = new Map();
  for (const f of files) {
    const model = (f.needs.model || "").toLowerCase();
    const key = model ? f.name.toLowerCase().replaceAll(model, "").replace(/[\s\-]+/g, " ").trim() : `#${f.id}`;
    const same = found.get(key);
    if (same && !same.models.has(model)) { same.files.push(f.id); same.models.add(model); } else found.set(same ? `#${f.id}` : key, { name: f.name, copies: f.copies, files: [f.id], models: new Set([model]) });
  }
  return [...found.values()];
}
async function addDone() {
  const { files, copies, together } = adding, name = $("pack-name")?.value.trim() || adding.name;
  const all = parts(files.filter((f) => f.needs));
  const packs = together && all.length > 1 ? [{ name, copies, parts: all }] : all.map((p) => ({ name: p.name, copies: p.copies, parts: [{ ...p, copies: 1 }] }));
  adding = null; close();
  for (const pack of packs) await putPackage(pack);
  look();
}

// ------------------------------------------------------------- the rest

let toastTimer;
function toast(text, undo) {
  $("toast").innerHTML = `<span>${esc(said(text))}</span>${undo ? `<button>${said("Undo")}</button>` : ""}`;
  $("toast").classList.add("on");
  const button = $("toast").querySelector("button");
  if (button) button.onclick = () => { $("toast").classList.remove("on"); undo(); };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $("toast").classList.remove("on"), undo ? 6000 : 4000);
}

const command = (machine, what) => ask("command", { machine, ...what });
const filament = (machine, what) => ask("filament", { machine, ...what });
const change = (id, what) => ask("changePackage", { package: +id, ...what });
const changePart = (id, part, what) => ask("changePart", { package: +id, part: +part, ...what });
/** What somebody answers to what a macro asks. The line before may take a moment. */
async function answer(i, k) {
  const line = shop.stations[i].prompt?.buttons[k]?.does ?? "RESPOND TYPE=command MSG=action:prompt_end";
  for (let tries = 0; ; tries += 1) {
    try { await command(i, { say: line }); break; } catch (why) {
      if (why?.message !== "busy" || tries > 20) throw why;
      await new Promise((r) => setTimeout(r, 150));
    }
  }
  await look();
}
const ACTS = {
  answer: (d) => answer(+d.i, d.k),
  tongue: (d) => { if (!tongue && d.code) note("tongue-warned", warned = d.code); return choose(d.code); }, "tongue-warned": () => { warned = tongue.code; note("tongue-warned", warned); draw(); },
  tongues: () => { asksTongue = null; open(tonguesSheet); }, "tongue-set": (d) => setTongue(d.code),
  "tongue-pick": async (d) => { if (!d.code) return setTongue(""); asksTongue = await tongueOf(d.code); sheet?.(); },
  close: () => { if (sheet && adding) return; close(); }, leave: () => { if (sheet && adding) return; close(true); },
  farm: () => { farmView = { pick: null, text: "", rows: [], found: 0, looked: false }; open(farmSheet); return watchFarm(); },
  "farm-pick": (d) => pickFarm({ pick: d.pick }), "farm-more": () => moreFarm(),
  printer: (d) => { visit(farmView.rows[+d.k]); },
  "line-more": async (d) => { lineSize[+d.made ? "old" : "jobs"] += LINE_PAGE; line.rev = null; await look(); },
  top: async (d) => {
    const jobs = shop.line ? line.jobs : [], at = jobs.findIndex((j) => j.key === d.key);
    if (at < 0) {
      const place = shop.packages.findIndex((p) => p.id === +d.id);
      await change(d.id, { moveTo: 0 });
      toast(`${d.name} is next`, () => change(d.id, { moveTo: place }).then(look));
      return;
    }
    const after = jobs[at + 1];
    await changeJob(d.key, { first: {} });
    toast(`${d.name} is next`, () => changeJob(d.key, after ? { before: keyFrom(after.key) } : { last: {} }).then(look));
  },
  job: (d) => { dropping = null; open(() => jobSheet(d.key)); },
  "job-copies": (d) => { const { copies } = findJob(d.key); return counted(`job ${d.key}`, copies, (n) => Math.max(1, n + +d.by), (n) => changeJob(d.key, { copies: n })); },
  "job-hold": (d) => changeJob(d.key, { hold: !findJob(d.key).held }),
  // Twice, as it cannot be put back from here.
  "job-remove": async (d) => { if (dropping !== d.key) { dropping = d.key; sheet?.(); return; } const { name } = findJob(d.key); dropping = null; close(); await changeJob(d.key, { remove: {} }); toast(`${name} is removed`); },
  open: (d) => { leaving = null; open(() => stationSheet(+d.i)); },
  setup: async (d) => { close(); toast("One moment…"); await (await (shop.relays ? script("relay.js", "hsRelay") : script("setup.js", "hsSetup"))).open(d.i === undefined ? null : +d.i, d.at); $("toast").classList.remove("on"); },
  slicing: (d) => profile(+d.i), jig: (d) => profile(+d.i, "board"),
  "make-with": async (d) => { const { files } = making; making = null; close(); await prepare(files, d.what); },
  slicer: (d) => aboutSlicer(null, d.what), "slicer-get": () => getSlicer(), "slicer-new": () => giveSlicer(() => fetchSlicer(false)), "slicer-file": chooseSlicer,
  "slicer-anyway": () => { const { doubt } = getting; return giveSlicer(async () => doubt.file, true); }, "slicer-leave": () => { getting.doubt = null; sheet?.(); },
  unset: async (d) => { if (leaving !== +d.i) { leaving = +d.i; sheet?.(); return; } leaving = null; close(); await ask("takeAway", { machine: d.i }); await look(); },
  "go-on": (d) => command(d.i, { goOn: {} }), cool: (d) => command(d.i, { heat: { which: 1, to: 0 } }), trim: (d) => command(d.i, { trim: Number(d.by) }), touches: (d) => command(d.i, { touches: SHEET }),
  "give-up": (d) => { givingUp.add(keyOf(shop.stations[d.i])); draw(); }, keep: (d) => { givingUp.delete(keyOf(shop.stations[d.i])); draw(); },
  pause: (d) => command(d.i, { pause: {} }), resume: (d) => command(d.i, { resume: {} }),
  cancel: (d) => { close(); return command(d.i, { cancel: {} }); },
  stop: (d) => { close(); return command(d.i, { stop: {} }); }, "clear-stop": (d) => command(d.i, { clear: {} }),
  home: (d) => command(d.i, { home: d.axes }), here: (d) => command(d.i, { here: {} }), "let-go": (d) => command(d.i, { letGo: {} }), skip: (d) => command(d.i, { skip: {} }), align: (d) => command(d.i, { align: {} }),
  level: (d) => command(d.i, { level: {} }),
  macros: async (d) => (await script("macros.js", "hsMacros")).open(+d.i),
  "macro-open": (d) => hsMacros.toggle(+d.k), "macro-run": (d) => hsMacros.run(+d.k), say: () => hsMacros.say(),
  parts: (d) => open(() => partsSheet(+d.i)),
  part: (d) => { const { live, work } = shop.stations[d.i], name = [...seen.get(work.file).parts.keys()][d.k]; return command(d.i, { leaveOut: { name, out: !(live.leftOut || []).includes(objectOf(name)) } }); },
  advance: (d) => command(d.i, { advance: shop.stations[d.i].belt }),
  jog: (d) => { const [x, y, z] = d.by.split(",").map(Number); return command(d.i, { jog: { x: x * reach, y: y * reach, z: z * reach, speed: z ? 10 : 80 } }); },
  reach: () => { reach = { 0.1: 1, 1: 10, 10: 50, 50: 0.1 }[reach]; sheet?.(); },
  heat: (d) => { const field = $(`heat${d.which}`), to = Number(field.value || 0); field.blur(); field.value = ""; return command(d.i, { heat: { which: d.which, to } }); },
  thing: (d) => { const field = $(`thing${d.which}`), to = Number(field.value || 0); field.blur(); field.value = ""; return setThing(d.i, d.which, to); },
  "thing-by": (d) => { const { most } = shop.stations[d.i].things[d.which]; return counted(`thing ${d.i} ${d.which}`, shop.stations[d.i].live.things?.[d.which]?.[0] || 0, (now) => most * Math.min(1, Math.max(0, Math.round(10 * now / most + +d.by) / 10)), (to) => setThing(d.i, d.which, to)); },
  "thing-switch": (d) => setThing(d.i, d.which, shop.stations[d.i].live.things?.[d.which]?.[0] > 0 ? 0 : 1),
  "light-off": (d) => setThing(d.i, d.which, 0, 0, 0, 0),
  speed: (d) => counted(`speed ${d.i}`, shop.stations[d.i].live.speed, (now) => Math.min(2, Math.max(0.2, Math.round(now * 10 + +d.by) / 10)), (to) => command(d.i, { speed: to })),
  power: (d) => counted(`power ${d.i}`, shop.stations[d.i].live.power, (now) => Math.min(2, Math.max(0.1, Math.round(now * 20 + +d.by) / 20)), (to) => command(d.i, { power: to })),
  frame: (d) => command(d.i, { frame: {} }),
  // Twice, as it can be pressed from anywhere: the first says what the second is about.
  "laser-start": async (d) => {
    const file = +d.file;
    if (beside !== file) { beside = file; draw(); setTimeout(() => { if (beside === file) { beside = null; draw(); } }, 8000); return; }
    beside = null; await command(d.i, { isSetUp: {} });
  },
  zero: (d) => command(d.i, { zero: d.axes }).then(() => toast("The zero is set")),
  touch: (d) => { const plate = Number($("plate").value); $("plate").blur(); return command(d.i, { touchOff: plate }); },
  "setup-done": (d) => command(d.i, { isSetUp: {} }),
  clear: (d) => ask("clear", { machine: d.i, good: d.good }),
  rest: (d) => filament(d.i, { resting: !shop.stations[d.i].resting }),
  sight: (d) => openSight(+d.i, d.eye), "sight-is": pickSight, "sight-other": () => { choosing = true; leaveEye(); sheet?.(); }, "sight-keep": (d) => openSight(+d.i, d.eye), "sight-again": () => { again = true; touched = false; sheet?.(); },
  "sight-none": async (d) => { await tellSight(d, { none: {} }); leaveEye(); close(); }, "sight-touch": async (d) => { await tellSight(d, { touches: {} }); touched = true; },
  "sight-learn": async (d) => { await tellSight(d, { learn: lengthIn("dot") }); again = false; }, "sight-exact": (d) => tellSight(d, { exact: lengthIn("thick") }),
  eye: (d) => openEye(+d.i), "look-through": (d) => lookThrough(+d.i), films: (d) => filament(d.i, { films: !shop.stations[d.i].films }),
  recordings: () => { open(tapesSheet); return getTapes(); }, recording: (d) => { openTape(+d.id); },
  "recording-save": async (d) => {
    const { name } = tapes.find((t) => t.id === +d.id), of = d.what === "table" ? name : name.replace(/^raw_data/, "resonances");
    // A page of before the end of 2026 knows no tables.
    const old = (error) => { throw /picture/.test(error.message) ? new Refused("old page") : error; };
    const answer = await askPage({ picture: saving.tables[d.what], name: of === name && d.what !== "table" ? `resonances_${name}` : of, how: "save" }).catch(old);
    if (answer?.length) throw new Refused("old page");
  },
  "recording-forget": async (d) => { await askHere("forgetRecording", +d.id); saving = null; tapes = tapes.filter((t) => t.id !== +d.id); open(tapesSheet); },
  lapses: () => { open(lapsesSheet); return getLapses(); }, lapse: (d) => { openLapse(+d.id); },
  "lapse-save": async (d) => { const { machine, name } = lapses.find((l) => l.id === +d.id); const answer = await askPage({ picture: film.video, name: `${plain(name)} on ${machine}`, how: "save" }); if (answer?.length) throw new Refused("old page"); },
  "lapse-forget": async (d) => {
    if (dropping !== +d.id) { dropping = +d.id; sheet?.(); return; }
    const { device, there } = lapses.find((l) => l.id === +d.id);
    dropping = null;
    await (device ? askOther(device, "forgetLapse", there) : askHere("forgetLapse", +d.id));
    lapses = lapses.filter((l) => l.id !== +d.id); open(lapsesSheet);
  },
  "lapses-forget": async (d) => {
    if (dropping !== d.device) { dropping = d.device; sheet?.(); return; }
    dropping = null;
    await askHere("forgetLapsesOf", bytesOf(d.device));
    lapses = lapses.filter((l) => l.device !== d.device); open(lapsesSheet);
  },
  "lock-screen": (d) => askHere("lockScreen", +d.lock),
  guide: (d) => open(() => materialSheet(+d.i)),
  material: (d) => { scanned = null; keeps = false; into = +(d.spot || 0); const { loaded } = spotsOf(shop.stations[d.i])[into], m = loaded || shop.stations[d.i].live.due || choice; choice = { kind: m.kind, colour: m.colour, finish: m.finish || "", size: null, roll: null, wanted: loaded }; takesTag(+d.i); open(() => materialSheet(+d.i)); },
  label: putLabel, labels: () => { drawn = null; getRolls().catch(() => {}); open(labelSheet); },
  "label-size": (d) => ask("label", { width: d.w, height: d.h }),
  "label-other": async () => { const [w, h] = ["width", "height"].map((what) => Math.round(typedGrams(`label-${what}`) || 0)); if (!w || !h) return; if (![w, h].every((v) => v >= 10 && v <= 200)) return toast("Labels are from 10 to 200 mm"); document.activeElement?.blur?.(); await ask("label", { width: w, height: h }); },
  size: (d) => { choice.tag = null; const size = d.size === "other" ? "other" : +d.size; choice.size = choice.size === size ? null : size; sheet?.(); },
  "roll-pick": (d) => { choice.roll = findRoll(d); scanned = null; sheet?.(); }, "roll-none": () => { choice.roll = choice.tag = null; if ($("roll-id")) $("roll-id").value = ""; sheet?.(); },
  rolls: () => { rolls = []; getRolls().catch(() => {}); open(rollsSheet); }, roll: (d) => { forgettingRoll = false; open(() => rollSheet(d)); },
  "roll-left": async (d) => { const roll = findRoll(d), grams = typedGrams("roll-grams"); if (grams === null) return; await askRoll(roll, "rollLeft", { left: grams / roll.weight * 1000 }); toast("It is counted from there"); await getRolls(); open(rollsSheet); },
  "roll-forget": async (d) => { if (!forgettingRoll) { forgettingRoll = true; sheet?.(); return; } forgettingRoll = false; await askRoll(findRoll(d), "forgetRoll"); await getRolls(); open(rollsSheet); },
  "rests-own": (d) => filament(d.i, { bedRests: AS_PRINTED }),
  rests: (d) => { const field = $("rests"), to = Number(field.value || 0); if (!(to > 0)) return; field.blur(); return filament(d.i, { bedRests: to }).then(() => { field.value = ""; }); },
  "rests-off": (d) => filament(d.i, { bedRests: 0 }),
  parks: (d) => { const field = $("parks"), within = Number(field.value || 0); if (!(within > 0)) return; field.blur(); return filament(d.i, { parks: within }).then(() => { field.value = ""; }); },
  "parks-off": (d) => filament(d.i, { parks: 0 }),
  hand: (d) => filament(d.i, { byHand: d.hand }), go: (d) => filament(d.i, { go: {} }),
  swaps: (d) => filament(d.i, { swaps: !shop.stations[d.i].swaps }), anyway: (d) => filament(d.i, { startAnyway: {} }), "carry-on": (d) => filament(d.i, { carryOn: {} }),
  off: (d) => filament(d.i, { offSeen: d.empty }), "guide-keep": () => { keeps = true; sheet?.(); },
  finish: (d) => { choice.tag = null; choice.finish = d.finish; sheet?.(); },
  book: async (d) => { close(); await (await script("assembly.js", "hsAssembly")).build(+d.id, d.set === undefined ? undefined : +d.set); },
  set: (d) => { spoiling = null; open(() => setSheet(+d.id, +d.set)); },
  // Twice, as it means that something is made again.
  spoilt: async (d) => { const it = `${d.id} ${d.part} ${d.set}`; if (spoiling !== it) { spoiling = it; sheet?.(); return; } spoiling = null; await changePart(d.id, d.part, { oneMoreFor: +d.set }); toast("Another is made"); },
  "by-hand": (d) => { const { wish } = shop.packages.find((x) => x.id === +d.id).parts.find((x) => x.id === +d.part); return changePart(d.id, d.part, { wish: { ...sameWish(wish), byHand: true } }); },
  strand: (d) => { strand = +d.k; sheet?.(); },
  "wish-each": async (d) => {
    const part = shop.packages.find((x) => x.id === +d.id).parts.find((x) => x.id === +d.part), own = shop.files.find((f) => f.id === part.files[0]).needs.filaments;
    const each = own.map((m, k) => { const colour = k === strand ? d.colour : part.wish.each?.[k]?.colour; return colour && colour !== m.colour ? { kind: m.kind, colour } : {}; });
    await changePart(d.id, d.part, { wish: { ...sameWish(part.wish), each: each.some((m) => m.kind) ? each : [] } });
  },
  next: (d) => { into = 0; return filament(d.i, { next: {} }).then(async () => { await look(); open(() => materialSheet(+d.i)); }); },
  "may-ask": (d) => { const { wish } = shop.packages.find((x) => x.id === +d.id).parts.find((x) => x.id === +d.part); return changePart(d.id, d.part, { wish: { ...sameWish(wish), asLoaded: false } }); },
  tag: (d) => { scanned = null; Object.assign(choice, ofTag(+d.i)); sheet?.(); },
  kind: (d) => { choice.kind = d.kind; choice.tag = null; sheet?.(); }, colour: (d) => { choice.tag = null; choice.colour = choice.colour === d.colour ? "" : d.colour; sheet?.(); },
  load: (d) => { keeps = false; return putOn(d.i, "change"); }, loaded: (d) => { const done = putOn(d.i, "isLoaded"); close(); return done; }, unload: (d) => { const done = filament(d.i, { change: { spot: into } }); if (shop.stations[d.i].said) close(); return done; },
  "load-wanted": (d) => { scanned = null; keeps = false; const { material: wanted, spot } = shop.stations[d.i].wants; into = spot; choice = { ...wanted, size: null, roll: null, wanted }; takesTag(+d.i); open(() => materialSheet(+d.i)); },
  "guide-next": async (d) => { await filament(d.i, d.empty === undefined ? { done: {} } : { takenAway: d.empty }); keeps = false; await look(); },
  "guide-more": (d) => filament(d.i, { more: {} }), "guide-stop": (d) => { close(); return filament(d.i, { leaveIt: {} }); },
  package: (d) => open(() => packageSheet(+d.id)),
  copies: (d) => { const p = shop.packages.find((x) => x.id === +d.id); return counted(`package ${d.id}`, p.copies, (n) => Math.max(1, n + +d.by), (n) => change(p.id, { copies: n })); },
  "part-copies": (d) => { const p = shop.packages.find((x) => x.id === +d.id).parts.find((x) => x.id === +d.part); return counted(`part ${d.id} ${d.part}`, p.copies, (n) => Math.max(1, n + +d.by), (n) => changePart(d.id, p.id, { copies: n })); },
  // The page makes a link that shows this print and nothing else.
  "let-watch": async (d) => {
    const { name, key } = shop.packages.find((p) => p.id === +d.id);
    close();
    const done = await askPage({ give: { name: plain(name), thing: new TextEncoder().encode(key), may: ["printer.look", "device.camera"] } });
    if (!done) throw new Refused("old page");
  },
  first: (d) => { close(); return change(d.id, { moveTo: 0 }); },
  hold: (d) => change(d.id, { hold: !shop.packages.find((p) => p.id === +d.id).held }),
  remove: async (d) => { const { name } = shop.packages.find((p) => p.id === +d.id); close(); await change(d.id, { remove: {} }); toast(`${name} is removed`, () => change(d.id, { putBack: {} }).then(look)); },
  "forget-away": async () => { if (!forgetting) { forgetting = true; draw(); return; } forgetting = false; await ask("forgetAway"); await look(); },
  unlend: (d) => changePart(d.id, d.part, { notBeingMade: {} }),
  "take-back": (d) => changePart(d.id, d.part, { takeBack: {} }),
  share: async () => { await askPage({ share: true }); states.clear(); },
  retry: (d) => changePart(d.id, d.part, { goOn: {} }),
  wish: (d) => open(() => wishSheet(+d.id, +d.part)),
  "wish-set": async (d) => { const p = shop.packages.find((x) => x.id === +d.id).parts.find((x) => x.id === +d.part); await changePart(d.id, d.part, { wish: { ...sameWish(p.wish), any: [], near: 0, colour: d.colour } }); open(() => packageSheet(+d.id)); },
  "add-stop": () => { adding = null; close(); }, "add-done": addDone,
  together: () => { adding.together = !adding.together; sheet?.(); },
  "pack-copies": (d) => { adding.copies = Math.max(1, adding.copies + +d.by); sheet?.(); },
  "file-copies": (d) => { const f = adding.files[d.k]; f.copies = Math.max(1, f.copies + +d.by); sheet?.(); },
};
// What somebody asks for of a part, to send it back with something else about it.
const sameWish = ({ kind, colour, any, near, asLoaded, each, byHand, device, station }) => ({ kind, colour, any, near, asLoaded, each, byHand, machine: device ? { device: bytesOf(device), number: station } : undefined });
// A tap on + or − counts from the one before, which the device may not have told of yet.
const asked = new Map(); // What was counted, up to where, and when.
async function counted(what, now, next, request) {
  const last = asked.get(what), to = next(last && Date.now() - last.at < 3000 ? last.to : now);
  asked.set(what, { to, at: Date.now() });
  try { return await request(to); } catch (e) { asked.delete(what); throw e; }
}
const LOCAL = new Set(["tag", "let-watch", "strand", "farm", "farm-pick", "farm-more", "printer", "line-more", "job", "leave", "eye", "sight", "sight-is", "sight-again", "sight-other", "sight-keep", "look-through", "lapses", "lapse", "lapse-save", "recordings", "recording", "recording-save", "setup", "slicing", "jig", "make-with", "slicer", "slicer-get", "slicer-new", "slicer-file", "slicer-anyway", "slicer-leave", "scan-forget", "close", "open", "reach", "guide", "material", "load-wanted", "size", "rolls", "roll", "labels", "roll-pick", "roll-none", "guide-keep", "kind", "colour", "finish", "package", "set", "book", "wish", "add-stop", "together", "pack-copies", "file-copies"]);

document.addEventListener("click", async (e) => {
  const button = e.target.closest("[data-act]");
  if (!button || button.disabled) return;
  const { act } = button.dataset;
  try {
    await ACTS[act]({ ...button.dataset });
    if (!LOCAL.has(act)) await look();
  } catch (error) {
    toast(error instanceof Refused ? REFUSAL[error.message] || `The machine says: ${error.message}` : `Could not reach the device: ${error.message}`);
  }
});
document.addEventListener("input", (e) => {
  if (e.target.id === "farm-text") { const text = e.target.value.trim(); clearTimeout(typed); typed = setTimeout(() => pickFarm({ text }), 300); }
  if (e.target.id === "roll-id") { const [only, more] = rolls.filter((r) => !r.on && r.id === e.target.value.trim().toUpperCase()); if (only && !more) { choice.roll = only; scanned = null; e.target.blur(); } else choice.roll = null; sheet?.(); } if (e.target.id === "pack-name" && adding) adding.name = e.target.value; });
document.addEventListener("change", (e) => { if (e.target.dataset.light) { const { light, i } = e.target.dataset; setThing(i, light, ...[1, 3, 5].map((at) => parseInt(e.target.value.slice(at, at + 2), 16) / 255)).catch((error) => toast(`Could not reach the device: ${error.message}`)); } else if (e.target.id === "scan") { const [photo] = e.target.files; if (photo) scan(photo); } else if (e.target.type === "file") { add(e.target.files); e.target.value = ""; } });
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") ACTS.close();
  if (e.key === "Enter" && e.target.id === "say") hsMacros.say();
  if ((e.key === "Enter" || e.key === " ") && e.target.matches("label[tabindex]")) { e.preventDefault(); e.target.querySelector("input").click(); }
});
for (const [name, on] of [["dragover", true], ["dragleave", false], ["drop", false]]) {
  document.addEventListener(name, (e) => { e.preventDefault(); if (!may("printer.add")) return; document.body.classList.toggle("dropping", on); if (name === "drop") add(e.dataTransfer.files); });
}
look();
