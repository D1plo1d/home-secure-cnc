# Assemblies

A thing of many parts in one file: the models, what each is made of, how many of each, and how
they go together. Open a `.assembly` file in the app, say how many of it you want, and press Make.
The app has the slicers make the G-code for every machine that could make each part, puts all of
it in the queue as one thing, and keeps the file with it. When the parts are there, the app leads
through building it, a drawing at a time.

[`examples/pen-box.assembly`](../examples/pen-box.assembly) is one: fourteen parts, printed in two
materials and cut from plywood, held together by four screws. In
[`examples/pen-tray.assembly`](../examples/pen-tray.assembly) a router takes a tray out of a piece of
walnut, from a STEP file, and a plate with pockets out of a sheet, from a DXF drawing.

## What happens to it

- **Each part goes to the machines that can make it.** What a part is made of
  decides: models in filament are printed, drawings on a sheet are cut by a laser or a
  [mill](mill.md), and what is made from a stock is milled, from a model or a drawing. Of printers it is those that have the material on, and those
  that could take it if somebody puts it on ([below](#materials)). Each part is sliced for each kind
  of printer and each kind of filament among them, and the queue picks whoever is free first.
- **Each print knows which copy it is for.** Of three lamps the first is whole before the second is
  begun. When a print is done, the app and the printer's own screen say "put it with Lamp no. 2 of 3".
  One that came out badly, or that broke later, is made again for the lamp that lacks it.
- **What nothing here can make is said first**: that there is no laser, or no printer that gets hot
  enough. The rest can be made all the same.
- **A laser asks once for each sheet** how strong and how fast to cut it, and remembers. As
  everywhere, it never starts by itself ([`laser.md`](laser.md)). A mill asks the same way for its tools.
- **A sheet can go to the laser or to the mill** if both are here: the laser has it, unless you say
  otherwise or it has pockets.
- "Several parts on a bed" puts parts of one material on as few beds as it takes: fewer to clear,
  but if one part goes wrong, all of that bed is made again. Parts from sheets always share them.

The models are read and sliced in the browser. The file itself goes to the device, sealed as every
other file there, so that anybody who may use the queue can open the instructions later, on any
device of the group. If there is no room for it, the parts are made without.

## The instructions

They are drawn from the models: nobody has to draw them, and they cannot be of another version than
the parts. As in the leaflets that come with furniture there is a number, what to take, a line
drawing of where it goes with what is new in colour, and as few words as the author could do with.
Tap a drawing and the parts go in. Drag it to look from another side.

The first pages say which tools and screws it takes, and which parts. Opened from the queue they
say which of those are made, for the copy that is being built.

## The file

A ZIP with `assembly.json` in it and the files that this names. It may end in `.assembly` or
`.zip`. With the smallest that there can be you get a list of parts without instructions:

```json
{
  "assembly": "1.1",
  "name": "Hook",
  "materials": { "body": { "kind": "PLA" } },
  "parts": { "hook": { "file": "hook.stl", "material": "body", "count": 4 } }
}
```

`node tools/assembly/pack.mjs <directory>` makes one out of a directory, and says what is wrong with
it in the words that the app would use. All lengths are in mm, angles in degrees.

| | |
|---|---|
| `assembly` | the version of this format: `"1.1"`. Newer ones that begin with 1 are read as well, without what is new in them. 1.1 has `stock`, `body`, depths in `cut`, and STEP and DXF files |
| `name`, `by`, `licence`, `about` | for people |
| `view` | from where the drawings look: how far round, and how far above, as `[-32, 28]` |
| `materials`, `parts`, `hardware` | by names of your own choice, which the rest of the file uses |
| `tools` | what one has to have at hand: a list of words |
| `steps` | how it goes together, in order |

### Materials

For what is printed:

| | |
|---|---|
| `kind` | `"PLA"`, or several that will do, the best first: `["PETG", "ASA"]` |
| `colour` | `"#c8372d"`, or a name that the app has, such as `"black"`; or several. Without it any colour will do |
| `near` | how far from that a colour may be: 0 is exactly that one, 765 is black for white. 100 unless said otherwise, which takes one red for another and not orange |
| `finish` | `"matte"`, `"silk"` and the like, as on the spool |
| `heat` | keeps its shape at so many °C |
| `outdoors` | `true`: lasts in the sun and the rain |
| `flexible` | `true`: bends |

`heat`, `outdoors` and `flexible` find the kinds by themselves if there is no `kind`: `{ "heat": 85 }`
is ABS or ASA. With `kind`, `heat` takes out of it what would go soft.

**What is on decides.** Of all that will do, printers that have something of it on are taken, and the
part is sliced for that. "Ask for filament that is not on" adds the printers that could make it with
another spool: one of them asks for it when it is its turn. With that off nobody is asked, and a part
that nothing suits waits until somebody puts such a filament on. It is on by itself if something is
on no printer. Both can be changed in the queue later, and another filament can be chosen for each
material before.

For what is cut from a sheet:

| | |
|---|---|
| `sheet` | what it is: `"Birch plywood"` |
| `thick` | how thick. The two together are the name by which a laser remembers how to cut it |
| `size` | `[600, 400]`, if sheets are smaller than the laser |
| `colour` | for the drawings |

For what is milled out of something thicker:

| | |
|---|---|
| `stock` | what it is: `"Walnut"`. By that name a mill remembers which tools go through it, and how fast |
| `thick` | how thick it is when it is clamped. A part may be lower: the rest is taken off its top |
| `size`, `colour` | as of a sheet |

### Parts

| | |
|---|---|
| `file` | by its place in the ZIP: STL, OBJ, 3MF or STEP to print, SVG or DXF for a sheet, any of them for a stock |
| `body` | which one of a STEP file's bodies it is, by its name there; the first, if several have it. Without it, all that is in the file |
| `material` | one of the `materials` |
| `name` | for people |
| `count` | how many it takes. Without it, as many as the steps use |
| `colour` | in the drawings, if not the material's |
| `turn` | how to lay it on the bed, or in the stock: round X, then Y, then Z, as `[180, 0, 0]` |
| `print` | `layer` (mm), `infill` (%), `walls`, `supports`, `brim`. What is not said is as each printer usually does it |
| `cut` | what to do with each colour of a drawing: `{ "#ff0000": "cut", "#0000ff": "mark", "#000000": "engrave", "#00ff00": "none" }`, or with each layer of a DXF file by its name. For a mill also how deep: `{ "Feet": { "pocket": 2 }, "Fold": { "mark": 0.5 } }`; `"mark"` alone is 0.5 mm, and it does not engrave. Without `cut`, as in [`laser.md`](laser.md#from-a-drawing) |

`hardware` is what is bought: `name`, `count`, `colour`, and a `file` to draw it with, if there is one.

### Steps

```json
{ "say": "Screw them on from below.", "mind": "Stop when the foot gives.", "view": [-32, -28],
  "add": [{ "hardware": "screw", "at": [9, 9, 0], "turn": [0, 0, 0], "from": [0, 0, -40] }] }
```

| | |
|---|---|
| `say` | one sentence, if the drawing needs one |
| `mind` | a warning, in a frame of its own |
| `view` | from where to look at this step |
| `add` | what goes on: a `part` or `hardware`, once for each |
| `at`, `turn` | where the origin of its own file comes to be, and turned how, round X, then Y, then Z. A part out of a sheet has its origin at the front left corner of its outline, and lies flat from there up |
| `from` | from where it comes, as far from its place. Without it, from above |

The bodies of one STEP file have one origin. So parts that are where they belong in it need no `at`: whole
assemblies out of a CAD program come together by themselves. Before the file goes to the device the app
puts each of those bodies in it as an STL, so that nobody needs what reads STEP to open the instructions.

## What it cannot say

A file may come from anybody. So it has no G-code, no settings of a slicer by name, no start
sequences, no temperatures and nothing about a laser's power. `print` is the whole list of what it
can ask for, each within limits, and a slicer does with it what the printer's own profile allows.
It names no address, and nothing in it runs. Words from it are shown as words.

## In the queue

An assembly is a [package](shop.md#packages) like any other. What it adds is in
[`proto/shop.proto`](../proto/shop.proto): `book` is the file that has the instructions, `pieces`
says which parts of the assembly are on a bed or a sheet, and `sets` how many each copy has.

## What was tested

`tools/shop-sim/assembly.mjs` has two of a small one made in Chrome, on two simulated printers and a
laser, by the real slicers: every print says for which it is, a broken one is made again for the one
that lacks it, and what the laser cut has the size that was drawn. `mill.mjs` next to it has one with
parts out of a STEP file and a DXF drawing for a router. `crates/hs-shop/tests/assembly.rs`
and `group.rs` have the queue, also with several devices that lose touch. **Nothing was made on a real
machine yet.**

## Not there yet

- Parts that are milled from both sides.
- Reading a STEP assembly by itself as one of these: which body is made of what has to be written down.
- Instructions on paper or as a PDF.
- Which way the grain of a sheet runs: parts are turned by a quarter to save wood.
- Sheets that several copies share. Each copy has its own, so that the first is whole early.
- Several filaments in one part.
