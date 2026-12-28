#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Puts everything that a printer needs onto it, from the files in this directory: its
# firmware, and the slicers and lists on the SD card in it.
#
# Connect the board by USB with a card in its holder, and:
#
#   ./flash-it.sh
#
#   ./flash-it.sh --port /dev/ttyACM0   if more than one board is connected
#   ./flash-it.sh --no-card             the firmware alone: the app then gets the slicers itself
#   ./flash-it.sh --card /media/me/SD   no board: fill a card that is in this computer
#   ./flash-it.sh --build               no board: only fetch and build, for later without internet
#
# A printer that is set up already stays so, with its queue: neither the settings in the chip
# nor other files on the card are touched.
#
# Needs Rust (https://rustup.rs) and a C compiler. The first time it fetches and builds, which
# takes a while and an internet connection. After that it needs neither.
#
# How the card gets filled: a small program is flashed first, with the files beside it, and
# copies them to the card (crates/hs-cardfill). The firmware is then flashed over both.
set -eu
cd "$(dirname "$0")"

target=riscv32imafc-unknown-none-elf
table=firmware/partitions/16mb.csv
work=target/flash-it
espflash_version=4.7.0
port="${ESPFLASH_PORT:-}"
do=all
directory=

say() { printf '%s\n' "$*"; }
stop() {
  printf '\n%s\n' "$*" >&2
  exit 1
}

while [ $# -gt 0 ]; do
  case "$1" in
    --port) [ $# -ge 2 ] || stop "--port needs the board's serial port."; port="$2"; shift ;;
    --card) [ $# -ge 2 ] || stop "--card needs the directory where the card is mounted."; do=copy directory="$2"; shift ;;
    --no-card) do=firmware ;;
    --build) do=build ;;
    -h | --help) sed -n '3,/^set -eu/{/^set -eu/d;s/^# \{0,1\}//;p;}' "$0"; exit 0 ;;
    *) stop "flash-it.sh: what is '$1'? ./flash-it.sh --help says what there is." ;;
  esac
  shift
done

# What is needed on this computer.
command -v cargo >/dev/null || stop "This needs Rust, which is not installed. Get it from https://rustup.rs, and run this again."
if [ ! -f home-safe/Cargo.toml ]; then
  git submodule update --init home-safe || stop "home-safe is missing here, and could not be fetched. Is there an internet connection?"
fi
files() { cargo run --quiet --release --locked -p hs-cardfill --example files -- "$@"; }

if [ "$do" = copy ]; then
  [ -d "$directory" ] || stop "There is no directory $directory. Is the card in, and mounted?"
  say "Copying the slicers and lists to the card:"
  files card "$directory" || stop "The card is not filled. Is it FAT32, and not on “lock”, with 5 MB free?"
  sync
  say "Done. Eject the card, and put it into the printer before you switch that on."
  exit 0
fi

if command -v rustup >/dev/null && ! rustup target list --installed | grep -qx "$target"; then
  rustup target add "$target" || stop "Rust could not get what it needs to build for the chip. Is there an internet connection?"
fi
flasher="$(command -v espflash || true)"
if [ -z "$flasher" ]; then
  flasher="$PWD/$work/bin/espflash"
  if [ ! -x "$flasher" ]; then
    say "Getting espflash, which writes to the chip (once)..."
    cargo install --quiet --locked --root "$work" "espflash@$espflash_version" ||
      stop "espflash could not be installed. Is there an internet connection? On Linux it may also need libudev-dev and pkg-config."
  fi
fi

say "Building (the first time takes some minutes)..."
mkdir -p "$work"
firmware/build.sh >"$work/build.log" 2>&1 || { tail -40 "$work/build.log" >&2; stop "The firmware did not build."; }
firmware=firmware/target/$target/release/hs-printer
writer=firmware/card/target/$target/release/hs-card-writer
if [ "$do" != firmware ]; then
  firmware/card/build.sh >"$work/build.log" 2>&1 || { tail -40 "$work/build.log" >&2; stop "The program that fills the card did not build."; }
  files stage "$work/stage.bin" 2>"$work/build.log" || { cat "$work/build.log" >&2; stop "The files for the card could not be put together."; }
fi
if [ "$do" = build ]; then
  say "Built. ./flash-it.sh now needs no internet connection."
  exit 0
fi

# Which board.
if [ -z "$port" ]; then
  ports="$("$flasher" list-ports --name-only 2>/dev/null | grep . || true)"
  case "$(printf '%s' "$ports" | grep -c . || true)" in
    0) stop "No board is connected. Is the USB cable one for data, and in the socket that the board is flashed over (USB@FS on WeAct's)? On Linux you may have to be in the group “dialout”. To name its port: ./flash-it.sh --port <port>" ;;
    1) port="$ports" ;;
    *) stop "More than one board is connected:
$ports
Say which: ./flash-it.sh --port <port>" ;;
  esac
fi
say "The board is at $port."

# After a restart the chip's port can be gone for a moment.
settle() {
  case "$port" in
    /dev/*) for _ in 1 2 3 4 5 6 7 8 9 10; do [ ! -e "$port" ] || break; sleep 1; done ;;
  esac
}
# Both programs go where the first of the two firmwares belongs, and are started from there.
program="flash --chip esp32s31 --port $port --non-interactive --flash-size 16mb --partition-table $table --erase-parts otadata"

watching=
trap '[ -z "$watching" ] || kill "$watching" 2>/dev/null || true' EXIT
trap 'exit 130' INT TERM

# Fills the card in the board. What went wrong is in $trouble.
fill() {
  trouble=
  settle
  say "Sending the slicers and lists (4 MB)..."
  "$flasher" write-bin --chip esp32s31 --port "$port" --non-interactive 0x110000 "$work/stage.bin" >"$work/flash.log" 2>&1 ||
    { tail -15 "$work/flash.log" >&2; stop "The board could not be written to. Hold its BOOT button, press RESET, let go, and run this again."; }
  settle
  say "Filling the SD card..."
  : >"$work/card.log"
  # Flashing and listening are one step: opening the port anew would restart the chip.
  # shellcheck disable=SC2086 # $program is several words
  "$flasher" $program --monitor "$writer" >"$work/card.log" 2>&1 </dev/null &
  watching=$!
  shown=0
  waited=0
  while [ -z "$trouble" ]; do
    lines="$(tr '\r' '\n' <"$work/card.log" | grep -o 'card: .*' || true)"
    count="$(printf '%s' "$lines" | grep -c 'is on it\|was there' || true)"
    if [ "$count" -gt "$shown" ]; then
      printf '%s\n' "$lines" | grep 'is on it\|was there' | tail -n "+$((shown + 1))" | head -n "$((count - shown))" | sed 's/^card: /  /'
      shown=$count
      waited=0
    fi
    case "$lines" in
      *"card: done"*) break ;;
      *"card: failed: "*) trouble="$(printf '%s\n' "$lines" | sed -n 's/^card: failed: //p' | head -1)" ;;
    esac
    kill -0 "$watching" 2>/dev/null || { [ -n "$trouble" ] || trouble="The board could not be listened to: $(tail -3 "$work/card.log")"; }
    [ "$waited" -lt 120 ] || trouble="Nothing was heard from the board for two minutes."
    [ -n "$trouble" ] || sleep 1
    waited=$((waited + 1))
  done
  kill "$watching" 2>/dev/null || true
  wait "$watching" 2>/dev/null || true
  watching=
}

[ "$do" = firmware ] || fill
settle
say "Sending the printer's firmware..."
# shellcheck disable=SC2086
"$flasher" $program "$firmware" >"$work/flash.log" 2>&1 </dev/null ||
  { tail -15 "$work/flash.log" >&2; stop "The firmware could not be written. Hold the board's BOOT button, press RESET, let go, and run this again."; }

if [ -n "${trouble:-}" ]; then
  stop "The printer has its firmware, but not its slicers: $trouble

It works without them too. With an internet connection the app gets them itself. To try the
card again, run this again. Or fill it in this computer: ./flash-it.sh --card <where it is mounted>"
fi
say ""
if [ "$do" = firmware ]; then
  say "Done. The app gets the slicers itself when it is first used, with an internet connection."
else
  say "Done. The printer has everything on it, and gets nothing from the internet by itself."
fi
say "To set it up: https://d1plo1d.github.io/home-safe"
