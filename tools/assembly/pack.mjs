// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Packs a directory with an assembly.json in it as one file, and looks through it as the app
// does: whatever is wrong with it is said here (docs/assembly.md).
//
//   node tools/assembly/pack.mjs <directory> [<file>]

import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join, relative, sep } from "node:path";
import { crc32, deflateRawSync } from "node:zlib";

/** The app's own reader. What else it needs of the app is only words. */
export function reader() {
  const web = join(import.meta.dirname, "../../web/shop-app"), app = readFileSync(join(web, "app.js"), "utf8");
  const words = ["const COLOURS = ", "const KINDS = ", "const materialName = "].map((start) => app.split("\n").find((line) => line.startsWith(start))).join("\n");
  const names = app.slice(app.indexOf("function colourName("), app.indexOf("const colourOf = "));
  return new Function(`${words}\n${names}\n${readFileSync(join(web, "assembly.js"), "utf8")}\nreturn globalThis.hsAssembly;`)();
}

/** A ZIP of `[name, bytes]`, the same each time. */
export function zip(files) {
  const parts = [], list = [];
  let at = 0;
  for (const [name, bytes] of files) {
    const called = Buffer.from(name), small = deflateRawSync(bytes, { level: 9 }), packed = small.length < bytes.length ? small : bytes, how = packed === small ? 8 : 0;
    const head = Buffer.alloc(30), entry = Buffer.alloc(46);
    head.writeUInt32LE(0x04034b50, 0); head.writeUInt16LE(20, 4); head.writeUInt16LE(0x0800, 6); head.writeUInt16LE(how, 8); head.writeUInt16LE(0x21, 12);
    head.writeUInt32LE(crc32(bytes), 14); head.writeUInt32LE(packed.length, 18); head.writeUInt32LE(bytes.length, 22); head.writeUInt16LE(called.length, 26);
    entry.writeUInt32LE(0x02014b50, 0); entry.writeUInt16LE(20, 4); head.copy(entry, 6, 4, 30); entry.writeUInt32LE(at, 42);
    parts.push(head, called, packed); list.push(entry, called);
    at += head.length + called.length + packed.length;
  }
  const end = Buffer.alloc(22), size = Buffer.concat(list).length;
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10); end.writeUInt32LE(size, 12); end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, ...list, end]);
}

/** Everything in a directory that belongs to an assembly, `assembly.json` first. */
export function filesIn(dir) {
  const all = readdirSync(dir, { recursive: true, withFileTypes: true }).filter((f) => f.isFile() && !f.name.startsWith(".") && /\.(json|stl|obj|3mf|svg|dxf|step|stp)$/i.test(f.name)).map((f) => join(f.parentPath, f.name));
  const named = all.map((path) => [relative(dir, path).split(sep).join("/"), readFileSync(path)]);
  return named.sort(([a], [b]) => (b === "assembly.json") - (a === "assembly.json") || (a < b ? -1 : 1));
}

if (process.argv[1] === import.meta.filename) {
  const [dir, to] = process.argv.slice(2);
  if (!dir) { console.error("usage: node tools/assembly/pack.mjs <directory> [<file>]"); process.exit(2); }
  const packed = zip(filesIn(dir)), file = to || `${basename(join(process.cwd(), dir))}.assembly`;
  try {
    const kit = await reader().read(new Uint8Array(packed)), parts = Object.values(kit.parts), sheets = parts.filter((p) => p.material.sheet);
    // Drawings take a browser to read, and STEP files what the app has for them.
    for (const what of [...parts, ...Object.values(kit.hardware)].filter((p) => !/\.(svg|dxf|step|stp)$/i.test(p.file || ""))) await kit.mesh(what).catch((e) => { throw new Error(`${what.file}: ${e.message}`); });
    writeFileSync(file, packed);
    console.log(`${file}: ${kit.name}, ${parts.reduce((n, p) => n + p.count, 0)} parts of ${parts.length} kinds, ${sheets.length} of them cut from sheets, ${kit.steps.length} steps, ${packed.length} bytes`);
  } catch (e) { console.error(e.message); process.exit(1); }
}
