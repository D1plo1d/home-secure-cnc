#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Finds all that PrintSpool says to people: in the app, on the printer's own screens, and in the questions of its macros.
// {1}, {2} and so on stand for what is only known when it is said. Wants `acorn`.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { parse } from "acorn";
import "../../home-safe/web/words/units.js";

const HOLE = "\u0001";
const { split, said, sentences, counted } = globalThis.hsUnits;

/** All that an expression can come to, as far as that is in the source. */
function comesTo(node, most = 16) {
  const or = (all) => (fits(all, most) ? all : [HOLE]);
  switch (node.type) {
    case "Literal": return typeof node.value === "string" ? [node.value] : [HOLE];
    case "ParenthesizedExpression": return comesTo(node.expression, most);
    case "ConditionalExpression": return or([...comesTo(node.consequent, most), ...comesTo(node.alternate, most)]);
    case "LogicalExpression": return or([node.operator === "&&" ? "" : HOLE, ...comesTo(node.right, most)]);
    case "BinaryExpression": {
      if (node.operator !== "+") return [HOLE];
      const [a, b] = [comesTo(node.left, most), comesTo(node.right, most)];
      return a.length * b.length <= most ? a.flatMap((x) => b.map((y) => x + y)) : [HOLE];
    }
    case "TemplateLiteral": {
      let all = [""];
      const pieces = node.expressions.map((e) => comesTo(e, most));
      node.quasis.forEach((quasi, i) => {
        all = all.map((x) => x + quasi.value.cooked);
        if (i === pieces.length) return;
        const piece = all.length * pieces[i].length <= most ? pieces[i] : [HOLE];
        all = all.flatMap((x) => piece.map((y) => x + y));
      });
      return all;
    }
    default: return [HOLE];
  }
}
// What brings paragraphs of its own with it is said by itself.
const fits = (all, most) => all.length <= most && !all.some((x) => /<(?!\/?(strong|b|em|i|a|small|code|br|sup|sub)\b)/.test(x));

const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', nbsp: "\u00a0", middot: "·", hellip: "…", times: "×", ndash: "–", mdash: "—", rsaquo: "›", lsaquo: "‹", deg: "°", rarr: "→", larr: "←" };
const plain = (text) => text.replace(/&(?:#(\d+)|(\w+));/g, (all, n, name) => (n ? String.fromCodePoint(+n) : NAMED[name] ?? all));
const VOID = new Set(["br", "img", "input", "hr", "meta", "link", "source"]);
/** The page that a string makes, roughly. */
function tree(html, attribute) {
  const top = { nodes: [] }, stack = [top];
  for (const [piece] of html.matchAll(/<!--[\s\S]*?-->|<\/?[a-zA-Z](?:"[^"]*"|'[^']*'|[^>"'])*>|[^<]+|</g)) {
    const tag = /^<(\/?)([a-zA-Z][\w-]*)([\s\S]*?)(\/?)>$/.exec(piece);
    if (!tag) { if (!piece.startsWith("<!--")) stack.at(-1).nodes.push({ text: plain(piece) }); continue; }
    const name = tag[2].toLowerCase();
    if (tag[1]) { const at = stack.findLastIndex((n) => n.tag === name); if (at > 0) stack.length = at; continue; }
    for (const [, , value] of tag[3].matchAll(/\b(placeholder|title|aria-label|alt)="([^"]*)"/g)) attribute(plain(value));
    const node = { tag: name, nodes: [] };
    stack.at(-1).nodes.push(node);
    if (!tag[4] && !VOID.has(name)) stack.push(node);
  }
  return top.nodes;
}

/** For the app: finds what is said in a script, and calls `add` with it. */
function script(text, add) {
  // Names for the program's own use look otherwise than what is said to people.
  const say = (text) => {
    if (/^\s*[\w-]+="/.test(text)) { const [, is] = /^\s*(?:title|aria-label|placeholder|alt)="([^"]*)"?$/.exec(text) ?? []; if (is) say(is); return; }
    const bare = text.replace(/\u0001|<\/?\d+\/?>/g, " ").trim();
    if (!/ /.test(bare) && !/^[A-Z][a-z]+[.:?…]?$/.test(bare)) return;
    if (/^[a-z-]+(:|;)|[{};]\s|=>|^[.#[]|^--|var\(--|^\p{Ll}[\w-]* [\w-]+$/u.test(bare) && !text.includes(HOLE)) return;
    if (/^[.#[<{]|\w=|,\.\w|\w,application\//.test(bare)) return;
    add(text);
  };
  const piece = (html) => split(tree(html, say), (run) => say(said(run).text));
  const skip = new Set(["ACTS", "querySelector", "querySelectorAll", "getElementById", "addEventListener"]);
  const look = (node, within) => {
    if (!node || typeof node.type !== "string") return;
    const is = node.type;
    if (is === "TemplateLiteral" || (is === "Literal" && typeof node.value === "string") || is === "ConditionalExpression" || (is === "BinaryExpression" && node.operator === "+")) comesTo(node).forEach(piece);
    if (is === "CallExpression" && skip.has(node.callee.property?.name ?? node.callee.name)) { for (const a of node.arguments.slice(1)) look(a); return; }
    for (const [key, value] of Object.entries(node)) {
      if (key === "key" && is === "Property" && !node.computed) continue;
      for (const one of Array.isArray(value) ? value : [value]) if (one && typeof one === "object") look(one);
    }
  };
  look(parse(text, { ecmaVersion: "latest", sourceType: /^(import|export) /m.test(text) ? "module" : "script" }));
  return piece;
}

/** For the printer's screens: the same in Rust. */
function rust(text, add) {
  const bare = text.replace(/#\[expect\([\s\S]*?\)\]/g, "").replace(/^\s*\/\/.*$/gm, "").replace(/\/\/[^"\n]*$/gm, "");
  // `match why { "busy" => "Not while …" }`: the first is a name.
  for (const [, is, arm] of bare.matchAll(/"((?:[^"\\]|\\[\s\S])*)"(\s*=>)?/g)) if (!arm) add(is.replace(/\\\n\s*/g, "").replaceAll('\\"', '"').replace(/\{[^{}]*\}/g, HOLE));
}

/** What the firmware, and the engines of the slicers, say in the app: sentences, and no G-code, names, or what other programs are told. */
function firmware(text, add) {
  const bare = text.split(/\n#\[cfg\(test\)\]\nmod /)[0].replace(/b?'(\\.|[^'\\])'/g, "0").replace(/\b(?:(?:debug_)?assert\w*!|panic!|unreachable!|todo!|log::\w+!|\.expect)\((?:[^()"]|"(?:[^"\\]|\\[\s\S])*"|\((?:[^()]|\([^()]*\))*\))*\)/g, "");
  rust(bare, (text) => {
    for (const line of text.split(/\\n|\\r/)) {
      const says = line.replaceAll(HOLE, " ").trim();
      if (!/\p{L}{2,}\P{L}+\p{L}{2,}|^\p{L}+[a-z]\.$/u.test(says)) continue;
      // Names for programs.
      if (!/ /.test(says) || /^\W*[A-Z_]+ [A-Z_]+[a-z]?0?$|^device\/|^not (homed|touched|measured)$|^no picture$|^screw\u0001|^distance\u0001|^Index +\||is not valid for [A-Z_]+$|^(X-Api-Key|Content-|TF\.|FIRMWARE_|GPIO_|AUTOCAL|ANGLE REG|=====|%FS|FR4|AMS HT|seed |deepest |too (deep|high) at|HOME_RAW)|\bstep \u0001, missed|^\u0001 lines,|^(just made|Wood, 3 mm|Birch: 3 mm)$/.test(line.trim())) continue;
      // G-code and Klipper's messages, headers, and names of things in settings.
      if (/^;|^[A-Z][A-Z_]{2,}( [A-Z_0-9]+=|$)|^[A-Z]\d|[A-Z_]+=|^(GET|POST) |^[\w-]+: [\w-]+[/\w]|^HTTP|^[a-z]+(_[a-z]+)+( |$)|=%[a-z]|^\[?[a-z_]+\d? *\]?:?$|^[a-z]+ [a-z_]+_[a-z_]+$|^Unknown command:|[{}]"|^\d*[a-z_ ]+=/.test(says) && !/[a-z]{3,} [a-z]{2,} [a-z]{2,}/.test(says)) continue;
      add(line.trim());
    }
  });
}

/** And for macros: what they ask, line by line, and what is on its buttons. */
function config(text, add) {
  const hole = (is) => is.replace(/\{%[\s\S]*?%\}/g, "").replace(/\{[^{}]*\}/g, HOLE).replace(/%(\.\d)?[sdf]\b/g, HOLE);
  for (const line of text.split("\n")) {
    if (/^\s*#/.test(line)) continue;
    for (const [, key, is] of line.matchAll(/\b(TITLE|TEXT|WHAT|B)="((?:\{[^{}]*\}|[^"])*)"/g)) {
      for (const one of hole(is).split("~")) add(key === "B" ? one.split("|")[0].replace(/^\u0001(?=\p{Lu})/u, "") : one);
    }
    // What is told apart in the middle of one, or is in a list.
    for (const [, is] of line.matchAll(/'([^']*)'/g)) if (/^[A-Z][a-z' ]+ .*[a-z)]$|^%s: |^(stops|does not stop) /.test(is)) add(hole(is));
    for (const [, is] of line.matchAll(/^\s*M118 (.*)$/g)) add(hole(is).replace(/\s*M0$/, ""));
  }
}

/** What is put into the middle of others, and is too short to be told from a name in the source. */
const WORDS = {
  app: ["Lists", "nozzle", "bed", "chamber", "belt", "table", "print", "head", "left", "right", "front", "back", "white", "black", "grey", "red", "orange", "yellow", "green", "blue", "purple", "pink", "brown", "clear", "silk", "matte", "minutes", "{1} min", "{1} h", "{1} m", "the filament", "the print", "the file", "off", "on",
    "nothing loaded", "all made", "held back", "the head", "the tool", "the mainboard", "the table", "the bed", "being made", "need you", "needs you", "at work", "free", "resting", "not answering", "this printer",
    "1 part", "{1} parts", "1 thing", "{1} things", "1 print", "{1} prints", "1 time", "{1} times", "{1} of {2}",
    "mm to the right", "mm to the back, or the bed to the front", "mm up, or the bed down", "front left corner", "front right corner", "back left corner", "back right corner", "mm to the left", "mm to the front", "mm up", "mm down", "mm in, towards the nozzle", "mm out", "mm up the frame", "mm forward, taking away what is on it", "mm against the clock, seen from above",
    "push the tool to the {1} {2} corner", "push the tool all the way to the {1}", ...["head", "tool"].flatMap((it) => [`push the ${it} to the {1} {2} corner, and turn Z {3}`, `push the ${it} all the way to the {1}, and turn Z {2}`]), "sparkle", "glow", "marble", "wood", "carbon", "behind", "in front", "the needle", "needle", "the jig", "drill", "end mill", "ball nose", "V-bit", "any", "done", "Mill", "Pick and place",
    "{1} kinds", "{1} files", "1 piece", "{1} pieces", "{1} models", "1 model", "{1} changed", "{1} switch", "Nozzle {1} °C", "Bed {1} °C", "Nozzle, °C", "Bed, °C", "Nozzle {1} °C. Check the sensor's wire", "1 change", "about {1}", "how is the mainboard connected?", "keep it", "{1} boards", "1 board", "{1} tapes", "1 tape", "for {1}", "release {1}", "{1} release {2}",
    // What Cura calls how fine it prints.
    "Ultra", "Super", "Dynamic", "Standard", "Low", "Fine", "Draft", "Extra Fine", "Extra Fast", "Fast", "Extra Coarse", "Coarse"],
  screen: ["bed", "belt", "nozzle", "print", "upper", "lower", "loose", "tight", "loosen", "tighten", "Put it back", "the nozzle", "the bed", "The nozzle", "The bed", "silk", "matte"],
};

/** What is called so everywhere, and what only programs read. */
const NAMES = new Set(["Deutsch", "Italiano", "Polski", "English", "Cura", "Snapmaker", "Bambu Lab", "Bambu Studio", "Prusa", "Escape", "Enter", "Backspace", "True", "False", "Relationship", "Type", "Target", "Reference", "Value", "CORE One", "CORE One L", "Source: SOURCE"]);

/** All that is said: `{ app, screen }`, each a list in the order of the source. */
export function all(root) {
  const read = (file) => readFileSync(join(root, file), "utf8");
  const into = () => {
    const found = new Set();
    const add = (text) => {
      for (const one of sentences(text.replace(/\s+/g, " ").trim())) {
        let k = 0;
        // What stands before or after a sentence of its own is one by itself.
        const bare = /[.?!…]/.test(one) ? one.replace(/^\u0001 (?=\p{Lu})/u, "").replace(/(?<=[.?!…])[ \u0001]+$/, "") : one;
        const is = counted(bare).is.replace(/\u0001/g, () => `{${++k}}`);
        // Colours, materials, names and what is meant for programs are the same everywhere.
        if (/^#[0-9a-f]{6}$|^RESPOND |\.(json|stl|slicer)$|^[A-Z]{2,4}(: \{1\})?$|^(primary|small muted english|no room to say .*)$/.test(is)) continue;
        if (/^padding-|^(rgb|translate)\(|\bmonospace$|\bsans-serif$|^\((prefers|min-width)|^(input|textarea), |^;|^G9\d|^(tapes|marks|bases|drills|core|step\/|bottom:|pid-|gpio)[.{]?\{|^\w+\.\{1\}|^expansion_joints|^step\/|^bottom:|^pid-|\\b$|^first_layer_bed|^(small muted|muted small|small|muted) |^AutoCAD/.test(is)) continue;
        if (NAMES.has(is) || /^(EPCOS|NTC|ATC|Honeywell|SliceEngineering|TDK|PT100|Generic) ?\w* ?.*\d/.test(is)) continue;
        if (/\p{L}{2,}/u.test(is.replace(/\{\d+\}|<\/?\d+\/?>/g, " "))) found.add(is);
      }
    };
    return { found, add };
  };
  const app = into(), screen = into();
  WORDS.app.forEach(app.add);
  WORDS.screen.forEach(screen.add);
  const page = read("web/shop-app/index.html").replace(/<(script|style)[\s\S]*?<\/\1>/g, "");
  script(`(${JSON.stringify(page)})`, app.add);
  const APP = ["app.js", "prusa.js", "relay.js", "setup.js", "assembly.js", "macros.js", "book.js", "scan.js", "tapes.js"].map((file) => `web/shop-app/${file}`);
  // The slicers are pages of their own, which the app puts into another language, too.
  const SLICERS = ["web/slicer/prepare.js", "web/slicer/given.js", "web/slicer/threemf.js", "web/slicer/parts.js", "web/slicer/heights.js", "web/slicer/frame.js", ...["dom", "paint", "scene", "settings", "tools", "view"].map((it) => `web/slicer/cura/${it}.js`), "web/mill/screen.js", "web/mill/models.js", "web/board/screen.js", "web/board/files.js", "web/cutter/screen.js", "web/cutter/drawing.js", "web/step/reader.js", "web/step/worker.js"];
  for (const file of [...APP, ...SLICERS]) script(read(file), app.add);
  script(`(${JSON.stringify(read("web/slicer/prepare.html").replace(/<(script|style)[\s\S]*?<\/\1>/g, ""))})`, app.add);
  const rusts = (crate) => readdirSync(join(root, "crates", crate, "src")).sort().filter((it) => it.endsWith(".rs")).map((it) => `crates/${crate}/src/${it}`);
  const FIRMWARE = [...["sight", "access", "shop", "tape"].map((it) => `crates/hs-shop/src/${it}.rs`), ...["lib", "link", "bambu", "moonraker", "prusa"].map((it) => `crates/hs-relay/src/${it}.rs`), ...["hs-board", "hs-mill", "hs-cut", "hs-macro"].flatMap(rusts)]
    // What is wrong with the code of a macro is in English, as that is.
    .filter((it) => !/hs-macro\/src\/(filters|eval|parse|value|printer)\.rs$|\/tests?\.rs$/.test(it));
  for (const file of FIRMWARE) firmware(read(file), app.add);
  for (const file of ["panel.rs", "words.rs"]) rust(read(`crates/hs-screen/src/${file}`), screen.add);
  const from = "tools/printers/prusa";
  for (const file of readdirSync(join(root, from)).sort()) if (file.endsWith(".cfg")) config(read(`${from}/${file}`), screen.add);
  return { app: [...app.found], screen: [...screen.found] };
}
