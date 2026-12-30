// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A Prusa CORE One that this device drives itself, in place of Prusa's firmware (docs/prusa.md):
// what is on it, and the settings that go with that. Fetched from the device when somebody sets
// one up; it runs beside app.js and uses what is there.

globalThis.hsPrusa = (() => {
  "use strict";

  let files = null, made = null;
  const pick = (key, label, all) => `<div><p>${label}</p><div class="kinds" style="margin:.5rem 0 1rem" role="group" aria-label="${label}">${all.map(([value, words]) => `<button data-act="prusa-pick" data-key="${key}" data-value="${value}" aria-pressed="${made[key] === value}">${words}</button>`).join("")}</div></div>`;

  /** The settings, in the order in which they belong: what comes later counts. */
  function settings() {
    const { size, tools, gen, hot } = made, indx = /^indx/.test(tools);
    const names = [`core${size}${indx ? "-indx" : ""}`, "gcode", "service", ...(indx ? ["indx", "indx-offsets", "indx-find"] : tools === "mmu" ? ["mmu"] : []), ...(!indx && hot === "high" ? ["high-temp"] : [])];
    const text = names.map((name) => files[`${name}.cfg`].trim()).join("\n\n");
    return `${gen === "2" ? text.replace("# expansion_joints: 2", "expansion_joints: 2") : text}\n`;
  }
  /** What a slicer calls it. */
  const model = () => `CORE${made.size.toUpperCase()}${{ none: "", indx4: "_INDX4T", indx8: "_INDX8T", mmu: "MMU3" }[made.tools]}`;

  function what() {
    if (!made) return null;
    const indx = /^indx/.test(made.tools);
    return `${heading("A Prusa CORE One, driven by this device", "Cancel")}
      <div class="needs"><h3>Nobody has tried this on a real printer</h3><p class="small">All of it was tried in a simulation only. This device takes the place of Prusa's firmware on the main board. For that a seal on the board is broken, for good. Prusa's firmware can be put back from a USB stick. If you want to keep it, take a device that adds the printer as it is.</p></div>
      <div style="margin-top:1.2rem">${pick("size", "Which one is it?", [["one", "CORE One or One+"], ["onel", "CORE One L or L+"]])}
      ${made.size === "one" ? pick("gen", "Is it a One+ Gen 2?", [["1", "No"], ["2", "Yes"]]) : ""}
      ${pick("tools", "What changes its filament?", [["none", "Nothing"], ["indx4", "INDX, 4 tools"], ["indx8", "INDX, 8 tools"], ["mmu", "MMU3"]])}
      ${indx ? "" : pick("hot", "Its hotend", [["usual", "The usual one"], ["high", "The one for 400 °C"]])}
      <label class="field"><span>What do you call it?</span><input type="text" id="pr-name" value="${esc(made.name)}" maxlength="60" autocomplete="off"></label></div>
      ${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : ""}
      <div class="actions"><button class="main" data-act="prusa-save" ${made.busy ? "disabled" : ""}>Add it</button></div>`;
  }

  /** What there is to do then, in this order. */
  function next() {
    if (!made) return null;
    const indx = /^indx/.test(made.tools), large = made.size === "onel", can = [
      `The main board gets its new firmware from a USB stick. PrintSpool's docs/prusa.md says how to make that file, and how to put it on.`,
      ...(large || indx ? ["Put Prusa's own firmware file, of the version that the printer had last, on this device's card as PRUSA/FIRMWARE.BBF. Some of its boards only listen to somebody who has it."] : []),
      "Connect this device to the printer's USB socket.",
      ...(large ? ["Its bed is on mains power. Before anything else, heat it to 40 °C, pull the USB cable next to the plug, and see that the bed goes off within some seconds. If it does not, switch the printer off and do not use it like this."] : []),
      `Under Macros: <strong>Self test</strong>, then <strong>Corexy home calibrate</strong>${indx ? ", <strong>Indx dock find</strong>, <strong>Indx bin find</strong> and <strong>Measure nozzles</strong>" : ""}.`,
      "Stay beside its first prints.",
    ];
    return `${heading("What comes next", "Done")}<ol class="small" style="padding-left:1.2rem;margin:.6rem 0 1.1rem">${can.map((one) => `<li style="margin:.6rem 0">${one}</li>`).join("")}</ol>`;
  }
  /** One that is there: its name, and all of its settings as they are. No other page knows what is in them. */
  function change() {
    if (!made) return null;
    return `${heading(esc(shop.stations[made.i]?.name || "Settings"), "Cancel")}
      <label class="field"><span>What do you call it?</span><input type="text" id="pr-name" value="${esc(made.name)}" maxlength="60" autocomplete="off"></label>
      <label class="field"><span>Its settings, as in Klipper's printer.cfg</span><textarea id="pr-text" rows="16" spellcheck="false" autocapitalize="none" autocomplete="off" style="width:100%;font:.8rem/1.45 ui-monospace,Menlo,monospace;border:0;border-radius:.7rem;padding:.7rem;background:var(--sunk);color:inherit">${esc(made.text)}</textarea></label>
      <p class="muted small">What was measured on it is in here, too. If something was added to the printer, or taken off, remove it here and add it again.</p>
      ${made.wrong ? `<p class="danger" role="alert">${esc(made.wrong)}</p>` : ""}
      <div class="actions"><button class="main" data-act="prusa-change" ${made.busy ? "disabled" : ""}>Save</button></div>`;
  }
  what.stays = next.stays = change.stays = true;

  /** Tells the device. What is wrong comes back in words; else nothing. */
  async function tell(what) {
    Object.assign(made, { busy: true, wrong: "" });
    try {
      const answer = await setUp({ machine: made.i, name: short(made.name.trim() || "CORE One"), cura: "", slicing: "", ...what });
      if (answer?.why) made.wrong = `Something in its settings does not make sense: ${answer.section || ""} ${answer.key || ""} (${answer.why}).`; else await look();
    } catch (e) { made.wrong = e instanceof Refused ? REFUSAL[e.message] || e.message : e.message; } finally { made.busy = false; }
    return !made.wrong;
  }

  Object.assign(ACTS, {
    "prusa-pick": ({ key, value }) => { made[key] = value; sheet?.(); },
    "prusa-save": async () => { if (await tell({ model: model(), settings: settings() })) open(next, true); else sheet?.(); },
    "prusa-change": async () => {
      if (await tell({ model: shop.stations[made.i].model, settings: made.text })) { close(); toast("Saved"); } else sheet?.();
    },
  });
  LOCAL.add("prusa-pick");
  addEventListener("input", (e) => { const key = { "pr-name": "name", "pr-text": "text" }[e.target.id]; if (key && made) made[key] = e.target.value; });

  async function start(size) {
    files = JSON.parse(await slicerText("prusa.json"));
    made = { size, gen: "1", tools: "none", hot: "usual", name: size === "onel" ? "CORE One L" : "CORE One", wrong: "", busy: false };
    open(what);
  }
  return { open: start, change: (i, text) => { made = { i, text, name: shop.stations[i].name, wrong: "", busy: false }; open(change); } };
})();
