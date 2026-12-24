// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This slicer's end of what is between the app and any slicer: `docs/slicer.md`. The
// slicer is a page of its own, in a frame that reaches nothing. The app gives it a port,
// and everything goes through that.

addEventListener("message", function begin(e) {
  // The app says which version of the interface it has. Nothing newer than the first is used here.
  if (e.source !== parent || !/^1\./.test(e.data?.homeSecureSlicer)) return;
  removeEventListener("message", begin);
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
    colour: (hex) => machines.map((m) => m.loaded).find((l) => l?.colour === hex)?.called ?? hex,
    accept: ".stl,.obj,.3mf,model/stl,model/obj,model/3mf,application/octet-stream",
    send: (name, data, said, on) => ask({ send: { name, data, machines: on } }, said),
    queue: (what) => ask({ queue: what }),
    save: (text) => ask({ keep: text }),
    closed: (say) => {
      screen = null;
      // Whoever still waits has nobody to tell.
      waiting.clear();
      port.postMessage({ closed: true, say });
    },
  };
  const add = (models) => screen?.add(models.map(({ name, data }) => new File([data], name)));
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
    if (m.open === "models") screen = prepare(host);
    if (m.open === "profile") profile(host, m.machine);
    if (m.open) port.postMessage({ opened: true });
    if (m.models) add(m.models);
  };
  // More models, picked or dropped here.
  document.addEventListener("change", (e) => { if (e.target.id === "prep-file") { screen?.add(e.target.files); e.target.value = ""; } });
  for (const name of ["dragover", "drop"]) document.addEventListener(name, (e) => { e.preventDefault(); if (name === "drop") screen?.add(e.dataTransfer.files); });
});
