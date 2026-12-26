# The machine

`hs-cnc` is a 3D printer, CNC machine or laser cutter ([`laser.md`](laser.md)) above its hardware. A `Controller` reads
G-code, moves, heats, homes, pauses, and stops when something is wrong.
**Tested in simulation only.**

## Three calls

All of them take a bounded time, so that they fit on the core that makes the
pulses:

- `render` fills a buffer with pulses. Switches are read here.
- `work` does the next small piece of whatever there is to do, such as a line of
  G-code. It is called again and again between buffers.
- `tick`, ten times a second, takes the temperatures and says what the heaters,
  fan, spindle and coolant should do.

The job comes in pieces: `wants` says which bytes, `feed` takes them. The core
with the network reads the file; the core with the motors never waits for it.

## Heaters

As in Klipper, whose code this follows: PID control every 0.3 s on readings
smoothed over a second, and the checks of `verify_heater`. The settings have
Klipper's names, units and defaults, so a `printer.cfg` can be copied from.

- `M109` and `M190` wait until the temperature has settled: within 1 °C, and
  changing by less than 0.1 °C a second.
- Filament is not pushed through a nozzle below `min_extrude_temp` (170 °C).
- Nobody can ask for more than `max_temp`.
- After 10 minutes with nothing to do, also in a pause, the heaters go off. A
  paused print heats up again before it goes on. While a print waits for filament the
  bed can rest at a temperature that a person has set for the printer (0 at first: it
  goes off as well), so that the print does not come loose. That has no end, and is
  never hotter than the print had it. It warms up again as soon as somebody starts to
  change the filament.
- The nozzle's own fan runs while the nozzle is on or above 50 °C.

## What stops the machine

The controller turns everything off, and stays so until a person clears it, when:

| What | How it is noticed |
|---|---|
| A sensor is unplugged | 4 readings in a row (1.2 s) below `min_temp`, or none |
| Too hot, or a sensor is shorted | 4 readings in a row above `max_temp` |
| The heater or sensor has come loose | on for 20 s (the bed: 60 s) without gaining 2 °C |
| It loses heat | 120 °C·s spent more than 5 °C under the target |
| An axis misses its switch, or the switch is stuck | it goes 110% of its way, or the switch stays pressed |
| The motion goes wrong | the plan ran dry while moving, or steps did not fit |
| Somebody presses stop | at once, wherever it is |

This is as safe as Klipper, and no safer: a transistor that fails closed heats
whatever the software says. Doing better is for later.

## Homing

Each axis looks for its switch quickly, backs off, and touches it again slowly.
The pins run some milliseconds behind the plan, so the place where the switch
closed is worked out from how far behind they are. In simulation, homing from
anywhere agrees to 0.04 mm.

- With a **probe**, Z is found over the middle of the bed. A BLTouch's pin is out
  only while it feels, never while the head goes across.
- A **delta**'s three carriages go up together until the first closes its switch;
  then each looks for its own, and goes no further than it can have hung below the
  others.
- A **belt** has no home. Each job begins where the belt is.

## A bed that is not flat

`G29`, or `BED_MESH_CALIBRATE`, or the app has a grid of places felt, up to 9 × 9.
Where the probe does not get to, the nearest place counts. Pulses are worked out
every 100 µs, and the height of the bed under the nozzle is added there, so long
lines follow it as well as short ones. It is followed whole up to `fade_start`, and
no more from `fade_end` on. With `[bed_mesh]` a printer does this by itself before
its first print.

## Pausing

A pause slows down along the path. A mill does so at once, lifts all the way and stops
its spindle. A laser goes dark and stays where it is.

A printer first goes on to where the file goes from one place to another and lays nothing
down, so that the print has no mark of the pause. It waits for that for 2 s, or for 10 mm of filament
after a switch has seen the end of a roll; then it stops where it is. If a wheel says that
the filament does not move, it stops at once, as nothing comes out any more. It pulls the
filament back as far as the file itself does between two lines, lifts, and goes to the
corner furthest from what it has laid down, where it can drip. It stays above
the print if something that is made already may be in the way.

Carrying on undoes that, and goes on from the very place. New filament that was pushed
through meanwhile is pulled back by the same amount, counting what the file had pulled
back already, so that nothing comes out until the file asks for it.

Heat and fan change when the head gets to that place in the file, not when the
line is read, which can be 128 moves earlier.

## G-code

What a slicer has a printer do before and after a print often counts on Marlin,
which stops at the edge. So a printer's move that lays nothing down goes no further
than it can. A move that does lay something down outside ends the job.

Moves (`G0`, `G1`), arcs (`G2`, `G3`, by centre or radius, on the bed's plane),
`G4`, `G10 L20`, `G20`, `G21`, `G28`, `G38.2`, `G53`, `G90` to `G92`, `M0`, `M1`,
`M2`, `M3` to `M9`, `M25`, `M30`, `M73`, `M82`, `M83`, `M104`, `M106`, `M107`,
`M109`, `M140`, `M190`, `M220`, `M400`, `M600`, `M601`.

- Of Klipper's own commands, those for heaters: `SET_HEATER_TEMPERATURE`,
  `TURN_OFF_HEATERS` and `TEMPERATURE_WAIT`, for `extruder` and `heater_bed`.
- Other `M` codes and word commands are passed over.
- Canned drilling cycles, cutter compensation and other planes end the job with
  a reason and the line: leaving them out would spoil the work.

## Not built yet

Tool length tables, `G54` to `G59`, tuning by itself (`DELTA_CALIBRATE`,
resonance, pressure advance), several nozzles, several motors for
Z.
