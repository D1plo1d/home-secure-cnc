# Home Secure CNC

3D printers, CNC machines, laser cutters and pick and place machines on [Home Secure](https://github.com/D1plo1d/home-safe):
one chip, no second computer, no cloud, and nothing but your own browser let in.

- **Motion** planned and stepped on the chip: look-ahead, input shaping, pressure
  advance ([`docs/motion.md`](docs/motion.md)).
- **The machine**: a motor for each axis, CoreXY, deltas, belts and all else that Klipper moves; G-code, heaters
  that stop when something is wrong, homing with switches or a probe or by a push to the corner, uneven beds,
  pauses that come back to the very place, and prints that go on after a power cut once you
  have had a look ([`docs/machine.md`](docs/machine.md)).
- **Klipper's G-code**: its commands and the macros of a `printer.cfg`, compared with Klipper itself
  step by step ([`docs/macros.md`](docs/macros.md)).
- **Laser cutters**, diode or CO₂, with lid sensors: G-code from LightBurn, or a drawing (SVG, DXF) from the app itself. The beam is
  made in the same pulses as the steps, and there is none without a move
  ([`docs/laser.md`](docs/laser.md), which begins with what it does not keep you safe from).
- **Mills and routers**: G-code from your CAM program, or a model (STL, OBJ, 3MF, STEP) or a drawing (SVG, DXF)
  that the app turns into it, with your tools and a picture of what comes out
  ([`docs/mill.md`](docs/mill.md)).
- **Circuit boards**: the Gerber files of KiCad and others become G-code for a mill, one side or both, and
  a machine with a needle on a vacuum puts the parts on, out of their tapes, as the RetroPopulator did.
  With cameras it finds boards, tapes and a second side by itself, and puts every part straight
  ([`docs/board.md`](docs/board.md)).
- **Several tools on one machine**: a print head, a laser and a spindle in any combination, one at a
  time. Print a plate, then engrave it where it lies
  ([how](docs/laser.md#beside-a-print-head-or-a-spindle)).
- **The shop**: one queue for several machines, also when each has a chip of its own, whole assemblies, loaded
  materials, and a hand through changing them. Files and queue are on an SD card
  ([`docs/shop.md`](docs/shop.md)).
- **A small touch screen** on the printer itself, if you like: how it stands, pause, stop,
  and a hand through changing filament ([`docs/screen.md`](docs/screen.md)).
- A camera, a USB webcam or one of Home Secure's own: the print live in the app, and a time
  lapse of every one, which other printers of the group keep copies of ([`docs/camera.md`](docs/camera.md)).
- **The boards that a printer has already**, over a CAN bus, serial wires or USB: they keep the Klipper that they have
  and everything that is wired to them ([`docs/boards.md`](docs/boards.md)).
- **Printers that keep their maker's firmware**: a chip beside a Snapmaker U1, a Bambu Lab, a Prusa
  CORE One (also with INDX) or anything with Moonraker gives it your queue and app. On a U1's USB socket it is the only thing that the printer
  is connected to ([`docs/relay.md`](docs/relay.md)).
- **Setting up a printer** from the app: pick the model out of 617, or paste its
  Klipper `printer.cfg`, then try each motor and switch
  ([`docs/setup.md`](docs/setup.md)).
- **Slicing in the app**: drop in a model, look at the layers, print it. The slicer
  is Cura, running in your browser, and comes from the printer's SD card, or once from GitHub. Each printer
  has a slicing profile, and a model is sliced for every one that could make it.
  The slicer is updated apart from the firmware, and another one can take its place
  ([`docs/slicer.md`](docs/slicer.md)).
- **Assemblies**: open one file with all the parts of a thing, what they are made of and how they go
  together. Every part goes to the printers that have its material on, to the laser or to the mill, each print
  says which of several copies it belongs to, and the building instructions are drawn from the models
  ([`docs/assembly.md`](docs/assembly.md)). Try [`examples/pen-box.assembly`](examples/pen-box.assembly)
  or [`examples/pen-tray.assembly`](examples/pen-tray.assembly).
- **Printers of different age work together**: what they say to each other and to the app
  is protocol buffers, by rules that CI checks ([`docs/wire.md`](docs/wire.md)).

**Simulation only so far.** There is firmware for the ESP32-S31
([`firmware/README.md`](firmware/README.md)), and it builds, but nobody has put it
on a chip. It has never driven a motor, a heater or a laser. Do not
connect it to a machine you mind breaking, or leave one alone.

## Try it

```sh
git clone https://github.com/D1plo1d/home-secure-cnc && cd home-secure-cnc
./try-it.sh fast
```

This runs a printer on your computer, for you to set up as any model. The device
core, the encryption, the app, the queue and the motion are the real ones; the
machine is not there, and is moved by its step pulses alone. Drop in a model
(STL, OBJ, 3MF or STEP), an assembly, or G-code. `/bed` shows what the pulses made, and `/screen` is
the printer's own touch screen.

`./try-it.sh fast workshop` is two printers, a router and a laser on one device, which a
computer has the power for and the printer's chip has not. `./try-it.sh fast both` is one laser
cutter with a print head on it.

`./try-it.sh fast second` in another terminal is another printer with a device of its
own: set it up as well, and have the two share a queue.

`./try-it.sh fast phone` draws a QR code to scan, and the printer is then set up
and used from your phone. The phone plays music that the computer has to hear, so
it needs a microphone, and both have to be on the same network.

## Put it on a board

```sh
./flash-it.sh
```

With an ESP32-S31 board on the USB cable, this flashes the firmware and fills the SD card in it with the slicers and the
lists of printers and filaments ([more](firmware/README.md#flashing)). Nobody has tried that on a real board yet either.

## What is where

| | |
|---|---|
| `crates/hs-motion` | planning and step pulses |
| `crates/hs-cnc` | one machine |
| `crates/hs-boards` | what is said to boards that a printer has of its own |
| `crates/hs-shake` | which input shaper suits a head, from what an accelerometer on it says |
| `crates/hs-shop` | several, and what they make |
| `crates/hs-screen` | what is on the printer's own screen |
| `web/shop-app` | the app, served by the device |
| `crates/hs-macro` | Klipper's macros |
| `web/slicer`, `crates/hs-slicer` | from a model to G-code, in the app |
| `web/cutter`, `crates/hs-cut` | from a drawing to G-code for a laser, in the app |
| `web/mill`, `crates/hs-mill` | from a model or a drawing to G-code for a mill, in the app |
| `web/board`, `crates/hs-board` | from Gerber files and lists of parts to G-code for a mill and for a needle, in the app |
| `web/step` | reads STEP files, in the app |
| `flash-it.sh`, `crates/hs-cardfill`, `firmware/card` | puts the firmware on a board, and all of these on its SD card |
| `tools/assembly`, `examples` | packing an assembly, and one to try |
| `tools/motion-sim`, `tools/shop-sim` | machines that are not there |
| `tools/drawings`, `tools/board`, `tools/step` | compares how DXF and Gerber files are read, and makes STEP files for the tests |
| `tools/klipper` | compares every step with those of Klipper |
| `tools/own-board` | a printer's own boards that are not there, with Klipper's own code on them |
| `web/printers`, `web/filament` | Klipper's settings for known printers, and what is on a spool by its barcode |
| `firmware` | a printer on an ESP32-S31 |
| `relay`, `crates/hs-relay` | beside printers that keep their own firmware |
| `tools/printers` | what listens in those, to try it with |
| `bench/device` | what motion costs on the chip |
| `home-safe` | Home Secure, as a submodule |

The crates have no `unsafe` and no I/O of their own.

```sh
cargo test --workspace
node tools/shop-sim/test.mjs home-safe/web/bootstrap/dist tools/shop-sim/target/release/shop-sim
```

## Licence

Copyright (C) 2026 Rob Gilson and contributors.

This is free software, and is meant to stay so: you can redistribute it and/or
modify it under the terms of the [GNU Affero General Public License](LICENSE) as
published by the Free Software Foundation, either version 3 of the License, or
(at your option) any later version. It comes with no warranty.

Whoever uses the app over a network has to be offered the source of the version
they use. The app says where that is, at the bottom of its first page. If you
change this and let others use it, set `HS_SOURCE` to where yours is when you
build it.

Some parts keep the licences they came with, and may be combined with the rest:

- `crates/hs-shake` and some files of `crates/hs-boards`, `crates/hs-cnc`, `crates/hs-macro` and
  `crates/hs-motion` follow Klipper's code and are under
  version 3 alone of the [GNU General Public License](LICENSE-GPL-3.0): each says so at its top.
- The slicer in `web/slicer/cura` is a port of UltiMaker Cura, under the AGPL 3
  and the LGPL 3 ([details](web/slicer/cura/SOURCE.md)).
- What reads STEP files is Open CASCADE, by way of occt-import-js, under the LGPL 2.1
  ([details](web/step/SOURCE.md)).
- The lists are other people's work: `web/printers/klipper.json` has settings from
  Klipper's examples and from Marlin's (both GPL 3), and `web/filament` has filaments from two databases
  under the MIT licence ([details](web/filament/LICENSES.md)).

Whoever ships a machine with this in it, changed or not, owes its owner the
source and the means to install their own version. Home Secure itself is under
the MIT licence and can be used here; code from here cannot be moved there.
