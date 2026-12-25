// SPDX-License-Identifier: AGPL-3.0-or-later
//
// wire.js against bytes that other makers of protocol buffers write: `node web/shop-app/wire.test.mjs`.

import { deepStrictEqual as same, throws } from "node:assert";
import { readFileSync } from "node:fs";

const SCHEMA = { All: { u: [1, "u"], z: [2, "z"], o: [3, "o"], f: [4, "f"], x: [5, "x"], s: [6, "s"], b: [7, "b"], one: [16, "All", 2], many: [17, "All", 1], us: [18, "u", 1], perhaps: [19, "u", 2] } };
const { encode, decode } = new Function("SCHEMA", `${readFileSync(new URL("wire.js", import.meta.url), "utf8")}; return { encode, decode };`)(SCHEMA);
const hex = (bytes) => Buffer.from(bytes).toString("hex"), from = (text) => Uint8Array.from(Buffer.from(text.replaceAll(" ", ""), "hex"));
const nothing = decode("All", from(""));

// 150 and "testing" are the examples of the format's own description.
same(hex(encode("All", { u: 150 })), "089601");
same(hex(encode("All", { s: "testing" })), "320774657374696e67");
same(hex(encode("All", { z: -2, o: "0", f: 1.5, x: 4294967295 })), "10031800250000c03f2dffffffff");
same(hex(encode("All", { one: { u: 1 }, many: [{}, { u: "2" }], us: [3, 270], perhaps: undefined, s: null })), "8201020801" + "8a0100" + "8a01020802" + "900103" + "90018e02");
// A barcode is longer than 32 bits.
same(decode("All", encode("All", { u: "9780201379624" })).u, 9780201379624);

const all = { u: 1, z: -3, o: true, f: -0.25, x: 7, s: "Grün", b: from("00ff"), one: { ...nothing, u: 5 }, many: [nothing, { ...nothing, s: "x" }], us: [1, 300, 0], perhaps: 0 };
same(decode("All", encode("All", all)), all);
same(nothing, { u: 0, z: 0, o: false, f: 0, x: 0, s: "", b: from(""), many: [], us: [] });
// Numbers in one piece, as others may write them, and fields that this does not know.
same(decode("All", from("920104 03 8e02 05")).us, [3, 270, 5]);
same(decode("All", from("9806 01 a206 02 6869 ad06 01020304 a906 0102030405060708 0807")), { ...nothing, u: 7 });
for (const cut of ["08", "0880", "3205 6162", "2501", "0b", "07"]) throws(() => decode("All", from(cut)), RangeError);
throws(() => encode("All", { u: -1 }));
throws(() => encode("All", { new: 1 }));
console.log("ok  wire.js");
