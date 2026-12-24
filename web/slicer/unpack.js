// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Undoes LZMA, which makes the slicer a quarter smaller than gzip does. No browser
// has it built in; `web/slicer/update.sh` packs, and says what was measured.
//
//   packed = 9 × (5 × pb + lp) + lc[1] ‖ length[4, the lowest byte first] ‖ LZMA, as `xz --format=raw`

/** @param {Uint8Array} from @returns {Uint8Array} */
function unlzma(from) {
  const pb = Math.floor(from[0] / 45), lp = Math.floor(from[0] / 9) % 5, lc = from[0] % 9;
  const size = new DataView(from.buffer, from.byteOffset).getUint32(1, true), out = new Uint8Array(size);
  // The first byte of what is coded is always 0.
  let at = 10, range = 0xffffffff, code = ((from[6] << 24) | (from[7] << 16) | (from[8] << 8) | from[9]) >>> 0;
  // How likely a 0 is, in 1/2048, for everything that is coded.
  const odds = new Uint16Array(1846 + (0x300 << (lc + lp))).fill(1024);
  const MATCH = 0, REP = 192, REP0 = 204, REP1 = 216, REP2 = 228, LONG = 240, SLOT = 432, SPECIAL = 688, ALIGN = 802, LEN = 818, REPLEN = 1332, LITERAL = 1846;
  const bit = (i) => {
    const odd = odds[i], bound = (range >>> 11) * odd;
    let got;
    if (code < bound) { range = bound; odds[i] = odd + ((2048 - odd) >> 5); got = 0; }
    else { range -= bound; code -= bound; odds[i] = odd - (odd >> 5); got = 1; }
    if (range < 0x1000000) { range = (range << 8) >>> 0; code = ((code << 8) | from[at++]) >>> 0; }
    return got;
  };
  const tree = (i, bits) => { let m = 1; for (let n = bits; n; n--) m = (m << 1) | bit(i + m); return m - (1 << bits); };
  const back = (i, bits) => { let m = 1, v = 0; for (let n = 0; n < bits; n++) { const b = bit(i + m); m = (m << 1) | b; v |= b << n; } return v; };
  const length = (i, pos) => {
    if (!bit(i)) return 2 + tree(i + 2 + (pos << 3), 3);
    if (!bit(i + 1)) return 10 + tree(i + 130 + (pos << 3), 3);
    return 18 + tree(i + 258, 8);
  };
  const posMask = (1 << pb) - 1, litMask = (1 << lp) - 1;
  let state = 0, rep0 = 0, rep1 = 0, rep2 = 0, rep3 = 0;
  for (let to = 0; to < size;) {
    const pos = to & posMask;
    if (!bit(MATCH + (state << 4) + pos)) {
      const base = LITERAL + 0x300 * (((to & litMask) << lc) + ((to ? out[to - 1] : 0) >> (8 - lc)));
      let m = 1;
      if (state >= 7) {
        let like = out[to - rep0 - 1];
        while (m < 0x100) { const b = (like >> 7) & 1; like <<= 1; const got = bit(base + ((1 + b) << 8) + m); m = (m << 1) | got; if (b !== got) break; }
      }
      while (m < 0x100) m = (m << 1) | bit(base + m);
      out[to++] = m;
      state = state < 4 ? 0 : state < 10 ? state - 3 : state - 6;
      continue;
    }
    let len;
    if (bit(REP + state)) {
      if (!bit(REP0 + state)) {
        if (!bit(LONG + (state << 4) + pos)) { state = state < 7 ? 9 : 11; out[to] = out[to - rep0 - 1]; to++; continue; }
      } else {
        let far;
        if (!bit(REP1 + state)) far = rep1; else { if (!bit(REP2 + state)) far = rep2; else { far = rep3; rep3 = rep2; } rep2 = rep1; }
        rep1 = rep0; rep0 = far;
      }
      len = length(REPLEN, pos);
      state = state < 7 ? 8 : 11;
    } else {
      rep3 = rep2; rep2 = rep1; rep1 = rep0;
      len = length(LEN, pos);
      state = state < 7 ? 7 : 10;
      const slot = tree(SLOT + (Math.min(len - 2, 3) << 6), 6);
      if (slot < 4) rep0 = slot;
      else {
        const more = (slot >> 1) - 1;
        rep0 = (2 | (slot & 1)) << more;
        if (slot < 14) rep0 += back(SPECIAL + rep0 - slot - 1 + 1, more);
        else {
          let v = 0;
          for (let n = more - 4; n; n--) {
            range >>>= 1;
            if (code >= range) { code -= range; v = (v << 1) | 1; } else v <<= 1;
            if (range < 0x1000000) { range = (range << 8) >>> 0; code = ((code << 8) | from[at++]) >>> 0; }
          }
          rep0 += (v << 4) + back(ALIGN, 4);
          if (rep0 < 0 || rep0 >= 0xffffffff) break;
        }
      }
    }
    if (rep0 >= to || at > from.length + 8) throw new Error("The slicer is damaged");
    const far = rep0 + 1, end = Math.min(size, to + len);
    if (far >= end - to) { out.copyWithin(to, to - far, end - far); to = end; } else for (; to < end; to++) out[to] = out[to - far];
  }
  return out;
}
