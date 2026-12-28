#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the printer's firmware for the ESP32-S31.
#
# HS_CHECK=1 only checks it, which also works with an older compiler, building
# core from source (rust-src).
set -eu
cd "$(dirname "$0")"
target=riscv32imafc-unknown-none-elf
# The program runs from external RAM, so that writing to flash stops neither
# core (README.md).
export ESP_HAL_CONFIG_CODE_IN_PSRAM=true
# SHA-2 without its rounds written out: 52 kB less, and SHA-256 about a sixth slower. SHA-512 is only
# for certificates.
small='--cfg sha2_backend_soft="compact"'
if [ "${HS_CHECK:-}" = 1 ]; then
  RUSTC_BOOTSTRAP=1 \
  RUSTFLAGS="$small -Zcrate-attr=feature(unsafe_cell_access) -Zcrate-attr=feature(bool_to_result) -Zcrate-attr=feature(drop_guard) -Aunused-features" \
    cargo check --release --ignore-rust-version -Zbuild-std=core,alloc --target "$target"
else
  RUSTFLAGS="$small" cargo build --release --target "$target"
  ls -l "target/$target/release/hs-printer"
  # What is left of internal memory is the stack of the first core.
  size="$(find "$(rustc --print sysroot)" -name llvm-size | head -1)"
  [ -z "$size" ] || "$size" -A "target/$target/release/hs-printer" | grep -E '^\.[a-z0-9_.]+ +[0-9]{4,}'
fi
