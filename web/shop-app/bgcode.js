// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Turns Prusa's binary G-code (.bgcode) into the text that everything else here reads. That is
// how PrusaSlicer writes files unless it is told not to. After
// https://github.com/prusa3d/libbgcode/blob/main/doc/specifications.md, and with the same
// outcome as Prusa's own `bgcode`. Pictures and what the slicer was set to stay in it.
//
// Fetched from the device when somebody adds such a file; it needs nothing of app.js.

globalThis.hsBgcode = (() => {
  "use strict";

  const LARGEST = 1e9; // Bytes, unpacked. More is no print.
  const bad = () => { throw new Error("This .bgcode file is damaged, or newer than this app"); };

  /** What grows. */
  function sink(size) {
    let all = new Uint8Array(Math.max(1024, size)), used = 0;
    return {
      put(byte) {
        if (used === all.length) { if (used > LARGEST) bad(); const more = new Uint8Array(2 * used); more.set(all); all = more; }
        all[used] = byte; used += 1;
      },
      last: () => (used ? all[used - 1] : 10),
      get: () => all.subarray(0, used),
    };
  }

  /** https://github.com/atomicobject/heatshrink with so many bits for how far back, and 4 for how much. */
  function heatshrink(from, size, window) {
    const out = new Uint8Array(size);
    let at = 0, held = 0, have = 0, to = 0;
    const bits = (n) => {
      while (have < n) { if (at >= from.length) bad(); held = (held << 8 | from[at]) & 0xffffff; at += 1; have += 8; }
      have -= n;
      return held >> have & (1 << n) - 1;
    };
    while (to < size) {
      if (bits(1)) { out[to] = bits(8); to += 1; continue; }
      const back = bits(window) + 1, count = bits(4) + 1;
      // What is before the beginning is nothing.
      for (let i = 0; i < count && to < size; i += 1, to += 1) out[to] = to >= back ? out[to - back] : 0;
    }
    return out;
  }

  const FEW = [..."0123456789. \nGX"].map((c) => c.charCodeAt(0)), OF_G = new Set([..."XYZEFIJRSGPWHCA"].map((c) => c.charCodeAt(0)));
  /** Two of the characters that there are most of in one byte (MeatPack), and back to lines with spaces. */
  function meatpack(from) {
    const out = sink(3 * from.length);
    let packed = false, dense = false, signals = 0, whole = 0, after = 0, spaced = false;
    const say = (c) => {
      let begins = false;
      if (c === 71 && out.last() === 10) spaced = begins = true;
      else if (c === 10 || c === 32) spaced = false;
      if (spaced && !begins && OF_G.has(c)) out.put(32);
      if (c !== 10 || out.last() !== 10) out.put(c);
    };
    const one = (n) => (n === 11 && dense ? 69 : FEW[n]);
    const take = (c) => {
      if (!packed) return say(c);
      if (whole) {
        say(c); whole -= 1;
        if (after) { say(after); after = 0; }
        return;
      }
      const low = c & 15, high = c >> 4;
      if (low === 15) { whole = 1; if (high === 15) whole = 2; else after = one(high); return; }
      say(one(low));
      // A line that ends in the middle of one leaves the rest unused.
      if (low === 12) return;
      if (high === 15) whole = 1; else say(one(high));
    };
    for (const c of from) {
      if (c === 255) { signals += 1; continue; }
      if (signals >= 2) {
        if (c === 251) packed = true; else if (c === 250 || c === 249) packed = false; else if (c === 247) dense = true; else if (c === 246) dense = false;
      } else {
        if (signals) take(255);
        take(c);
      }
      signals = 0;
    }
    return out.get();
  }

  async function unpack(data, how, size) {
    if (size > LARGEST) bad();
    if (how === 0) return data;
    if (how === 2 || how === 3) return heatshrink(data, size, how === 2 ? 11 : 12);
    if (how !== 1) bad();
    const all = new Uint8Array(size), reader = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate")).getReader();
    for (let got = 0; ;) { const { done, value } = await reader.read(); if (done) { if (got !== size) bad(); return all; } if (got + value.length > size) bad(); all.set(value, got); got += value.length; }
  }

  const CRC = Uint32Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k += 1) c = c & 1 ? c >>> 1 ^ 0xedb88320 : c >>> 1; return c >>> 0; });
  const sum = (bytes) => { let c = 0xffffffff; for (const b of bytes) c = CRC[(c ^ b) & 255] ^ c >>> 8; return ~c >>> 0; };
  const base64 = (bytes) => { let text = ""; for (let i = 0; i < bytes.length; i += 3e4) text += String.fromCharCode(...bytes.subarray(i, i + 3e4)); return btoa(text); };
  const PICTURES = ["thumbnail", "thumbnail_JPG", "thumbnail_QOI"];

  /** @param {Uint8Array} bytes @returns {Promise<Uint8Array[]>} the G-code, in parts */
  async function toText(bytes) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), text = new TextDecoder(), as = new TextEncoder();
    if (bytes.length < 10 || text.decode(bytes.subarray(0, 4)) !== "GCDE" || view.getUint32(4, true) !== 1) bad();
    const summed = view.getUint16(8, true);
    if (summed > 1) bad();
    const first = [], code = [], about = [], last = [];
    let at = 10, room = LARGEST;
    while (at < bytes.length) {
      const start = at;
      if (at + 12 > bytes.length) bad();
      const kind = view.getUint16(at, true), how = view.getUint16(at + 2, true), size = view.getUint32(at + 4, true), held = how ? view.getUint32(at + 8, true) : size;
      at += how ? 12 : 8;
      const params = at;
      at += kind === 5 ? 6 : 2;
      const data = bytes.subarray(at, at + held);
      at += held;
      if (at + 4 * summed > bytes.length || (room -= size) < 0) bad();
      if (summed) { if (sum(bytes.subarray(start, at)) !== view.getUint32(at, true)) bad(); at += 4; }
      const coded = view.getUint16(params, true), whole = await unpack(data, how, size);
      if (kind === 1) { code.push(coded === 0 ? whole : coded < 3 ? meatpack(whole) : bad()); continue; }
      if (kind === 5) {
        const name = PICTURES[coded] || bad(), picture = base64(whole);
        first.push(`\n;\n; ${name} begin ${view.getUint16(params + 2, true)}x${view.getUint16(params + 4, true)} ${picture.length}\n${(picture.match(/.{1,78}/g) || []).map((row) => `; ${row}\n`).join("")}; ${name} end\n;\n`);
        continue;
      }
      const words = text.decode(whole);
      if (kind === 2 && coded === 1) { last.unshift(`\n; prusaslicer_json_config = begin\n; ${words}\n; prusaslicer_json_config = end\n`); continue; }
      if (coded !== 0) bad();
      const pairs = words.split("\n").filter(Boolean).map((line) => { const cut = line.indexOf("="); return cut < 0 ? [line, ""] : [line.slice(0, cut), line.slice(cut + 1)]; });
      const lines = pairs.map(([key, value]) => `; ${key} = ${value}\n`).join("");
      if (kind === 0) {
        const { Producer = "Unknown", "Produced on": when, "Prepared by": by } = Object.fromEntries(pairs);
        first.unshift(`; generated by ${Producer}${when ? ` on ${when}` : ""}${by ? `\n; prepared by ${by}` : ""}\n\n\n`);
      } else if (kind === 3) first.push(lines);
      else if (kind === 4) about.push(`\n${lines}`);
      else if (kind === 2) last.push(`\n; prusaslicer_config = begin\n${lines}; prusaslicer_config = end\n\n`);
      else bad();
    }
    if (!code.length) bad();
    return [as.encode(`${first.join("")}\n`), ...code, as.encode(about.join("") + last.join(""))];
  }

  return { toText };
})();
