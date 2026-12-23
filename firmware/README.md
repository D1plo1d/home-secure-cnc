# Printer firmware for the ESP32-S31

A 3D printer that is a Home Secure device, on one chip.

**Built in CI, never run.** Nobody has flashed this, turned a motor with it or
heated anything with it. The pins in `src/board.rs` are placeholders: no such
board exists yet.

```sh
rustup target add riscv32imafc-unknown-none-elf
firmware/build.sh
```

## How it is put together

| Core | Runs | May wait |
|---|---|---|
| 0 | Home Secure: radio, encryption, the app, the queue | yes |
| 1 | The motors, the switches, the heaters, the job (`src/motion.rs`) | never |

- **Pulses.** The display controller's parallel bus sends a byte every
  microsecond from memory, by DMA, without end. Its eight data lines are the
  step and direction pins of four motors. Core 1 keeps 12 ms of bytes ahead, a
  millisecond at a time.
- **Room.** A millisecond of everything on core 1 takes at most about 112,000
  instructions of the chip's 320,000 cycles, counted in an emulator
  (`bench/device`). What the caches cost on a real chip is not in that.
- **Flash.** The program runs from external RAM
  (`ESP_HAL_CONFIG_CODE_IN_PSRAM`), so writing to flash holds up neither core.
  It needs an S31 module with PSRAM.
- **Between the cores** (`src/link.rs`): one command and its answer, one piece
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
and as safe as that, which is the measure for now. The settings in `src/board.rs`
have Klipper's names and units: copy `pid_kp`, `max_temp` and the rest from the
machine's `printer.cfg`. They are an Ender 3 V2's until then.

What the board needs:

- **Two pins to measure against.** The chip's converter reads about half its scale
  for ground, and has no calibration that software can read. So `ground` goes to
  the thermistors' ground, and `half` to the middle of two equal resistors (1 kΩ,
  1%) between their supply and ground. If either is not about where it should be,
  the sensors count as broken and nothing heats.
- **A resistor to ground on each heater's gate**, as on any printer board. While
  the chip starts or restarts, its pins drive nothing.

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
(`docs/shop.md`, "From a model"). It takes about 600 kB, for which the printer
has a partition table of its own with larger app slots (`partitions/8mb.csv`): flash
with that one, not with Home Secure's. `CURA` in `src/board.rs` is Cura's name for the printer
and `HS_PRINTERS` in `.cargo/config.toml` puts its settings in.

## The SD card

For the files in the queue: with a card in, they and the queue are still there
after a restart. Without one they are in 8 MB of external RAM, and gone. Any plain
card holder wired for SPI will do, at 3.3 V:

| Holder | Pin |
|---|---|
| clock | GPIO4 |
| data in (to the card) | GPIO5 |
| data out (from it) | GPIO6 |
| select | GPIO7 |

The card has to be FAT16 or FAT32. Cards up to 32 GB are sold so; larger ones have
to be formatted as FAT32 first. What else is on it stays. Put it in before the
printer is switched on ([more](../docs/shop.md#where-files-are-kept)).

To try first: does it start at all (400 kHz, then 20 MHz), and does a print go on
without a gap while a large file is sent.

## Not there yet

- Each printer has its own queue. One queue over several printers works in the
  simulation, where one device has them all.
- Only the pins say what the board is. Everything about the machine is in
  `src/board.rs`, not in the app.
- It takes updates signed with Home Secure's development key, as every Home
  Secure device does for now.
