#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds target/own-board/can and target/own-board/serial: a printer's own board that is not
# there, on a CAN bus or a serial wire, out of Klipper's own code for boards
# (`tools/klipper/setup.sh`). With a commit, of that Klipper instead, and from elsewhere if that
# is not in Klipper's own:
#   tools/own-board/build.sh <commit> <where to put them> [repository]
# With "prusa" instead of a commit it is told what the one for Prusa's xBuddy is told, and is put
# at target/own-board/prusa.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=$PWD
from=target/klipper
out=${2:-target/own-board}
prusa=
if [ "${1:-}" = prusa ]; then
  prusa=$here/tools/own-board/two-channels.patch
  out=target/own-board/prusa
fi
if [ -n "${1:-}" ] && [ -z "$prusa" ]; then
  from=target/klipper-$1
  if [ ! -d "$from" ]; then
    git init --quiet "$from"
    git -C "$from" fetch --quiet --depth 1 "${3:-https://github.com/Klipper3d/klipper}" "$1"
    git -C "$from" checkout --quiet --detach FETCH_HEAD
  fi
elif [ ! -d "$from" ]; then
  tools/klipper/setup.sh > /dev/null
fi
for way in can serial; do
  to=$here/$out/klipper-$way
  mkdir -p "$to"
  cp -r "$from"/{src,lib,scripts,klippy,Makefile} "$to/"
  cd "$to"
  if [ -n "$prusa" ]; then
    patch --quiet -p1 < "$prusa"
    # What `add.sh` needs of the other one.
    cat > src/generic/puppybus.h <<'HEAD'
#ifndef PUPPYBUS_H
#define PUPPYBUS_H
#include <stdint.h>
#define PUPPYBUS_XFER_MAX 72
struct task_wake;
int puppybus_xfer_start(const uint8_t *tx, uint_fast8_t len, struct task_wake *wake);
int puppybus_xfer_sent(uint32_t *end_time);
uint_fast8_t puppybus_xfer_read(const uint8_t **rx);
void puppybus_xfer_end(void);
#endif
HEAD
  fi
  if [ -f src/generic/puppybus.h ]; then
    rm -f src/puppybus_long.c
    "$here/tools/printers/prusa/xbuddy/add.sh" .
    long="CFLAGS += -DHAS_LONG=1"
  fi
  # Klipper's own simulator has no bus. What it had for a chip stays there and is not built.
  chip=src/simulator
  cp "$here/tools/own-board/board.c" $chip/board.c
  cat > $chip/Makefile <<'MAKE'
dirs-y += src/simulator src/generic lib/fast-hash
CFLAGS += -Ilib/fast-hash
src-y += simulator/board.c generic/crc16_ccitt.c generic/alloc.c generic/timer_irq.c
CFLAGS_klipper.elf += -lm
MAKE
  echo "${long:-}" >> $chip/Makefile
  # What has motors go by currents is for one chip only. That is here as far as it needs it.
  if [ -f src/stm32/phase_exec.c ]; then
    cp "$here/tools/own-board/phase_shim.h" src/stm32/phase_shaper.[ch] $chip/
    sed -e 's|#include "internal.h".*|#include "phase_shim.h"|' -e '/#include "gpio.h"/d' \
      -e '/#include "board\/armcm_boot.h"/d' src/stm32/phase_exec.c > $chip/phase_exec.c
    # Here it all takes twice as much, and the chip has 192 kB.
    sed -i 's/dynmem_pool\[20 \* 1024\]/dynmem_pool[64 * 1024]/' src/generic/alloc.c
    echo "CFLAGS += -DHAS_PHASE=1" >> $chip/Makefile
    echo "src-y += simulator/phase_exec.c simulator/phase_shaper.c" >> $chip/Makefile
  fi
  if [ $way = can ]; then
    echo "src-y += generic/canserial.c generic/canbus.c ../lib/fast-hash/fasthash.c" >> $chip/Makefile
    sed -i '/config SERIAL/,/default y/d' $chip/Kconfig
  else
    echo "src-y += generic/serial_irq.c" >> $chip/Makefile
    # What it says is fetched every millisecond, so it has as much room for that as with USB.
    sed -i 's/transmit_buf\[96\]/transmit_buf[192]/' src/generic/serial_irq.c
  fi
  sed -i 's/default 20000000/default 64000000/' $chip/Kconfig
  # Some have an INDX, or know what to do with one.
  if grep -q HAVE_PUPPYBUS src/Kconfig; then
    sed -i 's/select HAVE_GPIO_SPI/&\n    select HAVE_PUPPYBUS/' $chip/Kconfig
  fi
  # Nor does it speak by two wires.
  sed -i 's/select HAVE_GPIO_SPI/&\n    select HAVE_GPIO_I2C/' $chip/Kconfig
  sed -i '$d' src/generic/gpio.h
  grep -q "struct i2c_config" src/generic/gpio.h \
    || echo "struct i2c_config { uint32_t cfg; };" >> src/generic/gpio.h
  cat >> src/generic/gpio.h <<'HEAD'
struct i2c_config i2c_setup(uint32_t bus, uint32_t rate, uint8_t addr);
int i2c_write(struct i2c_config config, uint8_t write_len, uint8_t *write);
int i2c_read(struct i2c_config config, uint8_t reg_len, uint8_t *reg, uint8_t read_len, uint8_t *read);
#endif
HEAD
  sed -i '/board\/internal.h/d' src/i2c_software.c
  # Klipper of before 2024 has no way to say that nobody is there.
  grep -q I2C_BUS_NACK src/i2ccmds.h || echo "enum { I2C_BUS_SUCCESS, I2C_BUS_NACK };" >> src/i2ccmds.h
  echo CONFIG_MACH_SIMU=y > .config
  make olddefconfig > /dev/null
  make > make.log 2>&1 || { tail -30 make.log; exit 1; }
  cp out/klipper.elf "../$way"
  cd "$here"
done
# And only what a board is on USB, for `crates/hs-usb`.
mkdir -p "$out/usb"
touch "$out/usb/autoconf.h"
for way in "port" "bridge -DBRIDGE"; do
  read -r name how <<< "$way"
  # Older ones did not say how much room there is.
  grep -A2 "command_encode_and_frame(" "$to/src/command.h" | grep -q "bus_size" || how+=" -DNO_MAX"
  # shellcheck disable=SC2086
  cc -O1 -w -DCONFIG_MACH_SIMU=1 $how -I"$out/usb" -I"$to/src" -I"$to/out" \
    -I"$to/out/board-generic" tools/own-board/usb.c -o "$out/usb-$name"
done
