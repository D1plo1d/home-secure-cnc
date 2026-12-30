// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Machines that move in ways that few do: Klipper's example of each is pasted into the app, as somebody would who
// has one, tried out, and one model is sliced for all of them and measured as the pulses made it.
//
//   node tools/shop-sim/ways.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { readFileSync } from "node:fs";
import { answer, check, picture as shoot, start, step, tryMotors, tryOut, visit } from "./harness.mjs";

// The same settings as in the tests of how these find their places.
const TESTS = readFileSync("tools/motion-sim/tests/ways.rs", "utf8");
const settingsOf = (name) => new RegExp(`const ${name}: &str = "([^"]*)"`).exec(TESTS)[1];
const HOT = `
[extruder]
rotation_distance: 33.5
microsteps: 16
nozzle_diameter: 0.4
filament_diameter: 1.75
sensor_type: EPCOS 100K B57560G104F
control: watermark
max_temp: 260
`;
/** What each is called here, its settings, and what its motors and switches are called in the app. */
const MACHINES = [
  ["Elbow", "ELBOWS", ["The first arm", "The second arm", "The third arm"], ["The first arm: switch"]],
  ["Pair", "TWO_ARMS", ["The left carriage", "The right carriage"], ["The left carriage: switch", "Y: switch"]],
  ["Turner", "TURNS", ["The bed", "The arm"], ["The arm: switch", "Z: switch"]],
  ["Spider", "CABLES", ["The first cable"], []],
  ["Mixer", "GENERIC", ["X", "Y", "Z"], ["X: switch", "Z: switch"]],
];

function box(w, d, h, name) {
  const p = (i) => [i & 1 ? w : 0, i & 2 ? d : 0, i & 4 ? h : 0], out = Buffer.alloc(84 + 50 * 12);
  out.writeUInt32LE(12, 80);
  let n = 0;
  for (const [a, b, c, e] of [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]) {
    for (const t of [[a, b, c], [a, c, e]]) { t.flatMap(p).forEach((v, k) => out.writeFloatLE(v, 84 + 50 * n + 12 + 4 * k)); n += 1; }
  }
  return { name, mimeType: "model/stl", buffer: out };
}

let running, browser, page, app, failed = false;
try {
  Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: String(MACHINES.length) });
  running = await start();
  const port = running.manifest.control_port;
  ({ browser, page, app } = await visit(running, () => { failed = true; }));
  const setup = app.locator("#setup"), sheet = app.locator("#sheet"), button = (what) => app.getByRole("button", { name: what }), slicer = app.frameLocator("#slicer");
  const card = (name) => app.locator("#stations .card", { hasText: name }).first(), picture = (name) => shoot(page, name);

  for (const [i, [name, which, motors, switches]] of MACHINES.entries()) {
    await button(/^(Set up a printer|Add a machine)$/).click();
    await setup.getByRole("button", { name: "Another 3D printer", exact: true }).click();
    await app.locator("#su-name").fill(name);
    await setup.getByText("All settings, or a printer.cfg").click();
    await app.locator("#su-config").fill(settingsOf(which) + HOT);
    await app.locator("#su-name").click();
    console.log(`    ${name} asks for: ${await answer(app, { mains: "here", path: 60 })}`);
    await picture(`${name}-pasted`);
    await button("Set it up").click();
    await setup.getByText(`Check ${name}`).waitFor({ timeout: 20000 }).catch(async (error) => { throw new Error(`${error.message}: ${await app.locator("#su-problem").innerText().catch(() => "")}`); });
    for (const one of switches) await setup.getByText(one, { exact: true }).waitFor();
    if (which === "CABLES") {
      await setup.getByText("The fourth cable").waitFor();
      await tryMotors(app, [0, 1, 2, 3]);
      await setup.getByText("Push it to its place").click();
      await setup.getByText(/take the head to where X, Y and Z are all 0/).first().waitFor();
      await picture(`${name}-check`);
      await setup.getByRole("button", { name: "It is there" }).click({ timeout: 20000 });
      await button("It works").click();
    } else {
      await picture(`${name}-check`);
      const named = tryOut(app, port, i);
      // Once the switches are right it goes on with the motors.
      for (const one of motors) await setup.getByText(one, { exact: true }).first().waitFor({ timeout: 60000 });
      await picture(`${name}-motors`);
      await named;
      await button("It works").click();
    }
    step(`${name}: Klipper's example settings are pasted, and it is tried out`);
  }

  // ---- one model for all

  for (const [name] of MACHINES) {
    await card(name).getByRole("button", { name: "It is empty" }).click();
    await card(name).getByRole("button", { name: /More about/ }).click();
    await sheet.getByRole("button", { name: "Change", exact: true }).click();
    const white = sheet.getByRole("button", { name: "white", exact: true });
    if ((await white.getAttribute("aria-pressed")) !== "true") await white.click();
    await sheet.getByRole("button", { name: "It is in there already" }).click();
    await card(name).getByText("white PLA").waitFor();
  }
  await app.locator("#files").setInputFiles([box(24, 16, 3, "clip.stl")]);
  const its = (what) => slicer.getByRole("button", { name: what });
  await its("Slice").click({ timeout: 90000 });
  await its("Print it").waitFor({ timeout: 180000 });
  await picture("for-all");
  for (let n = 1; n < MACHINES.length; n += 1) await slicer.locator("#prepare").getByRole("button", { name: "More", exact: true }).click();
  await its("Print it").click();
  await slicer.locator("#prepare").waitFor({ state: "detached", timeout: 60000 });
  for (const [i, [name]] of MACHINES.entries()) {
    await card(name).getByRole("button", { name: "It came out well" }).waitFor({ timeout: 300000 });
    const bed = await (await fetch(`http://localhost:${port}/bed/${i}`)).json(), lines = [];
    for (let k = 0; k < bed.lines.length; k += 5) lines.push(bed.lines.slice(k, k + 5));
    check(bed.bad === 0, `${name}: ${bed.bad} bad pulses`);
    // What is well above the bed is the model itself, without what primes the nozzle.
    const model = lines.filter((l) => l[4] > 1.5), all = (axis) => model.flatMap((l) => [l[axis], l[axis + 2]]), far = (list) => Math.max(...list) - Math.min(...list);
    const [wide, deep, high] = [far(all(0)), far(all(1)), Math.max(...model.map((l) => l[4]))], near = (a, b, by) => Math.abs(a - b) < by;
    console.log(`    ${name}: ${wide.toFixed(2)} × ${deep.toFixed(2)} × ${high.toFixed(2)}`);
    // The outer lines run half a line inside the model. A bed that turns has it at whatever angle it was turned to.
    check(near(wide, 23.6, 0.25) && near(deep, 15.6, 0.25) && near(high, 3, 0.15), `${name}'s is as big as the model: ${[wide, deep, high]}`);
  }
  await picture("made");
  step("one model comes out as big as it is on all of them");
} catch (error) {
  failed = true;
  console.error(error);
  if (page) await shoot(page, "ways-failed").catch(() => {});
  if (running) console.error(running.said().slice(-1500));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
