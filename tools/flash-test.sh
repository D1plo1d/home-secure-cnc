#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Tries flash-it.sh without a board. The board here is an espflash that writes to a file, and
# does what firmware/card does with a card that is a file too. The firmware is not built.
#
#   tools/flash-test.sh [<where the card is to be left>]
set -eu
cd "$(dirname "$0")/.."
dir="$(mktemp -d)"
trap '[ ! -f "$dir/made" ] || xargs rm -f <"$dir/made"; rm -rf "$dir"' EXIT
cargo build --quiet --release --locked -p hs-cardfill --examples
export BOARD="$dir" CARD="$dir/card.img" REAL_CARGO="$(command -v cargo)" FILL="$PWD/target/release/examples/board"
mkdir "$dir/bin"
cat >"$dir/bin/cargo" <<'X'
#!/bin/sh
fake() {
  to="$PWD/target/riscv32imafc-unknown-none-elf/release/$1"
  [ ! -f "$to" ] || exit 0
  mkdir -p "$(dirname "$to")"
  echo "$to" | tee -a "$BOARD/made" >"$to"
}
case "$* $PWD" in
  build*riscv32*/firmware/card) fake hs-card-writer ;;
  build*riscv32*/firmware) fake hs-printer ;;
  *) exec "$REAL_CARGO" "$@" ;;
esac
X
cat >"$dir/bin/espflash" <<'X'
#!/bin/sh
echo "$*" >>"$BOARD/asked"
[ "$1" = list-ports ] && { cat "$BOARD/ports"; exit 0; }
for last in "$@"; do :; done
case "$*" in
  write-bin*' 0x110000 '*) [ ! -e "$BOARD/stuck" ] || exit 1; truncate -s 8M "$BOARD/flash"; dd if="$last" of="$BOARD/flash" bs=4096 seek=272 conv=notrunc status=none ;;
  flash*hs-card-writer)
    echo "Flashing has completed!"
    if [ -e "$BOARD/no-card" ]; then echo "card: failed: No SD card answers."; else "$FILL" "$BOARD/flash" "$CARD"; fi
    # It goes on listening until it is stopped.
    exec sleep 600 ;;
  flash*hs-printer) echo printer >"$BOARD/runs" ;;
  *) echo "what is $*?" >&2; exit 1 ;;
esac
X
cat >"$dir/bin/rustup" <<'X'
#!/bin/sh
echo riscv32imafc-unknown-none-elf
X
chmod +x "$dir/bin/"*
export PATH="$dir/bin:$PATH"
fail() { echo "FAILED: $1" >&2; cat "$dir/said" >&2; exit 1; }
run() { rm -f "$dir/runs"; code=0; ./flash-it.sh "$@" >"$dir/said" 2>&1 || code=$?; }
says() { grep -qF -- "$1" "$dir/said" || fail "it does not say: $1"; }

echo "/dev/null" >"$dir/ports"
run
[ $code = 0 ] && [ -f "$dir/runs" ] || fail "a board and a card"
[ "$(grep -c ' is on it' "$dir/said")" = 5 ] || fail "five files"
says "The printer has everything"
grep -q -- '--partition-table firmware/partitions/16mb.csv --erase-parts otadata' "$dir/asked" || fail "partitions"
run
[ $code = 0 ] && [ "$(grep -c ' was there' "$dir/said")" = 5 ] || fail "a second time"

touch "$dir/no-card"
run
[ $code = 1 ] && [ -f "$dir/runs" ] || fail "without a card the firmware is there still"
says "No SD card answers."
rm "$dir/no-card"
run --no-card
[ $code = 0 ] && [ -f "$dir/runs" ] || fail "--no-card"
says "The app gets the slicers itself"
touch "$dir/stuck"
run
[ $code = 1 ] && [ ! -f "$dir/runs" ] || fail "a board that is not written to"
says "BOOT button"
rm "$dir/stuck"

: >"$dir/ports"
run
[ $code = 1 ] || fail "no board"
says "No board is connected."
printf '/dev/null\n/dev/zero\n' >"$dir/ports"
run
[ $code = 1 ] || fail "two boards"
says "More than one board"
run --port /dev/zero --no-card
[ $code = 0 ] && grep -q -- '--port /dev/zero' "$dir/asked" || fail "--port"

mkdir "$dir/mounted"
run --card "$dir/mounted"
[ $code = 0 ] && [ "$(ls "$dir/mounted/PRINTSPL" | wc -l)" = 5 ] || fail "--card"
run --card "$dir/nowhere"
[ $code = 1 ] || fail "--card without one"
if [ $# -gt 0 ]; then
  cp --sparse=always "$CARD" "$1"
fi
echo "flash-it.sh does what it says."
