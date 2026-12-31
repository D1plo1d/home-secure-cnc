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
smoothed over a second (`smooth_time`), and the checks of `[verify_heater]`. The settings have
Klipper's names, units and defaults, so a `printer.cfg` can be copied from. What it does has
been compared with what Klipper does: [below](#beside-klipper).

- `M109` and `M190` wait until the temperature has settled: within 1 °C, and
  changing by less than 0.1 °C a second.
- Filament is not pushed through a nozzle below `min_extrude_temp` (170 °C).
- Nobody can ask for more than `max_temp`.
- After 10 minutes with nothing to do (`[idle_timeout] timeout`), also in a pause, the heaters go off. A
  paused print heats up again before it goes on. The bed stays as warm as the print had it, so that
  the print does not come loose, or cooler or off if a person has said so for the printer
  (`BedRests`). Klipper lets it go off. It goes off 24 hours after the nozzle, so whoever comes
  back the next day finds the print where it was. If it rested cooler, it warms up again as soon as
  somebody starts to change the filament. A print that waits because the power went has its bed rest
  at the same temperature, if it was heated ([below](#after-a-power-cut)).
- One reading that makes no sense is passed over, and may be a plug that comes loose. They are
  counted from when a job begins, and at three the app says whose thermistor's wiring to look at.
- The nozzle's own fan runs while the nozzle is on or above 50 °C, or as `[heater_fan]` says.
- A fan that starts, or is to go much faster, gets all of its power for 0.1 s first. That, and what
  is too little for it to turn, is what `[fan]` says: `kick_start_time`, `off_below`, `max_power`.

## The motors

They hold until a print says `M84` or `M18` (or `SET_STEPPER_ENABLE` for one of them), or for as long as the heaters may stay on with nothing
to do. Nobody knows where the head is after that, so it homes before it moves again. They go on
holding in a pause, on a mill and a laser, on a machine with an axis that a person has to push to its
end, and while a print that lost its power waits.

## More motors than four

There are eight lines of pulses. The first four are those of X, Y and Z, or what stands for them, and of the filament.
The others are for motors that go by neither of these: a fourth cable, or another carriage. Any number of motors can go by
one line, up to twelve besides the first four (`crates/hs-cnc/src/motor.rs`). Which ones do changes only while everything rests.

| Section | What it is for | Commands |
|---|---|---|
| `[stepper_x1]`, `[stepper_z1]` to `z5` and the like | several motors for one axis, each with a switch of its own if it has one | |
| `[z_tilt]`, `[quad_gantry_level]` | puts a gantry or a bed straight that hangs from several motors | `Z_TILT_ADJUST`, `QUAD_GANTRY_LEVEL` |
| `[extruder1]` to `[extruder3]` | more print heads, each with its heater | `T0` to `T3`, `ACTIVATE_EXTRUDER`, `M104 T1` and the like |
| `[extruder_stepper]` | another motor that pushes the same filament | `SYNC_EXTRUDER_MOTION` |
| `[dual_carriage]` | [several carriages](#several-carriages-on-an-axis) on X, or on Y, or on both | `SET_DUAL_CARRIAGE`, also as a copy or a mirror image, `SAVE_DUAL_CARRIAGE_STATE`, `RESTORE_DUAL_CARRIAGE_STATE` |
| `[manual_stepper]` | a motor that goes where a line says, or [by itself](#motors-that-go-by-themselves) while a print goes on, or with the head as another axis | `MANUAL_STEPPER` |

### Motors that go by themselves

A motor of `[manual_stepper]` is what a changer for filament, a turntable or a wiper is moved by.

- `MANUAL_STEPPER STEPPER=name MOVE=50 SPEED=20` waits until it is there. With `SYNC=0` nothing waits: it sets off with
  the next move of the head, which comes to rest for that as it does with Klipper, and the print goes on
  meanwhile. `SYNC=1` without a `MOVE` waits for it. A job is over once all of them are there.
- With `STOP_ON_ENDSTOP` it stops at its switch, that hard if it has an `ACCEL`, and at once otherwise.
- `GCODE_AXIS=A` makes it an axis of the moves: `G1 X50 A12` has both begin and end together. Any letter will do but
  X, Y, Z, E, F and N. `LIMIT_VELOCITY`, `LIMIT_ACCEL` and `INSTANTANEOUS_CORNER_VELOCITY` hold the head back for its sake,
  `position_min` and `position_max` say where it may go, and `GCODE_AXIS=` makes it one that goes by itself again. As
  everything that a job changes, it is for that job only.
- There are four lines besides those of X, Y, Z and the filament, and each such motor has one as long as there are any:
  machines [that move in ways that few do](#machines-that-move-in-ways-that-few-do), and those with two carriages, need some for
  themselves. One that comes too late goes by the filament's line instead: then everything waits for it, and it cannot be
  an axis.
- After a pause it goes on from where it was. After the power was gone it is taken to be where the file had it last.

`tools/klipper/manual.py` compares when they step with Klipper.

A job's filaments can come from other print heads than its lines say, or from a person's hands:
[several filaments](shop.md#several-filaments). `Command::Feeds` says so before `Command::Start`, and
counts for that job.

They are on the printer's own mainboard, if it has one ([`boards.md`](boards.md)), or each has a driver that is
wired to two pins of this chip's board ([`setup.md`](setup.md#pins)). How the motors have to turn for a gantry to be straight is worked out as in
Klipper. If they cannot make it straight, the job ends and the app says so.

With a motor on a line beyond the first four that is wired to this chip's own pins the pulses take twice the room,
so that 6 ms of them are ready instead of 12. On a board of the printer's own that makes no difference.

Only one motor makes steps while another is let go of for a moment to put a gantry straight, or for a switch each. Klipper does the same.

## Machines that move in ways that few do

Klipper's other kinds of machines are the same here: which way each motor turns, how far the head gets, and where it
has to go slower (`crates/hs-motion/src/kinds.rs`, `crates/hs-cnc/src/config/kinds.rs`). Their settings are Klipper's, and in
the app they are pasted: it asks nothing about them but what the filament's way is.

| `kinematics` | What it is | How it finds its place |
|---|---|---|
| `rotary_delta` | three arms with an elbow each, turned at the shoulder | all three go up to their switches |
| `deltesian` | a head between two arms, and a bed that goes along Y | the two carriages like a delta's, and Y by itself |
| `polar` | an arm that goes in and out over a bed that turns | the arm's switch. Which way the bed is turned counts from where it is then |
| `winch` | a head that hangs from three to seven cables | nothing feels it: a person takes it to where all is zero, and says so in the app |
| `generic_cartesian` | each `[stepper]` says which carriages it goes by, such as `x-0.5*y` | each `[carriage]` has a switch |

- A **turning bed** cannot turn as fast as the head goes past its middle. With Klipper all of a line is as slow as it has to
  be where it is nearest. Here a line that comes within 5 mm is cut, and only what is near goes slow. No line goes right
  through the middle, where the bed would have to be the other way round at once: it goes past by 0.01 mm.
- After the power was gone a print goes on by itself on arms, but not on a turning bed or on cables: nobody knows how
  they were left.
- `DELTA_CALIBRATE` finds a `rotary_delta`'s settings too. On the same heights it comes to the numbers that Klipper comes to.
- Two carriages (`[dual_carriage]`) may be on X of `hybrid_corexy` and `hybrid_corexz`, and [up to four besides the first ones](#several-carriages-on-an-axis) on X and Y of
  `generic_cartesian`.

### Several carriages on an axis

A `generic_cartesian` may have up to four `[dual_carriage]` besides the carriages of X, Y and Z: two heads with two belts each (Klipper's
`sample-corexyuv.cfg`), or four heads on two gantries. Klipper's own test printers of that kind are read as they are.

- Each homes by itself, in Klipper's order, and one that has motors with a switch each has them all touch. Any of them can be a copy or a mirror
  image of the one in use, several at once, and `MODE=INACTIVE` has one stand while others go on.
- `RESTORE_DUAL_CARRIAGE_STATE` takes them to their places one after the other, and Klipper all at once.
- Each keeps the input shaper that `SET_INPUT_SHAPER` gave it while it was in use, as Klipper's documents tell to do it, in a
  `[delayed_gcode]` for instance. What is said while nothing is made stays until a restart. Copies are shaped as the one that they
  follow, and with Klipper each as it was told.
- `SET_STEPPER_CARRIAGES` is Klipper's, for a job, or until a restart if nothing is made. Of several motors that go by the same pulses one alone
  can only be turned round.

## What not every machine has

More fans, pins, lights, servos, a chamber heater and sensors, each a section of `printer.cfg` with
a name (`crates/hs-cnc/src/extra.rs`). What they do, and the commands for them, are Klipper's:

| Section | Commands |
|---|---|
| `[fan_generic]` | `SET_FAN_SPEED` |
| `[heater_fan]`, `[controller_fan]` | go by themselves |
| `[temperature_fan]` | `SET_TEMPERATURE_FAN_TARGET` |
| `[output_pin]`, `[pwm_cycle_time]`, `[pwm_tool]`, `[static_digital_output]` | `SET_PIN` |
| `[led]`, `[neopixel]`, and on a [mainboard that stays](boards.md) `[dotstar]`, `[pca9533]`, `[pca9632]` | `SET_LED` |
| `[servo]` | `SET_SERVO` |
| `[heater_generic]` | `SET_HEATER_TEMPERATURE`, `TEMPERATURE_WAIT` |
| `[temperature_sensor]` | `TEMPERATURE_WAIT` |
| `[gcode_button]` | `QUERY_BUTTON`; runs its `press_gcode` and `release_gcode` |
| `[filament_switch_sensor]`, `[filament_motion_sensor]` | `SET_FILAMENT_SENSOR`, `QUERY_FILAMENT_SENSOR`; [below](#what-feels-filament) |
| `[hall_filament_width_sensor]`, `[tsl1401cl_filament_width_sensor]` | the same, and `QUERY_FILAMENT_WIDTH` and what goes with it |
| `[z_thermal_adjust]` | `SET_Z_THERMAL_ADJUST`; the head goes lower or higher as the frame gets warm |

Any of them can be on several pins (`[multi_pin]`). They can be switched in the app too, and macros
can ask how they are (`printer["fan_generic hall"].speed`). They change when the head gets to the
line, in the order of the job, and stay as they are when it is over; heaters go off then. If
everything is stopped, pins go to their `shutdown_value`, fans that cool something go as fast as they
can, and the rest is off.

How many there can be is up to the board: [`setup.md`](setup.md#pins). There are 16 at most, two of
them servos, and six buttons besides.

### What feels filament

There can be four of these. A print comes to a pause as soon as one of them finds none, or a wheel does not turn, unless that has
`pause_on_runout: False`. Then what its `runout_gcode` says is run, in a pause or in the middle of the print. `insert_gcode` is run once
there is some again while nothing is printed, but not while somebody changes the filament with the app. For three seconds after that
nothing more is run for the same one (`event_delay`).

What measures how thick filament is has more pushed where that is thinner, and less where it is thicker, once it has gone from there
to the nozzle (`measurement_delay`). `QUERY_FILAMENT_WIDTH` and `QUERY_RAW_FILAMENT_WIDTH` say what it measures,
`ENABLE_FILAMENT_WIDTH_SENSOR FLOW_COMPENSATION=0` has it do nothing for that, and `ENABLE_FILAMENT_WIDTH_LOG` has it say each measurement.
Up to 63 are on their way at once: with more than 630 mm to go they are further apart than Klipper's 10 mm.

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
| A board of the printer's own does not answer, or stops | [`boards.md`](boards.md#what-stops-it) |
| Somebody presses stop | at once, wherever it is |

This is as safe as Klipper, and no safer: a transistor that fails closed heats
whatever the software says. Doing better is for later.

## Beside Klipper

`tools/klipper` has the real Klipper and this firmware run the same settings and G-code, on heaters
that are simulated alike, and compares everything that is switched on or off. (What the motors do
is in [`motion.md`](motion.md#beside-klipper-step-by-step).) All of that is simulation.

- **Heaters** (`heat.py`): 3 million readings of 1800 made-up heaters and sensors. How much power each
  gets, when it is there, when it is noticed that something is wrong with one, and what
  `PID_CALIBRATE` comes to are the same, but for three readings that were on the edge.
- **Whole prints** (`outputs.py`): in 520 made-up ones with some 1400 waits both fans went as fast and
  at the same time, the heaters were asked for the same, every wait was over when Klipper's rule
  says so, and the motors were let go when they should be.
- **What not every machine has** (`extras.py`): in 300 made-up printers with fans of every kind, pins,
  lights and servos every pin and light was told the same at the same time, but for one fan that
  went at another speed for half a second in Klipper.
- **What is refused** (`refusals.py`): 318 lines, good and bad.

What was different by accident, and is as with Klipper now:

- `M84` was passed over, and the motors held for ever.
- `[fan]`, `[heater_fan]`, `[verify_heater]`, `[idle_timeout]`, `smooth_time` and `inline_resistor` were not
  read, and the app left them out without a word. Fans had no kick.
- With more than eight changes of fan or heat among the next 128 moves the first came too early.
- A `G4` was up to 0.1 s longer or shorter, as it was counted in tenths of a second.
- Fans were switched ten times a second, and now a hundred times.
- `M104 T1` heated the only nozzle there is. Numbers that make no sense were passed over:
  `G4 P-1`, `M106 S-1`, `F0`, `M220 S0`, `M204 S0`, `SET_VELOCITY_LIMIT ACCEL=-1`, an `X` with nothing
  after it.

### What is different on purpose

| | Klipper | here |
|---|---|---|
| What `SET_TMC_CURRENT` and the like say | until it is restarted | for that job |
| Sensors whose table has three places on one line (AD595 and the like) | up to 0.2 °C off, as it forgets the one in the middle | goes through all |
| When a print asks for heat | as it is read, a second or two early | when the head is there |
| A reading that makes no sense | counts until there are four | gives no power until the next one that does |
| After a wait | up to a second more, to look again and to read on | goes on at once |
| At the end of a print | what is on stays on | everything is off |
| In a pause that is too long | motors off too, so that the print is lost | the motors hold |
| `M109 R`, `M190 R`, `G4 S` | passed over | as in Marlin |
| Fans | when the head is there | up to 0.1 s later, as they are looked at ten times a second |
| `SET_TEMPERATURE_FAN_TARGET` | as it is read | when the head is there |
| A servo that is told `WIDTH=0` first | goes on with where it began | is off |
| Lights in a chain of several kinds | each may want its colours in an order of its own | all want them alike |
| `G20` | an error | inches |
| `max_extrude_only_distance`, `max_extrude_cross_section` | 50 mm, and four times the nozzle's square, if nobody says otherwise | only if somebody says so |
| `algorithm: lagrange` with more than six places in a row | refused | curves through the four nearest |
| Arcs | pieces of 1 mm, or `resolution`; only with `[gcode_arcs]` | never more than a hundredth of a millimetre off |
| Chips on two wires that say how warm or damp it is | asked every so often as `…_report_time` says, every 30 s for most, and as finely as `htu21d_resolution` says | every second or two, and as finely as they can |
| `RESTART`, `FIRMWARE_RESTART` in a print | start it anew | passed over |

### What Klipper has and this does not

Of the 206 printers and boards whose `printer.cfg` comes with Klipper, `tools/klipper/all.mjs` takes each as somebody would who keeps the
printer's own board. All are taken in but one board for a small computer. It takes those that Klipper is tested with, too, and refuses
those that no printer is: with ten sensors, or with two ways to level one gantry.
What is missing:

- **More than there is room for**: eight boards, eight sensors on them besides those of the nozzle and the bed, six load cells, and
  twenty-four fans, pins, heaters, lights and sensors that are not the first of their kind.
- Displays and the dials beside them, as there is one here already.
- **`[replicape]`**: that board is a part of the small computer that Klipper runs on there, and has no wire for anybody
  else.

`CLEAR_PAUSE`, `M73`, `SDCARD_PRINT_FILE` and `M20` to `M27` have nothing to do here: what is printed when is the queue's, and how far
a print is it knows itself.

A print goes on without a command that is not there, as it does with Klipper if that is not in `printer.cfg`. One that heats something that is
not there ends the print.

### Without a print head, or without anything that moves

A `printer.cfg` without an `[extruder]` is a machine that only moves, for a pen, a camera or whatever else is on it. It takes files that
heat nothing and feed nothing, and a macro that asks for either is told so. With `kinematics: none` nothing moves at all: what is left are
heaters, fans, lights, pins, sensors, `[manual_stepper]` and the macros that go with them, for a dryer or a box with lights. In the app its settings are pasted
under "Another 3D printer", "All settings". To files such a machine says that it is where they want it, as Klipper does, and `homed_axes` is
empty. Unlike Klipper it keeps `G1` within 2 m.

### A DS18B20

Klipper has the small computer that it runs on read a DS18B20. Here this chip does it, on any spare pin of its own, and up to eight of them
on one pin or on several:

```ini
[temperature_sensor room]
sensor_type: DS18B20
sensor_pin: gpio56
serial_no: 28-00000b1c2d3e
ds18_report_time: 3
```

Three wires go there: the data wire to the pin, the red one to **3.3 V, not 5 V**, and the black one to ground, with 4.7 kΩ between the pin and
3.3 V. Without its red wire a DS18B20 is not read. `serial_no` is the name that Linux has for it, or `any` if it is the only one on its pin.
Each says how warm it is every three seconds, or as often as `ds18_report_time` says, but not more than once a second. What it says is
checked as Linux does it. After more than four wrong answers in a row, or none, it is a sensor that has failed: one of a heater stops everything.

### Samples for another computer

What an accelerometer or an `[angle]` measures is recorded, sample by sample, and the app saves it as the table that Klipper
would have written to `/tmp`, for its `calibrate_shaper.py`, `graph_accelerometer.py` or a spreadsheet. They are in the printer's menu under "Recordings".

| | |
|---|---|
| `ACCELEROMETER_MEASURE CHIP=adxl345 NAME=one` | the first begins, the second ends it: `adxl345-one.csv` |
| `TEST_RESONANCES AXIS=X OUTPUT=raw_data NAME=one` | `raw_data_x_one.csv`, and from the same samples `resonances_x_one.csv` |
| `TEST_RESONANCES` without `OUTPUT`, and `SHAPER_CALIBRATE` | the same, if there is a card |
| `ANGLE_MEASURE CHIP=x NAME=one` | not in Klipper, which has a program on another computer ask for it: `angle-x-one.csv`, with the time and how far the motor had turned, in 65,536ths of a turn. With what `ANGLE_CALIBRATE` found taken into account |

- A name that nobody gives is a number here, as this device does not always know what time it is. Klipper takes the date.
- They are gone when the device restarts, or when somebody deletes them. There are twenty at most, of 64 MB together on a card or 3 MB
  without one, which is two and a half minutes of an ADXL345. The oldest goes first; one that is too long is cut, and the app says so.
- `calibration_data_…csv`, with the shapers beside the frequencies, is not made. `calibrate_shaper.py` finds them from either table.
- `resonances_…csv` goes up to 200 Hz, as in Klipper.

`tools/klipper/tapes.py` compares the tables with those that Klipper's own code writes.

## Homing

Each axis looks for its switch quickly, backs off, and touches it again slowly.
The pins run some milliseconds behind the plan, so the place where the switch
closed is worked out from how far behind they are. In simulation, homing from
anywhere agrees to 0.04 mm.

- On [machines that few have](#machines-that-move-in-ways-that-few-do) it is as the table there says.
- A printer's axis stays where its switch closed, as with Klipper: with Z that is on the bed, or as high as the probe feels it, if
  `[safe_z_home]` has no `z_hop`. A mill or a laser goes off its switches again, as they are there to stop it, too.
- **`[endstop_phase stepper_z]`**: a switch closes a little earlier or later each time, but its motor stands at the same place in a round
  of its magnets whenever it does so at the same height, and a TMC driver says where that is. The settings and
  `ENDSTOP_PHASE_CALIBRATE` are Klipper's. What the switches of X, Y and Z have done so far is counted, not those of further motors, and the
  second of two carriages goes by its switch alone. If the switch closes too far from where it belongs, the printer stops and says so.
  Without such a driver steps are counted from when it is switched on, as with Klipper, which only helps if both are switched on together.
- With a **probe**, Z is found over the middle of the bed. A BLTouch's pin is out
  only while it feels, never while the head goes across. What it is told, and when, is Klipper's
  (`stow_on_each_sample`, `probe_with_touch_mode`, `set_output_mode`, `pin_move_time` and so on), with `BLTOUCH_DEBUG` and `BLTOUCH_STORE`. If the
  pin does not do what it is told after three tries, everything stops, or the job if it was only to feel something.
- One that says that it touches something before it has moved ends the job, as with Klipper: go up before `PROBE`.
- A **delta**'s three carriages go up together until the first closes its switch;
  then each looks for its own, and goes no further than it can have hung below the
  others.
- A **belt** has no home. Each job begins where the belt is. The nozzle may [feel it](boards.md#a-belt-that-the-nozzle-feels).
- With `z_hop` in `[safe_z_home]` it goes up before anything homes, wherever it is, and again after Z has. With
  `move_to_previous` it then goes back to where it was over the bed.

## A bed that is not flat

`G29`, or `BED_MESH_CALIBRATE`, or the app has a grid of places felt, up to 1600 (40 × 40), and 200 in a row.
Where the probe does not get to, the nearest place counts. In between it is followed on curves, through all places of a row or
through the four nearest, as `algorithm`, `mesh_pps` and `bicubic_tension` say. Pulses are worked out
every 100 µs, and the height of the bed under the nozzle is added there, so long
lines follow it as well as short ones, and `split_delta_z` and `move_check_distance` have nothing to do. It is followed whole up to
`fade_start`, and from `fade_end` on the head is as much higher as the bed is on average, or as `fade_target` says. With `[bed_mesh]` a
printer does this by itself before its first print.

- Where a magnet is in the way, `faulty_region_1_min` and `_max` have it felt around that. There may be eight.
- What was measured has a name, `default` if nobody gives it another (`BED_MESH_CALIBRATE PROFILE=hot`). `BED_MESH_PROFILE LOAD=hot` has it
  followed again, `SAVE=` gives it a second name, `REMOVE=` forgets it, and `SAVE_CONFIG` writes all of them down. If nothing is known by
  any name, `LOAD=` measures.
- `BED_MESH_OUTPUT` and `BED_MESH_MAP` say how high it is everywhere, and `BED_MESH_OUTPUT PGP=1` where it is felt.

Where it is felt, what is in between and what is added at any height is what Klipper's own code comes to (`tools/klipper/meshes.py`), for
4000 made-up beds. Of a round one Klipper refuses some whose rows it does not get right.

## Its tools

A machine has a print head, a spindle, a laser, a needle, or several of them. `Command::Take` says which one
works, at rest and between jobs, and what needs one takes it by itself: heating the nozzle takes the
print head. All that is said here of a printer, a mill or a laser goes by the one that works. The
rest is put away: heaters and spindle off, and the laser's pin not even connected
([more](laser.md#beside-a-print-head-or-a-spindle)).

With a needle, `E` is how far it is turned, in degrees against the clock, and `G4 P` waits as many
milliseconds ([`board.md`](board.md#putting-parts-on)). `SEE_BOARD`, `SEE_TAPE`, `SEE_PART` and, on a mill, `SEE_STOCK`
have a camera look where something is, and `LAY_STOCK` says that stock lies elsewhere ([`board.md`](board.md#by-sight)).

`BED_MESH_CALIBRATE` on a mill has the tool feel how uneven what is clamped there is, by the wire of the touch plate and with
the spindle at rest. `MESH_MIN` and `MESH_MAX` say where, from the job's zero, and from then on heights are from
that surface until the job ends or it is felt again. If it touches nothing within a millimetre below zero, the job ends.

## Finding its place

`Command::Home` goes to the switches. Axes without one are pushed to their ends by hand while
nothing holds them; `Command::Here` says that they are there, and homes the others. Until then
(`Status::lost`) the machine refuses to home, move or begin. `Command::LetGo` lets the motors go
again ([more](setup.md#without-switches)).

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

## After a power cut

`Controller::place` says all that it takes to go on with a print later: how much of the file
is done, the heat, the fan and the speed as they are now, where zero was, and how uneven the
bed is, which nobody can measure with a print on it. The shop keeps that once a second
([`shop.md`](shop.md#a-print-that-was-cut-short)). `Controller::return_to` goes back to there.
It is never called before a person has said so. Until then the nozzle and the motors are off;
the bed stays warm as in a pause, for 24 hours, unless that is switched off for the printer
(`BedRests`). Then, in this order:

1. It **reads the file** from the beginning up to the place, without doing any of it. So it
   knows where the head was, what the extruder counted, and what lies on the bed.
2. The **bed** gets warm, before anything pulls at the print. Then the **nozzle**, to 40 °C
   below what it prints at, but 5 °C hotter than filament needs at least: it may have stuck, and
   this is enough to let go. Only then are the motors switched on, as they jump a little when they are,
   and the filament goes back as far as in a pause, so that nothing drips on the print.
3. It goes **straight up**: slowly for the first millimetre, then as far as in a pause, over
   the highest thing on the bed. All three carriages of a delta go up together, to their
   switches.
4. **X and Y home**, up there. So does Z if its switch is at the top.
5. Where Z finds itself at the bed, it cannot now: the print is in the way. **A person shows
   it.** The nozzle stops a millimetre above what was laid down last, and somebody takes it
   down until a sheet of paper on the print just drags (`Trim`, then `Touches`). Nothing goes
   down by itself any further than it has gone up, so the nozzle cannot run into the print,
   however the motors stood. They jump by up to two steps when the power comes back, and a
   heavy bed may have sunk; measured like this, neither matters.
6. In the corner where a pause goes it gets as hot as it was, and pushes 15 mm of filament
   through to be full again. There it **waits**, as in any pause, for the nozzle to be wiped or
   the filament changed.

It begins with the line that was being laid down when the place was noted last. So a line and
what comes in a second may be laid down twice, and nothing is left out. In simulation the
power went at random moments of prints on four kinds of machine, with walls, arcs and infill:
what was on the bed in the end was what is there without that, within 0.06 mm in height and
0.35 mm sideways, where a line begins from rest instead of on the way
(`tools/motion-sim/tests/power.rs`).

### A board that says when the power goes

A Prusa xBuddy has a pin that says that the mains are gone, a moment before its own supply is empty:

```ini
[power_panic]
pin: !PG0
```

1. Everything that heats or blows is **off at once**, so that what is left is for the motors.
2. The head stops, pulls the filament back and goes up by some 0.7 mm, in one move. It ends **where a round of the
   motor's magnets does**: four whole steps, 0.16 mm there. A driver that is switched on again begins with a round, so
   the motor stays where it is and does not jump.
3. The driver is asked where in a round it is (`MSCNT`, as Klipper does). If that is right the height is known for sure,
   and written down at once.
4. Once the power is back and its boards have answered for two seconds, the print **goes on by itself**: up, X and Y
   home, the nozzle is filled beside the print, and down again. Nobody has to show it how high the print is. If the bed is 10 °C or more
   below what the print has it at, what is on it may have come off, and a person is asked first. That is Prusa's limit.

If the power was only away for a moment it goes on three seconds after it is back. In simulation the head is off the print,
and that is known, 0.35 seconds after the pin has said so. How long a real supply lasts nobody has measured here. **This chip needs
power of its own for that time**: if it goes out with the printer, or before the height is known, it is as above, and a person shows it.

**A nozzle that is still hot** does not wait for a person: it would stick, or drip on the
print. If it is at most 30 °C below what the print had it at (that can be changed, or switched
off: `Station::parks`), `Controller::put_aside` takes it off as soon as its temperature has been
known for 0.3 seconds. The motors are switched on, the filament goes back, the head goes
straight up over everything that is on the bed, X and Y home (and Z at the top), and it parks in
the corner where a pause goes. Nothing gets warm for that, and it takes some 1.5 seconds until
the nozzle is off the print. Below what pushes filament (`min_extrude_temp`, 170 °C at first) it
never does this, whatever is set, as it would tear at the print. Nor after a Stop or a fault. For
this the place says too what is on the bed and how low the head is. When the print goes on, the
nozzle warms up in its corner, and steps 2 to 4 are done already.

How long the power may be gone for that is up to the nozzle: one that cools by 1 °C a second,
half a minute. How long the chip takes from the plug to the first look has not been measured.

**With several filaments** the same goes on. Reading the file also tells which print head was in
use, or which place of a changer, what its macros had done, and what two carriages on an axis did
and where. The place says how hot each print head was, and where the filaments came from
([`Feeds`](shop.md#several-filaments)).

- All print heads that were hot enough to stick let go before anything lifts, as they may be on the
  same carriage. Only the one in use is filled again; the others get their heat back, and a slicer's
  prime tower or skirt does the rest.
- Several carriages home, each at its end, and go back to what they did, a copy or a mirrored one too.
- Where one nozzle serves for several filaments, by hand or with a changer, the machine cannot see
  which one is in it. It says which one **has to come out** when it has filled the nozzle, and
  waits. If the power went while a person was changing it, it asks for the same one again.
- **A changer that was in the middle of a change** may have left the filament or its selector
  anywhere. Somebody has to bring it back first, with its own macros. A motor of
  `[manual_stepper]` is taken to be where the file had it last.

`tools/motion-sim/tests/cut.rs` cuts such prints short at random moments: each filament has to lie
where it would have without that.

A **belt** cannot: finding its place would take the head through the print. Nor a mill, whose
tool stands in the stock, nor a laser, whose stock may have moved. Nor a print of which nothing
was on the bed yet.

## G-code

What a slicer has a printer do before and after a print often counts on Marlin,
which stops at the edge. So a printer's move that lays nothing down goes no further
than it can. A move that does lay something down outside ends the job.

Moves (`G0`, `G1`), arcs (`G2`, `G3`, by centre or radius, in the plane that `G17`, `G18` or `G19` says),
`G4`, `G10`, `G11`, `G10 L20`, `G20`, `G21`, `G28`, `G38.2`, `G53`, `G90` to `G92`, `M0`, `M1`,
`M2`, `M3` to `M9`, `M25`, `M30`, `M73`, `M82`, `M83`, `M104`, `M106`, `M107`,
`M18`, `M84`, `M109`, `M140`, `M190`, `M204`, `M220`, `M221`, `M400`, `M600`, `M601`.

- Klipper's own commands that have to do with what is made (`crates/hs-cnc/src/gcode.rs` reads
  them, with quotes, as Klipper does):
  - when nobody is there: `SET_IDLE_TIMEOUT`;
  - heat: `SET_HEATER_TEMPERATURE`, `TURN_OFF_HEATERS`, `TEMPERATURE_WAIT`;
  - fans, pins, lights and servos: [above](#what-not-every-machine-has);
  - how moves are planned: `SET_VELOCITY_LIMIT`, `SET_PRESSURE_ADVANCE`, `SET_INPUT_SHAPER`,
    `SET_EXTRUDER_ROTATION_DISTANCE`;
  - where things are: `SET_GCODE_OFFSET`, `SAVE_GCODE_STATE`, `RESTORE_GCODE_STATE` (eight names
    at a time);
  - filament that the machine pulls back by itself, if it has `[firmware_retraction]`: `G10`,
    `G11`, `SET_RETRACTION`, `GET_RETRACTION`;
  - whether a filament sensor stops the job: `SET_FILAMENT_SENSOR`, `QUERY_FILAMENT_SENSOR`;
  - the uneven bed: `BED_MESH_CALIBRATE`, `BED_MESH_CLEAR`, `BED_MESH_PROFILE`, `BED_MESH_OFFSET`, `BED_MESH_OUTPUT`, `BED_MESH_MAP`:
    [above](#a-bed-that-is-not-flat);
  - what is done to a move on its way to the motors: `SET_SKEW`, `SKEW_PROFILE LOAD=`, `GET_CURRENT_SKEW`,
    `CALC_MEASURED_SKEW` (with `[skew_correction]`), `[bed_tilt]`, `TUNING_TOWER`, and
    `EXCLUDE_OBJECT` and what goes with it: see [below](#something-has-come-off);
  - asking the probe: `PROBE`, `PROBE_ACCURACY`, `SCREWS_TILT_CALCULATE` (`[screws_tilt_adjust]`),
    `BED_TILT_CALIBRATE`. All read `samples` and what goes with it. The app shows what came out;
  - weighing: `LOAD_CELL_TARE`, `LOAD_CELL_READ`, `LOAD_CELL_CALIBRATE`, `LOAD_CELL_DIAGNOSTIC`, `LOAD_CELL_TEST_TAP`
    ([load cells](boards.md#a-nozzle-that-weighs-what-it-touches));
  - asking what is pressed: `QUERY_ENDSTOPS`, `M119`, `QUERY_PROBE`, `QUERY_BUTTON`;
  - with somebody's hand in it, step by step: see [below](#with-a-sheet-of-paper);
  - what drives a motor, on boards of the printer's own: `SET_TMC_CURRENT`, `SET_TMC_FIELD`, `INIT_TMC`, `DUMP_TMC`, `SET_DIGIPOT`;
  - looking into it: `QUERY_ADC`, `ANGLE_CALIBRATE` and its kin, `ACCELEROMETER_QUERY`, `ACCELEROMETER_DEBUG_READ`, `ACCELEROMETER_DEBUG_WRITE`, `MEASURE_AXES_NOISE`,
    `TEST_RESONANCES`, `LDC_CALIBRATE_DRIVE_CURRENT`, `SET_SMART_EFFECTOR`, `RESET_SMART_EFFECTOR`, `BLTOUCH_DEBUG`, `BLTOUCH_STORE`;
  - one motor by itself: `STEPPER_BUZZ`, and with `[force_move]` `FORCE_MOVE` and
    `SET_KINEMATIC_POSITION`;
  - going round: `SDCARD_LOOP_BEGIN`, `SDCARD_LOOP_END`, `SDCARD_LOOP_DESIST` (`[sdcard_loop]`);
  - `PID_CALIBRATE`;
  - the job: `PAUSE`, `CANCEL_PRINT`, and `M112`, which turns everything off.
- Macros from the machine's `printer.cfg`: [`macros.md`](macros.md).
- All that a job says like that is for that job alone, `M204`, `M220`, `M221` and `G92` too, and
  gets nothing past the machine's limits. With Klipper it lasts until a restart.
- Homing an axis makes its zero what it was before `G92`, but for `SET_GCODE_OFFSET`, as with
  Klipper.
- As with Klipper, `G90` says nothing about filament: after `M83` that stays from where it is.
- Other `M` codes and word commands are passed over, as Klipper passes over what it does not
  know.
- Canned drilling cycles and cutter compensation end the job with
  a reason and the line: leaving them out would spoil the work.
- After `G18` a printer goes round the other way than a mill: which of the two is clockwise is Klipper's there, and every mill's here.

### With a sheet of paper

What Klipper asks a person to do is asked here too, a line at a time in the app, under Macros
(`crates/hs-macro/src/hand.rs`): `TESTZ Z=-0.1`, `Z=-` or `Z=+` until a sheet of paper is just held, then `ACCEPT`, or `ABORT`.
What comes out is written down by `SAVE_CONFIG`.

| Command | What it finds |
|---|---|
| `MANUAL_PROBE`, `Z_ENDSTOP_CALIBRATE` | how high the nozzle is, and where Z's switch is |
| `PROBE_CALIBRATE` | `z_offset`: how high the nozzle is over what the probe feels |
| `BED_SCREWS_ADJUST` (`[bed_screws]`) | nothing: it goes round the screws of the bed until none has to be turned (`ADJUSTED`) |
| `AXIS_TWIST_COMPENSATION_CALIBRATE` | how much a gantry's twist has the probe say what is not so, at up to nine places along X or Y |
| `DELTA_CALIBRATE` (`[delta_calibrate]`) | a delta's radius, angles and switches, with its probe or without. With `DELTA_ANALYZE`, and an object that it has printed, the arms too |
| `PROBE_EDDY_CURRENT_CALIBRATE`, `PROBE_EDDY_CURRENT_TAP_CALIBRATE`, `TEMPERATURE_PROBE_CALIBRATE` | what [a coil that feels the bed](boards.md#a-coil-that-feels-the-metal-of-the-bed) does |
| `BED_MESH_CALIBRATE METHOD=manual` | how uneven the bed is, if there is no probe |

What a delta comes to is what Klipper's own code comes to, to a millionth of a millimetre. A probe that needs something first, as
those of some Anycubics that weigh the nozzle, has `activate_gcode` and `deactivate_gcode`. They are run for each time that it
feels something, or with `deactivate_on_each_sample: False` once for all.

### Something has come off

A slicer that is told to label what it prints says which object each line is for
(`EXCLUDE_OBJECT_DEFINE`, `EXCLUDE_OBJECT_START`, `EXCLUDE_OBJECT_END`). If one comes off the bed while it
prints, the app has a list and a picture of what is on it, and one touch leaves that out while
the rest goes on. Another has it made again. Up to 16 can be left out. What goes on is what Klipper's
`[exclude_object]` makes of it, step for step (`tools/klipper/compare.py bends`), and it is remembered
over a power cut.

The printer reads some ten seconds ahead, or 128 moves if those are shorter. That much of the object is
still made.

### What is different on purpose here

| | Klipper | here |
|---|---|---|
| `FORCE_MOVE` and `STEPPER_BUZZ` without `ACCEL` | from rest to full speed at once | speeds up as the machine may |
| `SET_SKEW`, `TUNING_TOWER`, a bed's tilt, objects that are left out | until it is restarted | for that job |
| `EXCLUDE_OBJECT` for the first time while a tower is made | fails when the next object begins | works |

## Not built yet

Tool length tables, `G54` to `G59`, tuning pressure advance by itself.
