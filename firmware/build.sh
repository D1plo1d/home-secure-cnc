#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the printer's firmware for the ESP32-S31.
#
# HS_FEATURES is passed to cargo as it is: HS_FEATURES="--features heaters".
# HS_CHECK=1 only checks it, which also works with an older compiler, building
# core from source (rust-src).
set -eu
cd "$(dirname "$0")"
target=riscv32imafc-unknown-none-elf
# The program runs from external RAM, so that writing to flash stops neither
# core (docs/firmware.md).
export ESP_HAL_CONFIG_CODE_IN_PSRAM=true
if [ "${HS_CHECK:-}" = 1 ]; then
  # shellcheck disable=SC2086 # several words
  RUSTC_BOOTSTRAP=1 \
  RUSTFLAGS="-Zcrate-attr=feature(unsafe_cell_access) -Zcrate-attr=feature(bool_to_result) -Zcrate-attr=feature(drop_guard) -Aunused-features" \
    cargo check --release --ignore-rust-version -Zbuild-std=core,alloc ${HS_FEATURES:-} --target "$target"
else
  # shellcheck disable=SC2086
  cargo build --release ${HS_FEATURES:-} --target "$target"
  ls -l "target/$target/release/hs-printer"
  # What is left of internal memory is the stack of the first core.
  size="$(find "$(rustc --print sysroot)" -name llvm-size | head -1)"
  [ -z "$size" ] || "$size" -A "target/$target/release/hs-printer" | grep -E '^\.[a-z0-9_.]+ +[0-9]{4,}'
fi
