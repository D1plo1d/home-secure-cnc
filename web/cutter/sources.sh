#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# What engine.wasm is built from, as SHA-256 sums: see build.sh.
cd "$(dirname "$0")/../.."
LC_ALL=C
export LC_ALL
sha256sum crates/hs-cut/src/engine.rs crates/hs-cut/src/lib.rs crates/hs-cut/src/nest.rs \
  crates/hs-cut/src/path.rs crates/hs-cut/src/write.rs web/cutter/engine/src/lib.rs
