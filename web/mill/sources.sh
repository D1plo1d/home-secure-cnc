#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# What engine.wasm is built from, as SHA-256 sums: see build.sh.
cd "$(dirname "$0")/../.."
LC_ALL=C
export LC_ALL
sha256sum crates/hs-cut/src/lib.rs crates/hs-cut/src/nest.rs crates/hs-cut/src/path.rs \
  crates/hs-mill/src/drop.rs crates/hs-mill/src/engine.rs crates/hs-mill/src/field.rs \
  crates/hs-mill/src/lib.rs crates/hs-mill/src/plan.rs crates/hs-mill/src/solid.rs \
  crates/hs-mill/src/write.rs web/mill/engine/src/lib.rs
