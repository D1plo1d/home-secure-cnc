# Setting up a printer

A device starts without knowing what it drives, and then nothing moves or heats.
The app asks.

## In the app

1. **Which one.** 617 of Cura's printers by name, any other printer, or a CNC
   mill. For 63 of them the settings of motors, heaters and switches are Klipper's
   own examples; for the rest they are usual ones, and the app says so.
2. **What is different about it.** Its name, size, nozzle, how the filament gets
   there, what feels the bed, and all of the settings as text. A whole
   `printer.cfg` can be pasted in.
3. **Try it.** The temperatures it reads; each switch, pressed by hand; each motor,
   10 mm at a time. If a motor goes the other way or another distance, one tap or
   the measured distance puts the settings right. Then it homes.
4. **How high the nozzle is.** With a sheet of paper on the bed, a person brings the
   nozzle down until the paper just drags. That is zero from then on, whether Z is
   found with a switch, a probe or a delta's three switches.

All of it can be done again later from the machine's menu, and the settings of a
machine that is at work do not change under it.

## The settings

They are the part of a Klipper `printer.cfg` that is about the machine, read by
`hs_cnc::Settings`, up to 3,000 bytes. What is about the board (`[mcu]`, step pins,
drivers) is the device's own and left out. Of a pin only `!` counts, for one that
works the other way round.

| Section | |
|---|---|
| `[printer]` | `kinematics` (`cartesian`, `corexy`, `delta`), speeds, accelerations, `delta_radius`, `print_radius` |
| `[stepper_x]`, `_y`, `_z` | distances, steps, switches, homing |
| `[stepper_a]`, `_b`, `_c` | a delta's towers: `arm_length`, `angle`, `position_endstop` too |
| `[probe]`, `[bltouch]` | offsets, speed. It finds Z if that has `endstop_pin: probe:z_virtual_endstop` |
| `[bed_mesh]` | where the bed is measured, up to 9 × 9 places, and up to where it is followed |
| `[extruder]`, `[heater_bed]` | steps, nozzle, sensors, heaters, pressure advance |
| `[input_shaper]`, `[safe_z_home]` | as in Klipper |
| `[spindle]` | `max_speed`: this is a mill |
| `[home_secure]` | `filament_path`: from where filament is pushed in to the nozzle, in mm. `belt_clear`: the bed is a belt, which goes on this far after each part |

What it cannot do is said, with the section and the setting: other kinematics,
finding an end by stalling the motor against it, sensors that need an amplifier,
more than 4,000 steps a millimetre.

## Other kinds of printers

**Deltas.** Their arms have to be measured: from joint to joint, and how far out the
upper joints are from the lower ones with the head in the middle. A guess is close
enough to move, not to print well. Klipper works the arms out from probing the bed
(`DELTA_CALIBRATE`); that is not here yet.

**Belts.** Z has no end and no switch. Any printer whose `stepper_z` has a
`position_max` of 10,000 or more, as in Klipper's file for the CR-30, is one. A
job may be 15 m long.

**Probes and BLTouches.** Z is found over the middle of the bed. With `[bed_mesh]`
the bed is measured before the first print after switching on, and whenever somebody
asks for it. On a printer that has switches for Z too, the probe only says how
uneven the bed is, and the switches say where zero is.

All 63 of Klipper's examples home and print a square in simulation, which comes out
within 0.03 mm of the right height over a bed that is not flat.

`web/printers/update.py` makes the list of Klipper's settings from its examples.

## How many machines

As many as the device has the power for: `Shop::set_most_machines`. The ESP32-S31
makes the pulses of one, so its firmware says one. The app then offers no second
and says why, and the device refuses one whatever the app does. The next printer
needs a device of its own.

## What is on a spool

"Scan the barcode", where the app asks what is being loaded, takes a photo and
reads the barcode in it (EAN-13, EAN-8, UPC-A). The photo stays in the browser.

The number is looked up in a list of 13,614, from two open databases:
[OpenPrintTag's](https://github.com/OpenPrintTag/openprinttag-database) and the
[Open Filament Database](https://openfilamentdatabase.org). It comes with the
slicer, from the device, so nobody is told what you buy. Many spools are in no
list. Then a person says what it is once, and the device knows that barcode from
then on, up to 60 of them. That comes before the list, so a mistake in it can be
put right too.

`web/filament/update.py` makes the list. In 1,800 computer-made photos, askew,
blurred, badly lit or upside down, it read 99% and none of them wrong. **No real
photo of a spool has been tried.**
