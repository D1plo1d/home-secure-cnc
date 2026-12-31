// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The macros of a printer, for a person to run, a line of G-code that somebody types, and what
// the printer says to that. Fetched from the device when somebody opens it.

globalThis.hsMacros = (() => {
  "use strict";

  /** What a printer calls by itself, or a file does: nobody would press these. */
  const OWN = /^(_.*|PAUSE|RESUME|CANCEL_PRINT|START_PRINT|END_PRINT|PRINT_START|PRINT_END|[GMT]\d.*|SET_\w+|BED_MESH_\w+)$/i;

  /** What is known of each: its name, what it is for, and what it may be told, with what it takes if it is not. */
  function read(settings) {
    const all = [];
    for (const [, name, body] of settings.matchAll(/^\[gcode_macro\s+([^\]]+)\]([^]*?)(?=^\[|$(?![^]))/gm)) {
      if (OWN.test(name.trim())) continue;
      const takes = new Map();
      for (const [, dot, quoted, rest] of body.matchAll(/\bparams(?:\.(\w+)|\[\s*['"](\w+)['"]\s*\])([^%}]*)/g)) {
        const key = (dot || quoted).toUpperCase(), usual = /\|\s*default\(\s*(['"]?)([^'")]*)\1/.exec(rest)?.[2];
        if (!takes.get(key)) takes.set(key, usual ?? "");
      }
      all.push({ name: name.trim(), takes: [...takes] });
    }
    // An accelerometer can find that out.
    if (/^\[resonance_tester\]/m.test(settings)) all.push({ name: "SHAPER_CALIBRATE", says: "Find out how the head shakes", takes: [["AXIS", ""]] });
    if (/^\[phase_stepping\]/m.test(settings) && !all.some((one) => one.name === "TUNE_MOTORS")) all.push({ name: "PHASE_STEPPING_CALIBRATE", says: "Find out how uneven the motors of X and Y are", takes: [["AXIS", ""]] });
    return all;
  }
  /** `LOAD_FILAMENT` as a person would write it. */
  const plain = (name) => name.replace(/_/g, " ").trim().toLowerCase().replace(/^./, (c) => c.toUpperCase());

  let at = null, macros = [], opened = null, error = "";
  async function open(i) {
    [at, macros, opened, error] = [i, read(await ask("settings", { machine: i })), null, ""];
    globalThis.open(() => draw());
  }
  const isFree = ({ live, guide }) => !guide && ["idle", "waiting", "running", "errand"].includes(live.state);
  const TROUBLES = { "out of bounds": "It would have gone further than the printer can.", "not homed": "The printer has to find its place first: press Home.", cold: "The nozzle is too cold for that.", "too hot": "That is hotter than the printer may get.", cannot: "The printer cannot do that now.", unreadable: "The printer cannot read that.", macro: "Something in it is wrong.", "no shake": "The accelerometer says nothing that anything can be made of. Look at its plug." };
  function draw() {
    const station = shop.stations[at];
    if (!station) return "";
    const { live } = station, free = isFree(station), busy = live.state === "errand";
    const row = ({ name, says, takes }, k) => `<div><div class="row"><div class="grow"><p>${esc(says || plain(name))}</p>${takes.length ? `<button class="small muted" data-act="macro-open" data-k="${k}" aria-expanded="${opened === k}">${opened === k ? "Less" : esc(takes.map(([key]) => plain(key)).join(", "))}</button>` : ""}</div><button class="side" data-act="macro-run" data-k="${k}" ${free ? "" : "disabled"}>Run</button></div>
      ${opened === k ? takes.map(([key, usual]) => `<label class="row" style="margin-top:.5rem"><span class="grow small">${esc(plain(key))}</span><input type="text" style="width:8rem" data-takes="${esc(key)}" placeholder="${esc(usual)}" autocomplete="off" autocapitalize="off"></label>`).join("") : ""}</div>`;
    const says = (station.says || []).map((line) => (line.startsWith("!! ") ? `<p class="small danger">${esc(line.slice(3))}</p>` : `<p class="small">${esc(line)}</p>`)).join("");
    const failed = live.told?.failed && live.told.failed !== "macro" ? `<p class="small danger">${TROUBLES[live.told.failed] || "That did not work."}</p>` : "";
    return `${heading("Macros")}<p class="muted small">${live.shakes ? `${live.shakes[1] ? `The head is shaken at ${Math.round(live.shakes[1])} Hz along ${"XY"[live.shakes[0]]}` : "It finds out how the head shakes"}. That takes some minutes for each axis, and is loud.` : busy ? "Working on it." : live.state === "running" ? "It is printing. What you run comes in between two lines of that." : live.state === "waiting" ? "The print waits, and goes on from where it was." : "It stays as you leave it: what you heat stays hot, until nobody has used it for a while."}</p>
      ${macros.length ? `<div class="group" id="macros">${macros.map(row).join("")}</div>` : ""}
      <div class="group"><div><p>G-code</p><div class="row" style="margin-top:.5rem"><input type="text" id="say" placeholder="G28 X" aria-label="A line of G-code" autocomplete="off" autocapitalize="characters" spellcheck="false" style="min-width:0;flex:1"><button class="side" data-act="say" ${free ? "" : "disabled"}>Send</button></div>
        <div id="says" aria-live="polite" style="margin-top:.6rem">${says}${failed}${error ? `<p class="small danger">${esc(error)}</p>` : ""}</div></div></div>`;
  }
  async function send(line) {
    error = "";
    // The one before it may take a moment.
    for (let tries = 0; ; tries += 1) {
      try { await command(at, { say: line }); break; } catch (why) {
        if (why?.message === "busy" && tries < 20) { await new Promise((r) => setTimeout(r, 150)); continue; }
        error = why?.message === "busy" ? "The printer is busy with something else." : "That did not work."; break;
      }
    }
    await look();
  }
  return {
    open, read,
    toggle(k) { opened = opened === k ? null : k; sheet?.(); },
    run(k) {
      const { name, takes } = macros[k], told = opened === k ? takes.flatMap(([key]) => { const v = document.querySelector(`[data-takes="${key}"]`)?.value.trim(); return v ? [`${key}=${/[\s;#]/.test(v) ? `"${v.replace(/"/g, "")}"` : v}`] : []; }) : [];
      return send([name.toUpperCase(), ...told].join(" "));
    },
    say() { const field = $("say"), line = field.value.trim(); if (!line) return null; field.value = ""; field.blur(); return send(line); },
  };
})();
