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

- **Corners** are taken as if rounded off by a circle that touches both lines,
  at the usual acceleration. One number sets the size of all of them: the speed
  for a right angle (`corner_speed`).
- **Curves in fine pieces** are held to the acceleration of the circle that fits
  in half of each piece.
- **Zigzags**: a second, gentler plan, with part of the acceleration, says how
  fast each move may peak (`cruise_ratio`). Short moves then spend part of their
  length at an even speed and do not shake the machine.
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
- **Input shaping** (ZV, MZV or EI) is two or three taps on a line of past
  positions.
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
| Render 100 µs | 8,422 | 9,763 |
| Plan and render 100 µs, a delta over an uneven bed, on average | 11,756 | 46,340 |
| Cycles there are in 100 µs | 32,000 | 24,000 |
| Queue a move | 834 | 6,243 |
| Next segment, 128 moves queued | 9,178 | 160,406 |

An idle machine takes 8,403 on the S31, so rendering hardly depends on what is
printed. The renderer needs about 18 kB of RAM, a queue of 128 moves about
10 kB. On the C5, planning fine curves in software floating point would take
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
by the twelve that are ready. **These are estimates.** Only a board can say what is so, and it
does: see [below](camera.md#what-to-look-at-on-a-real-board).

## What comes from Klipper

[Klipper](https://www.klipper3d.org) showed what good motion on cheap hardware
looks like, and its documentation is the source of several ideas here: setting
corners by the speed for a right angle, the minimum cruise ratio, pressure
advance smoothed over a triangular window, the MZV shaper, and planning well
ahead of simple step output.

Apart from what deltas need, all of the motion was written from that documentation and from the mathematics,
without opening Klipper's source. Klipper's code may be used too: it is under
version 3 of the GPL, which may be combined with the AGPL that this repository is
under. A file with any in it (so far `heat.rs` and `sense.rs` in `hs-cnc`, and `delta.rs`
here) says
so, keeps Klipper's copyright notices, and is under version 3 of the GPL alone.

It also works differently where the hardware does:

| | Klipper | here |
|---|---|---|
| Where it plans | on a separate computer | on the chip |
| Finding steps | solves for the time of each step | samples every 100 µs |
| Making steps | a timer interrupt for each | DMA plays a buffer |

## Not built yet

- Anything on a chip: DMA output, the second core, measurements.
