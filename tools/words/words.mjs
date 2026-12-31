#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Keeps the languages in `words/` in step with what PrintSpool says: words/README.md. Wants `acorn`.
//
//   node tools/words/words.mjs                      whether they are, and how much of each has been checked by people
//   node tools/words/words.mjs --left               what is said, and is in English in all of them
//   node tools/words/words.mjs --write              writes down which of it the screens need
//   node tools/words/words.mjs --checked de Anna    Anna has read all of the German, and it is right
//   node tools/words/words.mjs --checked de Anna 12-40 57    or only these lines of it
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { all } from "./extract.mjs";

const root = join(import.meta.dirname, "../.."), CODES = ["cs", "de", "es", "fr", "it", "ja", "pl", "uk"];
const at = (name) => join(root, "words", name), read = (name) => readFileSync(at(name), "utf8").split("\n").filter(Boolean);
const said = (code) => read(`${code}.tsv`).map((line) => line.split("\t"));
/** FNV-1a, as words/read.rs has it. */
const seen = (english, is) => new TextEncoder().encode(`${english}\t${is}`).reduce((n, byte) => Math.imul(n ^ byte, 0x01000193) >>> 0, 0x811c9dc5).toString(16).padStart(8, "0");
const isChecked = ([english, is, by]) => by?.split(" ").at(-1) === seen(english, is);

const [what, code, name, ...lines] = process.argv.slice(2);
if (what === "--checked") {
  if (!CODES.includes(code) || !name) throw new Error("say which language, and who has checked it");
  const some = new Set(lines.flatMap((it) => { const [from, to = from] = it.split("-").map(Number); return Array.from({ length: to - from + 1 }, (_, i) => from + i); }));
  const now = said(code).map(([english, is, by], i) => (!some.size || some.has(i + 1) ? [english, is, `${name} ${seen(english, is)}`] : [english, is, ...(by ? [by] : [])]));
  writeFileSync(at(`${code}.tsv`), `${now.map((it) => it.join("\t")).join("\n")}\n`);
}

const { app, screen } = all(root), wrong = [], notes = [];
const known = new Set(said("de").map(([english]) => english)), now = new Set([...app, ...screen]);
const mine = screen.filter((it) => known.has(it));
if (what === "--write") writeFileSync(at("screen.txt"), `${mine.join("\n")}\n`);
else if (read("screen.txt").join("\n") !== mine.join("\n")) notes.push("What the screens say has changed: run this with --write.");
const left = [...now].filter((it) => !known.has(it));
if (what === "--left") console.log(left.join("\n"));
else if (left.length) notes.push(`${left.length} sentences are in English everywhere: --left says which.`);
for (const it of known) if (!now.has(it)) notes.push(`Not said any more: ${it}`);
for (const code of CODES) {
  const all = said(code), has = new Set(all.map(([english]) => english));
  for (const it of known) if (!has.has(it)) wrong.push(`is not in ${code}: ${it}`);
  for (const it of has) if (!known.has(it)) wrong.push(`is in ${code} only: ${it}`);
  if (has.size !== all.length) wrong.push(`${code} has something twice`);
  const holes = (text) => text.match(/\{\d+\}|<\/?\d+\/?>/g)?.sort().join() ?? "";
  for (const [english, is] of all) if (!is || holes(english) !== holes(is)) wrong.push(`${code} has something else in the middle: ${english} | ${is}`);
  const checked = all.filter(isChecked).length;
  if (what !== "--left") console.log(`${code}: ${all.length} sentences, ${checked === all.length ? "all" : checked || "none"} checked by people`);
}
if (what !== "--left") for (const it of notes) console.log(it);
if (wrong.length) { console.error(wrong.map((it) => `\n${it}`).join("")); console.error(`\n${wrong.length} to see to: words/README.md`); process.exit(1); }
