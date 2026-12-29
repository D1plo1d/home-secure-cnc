# Circuit boards

The app makes G-code for two things that a workshop does with circuit boards, out of the files that
KiCad, Eagle, Altium and most others write:

- **a mill cuts the board**: round the copper that stays, the holes, and out of the stock;
- **a machine with a needle puts the parts on**: it takes them from their tapes with a vacuum, turns them,
  and sets them down in the paste.

**Tested in simulation only. Nothing was cut and no part was placed with this yet.** Begin with the
zero well above the stock, and with a needle over an empty jig.

The second is after the [RetroPopulator](https://hackaday.io/project/1605-retro-populator) of 2014, which made
a pick and place machine out of a 3D printer, and [PopCAM](https://github.com/retropopulator/PopCAM), which
wrote its G-code: a jig with boards and tapes at known places. New here are a needle that turns, tapes that are
counted, a vacuum that is switched, going to look at every place first, and files from more than Eagle.

## Milling a board

Drop the files on the app: Gerber and drill files, or the archive (`.zip`) as it goes to a board house.
Then

1. look whether it knows what each file is. Gerber files say so themselves, or else their names do;
2. say which copper is cut, how thick the stock is, and what the tools do;
3. look at what comes out, and add it to the queue.

**No width, depth, speed or feed is suggested**, as for every [mill](mill.md). What was typed is kept with the
machine. Seen in the picture: dark copper stays, light copper is left over, green is laid bare, and
what is still joined and should not be is red. It says before anything is cut

- where the tool cuts too wide to get between two pieces of copper, so that they stay joined;
- which holes none of the drills fits, and that are too narrow for the end mill as well;
- that a tool would go deeper than it is long, which it does not let into the queue.

**What the G-code does**

- Zero is the front left corner of the stock, on the copper.
- It goes round the copper with a V-bit or an end mill, in as many lines as the width that is to be bare
  takes, or until all the rest is gone (a width of 100). A V-bit cuts wider the deeper it goes; the app says how wide.
- Holes are drilled in steps, the narrowest first. One that no drill fits is milled in a spiral, and so are
  slots.
- The board is cut out last, along the middle of the line that is drawn for its edge, with what is cut out of its inside
  before that. It hangs on bridges until somebody breaks it out.
- Several copies lie side by side on one piece of stock.
- **Two sides**: the front is cut first, then the holes and two more for pins. The machine waits, and says so.
  The stock is turned over like a page, onto the pins, and only then comes the other side. It takes pins and
  a drill of the same width, or a [camera](#by-sight).

**Copper that is not flat** is the most usual reason for a board that did not come out: a cut is 0.1 mm deep, and
stock bends by more. *Touch it first* has the tool itself touch the copper at 7 × 7 places before it cuts, with the
spindle at rest, and follow it from then on. It is the wire of the [touch plate](../firmware/README.md), clipped
to the copper, with the other one on the tool. If it touches nothing within a millimetre below the zero, the job ends. On a
machine that is not there, with copper that is 0.5 mm out, cuts of 0.1 mm come out between 0.07 and 0.13 mm deep.

## Putting parts on

This takes a machine with a needle: *A pick and place machine* in the [setup](setup.md), with X, Y and Z, the needle, a
motor that turns it if there is one, and a pump or a valve for its vacuum if the board switches that.

Drop the list of parts on the app, and the file with the edge of the board if there is one:

| | |
|---|---|
| KiCad | the board itself (`.kicad_pcb`), or its placement file (`.pos`, `.csv`) |
| Eagle | the board itself (`.brd`, 6 or newer) |
| Altium and others | a table (`.csv`, `.txt`) with columns for the name, X, Y, the angle and the side, in mm, mil or inches |

Only parts with pads and no legs are taken from KiCad's and Eagle's own files. Then say

- **where the boards are**: the front left corner of each, how high its top is, and by how much it is turned;
- **where the tapes are**: the middle of the next part and how high its top is, which way the ones after it are and how
  far apart, how many are left, how thick a part is, and how it lies;
- how fast and how high it goes.

*Where the needle is now* fills in a place that somebody has brought the needle to. All of it is measured
from the zero, which is where the needle touches the front left corner of the jig, and is kept with the machine. Once a job is in the
queue, its parts are counted off the tapes.

The lowest parts go on first, so that the needle does not run into those that are there. What is in no tape, or runs
out, is left out, and the app says so before. If nothing turns the needle, a part can only go on as it lies
in its tape: the app says which tapes would have to lie which way. Before the first part it goes to the corner of each board and
to each tape, a little above it, and waits for somebody to look.

**What the G-code says**: `SET_PIN PIN=vacuum VALUE=1` and `0`, `E` in degrees against the clock for the needle, and `G4 P` for the
time it waits. The motor of the needle is on the pins of a printer's extruder.

**Parts on the back**: in tables programs differ in how they count the angle of those. KiCad's and Eagle's own files say which
way they mean it. For the others have a look at the first part of each kind before there is paste on the board.

## By sight

With [cameras](camera.md#cameras-that-a-machine-finds-its-way-by) nothing has to lie exactly where the app has it. Each is of
use without the other, and the app says what they will do before a job goes into the queue.

**The camera beside the needle**, before the first part:

- finds **every board** by two marks. The app takes them out of the file: fiducials (`FID1`, or a footprint called
  `Fiducial`), or else the two holes that are furthest apart. Up to 3 mm off, and turned, is fine. If they are not
  as far apart as in the file it is another board, and the machine stops and says so;
- finds **every tape** by its holes, near the next part and up to 40 mm further on: 1.5 mm wide, and always as far from the
  parts as the width of the tape has it. Which hole is nearest to the next part is counted on with the tape.

**The camera that looks up**, with every part: it is held over it once, turned until it is as it is to be on the board,
looked at again, and put down by as much beside as it hangs beside the needle. What is not seen, is turned by more than 30°, or
is another size than the parts of that tape before it goes to the place for bad parts, and the next one is taken. After three
in a row, or when the tape is empty, the machine waits for somebody.

**A board with copper on both sides** needs no pins if there is a camera beside the spindle. Two holes are drilled beside the
board, right through. Turned over and fixed about where it was, the camera finds them, and the back is cut turned and
moved by as much.

Whenever something is not to be seen the machine stops with the needle up, says what it was looking for, in the app
and on its screen, and looks again when somebody has pressed *Carry on*.

**How exact.** On 25 tables that are not there, with boards and tapes up to 1.5 mm and 1.5° off, and parts up to 6° in their
pockets, all 300 parts were put to within 0.04 mm and 1.2° of where they belong. A real machine adds its own play, and
a real camera its lens.

**What the G-code says.** `SEE_BEGIN` (how it goes), `SEE_BOARD`, `SEE_TAPE`, `SEE_PART` and `SEE_STOCK`. The motors' core asks
what such a line comes to, as it does for a [macro](macros.md), and gets the moves from `crates/hs-shop/src/sight.rs`, with looks
in between. `LAY_STOCK X= Y= TURN=` moves and turns all that a mill's job does after it, about its zero. Such a file goes only
to a machine whose cameras have been set up.

## Where it is

`crates/hs-board` does the work, in WebAssembly (`web/board/build.sh`); `web/board` is its page, and its file is
130 kB, on the SD card or in the browser as every [slicer](slicer.md#which-slicer-a-printer-has).

## What was tested

- `crates/hs-shop/tests/sight.rs` and `tools/shop-sim/sight.mjs`: all of [by sight](#by-sight), from pictures of a table to
  where the parts lie in the end.
- `crates/hs-board/src/tests.rs` reads the G-code of 60 random boards with a program that shares nothing with the one that
  made it. No copper that should stay is touched, no two pieces stay joined without its being said, every
  hole is where it belongs, and the board has the size that it was drawn with.
- `tools/board/gerber.py` compares how Gerber and drill files are read with
  [gerbonara](https://gitlab.com/gerbolyze/gerbonara). The copper, masks and holes of eight boards that people have made are the same.
- `tools/motion-sim/tests` has a needle put parts on and a router cut uneven copper, and measures from the pulses of their
  motors where they went.
- `tools/shop-sim/board.mjs` does all of it in Chrome, from the files to the finished job.

## Not there

- Tapes that are pulled along. They lie still, and the needle goes along them.
- Solder paste, masks and lettering: neither is milled nor put on.
- Copper inside a board, and drills that go only part of the way.
- Changing the needle for large parts.
