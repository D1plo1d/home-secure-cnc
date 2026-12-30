#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Adds puppybus_long.c to a checkout of https://github.com/hyiger/coreone-indx-klipper, before it is built for the xBuddy:
#   tools/printers/prusa/xbuddy/add.sh <where that is>
# Only the reader for the tags of spools needs it.
set -euo pipefail
to=${1:?where that Klipper is}
cp "$(dirname "$0")/puppybus_long.c" "$to/src/"
# The longest that it is told: 63 registers, and nine bytes around them.
sed -i 's/^#define PUPPYBUS_XFER_MAX .*/#define PUPPYBUS_XFER_MAX 140/' "$to/src/generic/puppybus.h"
grep -q '^#define PUPPYBUS_XFER_MAX 140$' "$to/src/generic/puppybus.h"
grep -q puppybus_long "$to/src/Makefile" || echo 'src-y += puppybus_long.c' >> "$to/src/Makefile"
