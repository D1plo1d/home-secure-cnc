# Beside Klipper, step by step

Does Print Secure move a printer as Klipper does? Both get the same `printer.cfg` and the same
G-code here, and every step of every motor is compared.

```
tools/klipper/setup.sh                  # gets Klipper and builds what it needs
cargo build --release -p motion-sim
LOOK_AHEAD=far tools/klipper/compare.py fuzz 1 100
tools/klipper/compare.py job printer.cfg job.gcode 100 100 10
```

- **Klipper is Klipper.** `reference.py` runs its own host software, unchanged, as it does its
  regression tests: without a board. The steps are taken from where it keeps what it has sent.
- **Print Secure is the firmware's controller**, on a simulated machine that homes first. The
  steps are read off the pins, a word a microsecond (`motion-sim`'s `steps`).
- **`motion.py`** works out where Klipper has each motor at any moment from its plan, and is
  checked against Klipper's own steps every time. So for each step of ours it is known how far
  the motor is from where Klipper would have it step.
- **`printers.py`** makes up printers (Cartesian, CoreXY and delta, with any limits, input
  shaping and pressure advance) and jobs: long lines, zigzags, curves in fine pieces, what
  slicers write around a layer, spirals, wipes, anything after anything, with `M204`,
  `SET_VELOCITY_LIMIT`, `SET_PRESSURE_ADVANCE`, `SET_INPUT_SHAPER`, `M220`, `M221`, `G92`,
  `SET_GCODE_OFFSET`, `G10`, `G11`, `SET_RETRACTION`, states that are saved and restored,
  commands that nobody knows, macros (`MACROS`), and places and filament said from zero or from where it is.

A step may be off by 1 µm, by 5 µs and by 2 µs for each second of the job. CI compares sixty
jobs. `compare.py seed <n>` shows one of them in detail, and `docs/motion.md` has what came out
and what is different on purpose.

`LOOK_AHEAD=far` gives Print Secure room for 4096 moves instead of the chip's 128, so that only
how it plans counts. Without it, jobs of very short moves at high speed come out slower than
Klipper's.

In thousands of jobs there may be one where two speeds that the plan compares are as good as
equal. Klipper then goes by the last digit of a number in double precision, and the firmware by
that of one in single precision, and one move is some 60 µs quicker with one of them.

Jobs here keep away from what is different on purpose, or is chance with Klipper: moves
shorter than 0.006 mm, a `square_corner_velocity` of exactly 0 (rounding then decides whether
Klipper stops within a straight line), and smoothing windows that are no multiple of 0.2 ms.
Both rest before another input shaper or smoothing window: Klipper shapes the end of the last move
with the new one otherwise, and Print Secure waits until that is over.
Where the head goes straight back, rounding has Klipper turn at some 0.0006 mm/s instead of
stopping, which saves it a microsecond or two each time; `compare.py` allows for that.

## Templates

`templates.py 1 20000` makes up templates, works them out with Jinja as Klipper sets it up and with
`crates/hs-macro`, and compares. `templates.py show <seed>` shows one. It needs
`cargo build --release -p hs-macro --example render`. CI does the first 20,000.
