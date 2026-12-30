// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What goes by the height, for `prepare.js`: layers that are not all as thick as each other, and pauses.

/**
 * How thick PrusaSlicer, Bambu Studio and OrcaSlicer make an object's layers where somebody has given ranges of its height a
 * thickness of their own: as the profile that they keep for others, `[height, thickness, …]`.
 */
function bandsOf(ranges, first, usual) {
  const out = [0, first, first, first];
  let z = first;
  const step = (to, h) => { if (to > z + 1e-6) { out.push(z, h, to, h); z = to; } };
  for (const { from, to, layer } of [...ranges].sort((a, b) => a.from - b.from || a.to - b.to)) { step(from, usual); step(to, layer); }
  // It goes on as usual above them.
  out.push(z, usual, 1e6, usual);
  return out;
}
/** How thick a profile has it at a height. */
function thickAt(profile, z) {
  let i = 0;
  while (i + 2 < profile.length && z >= profile[i + 2]) i += 2;
  const [z1, h1, z2, h2] = profile.slice(i, i + 4);
  return z2 === undefined || z2 === z1 ? h1 : h1 + (h2 - h1) * (z - z1) / (z2 - z1);
}
/** From how thin to how thick a profile is, for somebody to read. */
function spanOfLayers(profile) {
  const all = profile.filter((_, i) => i % 2), [low, high] = [Math.min(...all), Math.max(...all)].map((v) => Math.round(v * 100) / 100);
  return low === high ? `${low} mm` : `${low} to ${high} mm`;
}
/**
 * The layers after the first, from below, as those programs lay them: each as thick as the profile says at its beginning.
 * `thick(z)`: how thick it is to be there, `first`: how thick the first is, `top`: where the highest ends. In whole
 * thousandths of a millimetre, as the slicer counts.
 */
function layersBy(thick, first, top, least = 0.07) {
  const out = [];
  let z = first;
  while (out.length < 1e5) {
    if (z + least / 2 >= top) break;
    const h = thick(z + least / 2);
    if (!(h > 0) || z + h / 2 >= top) break;
    out.push(Math.round((z + h) * 1000) / 1000 - Math.round(z * 1000) / 1000);
    z += h;
  }
  return out;
}

/**
 * Where each layer of a model begins in its G-code, and what it reaches: `{ at, top, bottom, time }`, without those of a raft.
 * `time` is how many seconds of printing are done before it.
 */
function layersIn(gcode) {
  const out = [], word = (from, to) => { let v = ""; for (let i = from; i < to && gcode[i] > 32; i += 1) v += String.fromCharCode(gcode[i]); return Number(v); };
  const begins = (from, text) => { for (let i = 0; i < text.length; i += 1) if (gcode[from + i] !== text.charCodeAt(i)) return false; return true; };
  let [z, e, time, open] = [0, 0, 0, null];
  for (let from = 0; from < gcode.length;) {
    let to = gcode.indexOf(10, from);
    if (to < 0) to = gcode.length;
    if (gcode[from] === 59) {
      if (begins(from, ";LAYER:")) { const n = word(from + 7, to); open = n >= 0 ? { at: from, top: null, time } : null; if (open) out.push(open); }
      else if (begins(from, ";TIME_ELAPSED:")) time = word(from + 14, to);
    } else if (gcode[from] === 71 && gcode[from + 1] === 57 && gcode[from + 2] === 50) { // G92
      for (let i = from + 3; i < to; i += 1) if (gcode[i] === 69) e = word(i + 1, to);
    } else if (gcode[from] === 71 && gcode[from + 2] === 32 && (gcode[from + 1] === 48 || gcode[from + 1] === 49)) {
      let [moves, next] = [false, null];
      for (let i = from + 3; i < to && gcode[i] !== 59; i += 1) if (gcode[i - 1] === 32) {
        if (gcode[i] === 90) z = word(i + 1, to); else if (gcode[i] === 69) next = word(i + 1, to); else if (gcode[i] === 88 || gcode[i] === 89) moves = true;
      }
      if (next !== null) { if (open && open.top === null && moves && next > e) open.top = z; e = next; }
    }
    from = to + 1;
  }
  const real = out.filter((l) => l.top !== null);
  real.forEach((l, i) => { l.bottom = i ? real[i - 1].top : NaN; });
  return real;
}
/** The first layer that lies on something so high, or -1: one that begins there, or the one that has it in its lower half. */
const layerOver = (layers, z) => layers.findIndex((l, i) => i > 0 && (l.bottom + l.top) / 2 > z + 1e-4);
/** What somebody is told, in letters that no machine takes for something else. */
const noteOf = (text) => (text ?? "").replace(/\\n/g, " ").replace(/[^\p{L}\p{N}\p{P}\p{Zs}+=°€$£]/gu, " ").replace(/[;%*]/g, ",").replace(/\s+/g, " ").trim().slice(0, 80);
/** G-code that waits for somebody before some of its layers. `pauses`: `[{ layer, note }]`. */
function woven(gcode, layers, pauses) {
  const by = new Map();
  for (const { layer, note } of pauses) if (layers[layer]) by.set(layer, [...by.get(layer) ?? [], noteOf(note)].filter(Boolean));
  if (!by.size) return gcode;
  const pieces = [], coder = new TextEncoder();
  let from = 0;
  for (const layer of [...by.keys()].sort((a, b) => a - b)) {
    const { at } = layers[layer], note = [...new Set(by.get(layer))].join(". ");
    pieces.push(gcode.subarray(from, at), coder.encode(note ? `;PAUSE_BEFORE_LAYER\nM117 ${note}\nPAUSE\nM117\n` : ";PAUSE_BEFORE_LAYER\nM117\nPAUSE\n"));
    from = at;
  }
  pieces.push(gcode.subarray(from));
  const out = new Uint8Array(pieces.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of pieces) { out.set(p, at); at += p.length; }
  return out;
}
