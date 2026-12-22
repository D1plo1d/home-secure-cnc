# Home Secure CNC

Motion for 3D printers and other machines, on the chip that also runs
[Home Secure](https://github.com/D1plo1d/home-safe): no second computer, no
`unsafe`.

- `crates/hs-motion`: look-ahead planning, input shaping, pressure advance, and
  step pulses rendered for a DMA channel. `no_std`, no allocation, no `unsafe`.
- `tools/motion-sim`: a printer that is not there, which reads the step pulses
  off the pins. It is what the tests print on.
- `bench/device`: counts what it costs on the chip's instruction set.
- [`docs/motion.md`](docs/motion.md): the design, and what it owes to Klipper.

**Simulation only so far.** It has never driven a motor. Do not connect it to a
heater, or to a machine you mind breaking.

```sh
cargo test --workspace
cargo run --release -p motion-sim -- part.gcode
```

MIT licence. Please do not contribute code copied or translated from Klipper,
Marlin or other GPL projects.
