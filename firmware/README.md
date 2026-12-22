# Printer firmware for the ESP32-S31

A 3D printer that is a Home Secure device, on one chip.

**Built in CI, never run.** Nobody has flashed this, turned a motor with it or
heated anything with it. The pins in `src/board.rs` are placeholders: no such
board exists yet.

```sh
rustup target add riscv32imafc-unknown-none-elf
firmware/build.sh                                  # heaters left out
HS_FEATURES="--features heaters" firmware/build.sh # read below first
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
| a temperature reads wrong, does not rise, or falls away | heaters off, motors stop, the app says why |
| core 1 is held up and the pulses run dry | everything off, the chip restarts |
| core 1 hangs for half a second | the watchdog restarts the chip |
| core 0 does not look in for 10 seconds | the watchdog restarts the chip |

A restart turns every pin into an input. That only turns a heater off if its gate
has a resistor to ground.

## Before you turn the heaters on

Software is not enough to make a heater safe. All of these come first:

1. A resistor to ground on the gate of every heater, and a check with a meter
   that it is off while the chip starts, restarts and is being flashed.
2. A thermal fuse on the nozzle and on the bed, in series with the heater, rated
   for more than you print at and less than what is around it can stand.
3. A fuse or a current limit on the supply.
4. The pins, the thermistors and the most each heater may reach, in
   `src/board.rs`, checked against the machine. Read both temperatures in the
   app at room temperature first.
5. The tests below, without heaters.
6. A person beside it, with the plug in reach, whenever it is hot, until it has
   earned more.

## The first time, in order

1. A bare board with nothing connected: set it up, open the app.
2. A logic analyser on the eight pulse pins: home by closing the switches by
   hand, and compare a job with what `tools/motion-sim` makes of it.
3. The same with two people downloading and an update going in: no gaps.
4. Motors with the belts off. Then with them on, and a hand on the plug.
5. Only then heaters.

## Not there yet

- Files are kept in external RAM, so they and the queue are gone after a
  restart; what is loaded is remembered. They belong on the SD card
  (`docs/shop.md`).
- Each printer has its own queue. One queue over several printers works in the
  simulation, where one device has them all.
- Only the pins say what the board is. Everything about the machine is in
  `src/board.rs`, not in the app.
- It takes updates signed with Home Secure's development key, as every Home
  Secure device does for now.
