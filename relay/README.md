# The relay's firmware

For an ESP32-S31 beside printers that keep their maker's firmware: [`docs/relay.md`](../docs/relay.md)
says what for. **Built, never run on a chip.**

The board is WeAct's ESP32-S31 Core Board, as for the printer's own firmware
([`firmware/README.md`](../firmware/README.md)); its pins are in `src/board.rs`. Nothing has to be
wired but the USB cable to the printer, if that is the way you choose. With an SD card in the
holder files and queue last; without one there are 8 MB for files, and they are gone after a restart.

```sh
rustup target add riscv32imafc-unknown-none-elf
relay/build.sh
espflash flash --monitor --flash-size 16mb --partition-table firmware/partitions/16mb.csv \
  relay/target/riscv32imafc-unknown-none-elf/release/printspool-relay
```

Four printers at most: each takes three connections, and there are twelve. Whether the chip has
the power for four at once was not measured.
