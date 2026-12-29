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
| All | ground | of this chip's board, the other boards and the power supply together |

These are pins of motors: GPIO12 and 13 of the extruder's, 14 and 15 of X's, 16 and 17 of Y's. So a way can only be
used if that motor is on one of the printer's own boards.

A board needs a Klipper for the way that it is wired, as for any printer with Klipper
([CAN](https://www.klipper3d.org/CANBUS.html)). For a serial wire that is one for the port whose pins are
used, at 250,000 baud. How fast a CAN bus is does not have to be said: 1,000,000, 500,000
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

A board is used if it has a `canbus_uuid`, or one of these for its `serial`: `uart1`, `uart2`, `usb`, or `usb:` and a
part of its serial number. Any other `serial` is another computer's, and the pins without a name are this chip's then.

| What | |
|---|---|
| Motors | `[stepper_x]`, `_y`, `_z`, `[extruder]`, and up to eight [more](machine.md#more-motors-than-four). Those that go by the same line have to be on such boards, all of them or none |
| What drives them | TMC2130, 2208, 2209, 2240 and 5160, by one wire or four, also several on the same wires. `driver_…`, `coolstep_threshold` and `high_velocity_threshold` too. Every register gets what Klipper would put there. A TMC2660 is not supported |
| Heaters | with their sensor on the same board, which has to notice by itself when it is too hot |
| Fans, pins, lights, sensors | everything that [not every machine has](machine.md#what-not-every-machine-has), and a board's own chip with `temperature_mcu` |
| Switches | also `probe:y_virtual_endstop` for a nozzle that feels what it touches, and `tmc2209_stepper_x:virtual_endstop` (below) |
| `[bltouch]` | both of its pins on the same board |
| `[board_pins]` | other names for pins |

A pin with `hardware_pwm` is switched by the board's own timer, as with Klipper. If the settings have another `canbus_uuid` than a board that
answers, the app says which one that is. If a board has not got a pin or its Klipper cannot do something, it says what.

## Without a switch

With `endstop_pin: tmc2209_stepper_x:virtual_endstop` the driver feels that its motor cannot go on. It is told to do
so before the axis moves, as Klipper does it. The board stops all motors that move that axis by itself, at once: what the
others have of the way that is left would push the head against the frame. So they all have to be on the same board.

`driver_SGTHRS` (`driver_SGT` for some) says how hard it has to be held, and `homing_speed` how fast it goes. Both
are the printer's own, and those of its maker fit.

## How it works

`crates/hs-boards` is all of what is said, without I/O.

- `Wiring` is what is wired to which board, read from the settings by the core with the network.
- `Words` is what a board understands: it has a list of what can be said to it and by which number, which is different in
  every version of Klipper.
- `Program` is made out of both: everything that the board is told at first, and what it calls each thing.
- `Boards` is on the core with the motors, and says it. It neither asks for memory nor gives any back.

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
