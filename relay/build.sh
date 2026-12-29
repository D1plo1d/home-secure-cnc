#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the relay's firmware for the ESP32-S31.
#
# HS_BUILD_STD=1 builds core from source (rust-src), where the chip's target cannot be
# installed.
set -eu
cd "$(dirname "$0")"
target=riscv32imafc-unknown-none-elf
# As in the printer's firmware: 52 kB less.
export RUSTFLAGS='--cfg sha2_backend_soft="compact"'
if [ "${HS_BUILD_STD:-}" = 1 ]; then
  RUSTC_BOOTSTRAP=1 cargo build --release --locked -Zbuild-std=core,alloc --target "$target"
else
  cargo build --release --locked --target "$target"
fi
ls -l "target/$target/release/printspool-relay"
