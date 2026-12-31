// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The app and the printer's screen in other languages, in a real Chrome: whoever sees a translation that nobody has checked is
// told so, and is one tap away from English.
//
//   node tools/shop-sim/words.mjs <bootstrap dist dir> <shop-sim binary> [pictures dir]

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { check, file, picture as shoot, start, step, visit } from "./harness.mjs";

let running, browser, page, app, failed = false;
const picture = (name) => shoot(page, `words-${name}`);
const text = async (at) => (await app.locator(at).innerText()).replace(/\s+/g, " ");
const says = async (at, what) => { try { await app.locator(at).filter({ hasText: what }).first().waitFor({ timeout: 15000 }); } catch { throw new Error(`failed: ${at} does not say ${what}, but ${await text(at)}`); } };
const screen = async (path) => (await fetch(`http://localhost:${running.manifest.control_port}/screen/${path}`)).json();
const shows = async (what) => {
  for (let n = 0; ; n += 1) { const { words } = await screen("words"), now = words.join(" "); if (now.includes(what)) return now; if (n > 100) throw new Error(`failed: the screen does not say ${what}, but ${now}`); await new Promise((r) => setTimeout(r, 100)); }
};
try {
  running = await start(0, [], "", { SHOP_MACHINES: "ada,router", SHOP_SPEED: "4" });
  process.env.LOCALE = "de-DE";
  ({ browser, page, app } = await visit(running, () => { failed = true; }));

  // In a German browser it is offered, with the warning, and all stays in English until somebody says so.
  await says("#tongue", "Diese App gibt es auch auf Deutsch.");
  check((await text("#tongue")).includes("niemand hat sie geprüft"), "the offer says that nobody has checked it");
  await says("#stations", "Is the bed empty?");
  await picture("offer");
  await app.locator('#tongue [data-code="de"]').click();
  await says("#stations", "Ist es leer? (Bett)");
  await says("#add", "Etwas zum Herstellen hinzufügen");
  check((await text("#tongue")).includes("niemand hat sie geprüft"), "and it goes on saying so");
  await shows("Is the bed empty?");
  step("a browser in German is offered German, with a warning, and the printer stays as it is");

  // What people call something stays.
  await app.locator("#files").setInputFiles([file("Bed.gcode", "; filament_type = PLA\n; layer_height = 0.2\nG28\nM109 S200\nG1 X50 Y50 Z0.2 F3000\nG1 X90 E10\nM104 S0\n")]);
  await says("#sheet", "Zur Warteschlange hinzufügen");
  await app.locator('#sheet [data-act="add-done"]').first().click();
  await says("#queue", "Wartet auf PLA");
  await says("#queue", /Bed/);
  await picture("german");
  step("names are left as they are");

  // One tap, and all of it is in English again. The browser remembers that.
  await app.locator('#tongue [data-code=""]').click();
  await says("#stations", "Is the bed empty?");
  await says("#queue", "To make");
  check(await text("#tongue") === "", "and nothing more is offered");
  step("one tap goes back to English");

  // For the device, and with it for its screen.
  const pick = async (code) => {
    await app.locator('#stations [data-act="more"], #stations [aria-label^="More about"], #stations [aria-label^="Mehr zu"]').first().click();
    await app.locator('#sheet [data-act="tongues"]').click();
    await app.locator(`#sheet [data-act="tongue-pick"][data-code="${code}"]`).click();
  };
  await pick("uk");
  await says("#sheet", "ніхто його не перевіряв");
  check((await text("#sheet")).includes("nobody has checked it"), "whoever chooses it is told in both languages");
  await picture("choose");
  await app.locator('#sheet [data-act="tongue-set"]').click();
  await says("#stations", "Чи порожньо? (стіл)");
  await says("#tongue", "Зрозуміло");
  await app.locator('#tongue [data-act="tongue-warned"]').click();
  await says("#tongue", "ніхто його не перевіряв");
  await shows("Ніхто цього не перевіряв.");
  const { buttons } = await screen("words"), button = buttons.find((it) => it.label === "I understand");
  await new Promise((r) => setTimeout(r, 500));
  await screen(`finger/${button.x}/${button.y}`);
  await screen("finger");
  await shows("Чи порожньо?");
  step("the device's own language is on its screen, too, which warns by itself");

  // Every language does something, and English is there again in the end.
  for (const [code, is] of [["cs", "Je to prázdné?"], ["es", "¿Está vacío?"], ["fr", "Est-ce vide ?"], ["it", "È vuoto?"], ["ja", "空ですか?"], ["pl", "Czy jest pusto?"]]) {
    await app.locator("body").evaluate((_, code) => setTongue(code), code);
    await says("#stations", is);
    await says("#tongue", /./);
  }
  await app.locator("body").evaluate(() => setTongue(""));
  await says("#stations", "Is the bed empty?");
  await shows("Is the bed empty?");
  step("all eight are there, and English again");

  // The slicers are pages of their own, which know nothing of other languages.
  await app.locator("body").evaluate(() => setTongue("de"));
  await says("#stations", "Ist es leer? (Bett)");
  const de = new Map(readFileSync(join(import.meta.dirname, "../../words/de.tsv"), "utf8").split("\n").map((line) => line.split("\t")));
  const triangles = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].flatMap(([a, b, c, e]) => [[a, b, c], [a, c, e]]), stl = Buffer.alloc(84 + 50 * triangles.length);
  stl.writeUInt32LE(triangles.length, 80);
  triangles.forEach((t, i) => t.flatMap((n) => [n & 1 ? 20 : 0, n & 2 ? 20 : 0, n & 4 ? 5 : 0]).forEach((v, k) => stl.writeFloatLE(v, 84 + 50 * i + 12 + 4 * k)));
  for (const [how, frame, all] of [["Print it", "#slicer", ["Slice", "Add a model"]], ["Mill it", "#miller", ["Tip forward"]]]) {
    await app.locator("#files").setInputFiles([{ name: "Size.stl", mimeType: "model/stl", buffer: stl }]);
    await app.locator("#sheet").getByRole("button", { name: de.get(how), exact: true }).click();
    const inside = app.frameLocator(frame);
    for (const it of all) await inside.getByText(de.get(it), { exact: true }).first().waitFor({ timeout: 60000 });
    await picture(frame.slice(1));
    const left = await inside.locator("body").evaluate(() => [...hsTongue.missed]);
    if (process.env.LEFT) console.log(left);
    check(!left.some((it) => / .* /.test(it)), `all of it is in German: ${left}`);
    if (frame === "#slicer") {
      // Cura's own settings are in the words of Cura's translation, and are found by them.
      const curas = readFileSync(join(import.meta.dirname, "../../web/slicer/words/de.tsv"), "utf8").split("\n").map((line) => line.split("\t")), of = (whose) => curas.find(([it]) => it === whose)[2];
      await inside.getByRole("button", { name: de.get("More settings"), exact: true }).click();
      const list = inside.locator("#setting-list");
      await list.locator("summary", { hasText: of("infill label") }).click();
      await picture("curas-settings");
      const names = new Set(curas.map((line) => line[2])), shown = await list.locator(".setting .label").allInnerTexts();
      const english = shown.filter((it) => !names.has(it));
      check(shown.length > 10 && !english.length, `Cura's settings are in German: ${shown.length}, ${english}`);
      await inside.locator("#find-setting").fill(of("infill_pattern label"));
      await list.getByRole("button", { name: of("infill_pattern label") }).first().click();
      const about = await list.locator(".about:visible").first().innerText();
      check(about.includes("•") && !about.includes("<") && about.includes("Gyroid"), `what it does is said in German, too: ${about}`);
      check((await list.locator("select").first().locator("option").allInnerTexts()).includes(of("infill_pattern option triangles")), "and so are its choices");
      await picture("curas-setting");
      await inside.locator("#settings-close").click();
    }
    await app.locator("body").evaluate(() => Object.values(benches).forEach((it) => it?.open && leaveBench(it)));
  }
  step("a slicer is in the language of the app");

  // What was chosen in Home Secure's own app goes for this one, too, before anything was said here.
  await page.evaluate(() => localStorage.setItem("home-secure/tongue", "fr"));
  await page.reload();
  await page.click("#unlock");
  await page.locator(".devices li .open").first().click({ timeout: 20000 });
  const french = Object.fromEntries(readFileSync(join(import.meta.dirname, "../../words/fr.tsv"), "utf8").split("\n").filter(Boolean).map((line) => line.split("\t")));
  await says("#add", french["Add something to make"]);
  await says("#tongue", french["This translation was made by a machine, and nobody has checked it."]);
  await picture("from-outside");
  step("it is in the language that was chosen in Home Secure");
} catch (error) {
  failed = true;
  console.error(error);
  await picture("failed").catch(() => {});
} finally {
  await browser?.close();
  running?.device.kill();
}
process.exit(failed ? 1 : 0);
