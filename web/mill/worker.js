// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The mill's engine (crates/hs-mill) in a worker of its own. It is called as the other slicers'
// workers are: `{ id, name, args }`, and `{ id, value }` or `{ id, error }` comes back. While it
// works something out it says how far it is, as `{ said }`.

let wasm = null, told = 0;
/** Has the engine do one thing: bytes in, bytes out. */
function run(op, bytes) {
  const at = wasm.hs_input(bytes.length);
  new Uint8Array(wasm.memory.buffer).set(bytes, at);
  const size = wasm.hs_call(op);
  if (size < 0) return null;
  return new Uint8Array(wasm.memory.buffer).slice(wasm.hs_output(), wasm.hs_output() + size);
}
// Every machine that has a browser has the lowest byte first.
function numbers(op, list, why = "The mill's slicer cannot do that.") {
  const out = run(op, new Uint8Array((list instanceof Float64Array ? list : Float64Array.from(list)).buffer));
  if (!out) throw new Error(why);
  return new Float64Array(out.buffer);
}
const KINDS = { flat: 0, ball: 1, vee: 2 }, DOES = { cut: 0, pocket: 1, mark: 2 };

const CALLS = {
  load: async ({ module }) => { wasm = (await WebAssembly.instantiate(module, { env: { hs_said: (part) => { if (part >= told + 0.01 || part < told) { told = part; postMessage({ said: part }); } } } })).exports; },
  /** The stock: how large, how far below it a cut goes that goes through, how far above it a tool travels, how much is left at walls at first, and what parts hang on: `{ high, wide, apart }` or nothing. */
  printer: ({ size, under, safe, spare, bridges }) => { numbers(1, [...size, under, safe, spare, bridges?.high || 0, bridges?.wide || 0, bridges?.apart || 0], "The stock is of a size that cannot be."); },
  /** A model: nine numbers for each triangle. Or a drawing: `[{ does, deep, evenodd, lines: [{ points, closed }] }]`. */
  add({ triangles, shapes }) {
    if (triangles) { const out = new Float64Array(1 + triangles.length); out[0] = triangles.length / 9; out.set(triangles, 1); return { id: numbers(2, out)[0] }; }
    const out = [shapes.length];
    for (const { does, deep, evenodd, lines } of shapes) {
      out.push(DOES[does], deep || 0, +!!evenodd, lines.length);
      for (const { points, closed } of lines) { out.push(+!!closed, points.length); for (const p of points) out.push(p[0], p[1]); }
    }
    return { id: numbers(8, out)[0] };
  },
  remove: (id) => { numbers(3, [id]); },
  /** The tools, in any order: `{ kind, width, depth, over, fine, feed, plunge, turns, reach, angle }`, in mm, mm a minute and turns a minute. */
  changes: (tools) => { numbers(4, [tools.length, ...tools.flatMap((t) => [KINDS[t.kind], t.width, t.depth, t.over, t.fine, t.feed, t.plunge, t.turns, t.reach, t.angle])], "A tool has a number that cannot be."); },
  /** Where everything lies: `[id, [a turn of 9, X, Y, Z]]` each, as Cura has it, with the bottom of the stock at 0. */
  slice(placed) {
    told = 0;
    const [time, missed, hidden, x0, y0, z0, x1, y1, z1, ...deep] = numbers(5, [placed.length, ...placed.flatMap(([id, t]) => [id, ...t])], "There is nothing here that these tools can cut.");
    return { time, missed, hidden, low: [x0, y0, z0], high: [x1, y1, z1], deep };
  },
  gcode({ name, sheet = "" }) { const out = run(7, new TextEncoder().encode(`${name.replace(/\n/g, " ")}\n${sheet}`)); if (!out) throw new Error("There is nothing to write down yet."); return out; },
  /** Lays pieces of these sizes out: on which sheet each lies, where, and whether it is turned; or null. */
  nest({ room, gap, pieces }) {
    const out = numbers(6, [...room, gap, pieces.length, ...pieces.flat()]);
    return pieces.map((_, k) => { const [sheet, x, y, turned] = out.subarray(4 * k, 4 * k + 4); return sheet < 0 ? null : { sheet, x, y, turned: turned === 1 }; });
  },
  /** What comes out, seen from above: how high it is at each place, and how high it should be. */
  look() { const [x, y, step, nx, ny, ...rest] = numbers(9, []); return { x, y, step, nx, ny, left: Float32Array.from({ length: nx * ny }, (_, k) => rest[2 * k]), goal: Float32Array.from({ length: nx * ny }, (_, k) => rest[2 * k + 1]) }; },
};
onmessage = async ({ data: { id, name, args } }) => {
  try { postMessage({ id, value: await CALLS[name](args) }); } catch (e) { postMessage({ id, error: e instanceof WebAssembly.RuntimeError ? "The mill's slicer gave up on this." : e.message, crash: e instanceof WebAssembly.RuntimeError }); }
};
