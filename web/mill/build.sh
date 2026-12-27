#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds web/mill/engine.wasm out of crates/hs-mill: the slicer for mills and routers.
#
# It is kept here built, so that a printer's firmware and the simulator need only Rust for
# their own machine; `engine.txt` says what it was built from, and a test fails if that has
# changed since.
#
# Needs the wasm32-unknown-unknown target (rustup target add ...). Where that cannot be
# installed, set HS_BUILD_STD=1 to compile the standard library from source instead (needs the
# rust-src component). `wasm-opt` makes it a little smaller, if it is there.
set -eu
cd "$(dirname "$0")"
std=
if [ "${HS_BUILD_STD:-}" = 1 ]; then
  export RUSTC_BOOTSTRAP=1
  std=-Zbuild-std=core,alloc
  # What a panic would say nobody reads here, and it is a third of the size.
  export RUSTFLAGS="-Zunstable-options -Cpanic=immediate-abort"
fi
# shellcheck disable=SC2086 # it is empty or one word
cargo build --quiet --release --locked --target wasm32-unknown-unknown --manifest-path engine/Cargo.toml $std
built=engine/target/wasm32-unknown-unknown/release/hs_mill_engine.wasm
if command -v wasm-opt >/dev/null; then
  wasm-opt -O3 --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals "$built" -o engine.wasm
else
  cp "$built" engine.wasm
fi
./sources.sh > engine.txt
ls -l engine.wasm
