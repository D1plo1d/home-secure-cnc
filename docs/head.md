# A print head on a CAN bus

Many printers have a small board on the print head, with one cable of four wires to it: two for power,
and two that are a CAN bus. The extruder's motor, the nozzle's heater and sensor, the fans, and often the probe
and a switch are wired to that board. BTT's EBB36 and EBB42, Fly's SHT36 and Mellow's are such, and some printers
come with one.

**Such a board stays as it is.** It has Klipper on it, and this chip says to it what Klipper on a Raspberry Pi
would. The motors of X, Y and Z stay on this chip.

**Tried in simulation only**, though with Klipper's real code for boards at the other end. No bus has been
wired to this chip yet.

## Wiring

| What | Where |
|---|---|
| A CAN transceiver for 3.3 V, such as an SN65HVD230 | its TXD on GPIO12, its RXD on GPIO13 |
| CANH and CANL | to those of the head's board |
| 120 Ω between CANH and CANL | at both ends. Most head boards have it as a jumper, and most small transceiver boards have it soldered on |
| Ground | of this chip's board, the head's board and the power supply together |

GPIO12 and 13 are what drives the extruder's motor on a printer without such a head. The pins for a nozzle's heater,
its sensor and fans stay free then.

The head's board needs a Klipper for CAN on it, as for any printer with Klipper
([how](https://www.klipper3d.org/CANBUS.html)). How fast its bus is does not have to be said: 1,000,000, 500,000
and 250,000 bits a second are tried one after another.

## Settings

Those of Klipper, and a `printer.cfg` that has them can be pasted in. Pins with the name of an `[mcu]` that has a
`canbus_uuid` are the head's and are used as they are. All others are this chip's, and what they are called does not
count ([`setup.md`](setup.md#the-settings)).

```ini
[mcu EBB]
canbus_uuid: ef8cf24c2b30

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

| What | |
|---|---|
| `[extruder]` | its motor has to be on the head; heater and sensor both or neither |
| `[tmc2209 extruder]`, `[tmc2208 extruder]` | `uart_pin`, `tx_pin`, `uart_address`, `run_current`, `hold_current`, `sense_resistor`, `interpolate`, `stealthchop_threshold` |
| `[fan]`, `[heater_fan]` | one pin, or two as a `[multi_pin]` |
| `[stepper_x]`, `_y`, `_z` | `endstop_pin`, also `probe:y_virtual_endstop` for a nozzle that feels what it touches |
| `[probe]`, `[smart_effector]` | `pin` |
| `[filament_switch_sensor]`, `[filament_motion_sensor]` | `switch_pin` |

If the settings have another `canbus_uuid` than the board that answers, the app says which one that is.

What it cannot do is said: lights, more fans and sensors on the head's board (those that
[not every machine has](machine.md#what-not-every-machine-has) go to pins of this chip's board, and the app leaves out what is
wired to the head), a BLTouch on the head, drivers that are told over SPI (TMC2130, 5160, 2240), a second
board on the bus, a head that is connected by USB, and a head without the extruder's motor.

## How it works

`crates/hs-boards` is all of what is said, without I/O. `Head` is on the core with the motors and takes no memory.
`Words` is made on the other core, once for each time that the board starts: a board has a list of
what can be said to it and by which number, which is different in every version of Klipper.

- **Clocks.** The board has its own, and it does not run quite as fast as ours. How the two go together is made
  out from questions and answers all the time, the way Klipper does.
- **Steps.** The renderer makes the extruder's steps with everyone else's. They are not sent as pulses but
  read out again and put as Klipper does: so many steps, from then on, each so much after the one before. They
  arrive 12 ms before their time, 2 to 4 ms' worth together. Each is within 25 µs of where it should be.
- **Homing.** The board looks at a switch four times a millisecond, and says when it changed by its own clock. So it does not
  matter how long that takes to arrive to know where the switch was. The axis goes on for that long.
- **Whatever gets lost** on the bus is said again, as with Klipper. If that takes too long for steps to be in time,
  everything stops.

## What stops it

As with everything else ([`machine.md`](machine.md#what-stops-the-machine)), and:

| What | How it is noticed |
|---|---|
| The board does not answer | for 0.5 s, or for 50 ms while an axis looks for a switch that is on it |
| Something would come too late | steps or heat that could not be said in time |
| The board stopped by itself | it says so |
| The driver has lost its power, or does not answer | it is asked every time after starting, and its answer is checked |
| The sensor is off | the board itself sees that it is out of range and stops |

**The heater goes off by itself** if the board hears nothing for 3 seconds, as with Klipper. That works also when
the cable is cut or this chip hangs.

## How it is tested

`tools/head-board/build.sh` builds Klipper's own code for boards for this computer, with a chip and a CAN bus that are not there.
`tools/motion-sim/tests/head.rs` runs that beside the simulated machine, with a clock that is 37 parts in a million off,
and measures what its pins do. CI does so with Klipper v0.12.0 (2023), v0.13.0 (2025) and that of December 2026.

| | |
|---|---|
| The filament in a print, beside the same with a motor on this chip | within 0.01 mm |
| Homing with the switches on the head, beside those on this chip | X, Y within 0.02 mm, Z within 0.003 mm |
| Slower buses, of 500,000 and 250,000 bits a second | print the same |
| Frames that get lost | the print is right, or it stops and says why |
| The cable comes off | off within 0.7 s, or 0.09 s while it looks for a switch |

`tools/shop-sim/head.mjs` sets one up in Chrome from a `printer.cfg`, prints, and pulls the cable. To try it
by hand, run `tools/head-board/build.sh` before `./try-it.sh fast`, and paste settings with `canbus_uuid: ef8cf24c2b30`
and the pins in that script.

It takes some 30,000 instructions of the 320,000 cycles in a millisecond on average and 62,000 at most, at 35 mm of filament
a second, by the same reckoning as in [`motion.md`](motion.md#what-it-costs).

## To try first on a real one

1. Only the head's board and the transceiver, no heater: does the app find it, and is the bus as fast as it should be?
2. The nozzle's temperature: does it read the room?
3. The filament's motor, 10 mm, with no filament.
4. Pull the cable while the motor turns.
