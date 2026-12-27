// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The laser's engine (crates/hs-cut) in a worker of its own. It is called as Cura's worker is
// (web/slicer/prepare.js): `{ id, name, args }`, and `{ id, value }` or `{ id, error }` comes
// back. The names are the same where the two do the same.

let wasm = null;
/** Has the engine do one thing: bytes in, bytes out. */
function run(op, bytes) {
  const at = wasm.hs_input(bytes.length);
  new Uint8Array(wasm.memory.buffer).set(bytes, at);
  const size = wasm.hs_call(op);
  if (size < 0) throw new Error("The laser's slicer cannot do that.");
  return new Uint8Array(wasm.memory.buffer).slice(wasm.hs_output(), wasm.hs_output() + size);
}
// Every machine that has a browser has the lowest byte first.
const numbers = (op, list) => new Float64Array(run(op, new Uint8Array(Float64Array.from(list).buffer)).buffer);
const DOES = { cut: 0, mark: 1, area: 2 };

const CALLS = {
  load: async ({ module }) => { wasm = (await WebAssembly.instantiate(module)).exports; },
  /** Which `S` is full power. */
  printer: ({ scale }) => { numbers(1, [scale]); },
  /** A drawing: a list of `{ does, evenodd, lines: [{ points, closed }] }`. */
  add({ shapes }) {
    const out = [shapes.length];
    for (const { does, evenodd, lines } of shapes) {
      out.push(DOES[does], +!!evenodd, lines.length);
      for (const { points, closed } of lines) { out.push(+!!closed, points.length); for (const p of points) out.push(p[0], p[1]); }
    }
    return { id: numbers(2, out)[0] };
  },
  remove: (id) => { numbers(3, [id]); },
  /** Power in %, speed in mm/s, and how often, or for an area how far apart in mm; and how wide a cut is. */
  changes: ({ cut, mark, area, kerf }) => { numbers(4, [...cut, ...mark, ...area, kerf]); },
  /** Where everything lies: `[id, [a turn of 9, X, Y, Z]]` each, as Cura has it. */
  slice(placed) {
    const [time, ...room] = numbers(5, [placed.length, ...placed.flatMap(([id, t]) => [id, t[0], t[1], t[3], t[4], t[9], t[10]])]);
    return { time, room };
  },
  gcode: ({ name, sheet = "" }) => run(7, new TextEncoder().encode(`${name.replace(/\n/g, " ")}\n${sheet}`)),
  /** Lays pieces of these sizes out: on which sheet each lies, where, and whether it is turned; or null. */
  nest({ room, gap, pieces }) {
    const out = numbers(6, [...room, gap, pieces.length, ...pieces.flat()]);
    return pieces.map((_, k) => { const [sheet, x, y, turned] = out.subarray(4 * k, 4 * k + 4); return sheet < 0 ? null : { sheet, x, y, turned: turned === 1 }; });
  },
};
onmessage = async ({ data: { id, name, args } }) => {
  try { postMessage({ id, value: await CALLS[name](args) }); } catch (e) { postMessage({ id, error: e.message, crash: e instanceof WebAssembly.RuntimeError }); }
};
