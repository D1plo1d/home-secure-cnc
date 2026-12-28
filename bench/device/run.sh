#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Counts the instructions hs-motion takes, under QEMU.
#
#   ./run.sh riscv32imafc-unknown-none-elf   the ESP32-S31 (with an FPU)
#   ./run.sh riscv32imac-unknown-none-elf    the ESP32-C5 (without)
#
# HS_S31=1 estimates cycles too, for an ESP32-S31 that runs from external RAM beside a core
# that does nothing, one that has just used all of the cache for data, and one worse than can
# be (s31.c). It needs gcc, glib's headers, and the network once, for a header of QEMU's.
#
# Needs qemu-system-riscv32 and `rustup target add <target>`. Where the target
# cannot be installed, HS_BUILD_STD=1 builds core from source (rust-src).
set -euo pipefail
cd "$(dirname "$0")"
target="${1:?target triple}"
if [ "${HS_BUILD_STD:-}" = 1 ]; then
  RUSTC_BOOTSTRAP=1 cargo build --locked --release --target "$target" -Zbuild-std=core,alloc >&2
else
  cargo build --locked --release --target "$target" >&2
fi
# -icount shift=0 makes QEMU count every instruction, which is what the
# guest reads back from the minstret counter.
timeout 600 qemu-system-riscv32 \
  -machine virt -cpu rv32 -m 128M -bios none \
  -display none -monitor none -serial stdio -icount shift=0 \
  -kernel "target/$target/release/hs-motion-bench" | tr -d '\r'
[ "${HS_S31:-}" = 1 ] || exit 0

out="target/s31"
mkdir -p "$out"
version="$(qemu-system-riscv32 --version | sed -n 's/.*version \([0-9.]*\).*/\1/p')"
[ -s "$out/qemu-plugin.h" ] || curl -fsS -o "$out/qemu-plugin.h" \
  "https://raw.githubusercontent.com/qemu/qemu/v$version/include/qemu/qemu-plugin.h"
# shellcheck disable=SC2046
gcc -O2 -shared -fPIC -I "$out" $(pkg-config --cflags glib-2.0) s31.c -o "$out/s31.so"
# Data in memory begins where the constants end.
end="0x$(readelf -SW "target/$target/release/hs-motion-bench" | awk '$2 == ".bss" || $3 == ".bss" { print ($2 == ".bss") ? $4 : $5 }')"
for how in miss=100,near=12,other=0 miss=300,near=24,other=1 miss=500,near=40,other=2; do
  echo "$how"
  timeout 600 qemu-system-riscv32 \
    -machine virt -cpu rv32 -m 128M -bios none \
    -display none -monitor none -serial null -icount shift=0 \
    -plugin "$out/s31.so,end=$end,$how" -d plugin -D "$out/out.txt" \
    -kernel "target/$target/release/hs-motion-bench"
  cat "$out/out.txt"
done
