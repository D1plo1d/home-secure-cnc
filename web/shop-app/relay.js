// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Printers that keep their maker's firmware (docs/relay.md): which one it is, how it is reached,
// and what to switch on at the printer. Fetched from a device that speaks to such printers when
// somebody adds one; it runs beside app.js and uses what is there. It also takes the G-code out
// of the `.gcode.3mf` that slicers for Bambu Lab's printers write, and makes what one of Prusa's
// gets on a USB stick, so that it finds this device and knows it.

globalThis.hsRelay = (() => {
  "use strict";

  let printers = [], made = null; // What is being set up.
  const OTHER = "Another one with Klipper";
  const field = (id, label, more = "", hint = "") => `<label class="field"><span>${label}</span><input type="text" id="re-${id}" value="${esc(made[id])}" autocomplete="off" autocapitalize="off" spellcheck="false" ${more}>${hint ? `<span style="margin:.3rem 0 0">${hint}</span>` : ""}</label>`;
  const pick = (key, label, all) => `<div><p>${label}</p><div class="kinds" style="margin:.5rem 0 .2rem" role="group" aria-label="${label}">${all.map(([value, words]) => `<button data-act="relay-pick" data-key="${key}" data-value="${value}" aria-pressed="${String(made[key]) === String(value)}">${words}</button>`).join("")}</div></div>`;
  const isBambu = () => made.speaks === "bambu", isPrusa = () => made.speaks === "prusa";
  const called = (printer) => printer.name || printer.model.replace(/^(Bambu Lab|Snapmaker) /, "");
  /** Whether the cable is another printer's already. */
  const cableTaken = () => shop.stations.some((s, k) => s.own && s.relay?.cable && k !== made.i);

  function which() {
    if (!made) return null;
    const of = (maker) => printers.filter((p) => p.model.startsWith(maker) || p.speaks === maker).map((p) => `<button style="width:100%;text-align:left" data-act="relay-which" data-model="${esc(p.model)}">${esc(called(p))}</button>`).join("");
    return `${heading("Which printer is it?", "Cancel")}<p class="muted">It keeps its own firmware. This device gives it what to print, and says how that goes.</p>
      <h2>Snapmaker</h2><div class="group" style="margin:0">${of("Snapmaker")}</div><h2>Bambu Lab</h2><div class="group" style="margin:0">${of("Bambu Lab")}</div>
      <h2>Prusa</h2><div class="group" style="margin:0">${of("prusa")}</div>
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
    if (isPrusa()) return ["Have the printer on the same Wi-Fi or network cable as this device, and a USB stick at hand. It gets two small files from here.", "It keeps Prusa's firmware, and nothing on it is opened. It is no longer in Prusa Connect while it is here: one or the other."];
    if (isBambu()) return ["On the printer's screen, open the network settings and switch on <strong>LAN Only</strong>.", "Switch on <strong>Developer Mode</strong> there, too. Without it the printer does not print what others send.", "Bambu's cloud and its Handy app do not work while these are on. Switch them off again, and all is as before."];
    return ["Have the printer on the same Wi-Fi as this device. Its address is on its screen, in the network settings."];
  }

  function details() {
    if (!made) return null;
    const printer = printers.find((p) => p.model === made.model), nozzles = printer?.nozzles || [0.2, 0.4, 0.6, 0.8];
    const slots = isPrusa() ? printer.heads > 1 && [[0, "As the file says"], ...Array.from({ length: printer.heads }, (_, n) => [n + 1, `${printer.model.includes("MMU") ? "MMU slot" : "Tool"} ${n + 1}`])] : isBambu() ? [[0, "The holder"], ...[1, 2, 3, 4].map((n) => [n, `AMS ${n}`])] : printer?.heads > 1 ? [[0, "As the file says"], ...Array.from({ length: printer.heads }, (_, n) => [n + 1, `Head ${n + 1}`])] : null;
    const ready = made.nozzle && (!slots || made.slot !== "") && (made.way === "cable" || isPrusa() || made.host.trim()) && (!isBambu() || (made.serial.trim() && made.code.trim())) && (printer || (made.model.trim() && ["wide", "deep", "high"].every((k) => Number(made[k].replace(",", ".")) > 0)));
    return `${heading(esc(printer ? called(printer) : "Your printer"))}
      <ol class="small" style="padding-left:1.2rem;margin:.6rem 0 1.1rem">${steps().map((s) => `<li style="margin:.4rem 0">${s}</li>`).join("")}</ol>
      ${made.way === "cable" || isPrusa() ? "" : field("host", "Its address", `inputmode="${isBambu() ? "decimal" : "url"}" placeholder="192.168.1.40"`, "Have your router always give it the same one, or it is not found after a while.")}
      ${isBambu() ? field("code", "Access code", 'maxlength="64"', "Beside LAN Only on its screen") + field("serial", "Serial number", 'maxlength="32" autocapitalize="characters"', "In its settings, under Device. With it nobody else can pass for this printer.") : ""}
      ${printer ? "" : `${field("model", "Its model, as your slicer calls it", 'maxlength="60"', "In a file from the slicer it is after “printer_model =”")}<div class="row" style="align-items:end">${field("wide", "Width, mm", 'inputmode="decimal"')}${field("deep", "Depth, mm", 'inputmode="decimal"')}${field("high", "Height, mm", 'inputmode="decimal"')}</div>`}
      ${!isBambu() && made.way === "network" && !printer ? field("code", "API key, if it asks for one", 'maxlength="64"') : ""}
      ${pick("nozzle", "Its nozzle", nozzles.map((n) => [n, `${n} mm`]))}
      ${slots ? `<div style="margin-top:.8rem">${pick("slot", isBambu() ? "Its filament comes from" : "It prints with", slots)}${isBambu() || made.slot === "" || made.slot === "0" ? "" : `<p class="muted small">Whichever ${isPrusa() ? "tool" : "head"} a file was sliced for, that one prints it.</p>`}</div>` : ""}
      <div style="margin-top:.8rem">${field("name", "What do you call it?", 'maxlength="60"')}</div>
      ${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : ""}
      <div class="actions"><button class="main" data-act="relay-save" ${ready && !made.busy ? "" : "disabled"}>${made.i === null ? "Add it" : "Save"}</button></div>`;
  }

  // ------------------------------------------- what one of Prusa's gets on a USB stick

  const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
  const bytesOf = (text) => Uint8Array.from(text.match(/../g) || [], (pair) => parseInt(pair, 16));
  const LETTERS = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
  /** What it says so that this device knows it: 20 letters is as much as it takes. */
  function word() {
    let out = "";
    // Those that would come up more often than others are thrown away.
    while (out.length < 20) for (const b of crypto.getRandomValues(new Uint8Array(32))) if (b < 4 * LETTERS.length && out.length < 20) out += LETTERS[b % LETTERS.length];
    return out;
  }

  /** One thing of DER: `kind`, and what is in it. */
  function der(kind, ...parts) {
    const inside = parts.flatMap((part) => [...part]), len = inside.length;
    return [kind, ...(len < 128 ? [len] : len < 256 ? [0x81, len] : [0x82, len >> 8, len & 255]), ...inside];
  }
  // A number is never negative here, and has no zeros before it that it does not need.
  const number = (bytes) => { let from = 0; while (from < bytes.length - 1 && !bytes[from]) from += 1; const rest = [...bytes.slice(from)]; return der(2, rest[0] > 127 ? [0, ...rest] : rest); };
  /** A key, and a certificate for it by itself with that address as its name. The printer takes only this one. */
  async function certificate(address) {
    const EC = { name: "ECDSA", namedCurve: "P-256" }, pair = await crypto.subtle.generateKey(EC, true, ["sign", "verify"]);
    const jwk = await crypto.subtle.exportKey("jwk", pair.privateKey), key = Uint8Array.from(atob(jwk.d.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
    const text = (kind, words) => der(kind, new TextEncoder().encode(words)), oid = (...bytes) => der(6, bytes);
    const how = der(0x30, oid(0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2)), name = der(0x30, der(0x31, der(0x30, oid(0x55, 4, 3), text(0x0c, address))));
    // The printer looks at the days. It is for as long as somebody has it there.
    const days = der(0x30, text(0x17, "200101000000Z"), text(0x17, "491231235959Z"));
    const facts = der(0x30, der(0xa0, der(2, [2])), number(crypto.getRandomValues(new Uint8Array(12))), how, name, days, name, new Uint8Array(await crypto.subtle.exportKey("spki", pair.publicKey)));
    const signed = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, pair.privateKey, new Uint8Array(facts)));
    return { key: hex(key), certificate: hex(der(0x30, facts, how, der(3, [0], der(0x30, number(signed.slice(0, 32)), number(signed.slice(32)))))) };
  }

  /** As the printer reads it. */
  const forStick = () => `[service::connect]\nhostname = ${made.host}\nport = ${made.port}\ntls = 1\ncustom_cert = 1\ntoken = ${made.code}\n`;
  const FILES = { ini: ["prusa_printer_settings", () => new TextEncoder().encode(forStick())], der: ["connect", () => bytesOf(made.certificate)] };

  function stick() {
    const station = made && shop.stations[made.i];
    if (!station) return null;
    const here = station.live.beyond?.here || "", file = (key, name) => `<button class="side" style="width:100%;margin-top:.5rem" data-act="relay-stick" data-file="${key}">${made.saved.includes(key) ? "✓ " : ""}${name}</button>`;
    if (station.live.beyond?.there) return found();
    if (!made.certificate) return `${heading("One moment…", "Done")}<p class="muted">${here ? "Making what the printer knows this device by." : "Finding out this device's own address."}</p>${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : ""}`;
    return `${heading("Two files for a USB stick", "Done")}
      <ol class="small" style="padding-left:1.2rem;margin:.6rem 0 1.1rem">
        <li style="margin:.4rem 0">Save both of these on the stick, not in a folder and with these names.${file("ini", "prusa_printer_settings.ini")}${file("der", "connect.der")}</li>
        <li style="margin:.8rem 0 .4rem">Put the stick into the printer. Leave it there: the files to print go on it, too.</li>
        <li style="margin:.4rem 0">On its screen: <strong>Settings</strong>, <strong>Network</strong>, <strong>Prusa Connect</strong>, <strong>Load Settings</strong>. Then switch <strong>Connect</strong> on there.</li>
        <li style="margin:.4rem 0">Delete both files from the stick when it is found. Whoever has them could pass for this printer.</li></ol>
      <p class="muted small">Do not press “Add Printer to Connect”. Have your router always give this device the same address, ${esc(made.host)}: the printer looks for it there.</p>
      ${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : `<p class="small" style="margin-top:.8rem" role="status">${station.live.beyond?.says && Date.now() - made.since > 3000 ? esc(station.live.beyond.says) : "Waiting for the printer…"}</p>`}`;
  }
  stick.stays = true;

  /** Once this device knows its own address, what it shows the printer is made for that. */
  let making = false;
  async function forAddress() {
    if (making || !made || !isPrusa() || made.i === null) return;
    const here = shop.stations[made.i]?.live.beyond?.here;
    if (!here || (made.certificate && made.host === here)) return;
    making = true;
    try {
      Object.assign(made, { host: here, saved: [] }, await certificate(here));
      await write();
    } catch (e) { made.wrong = e.message; made.certificate = ""; } finally { making = false; sheet?.(); }
  }
  /** Looks for that until the printer is there, or somebody has closed this. */
  async function awaits() {
    const mine = made;
    while (made === mine && sheet && drawn_ === stick) { await forAddress(); await new Promise((r) => setTimeout(r, 700)); }
  }

  /** Whether it answers, as soon as it does. */
  function found() {
    const station = made && shop.stations[made.i], beyond = station?.live.beyond;
    if (!beyond) return null;
    if (beyond.there) return `${heading(`${esc(station.name)} is there`)}<p class="muted">Add a file that was sliced for it, and it goes to the printer as soon as that is free.</p>${isPrusa() ? `<p class="small" style="margin-top:.6rem">Now delete prusa_printer_settings.ini and connect.der from the USB stick. The printer has copied them.</p>` : ""}`;
    // What it says from before this was set up is of no use.
    const late = Date.now() - made.since > 3000 && beyond.says;
    return `${heading(late ? "It is not there yet" : "Looking for it…", "Done")}<p class="${late ? "" : "muted"}">${late ? esc(beyond.says) : "That takes a moment."}</p>${late ? `<p class="muted small" style="margin-top:.6rem">This device goes on trying.</p><div class="actions"><button class="side" data-act="relay-again">Look at its settings</button></div>` : ""}`;
  }

  which.stays = how.stays = details.stays = true;

  const wrong = ({ key, why }) => {
    const NAMES = { host: "The address", serial: "The serial number", code: made.speaks === "bambu" ? "The access code" : "The API key", size: "The size", speaks: "This device does not drive printers with a firmware of their own. It" };
    return `${NAMES[key] || key} ${{ missing: "is missing", number: "is not a number that makes sense" }[why] || "does not look right: letters, digits, dots and dashes only"}.`;
  };
  /** Tells the device all of it. What is wrong with it comes back in words. */
  async function write() {
    const trim = (key) => made[key].trim(), printer = printers.find((p) => p.model === made.model);
    const size = printer ? printer.size : ["wide", "deep", "high"].map((k) => Number(trim(k).replace(",", ".")));
    const lines = { speaks: made.speaks, way: made.way, host: made.way === "cable" ? "" : trim("host"), port: isPrusa() ? made.port : "", serial: isBambu() ? trim("serial").toUpperCase() : "", code: trim("code"), key: isPrusa() ? made.key : "", certificate: isPrusa() ? made.certificate : "", slot: made.slot || "0", files: printer?.files || "", size: size.join(", "), nozzle_diameter: made.nozzle };
    const settings = `[relay]\n${Object.entries(lines).filter(([, v]) => v !== "").map(([k, v]) => `${k}: ${v}\n`).join("")}`;
    const answer = await ask("setUp", { machine: made.i ?? undefined, name: short(trim("name") || trim("model")), model: short(trim("model")), cura: "", slicing: "", settings });
    if (answer?.why) { made.wrong = wrong(answer); return false; }
    made.i ??= answer; made.since = Date.now();
    await look();
    return true;
  }
  async function save() {
    made.busy = true; made.wrong = "";
    try {
      // Every printer comes to a place of its own.
      if (isPrusa()) { made.code ||= word(); made.port ||= String(20000 + crypto.getRandomValues(new Uint16Array(1))[0] % 20000); }
      if (!await write()) return;
      trail = [];
      open(isPrusa() ? stick : found, true);
      if (isPrusa()) awaits();
    } catch (e) { made.wrong = e instanceof Refused ? REFUSAL[e.message] || e.message : e.message; } finally { if (made) made.busy = false; sheet?.(); }
  }

  Object.assign(ACTS, {
    "relay-which": ({ model }) => {
      const printer = printers.find((p) => p.model === model);
      Object.assign(made, { model, speaks: printer?.speaks || "moonraker", name: printer ? called(printer).replace(/(,| and ).*$/, "") : model, slot: printer && (isBambuOf(printer) || printer.heads > 1) ? "" : "0" });
      // Of Bambu Lab's none takes a network adapter.
      if (isBambu() || isPrusa()) made.way = "network";
      open(isBambu() || isPrusa() ? details : how);
    },
    "relay-way": ({ way }) => { made.way = way; open(details); },
    "relay-pick": ({ key, value }) => { made[key] = value; sheet?.(); },
    "relay-save": save,
    "relay-stick": async ({ file }) => {
      const [name, make] = FILES[file], answer = await askPage({ picture: make(), name, how: "save" });
      if (answer?.length) throw new Refused("old page");
      if (!made.saved.includes(file)) made.saved.push(file);
      sheet?.();
    },
    "relay-again": () => { close(true); return start(made.i); },
  });
  const isBambuOf = (printer) => printer.speaks === "bambu";
  for (const act of ["relay-which", "relay-way", "relay-pick", "relay-stick", "relay-again"]) LOCAL.add(act);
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
    made = { i, model: "", speaks: "", way: "", host: "", serial: "", code: "", port: "", key: "", certificate: "", saved: [], slot: "", nozzle: "", name: "", wide: "", deep: "", high: "", wrong: "", busy: false, since: 0 };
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
