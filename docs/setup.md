# Setting up a printer

A device starts without knowing what it drives, and then nothing moves or heats.
The app asks.

## In the app

1. **Which one.** 617 of Cura's printers by name ([where that list is](slicer.md#which-slicer-a-printer-has); without it the rest of this still works), any other printer, a CNC
   mill, a laser cutter, or a pick and place machine. What it has can be changed right after, or at any later time: a print
   head, a laser, a spindle, or several of them. What is known of the rest stays, and only what the
   new tool brings is asked for and tried. If Cura has one name for several, which of them exactly.
2. **What is not known about it.** Everything that nobody has written down for
   exactly that printer is asked for, and it is not set up without, unless the
   printer can help to measure it (below). Below that is what is known, to change what is different, and all of the settings as text. A
   whole `printer.cfg` can be pasted in.
3. **Try it**, one step at a time. The temperatures it reads; each switch, pressed by
   hand; each motor, 10 mm at a time. If a motor goes the other way or another
   distance, one tap or the measured distance puts the settings right. Then it homes.
4. **How high the nozzle is.** With a sheet of paper on the bed, a person brings the
   nozzle down until the paper just drags. That is zero from then on, whether Z is
   found with a switch, a probe or a delta's three switches.

Until all of steps 3 and 4 is done the machine homes for nobody and gets nothing to
make: `unchecked` in its settings has what is left, and the device goes by it.

All of it can be done again later from the machine's menu, and the settings of a
machine that is at work do not change under it.

## Without switches

X, Y, and on a router or a laser Z too, can do without a switch at their end: the setup asks which
have one. A person **pushes those to their end by hand**, with the motors off, and says so in the app or on the
machine's screen. That is where they are from then on, the motors hold them, and whatever does have a switch goes
there by itself. In the settings: `endstop_pin: none`, and `position_endstop` for where that end is.

- It has to be done again each time that the machine was switched off or stopped, or when "Let go" has let
  the motors go. Until then it goes nowhere and begins nothing, and asks for it as soon as there is something to make.
- **It is as exact as the push.** A motor also jumps to its nearest step when it is switched on, by up to
  0.4 mm on a usual belt. That hardly matters to what is cut from a zero that is set on the stock, and does to a part
  that is taken out and put in again.
- The machine cannot know that it was pushed to the wrong place, and would run into its frame at the other
  end: "Show the edge", or a first job in the middle, tells.
- Z of a printer has to have a switch or a probe: nobody turns it down to a tenth of a millimetre before every print.
  Deltas need their switches, and belts have to have one on X and on Y.
- A print does not go on after a power cut without switches: where the head is can only be found by pushing it, and
  the print is in the way.

Finding an end by stalling the motor against it takes drivers that can tell, on [boards of the printer's own](boards.md#without-a-switch).

## Measured with the printer

What nobody knows of a printer and the printer can help to find out is not asked for
before, but measured on that screen. The app says what to do, has it move or heat, and
asks what the ruler says. Whoever knows a value can say it instead.

| What | How |
|---|---|
| How far each motor moves it | It turns by an eighth, and then to and fro, each time twice as far, until somebody sees it move by 5 mm and says whether that was towards its switch. Then it goes to its switch, slowly, and from there a few centimetres back, measured with a ruler before and after. If that is close to a belt or a screw as they are made, the app asks whether it is one. |
| Where the switches of X and Y are | It homes, and a person measures from the nozzle to the edge of the bed. Nothing moves for that. |
| How its heaters behave | Klipper's `PID_CALIBRATE`: `Command::Tune`. |
| How much filament goes in | As with the other motors, with the nozzle hot. |
| How far it is to the nozzle | Filament goes in slowly until somebody sees it come out. |

**How big the bed is, is never found out by moving the head**: a person who steers it
to the edge can run it into the frame (the owner, 2026-12-23). The app says to look it
up at the maker. For the same reason, while it is not known how far a motor moves:

- the device refuses everything but `Command::Turn`: homing, moving by hand, jobs;
- a motor turns slowly, at most once a second, and comes to rest at any switch;
- each axis finds its switch first (`Command::Find`; the owner's idea, 2026-12-23), so
  that the whole of it is free on the way back, and no more than a third of that is
  used. Before that the device lets it turn once at most at a time, and after that
  further only away from the switch, and only once until it has found it again;
- its motor holds from then on until that is measured;
- a person has a button to stop it.

Where there is no switch to go to it is as before: a Z that finds the bed with a probe
goes up by 30 mm at most, from where a person has put it, and a belt has no end.

What is left is a person who says that it went towards its switch when it did not. It
then goes slowly to the other end, where nothing stops it but the button.

The settings have what is still to be measured in `unmeasured`: `turn-x`, `turn-y`,
`turn-z`, `turn-a` (a delta's towers), `turn-e`, `end-x`, `end-y`, `path`, `tune-nozzle`
and `tune-bed`. The setting itself is missing then, and nothing stands in for it: until
all of it is there the printer gets nothing to make.

The arms of a delta, how far a probe is from the nozzle, what kind of sensors there are
and how fast or hot it may get are still asked for.

`tools/shop-sim/measure.mjs` has a person with a ruler measure a printer whose motors
turn the other way round and whose switches are not at the edge, and a CoreXY and a
delta.

## Nothing is made up

A wrong value can break a machine, so **no value is guessed** (the owner,
2026-12-23). Each that is filled in is from one of three places:

- **Klipper's settings for exactly that printer**, for 65 of them
  (`web/printers/klipper.json`). Not those of its sister: the Anet A8 Plus has
  300 mm of room, and the A8 has 220.
- **Cura's own definition of it**: how big its bed is and whether that is heated.
- **Marlin's settings for exactly that printer**, for 77 that Klipper has no file for
  (`web/printers/marlin.py`), and of those only what can be relied on. Klipper and
  Marlin were compared on 54 printers that both have. They agree on how the head
  moves on all 54, and on which end each axis looks for on all 48 with such ends.
  They agree on the steps per mm of X on 42 of 44: one of the others has a board with
  finer steps, and on the Anet A8 Plus one of the two is wrong.

Everything else of Marlin's is still asked for, because there the two often differ: the
extruder's steps (the same on 13 of 47), PID numbers (5 of 38), speeds (14 of 49), the
hottest a nozzle may get (6 of 51) and the arms of deltas (4 of 6). Marlin's
sensors are mostly its default, which may only mean that nobody looked.

Steps per mm say how far an axis goes in a turn only with the microsteps of the board
that they are for. Marlin has those when it tells the drivers itself, for 5 printers.
For the others somebody can say what the old board made, for X and Y and for Z, and the
rest is worked out. Whoever does not know measures. Steps that fit no belt or screw
as they are made (78.82) are somebody's own measurement, and left out. So are those that
Marlin's settings for one printer do not agree on.

Left empty, and asked for:

- what none of them has;
- what Klipper's file itself says everybody has to measure;
- what Klipper and Cura do not agree on;
- the arms of deltas where Klipper and Marlin do not agree
  (`ASK` in `web/printers/update.py` has each with its reason);
- the microsteps, which are the motor drivers', and those are new;
- how far filament goes from the extruder to the nozzle, which none of them has.

Of those the printer helps to measure what it can.

Which way a motor turns, which way round a switch works and how high the nozzle is
are never taken from anywhere: a person tries them (steps 3 and 4). How fast it
homes and how finely it measures a bed are Klipper's defaults or the app's choice,
and not about the machine.

`tools/shop-sim/presets.mjs` chooses every printer on the real screen and fails if a
value has no source, or is missing without being asked for or measured.

## The settings

They are the part of a Klipper `printer.cfg` that is about the machine, read by
`hs_cnc::Settings`, up to 100,000 bytes with macros. What is about the board (`[mcu]`, step pins,
drivers) is the device's own and left out. Of a pin only `!` counts, for one that
works the other way round, but for [what not every machine has](#pins). A printer may keep its own boards instead, all or
some of them: those are used as they are, with their pins and their drivers ([`boards.md`](boards.md#settings)).

| Section | |
|---|---|
| `[printer]` | `kinematics` (`cartesian`, `corexy`, `corexz`, `hybrid_corexy`, `hybrid_corexz`, `delta`, `rotary_delta`, `deltesian`, `polar`, `winch`, `generic_cartesian`), speeds, accelerations, `delta_radius`, `print_radius`, and what the last five have |
| `[stepper_x]`, `_y`, `_z` | distances, steps, switches, homing |
| `[stepper_a]`, `_b`, `_c` | a delta's towers: `arm_length`, `angle`, `position_endstop` too. The arms of a `rotary_delta`, and the cables of a `winch` up to `_g` |
| `[stepper_left]`, `[stepper_right]`; `[stepper_bed]`, `[stepper_arm]`; `[carriage name]`, `[extra_carriage name]`, `[stepper name]` | a `deltesian`'s, a `polar`'s, and those of a `generic_cartesian`: [machines that few have](machine.md#machines-that-move-in-ways-that-few-do) |
| `[probe]`, `[bltouch]` | offsets, speed, `samples` and what goes with it, `activate_gcode`, `deactivate_gcode`. It finds Z if that has `endstop_pin: probe:z_virtual_endstop` |
| `[bed_mesh]` | [where the bed is measured](machine.md#a-bed-that-is-not-flat), and up to where it is followed. On a belt a single row. `[bed_mesh name]` is how it was once |
| `[extruder]`, `[heater_bed]` | steps, nozzle, sensors, heaters, pressure advance |
| `[stepper_z1]`, `[extruder1]`, `[dual_carriage]`, `[z_tilt]` and the like | [more motors than four](machine.md#more-motors-than-four) |
| `[fan]`, `[heater_fan name]` | `max_power`, `kick_start_time`, `off_below`; the nozzle's own also `heater_temp`, `fan_speed` |
| `[verify_heater extruder]`, `heater_bed`, `[idle_timeout]` | as in Klipper, but for `gcode` |
| `[input_shaper]`, `[safe_z_home]`, `[firmware_retraction]` | as in Klipper. A shaper may say more in brackets: `ei(v_tol=0.02)`, `mzv(n=4, t=1.1)`, with up to five parts |
| `[skew_correction]`, `[bed_tilt]`, `[screws_tilt_adjust]`, `[force_move]`, `[sdcard_loop]`, `[exclude_object]` | as in Klipper. Up to four `[skew_correction name]`, eight screws and nine `points` |
| `[gcode_macro name]`, `[save_variables]` | as in Klipper: [`macros.md`](macros.md) |
| `[quad_gantry_level]`, `[z_tilt]` | [a gantry that gets level](boards.md#a-gantry-that-gets-level) |
| `[probe_pressure]`, `[z_offset_calibration]` | on boards of the printer's own: [a nozzle that finds out how high it is](boards.md#a-nozzle-that-finds-out-how-high-it-is) |
| `[adxl345]` and other accelerometers, `[resonance_tester]` | on boards of the printer's own: [how the head rings](boards.md#how-the-head-rings) |
| `[crash_detect stepper_x]`, `[crash_detect stepper_y]` | on boards of the printer's own: [the head runs into something](boards.md#the-head-runs-into-something) |
| `[phase_stepping]` | on boards of the printer's own: [motors that go by currents](boards.md#motors-that-go-by-currents). Off unless it says `enabled: True` |
| `[load_cell_probe]` | on boards of the printer's own: [a nozzle that weighs what it touches](boards.md#a-nozzle-that-weighs-what-it-touches) |
| `[probe_eddy_current name]`, `[temperature_probe name]` | on boards of the printer's own: [a coil that feels the metal of the bed](boards.md#a-coil-that-feels-the-metal-of-the-bed) |
| `[spindle]` | `max_speed`: it mills. With an `[extruder]` too, `x_offset` and `y_offset`: where the spindle is, seen from the nozzle |
| `[laser]` | it has a laser: [`laser.md`](laser.md#its-settings) |
| `[needle]` | a needle that [puts parts on circuit boards](board.md#putting-parts-on). With `rotation_distance` (degrees that it goes in one turn of the motor), `microsteps`, and if you like `max_velocity` and `max_accel` in degrees, a motor turns it, on the pins of the extruder, so there can be no `[extruder]` then. Its vacuum is an `[output_pin vacuum]`. `x_offset` and `y_offset` as above |
| `[home_secure]` | `filament_path`: from where filament is pushed in to the nozzle, in mm; a printer has to have it. `belt_clear`: the bed is a belt, which goes on this far after each part. `bed_size`: width and depth, if the head gets further. `unchecked`: what has not been tried yet. `unmeasured`: what a person is still going to measure. `canbus`: `usb` if the CAN bus is over USB |
| `[filament_switch_sensor name]` | `switch_pin`: a switch that is pressed while there is filament. Klipper's other settings for it are not used: a print always waits for the next roll |
| `[filament_motion_sensor name]` | `switch_pin`, and `detection_length`: how much filament may go in without the wheel's pin changing (7 mm if it is not said). In place of the switch: there is one pin for both |
| `[thermistor name]`, `[adc_temperature name]` | a sensor of its own, as in Klipper, the second with up to six places |
| `sensor_type: DS18B20` | on a pin of this board: [how to wire one](machine.md#a-ds18b20) |
| `sensor_type: temperature_combined` | made of others: `sensor_list`, `combination_method`, `maximum_deviation`. Those cannot be made of others themselves |
| `[homing_heaters]` | as in Klipper: these heaters are off while a motor looks for its switch, or a probe for the bed |
| `[bed_screws]`, `[axis_twist_compensation]`, `[delta_calibrate]` | as in Klipper: [with a sheet of paper](machine.md#with-a-sheet-of-paper) |
| `[fan_generic name]` and the like | what not every machine has: [`machine.md`](machine.md#what-not-every-machine-has) |

Heaters may have `control: pid` with its numbers, or `control: watermark`, which only
switches them on and off, as Klipper does. `pullup_resistor` is the board's: 4.7 kΩ.
What an amplifier (AD595, AD8495 and their kin, an INA826 with a PT100) gives must not be more than the board's 3.3 V.
A switch is touched once if `homing_retract_dist` is 0, and otherwise twice.

What it cannot do is said, with the section and the setting: other kinematics,
finding an end by stalling a motor that is wired to this chip, sensors that are chips on this chip's own pins, more than 40,000 steps a millimetre.

## Pins

What not every machine has goes to a pin of this board, by its number (`gpio24`). There are:

| Pins | For |
|---|---|
| 1, 49, 56, 57 | anything that is switched: fans, heaters, lights, servos, or a button (`[gcode_button]`). All are the laser's if there is one |
| 54, 55 | the same, or a thermistor each, with 4.7 kΩ to the supply, or buttons that share a wire and are told apart by their resistors (`analog_range`) |
| 7, 8, 9 | the same, or a button, if there is no switch for the filament (7), nothing that feels the bed (8) and no BLTouch (9) |
| 42 | lights in a chain (`[neopixel]`), up to 300, each with a `color_order` of its own if need be. The board's own light is on it too, and is as the first of them |

A [further motor](machine.md#more-motors-than-four) takes two of these for its driver's step and direction, and one for its switch if
that is its own (1, 7, 8, 9, 49, 56 or 57). The driver's enable goes with those of the other motors.

In a `printer.cfg` that somebody pastes these are the pins of another board. The app gives each the
next one here that is free, says on the screen where the motors are tried which goes where, and what
there was no pin for. Where it finds `[mcu]`, all of the pins are another board's. What such a
board does for itself (motor current, USB, its beeper) is left out.

## Other kinds of printers

**Arms with elbows, turning beds, cables and the like.** They are set up with the `printer.cfg` that they have:
[machines that move in ways that few do](machine.md#machines-that-move-in-ways-that-few-do). Nothing about them is asked,
as nobody can say it by heart. Each motor is tried by itself, but on a `generic_cartesian`, where X, Y and Z are.

**Deltas.** Their arms have to be measured: from joint to joint, and how far out the
upper joints are from the lower ones with the head in the middle. They are filled in
only where Klipper's and Marlin's settings have the same. `DELTA_CALIBRATE` finds out
most of it by feeling the bed ([more](machine.md#with-a-sheet-of-paper)).

**Belts.** Z has no end and no switch. Any printer whose `stepper_z` has a
`position_max` of 10,000 or more, as in Klipper's file for the CR-30, is one, and has
to have `belt_clear`. A job may be 15 m long.

**Probes and BLTouches.** Z is found over the middle of the bed. With `[bed_mesh]`
the bed is measured before the first print after switching on, and whenever somebody
asks for it. On a printer that has switches for Z too, the probe only says how
uneven the bed is, and the switches say where zero is.

All 66 of Klipper's examples home and print a square in simulation, which comes out
within 0.03 mm of the right height over a bed that is not flat.

`web/printers/update.py` makes the list of Klipper's settings from its examples, and of
what Marlin adds. `web/printers/marlin.py` shows how often the two agree.

## How many machines

As many as the device has the power for: `Shop::set_most_machines`. The ESP32-S31
makes the pulses of one, so its firmware says one. The app then offers no second
and says why, and the device refuses one whatever the app does. The next printer
needs a device of its own.

## What is on a spool

"Scan the barcode", where the app asks what is being loaded, takes a photo and
reads the barcode in it (EAN-13, EAN-8, UPC-A). The photo stays in the browser.

The number is looked up in a list of 13,616, from two open databases:
[OpenPrintTag's](https://github.com/OpenPrintTag/openprinttag-database) and the
[Open Filament Database](https://openfilamentdatabase.org). The
browser has the whole list, from the device or from where it is published, so nobody is told what you buy. Many spools are in no
list. Then a person says what it is once, and the device knows that barcode from
then on, up to 60 of them. That comes before the list, so a mistake in it can be
put right too.

A Prusa CORE One can [read the tag of a spool](boards.md#tags-of-spools) instead, if it has a reader for that.

`web/filament/update.py` makes the list. In 1,800 computer-made photos, askew,
blurred, badly lit or upside down, it read 99% and none of them wrong. **No real
photo of a spool has been tried.**
