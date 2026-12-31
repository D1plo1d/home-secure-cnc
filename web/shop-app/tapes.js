// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2020  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2020-2024  Dmitry Butyugin <dmbutyugin@google.com>
// Copyright (C) 2021,2022  Kevin O'Connor <kevin@koconnor.net>
//
// The tables are Klipper's, from klippy/extras/adxl345.py and shaper_calibrate.py, and what is made of an angle from
// angle.py (https://www.klipper3d.org), rewritten in JavaScript.
//
// Makes tables of what sensors have measured (crates/hs-shop/src/tape.rs), for programs on another computer: Klipper's
// own scripts/calibrate_shaper.py and graph_accelerometer.py read them.
//
// Fetched from the device when somebody wants one; it needs nothing of app.js.

globalThis.hsTapes = (() => {
  "use strict";

  const GAP = -32768;

  /** Goes through the samples of a recording: `each` is given how many there were before it, and its numbers. */
  function samples(tape, bytes, each) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), wide = tape.map ? 3 : 1, size = 2 * wide;
    const is = new Array(wide);
    let at = 0;
    for (let k = 0; k + size <= bytes.length; k += size) {
      for (let i = 0; i < wide; i += 1) is[i] = view.getInt16(k + 2 * i, true);
      if (is.every((v) => v === GAP)) {
        // What follows is how many there are none of.
        k += size;
        if (k + size <= bytes.length) at += view.getUint16(k, true);
        continue;
      }
      each(at, is);
      at += 1;
    }
  }
  /** Which number says what of X, Y and Z, and how much of it that is, in mm/s²: `[at, by] * 3`. */
  const axesOf = (tape) => [0, 1, 2].map((i) => [tape.map[2 * i], Number(tape.map[2 * i + 1])]);

  /** Puts lines together without a string of all of them. */
  function writer(head) {
    const text = new TextEncoder(), parts = [text.encode(head)];
    let lines = [], length = parts[0].length;
    const flush = () => { const part = text.encode(lines.join("")); parts.push(part); length += part.length; lines = []; };
    return {
      add(line) { lines.push(line); if (lines.length === 20000) flush(); },
      end() { flush(); const all = new Uint8Array(length); let at = 0; for (const part of parts) { all.set(part, at); at += part.length; } return all; },
    };
  }

  /** What a motor's turns are by the angles that `ANGLE_CALIBRATE` found, one for each whole step. */
  function straight(text) {
    const angles = (text ?? "").split(",").map((v) => v.trim()).filter(Boolean).map(Number), COUNT = 64, ALL = 65536, wide = ALL / COUNT;
    if (angles.length < COUNT || !angles.every(Number.isFinite)) return null;
    const reversed = angles.at(-2) > angles.at(-1), all = reversed ? [...angles].reverse() : [...angles], first = all.indexOf(Math.min(...all));
    all.push(...all.splice(0, first));
    // As near to all of them as 64 lines from one to the next get.
    const m = Array.from({ length: COUNT }, () => new Float64Array(COUNT + 1));
    all.forEach((angle, step) => {
      const at = Math.floor(Math.floor(angle + 0.5) % ALL / wide), part = (angle - at * wide) / wide, next = (at + 1) % COUNT;
      const is = step * ALL / all.length - (at + 1 >= COUNT ? part * ALL : 0);
      for (const [i, a] of [[at, 1 - part], [next, part]]) { m[i][at] += a * (1 - part); m[i][next] += a * part; m[i][COUNT] += a * is; }
    });
    for (let i = 0; i < COUNT; i += 1) {
      let most = i;
      for (let k = i + 1; k < COUNT; k += 1) if (Math.abs(m[k][i]) > Math.abs(m[most][i])) most = k;
      [m[i], m[most]] = [m[most], m[i]];
      if (Math.abs(m[i][i]) < 1e-9) return null;
      for (let k = 0; k < COUNT; k += 1) if (k !== i && m[k][i]) { const by = m[k][i] / m[i][i]; for (let c = i; c <= COUNT; c += 1) m[k][c] -= by * m[i][c]; }
    }
    const table = m.map((row, i) => Math.trunc(row[COUNT] / row[i] + 0.5));
    table.push(table[0] + ALL);
    return (angle) => {
      const at = angle & 65535, bucket = at >> 10, adj = table[bucket] + Math.floor(((at & 1023) * (table[bucket + 1] - table[bucket]) + 512) / 1024);
      let by = (adj - at) & 65535;
      if (by & 32768) by -= ALL;
      return reversed ? -(angle + by) : angle + by;
    };
  }

  /** Every sample, as `ACCELEROMETER_MEASURE` writes them: seconds, and mm/s². Or an angle, in 65,536ths of a turn. */
  function table(tape, bytes) {
    const [whole, part] = tape.from.split("."), time = (at) => Number(`0.${part}`) + at / tape.hertz;
    const second = (at) => { const t = time(at), s = Math.floor(t); return `${BigInt(whole) + BigInt(s)}${(t - s).toFixed(6).slice(1)}`; };
    // It is never rounded up to a whole second that is not there.
    const when = (at) => (time(at) % 1 > 0.9999995 ? second(at + 1e-3) : second(at));
    if (!tape.map) {
      const out = writer("#time,angle\n"), by = straight(tape.calibrate) ?? ((angle) => angle);
      let last = null, turned = 0;
      samples(tape, bytes, (at, [is]) => { turned += last === null ? is & 65535 : (is - last) << 16 >> 16; last = is; out.add(`${when(at)},${by(turned)}\n`); });
      return out.end();
    }
    const out = writer("#time,accel_x,accel_y,accel_z\n"), axes = axesOf(tape);
    samples(tape, bytes, (at, is) => out.add(`${when(at)},${axes.map(([i, by]) => (is[i] * by).toFixed(6)).join(",")}\n`));
    return out.end();
  }

  /** Bessel's function I0, for Kaiser's window. */
  const bessel = (x) => { let sum = 1, term = 1; for (let k = 1; k < 40; k += 1) { term *= x * x / 4 / (k * k); sum += term; } return sum; };
  /** Works out how much there is of each frequency, in place. */
  function fourier(re, im) {
    const n = re.length;
    for (let i = 1, j = 0; i < n; i += 1) { let bit = n >> 1; for (; j & bit; bit >>= 1) j ^= bit; j ^= bit; if (i < j) { [re[i], re[j]] = [re[j], re[i]]; [im[i], im[j]] = [im[j], im[i]]; } }
    for (let len = 2; len <= n; len <<= 1) {
      const turn = -2 * Math.PI / len;
      for (let i = 0; i < n; i += len) for (let k = 0; k < len / 2; k += 1) {
        const c = Math.cos(turn * k), s = Math.sin(turn * k), a = i + k, b = a + len / 2, x = re[b] * c - im[b] * s, y = re[b] * s + im[b] * c;
        re[b] = re[a] - x; im[b] = im[a] - y; re[a] += x; im[a] += y;
      }
    }
  }
  /** How much of each frequency there is, as `TEST_RESONANCES` writes it, up to 200 Hz. `null` if that is too short. */
  function spectrum(tape, bytes) {
    const axes = axesOf(tape), all = axes.map(() => new Float64Array(Math.floor(bytes.length / 6)));
    let count = 0, last = 0;
    samples(tape, bytes, (at, is) => { axes.forEach(([i, by], k) => { all[k][count] = Math.round(is[i] * by * 1e6) / 1e6; }); count += 1; last = at; });
    const fs = count / (last / tape.hertz), bits = Math.trunc(fs * 0.5 - 1).toString(2).length, n = 1 << bits;
    if (!(count > n)) return null;
    const shape = Float64Array.from({ length: n }, (_, i) => bessel(6 * Math.sqrt(Math.max(0, 1 - (2 * i / (n - 1) - 1) ** 2))) / bessel(6)), scale = 1 / shape.reduce((sum, v) => sum + v * v, 0) / fs;
    const windows = Math.floor((count - n / 2) / (n / 2));
    const power = all.map((values) => {
      const sum = new Float64Array(n / 2 + 1);
      for (let w = 0; w < windows; w += 1) {
        const part = values.subarray(w * n / 2, w * n / 2 + n), mean = part.reduce((sum, v) => sum + v, 0) / n, re = part.map((v, i) => shape[i] * (v - mean)), im = new Float64Array(n);
        fourier(re, im);
        for (let i = 0; i <= n / 2; i += 1) sum[i] += (re[i] ** 2 + im[i] ** 2) * scale * (i && i < n / 2 ? 2 : 1);
      }
      return sum.map((v) => v / windows);
    });
    // Two digits behind the e, as Python has it.
    const short = (v) => v.toExponential(3).replace(/e([+-])(\d)$/, "e$10$2"), out = writer("freq,psd_x,psd_y,psd_z,psd_xyz\n");
    for (let i = 0; i <= n / 2 && i * fs / n < 200; i += 1) out.add(`${(i * fs / n).toFixed(1)},${[...power.map((p) => p[i]), power[0][i] + power[1][i] + power[2][i]].map(short).join(",")}\n`);
    return out.end();
  }

  return { table, spectrum };
})();
