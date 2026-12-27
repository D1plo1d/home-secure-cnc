# Milling

A mill or a router takes G-code from any CAM program. For much of what people make there is no need
for one: the app turns a model (STL, OBJ, 3MF or STEP) or a drawing (SVG or DXF) into that G-code
itself, in the browser. **Tested in simulation only. Nothing was cut with this yet.** Cut air first,
with the zero set a good way above the stock.

## What a person does

Drop a file on the app. If there is a printer or a laser as well, it asks how the thing is made. Then

1. for a model, say which side is up; for a drawing, what each colour or layer is: cut out, a pocket
   or a line, and how deep;
2. say what the stock is, and how thick;
3. say which tools there are, and how deep and how fast each goes through that stock;
4. look at what comes out, and add it to the queue.

**No depth, speed or feed is suggested.** What is right depends on the tool, the stock and how stiff the
machine is, and a wrong number breaks something. Whoever makes the tool has a table to begin with. The
numbers are kept with the machine by the name of the stock, up to about a dozen of them, and are there
the next time.

The picture of what comes out is not the model: it is the stock after every move of the G-code was
taken out of it. In red is what these tools leave standing. The app says before anything is cut

- that a tool would go deeper than its cutting edge is long, and then does not let it into the queue;
- how much is left in corners that are tighter than the tools are round;
- that something hangs over, which no tool reaches from above.

When it is its turn, the queue says which stock to clamp and which tool to put in, and asks for the next
tool by its name when it gets there. As every mill's job, it waits for a person to start it.

## What the G-code does

- **Zero is the front left corner of the stock, on its top.** What has to stay free is said as the size
  that the stock has at least. Travels are 5 mm above it, unless said otherwise.
- **The largest tool first.** It clears level by level, each no deeper than its pass, along lines of the
  same distance from what stays. A smaller one then only goes where that did not get to. Tools are
  changed as seldom as can be.
- **Walls get a pass of their own**: 0.2 mm is left on them until the level is clear.
- **What is curved is made smooth by a ball nose**, in lines that lie 10% of its width apart unless said
  otherwise. Without one the steps of the end mill stay.
- A tool goes down on a slant along the line that it cuts, no faster than its plunge, and straight down only
  in a hole that is hardly wider than itself.
- **A part hangs on bridges** until somebody cuts it off: 1.5 mm high and 5 mm wide, at least two of them,
  about 120 mm apart. With a height of 0 there are none. Then the outside is cut last, and the part has to
  be stuck down.
- Cuts go 0.3 mm into what is under the stock, so that nothing hangs on a thread.
- A V-bit cuts lines as deep as it is told. It does not carve letters by their width.

How far a tool stays from a wall is worked out from the model itself, and not from the grid on which it is
decided where it goes at all. So a part has the size that was drawn, as far as the machine and the tool do.

## Which files

| | |
|---|---|
| STL, OBJ, 3MF | as they are. STL and OBJ do not say their unit: it is mm |
| STEP (`.step`, `.stp`) | read by Open CASCADE, as in FreeCAD, in the unit that the file says. Curves become straight pieces no further than 0.01 mm from them. All that is in one file is one model; an [assembly](assembly.md) can take its bodies one by one |
| SVG | as the [laser](laser.md#from-a-drawing) takes them |
| DXF | lines, polylines with their bows, circles, arcs, ellipses, splines, and blocks with what is in them, by layer or by colour. In the unit that it says; without one mm, and the app says so. Text, hatches and 3D bodies are left out, and the app says how many; dimensions are as well. The binary kind and DWG are not read |

STEP files can be printed as well, and DXF drawings cut by a laser.

## Where it is

There is too little room in the firmware for it. So it is a file like Cura's, on the SD card and from
there in the browser: 97 kB for the slicer, and 2.4 MB for what reads STEP. The app gets each when it is
first needed, from this repository, and devices that share a queue give them to each other
([`slicer.md`](slicer.md#which-slicer-a-printer-has)). A printer without a card asks for them again after a
restart.

`crates/hs-mill` does the work, in WebAssembly (`web/mill/build.sh`). `web/mill` is its page, and
`web/cutter/drawing.js` reads drawings for this and for the laser. `web/step` has what reads STEP. All of
it runs in the locked frames that every slicer gets.

## What was tested

- `crates/hs-mill/src/tests.rs` cuts what the G-code says out of a block, with a program that shares nothing
  with the one that made it: random drawings and random piles of blocks, balls and slopes. Never is
  anything cut away that should stay by more than 0.0005 mm at straight walls, or 0.004 mm where it is
  curved; nothing travels through the stock; no pass is deeper than it may be; and every bridge holds.
- `tools/drawings/dxf.py` compares 800 random DXF drawings with how `ezdxf` reads them.
- `tools/shop-sim/mill.mjs` has a part out of a STEP file cut in Chrome by a router that is not there, and
  measures from its motors' pins where the tools went: the outside, a hole, a pocket and a round edge.

## Not there

- The other side. What is cut from below takes a second file, and turning it over by eye.
- More than three axes, threads, drilling cycles, carving by a V-bit's width, and following the grain.
- Knowing where the clamps are. The app says where nothing may stand.
- Quick answers for large reliefs: one of 280 × 180 mm with a 3 mm ball takes 40 s to work out on a computer, and
  longer on a phone.
- Speeding up where little is cut, and going in from the side in a bow. Slots are cut at full width: choose
  the depth of a pass for that.
- Inches in the app: a file may be in them, what is typed is in mm.
