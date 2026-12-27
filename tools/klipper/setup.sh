#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Gets Klipper into target/klipper, and builds what its host software needs to know of a
# board: one that is Linux itself, as that takes no other compiler. Nothing is installed.
#
# Needs git, gcc, make, and Python with cffi, greenlet, jinja2, pyserial, python-can and numpy.
set -euo pipefail
cd "$(dirname "$0")/../.."
# The one that everything was compared with last. Newer ones may plan otherwise.
commit=f80637c298f8cfe7bf4c3fe57b5dbf7d40266e19
into=target/klipper
if [ "$(git -C "$into" rev-parse HEAD 2>/dev/null)" != "$commit" ]; then
  rm -rf "$into"
  git init --quiet "$into"
  git -C "$into" fetch --quiet --depth 1 https://github.com/Klipper3d/klipper "$commit"
  git -C "$into" checkout --quiet --detach FETCH_HEAD
fi
cd "$into"
echo CONFIG_MACH_LINUX=y > .config
make olddefconfig > /dev/null
make > /dev/null
test -s out/klipper.dict
