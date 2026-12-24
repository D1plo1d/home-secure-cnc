// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What filament is on a spool, from a photo of the barcode on it. The photo stays
// in the browser. Fetched from the device when somebody scans for the first time;
// `crates/hs-slicer/build.rs` packs it.

globalThis.hsScan = (() => {
  "use strict";

  // Widths of the four bars and gaps of each digit, in modules: as they are right
  // of the middle. Left of it they are the same, or in reverse.
  const DIGITS = ["3211", "2221", "2122", "1411", "1132", "1231", "1114", "1312", "1213", "3112"].map((d) => [...d].map(Number));
  // Which of the first six are in reverse says what the digit before them is.
  const FIRST = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];

  /** Whether the last digit of a number under bars is right. */
  function isWhole(code) {
    const sum = [...code].reverse().reduce((n, d, i) => n + +d * (i % 2 ? 3 : 1), 0);
    return /^\d+$/.test(code) && sum % 10 === 0;
  }

  /** The digit that four widths are, and how far they are from it. */
  function digit(w, at, reversed) {
    const sum = w[at] + w[at + 1] + w[at + 2] + w[at + 3];
    let best = -1, off = Infinity;
    for (let d = 0; d < 10; d += 1) {
      let e = 0;
      for (let k = 0; k < 4; k += 1) { const v = w[at + k] * 7 / sum - DIGITS[d][reversed ? 3 - k : k]; e += v * v; }
      if (e < off) { off = e; best = d; }
    }
    return [best, off];
  }

  /** The code in widths from `at` on, which has to be a dark one, or null. */
  function decode(w, at, digits) {
    const half = digits === 13 ? 6 : 4, count = 11 + 8 * half, modules = 11 + 14 * half;
    if (at + count > w.length) return null;
    let sum = 0;
    for (let i = 0; i < count; i += 1) sum += w[at + i];
    const m = sum / modules, guard = (i, n) => { for (let k = 0; k < n; k += 1) if (Math.abs(w[at + i + k] / m - 1) > 0.75) return false; return true; };
    if (!guard(0, 3) || !guard(3 + 4 * half, 5) || !guard(8 + 8 * half, 3)) return null;
    // There is nothing beside it.
    if ((at > 0 && w[at - 1] < 3.5 * m) || (at + count < w.length && w[at + count] < 3.5 * m)) return null;
    let code = "", how = "", off = 0;
    for (let i = 0; i < half; i += 1) {
      const from = at + 3 + 4 * i, l = digit(w, from, false), g = digits === 13 ? digit(w, from, true) : [0, Infinity];
      const [d, e] = l[1] <= g[1] ? l : g;
      code += d; how += l[1] <= g[1] ? "L" : "G"; off += e;
    }
    for (let i = 0; i < half; i += 1) { const [d, e] = digit(w, at + 8 + 4 * half + 4 * i, false); code += d; off += e; }
    if (digits === 13) { const first = FIRST.indexOf(how); if (first < 0) return null; code = first + code; }
    return off / (2 * half) < 0.55 && isWhole(code) ? { code, off: off / (2 * half) } : null;
  }

  /** The widths of dark and light along a line of brightnesses; dark comes first. */
  function widths(line, reach) {
    const n = line.length, out = [];
    // Half way between the darkest and the brightest nearby: light is never even.
    const low = new Float32Array(n), high = new Float32Array(n), block = Math.max(4, reach >> 1), blocks = Math.ceil(n / block), lo = [], hi = [];
    for (let b = 0; b < blocks; b += 1) {
      let l = 1e9, h = -1e9;
      for (let i = b * block; i < Math.min(n, (b + 1) * block); i += 1) { if (line[i] < l) l = line[i]; if (line[i] > h) h = line[i]; }
      lo.push(l); hi.push(h);
    }
    const limit = [];
    for (let b = 0; b < blocks; b += 1) {
      let l = 1e9, h = -1e9;
      for (let k = Math.max(0, b - 2); k <= Math.min(blocks - 1, b + 2); k += 1) { l = Math.min(l, lo[k]); h = Math.max(h, hi[k]); }
      limit.push(h - l < 18 ? -1e9 : (h + l) / 2);
    }
    let dark = false, since = 0;
    for (let i = 1; i < n; i += 1) {
      const at = i / block - 0.5, b = Math.max(0, Math.min(blocks - 1, Math.floor(at))), c = Math.min(blocks - 1, b + 1);
      const t = limit[b] < 0 || limit[c] < 0 ? Math.max(limit[b], limit[c]) : limit[b] + (limit[c] - limit[b]) * Math.max(0, Math.min(1, at - b));
      const now = line[i] < t;
      if (now !== dark) {
        // Where between the two it was crossed.
        const before = line[i - 1] - t, after = line[i] - t, edge = before === after ? i : i - 1 + Math.max(0, Math.min(1, before / (before - after)));
        out.push(edge - since); since = edge; dark = now;
      }
    }
    out.push(n - since);
    return out; // Light, dark, light, ...: the first is light, and may be nothing.
  }

  /** Every code that a line crosses, forwards and backwards. */
  function along(line, reach, found) {
    for (const w of [widths(line, reach), widths(line.slice().reverse(), reach)]) {
      for (let at = 1; at < w.length; at += 2) {
        for (const digits of [13, 8]) {
          const hit = decode(w, at, digits);
          if (hit) found.set(hit.code, (found.get(hit.code) || 0) + (hit.off < 0.12 ? 2 : 1));
        }
      }
    }
  }

  /**
   * The barcode in a picture, as its digits, or null. `gray` has a byte for each
   * pixel. Lines are drawn across it in every direction, and two have to agree.
   */
  function find(gray, width, height) {
    const longest = Math.hypot(width, height), found = new Map();
    const at = (x, y) => {
      const i = Math.floor(x), j = Math.floor(y), a = x - i, b = y - j, p = j * width + i;
      return (gray[p] * (1 - a) + gray[p + 1] * a) * (1 - b) + (gray[p + width] * (1 - a) + gray[p + width + 1] * a) * b;
    };
    const sweep = (degrees, apart) => {
      const t = degrees * Math.PI / 180, dx = Math.cos(t), dy = Math.sin(t);
      for (let off = -longest / 2 + apart / 2; off < longest / 2; off += apart) {
        const cx = width / 2 - dy * off, cy = height / 2 + dx * off;
        // The part of the line that is in the picture.
        let from = -longest / 2, to = longest / 2;
        for (const [c, d, size] of [[cx, dx, width - 2], [cy, dy, height - 2]]) {
          if (Math.abs(d) < 1e-9) { if (c < 2 || c > size - 1) to = from - 1; continue; }
          const a = (2 - c) / d, b = (size - 1 - c) / d;
          from = Math.max(from, Math.min(a, b)); to = Math.min(to, Math.max(a, b));
        }
        const n = Math.floor(to - from);
        if (n < 90) continue;
        const line = new Float32Array(n);
        for (let i = 0; i < n; i += 1) {
          const x = cx + dx * (from + i), y = cy + dy * (from + i);
          // Three beside each other, against noise.
          line[i] = (at(x, y) + at(x - dy, y + dx) + at(x + dy, y - dx)) / 3;
        }
        along(line, 48, found);
      }
    };
    const best = () => { const [first, second] = [...found].sort((a, b) => b[1] - a[1]); return first && first[1] >= 3 && first[1] > 1.5 * (second?.[1] || 0) ? first[0] : null; };
    const apart = Math.max(6, longest / 90);
    // Straight first, as people hold it; then ever more askew.
    for (const degrees of [0, 90, 8, -8, 98, 82, 16, -16, 106, 74, 24, -24, 114, 66, 32, -32, 122, 58, 40, -40, 130, 50]) {
      sweep(degrees, apart);
      const code = best();
      if (code) return code;
    }
    // One line that was very sure is better than nothing.
    const [only, more] = [...found].sort((a, b) => b[1] - a[1]);
    return only && only[1] >= 2 && !more ? only[0] : null;
  }

  /** The barcode in a photo, as its digits, or null. */
  async function read(photo) {
    const picture = await createImageBitmap(photo);
    // Some browsers can do it themselves.
    if ("BarcodeDetector" in globalThis) {
      try {
        const known = new BarcodeDetector({ formats: ["ean_13", "ean_8", "upc_a"] });
        const code = (await known.detect(picture)).map((c) => c.rawValue).find(isWhole);
        if (code) return code;
      } catch { /* It can not after all. */ }
    }
    for (const size of [1100, 2000, 640]) {
      const scale = Math.min(1, size / Math.max(picture.width, picture.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(8, Math.round(picture.width * scale)); canvas.height = Math.max(8, Math.round(picture.height * scale));
      const pen = canvas.getContext("2d", { willReadFrequently: true });
      pen.drawImage(picture, 0, 0, canvas.width, canvas.height);
      const { data } = pen.getImageData(0, 0, canvas.width, canvas.height), gray = new Uint8Array(canvas.width * canvas.height);
      for (let i = 0; i < gray.length; i += 1) gray[i] = (data[4 * i] * 77 + data[4 * i + 1] * 150 + data[4 * i + 2] * 29) >> 8;
      const code = find(gray, canvas.width, canvas.height);
      if (code) return code;
      if (scale === 1) break;
    }
    return null;
  }

  let table = null;
  /** Takes in the table of `web/filament`. */
  function open(all) {
    let code = 0;
    table = { all, codes: all.codes.split(" ").map((step) => (code += parseInt(step, 36))), brand: all.brand.split(" "), names: all.names.split("\n") };
    for (const what of ["grams", "empty", "dense"]) table[what] = all[what].of.split(" ");
  }
  /** What a metre weighs in grams, by its density in g/cm³ and how thick it is in millimetres. */
  const weight = (dense, thick) => dense * Math.PI / 4 * thick ** 2;
  /** What a barcode is on: `{ kind, colour, brand, name, thick, grams, empty, weight }`, or null.
      `grams` is on a full roll, `empty` is what the roll weighs without, 0 if nobody says. */
  function look(code) {
    const wanted = Number(code), { all, codes } = table;
    let low = 0, high = codes.length - 1;
    while (low < high) { const middle = (low + high) >> 1; if (codes[middle] < wanted) low = middle + 1; else high = middle; }
    if (codes[low] !== wanted) return null;
    const colour = all.colour.slice(6 * low, 6 * low + 6);
    const value = (what) => all[what].all[parseInt(table[what][low], 36)], kind = all.kinds[all.kind.charCodeAt(low) - 65], thick = all.thick[low] === "1";
    return {
      kind, grams: value("grams"), empty: value("empty"), weight: weight(value("dense") || all.usual[kind] || 0, thick ? 2.85 : 1.75),
      colour: /^[0-9a-f]{6}$/.test(colour) ? `#${colour}` : "",
      brand: all.brands[parseInt(table.brand[low], 36)], name: table.names[low], thick,
    };
  }

  // ---- labels for rolls

  // What rolls' names are made of, as in `crates/hs-shop/src/rolls.rs`. The barcode on a
  // label is a number from the range that shops keep for themselves, so no product has it:
  // 297700, and then which name it is.
  const LETTERS = "CDFHJKMNPRTWXY3479", OURS = "297700";
  /** The number under the bars for a roll's name, or null if it is not a name of ours. */
  function codeOf(id) {
    const digits = [...id].map((c) => LETTERS.indexOf(c));
    if (digits.length !== 4 || digits.includes(-1)) return null;
    const code = OURS + String(digits.reduce((n, d) => n * LETTERS.length + d, 0)).padStart(6, "0");
    return [..."0123456789"].map((d) => code + d).find(isWhole);
  }
  /** The name of the roll that a number is for, or null. */
  function rollOf(code) {
    let n = +String(code).slice(6, 12);
    if (!String(code).startsWith(OURS) || String(code).length !== 13 || n >= LETTERS.length ** 4) return null;
    let id = "";
    for (let i = 0; i < 4; i += 1) { id = LETTERS[n % LETTERS.length] + id; n = Math.floor(n / LETTERS.length); }
    return id;
  }
  /** The bars of thirteen digits: 95 modules, dark or not. */
  function bars(code) {
    const how = FIRST[+code[0]];
    let out = "101";
    const add = (d, dark, reversed) => { for (let k = 0; k < 4; k += 1) { out += (dark ? "1" : "0").repeat(DIGITS[d][reversed ? 3 - k : k]); dark = !dark; } };
    for (let i = 1; i < 7; i += 1) add(+code[i], false, how[i - 1] === "G");
    out += "01010";
    for (let i = 7; i < 13; i += 1) add(+code[i], true, false);
    return out + "101";
  }
  /**
   * A label for a roll, `width` by `height` in millimetres, in black on white as label
   * printers do: its name, what it is, and bars that the app can scan. `lines` are written
   * under the name, as many as there is room for.
   */
  function label({ id, lines }, width, height) {
    const canvas = document.createElement("canvas"), dot = 600 / 25.4, pen = canvas.getContext("2d");
    const w = canvas.width = Math.round(width * dot), h = canvas.height = Math.round(height * dot), edge = Math.round(2 * dot);
    pen.fillStyle = "#fff"; pen.fillRect(0, 0, w, h);
    pen.fillStyle = "#000"; pen.textBaseline = "alphabetic";
    const code = codeOf(id);
    // An even number of dots a module, so that printers with half as many draw it as well.
    const module = 2 * Math.min(5, Math.floor((w - edge) / 113 / 2)), tall = code && module >= 6 && h >= 18 * dot ? Math.round(Math.min(h * 0.32, 12 * dot)) : 0;
    const room = h - 2 * edge - (tall ? tall + edge : 0), across = w - 2 * edge;
    const font = (size, bold) => `${bold ? 800 : 500} ${Math.round(size)}px ${bold ? "ui-monospace, Menlo, Consolas, monospace" : "system-ui, sans-serif"}`;
    const wide = width >= 1.8 * height;
    // The name is what has to be read from afar. Next to the rest if there is room for that.
    let size = Math.min(room * (wide ? 0.95 : 0.55), 22 * dot);
    pen.font = font(size, true);
    size *= Math.min(1, across * (wide ? 0.5 : 1) / pen.measureText(id).width);
    pen.font = font(size, true);
    const taken = pen.measureText(id).width, rise = size * 0.74;
    pen.fillText(id, edge, edge + (wide ? (room + rise) / 2 : rise));
    const x = wide ? edge + taken + 2.5 * dot : edge, left = w - edge - x, top = wide ? edge : edge + rise + 1.5 * dot, under = edge + room - top;
    const said = lines.filter(Boolean).slice(0, Math.max(1, Math.floor(under / (2.6 * dot)))), step = Math.min(under / said.length, 5.5 * dot);
    let y = top + (wide ? (under - step * said.length) / 2 : 0);
    for (const line of said) {
      let text = line, small = step * 0.78;
      pen.font = font(small);
      if (pen.measureText(text).width > left) { small = Math.max(small * 0.7, small * left / pen.measureText(text).width); pen.font = font(small); }
      while (text.length > 1 && pen.measureText(text).width > left) text = `${text.replace(/…$/, "").slice(0, -1).trimEnd()}…`;
      pen.fillText(text, x, y + step * 0.76);
      y += step;
    }
    if (tall) {
      const from = Math.round((w - 95 * module) / 2);
      [...bars(code)].forEach((dark, i) => { if (dark === "1") pen.fillRect(from + i * module, h - edge - tall, module, tall); });
    }
    return canvas;
  }
  return { read, find, isWhole, open, look, isOpen: () => !!table, codeOf, rollOf, label };
})();
