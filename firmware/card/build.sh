#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the small program that fills a printer's SD card (flash-it.sh runs it).
#
# HS_CHECK=1 only checks it, as with the printer's firmware.
set -eu
cd "$(dirname "$0")"
target=riscv32imafc-unknown-none-elf
if [ "${HS_CHECK:-}" = 1 ]; then
  RUSTC_BOOTSTRAP=1 \
  RUSTFLAGS="-Zcrate-attr=feature(unsafe_cell_access) -Zcrate-attr=feature(bool_to_result) -Zcrate-attr=feature(drop_guard) -Aunused-features" \
    cargo check --release --ignore-rust-version -Zbuild-std=core,alloc --target "$target"
else
  cargo build --release --target "$target"
fi
