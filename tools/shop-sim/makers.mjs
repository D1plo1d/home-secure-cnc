// SPDX-License-Identifier: AGPL-3.0-or-later
// Pastes what is published for printers that can be bought into the app, as somebody would who has one, and answers
// what it asks: a Sovol SV08 and an IdeaFormer IR3 V2, on simulated boards with Klipper's own code.
//   node tools/shop-sim/makers.mjs <page's dist> <shop-sim> <pictures>
// The files come from `tools/own-board/makers.mjs`, which is to have run before.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { answer, check, picture as shoot, start, step, visit } from "./harness.mjs";

const [SV08, IR3] = ["a60644875f8c", "2891de44b6a8"].map((commit) => join("target/makers", commit));
const HEAD = "ef8cf24c2b30", MAIN = "d13b37b7eca8";
const read = (at, ...files) => files.map((file) => readFileSync(join(at, file), "utf8")).join("\n");
const PRINTERS = [
  // As two boards on USB cannot be, the mainboard is on a wire.
  { name: "SV08", config: read(SV08, ...["printer", "Macro", "plr"].map((file) => `home/sovol/printer_data/config/${file}.cfg`)), answers: { mains: "own", "wire-mcu": "uart1", "wire-mcu-extra_mcu": "usb", path: 60 }, kept: ["[quad_gantry_level]", "gantry_corners: ", "tmc2209_stepper_x:virtual_endstop", "[probe_pressure]", "serial: usb"] },
  { name: "IR3", config: read(IR3, "stock-printer.cfg").replace(/^(\[mcu\]\s*canbus_uuid:\s*)\w+/m, `$1${MAIN}`).replace(/^(\[mcu IR3\]\s*canbus_uuid:\s*)\w+/m, `$1${HEAD}`), answers: { canbus: "usb", path: 60, clear: 100 }, kept: ["probe_count: 6,1", "canbus: usb", "belt_clear: 100", "probe:y_virtual_endstop"] },
];

let failed = false;
for (const { name, config, answers, kept } of PRINTERS) {
  let running, browser, page, app;
  try {
    Object.assign(process.env, { SHOP_MACHINES: "", SHOP_MOST: "1" });
    running = await start(0, [], `${name}-`);
    ({ browser, page, app } = await visit(running, () => { failed = true; }));
    const setup = app.locator("#setup"), button = (what) => app.getByRole("button", { name: what });
    await button(/^(Set up a printer|Add a machine)$/).click();
    await setup.getByRole("button", { name: "Another 3D printer", exact: true }).click();
    await app.locator("#su-name").fill(name);
    await setup.getByText("All settings, or a printer.cfg").click();
    await app.locator("#su-config").fill(config);
    await app.locator("#su-name").click();
    console.log(`    asks for: ${await answer(app, answers)}`);
    await shoot(page, `${name}-pasted`);
    await button("Set it up").click();
    await setup.getByText(`Check ${name}`).waitFor({ timeout: 20000 }).catch(async (error) => { throw new Error(`${error.message}: ${await app.locator("#su-problem").innerText().catch(() => "")}`); });
    const text = await app.locator("body").evaluate(async () => await ask("settings", { machine: 0 }));
    for (const line of kept) check(text.includes(line), `kept: ${line}\n${text}`);
    let live;
    for (let n = 0; n < 300; n += 1) { live = await app.locator("body").evaluate(() => shop.stations[0].live); if (live.looksFor === undefined && live.state === "idle") break; await new Promise((r) => setTimeout(r, 100)); }
    check(live.looksFor === undefined && live.state === "idle", `its boards are there: ${JSON.stringify(live)}`);
    await shoot(page, `${name}-check`);
    step(`${name}: its published settings are pasted, a few things are asked, and its boards answer`);
  } catch (error) {
    failed = true;
    console.error(error);
    if (page) await shoot(page, `${name}-failed`).catch(() => {});
    if (running) console.error(running.said().slice(-1500));
  } finally {
    await browser?.close();
    running?.device.kill();
  }
}
process.exit(failed ? 1 : 0);
