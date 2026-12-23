#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Counts the instructions hs-motion takes, under QEMU.
#
#   ./run.sh riscv32imafc-unknown-none-elf   the ESP32-S31 (with an FPU)
#   ./run.sh riscv32imac-unknown-none-elf    the ESP32-C5 (without)
#
# Needs qemu-system-riscv32 and `rustup target add <target>`. Where the target
# cannot be installed, HS_BUILD_STD=1 builds core from source (rust-src).
set -euo pipefail
cd "$(dirname "$0")"
target="${1:?target triple}"
if [ "${HS_BUILD_STD:-}" = 1 ]; then
  RUSTC_BOOTSTRAP=1 cargo build --locked --release --target "$target" -Zbuild-std=core >&2
else
  cargo build --locked --release --target "$target" >&2
fi
# -icount shift=0 makes QEMU count every instruction, which is what the
# guest reads back from the minstret counter.
timeout 600 qemu-system-riscv32 \
  -machine virt -cpu rv32 -m 128M -bios none \
  -display none -monitor none -serial stdio -icount shift=0 \
  -kernel "target/$target/release/hs-motion-bench" | tr -d '\r'
