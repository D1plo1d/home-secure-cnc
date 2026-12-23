# Setting up a printer

A device starts without knowing what it drives, and then nothing moves or heats.
The app asks.

## In the app

1. **Which one.** 617 of Cura's printers by name, any other printer, or a CNC
   mill. For 63 of them the settings of motors, heaters and switches are Klipper's
   own examples; for the rest they are usual ones, and the app says so.
2. **What is different about it.** Its name, size, nozzle, how the filament gets
   there, and all of the settings as text. A whole `printer.cfg` can be pasted in.
3. **Try it.** The temperatures it reads; each switch, pressed by hand; each motor,
   10 mm at a time. If a motor goes the other way or another distance, one tap or
   the measured distance puts the settings right. Then it homes.

All of it can be done again later from the machine's menu, and the settings of a
machine that is at work do not change under it.

## The settings

They are the part of a Klipper `printer.cfg` that is about the machine, read by
`hs_cnc::Settings`, up to 3,000 bytes. What is about the board (`[mcu]`, step pins,
drivers) is the device's own and left out. Of a pin only `!` counts, for one that
works the other way round.

| Section | |
|---|---|
| `[printer]` | `kinematics` (`cartesian`, `corexy`), speeds, accelerations |
| `[stepper_x]`, `_y`, `_z` | distances, steps, switches, homing |
| `[extruder]`, `[heater_bed]` | steps, nozzle, sensors, heaters, pressure advance |
| `[input_shaper]`, `[safe_z_home]` | as in Klipper |
| `[spindle]` | `max_speed`: this is a mill |
| `[home_secure]` | `filament_path`: from where filament is pushed in to the nozzle, in mm |

What it cannot do is said, with the section and the setting: deltas, printers with
a belt, homing Z with a probe, sensors that need an amplifier, more than 4,000
steps a millimetre.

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
