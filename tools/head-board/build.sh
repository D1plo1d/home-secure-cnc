#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds target/head-board/board: a print head's board that is not there, out of Klipper's own
# code for boards (`tools/klipper/setup.sh`). With a commit, of that Klipper instead:
#   tools/head-board/build.sh <commit> <where to put it>
set -euo pipefail
cd "$(dirname "$0")/../.."
here=$PWD
from=target/klipper
out=${2:-target/head-board}
if [ -n "${1:-}" ]; then
  from=target/klipper-$1
  if [ ! -d "$from" ]; then
    git init --quiet "$from"
    git -C "$from" fetch --quiet --depth 1 https://github.com/Klipper3d/klipper "$1"
    git -C "$from" checkout --quiet --detach FETCH_HEAD
  fi
elif [ ! -d "$from" ]; then
  tools/klipper/setup.sh > /dev/null
fi
mkdir -p "$out/klipper"
cp -r "$from"/{src,lib,scripts,klippy,Makefile} "$out/klipper/"
cd "$out/klipper"
# Klipper's own simulator has no bus. What it had for a chip stays there and is not built.
chip=src/simulator
cp "$here/tools/head-board/board.c" $chip/board.c
cat > $chip/Makefile <<'MAKE'
dirs-y += src/simulator src/generic lib/fast-hash
CFLAGS += -Ilib/fast-hash
src-y += simulator/board.c generic/crc16_ccitt.c generic/alloc.c generic/timer_irq.c
src-y += generic/canserial.c generic/canbus.c ../lib/fast-hash/fasthash.c
MAKE
sed -i 's/default 20000000/default 64000000/; /config SERIAL/,/default y/d' $chip/Kconfig
echo CONFIG_MACH_SIMU=y > .config
make olddefconfig > /dev/null
make > make.log 2>&1 || { tail -30 make.log; exit 1; }
cp out/klipper.elf ../board
