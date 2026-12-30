# Printer firmware for the ESP32-S31

A 3D printer that is a Home Secure device, on one chip.

**Built in CI, never run.** Nobody has flashed this, turned a motor with it or
heated anything with it. The pins in `src/board.rs` are those of WeAct's ESP32-S31 Core Board
([below](#what-goes-where)), and nobody has wired one up.

## Flashing

Connect the board by USB (on WeAct's over USB@FS), with an SD card in its holder, and

```sh
./flash-it.sh
```

That builds the firmware, fills the card with the [slicers and lists](../docs/slicer.md#which-slicer-a-printer-has)
that are in this repository, and flashes the firmware. The first time it gets what it needs to
build from the internet; after that, or after `./flash-it.sh --build`, it needs none, and neither does the
printer. A printer that is set up already stays so. `./flash-it.sh --help` has the rest: several boards, no
card, or a card that is in the computer.

How the card gets filled: all of the files are 3.7 MB, more than the firmware's place has room for beside
it. So a small program (`firmware/card`) is flashed first, with the files behind it from 0x110000 on, where the two
places for firmware are. It copies them to the card, reads them back, and says so over the cable. The firmware is then flashed over both.
What is behind those, the printer's own data, is not touched. The work is done by `crates/hs-cardfill`, which is tested
with cards made on a computer, and the script by `tools/flash-test.sh`, with a board that is not there.

To try first: does the small program find the card, and how long does it take for all of it.

To only build: `rustup target add riscv32imafc-unknown-none-elf`, and `firmware/build.sh`.

## How it is put together

| Core | Runs | May wait |
|---|---|---|
| 0 | Home Secure: radio, encryption, the app, the queue, the screen | yes |
| 1 | The motors, the switches, the heaters, the job (`src/motion.rs`) | never |

- **Pulses.** The display controller's parallel bus sends a byte every
  microsecond from memory, by DMA, without end. Its eight data lines are the
  step and direction pins of four motors, or of fewer if the printer
  [keeps boards of its own](../docs/boards.md). A further motor gets the same line
  on two pins more, for as long as it goes with it. Core 1 keeps 12 ms of bytes ahead, a
  millisecond at a time.
- **Room.** A millisecond of everything on core 1 takes about 70% of the chip's 320,000
  cycles for the worst job there is, by an emulator with a model of the caches
  ([`docs/motion.md`](../docs/motion.md#in-cycles-beside-a-core-that-streams-video)).
- **Flash.** The program runs from external RAM
  (`ESP_HAL_CONFIG_CODE_IN_PSRAM`), so writing to flash holds up neither core.
  It needs an S31 module with PSRAM.
- **Stacks.** Core 1 has 64 kB, and what is large (the plan, what the filters remember) is in a
  `static` that is lent to it. `check-stack.py` adds up from the machine code how deep either core can
  get, and CI fails if that is too deep.
- **Between the cores** (`src/link.rs`): one command and its answer, the next 256 kB
  of the job, how things stand. Each side holds the lock for one short copy.
- **No `unsafe`** in this repository. It is in the chip's libraries.

## What stops it

| If | Then |
|---|---|
| a temperature is out of range, does not rise, or falls away | heaters off, motors stop, the app says why |
| core 1 is held up and the pulses run dry | everything off, the chip restarts |
| core 1 hangs for half a second | the watchdog restarts the chip |
| core 0 does not look in for 5 seconds | the watchdog restarts the chip |

## Heaters

They are controlled and checked as Klipper does ([`docs/machine.md`](../docs/machine.md)),
and as safe as that, which is the measure for now. The app asks which
printer it is and has the settings of many; a `printer.cfg` can be pasted in
([`docs/setup.md`](../docs/setup.md)). Until then nothing moves or heats.

What the board needs:

- **Two pins to measure against.** The chip's converter reads about half its scale
  for ground, and has no calibration that software can read. So `ground` goes to
  the thermistors' ground, and `half` to the middle of two equal resistors (1 kΩ,
  1%) between their supply and ground. If either is not about where it should be,
  the sensors count as broken and nothing heats.
- **4.7 kΩ from each thermistor's pin to the supply**, as most printer boards have.
  Another value reads wrong temperatures.
- **Motor drivers with a step and a direction pin.** How many microsteps they are
  set to is asked for in the app.
- **Transistors for what else is switched**, and a resistor to ground on each of their gates.
- **A resistor to ground on each heater's gate**, as on any printer board. While
  the chip starts or restarts, its pins drive nothing.

## What goes where

For [WeAct's ESP32-S31 Core Board](https://github.com/WeActStudio/WeActStudio.ESP32S31-A)
(ESP32S31-A), with 16 MB of flash and 16 MB of external RAM. For another board with this chip
change `src/board.rs`, whose beginning says which pins to leave alone, and `src/holder.rs` for its SD card.

**Its pins are 3.3 V and drive signals only.** Motors need drivers, and heaters and fans need
transistors.

| Pin | To |
|---|---|
| GPIO14, 15 | X: step, direction. Or a serial wire to a board of the printer's own |
| GPIO16, 17 | Y: step, direction. Or another such wire |
| GPIO18, 19 | Z: step, direction |
| GPIO12, 13 | Extruder: step, direction. With [boards on a CAN bus](../docs/boards.md#wiring): TXD and RXD of its transceiver |
| GPIO11 | All drivers' enable, low for on |
| GPIO4, 5, 6 | Switches of X, Y and Z, closed to ground |
| GPIO7 | The filament's switch or wheel |
| GPIO8, 9 | A probe, and a BLTouch's control wire |
| GPIO40, 39 | Gates of the nozzle's and the bed's heater, each with a resistor to ground |
| GPIO38, 35 | Gates of the part's fan and the nozzle's own, each with a resistor to ground |
| GPIO50, 51 | Thermistors of the nozzle and the bed |
| GPIO52, 53 | What they are measured against: ground, and half their supply |
| GPIO44, 45, 46 | Status light: red, green, blue |
| GPIO10 | A plain switch, such as a light over the bed |
| GPIO42 | Lights in a chain; the board's own is the first |
| GPIO1, 49, 54 to 57 | [A laser](../docs/laser.md#wiring-it) |
| GPIO0, 2, 3, 37, 47, 48, 58, 59 | [A screen](../docs/screen.md#which-one) |
| On the board | The holder for an SD card (GPIO20 to 25), and KEY (GPIO43) as the button |

GPIO58 and 59 are on the small header for a serial adapter, as TX0 and RX0. Flash the board over
its USB@FS port. Its other one, USB@HS, is where a webcam goes, or
[a board of the printer's own](../docs/boards.md#wiring); it gives out no 5 V, which the
webcam needs from elsewhere.

Without a laser, a probe or a switch for the filament their pins can do something else, which
`printer.cfg` says: more fans, lights, a chamber heater ([`docs/setup.md`](../docs/setup.md#pins)).

Leave GPIO36 alone: the chip looks at it when it starts, and with something holding it low the
board might not start.

## The first time, in order

1. A bare board with nothing connected: set it up, open the app.
2. The thermistors: both should read the room.
3. A logic analyser on the eight pulse pins: home by closing the switches by
   hand, and compare a job with what `tools/motion-sim` makes of it.
4. The same with two people downloading and an update going in: no gaps.
5. Motors, with the belts off. Then heaters, watching that the temperature in the
   app is that of the nozzle.

## The slicer

The app slices models in the browser, and gets the slicer from here
([`docs/slicer.md`](../docs/slicer.md)). It is not in the image, and neither are the lists of
printers and filaments: they are on the SD card, or without one each browser gets them from GitHub and keeps them. It
is updated on its own, from the printer's menu. `HS_RELEASE_KEY` is the key that it has
to be signed with, as for the firmware.

The printer has a partition table of its own for 16 MB of flash, with app slots of 7 MB
(`partitions/16mb.csv`): `flash-it.sh` flashes with that one, and Home Secure's will not do.

## The SD card

For the files in the queue: with a card in, they and the queue are still there
after a restart, and a print can go on after a power cut
([how](../docs/shop.md#a-print-that-was-cut-short)). Without one they are in 8 MB of external RAM, and gone. WeAct's
board has a holder. On another, any plain one wired for SPI will do, at 3.3 V:

| Holder | Pin |
|---|---|
| clock | GPIO24 |
| data in (to the card), CMD | GPIO25 |
| data out (from it), DAT0 | GPIO20 |
| select, DAT3 | GPIO23 |

The card has to be FAT16 or FAT32. Cards up to 32 GB are sold so; larger ones have
to be formatted as FAT32 first. What else is on it stays. Put it in before the
printer is switched on ([more](../docs/shop.md#where-files-are-kept)).

To try first: does it start at all (400 kHz, then 20 MHz), does a print go on
without a gap while a large file is sent, and does it still know where a print is after the
plug was pulled ten times: some cards need a moment longer than they say. And how long it takes
from the plug until a hot nozzle goes off the print.

## A webcam

On the chip's high-speed USB pins, which the module brings out and which are not those of
the serial port, with 5 V of its own. Without one nothing is different. Which one, and what
it takes: [`docs/camera.md`](../docs/camera.md).

To try first: does the app show it; and with somebody watching during a print, does the printer
say in the app that it could not keep up
([more](../docs/camera.md#what-to-look-at-on-a-real-board)).

## A probe

What feels the bed goes on GPIO8, with the chip's own resistor to 3.3 V, whether or
not Z has a switch as well. Many probes put out more than 3.3 V: those need two
resistors in between. A BLTouch's control wire goes on GPIO9: a pulse of 650 µs has
it put its pin out, and one of 1,475 µs take it in, as Klipper does.

To try first, far above the bed: does the pin go out and in when it homes, and does
touching it with a finger stop Z.

## A switch for the filament

One that is pressed while there is filament goes on GPIO7, to ground. The setup asks
whether there is one, and has it tried with a piece of filament; "Wrong way round" is for
one that opens instead. Without one leave the pin alone.

A sensor whose wheel is turned by the filament goes on the same pin: its signal has to
go between ground and 3.3 V, or be open. Which way round does not matter. One with both a
switch and a wheel uses its wheel.

To try first: with a short piece of filament, does the print stop before the end is
in the wheels, and does the unloading push it back out.

## A laser

A laser has pins of its own, so a print head can be on the same machine. Its two are GPIO49, how
much light there is, and GPIO1, without which there is none. The first is connected to the pulses
only while it is the laser that works; otherwise the extruder's is. Which goes where, and what has to be so before one is
connected: [`docs/laser.md`](../docs/laser.md#wiring-it).

## A screen

A small touch screen is optional: an ILI9341 with an FT6336. Which one, how it is wired and what to try first:
[`docs/screen.md`](../docs/screen.md).

## Not there yet

- The board drives one machine. Its pins are in `src/board.rs`, everything else
  about the machine is set up in the app.
- It takes updates signed with Home Secure's development key, as every Home
  Secure device does for now.
