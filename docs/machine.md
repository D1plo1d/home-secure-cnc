# The machine

`hs-cnc` is a 3D printer or CNC machine above its hardware. A `Controller` reads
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

## Safety

A heater left on is how a printer burns a house down. The controller turns
**everything** off, and stays so until a person says that it is safe, when:

| What | How it is noticed |
|---|---|
| A sensor is unplugged or shorted | it reads nothing, or below -20 or above 600 °C |
| Too hot | 15 °C over the heater's limit |
| The heater or sensor has come loose | on for 20 s (the bed: 60 s) without gaining 2 °C |
| It loses heat | 120 °C·s spent more than 5 °C under the target |
| An axis misses its switch, or the switch is stuck | it goes 110% of its way, or the switch stays pressed |
| The motion goes wrong | the plan ran dry while moving, or steps did not fit |
| Somebody presses stop | at once, wherever it is |

Besides:

- No job and no person can ask for more than a heater's limit, for a place
  outside the machine, or for filament through a cold nozzle.
- Heaters nobody uses are turned off after 30 minutes. A paused nozzle is let go
  cold after 10, and heated again before the print goes on.

**This is not enough on its own.** Software can hang, and a transistor can fail
closed. A real machine needs a hardware watchdog that cuts the heaters, and a
thermal fuse that does not depend on the chip.

## Homing

Each axis looks for its switch quickly, backs off, and touches it again slowly.
The pins run some milliseconds behind the plan, so the place where the switch
closed is worked out from how far behind they are. In simulation, homing from
anywhere agrees to 0.04 mm.

## Pausing

A pause slows down along the path, as soon as the machine can, even in the
middle of a move. Then a printer pulls back some filament and lifts; a mill lifts
all the way and stops its spindle. Carrying on undoes that, and goes on from the
very place. Filament pushed through meanwhile, to change it, changes nothing.

Heat and fan change when the head gets to that place in the file, not when the
line is read, which can be 128 moves earlier.

## G-code

Moves (`G0`, `G1`), arcs (`G2`, `G3`, by centre or radius, on the bed's plane),
`G4`, `G10 L20`, `G20`, `G21`, `G28`, `G38.2`, `G53`, `G90` to `G92`, `M0`, `M1`,
`M2`, `M3` to `M9`, `M25`, `M30`, `M73`, `M82`, `M83`, `M104`, `M106`, `M107`,
`M109`, `M140`, `M190`, `M220`, `M400`, `M600`, `M601`.

- Other `M` codes and other firmwares' word commands are passed over.
- Canned drilling cycles, cutter compensation and other planes end the job with
  a reason and the line: leaving them out would spoil the work.

## Not built yet

Bed levelling, tool length tables, `G54` to `G59`, delta machines, tuning by
itself (PID, resonance, pressure advance), several nozzles.
