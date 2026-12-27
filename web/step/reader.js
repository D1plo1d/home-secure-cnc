// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Reads STEP files as models: Open CASCADE, by way of occt-import-js (`SOURCE.md`). It speaks to
// the app as a slicer does (`docs/slicer.md`, "Reading other files"), in a frame of its own that
// reaches nothing, as a file may come from anybody. It has no screen.
//
// `web/slicer/pack.py` puts this into one page with `web/slicer/engine.js`, `unpack.js` and
// `frame.js`, and `WORKER` in front of it.

/** The reader, started once: it is large. */
let engine = null;
async function ready(host) {
  if (engine && !engine.dead) return engine;
  if (!ready.module) {
    let have = new Uint8Array(0), parts = null, module = null;
    const texts = {}, blobs = [], left = [];
    // Each block is unpacked while the next is on its way.
    for await (const piece of host.pack()) {
      const more = new Uint8Array(have.length + piece.length); more.set(have); more.set(piece, have.length); have = more;
      if (!parts && have.length > 4) {
        const end = 4 + new DataView(have.buffer).getUint32(0);
        if (have.length >= end) { parts = JSON.parse(new TextDecoder().decode(have.subarray(4, end))); for (const [name, sizes] of Object.entries(parts)) for (const size of sizes) left.push([name, size]); have = have.slice(end); }
      }
      while (left.length && have.length >= left[0][1]) {
        const [name, size] = left.shift(), block = unlzma(have.subarray(0, size));
        have = have.slice(size);
        if (name === "reader.js") texts[name] = new TextDecoder().decode(block); else blobs.push(block);
      }
    }
    if (left.length) throw new Error("Some of the reader is missing");
    module = await WebAssembly.compile(await new Blob(blobs).arrayBuffer());
    ready.module = module;
    ready.address = URL.createObjectURL(new Blob([texts["reader.js"], "\n", WORKER], { type: "text/javascript" }));
  }
  engine = new Engine(ready.address);
  await engine.call("load", { module: ready.module });
  return engine;
}
/** Reads each file, and says what is in it: bodies with a name, a colour, and triangles of nine numbers in mm. */
async function openFiles(host, { models }) {
  const out = [], left = [], reader = await ready(host);
  for (const [n, { name, data }] of models.entries()) {
    try { out.push({ name, bodies: await reader.call("read", { data }) }); } catch (e) { left.push({ name, why: e.message }); if (reader.dead) { engine = null; } }
    host.doing((n + 1) / models.length);
    if (reader.dead) { left.push(...models.slice(n + 1).map((m) => ({ name: m.name, why: "The reader gave up on another file" }))); break; }
  }
  host.made({ models: out, left });
  host.closed();
}
const OPENS = { read: (host, m) => { openFiles(host, m).catch((e) => host.closed(e.message)); } };
const ACCEPT = ".step,.stp";
