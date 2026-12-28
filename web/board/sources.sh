#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# What engine.wasm is built from, as SHA-256 sums: see build.sh.
cd "$(dirname "$0")/../.."
LC_ALL=C
export LC_ALL
sha256sum crates/hs-board/src/copper.rs crates/hs-board/src/drill.rs crates/hs-board/src/engine.rs \
  crates/hs-board/src/gerber.rs crates/hs-board/src/lib.rs crates/hs-board/src/macros.rs \
  crates/hs-board/src/mill.rs crates/hs-board/src/put.rs crates/hs-board/src/write.rs \
  crates/hs-cut/src/lib.rs crates/hs-cut/src/path.rs crates/hs-mill/src/field.rs \
  web/board/engine/src/lib.rs
