// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Prusa's binary G-code, read as the app reads it, against what Prusa's own library makes of it.
//
//   node tools/shop-sim/bgcode.mjs <a clone of https://github.com/prusa3d/libbgcode>

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import vm from "node:vm";

vm.runInThisContext(readFileSync(join(import.meta.dirname, "../../web/shop-app/bgcode.js"), "utf8"));
const data = join(process.argv[2], "tests/data"), read = (name) => new Uint8Array(readFileSync(join(data, name)));
const text = async (bytes) => Buffer.concat(await globalThis.hsBgcode.toText(bytes)).toString("latin1");
// Its own leaves out comments with nothing in them, in one of the two.
const lines = (all) => all.split("\n").filter((line) => !/^;?\s*$/.test(line));

for (const name of ["mini_cube_b", "mini_cube_ps2.8.1"]) {
  const ours = await text(read(`${name}.bgcode`)), theirs = Buffer.from(read(`${name}_ref.gcode`)).toString("latin1");
  if (name === "mini_cube_b") assert.ok(ours === theirs, `${name}: every byte`);
  assert.deepEqual(lines(ours), lines(theirs), name);
  console.log(`ok  ${name}: ${lines(ours).length} lines`);
}
// One bit of it is wrong, or its end is missing: it is refused.
const whole = read("mini_cube_b.bgcode");
for (let i = 0; i < 300; i += 1) {
  const bad = whole.slice(0, i % 2 ? undefined : 3000 + 400 * i);
  bad[(i * 7919) % bad.length] ^= 1 << i % 8;
  await assert.rejects(text(bad));
}
console.log("ok  300 damaged ones are refused");
