# Home Secure CNC

3D printers and CNC machines on [Home Secure](https://github.com/D1plo1d/home-safe):
one chip, no second computer, no cloud, and nothing but your own browser let in.

- **Motion** planned and stepped on the chip: look-ahead, input shaping, pressure
  advance ([`docs/motion.md`](docs/motion.md)).
- **The machine**: G-code, heaters that stop when something is wrong, homing,
  pauses that come back to the very place ([`docs/machine.md`](docs/machine.md)).
- **The shop**: a queue shared by several machines, whole assemblies, loaded
  materials, and a hand through changing them ([`docs/shop.md`](docs/shop.md)).

**Simulation only so far.** There is firmware for the ESP32-S31
([`firmware/README.md`](firmware/README.md)), and it builds, but nobody has put it
on a chip. It has never driven a motor or a heater. Do not
connect it to a machine you mind breaking, or leave one alone.

## Try it

```sh
git clone https://github.com/D1plo1d/home-secure-cnc && cd home-secure-cnc
./try-it.sh fast
```

This runs a workshop of two printers and a router on your computer. The device
core, the encryption, the app, the queue and the motion are the real ones; the
machines are not there, and are moved by their step pulses alone. Drop in G-code
from your slicer. `/bed` shows what the pulses made.

## What is where

| | |
|---|---|
| `crates/hs-motion` | planning and step pulses |
| `crates/hs-cnc` | one machine |
| `crates/hs-shop` | several, and what they make |
| `web/shop-app` | the app, served by the device |
| `tools/motion-sim`, `tools/shop-sim` | machines that are not there |
| `firmware` | a printer on an ESP32-S31 |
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
modify it under the terms of the [GNU General Public License](LICENSE) as
published by the Free Software Foundation, either version 3 of the License, or
(at your option) any later version. It comes with no warranty.

Whoever ships a machine with this in it, changed or not, owes its owner the
source and the means to install their own version. Home Secure itself is under
the MIT licence and can be used here; code from here cannot be moved there.
