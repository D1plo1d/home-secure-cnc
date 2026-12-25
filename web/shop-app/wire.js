// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Protocol buffers, as much of them as the app needs. `SCHEMA` is made from
// `proto/shop.proto` by `crates/hs-shop-app/build.rs`: for each message its fields, and for
// each field its number, its type, and 1 if there can be many or 2 if it says something that
// it is not there.
//
// Types: `u` a number, `z` one that may be below zero, `o` yes or no, `f` a float, `x` four
// bytes, `s` text, `b` bytes, or the name of a message.

function joined(list) { const out = new Uint8Array(list.reduce((n, b) => n + b.length, 0)); let at = 0; for (const b of list) { out.set(b, at); at += b.length; } return out; }

/** A message as bytes. What is `undefined` or `null` is not there. */
function encode(name, value) {
  const parts = [];
  // Barcodes are longer than 32 bits, so no shifting.
  const varint = (n) => { const out = []; for (; n > 127; n = Math.floor(n / 128)) out.push(n % 128 | 128); out.push(n); parts.push(out); };
  const four = (key, set) => { varint(key | 5); const b = new Uint8Array(4); set(new DataView(b.buffer)); parts.push(b); };
  const whole = (v) => { const n = Math.trunc(Number(v)); if (!(n >= 0)) throw new Error(`${v} is no number`); return n; };
  for (const [field, given] of Object.entries(value)) {
    if (given === undefined || given === null) continue;
    if (!SCHEMA[name][field]) throw new Error(`${name} has no ${field}`);
    const [number, type, many] = SCHEMA[name][field], key = number * 8;
    for (const v of many === 1 ? given : [given]) {
      if (type === "u" || type === "o") { varint(key); varint(type === "o" ? (Number(v) ? 1 : 0) : whole(v)); }
      else if (type === "z") { varint(key); varint(v < 0 ? -2 * v - 1 : 2 * v); }
      else if (type === "f") four(key, (view) => view.setFloat32(0, Number(v), true));
      else if (type === "x") four(key, (view) => view.setUint32(0, whole(v), true));
      else { const bytes = type === "s" ? new TextEncoder().encode(v) : type === "b" ? v : encode(type, v); varint(key | 2); varint(bytes.length); parts.push(bytes); }
    }
  }
  return joined(parts);
}

/** Bytes as a message. What is new to this app is passed over, and what is not there is nothing: 0, "", no bytes. */
function decode(name, bytes) {
  const out = {}, fields = new Map(), view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  for (const [field, [number, type, many]] of Object.entries(SCHEMA[name])) {
    fields.set(number, [field, type, many]);
    if (many === 1) out[field] = []; else if (!many) out[field] = type === "s" ? "" : type === "b" ? new Uint8Array(0) : type === "o" ? false : 0;
  }
  let at = 0;
  const varint = () => { for (let n = 0, by = 1; ; by *= 128) { const b = view.getUint8(at); at += 1; n += (b & 127) * by; if (b < 128) return n; if (by > 2 ** 56) throw new RangeError("too long"); } };
  const number = (type) => {
    if (type === "f") { at += 4; return view.getFloat32(at - 4, true); }
    if (type === "x") { at += 4; return view.getUint32(at - 4, true); }
    const n = varint();
    return type === "o" ? n !== 0 : type === "z" ? (n % 2 ? -(n + 1) / 2 : n / 2) : n;
  };
  while (at < bytes.length) {
    const key = varint(), how = key % 8, [field, type, many] = fields.get(Math.floor(key / 8)) || [];
    const put = (v) => { if (many === 1) out[field].push(v); else if (field) out[field] = v; };
    if (how === 2) {
      const len = varint(), end = at + len, some = bytes.subarray(at, end);
      if (end > bytes.length) throw new RangeError("cut short");
      if (type === "s") put(new TextDecoder().decode(some));
      else if (type === "b") put(some);
      else if (type?.length > 1) put(decode(type, some));
      else if (type) while (at < end) put(number(type));
      at = end;
    } else if (how === 0) { if (type === "u" || type === "z" || type === "o") put(number(type)); else varint(); }
    else if (how === 5 || how === 1) { if (how === 5 && (type === "f" || type === "x")) put(number(type)); else at += how === 5 ? 4 : 8; if (at > bytes.length) throw new RangeError("cut short"); }
    else throw new RangeError("not a message");
  }
  return out;
}
