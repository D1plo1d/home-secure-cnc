// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The engine for circuit boards (crates/hs-board) in a worker of its own. It is called as the
// other slicers' workers are: `{ id, name, args }`, and `{ id, value }` or `{ id, error }` comes back.
// While it works something out it says how far it is, as `{ said }`. What goes in and comes out in
// numbers is written down in `crates/hs-board/src/engine.rs`.

let wasm = null, told = 0;
const words = new TextDecoder(), asBytes = (text) => new TextEncoder().encode(text);
/** Has the engine do one thing: bytes in, bytes out. */
function run(op, bytes) {
  const at = wasm.hs_input(bytes.length);
  new Uint8Array(wasm.memory.buffer).set(bytes, at);
  const size = wasm.hs_call(op), from = wasm.hs_output(), out = new Uint8Array(wasm.memory.buffer).slice(from, from + (size < 0 ? -1 - size : size));
  if (size < 0) throw new Error(words.decode(out));
  return out;
}
// Every machine that has a browser has the lowest byte first.
const packed = (list) => new Uint8Array(Float64Array.from(list, Number).buffer);
const numbers = (bytes, from = 0, count = (bytes.length - from) >> 3) => [...new Float64Array(bytes.slice(from, from + 8 * count).buffer)];
const WHAT = ["", "front", "back", "edge", "holes", "holes", "inner", "other"];
const cutter = (t) => (t ? [1, +(t.kind === "vee"), t.width, t.angle || 60, t.depth, t.feed, t.plunge, t.turns, t.reach] : [0]);

const CALLS = {
  load: async ({ module }) => { wasm = (await WebAssembly.instantiate(module, { env: { hs_said: (part) => { if (part >= told + 0.01 || part < told) { told = part; postMessage({ said: part }); } } } })).exports; },
  /** A Gerber or a drill file: what it says it is, how large it is, and its holes. */
  read(bytes) {
    const [id, kind, what, x0, y0, x1, y1, ex0, ey0, ex1, ey1, things, ...rest] = numbers(run(1, bytes)), holes = [];
    for (let k = 0; k < rest.length; k += 5) holes.push({ from: [rest[k], rest[k + 1]], to: [rest[k + 2], rest[k + 3]], wide: rest[k + 4] });
    return { id, drill: kind === 1, what: WHAT[what], low: [x0, y0], high: [x1, y1], middle: [[ex0, ey0], [ex1, ey1]], things, holes };
  },
  remove: (id) => { run(2, packed([id])); },
  /** What a file draws: `{ low, step, nx, ny, dots }`, or nothing. */
  seen({ id, most }) {
    const out = run(7, packed([id, most]));
    if (!out.length) return null;
    const [x, y, step, nx, ny] = numbers(out, 0, 5);
    return { low: [x, y], step, nx, ny, dots: out.subarray(40) };
  },
  /** How a mill makes a board: `front`, `back`, `edge` and `holes` are the numbers of files. */
  mill({ front = 0, back = 0, edge = 0, holes, how, bridges, pins, feels, copper, cutter: cuts, drills }) {
    told = 0;
    const out = numbers(run(3, packed([
      front, back, edge, holes.length, ...holes, how.thick, how.under, how.safe, how.near, ...how.copies,
      ...(bridges ? [bridges.high, bridges.wide, bridges.apart] : [0, 0, 0]), ...(pins ? [pins.width, pins.deep, pins.seen] : [0, 0, 0]), ...(feels || [0, 0]),
      ...cutter(copper), ...(copper ? [copper.wide, copper.over] : []), ...cutter(cuts),
      drills.length, ...drills.flatMap((d) => [d.width, d.depth, d.plunge, d.turns, d.reach]),
    ]))).values();
    const next = () => out.next().value, some = (make) => Array.from({ length: next() }, make);
    return {
      time: next(), stock: [next(), next()], board: [next(), next()], narrow: next() === 1,
      work: some(() => ({ turned: next() === 1, deep: next(), reach: next() })), left: some(() => ({ wide: next(), count: next() })),
      joined: some(() => ({ side: next(), at: [next(), next()] })),
    };
  },
  gcode: ({ name, sheet = "" }) => run(4, asBytes(`${name.replace(/\n/g, " ")}\n${sheet}`)),
  /** How a side looks: `{ step, nx, ny, dots }`, or nothing. */
  look(side) {
    const out = run(5, packed([side]));
    if (!out.length) return null;
    const [step, nx, ny] = numbers(out, 0, 3);
    return { step, nx, ny, dots: out.subarray(24) };
  },
  /** Where a needle takes parts from, and where it puts them. */
  put({ name, sorts, tapes, bases, parts, jig }) {
    const text = asBytes([name, ...sorts.map((s) => s.name)].map((one) => one.replace(/[\n\0]/g, " ")).join("\n")), long = Math.ceil(text.length / 8);
    const rest = packed([
      jig.turns, jig.switched, jig.safe, jig.fast, jig.slow, jig.accel, jig.hold, jig.settle, jig.press, jig.shows, jig.up, jig.down, ...(jig.waste ? [1, ...jig.waste] : [0]),
      sorts.length, ...sorts.flatMap((s) => [s.thick, s.even]),
      tapes.length, ...tapes.flatMap((t) => [t.sort, ...t.at, t.way, t.apart, t.lies, t.count, ...(t.hole ? [1, ...t.hole] : [0])]),
      bases.length, ...bases.flatMap((b) => [...b.at, b.turn, b.marks.length, ...b.marks.flat()]),
      parts.length, ...parts.flatMap((p) => [p.sort, ...p.at, p.turn]),
    ]);
    const input = new Uint8Array(8 + 8 * long + rest.length);
    input.set(packed([long])); input.set(text, 8); input.set(rest, 8 + 8 * long);
    const out = run(6, input), [count] = numbers(out, 0, 1), [time, made, x0, y0, x1, y1, ...more] = numbers(out, 8, count), left = [];
    for (let k = tapes.length; k < more.length; k += 3) left.push({ base: more[k], part: more[k + 1], why: ["none", "empty", "turned"][more[k + 2]] });
    return { time, made, low: [x0, y0], high: [x1, y1], used: more.slice(0, tapes.length), left, gcode: out.slice(8 + 8 * count) };
  },
};
onmessage = async ({ data: { id, name, args } }) => {
  try { postMessage({ id, value: await CALLS[name](args) }); } catch (e) { const crash = e instanceof WebAssembly.RuntimeError; postMessage({ id, error: crash ? "It gave up on this board." : e.message, crash }); }
};
