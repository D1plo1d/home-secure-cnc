// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Undoes deflate at once. The app's own script is packed inside of its page, as that is more
// than half of it, and a chip's flash is small. What browsers have built in for that only gives
// it later, when the page around the app has already said what it says when the app is there.

/** @param {string} text what was packed, in base64 @param {number} size of it all @returns {string} */
function unpack(text, size) {
  const from = Uint8Array.from(atob(text), (c) => c.charCodeAt(0)), out = new Uint8Array(size);
  let at = 0, to = 0, held = 0, have = 0;
  const bits = (n) => {
    while (have < n) { held |= from[at++] << have; have += 8; }
    const got = held & ((1 << n) - 1);
    held >>>= n;
    have -= n;
    return got;
  };
  // How many codes there are of each length, and what they stand for in their order.
  const codes = (lengths) => {
    const many = new Uint16Array(16), next = new Uint16Array(16), is = [];
    for (const n of lengths) if (n) many[n]++;
    for (let n = 1; n < 16; n++) next[n] = next[n - 1] + many[n - 1];
    lengths.forEach((n, what) => { if (n) is[next[n]++] = what; });
    return { many, is };
  };
  const read = ({ many, is }) => {
    for (let n = 1, code = 0, first = 0, before = 0; n < 16; n++) {
      code |= bits(1);
      if (code - many[n] < first) return is[before + code - first];
      before += many[n];
      first = (first + many[n]) << 1;
      code <<= 1;
    }
    throw new Error("The app is not whole");
  };
  const ORDER = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
  for (let last = 0; !last;) {
    last = bits(1);
    const kind = bits(2);
    if (kind === 0) {
      held = have = 0;
      const n = from[at] | (from[at + 1] << 8);
      out.set(from.subarray(at + 4, at + 4 + n), to);
      at += 4 + n;
      to += n;
      continue;
    }
    let literal, distance;
    if (kind === 1) {
      literal = codes(Array.from({ length: 288 }, (_, i) => (i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8)));
      distance = codes(Array(30).fill(5));
    } else {
      const literals = bits(5) + 257, distances = bits(5) + 1, few = Array(19).fill(0), all = [];
      for (let i = 0, n = bits(4) + 4; i < n; i++) few[ORDER[i]] = bits(3);
      const code = codes(few);
      while (all.length < literals + distances) {
        const n = read(code);
        if (n < 16) all.push(n);
        else all.push(...Array(n === 16 ? 3 + bits(2) : n === 17 ? 3 + bits(3) : 11 + bits(7)).fill(n === 16 ? all.at(-1) : 0));
      }
      literal = codes(all.slice(0, literals));
      distance = codes(all.slice(literals));
    }
    for (let n; (n = read(literal)) !== 256;) {
      if (n < 256) { out[to++] = n; continue; }
      // Lengths and distances are said by how large they are, and then bits for the rest.
      const grows = n < 265 || n === 285 ? 0 : (n - 261) >> 2;
      let long = n === 285 ? 258 : n < 265 ? n - 254 : 3 + ((4 + ((n - 265) & 3)) << grows);
      long += bits(grows);
      const d = read(distance), more = d < 4 ? 0 : (d - 2) >> 1;
      let back = d < 4 ? d + 1 : 1 + ((2 + (d & 1)) << more);
      back += bits(more);
      while (long--) { out[to] = out[to - back]; to++; }
    }
  }
  if (to !== size) throw new Error("The app is not whole");
  return new TextDecoder().decode(out);
}
