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
- **`printers.py`** makes up printers (Cartesian, CoreXY and delta, or [others](#beside-klipper-step-by-step), with any limits, input
  shaping and pressure advance) and jobs: long lines, zigzags, curves in fine pieces, what
  slicers write around a layer, spirals, wipes, anything after anything, with `M204`,
  `SET_VELOCITY_LIMIT`, `SET_PRESSURE_ADVANCE`, `SET_INPUT_SHAPER`, `M220`, `M221`, `G92`,
  `SET_GCODE_OFFSET`, `G10`, `G11`, `SET_RETRACTION`, states that are saved and restored,
  commands that nobody knows, macros (`MACROS`), and places and filament said from zero or from where it is.

`manual.py 1 50` compares motors of `[manual_stepper]` in the same way, by themselves while the head goes on and as axes of
its moves. 50 jobs with 6.4 million steps are the same to within two fifths of a step. A pause may be a millisecond longer or shorter.

`compare.py ways 1 10` does the same with machines that few people have: CoreXZ, the hybrids, `rotary_delta`,
`deltesian`, `polar`, `winch` and `generic_cartesian`. `ways.py` has how the motors of each go, written down once more. The
polar one keeps away from the middle of its bed, where Klipper is slower on purpose here (`docs/machine.md`).

`compare.py bends 1 30` does the same with what is done to a move between the G-code and the
motors: objects that are left out, axes that are not square, a bed that leans, and towers to find a setting
with. Of 122 such jobs one was off, by 4 µm: its extruder turned round every 0.02 mm.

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

`shapers.py target/klipper target/release/examples/find 60` makes up heads that ring, shakes them as Klipper does, and compares
which input shaper the two find to suit them (`cargo build --release -p hs-shake --example find`).

## Everything but the steps

These run Klipper as on a printer (`live.py`), with a clock that is not real and with heaters that are
simulated as Print Secure's are, where `reference.py` runs it without.

- `node tools/klipper/all.mjs target/release/examples/reads` (after `cargo build --release -p hs-boards --examples`) takes every
  `printer.cfg` that comes with Klipper, or that it is tested with, through the app and into the firmware's own reading of it, and says which are refused.
- `heat.py 1 100` makes up heaters, sensors and what those read, also when something is wrong, and
  compares every reading: the power, when it is there, what is noticed, what `PID_CALIBRATE` comes to. It
  needs `target/release/heat`, which is built with `steps`.
- `outputs.py 1 100` makes up prints, and compares both fans, what the heaters are asked for, how long
  everything waits, and when the motors are let go. Klipper reads ahead, so two simulated
  heaters never get hot at quite the same moment: each wait is held against how hot its own heater was.
- `extras.py 1 100` makes up printers with what not every one has: more fans of every kind, pins, lights,
  servos and a chamber heater. It compares what every pin and every light is told, and when.
- `refusals.py` gives both some 320 lines, one at a time. What only one refuses is in there, with why.
- `paired.py` writes `crates/hs-boards/src/paired.txt`: what Klipper makes of what chips on two wires say, for a test there
  to come to the same.

`outputs.py show <seed>` and `heat.py show <seed>` show one of them. What came out is in
[`docs/machine.md`](../../docs/machine.md#beside-klipper).

## Templates

`templates.py 1 20000` makes up templates, works them out with Jinja as Klipper sets it up and with
`crates/hs-macro`, and compares. `templates.py show <seed>` shows one. It needs
`cargo build --release -p hs-macro --example render`. CI does the first 20,000.

## Uneven beds

`meshes.py 1 1000` makes up `[bed_mesh]` sections and beds, and compares where those are felt, what is made of that, and by how much
the nozzle goes up or down at places anywhere with what Klipper's `bed_mesh.py` does. It needs
`cargo build --release -p hs-macro --example mesh`.

## What says how far a motor has turned

`angles.py 1 1000` makes up what an `[angle]` says at each step of a motor, and compares what `ANGLE_CALIBRATE` makes of that with
Klipper's `angle.py`. It needs `cargo build --release -p hs-macro --example angle`.

## Samples for another computer

`tapes.py 1 1000` makes up what accelerometers and angle sensors measure, with gaps, and compares the tables that the app makes of it with
what Klipper's `shaper_calibrate.py` and `angle.py` come to. It needs Node.

## A Palette 2

`palettes.py 1 1000` makes up prints for a Palette 2 and what that says meanwhile, and compares what it is told, and what the printer does, with
Klipper's `palette2.py`. A quarter of them asks for more than a file has, and Klipper goes down with those. It needs
`cargo build --release -p hs-macro --example palette`.

## Where a motor is when its switch closes

`phases.py 1 2000` makes up `[endstop_phase]` sections and where the motor was each time, and compares by how much the axis is
further than its switch says, and what `ENDSTOP_PHASE_CALIBRATE` finds, with Klipper's `endstop_phase.py`. It needs
`cargo build --release -p hs-macro --example phase`.
