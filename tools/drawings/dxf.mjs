// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The other half of dxf.py: reads the same files with web/cutter/drawing.js, and compares.

import { readFileSync } from "node:fs";
import { join } from "node:path";

const text = readFileSync(join(import.meta.dirname, "../../web/cutter/drawing.js"), "utf8");
const { readDxf } = await import(`data:text/javascript;base64,${Buffer.from(text).toString("base64")}`);
const wanted = JSON.parse(readFileSync(process.argv[2]));
let wrong = 0, seen = 0;
for (const { file, size, layers } of wanted) {
  const near = (a, b, what) => { seen += 1; const off = 0.03 + 0.0005 * Math.max(...size); if (Math.abs(a - b) > off) { wrong += 1; console.log(`${file}: ${what} is ${a}, and ezdxf says ${b}`); } };
  const got = readDxf(readFileSync(file, "utf8")), names = got.layers.map((l) => l.name).sort();
  if (`${names}` !== `${Object.keys(layers).sort()}`) { wrong += 1; console.log(`${file}: layers ${names}, and not ${Object.keys(layers)}`); continue; }
  size.forEach((v, i) => near(got.size[i], v, "XY"[i]));
  for (const { name, shapes } of got.layers) {
    const lines = shapes.flatMap((s) => s.lines), of = (f) => lines.flatMap((l) => l.points).reduce((best, p) => best.map((b, i) => f(b, p[i])), [f(), f()]);
    const long = lines.reduce((sum, { points, closed }) => sum + points.reduce((n, p, k) => { const q = points[k + 1] || (closed ? points[0] : p); return n + Math.hypot(q[0] - p[0], q[1] - p[1]); }, 0), 0);
    if (Math.abs(long - layers[name].long) > 0.004 * layers[name].long + 0.05) { wrong += 1; console.log(`${file}: ${name} is ${long} long, and ezdxf says ${layers[name].long}`); }
    of(Math.min).forEach((v, i) => near(v, layers[name].low[i], `the start of ${name}`));
    of(Math.max).forEach((v, i) => near(v, layers[name].high[i], `the end of ${name}`));
  }
}
console.log(`${wanted.length} drawings, ${seen} places compared, ${wrong} wrong`);
process.exit(wrong ? 1 : 0);
