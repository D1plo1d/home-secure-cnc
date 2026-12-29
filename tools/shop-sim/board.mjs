// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Circuit boards in a real Chrome: a person drops what KiCad writes on the app, has a router cut both
// sides of a board, and a machine with a needle put its parts on two of them.
//
//   node tools/shop-sim/board.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]
//
// The machines are not there: where they go is what their motors' pins say (`tools/motion-sim`).
// Whether the G-code is right is tested in `crates/hs-board`; here that this G-code is what gets to
// the motors, with the numbers that were typed, and that lists of parts are read.

import { answer, check, dir, picture as shoot, pictures, start, step, tryMotors, visit } from "./harness.mjs";
import { zip } from "../assembly/pack.mjs";
import { join } from "node:path";

const picture = (name) => shoot(page, name);
const sent = (name, text) => ({ name, mimeType: "application/octet-stream", buffer: Buffer.isBuffer(text) ? text : Buffer.from(text) });
const near = (a, b, by) => a.length === b.length && a.every((v, k) => Math.abs(v - b[k]) <= by);

// ---- a board of 30 by 20 mm, somewhere on its sheet as in KiCad, with Y below zero

const AT = [100, -80], at = ([x, y]) => `X${Math.round((AT[0] + x) * 1e6)}Y${Math.round((AT[1] + y) * 1e6)}`;
const gerber = (what, ...draws) => `%TF.GenerationSoftware,KiCad,Pcbnew,9.0.2*%\n%TF.FileFunction,${what}*%\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG01*\n%AMRoundRect*0 Rectangle with rounded corners*21,1,$1,$2,0,0,0*%\n%ADD10C,0.500000*%\n%ADD11C,1.800000*%\n%ADD12RoundRect,0.900000X0.950000*%\n%ADD13C,0.100000*%\n${draws.join("")}M02*\n`;
const track = (a, b) => `D10*\n${at(a)}D02*\n${at(b)}D01*\n`, flash = (d, ...all) => `D${d}*\n${all.map((p) => `${at(p)}D03*\n`).join("")}`;
const [J1, J2] = [[5, 10], [25, 10]];
const FILES = [
  ["blinky-F_Cu.gbr", gerber("Copper,L1,Top", flash(11, J1, J2), flash(12, [11, 10], [12.65, 10], [18, 10], [19.65, 10]), track(J1, [11, 10]), track([12.65, 10], [18, 10]))],
  ["blinky-B_Cu.gbr", gerber("Copper,L2,Bot", flash(11, J1, J2), track(J1, [5, 4]))],
  ["blinky-F_Mask.gbr", gerber("Soldermask,Top", flash(11, J1, J2))],
  ["blinky-Edge_Cuts.gbr", gerber("Profile,NP", `D13*\n${at([0, 0])}D02*\n${at([30, 0])}D01*\n${at([30, 20])}D01*\n${at([0, 20])}D01*\n${at([0, 0])}D01*\n`)],
  ["blinky-PTH.drl", `M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nFMAT,2\nMETRIC\nT1C1.000\n%\nG90\nG05\nT1\nX${AT[0] + 5}.0Y${AT[1] + 10}.0\nX${AT[0] + 25}.0Y${AT[1] + 10}.0\nM30\n`],
  ["readme.txt", "Nothing of a board"],
];
const POS = `### Footprint positions - created on 2026-12-28 ###
### Printed by KiCad version 9.0.2
## Unit = mm, Angle = deg.
## Side : All
# Ref     Val       Package                PosX       PosY       Rot  Side
D1        LED       LED_0603          118.8250   -70.0000    180.0000  top
R1        1k        R_0603            111.8250   -70.0000      0.0000  top
R2        1k        R_0603            108.0000   -65.0000     90.0000  top
C1        100n      C_0402             95.0000   -75.0000     90.0000  bottom
## End
`;

let running, browser, page, failed = false;
try {
  let port, app, card, sheet, setup, board;
  /** A new device, with nothing set up on it. */
  const begin = async (called) => {
    await browser?.close(); running?.device.kill();
    running = await start(0, [], called, { SHOP_MACHINES: "", SHOP_SPEED: process.env.SHOP_SPEED || "8" });
    port = running.manifest.control_port;
    ({ browser, page, app } = await visit(running, () => { failed = true; }));
    card = (name) => app.locator("#stations .card", { hasText: name }).first(); sheet = app.locator("#sheet"); setup = app.locator("#setup"); board = app.frameLocator("#boarder").locator("#board");
  };
  await begin("router");
  const bed = async (i, press = "") => (await fetch(`http://localhost:${port}/bed/${i}${press}`)).json();
  const fill = async (values) => { for (const [id, value] of Object.entries(values)) await board.locator(`[data-at="${id}"]`).fill(String(value)); };
  const says = (text) => board.getByText(text).first().waitFor({ timeout: 60000 }), press = (name) => board.getByRole("button", { name, exact: true }).first().click();
  const drop = (...files) => app.locator("#files").setInputFiles(files);

  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A CNC router or mill" }).click();
  await answer(app, { how: "cartesian", ends: "none", top: "none", size0: 200, size1: 150, size2: 45, microsteps: 16, steps: "200", "turn-x": 4, "turn-y": 4, "turn-z": 4, speed: 30, accel: 300, "speed-z": 15, "accel-z": 100, spin: 24000 });
  await setup.locator("[data-save]").click();
  await setup.getByText("1. Move each motor").waitFor();
  await tryMotors(app, [0, 1, 2]);
  await setup.getByRole("button", { name: "It works" }).click();
  await card("Router").getByRole("button", { name: "It is empty" }).click();

  // ---- both sides of a board

  // An archive that is no assembly, as a board house wants it. Packed, as programs do.
  await drop(sent("blinky.zip", zip(FILES.map(([name, text]) => [`gerbers/${name}`, Buffer.from(text)]))));
  await says("blinky-F_Cu.gbr");
  check(await board.getByText("blinky-F_Mask.gbr").count() === 0, "what takes no milling is not asked about");
  await says("The board has 2 of 1 mm");
  await picture("files");
  await press("Both sides");
  const see = () => press("See what comes out");
  await see();
  await says("“Thick, mm” is from 0.2 to 10");
  await fill({ thick: 1.6, "copper.width": 0.1, "copper.angle": 30, "copper.depth": 0.1, "copper.wide": 0.4, "copper.turns": 20000, "copper.feed": 900, "copper.plunge": 200, "copper.reach": 5,
    "drills.0.width": 1, "drills.0.reach": 5, "drills.0.depth": 0.8, "drills.0.plunge": 200, "drills.0.turns": 15000, "cutter.width": 2, "cutter.reach": 6, "cutter.depth": 0.8, "cutter.turns": 15000, "cutter.feed": 900, "cutter.plunge": 200 });
  await says("It cuts 0.154 mm wide");
  await see();
  await says("“Width of the two holes, mm” is from 0.5 to 10");
  await fill({ "how.pin": 1 });
  await see();
  await says("The drill, 1 mm would go 5.6 mm deep, and is 5 mm long");
  check(await board.getByRole("button", { name: "Add to the queue" }).isDisabled(), "that cannot be made");
  await press("Change");
  await fill({ "drills.0.reach": 10 });
  await see();
  await says("The back, seen from there");
  await says("3. V-bit, 30°, after turning the stock over");
  check(!await board.locator(".needs").count(), "there is nothing to warn of");
  await picture("both-sides");
  await press("Add to the queue");
  await board.waitFor({ state: "detached", timeout: 30000 });
  step("Gerber and drill files become G-code for both sides, and what a tool cannot do is said before");

  const router = card("Router"), tap = (name) => router.getByRole("button", { name }).click();
  await router.getByText("Where is it?").waitFor({ timeout: 20000 });
  await bed(0, "/corner");
  await tap("It is there");
  await router.getByText("and put in the V-bit, 30°").waitFor({ timeout: 20000 });
  await router.getByText("Later it asks for the drill, 1 mm, and the V-bit, 30°, after turning the stock over, and the end mill, 2 mm.").waitFor();
  await tap("Move or set the zero");
  for (const label of ["X →", "↑ Y", "Z ↓"]) { await sheet.getByRole("button", { name: label }).click(); await page.waitForTimeout(700); }
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await sheet.getByRole("button", { name: "Z", exact: true }).click();
  await sheet.getByRole("button", { name: "Done" }).click();
  const zero = (await bed(0)).at;
  await tap("Start cutting");
  let seen = 0;
  /** Where the middle of the tool was in the stock since the last time, from its zero. */
  const cut = async () => { const { lines } = await bed(0), out = []; for (let k = seen; k < lines.length; k += 5) out.push([lines[k + 2] - zero[0], lines[k + 3] - zero[1], lines[k + 4] - zero[2]]); seen = lines.length; return out; };
  const box = (some) => [0, 1].flatMap((k) => { const v = some.map((p) => p[k]); return [Math.min(...v), Math.max(...v)]; });
  await router.getByText("Put in the drill, 1 mm").waitFor({ timeout: 200000 });
  // The board begins 3 mm from the front left corner of the stock, and 5 mm further back for the pins.
  const low = [3, 8], front = await cut(), pad = front.filter((p) => Math.hypot(p[0] - low[0] - J2[0], p[1] - low[1] - J2[1]) < 0.9 + 0.077 + 0.15);
  check(front.length > 100 && front.every((p) => p[2] > -0.11 && p[2] < -0.08), `it cuts 0.1 mm deep: ${Math.min(...front.map((p) => p[2]))}`);
  check(pad.length > 8 && pad.every((p) => Math.hypot(p[0] - low[0] - J2[0], p[1] - low[1] - J2[1]) > 0.96), "round a pad, and not into it");
  await tap("Carry on");
  await router.getByText("Put in the V-bit, 30°, after turning the stock over").waitFor({ timeout: 100000 });
  await picture("turn-it-over");
  await cut();
  await tap("Carry on");
  await router.getByText("Put in the end mill, 2 mm").waitFor({ timeout: 200000 });
  // From the back J1 is on the right.
  const back = await cut(), alone = back.filter((p) => Math.hypot(p[0] - low[0] - 5, p[1] - low[1] - 10) < 1.2);
  check(alone.length > 8 && back.some((p) => p[1] < low[1] + 4.2 && p[0] > low[0] + 24), `the back is the other way round: ${box(back)}`);
  await tap("Carry on");
  await router.getByText("blinky is done").waitFor({ timeout: 300000 });
  const out = (await cut()).filter((p) => p[2] < -1.7);
  check(near(box(out), [low[0] - 1, low[0] + 31, low[1] - 1, low[1] + 21], 0.06), `it is cut out where it ends: ${box(out)}`);
  await tap("It came out well");
  step("the router cuts them, asks for each tool, and has the stock turned over in between");

  // ---- a machine that puts parts on

  await begin("picker");
  await app.getByRole("button", { name: "Set up a printer" }).click();
  await app.getByRole("button", { name: "A pick and place machine" }).click();
  await answer(app, { how: "corexy", ends: "none", top: "none", size0: 300, size1: 200, size2: 60, microsteps: 16, steps: "200", "turn-x": 40, "turn-y": 40, "turn-z": 8, speed: 200, accel: 2000, "speed-z": 40, "accel-z": 500, turns: "true", vacuum: "true" });
  await setup.getByText("through a transistor").first().waitFor();
  await picture("needle");
  await setup.locator("[data-save]").click();
  await setup.getByText("1. Move each motor").waitFor();
  await setup.getByText("Should go 20° against the clock, seen from above").waitFor();
  await tryMotors(app, [0, 1, 2, 3]);
  await setup.getByRole("button", { name: "It works" }).click();
  const picker = card("Picker");
  await picker.getByRole("button", { name: "It is empty" }).click();

  await drop(sent("blinky.pos", POS), sent("blinky-Edge_Cuts.gbr", FILES[3][1]));
  await says("3 parts of 2 kinds");
  check(await board.locator('[data-at="corner.0"]').inputValue() === "100" && await board.locator('[data-at="corner.1"]').inputValue() === "-80", "the corner is where the edge is drawn");
  await fill({ "bases.0.x": 10, "bases.0.y": 10, "bases.0.z": 2 });
  await press("Another board");
  await fill({ "bases.1.x": 60, "bases.1.y": 10, "bases.1.turn": 90 });
  await press("One for each of 2 kinds");
  // As a person reads it off the strips: resistors to the right, LEDs one behind the other.
  const tape = (n, x, y, count, thick, lies) => ({ [`tapes.${n}.x`]: x, [`tapes.${n}.y`]: y, [`tapes.${n}.z`]: 1.5, [`tapes.${n}.count`]: count, [`tapes.${n}.thick`]: thick, [`tapes.${n}.lies`]: lies });
  check(await board.locator('[data-at="tapes.0.name"]').inputValue() === "1k R_0603" && await board.locator('[data-even="0"]').getAttribute("aria-pressed") === "true", "a resistor may lie either way round");
  await fill({ ...tape(0, 120, 20, 3, 0.45, 0), ...tape(1, 150, 60, 20, 0.8, 90) });
  await board.locator('[data-way="1,90"]').click();
  await see();
  await says("“Height to go across, mm” is from 1 to 200");
  await fill({ "jig.safe": 12, "jig.fast": 9000, "jig.slow": 900, "jig.accel": 1000, "jig.hold": 200, "jig.settle": 150, "jig.press": 0.1 });
  await picture("tapes");
  await see();
  await says("Not enough of 1k R_0603: 1 missing");
  await says("5 parts in about");
  await picture("jig");
  await press("Add to the queue");
  await board.waitFor({ state: "detached", timeout: 30000 });
  await picker.getByText("Where is it?").waitFor({ timeout: 20000 });
  await bed(0, "/corner");
  await picker.getByRole("button", { name: "It is there" }).click();
  await picker.getByText("Lay in what it says: 2 boards and 2 tapes").waitFor({ timeout: 20000 });
  await picker.getByText("3 × 1k R_0603").waitFor();
  await picture("lay-in");
  await picker.getByRole("button", { name: "Move or set the zero" }).click();
  for (const label of ["X →", "↑ Y", "Z ↓", "Z ↓", "Z ↓"]) { await sheet.getByRole("button", { name: label }).click(); await page.waitForTimeout(600); }
  await sheet.getByRole("button", { name: "X, Y" }).click();
  await sheet.getByRole("button", { name: "Z", exact: true }).click();
  await sheet.getByRole("button", { name: "Done" }).click();
  const jig = (await bed(0)).at;
  await picker.getByRole("button", { name: "Start", exact: true }).click();
  await picker.getByText("The file asks you to have a look").waitFor({ timeout: 90000 });
  check((await bed(0)).lines.length === 0, "nothing is taken before somebody has looked");
  await picker.getByRole("button", { name: "Carry on" }).click();
  await picker.getByText("Parts on blinky is done").waitFor({ timeout: 200000 });
  const { lines } = await bed(0), did = [];
  for (let k = 0; k < lines.length; k += 5) did.push([lines[k + 2] - jig[0], lines[k + 3] - jig[1], lines[k + 4] - jig[2], lines[k]]);
  // R1 lies at 0° and R2 at 90°, on a board as it is and on one that is turned by a quarter; the third resistor is the last.
  const from = [[120, 20], [124, 20], [128, 20], [150, 60], [150, 64]], to = [[10 + 11.825, 20, 0], [18, 25, 90], [60 - 10, 10 + 11.825, 90], [10 + 18.825, 20, 90], [60 - 10, 10 + 18.825, 180]];
  check(did.length === 10, `it puts five parts on: ${did.length / 2}`);
  from.forEach((p, k) => check(near(did[2 * k].slice(0, 3), [...p, 1.5], 0.06), `number ${k + 1} is taken from ${p}: ${did[2 * k]}`));
  to.forEach(([x, y, turn], k) => check(near(did[2 * k + 1], [x, y, 2 + (k < 3 ? 0.35 : 0.7), turn], 0.25) && near(did[2 * k + 1].slice(0, 2), [x, y], 0.06), `number ${k + 1} is put on at ${[x, y, turn]}: ${did[2 * k + 1]}`));
  await picker.getByRole("button", { name: "It came out well" }).click();
  step("a needle takes parts from their tapes, turns them, and puts them on two boards");

  // ---- what it knows the next time

  await picker.getByRole("button", { name: "More" }).or(picker.locator("[data-act=open]")).first().click();
  await sheet.getByRole("button", { name: /Tapes and boards/ }).click();
  await says("Tapes and boards");
  check(await board.locator('[data-at="tapes.1.y"]').inputValue() === "68" && await board.locator('[data-at="tapes.1.count"]').inputValue() === "18" && await board.locator('[data-at="tapes.0.count"]').inputValue() === "0", "the tapes are counted on by what was taken");
  await board.getByRole("button", { name: "Where the needle is now" }).first().click();
  const now = (await bed(0)).at.map((v, k) => v - jig[k]);
  check(near([await board.locator('[data-at="bases.0.x"]').inputValue(), await board.locator('[data-at="bases.0.y"]').inputValue()].map(Number), now.slice(0, 2), 0.06), "a place can be taken from where the needle is");
  await picture("kept");
  await press("Save");
  await board.waitFor({ state: "detached", timeout: 30000 });
  step("tapes and boards are remembered, and counted on");

  // ---- lists of parts, as programs write them

  const inside = async (what, ...args) => { for (const f of page.frames().reverse()) if (await f.evaluate(() => typeof partsOf === "function").catch(() => false)) return f.evaluate(what, ...args); throw new Error("failed: the slicer's page is not there"); };
  const listed = (name, text, back) => inside(([name, text, back]) => { const list = partsOf(name, text); return { corner: list.corner, parts: seenFrom(list, back, list.corner || [0, 0], list.size?.[0] || 100).map((p) => [p.ref, p.value, ...p.at.map((v) => +v.toFixed(3)), +p.turn.toFixed(3)]) }; }, [name, text, back]);
  const kicad = `(kicad_pcb (version 20241229) (generator "pcbnew")
    (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (at 110 90 90) (property "Reference" "R1" (at 0 -1.43 90)) (property "Value" "10k") (attr smd) (pad "1" smd roundrect (at -0.825 0 90) (size 0.8 0.95) (layers "F.Cu")))
    (footprint "Connector:PinHeader" (layer "F.Cu") (at 120 90) (property "Reference" "J1") (property "Value" "Conn") (attr through_hole) (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7)))
    (footprint "Diode_SMD:D_SOD-123" (layer "B.Cu") (at 115 95 30) (property "Reference" "D1") (property "Value" "1N \\"x\\"") (attr smd) (pad "1" smd rect (at 0 0) (size 1 1)))
    (gr_rect (start 100 80) (end 130 100) (stroke (width 0.1)) (layer "Edge.Cuts")) (gr_line (start 0 0) (end 9 9) (layer "F.SilkS")))`;
  const f1 = await listed("a.kicad_pcb", kicad, false), b1 = await listed("a.kicad_pcb", kicad, true);
  check(JSON.stringify(f1) === JSON.stringify({ corner: [100, -100], parts: [["R1", "10k", 10, 10, 90]] }), `KiCad's own file: ${JSON.stringify(f1)}`);
  check(JSON.stringify(b1.parts) === JSON.stringify([["D1", '1N "x"', 15, 5, 150]]), `and its back: ${JSON.stringify(b1)}`);
  const eagle = `<?xml version="1.0"?><!DOCTYPE eagle SYSTEM "eagle.dtd"><eagle version="6.5.0"><drawing><board><plain><wire x1="0" y1="0" x2="40" y2="0" width="0" layer="20"/><wire x1="40" y1="0" x2="40" y2="25" width="0" layer="20"/></plain>
    <libraries><library name="led"><packages><package name="CHIPLED_1206"><smd name="A" x="0" y="1.7" dx="1.5" dy="1.5" layer="1"/></package><package name="BIG"><pad name="1" x="0" y="0" drill="1"/></package></packages></library></libraries>
    <elements><element name="LED1" library="led" package="CHIPLED_1206" value="red" x="10" y="5" rot="R90"/><element name="LED2" library="led" package="CHIPLED_1206" value="" x="30" y="5" rot="MR45"/><element name="B1" library="led" package="BIG" value="" x="1" y="1"/></elements></board></drawing></eagle>`;
  const f2 = await listed("a.brd", eagle, false), b2 = await listed("a.brd", eagle, true);
  check(JSON.stringify(f2.parts) === JSON.stringify([["LED1", "red", 10, 5, 90]]) && JSON.stringify(b2.parts) === JSON.stringify([["LED2", "", 10, 5, 45]]), `Eagle's, as PopCAM took them: ${JSON.stringify([f2, b2])}`);
  // Ends as half circles, and one round board.
  const edge = (...plain) => listed("a.brd", eagle.replace(/<plain>.*<\/plain>/s, `<plain>${plain.join("")}</plain>`), false).then((f) => f.corner.map((v) => +v.toFixed(3)));
  check(JSON.stringify([await edge('<wire x1="5" y1="20" x2="5" y2="0" width="0" layer="20" curve="180"/>'), await edge('<circle x="10" y="10" radius="9" width="0" layer="20"/>')]) === "[[-5,0],[1,1]]", "and boards that are round");
  const altium = 'Altium Designer Pick and Place Locations\r\n\r\n"Designator","Comment","Layer","Footprint","Center-X(mil)","Center-Y(mil)","Rotation","Description"\r\n"C1","100nF, 50V","TopLayer","CAPC1608","1000","500","270","A ""cap"""\r\n';
  const f3 = await listed("a.csv", altium, false);
  check(JSON.stringify(f3.parts) === JSON.stringify([["C1", "100nF, 50V", 25.4, 12.7, 270]]), `Altium's: ${JSON.stringify(f3)}`);
  const jlc = "Designator;Mid X;Mid Y;Layer;Rotation\nU1;10,5mm;-3,25mm;Bottom;90\nR1;1mm;2mm;Top;0\n", b4 = await listed("a.csv", jlc, true);
  check(JSON.stringify(b4.parts) === JSON.stringify([["U1", "", 89.5, -3.25, 90]]), `with semicolons and units: ${JSON.stringify(b4)}`);
  await drop(sent("costs.csv", "Item,Price\nBoard,4\n"));
  await app.getByText("There is no line in it that says which column is X, Y").waitFor({ timeout: 20000 });
  step("lists of parts are read from KiCad, Eagle, Altium and others, from both sides");
} catch (error) {
  failed = true;
  console.log(`FAILED: ${error.message}`);
  if (page) await page.screenshot({ path: join(pictures || dir, "failure.png") }).catch(() => {});
  if (running) console.log(running.said().split("\n").slice(-6).join("\n"));
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
