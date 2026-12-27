# Motion

How `hs-motion` turns moves into step pulses, and why it is built this way.
It has been tested in simulation only. **No motor has turned yet.**

## The path of a move

```
program (WebAssembly, may stall)
   │  moves: where to, how much filament, how fast
   ▼
Planner      looks ahead over the queue, settles one move at a time
   │  segments: constant acceleration along a line
   ▼
Renderer     every 100 µs: position → shaping, pressure advance → motors → steps
   │  words: step and direction pins, one word a microsecond
   ▼
DMA          plays the words on the pins, whatever the processor is doing
```

Only the last two are hard real time. The words are rendered some milliseconds
ahead, so the deadline is "refill the buffer in time", not "make this pulse now".

## On the device (planned)

- The planner and renderer have the ESP32-S31's second core to themselves.
- The renderer refills the DMA buffer from an interrupt. The planner runs below
  it and keeps a short ring of segments (some 50 ms) between them.
- Moves come from the other core through a lock-free queue.
- `Engine` runs both in one call. That is for the simulator and for machines
  that can afford it: settling a move sometimes means looking over the whole
  queue again.

## Planning

All of this is as Klipper does it, move by move ([below](#beside-klipper-step-by-step)).

- **Corners** are taken as if rounded off by a circle that touches both lines,
  at the usual acceleration. One number sets the size of all of them: the speed
  for a right angle (`corner_speed`). It is less where an axis that accelerates
  less has a part in it.
- **Curves in fine pieces** are held to the acceleration of the circle that fits
  in half of each piece.
- **Zigzags**: a second, gentler plan, with part of the acceleration, says how
  fast the head may go between one slowing down and the next (`cruise_ratio`). Short
  moves then spend part of their length at an even speed and do not shake the machine.
  To get there it has all of the acceleration.
- **The extruder** has limits of its own for what it does alone or pulls back.
- **Always able to stop.** The plan assumes that nothing will follow the queue,
  and only the oldest move is ever settled. If a program stalls or is replaced
  while printing, the machine slows down along its path and waits.
- **Limits are the firmware's.** A move outside the machine, or with a number
  that is not one, is refused. Speed and acceleration are held to the limits
  whatever a program asks for.

## Rendering

Everything is done once every 100 µs, for all axes, whatever the plan:

- **Position** from the current segment.
- **The bed's height** there, if it was measured, and on a **delta** where the three
  carriages are for it. Nothing is cut into short lines for that.
- **Input shaping** (all of Klipper's shapers) is two to five taps on a line of past
  positions, or between two of them.
- **Pressure advance** adds filament in proportion to its speed, and smooths the
  result with a triangular window. The window is two running averages in a row,
  so its length costs nothing.
- All axes are delayed to match the slowest filter, so they stay in step.
- **A laser's beam** goes through the extruder's filter in place of filament while it is the laser
  that works, so it is as late as the head, and into the same words as the steps ([`laser.md`](laser.md)).
- **Steps**: between two samples each motor goes at an even speed. At 20 m/s²
  that is at most 0.025 µm off. An adder finds the microsecond of each step.
- Positions and sums are whole numbers, so errors do not add up over a print.

### What it costs

Instructions, counted under QEMU by `bench/device/run.sh`. Real cores take
somewhat more cycles than instructions; that needs a board to measure.

| Worst case | S31 (with FPU) | C5 (without) |
|---|---|---|
| Render 100 µs | 8,393 | 9,541 |
| Plan and render 100 µs, a delta over an uneven bed, on average | 10,953 | 37,806 |
| Cycles there are in 100 µs | 32,000 | 24,000 |
| Queue a move | 2,686 | 8,899 |
| Next segment, 128 moves queued | 6,035 | 120,024 |

An idle machine takes 7,736 on the S31, so rendering hardly depends on what is
printed. The renderer needs about 18 kB of RAM, a queue of 128 moves about
12 kB. On the C5, planning fine curves in software floating point would take
most of the only core.

### In cycles, beside a core that streams video

The S31 has 320,000 cycles in a millisecond. `HS_S31=1 bench/device/run.sh` runs the same with
the chip's caches modelled, and counts every instruction for more than it should take (jumps 3
cycles, sums with fractions 4 or 5, divisions 31). What the other core does to this one is to use
the cache that both have for data, and to be in the way at the external RAM.

| A millisecond of all that the motors' core does | On average | Worst |
|---|---|---|
| The other core does nothing | 213,000 | 277,000 |
| It has emptied the shared cache each time, and external RAM takes three times as long | 224,000 | 323,000 |
| The same on a delta over an uneven bed, without reading the file | 228,000 | 309,000 |

The job is worse than any real one: curves in pieces of 0.02 mm at 300 mm/s. So a third is left,
video takes some 5% of what there is, and a millisecond that takes longer than one is made up for
by the twelve that are ready. This was reckoned before the planner
was changed to be as Klipper's, which made the worst millisecond of a job some 7% longer.
**These are estimates.** Only a board can say what is so, and it
does: see [below](camera.md#what-to-look-at-on-a-real-board).

## What comes from Klipper

[Klipper](https://www.klipper3d.org) showed what good motion on cheap hardware
looks like. How fast to go is worked out as it does: `plan.rs` follows its look-ahead and its
limits, `shaper.rs` has its shapers, and `delta.rs` its deltas. Rendering was written from its
documentation and from the mathematics.

Klipper's code is under version 3 of the GPL, which may be combined with the AGPL that this
repository is under. A file with any in it (those three, and `heat.rs` and `sense.rs` in
`hs-cnc`) says
so, keeps Klipper's copyright notices, and is under version 3 of the GPL alone.

It also works differently where the hardware does:

| | Klipper | here |
|---|---|---|
| Where it plans | on a separate computer | on the chip |
| Finding steps | solves for the time of each step | samples every 100 µs |
| Making steps | a timer interrupt for each | DMA plays a buffer |

## Beside Klipper, step by step

[`tools/klipper`](../tools/klipper/README.md) gives Klipper and this firmware the same settings
and G-code, and compares when every motor takes every step. (Checked in simulation, against
Klipper of 22 December 2026.)

**What came out.** 400 made-up printers and jobs, 7 hours of motion and 179 million steps: half
of the steps come within 1 µs of Klipper's, 99% within 18 µs, and in 399 of the jobs every motor
is where Klipper has it to within some 1 µm, but for what two clocks drift apart in a minute. The
one that is left has a move that is 60 µs slower by a rounding. Prints of 15 minutes, sliced by
PrusaSlicer for Klipper, with input shaping and pressure advance on a CoreXY:

| | Klipper | here, before | now |
|---|---|---|---|
| A vase with infill | 891.6 s | 62 s quicker | 28 µs slower |
| A gear | 1037.5 s | 177 s quicker | 115 µs slower |
| A fine-toothed disc | 1023.5 s | 128 s quicker | 23 µs slower |

That was by accident, and is as with Klipper now:

- `M204`, `SET_VELOCITY_LIMIT`, `SET_PRESSURE_ADVANCE` and `M221` were passed over. Walls were
  printed as hard as infill. Without `M204` in the files it was 1 to 12 s slower than Klipper.
- Curves in fine pieces got up to speed with half of the acceleration (`minimum_cruise_ratio`),
  and so did filament that was pulled back or pushed again.
- Corners in which Z has a part were taken faster than Klipper takes them.
- Lines with much filament were held to what the extruder may do alone.
- Without `max_extrude_only_velocity` and `max_extrude_only_accel` it had 40 mm/s and
  1000 mm/s², not what Klipper works out. Four of the app's printers had lost these or
  `minimum_cruise_ratio`.
- Impulses of input shaping were rounded to 100 µs, so that X and Y were up to 50 µs apart. EI
  had a textbook's impulses instead of Klipper's, and `damping_ratio_x` and `_y` were not read.
- Filament was smoothed also without pressure advance.
- After `G90` filament was taken to be said from zero, also after `M83`.
- Every job began with up to three quarters of a step of each motor forgotten.
- Places were in single precision, too coarse for the direction of very short moves.

### What is different on purpose

| | Klipper | here |
|---|---|---|
| The first step after a motor has turned round | at half a step | a quarter of a step later, so that it does not tremble. Klipper drops steps to and fro within 0.75 ms instead |
| Moves shorter than 5 µm on each axis | planned like any other, so the head nearly stops | joined to the next |
| Look-ahead | by time, any number of moves | 128 moves. Very short ones at high speed come out slower: see below |
| `M204` and `SET_VELOCITY_LIMIT` | may ask for more than `printer.cfg` has, and count until it is restarted | held to `printer.cfg`, and count for one job |
| Speed | any | up to 1000 mm/s, and 200,000 steps a second |
| `M220` | any | 10 to 300% |
| `pressure_advance_smooth_time` | up to 0.2 s | up to 0.05 s, in steps of 0.2 ms |
| `G4`, `M400`, pressure advance on or off, `SET_INPUT_SHAPER` | go on at once | wait for the motors to rest first, some hundredths of a second |
| `G2`, `G3` | pieces of 1 mm, by `I` and `J` | pieces that are at most 0.005 mm off, by `R` too |
| An uneven bed | moves are split | followed every 100 µs |
| Outside the machine | an error | an error if filament is laid down; otherwise it stops at the edge |

**What 128 moves cost.** The head never goes faster than it could stop within the moves that are
known, so what counts is how long they are. Circles, on a CoreXY with input shaping:

| Each move | 150 mm/s, 5000 mm/s² | 300, 5000 | 300, 10,000 | 500, 20,000 |
|---|---|---|---|---|
| 0.02 mm | 13% slower | 13% | 13% | 13% |
| 0.05 mm | 0 | 41% | 16% | 31% |
| 0.1 mm | 0 | 16% | 0 | 0 |
| 0.2 mm | 0 | 0 | 0 | 0 |

No sliced print came near that. Three finely curved models, sliced by PrusaSlicer at its usual
resolution and at a twelfth of that, at 150 to 500 mm/s and with 5000 to 20,000 mm/s², took as long
with 128 moves as with 4096 in all of 24 prints: half of their moves are longer than 0.4 mm.

## Not built yet

- Anything on a chip: DMA output, the second core, measurements.
