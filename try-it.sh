#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs a Home Secure workshop on this computer: two 3D printers and a router
# that are not there, and the real app for them. Drop a model (STL, OBJ, 3MF) or
# G-code into it.
#
#   ./try-it.sh          start it (it remembers being set up, and its queue)
#   ./try-it.sh fresh    start a brand-new one (the last one is kept beside it)
#   ./try-it.sh fast     ten times faster than real
#   ./try-it.sh phone    let a phone set it up and use it: on your network,
#                        listening through this computer's microphone, with a
#                        QR code to scan. The way to go if this computer's
#                        browser cannot make a passkey
#
# The words combine: ./try-it.sh fresh fast
#
# It prints the address to open. /bed at the same address shows what the step
# pulses made, and lets you run out of filament or pull a sensor's wire.
#
# SHOP_MACHINES picks the machines (ada,bo,router). Needs Rust with the
# WebAssembly target (rustup target add wasm32-unknown-unknown) and Chrome. On
# Linux, `phone` needs the ALSA headers (libasound2-dev on Debian and Ubuntu).
set -eu
cd "$(dirname "$0")"
speed=1
phone=
fresh=
for word in "$@"; do
  case "$word" in
    fresh) fresh=1 ;;
    fast) speed=10 ;;
    phone) phone=1 ;;
    *) echo "try-it.sh: unknown word '$word' (fresh, fast, phone)" >&2; exit 2 ;;
  esac
done
# Each workshop has a directory of its own; `current` names the one in use.
shops=target/try-it
mkdir -p "$shops"
if [ -n "$fresh" ] || [ ! -f "$shops/current" ]; then
  date +%Y%m%d-%H%M%S > "$shops/current"
fi
kept="$shops/$(cat "$shops/current")"
mkdir -p "$kept"
git submodule update --init --quiet home-safe
features=
set -- --site home-safe/web/bootstrap/dist --state "$kept/device.txt" --http-port "${PORT:-8080}"
if [ -n "$phone" ]; then
  features="--features audio"
  set -- "$@" --lan --sound --no-speaker --app "${HS_APP:-https://d1plo1d.github.io/home-safe}"
fi
echo "Building the app and the workshop (the first time takes a few minutes)..."
home-safe/web/bootstrap/build.sh >/dev/null
# shellcheck disable=SC2086 # $features is empty or two words
cargo build --quiet --release --locked --manifest-path tools/shop-sim/Cargo.toml $features
echo "What the pulses make: http://localhost:${PORT:-8080}/bed"
if [ -z "$phone" ]; then
  echo "To use it from a phone, with a QR code to scan: ./try-it.sh phone"
fi
SHOP_DIR="$kept" SHOP_SPEED="$speed" SHOP_MACHINES="${SHOP_MACHINES:-ada,bo,router}" \
  exec tools/shop-sim/target/release/shop-sim "$@"
