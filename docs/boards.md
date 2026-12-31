# Boards that a printer has of its own

A printer that ran Klipper has at least one board with Klipper on it: a mainboard, and often a small one on the
print head. All motors, heaters, sensors and fans are wired to those, and a small computer told them what to do.

**This chip can take the place of that computer.** The boards keep the Klipper that they have, and everything stays wired to them.
It says to them what Klipper on a computer would, over a CAN bus, a serial wire or USB. There can be four of them.

A printer can also keep only the board on its head, and have the motors of X, Y and Z wired to this chip.

**Tried in simulation only**, though with Klipper's real code for boards at the other end. Nothing has been
wired to this chip yet.

## Wiring

| Way | What | Where |
|---|---|---|
| CAN bus | a transceiver for 3.3 V, such as an SN65HVD230 | its TXD on GPIO12, its RXD on GPIO13 |
| | CANH and CANL | to those of the boards |
| | 120 Ω between CANH and CANL | at both ends. Most head boards have it as a jumper, and most small transceiver boards have it soldered on |
| Serial wire 1 | what the board hears on, and what it says on | GPIO14 and GPIO15 |
| Serial wire 2 | the same of another board | GPIO16 and GPIO17 |
| USB | a board's own cable, or an adapter's | the USB socket that is called USB@HS |
| All | ground | of this chip's board, the other boards and the power supply together |

There is one USB port, for one board or for one adapter to the CAN bus, or for a [Palette 2](shop.md#a-palette-2), and no webcam goes on it then. It gives out no 5 V: a
board has its own power, and an adapter needs it from elsewhere. If the port changes hands, from a webcam to a board,
the printer starts anew by itself.

**A CAN bus over USB** needs no transceiver here. It is behind an adapter that Linux would call `gs_usb`
(candleLight, CANable with that firmware, BTT's U2C), or behind a mainboard whose Klipper was made as a "USB to CAN bus
bridge". The app asks which it is.

These are pins of motors: GPIO12 and 13 of the extruder's, 14 and 15 of X's, 16 and 17 of Y's. So a way can only be
used if that motor is on one of the printer's own boards.

A board needs a Klipper for the way that it is wired, as for any printer with Klipper
([CAN](https://www.klipper3d.org/CANBUS.html)). For a serial wire that is one for the port whose pins are
used, at 250,000 baud or as fast as it goes: with four motors for Z on one wire 250,000 are too few, and the app
takes 1,000,000 unless told otherwise (`baud`). How fast a CAN bus is does not have to be said: 1,000,000, 500,000
and 250,000 bits a second are tried one after another.

## Settings

**Printers that Klipper knows** are wired as in Klipper's own example for them. For 64 of those 66 the app has all of it: choose the printer, and
the only question about its electronics is by which wire the mainboard is connected. Whether yours really has that board, look at what is printed on it: makers change them.

For any other, paste the `printer.cfg`, with the files that it includes behind it. The app asks what drives the motors:

- **The boards that it has.** This is what the app begins with. Every pin stays as it is, and it asks how each board is connected that was on a `serial`.
- **Drivers wired to this board.** Only boards with a `canbus_uuid` are used, and only for the pins with their name.

```ini
[mcu]
serial: uart1

[mcu EBB]
canbus_uuid: ef8cf24c2b30

[stepper_x]
step_pin: PE2
dir_pin: PE0
enable_pin: !PE3

[extruder]
step_pin: EBB:PD0
dir_pin: !EBB:PD1
enable_pin: !EBB:PD2
heater_pin: EBB:PB13
sensor_pin: EBB:PA3

[tmc2209 extruder]
uart_pin: EBB:PA15
run_current: 0.65
```

`canbus: usb` in `[home_secure]` says that the CAN bus is over USB.

A board is used if it has a `canbus_uuid`, or one of these for its `serial`: `uart1`, `uart2`, `usb`, or `usb:` and a
part of its serial number. Any other `serial` is another computer's, and the pins without a name are this chip's then.

| What | |
|---|---|
| Motors | `[stepper_x]`, `_y`, `_z`, `[extruder]`, and up to eight [more](machine.md#more-motors-than-four). Those that go by the same line have to be on such boards, all of them or none |
| What drives them | TMC2130, 2208, 2209, 2240, 2660, 5160 and 5262, by one wire or four, also several on the same wires, or taking turns on one (`select_pins`). `driver_…`, `coolstep_threshold` and `high_velocity_threshold` too. Every register gets what Klipper would put there. A job can change that with `SET_TMC_CURRENT` and `SET_TMC_FIELD`. A TMC2660 gets its `idle_current_percent` half a second after the last thing moved. The clock of a TMC5262 is begun, and looked at, before it is told anything else |
| Lights | in a chain on one wire (`[neopixel]`) or on two (`[dotstar]`), or behind a PCA9533 or PCA9632 |
| Chips with more pins | an SX1509 (`[sx1509 name]`): `sx1509_name:PIN_3` switches something, and with `hardware_pwm` is on for a share of the time |
| Chips that measure | an ADS1013 to ADS1115 (`[ads1x1x name]`): `name:AIN0` is a sensor's pin. Such a board does not see for itself that a heater gets too hot; this chip does |
| Buttons | one on a pin, or several that share it with a resistor each (`analog_range`) |
| Pins for others | `[static_pwm_clock]` gives a chip its clock, and `[samd_sercom]` says which pins are which wires of an Atmel chip |
| What says how much they get | on older boards an AD5206, DAC084S085, MCP4451, MCP4728 or MCP4018 in place of a screw: `[ad5206 name]` and so on. A job can change that of an MCP4018: `SET_DIGIPOT` |
| Heaters | with their sensor on the same board, which has to notice by itself when it is too hot |
| Sensors | thermistors, amplifiers and platinum, and what a MAX31855, 31856, 31865 or 6675 reads. With `[adc_scaled]` those of a board that measures them beside a supply of their own. And chips on two wires that measure the air around them: `BME280` and its kin (BMP180, 280, 388, BME680), `HTU21D`, `SI7013`, `SI7020`, `SI7021`, `SHT21`, `SHT3X`, `LM75`, `AHT10` to `AHT3X`. How damp the air is and how high its pressure macros are told as Klipper tells them (`printer['bme280 name'].humidity`), and with an `SGP40` how good it is. That one can go by what other sensors on the same board say (`sgp40_ref_temp_sensor`, `sgp40_ref_humidity_sensor`) |
| Fans, pins, lights, sensors | everything that [not every machine has](machine.md#what-not-every-machine-has), and a board's own chip with `temperature_mcu`, also by `sensor_temperature1`, `sensor_adc1` and the second of both. Several chains of lights too |
| Switches | also `probe:y_virtual_endstop` for a nozzle that feels what it touches, and `tmc2209_stepper_x:virtual_endstop` (below) |
| `[bltouch]` | both of its pins on the same board |
| `[smart_effector]` | with `control_pin` it can be told how lightly it feels: `SET_SMART_EFFECTOR` |
| `[board_pins]` | other names for pins |

A pin with `hardware_pwm` is switched by the board's own timer, as with Klipper. If the settings have another `canbus_uuid` than a board that
answers, the app says which one that is. If a board has not got a pin or its Klipper cannot do something, it says what.

## Without a switch

With `endstop_pin: tmc2209_stepper_x:virtual_endstop` the driver feels that its motor cannot go on. It is told to do
so before the axis moves, as Klipper does it. The board stops all motors that move that axis by itself, at once: what the
others have of the way that is left would push the head against the frame. So they all have to be on the same board.

`driver_SGTHRS` (`driver_SGT` for some) says how hard it has to be held, and `homing_speed` how fast it goes. Both
are the printer's own, and those of its maker fit.

## A gantry that gets level

With `[quad_gantry_level]` or `[z_tilt]` in the settings, `QUAD_GANTRY_LEVEL` and `Z_TILT_ADJUST` feel the bed at the
`points`, and each of Z's motors then goes as far as its corner has to, one set after another, until what is felt is
within `retry_tolerance`. The sums are Klipper's. It is given up with more than `max_adjust` or if it gets worse. A macro
sees `printer.quad_gantry_level.applied`. It works with motors that are wired to this chip's board as well.

## A nozzle that finds out how high it is

Sovol's `[probe_pressure]` and `[z_offset_calibration]`: the nozzle presses on a pad beside the bed, twice, and then the
probe feels the same place. The difference is how high the nozzle is over the probe. `Z_OFFSET_CALIBRATION` does it, and
Sovol's own macros as they come.

## A nozzle that weighs what it touches

With `[load_cell_probe]` and `endstop_pin: probe:z_virtual_endstop` the nozzle finds the bed by itself, with an HX711,
HX717, CS1237, ADS1220 or ADS131M02 (M04) on the board that Z's motors are on, as on Prusa's CORE One. The settings are
Klipper's, and so are the commands: `LOAD_CELL_CALIBRATE` finds out what it counts for a gram, and until somebody has done
that Z does not home by it. `LOAD_CELL_TEST_TAP` has you tap the nozzle to see that it is felt.

- Before each touch it is made out how the cell stands at rest. The board stops Z by itself once it is pushed by
  `trigger_force` more.
- By then the nozzle has bent a little. So it goes up again (`sample_retract_dist`, `lift_speed`), and where the push has
  just gone is where the bed is. The sums are Klipper's.
- If the cell says nothing, or it is pushed by more than `force_safety_limit`, everything stops. That counts from
  `reference_tare_counts`, or with `force_safety_limit_from_tare: True` from how it stands before each touch.
- What makes it drift, and what buzzes, the board takes away before it looks, with Klipper's settings
  (`drift_filter_cutoff_frequency`, `buzz_filter_cutoff_frequency`, `notch_filter_frequencies`).
- `PROBE TRIGGER_FORCE=50`, `FORCE_SAFETY_LIMIT` and `TARE_TIME` count for that command.

`[load_cell name]` is a scale by itself: under a spool, say. `LOAD_CELL_READ`, `LOAD_CELL_TARE`, `LOAD_CELL_CALIBRATE` and
`LOAD_CELL_DIAGNOSTIC` with `LOAD_CELL=name` are Klipper's, and macros see `printer['load_cell name'].force_g`. There can
be four.

In simulation, with Klipper's own code on the board, it finds the bed to within 0.01 mm.

## A coil that feels the metal of the bed

With `[probe_eddy_current name]` a coil beside the nozzle, as BTT's Eddy or Cartographer's, says how near the bed is
without touching it: it swings the faster the nearer that is. An LDC1612 on two wires of the board that Z's motors are
on counts how fast. The settings and the commands are Klipper's, and so are the sums.

1. **Find out what the coil does**: `G28 X Y`, over the middle of the bed, then `PROBE_EDDY_CURRENT_CALIBRATE`, a sheet of
   paper under the nozzle (`TESTZ`, `ACCEPT`), and `SAVE_CONFIG`. It is looked at in 101 heights, up to 4 mm. Z need not
   be known for that; until it is done Z does not home by the coil.
2. If the nozzle itself is to touch: `PROBE_EDDY_CURRENT_TAP_CALIBRATE` with `TAP=guess`, `TAP=refine` and `TAP=verify`, one after
   the other, and `SAVE_CONFIG`.
3. If it gets warm: `[temperature_probe name]` with the coil's own sensor, `TEMPERATURE_PROBE_CALIBRATE TARGET=60` and
   `SAVE_CONFIG`. From then on what it says is as if it were as warm as in step 1.

| Said behind `PROBE`, `BED_MESH_CALIBRATE` and the like | |
| --- | --- |
| nothing | it goes down until the coil is `descend_z` over the bed, where the board stops Z by itself, and listens for a tenth of a second |
| `METHOD=scan` | it stays as high as it goes across (`HORIZONTAL_MOVE_Z=1`), and listens at each place |
| `METHOD=rapid_scan` | the same without stopping |
| `METHOD=tap` | the nozzle touches. The board stops Z once the coil gets faster by `tap_threshold` less for each millimetre, and where it lets go again shows as it goes up |

- `MANUAL_METHOD=tap` has the nozzle say how high it is where otherwise a sheet of paper would.
- If the chip does not answer everything stops. If it makes nothing of what it hears, only the job does.
- `scan_overshoot` is passed over: it changes how the head turns round outside the bed, and nothing that is measured.
- There are at most 9 by 9 places, as with any probe.

In simulation, with Klipper's own code on the board, it finds the bed to 0.003 mm standing still or going past, and to
0.01 mm by touching.

## Boards of Prusa's behind the board

On a Prusa CORE One the fans, the lights and the sensor of the chamber hang on a second board, and the bed of a CORE One L on
a third behind that. Both keep Prusa's firmware. PrintSpool speaks to them through the first, on their own wire
(RS-485, Modbus), which takes the `puppybus_txrx` of
[coreone-indx-klipper](https://github.com/hyiger/coreone-indx-klipper) on that. In the settings:

```ini
[puppybus]
de_pin: PB7
port_control: False      # the board has their power on from the start

[stock_extension]        # as in coreone-indx-klipper
[fan_generic chamber_fans]
pin: stock_extension:fan1, stock_extension:fan2
[temperature_sensor chamber]
sensor_type: stock_extension

[stock_ac_controller]    # a CORE One L: this one is PrintSpool's own
[heater_bed]
heater_pin: stock_ac_controller:bed
sensor_type: stock_ac_controller
min_temp: 5
max_temp: 125
```

| | What there is |
|---|---|
| `stock_extension:` | `fan1`, `fan2`, `fan3`, `white_led`, `led_red`, `led_green`, `led_blue`, `led_white`, `usb_power`, and as switches `filament` and `filament1` to `filament8` |
| `stock_ac_controller:` | `bed`, `bed_fan`, `psu_fan`, `led_red`, `led_green`, `led_blue`, `led_white`, `progress` |

If the second is still in its bootloader it is started, as Prusa's firmware does it. It is asked how things are four times
a second, and told what it is to do when that changes and three times a second besides, as the third takes that for a sign
that somebody is there. While the first speaks with one of them it hears nothing for some five milliseconds, so everything
that has a time is told it 20 ms earlier. While the nozzle feels for the bed they are only asked every second.

A bed like that has no `control`: it is told how hot to be. It is watched as any other (`[verify_heater]`).

### An MMU3

`[stock_mmu]`, with nothing in it, is Prusa's MMU3 on the plug for it on the extension board, which gives it its power and passes on what is
said to it. It is told which filament is wanted, and whether there is any in the print head, and does the rest by itself. So
`[hx71x_filament_sensor]` has to be there. Not together with an INDX.

| For macros | |
|---|---|
| `MMU_DO COMMAND=T SLOT=2` | what it is to do: `T` load, `U` unload, `L` only as far as its own sensor, `E` eject, `K` cut, `X` begin anew |
| `MMU_WAIT` | until it has done that, or says what is wrong, or for so many `SECONDS=`. The head can move meanwhile |
| `MMU_SET REGISTER= VALUE=` | one of its settings |
| `MMU_BUTTON BUTTON=` | as if somebody pressed one of the three on it: 0 to 2 |
| `printer.stock_mmu` | `is_there`, `state` (`P` does it, `F` done, `E` wrong, `R` refused, `I` has begun anew), `code` what is wrong, `command` and `slot`, `finda` whether its own sensor has filament, `version` |

With firmware older than 3.0.4, or of another version than 3, it is not there: nobody has said what that one would do.

### Tags of spools

`[stock_tag_reader]`, with nothing in it, is the reader beside the spool of a CORE One, if it has one: it reads and writes
[OpenPrintTag](https://openprinttag.org). What it says is offered in the app when filament is loaded: what it is, its colour, how hot
the nozzle is to be to load it, and how much is left. What is used after that is written on the tag, every 10 g in a print and at its end, so
another printer knows, too. If it was used elsewhere, the tag is believed.

What the reader is told is 135 bytes long, and 52 are the most that the Klipper on the xBuddy passes on. So it takes
[`puppybus_long.c`](../tools/printers/prusa/xbuddy/puppybus_long.c), which `tools/printers/prusa/xbuddy/add.sh` puts into a checkout of that
Klipper. A board that does not know `puppybus_long` has no reader, and nothing else changes. The reader may also want to know
its firmware, as the L's bed does: `PRUSA/FIRMWARE.BBF`.

## A machine that is closed

What a chamber needs is as Prusa's firmware does it, and the sections are called as in
[coreone-indx-klipper](https://github.com/hyiger/coreone-indx-klipper). They go by fans and a sensor on whatever board.

```ini
[chamber_cooling]                 # M141 S40: how warm it is to be at most; M191 waits for that
fans: fan_generic chamber_fans
max_auto_speed: 0.4
[chamber_filtration]              # for what gives off fumes, and M147
fans: fan_generic filtration_fan
[chamber_protection]              # all fans go from the first on, everything that heats is off from the second on
fans: fan_generic chamber_fans, fan_generic filtration_fan
overheating_temp: 60
critical_temp: 65
[door_sensor]                     # pressed while it is shut
pin: PF5
analog_range: 0, 3333
analog_pullup_resistor: 10000
[home_secure]
fan_numbers: 3=chamber_fans, 4=filtration_fan, 5=bed_fan    # M106 P3 and so on
```

- Fans see to themselves until `M106 P3 S…` or `SET_FAN_SPEED` says otherwise, for that job, or until `M106 P3 R`. Without
  a target they are off.
- If the job waits for a chamber that does not get as warm as it should, the app can have it go on.
- **A door that opens in a print pauses it**, and it goes on by itself once that is shut. If something moves without a job,
  everything is switched off. With the door open nothing is started.

**Fans that do not turn.** `tachometer_pin` and `tachometer_ppr` are Klipper's. If two fans share the pin, as on Prusa's
xBuddy, `tachometer_select_pin` is what says whose turn it is. A fan that gets all of its power and stands still for five
seconds is named in the app. If that is the one for the print or the nozzle's own, the print pauses, and in the second
case the nozzle goes off. One that only gets some of its power cannot be told by its pulses, but for those behind Prusa's
board, which counts by itself.

## Filament, on the load cell's chip

Prusa's print heads have a magnet that filament moves out of the way, and what feels that is on the second channel of the
chip that the nozzle weighs with. The Klipper for the xBuddy measures both in turn, twelve times the one and once the other.
While the nozzle feels the bed there is only the one.

```ini
[hx71x_filament_sensor extruder]
# fs_ref_nins and fs_ref_ins: what it says without filament, and with some. Each printer has its own
[estall_detect]                   # filament that is stuck
detection_threshold: 700000
```

- **What it says** has to be found out once: `FSENSOR_CALIBRATE STATE=NINS` with no filament in the head, `FSENSOR_CALIBRATE STATE=INS`
  with some, then `SAVE_CONFIG`. `FSENSOR_READ` says what it says now. Before that it counts for nothing.
- **Stuck filament.** The motor pushes, the filament does not go, and the head is pushed up until the motor slips. That is a jump
  in what the load cell says. Three within a few seconds, while filament is pushed forward, pause the print. How big a jump that is, and what its shape is,
  is as in Prusa's firmware.

## The head runs into something

With `[crash_detect stepper_x]` and `[crash_detect stepper_y]` the drivers of X and Y feel it if the head is held up while
a print runs. It takes TMC drivers that have `driver_SGT`, and that X and Y home by them ([above](#without-a-switch)).
`crash_sgt` (2 if nothing else is said, as with Prusa) says how hard it has to be held; slower than the driver's
`coolstep_threshold` nothing is felt, as in Prusa's firmware.

1. The board stops X and Y by itself, both at once.
2. Where they are nobody knows any more, but how high the nozzle is, is still known. So it pulls the filament back, goes
   up over everything on the bed, and homes X and Y there.
3. The file is read again up to a little before the place where it happened, and the print goes on from there by itself. A
   few millimetres may be laid down twice, and nothing is left out.
4. If that happens three times, each within 45 seconds of the one before, it waits beside the print for a person.

Before anything is on the bed it stops with everything off instead. So do a print with several filaments and a machine
with several print heads or carriages: for these it is not known yet where to go on. In simulation, with Klipper's own code on the board, a small print was
back after 9 seconds. The longer the file, the longer it takes to read again; that has not been measured on the chip.

## Motors that go by currents

A driver makes a step after the other, and a motor is not even within a turn: both can be heard, and seen as fine ripples on
walls. With phase stepping the board works out 40,000 times a second what current each coil of X and Y needs, and the
drivers only pass that on. Prusa's firmware has it for the CORE One.

**It is off unless somebody switches it on, and nobody has tried it on a real printer.** It was tried on a simulated board, with
the code of that Klipper that works out the currents. There a print ends on the same step as without it.

```ini
[phase_stepping]
enabled: False          # True: from the start on
speed_min: 6.4          # between which speeds of the belt a motor is measured, in mm/s
speed_max: 128
x_2: 9, 805, 6, 376     # what was measured: wave 2 of the motor of X. SAVE_CONFIG writes these
```

- **What it takes**: X and Y on one board with TMC2130 drivers on hardware SPI, `corexy` or `cartesian`, and a Klipper on the board that
  has `phase_exec`: today that is hyiger's coreone-indx-klipper for the CORE One and L. With any other the section does nothing.
- **When**: while a print runs, once X and Y have homed. For homing, a change of tool, a change of a driver's current and
  whatever else has to feel something, X and Y go by steps again. For that the head stands still for about half a second. Nothing
  is lost by that: before a driver goes by steps again it is told the few that it lacks, and asked whether it counts the same. If not,
  everything stops.
- **What it costs**: while it is used nobody notices if the head runs into something, and nobody asks these two drivers whether
  they are too hot. If the board says that it was late, or that a motor was a quarter of a round off, everything stops.
- `PHASE_STEPPING ENABLE=1` or `=0` switches it on or off: in a print for that print, and otherwise until the
  printer starts again. `SAVE_CONFIG` keeps that. Macros see `printer.phase_stepping.can` and `.enabled`.
- `PHASE_STEPPING_CALIBRATE` finds out how uneven the motors are, `AXIS=X` or `AXIS=Y` only one. It takes an accelerometer and
  `[resonance_tester]`, as below, and some three minutes for each motor. The head goes along one belt at a time, first at many speeds to find the one at
  which it shakes most, and then again and again at that one while the currents are changed. In the end it says how much less it shakes. If nothing helps,
  it says so and all stays as it was. What it finds counts from then on, and `SAVE_CONFIG` keeps it. It does not switch phase stepping on.

**Before the first print with it on a real printer**, one thing is to be seen: which coil gets which of the two currents. Prusa's
firmware and that Klipper do not say the same about it, and it goes by Prusa's here. If it were wrong, a motor would jump or run the wrong way as soon as
it is on. So lift the head well off the bed, let a file go to and fro slowly along X and then along Y in the air, and keep a hand at the
switch.

## A belt that the nozzle feels

IdeaFormer's IR3 V2 has a print head that goes away from its belt along Y, at 45°, and whose nozzle feels that it touches.
IdeaFormer changed Klipper for that; here the same settings work:

- Y homes by `endstop_pin: probe:y_virtual_endstop`, with `[smart_effector]` or `[probe]`.
- `[bed_mesh]` has one row across the belt (`probe_count: 6,1`, `horizontal_move_y`), and Y follows it all along.
- `z_hop` of `[safe_z_home]` goes away from the belt, along Y, before anything homes.
- `z_offset` is where Y is when the nozzle is felt. The app finds that out with a sheet of paper.

Not there: IdeaFormer's `SET_PROTECT_ON`, which stops a print when the nozzle is felt to knock on the belt in a certain
rhythm. It is off there too unless somebody turns it on.

## How the head rings

`SHAPER_CALIBRATE` shakes the head at one frequency after the other, has an accelerometer measure what comes of that, and
sets the [input shaper](motion.md) that suits it, for X and then for Y. It takes some minutes and is loud. `AXIS=X` does one
of them. The app has it among the macros, as "Find out how the head shakes". What it finds counts from then on, and
[`SAVE_CONFIG`](macros.md#without-a-job) keeps it.

- The accelerometer is on a board of the printer's own: `[adxl345]`, `[lis2dw]`, `[lis3dh]`, `[bmi160]`, `[mpu9250]` or
  `[icm20948]`, with a name behind that or none. By four wires it has a `cs_pin`, and `spi_bus` or three
  `spi_software_…_pin`; by two `i2c_mcu`, `i2c_bus` and `i2c_address`, as in Klipper. An ADXL345 is only asked by four, and
  the last two only by two. All but the ADXL345 need a Klipper on the board from after
  December 2023, and an LIS2DW a newer one still: that of 2024 reads only one in four of its samples, which is too few. One that is wired to this chip, or to a Raspberry Pi, is not asked.
- `[resonance_tester]` says which that is and where the head is shaken: `accel_chip`, or `accel_chip_x` and `accel_chip_y` if
  the bed has one too, up to four `probe_points`, and the rest as in Klipper.
- The head goes to and fro by a few centimetres. If there is no room for that, or the accelerometer stops talking, it comes
  to rest and says so.
- Along Z only with `AXIS=Z` and an `accel_chip_z`. That is shaken less hard (`accel_per_hz_z`, `sweeping_accel_z`, `max_freq_z`), and still too hard
  for most printers: `max_z_accel` has to be about 1600 mm/s² for what Klipper takes if nobody says otherwise. If it is less, the job ends.
- `TEST_RESONANCES AXIS=X` only says where it rings: up to five frequencies. `AXIS=1,-1` shakes it aslant, as belts of a CoreXY are compared,
  and `POINT`, `CHIPS` and the rest are as with Klipper. The samples can be [fetched](machine.md#samples-for-another-computer).
- `ACCELEROMETER_QUERY` says what one says as nothing moves, `MEASURE_AXES_NOISE` how much of that is noise, and `axes_map` which way it is mounted.

An ADXL345 measures 3200 times a second, which takes a third of a CAN bus at 1 Mbit/s; an MPU9250 or an ICM20948 takes half, and
the others less. At 250 kbit/s it does not fit, and nothing is found then.

The core with the motors only hands the samples on. The other core (`crates/hs-shake`) adds up how much of each frequency there
is as they come, so that a minute of them need not be kept, and then tries 2,500 shapers on that. All of it is Klipper's:
`tools/klipper/shapers.py` makes up heads that ring at one to three frequencies and compares, and of 250 none came out
otherwise.

## What says how far a motor has turned

`[angle]` with an a1333, as5047d, tle5012b, mt6816 or mt6826s on four wires of a board, as in Klipper, with `ANGLE_CALIBRATE`,
`ANGLE_CHIP_CALIBRATE`, `ANGLE_DEBUG_READ` and `ANGLE_DEBUG_WRITE`. The first of these turns the motor to each whole step, there and back,
and says how much the sensor strays there. `SAVE_CONFIG` writes down the angle of each step, as Klipper has it.

`ANGLE_MEASURE CHIP=x` records what it says from then on, every `sample_period` (0.0004 s), until it is given again, and the app has that
[as a table](machine.md#samples-for-another-computer). Klipper hands it to another computer, for `motan`. In both the angles only tell
people something: no print goes by them. `ANGLE_CALIBRATE` asks the sensor as often as it can answer, some fifty times at each step.

## Two printers as they come

`tools/own-board/makers.mjs` prints with the settings and macros that are published for these, without a change but for
what is said here, in simulation and beside Klipper's own code. **Nobody has wired one of them up yet.** Take the
printer off the mains before you do.

| | Sovol SV08 | IdeaFormer IR3 V2 |
|---|---|---|
| Its boards | a mainboard with X, Y, Z's four motors and the bed; one on the head | a mainboard with X, Y, the belt and its heater; one on the head |
| How they were connected | both on a `serial` of its computer | both on one CAN bus |
| Here | the mainboard on serial wire 1, the head's own USB cable in the USB socket | the CAN bus, with a transceiver or an adapter |
| To do first | Klipper for the mainboard, made for the serial port whose pins you can get at, at 1000000 baud | if its mainboard was the bridge between USB and the bus, Klipper for it that is on the bus itself |
| What the app asks | how each board is connected, and how far filament has to go | how the bus is connected, that, and how far the belt goes on after a part |

What is checked: homing, for the SV08 without switches; levelling its gantry and finding its nozzle's height; the row
across the IR3's belt; a print with a pause; their start and end macros; how their heads ring. The simulated machines are crooked on purpose, and the layers
come out within 0.01 mm of where they belong.

Both have an accelerometer on the head, with which they [find out how that rings](#how-the-head-rings).

## How it works

`crates/hs-boards` is all of what is said, without I/O.

- `Wiring` is what is wired to which board, read from the settings by the core with the network.
- `Words` is what a board understands: it has a list of what can be said to it and by which number, which is different in
  every version of Klipper.
- `Program` is made out of both: everything that the board is told at first, and what it calls each thing.
- `Boards` is on the core with the motors, and says it. It neither asks for memory nor gives any back.

`crates/hs-usb` is what a board or an adapter is on USB. That runs on the core with the motors as well
(`firmware/src/usb.rs`), by an interrupt, so that no step is late because the other core is busy.

**Clocks.** A board has its own, and it does not run quite as fast as ours. How the two go together is made
out from questions and answers all the time, the way Klipper does.

**Steps.** The renderer makes the steps of all motors together. They are not sent as pulses but
read out again and put as Klipper does: so many steps, from then on, each so much after the one before. They
arrive 12 ms before their time, 2 to 4 ms' worth together. Each is within 3 µs of where it should be, on every board; on a slow bus or a
serial wire within 12 µs, as that takes fewer words. Klipper allows itself 25.

If this chip makes no steps itself, there is more time: everything is worked out up to 0.1 s earlier, so that a wire has room for what comes
all at once. Not while an axis looks for a switch, as it could not stop soon then. What is not urgent waits for steps to go first.

**Homing.** A board looks at a switch four times a millisecond, and says when it changed by its own clock. So it does not
matter how long that takes to arrive to know where the switch was. The axis goes on for that long.

**Whatever gets lost** is said again, as with Klipper. If that takes too long for steps to be in time,
everything stops.

## What stops it

As with everything else ([`machine.md`](machine.md#what-stops-the-machine)), and:

| What | How it is noticed |
|---|---|
| A board does not answer | for 0.5 s, or for 50 ms while an axis looks for a switch |
| Something would come too late | steps or heat that could not be said in time |
| A board stopped by itself | it says so |
| A driver has lost its power, or does not answer | each is asked once a second, and what it is told is checked |
| A sensor is off | the board itself sees that it is out of range and stops |

**Heaters go off by themselves** if a board hears nothing for 3 seconds, as with Klipper. That works also when
the cable is cut or this chip hangs.

## How it is tested

`tools/own-board/build.sh` builds Klipper's own code for boards for this computer, with a chip, a CAN bus, a serial wire
and drivers that are not there. `tools/motion-sim/tests/boards.rs` runs them beside the simulated machine, with clocks that are
37 parts in a million off, and measures what their pins do. CI does so with Klipper v0.12.0 (2023), v0.13.0 (2025) and that of December 2026.
`crates/hs-usb/tests/klipper.rs` greets Klipper's own USB code, as a serial port and as a bridge.
`tools/klipper/drivers.py` sets up a thousand made-up drivers with Klipper's code and with this.

| | |
|---|---|
| A print with every motor on two boards, beside the same with motors on this chip | the filament within 0.04 mm, the head within 0.2 mm at any millisecond, and the same steps at the end |
| Homing with switches on a board, beside those on this chip | X, Y within 0.03 mm, Z within 0.008 mm |
| How busy a bus of 1,000,000 bits a second is with all of it | 13% on average, 53% at most |
| Slower buses, of 500,000 and 250,000 bits a second, with a head on them | print the same |
| Frames that get lost | the print is right, or it stops and says why |
| 64 known printers with their own mainboard, on a serial wire | each homes and prints |
| The cable comes off | off within 0.7 s, or 0.09 s while it looks for a switch |

`tools/shop-sim/boards.mjs` sets both kinds up in Chrome from a `printer.cfg`, prints, and pulls the cable. To try it
by hand, run `tools/own-board/build.sh` before `./try-it.sh fast`, and paste settings with `canbus_uuid: ef8cf24c2b30`
and the pins in that script.

It takes some 51,000 instructions of the 320,000 cycles in a millisecond on average and 101,000 at most, with X and Y at 300 mm/s and
all motors on two boards, by the same reckoning as in [`motion.md`](motion.md#what-it-costs). For a head alone it is 17,000 and 43,000.

## To try first on a real one

1. Only the boards and their wires, no heater: does the app find them?
2. The temperatures: do they read the room?
3. Each motor a little, by the app's check of a new machine.
4. Pull the cable while a motor turns.
