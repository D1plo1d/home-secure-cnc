#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Makes the firmware for the main board (xBuddy) of a Prusa CORE One that PrintSpool drives, as the file that Prusa's
# bootloader takes from a USB stick: docs/prusa.md, "The main board".
#
#   tools/printers/prusa/xbuddy/make.sh one|one-indx|l|l-indx [where to put it]
#
# It is https://github.com/hyiger/coreone-indx-klipper (GPLv3) at the commit that everything here was tried with, and
# puppybus_long.c. Wants git, make, python3 with `ecdsa`, and arm-none-eabi-gcc. With another one of these than the 14.2.1 that
# its author has tried, say so: WANT_GCC=13.2.1.
#
# NOBODY HAS PUT WHAT COMES OF THIS ON A PRINTER YET.
set -euo pipefail
from=https://github.com/hyiger/coreone-indx-klipper
commit=44d8f69fd87a1b4a703597bbd5113666ba4d93fb
here=$(cd "$(dirname "$0")" && pwd)
# What Prusa's bootloader wants to read in the file: PRINTER_TYPE and PRINTER_VERSION in Prusa's CMakeLists.txt.
case "${1:-}" in
  one) type=7 version=1 variant=coexist made=klipper.bin ;;
  one-indx) type=7 version=10 variant=indx made=klipper-indx.bin ;;
  l) type=8 version=1 variant=coexist made=klipper.bin ;;
  l-indx) type=8 version=10 variant=indx made=klipper-indx.bin ;;
  *) sed -n '3,14p' "$0"; exit 2 ;;
esac
out=$(realpath "${2:-.}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git init --quiet "$work"
# KLIPPER: a checkout that is there already.
git -C "$work" fetch --quiet --depth 1 "${KLIPPER:-$from}" "$commit"
git -C "$work" checkout --quiet --detach FETCH_HEAD
"$here/add.sh" "$work"
"$work/coreone/build.sh" "$variant"
# What PrintSpool looks for on the board.
for word in puppybus_txrx puppybus_long PUPPYBUS_TXRX_MAX; do
  grep -q "$word" "$work/out/klipper.dict" || { echo "It has no $word"; exit 1; }
done
python3 "$work/utils/pack_fw.py" "$work/coreone/out/$made" --version 1.0.0+1 \
  --printer-type "$type" --printer-version "$version" --printer-subversion 0 --no-sign
mkdir -p "$out"
cp "$work/coreone/out/${made%.bin}.bbf" "$out/firmware.bbf"
echo "$out/firmware.bbf is made, for this one alone: $1"
