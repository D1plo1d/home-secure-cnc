// SPDX-License-Identifier: AGPL-3.0-or-later
//
// A slicer's end of what is between the app and any slicer: `docs/slicer.md`. The
// slicer is a page of its own, in a frame that reaches nothing. The app gives it a port,
// and everything goes through that.
//
// Cura has this, and the laser cutter's slicer (`web/cutter`). Each says in `OPENS` what it
// can be opened for, and in `ACCEPT` which files it takes.

addEventListener("message", function begin(e) {
  // The app says which version of the interface it has. What is newer than the first is only used
  // if the app asks for it.
  if (e.source !== parent || !/^1\./.test(e.data?.homeSecureSlicer)) return;
  removeEventListener("message", begin);
  const has = e.data.homeSecureSlicer.split(".").map(Number);
  const [port] = e.ports, waiting = new Map(), pieces = [];
  let next = 1, machines = [], screen = null, broken = "", all = 0, more = () => {};
  const ask = (what, sent = () => {}) => new Promise((ok, no) => { waiting.set(next, { ok, no, sent }); port.postMessage({ ask: next++, ...what }); });

  /** The rest of the slicer's file, as it comes. The app sends it once, from right after this page. */
  async function* pack(said = () => {}) {
    for (let at = 0; ; at += 1) {
      while (at >= pieces.length && !broken) await new Promise((ok) => { more = ok; });
      if (broken) throw new Error(broken);
      if (!pieces[at]) return;
      said(all, pieces[at].length);
      yield pieces[at];
    }
  }
  const host = {
    pack,
    machines: () => machines,
    /** Whether the app has that version of the interface, or a newer one that it can take the place of. */
    has: (major, minor) => has[0] === major && has[1] >= minor,
    colour: (hex) => machines.flatMap((m) => [m.loaded, ...(m.places ?? []).map((p) => p.loaded)]).find((l) => l?.colour === hex)?.called ?? hex,
    accept: ACCEPT,
    send: (name, data, said, on) => ask({ send: { name, data, machines: on } }, said),
    queue: (what) => ask({ queue: what }),
    save: (text) => ask({ keep: text }),
    keep: (text, machine) => ask({ keep: text, machine }),
    // For `open: "jobs"`.
    doing: (part) => port.postMessage({ doing: part }),
    made: (what) => port.postMessage({ made: what }),
    shown: (yes) => port.postMessage({ shown: yes }),
    closed: (say) => {
      screen = null;
      // Whoever still waits has nobody to tell.
      waiting.clear();
      port.postMessage({ closed: true, say });
    },
  };
  const add = (models) => screen?.add?.(models.map(({ name, data }) => new File([data], name)));
  port.onmessage = ({ data: m }) => {
    if (m.machines) machines = m.machines;
    if ("pack" in m) { all = m.size ?? all; pieces.push(m.pack); more(); }
    if (m.failed) { broken = m.failed; more(); }
    if (m.sent) waiting.get(m.sent)?.sent(m.part);
    if (m.answer) {
      const call = waiting.get(m.answer);
      waiting.delete(m.answer);
      if (m.error === undefined) call?.ok(m.value); else call?.no(new Error(m.error));
    }
    if (m.open) {
      port.postMessage({ opened: true, can: Object.keys(OPENS) });
      screen = OPENS[m.open]?.(host, m);
    }
    if (m.models && m.open !== "jobs") add(m.models);
  };
  // More models, picked or dropped here.
  document.addEventListener("change", (e) => { if (e.target.id === "prep-file") { screen?.add?.(e.target.files); e.target.value = ""; } });
  for (const name of ["dragover", "drop"]) document.addEventListener(name, (e) => { e.preventDefault(); if (name === "drop") screen?.add?.(e.dataTransfer.files); });
});
