# A laser cutter

Add a laser as any other machine, "A laser cutter" in the app's list, or to a printer or a router
that is there already, in its settings. It can be a diode or a CO₂ tube. It takes G-code from
LightBurn and others that write for Grbl, a drawing (SVG or DXF) that the app itself turns into
cuts and engravings, or the parts of an [assembly](assembly.md) that are cut from sheets. **Tested in simulation only. No laser has been driven by this yet.**

## What this does not keep you safe from

A laser can blind somebody across the room and set the house on fire, and this is software on
one chip that nobody has certified for anything. So, whatever is written below:

- **The lid's switch has to cut the laser's own power as well**, by itself and not through this
  chip. The input here is so that the job waits and can go on, and not so that eyes are safe.
- **Somebody stays with it while it cuts**, with something to put a fire out. The app says so
  each time, and asks twice before it starts. It cannot know whether anybody is there.
- Without a lid, everybody in the room needs goggles made for that laser's light: 10,600 nm for
  a CO₂ tube, and for a diode what its label says.
- A key, an emergency stop, a flame sensor: anything that should put the beam out goes in one
  loop with the lid's switch.

## A diode or a CO₂ tube

The setup asks which it is, and what differs:

| | Diode | CO₂ |
|---|---|---|
| cooling | has a fan of its own; a sensor can be said | **has to have a sensor**: a tube without water cracks within a minute, and settings without `cooling_pin` are refused |
| the least power that lights it | not asked | asked. Below it a tube stays dark, so where there is to be light at all there is never less than that |
| the most power | what its maker allows | the same, and the app says that a tube wears out quickly at 100% |
| what the app warns of | clear plastic lets blue light through | bare metal throws its light back |

## The lid

One input, for a switch or a sensor that connects it to ground while the lid is shut: a
microswitch, a reed switch, or a Hall sensor with an open collector. Several, of a lid and a door,
go one after the other on the same wire, and any of them opens it. Setup has a person open and shut
it once before the machine gets anything to make.

It counts for the laser alone. On a machine that prints as well, a print goes on with the lid open,
as there can be no light then.

## Beside a print head or a spindle

A machine has a set of tools, and one of them works at a time: what a file is for says which. The
others are put away, and the rest of this is so that they cannot reach each other:

- **The pin is not connected.** The laser's pulses are on the line that the extruder's steps are on.
  Each has a pin of its own, and only the one that works is connected to that line, by the chip's
  own switchboard. It is changed at rest, once every step is out, and the other pin is low from then
  on. A print's steps cannot become light, and light cannot turn the extruder.
- **Nothing drips on the sheet.** Taking the laser turns the heaters off. If the nozzle is above
  100 °C when a cut starts, it pulls its filament back, goes up and to a corner, and waits there
  until it no longer drips. Then it goes back to where it was put.
- **A print starts by itself, a cut never does**, on the same machine as well.
- **Each tool has a zero of its own.** The laser's begins where the print head's is, by how far the
  beam is from the nozzle (`x_offset`, `y_offset`). So a file cuts at the same place of the bed as
  a print has it: leave a print where it is, and engrave it. How high it has to be to be sharp is
  up to a person.
- How uneven the bed is was measured for the print head, and only that follows it.

## How the beam is made

Its power is a pin that is high for a share of the time (PWM), and it gets one of the eight lines
that the motors' pulses leave by. A word of pulses, one for each microsecond, has both the steps
and the beam, so the two cannot drift apart: what the beam does belongs to where the head is, to
the microsecond, also with input shaping, which holds the light back by as much as the head.

- **A move asks for light, and nothing else can.** With the head at rest there is none: not in a
  pause, not when the next part of the file is late, not at the end. The one exception is `G4`
  with `M3`, which burns through before a cut, for 5 s at the most.
- `M4` gives each millimetre the same, by making the beam weaker where the head slows down for a
  corner. `M3` keeps the power as it is. A sample of 100 µs with the end of one line and the
  beginning of the next in it gets what the two come to.
- A pause slows down along the line and goes on from the very place: with `M4` nothing shows.
- Nothing that is engraved needs room beside it for speeding up.
- Speed and power can be changed while it cuts. Power counts from the next microsecond that is
  not made yet, 12 ms later, and is never more than `max_power`.

## Two pins for one beam

The pulses leave by DMA. Were they to stand still, the beam's pin would stand still too, perhaps
high. So there is a **second pin**, which has nothing to do with them. It is high only during a
job, and goes low within a millisecond or two, as far as that can be said without a chip, when

| | What the job does |
|---|---|
| the lid is opened | comes to rest, and waits for a person. Shutting it starts nothing |
| the cooling is gone | the same |
| somebody presses Stop, or gives up | ends |
| the pulses run dry | ends: the chip restarts |

What was not cut from the lid being opened until the head came to rest is not cut later: the head
goes on from where it stopped. With 3,000 mm/s² that is 0.3 mm at 20 mm/s, and
nearly 2 cm at 300 mm/s. The app says to look.

What is left: if the core that does all of this hangs, the beam can stay on, in one place, until
the watchdog restarts the chip half a second later.

### Wiring it

| Pin (placeholders, `firmware/src/board.rs`) | To |
|---|---|
| GPIO23 | the laser's power input (PWM, TTL, `IN`), with a resistor to ground |
| GPIO1 | what lets it have its power: a relay, or the enable input. Also with a resistor to ground |
| GPIO24 | the lid's switch or sensor, to ground |
| GPIO25 | the flow switch or the chiller's contact, to ground |
| GPIO0 | air at the nozzle: `M7` and `M8`, `M9` |
| GPIO8 | what draws the fumes off: during a job and for a minute after |

All of them are the laser's alone, so a printer's pins are free for a print head, a probe and a
filament sensor on the same machine.

- **Off has to be low.** The pins of a chip that starts drive nothing. An input that is on while it
  gets nothing needs an inverter in between; settings that say so (`pwm_pin: !`) are refused.
- **The two switches are closed while all is well**, so that a wire that has come off counts as
  open. The other way round is refused.
- Many inputs want 5 V, and the chip has 3.3 V.

## Its settings

The app asks for all of it, and nothing is guessed. Besides the motors (`docs/setup.md`):

| `[laser]` | |
|---|---|
| `type` | `diode` or `co2` |
| `x_offset`, `y_offset` | how far the beam is to the right of the nozzle, or else of the spindle, and behind it, in mm. Only with one of them |
| `cycle_time` | how long a cycle of its power input is, in seconds: 0.00002 to 0.002. Its manual says how fast it may be |
| `max_power` | the most it ever gets, from 0 to 1 |
| `min_power` | the least where there is any, from 0 to 0.5. 0 unless said otherwise |
| `scale` | the number behind `S` that is full power. 1000 unless said otherwise, as in Grbl (`$30`) and LightBurn |
| `lid_pin`, `cooling_pin` | `^!` and any name, or `none`. It has to be said, whichever it is |

With an `[extruder]` in it too this is also a printer, and with a `[spindle]` a router. Then there
has to be a `[stepper_z]`. A belt does not go with a laser.

Without `[stepper_z]` nothing goes up or down, as in most: Z is 0 for good. With it, it homes and
is set to zero like the other two. X and Y, and Z, have switches, or are
pushed to their ends by hand ([how](setup.md#without-switches)), as many open diode lasers are.

## Its G-code

As Grbl has it in laser mode, so LightBurn's "GRBL" devices suit: `M3`, `M4`, `M5`, `S` on any
line and without stopping for it, `G0` always in the dark. Different from Grbl: with `M3` and the
head at rest there is no beam.

A file is known to be for a laser by LightBurn's first line, or because a spindle turns in it and
nothing ever goes down. What asks for a higher `S` than the machine's `scale` was written for
other numbers and would burn too much: no machine here makes it, and the app says why.

## In the queue

As a mill's, a laser's job waits for a person ([`shop.md`](shop.md)): sheet in, zero set, lid shut.
"Show the edge" takes the head once round where the file has its beam on, in the dark. Start has to
be pressed twice, and is refused with the lid open, without cooling, or if the job would leave the
machine from where its zero is. The printer's own screen has the same, at one press, once the zero
is set, and there somebody does stand next to it.

## From a drawing

A slicer like the one for printing, behind the same [interface](slicer.md), and in the same kind of
frame that reaches nothing else. `web/cutter` is its page and reads the drawing, and
`crates/hs-cut`, in WebAssembly, makes the G-code. It is 49 kB, and is where [all of them are](slicer.md#which-slicer-a-printer-has). The drawing stays in the browser.

- Each colour of lines or areas, or each layer of a DXF file ([what it reads](mill.md#which-files)), is cut, marked or engraved, or left out. Areas are engraved line by
  line, to and fro. What several areas of one colour cover is burnt once.
- Power, speed and how often are asked for, and kept with the machine by the name of the sheet: what
  is right depends on the laser, its lens and the wood. **Nothing is suggested.**
- **How wide a cut is** can be said for each sheet, 0 unless somebody measures it. The beam then goes
  beside the line by half of that, outside of a part and inside of a hole, so that what was drawn as
  50 mm is 50 mm, and what plugs together fits.
- First what is engraved, then what is marked, then the cuts, holes before what they are in.
- Its size is what the file says, and 96 units to an inch if it has none. It can be changed.
- Only shapes are taken over from a file: no scripts, no links to anywhere, and its styles do not
  reach the app.
- Text has to be paths already, and pictures, clips and masks are left out. The app says so for text
  and pictures.

## Parts of an assembly

Those of one sheet are laid out together, turned by a quarter if that saves some, 2 mm and the width
of a cut apart, on as few sheets as it finds. That is not always the fewest there could be: they are
laid by the rectangles that they take. The queue says which sheet to lay in.

## What was tested

`tools/motion-sim/tests/laser.rs` reads the pins and nothing else: that each millimetre gets the
same within 5%, a pause included; that engraved lines of 0.2 mm are where they should be at
200 mm/s in both directions; that the light is gone within the millisecond in which the lid opens,
the cooling fails or somebody stops it, also if the lid is shut again at once. `mixed.rs` next to it
has a machine that prints as well: that not one microsecond of a print lights anything, that
the filament does not move while it cuts, that what is burnt is within 0.15 mm of what was printed,
and that the nozzle cools at the side. `tools/shop-sim/laser.mjs` and `mixed.mjs` do the rest in
Chrome, from setting it up to measuring what was cut from a drawing.

## To try first on a real one

With the laser unplugged, on a logic analyser: both pins while the chip starts, during a job, and
when the lid opens. On a machine that prints too, also the extruder's step pin, and both during the
change from one to the other. Then with the laser at its lowest power, on something that does not burn.

## Not there yet

- A file that has the print and the cut in one: they are two jobs, and a person starts the second.
- A weak beam to point with, a rotary axis, focusing by itself, a mirror table (galvo).
- Tabs, parts laid inside of each other's holes, going back over what was not cut
  when the lid was opened.
- Pictures (PNG, JPEG) in the app; a sheet of trial squares to find power and speed with.
