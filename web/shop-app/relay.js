// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers that keep their maker's firmware (docs/relay.md): which one it is, how it is reached,
// and what to switch on at the printer. Fetched from a device that speaks to such printers when
// somebody adds one; it runs beside app.js and uses what is there. It also takes the G-code out
// of the `.gcode.3mf` that slicers for Bambu Lab's printers write.

globalThis.hsRelay = (() => {
  "use strict";

  let printers = [], made = null; // What is being set up.
  const OTHER = "Another one with Klipper";
  const field = (id, label, more = "", hint = "") => `<label class="field"><span>${label}</span><input type="text" id="re-${id}" value="${esc(made[id])}" autocomplete="off" autocapitalize="off" spellcheck="false" ${more}>${hint ? `<span style="margin:.3rem 0 0">${hint}</span>` : ""}</label>`;
  const pick = (key, label, all) => `<div><p>${label}</p><div class="kinds" style="margin:.5rem 0 .2rem" role="group" aria-label="${label}">${all.map(([value, words]) => `<button data-act="relay-pick" data-key="${key}" data-value="${value}" aria-pressed="${String(made[key]) === String(value)}">${words}</button>`).join("")}</div></div>`;
  const isBambu = () => made.speaks === "bambu";
  /** Whether the cable is another printer's already. */
  const cableTaken = () => shop.stations.some((s, k) => s.own && s.relay?.cable && k !== made.i);

  function which() {
    if (!made) return null;
    const of = (maker) => printers.filter((p) => p.model.startsWith(maker)).map((p) => `<button style="width:100%;text-align:left" data-act="relay-which" data-model="${esc(p.model)}">${esc(p.model.slice(maker.length + 1))}</button>`).join("");
    return `${heading("Which printer is it?", "Cancel")}<p class="muted">It keeps its own firmware. This device gives it what to print, and says how that goes.</p>
      <h2>Snapmaker</h2><div class="group" style="margin:0">${of("Snapmaker")}</div><h2>Bambu Lab</h2><div class="group" style="margin:0">${of("Bambu Lab")}</div>
      <h2>Others</h2><div class="group" style="margin:0"><button style="width:100%;text-align:left" data-act="relay-which" data-model="">${OTHER}<p class="muted small">It has Moonraker, as with Mainsail or Fluidd</p></button></div>`;
  }

  function how() {
    if (!made) return null;
    const way = (value, title, text, off = "") => `<button class="card" style="display:block;width:100%;text-align:left;margin:.8rem 0 0" data-act="relay-way" data-way="${value}" ${off ? "disabled" : ""}><h3>${title}</h3><p class="muted small" style="margin-top:.3rem">${off || text}</p></button>`;
    return `${heading("How is it connected?")}
      ${way("cable", "With a USB cable", "Safest. The printer is on no network: only this device reaches it, and it does not reach the internet.", cableTaken() ? "There is a printer on this device's cable already. Another one needs a device of its own." : "")}
      ${way("network", "Over your Wi-Fi", "Easiest. But whatever else is on your Wi-Fi can reach the printer too.")}`;
  }

  /** What to do at the printer, before this device can reach it. */
  function steps() {
    if (made.way === "cable") return ["Plug the cable into this device's USB socket and into the printer's, where a USB stick would go.", "Switch the printer's own Wi-Fi off, on its screen. While that is on, others can reach it past this device."];
    if (isBambu()) return ["On the printer's screen, open the network settings and switch on <strong>LAN Only</strong>.", "Switch on <strong>Developer Mode</strong> there, too. Without it the printer does not print what others send.", "Bambu's cloud and its Handy app do not work while these are on. Switch them off again, and all is as before."];
    return ["Have the printer on the same Wi-Fi as this device. Its address is on its screen, in the network settings."];
  }

  function details() {
    if (!made) return null;
    const printer = printers.find((p) => p.model === made.model), nozzles = printer?.nozzles || [0.2, 0.4, 0.6, 0.8];
    const slots = isBambu() ? [[0, "The holder"], ...[1, 2, 3, 4].map((n) => [n, `AMS ${n}`])] : printer?.heads > 1 ? [[0, "As the file says"], ...Array.from({ length: printer.heads }, (_, n) => [n + 1, `Head ${n + 1}`])] : null;
    const ready = made.nozzle && (!slots || made.slot !== "") && (made.way === "cable" || made.host.trim()) && (!isBambu() || (made.serial.trim() && made.code.trim())) && (printer || (made.model.trim() && ["wide", "deep", "high"].every((k) => Number(made[k].replace(",", ".")) > 0)));
    return `${heading(esc(printer ? made.model : "Your printer"))}
      <ol class="small" style="padding-left:1.2rem;margin:.6rem 0 1.1rem">${steps().map((s) => `<li style="margin:.4rem 0">${s}</li>`).join("")}</ol>
      ${made.way === "cable" ? "" : field("host", "Its address", `inputmode="${isBambu() ? "decimal" : "url"}" placeholder="192.168.1.40"`, "Have your router always give it the same one, or it is not found after a while.")}
      ${isBambu() ? field("code", "Access code", 'maxlength="64"', "Beside LAN Only on its screen") + field("serial", "Serial number", 'maxlength="32" autocapitalize="characters"', "In its settings, under Device. With it nobody else can pass for this printer.") : ""}
      ${printer ? "" : `${field("model", "Its model, as your slicer calls it", 'maxlength="60"', "In a file from the slicer it is after “printer_model =”")}<div class="row" style="align-items:end">${field("wide", "Width, mm", 'inputmode="decimal"')}${field("deep", "Depth, mm", 'inputmode="decimal"')}${field("high", "Height, mm", 'inputmode="decimal"')}</div>`}
      ${!isBambu() && made.way === "network" && !printer ? field("code", "API key, if it asks for one", 'maxlength="64"') : ""}
      ${pick("nozzle", "Its nozzle", nozzles.map((n) => [n, `${n} mm`]))}
      ${slots ? `<div style="margin-top:.8rem">${pick("slot", isBambu() ? "Its filament comes from" : "It prints with", slots)}${isBambu() || made.slot === "" || made.slot === "0" ? "" : `<p class="muted small">Whichever head a file was sliced for, that one prints it.</p>`}</div>` : ""}
      <div style="margin-top:.8rem">${field("name", "What do you call it?", 'maxlength="60"')}</div>
      ${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : ""}
      <div class="actions"><button class="main" data-act="relay-save" ${ready && !made.busy ? "" : "disabled"}>${made.i === null ? "Add it" : "Save"}</button></div>`;
  }

  /** Whether it answers, as soon as it does. */
  function found() {
    const station = made && shop.stations[made.i], beyond = station?.live.beyond;
    if (!beyond) return null;
    if (beyond.there) return `${heading(`${esc(station.name)} is there`)}<p class="muted">Add a file that was sliced for it, and it goes to the printer as soon as that is free.</p>`;
    // What it says from before this was set up is of no use.
    const late = Date.now() - made.since > 3000 && beyond.says;
    return `${heading(late ? "It is not there yet" : "Looking for it…", "Done")}<p class="${late ? "" : "muted"}">${late ? esc(beyond.says) : "That takes a moment."}</p>${late ? `<p class="muted small" style="margin-top:.6rem">This device goes on trying.</p><div class="actions"><button class="side" data-act="relay-again">Look at its settings</button></div>` : ""}`;
  }

  which.stays = how.stays = details.stays = true;

  const wrong = ({ key, why }) => {
    const NAMES = { host: "The address", serial: "The serial number", code: made.speaks === "bambu" ? "The access code" : "The API key", size: "The size", speaks: "This device does not drive printers with a firmware of their own. It" };
    return `${NAMES[key] || key} ${{ missing: "is missing", number: "is not a number that makes sense" }[why] || "does not look right: letters, digits, dots and dashes only"}.`;
  };
  async function save() {
    const trim = (key) => made[key].trim(), printer = printers.find((p) => p.model === made.model);
    const size = printer ? printer.size : ["wide", "deep", "high"].map((k) => Number(trim(k).replace(",", ".")));
    const lines = { speaks: made.speaks, way: made.way, host: made.way === "cable" ? "" : trim("host"), serial: isBambu() ? trim("serial").toUpperCase() : "", code: trim("code"), slot: made.slot || "0", files: printer?.files || "", size: size.join(", "), nozzle_diameter: made.nozzle };
    const settings = `[relay]\n${Object.entries(lines).filter(([, v]) => v !== "").map(([k, v]) => `${k}: ${v}\n`).join("")}`;
    made.busy = true; made.wrong = "";
    try {
      const answer = await ask("setUp", { machine: made.i ?? undefined, name: short(trim("name") || trim("model")), model: short(trim("model")), cura: "", slicing: "", settings });
      if (answer?.why) { made.wrong = wrong(answer); return; }
      made.i ??= answer; made.since = Date.now();
      await look();
      trail = [];
      open(found, true);
    } catch (e) { made.wrong = e instanceof Refused ? REFUSAL[e.message] || e.message : e.message; } finally { if (made) made.busy = false; sheet?.(); }
  }

  const shortName = (model) => model.replace(/^(Bambu Lab|Snapmaker) /, "");
  Object.assign(ACTS, {
    "relay-which": ({ model }) => {
      const printer = printers.find((p) => p.model === model);
      Object.assign(made, { model, speaks: printer?.speaks || "moonraker", name: shortName(model), slot: printer && (isBambuOf(printer) || printer.heads > 1) ? "" : "0" });
      // Of Bambu Lab's none takes a network adapter.
      if (isBambu()) made.way = "network";
      open(isBambu() ? details : how);
    },
    "relay-way": ({ way }) => { made.way = way; open(details); },
    "relay-pick": ({ key, value }) => { made[key] = value; sheet?.(); },
    "relay-save": save,
    "relay-again": () => { close(true); return start(made.i); },
  });
  const isBambuOf = (printer) => printer.speaks === "bambu";
  for (const act of ["relay-which", "relay-way", "relay-pick", "relay-again"]) LOCAL.add(act);
  addEventListener("input", (e) => {
    const key = /^re-(\w+)$/.exec(e.target.id || "")?.[1];
    if (!key || !made) return;
    made[key] = e.target.value;
    // Not the field under somebody's fingers, but whether there is enough to go on.
    const button = document.querySelector('[data-act="relay-save"]'), page = document.createElement("template");
    page.innerHTML = details();
    if (button) button.disabled = page.content.querySelector('[data-act="relay-save"]').disabled;
  });

  async function start(i) {
    printers = JSON.parse(await slicerText("relay.json")).printers;
    made = { i, model: "", speaks: "", way: "", host: "", serial: "", code: "", slot: "", nozzle: "", name: "", wide: "", deep: "", high: "", wrong: "", busy: false, since: 0 };
    if (i === null) return open(which);
    const station = shop.stations[i], settings = await ask("settings", { machine: i });
    for (const [, key, value] of settings.matchAll(/^(\w+): *(.*)$/gm)) if (key in made) made[key] = value;
    const [, wide, deep, high] = /^size: *([\d.]+), *([\d.]+), *([\d.]+)/m.exec(settings) || [];
    Object.assign(made, { model: station.model, name: station.name, nozzle: /^nozzle_diameter: *([\d.]+)/m.exec(settings)?.[1] || "", wide, deep, high });
    open(details);
  }

  /** The G-code of each plate in a `.gcode.3mf`, as files. */
  async function plates(file) {
    const { unzip } = await script("assembly.js", "hsAssembly"), inside = unzip(new Uint8Array(await file.arrayBuffer()));
    const all = [...inside.keys()].map((name) => [name, /^Metadata\/plate_(\d+)\.gcode$/.exec(name)?.[1]]).filter(([, number]) => number).sort(([, a], [, b]) => a - b);
    if (!all.length) throw new Error("There is no sliced plate in it. In the slicer, slice it first and export the sliced file");
    const name = file.name.replace(/(\.gcode)?\.3mf$/i, "");
    return Promise.all(all.map(async ([of, number]) => new File([await inside.get(of)()], `${name}${all.length > 1 ? ` ${number}` : ""}.gcode`)));
  }
  return { open: start, plates };
})();
