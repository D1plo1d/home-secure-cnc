// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Open CASCADE in a worker of its own, with `occtimportjs` in front of it. It is called as the
// slicers' workers are.

let occt = null;
/** Curves become straight pieces that are this near to them, in mm, and turn no further than that, in radians. */
const FINE = { linearUnit: "millimeter", linearDeflectionType: "absolute_value", linearDeflection: 0.01, angularDeflection: 0.2 };
/** A part of a colour, which Open CASCADE has as how much light it is, as screens have it. */
const shade = (v) => Math.round(255 * (v <= 0.0031308 ? 12.92 * Math.max(0, v) : 1.055 * Math.min(1, v) ** (1 / 2.4) - 0.055)).toString(16).padStart(2, "0");
const CALLS = {
  load: async ({ module }) => { occt = await occtimportjs({ instantiateWasm: (imports, done) => { WebAssembly.instantiate(module, imports).then((it) => done(it, module)); return {}; }, print() {}, printErr() {} }); },
  read({ data }) {
    const { success, meshes } = occt.ReadStepFile(data, FINE);
    if (!success) throw new Error("The STEP file is damaged, or is none");
    const bodies = meshes.map(({ name, color, attributes, index }) => {
      const at = attributes.position.array, all = index.array, triangles = new Float32Array(3 * all.length);
      for (let k = 0; k < all.length; k += 1) for (let i = 0; i < 3; i += 1) triangles[3 * k + i] = at[3 * all[k] + i];
      return { name: String(name || ""), colour: color ? `#${color.map(shade).join("")}` : "", triangles };
    }).filter((b) => b.triangles.length);
    if (!bodies.length) throw new Error("There are no solid parts in it, only lines or nothing at all");
    return bodies;
  },
};
onmessage = async ({ data: { id, name, args } }) => {
  try { const value = await CALLS[name](args); postMessage({ id, value }, Array.isArray(value) ? value.map((b) => b.triangles.buffer) : []); } catch (e) { postMessage({ id, error: typeof e === "number" || e instanceof WebAssembly.RuntimeError ? "The STEP file cannot be read" : e.message, crash: typeof e === "number" || e instanceof WebAssembly.RuntimeError }); }
};
