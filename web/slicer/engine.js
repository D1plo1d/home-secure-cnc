// SPDX-License-Identifier: AGPL-3.0-or-later
//
// An engine that makes G-code, in a worker of its own: Cura (`prepare.js`) and the laser
// cutter's (`web/cutter`). Both are called in the same way: `{ id, name, args }` goes to the
// worker, and `{ id, value }` or `{ id, error }` comes back.

class Engine {
  calls = new Map(); next = 1; dead = false;
  /** `address`: where the worker's script is. */
  constructor(address) {
    this.worker = new Worker(address);
    this.worker.onmessage = ({ data: { id, value, error, crash } }) => {
      this.dead ||= !!crash;
      const call = this.calls.get(id);
      this.calls.delete(id);
      if (error === undefined) call?.ok(value); else call?.no(new Error(error));
    };
    this.worker.onerror = (e) => this.end(e.message || "The slicer could not start.");
  }
  call(name, args) {
    return new Promise((ok, no) => {
      if (this.dead) return no(new Error("Stopped."));
      const id = this.next++;
      this.calls.set(id, { ok, no });
      this.worker.postMessage({ id, name, args });
    });
  }
  end(why = "Stopped.") {
    this.dead = true;
    this.worker.terminate();
    for (const call of this.calls.values()) call.no(new Error(why));
    this.calls.clear();
  }
}
