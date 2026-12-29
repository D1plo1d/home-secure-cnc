#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""How deep the stack gets, by the machine code: no chip says so before it is too late.

    check-stack.py <elf> [-v]    -v shows what is below what

Adds up what each function takes and what it calls. A call by a pointer it cannot follow, but
the core with the motors makes none, so for that this is exact. On the core with the network
the printer is called by one, and what is above it is added as a flat amount (`ABOVE`).
"""

import re
import subprocess
import sys

# What each core's stack has room for, in bytes: `STACK` in src/motion.rs, and what the
# firmware's build has to leave (check-size.py).
MOTION, HOME = 78 * 1024, 60 * 1024
RELAY = 100 * 1024
# What Home Secure is at when it calls the printer: its task, and what that is called from.
ABOVE = 16 * 1024
# What an interrupt may put on top.
INTERRUPT = 1024


def functions(elf):
    """What each function takes, and what it calls, by their addresses."""
    said = subprocess.run(
        ["llvm-objdump", "-d", "--no-show-raw-insn", "--demangle", elf],
        capture_output=True, text=True, check=True,
    ).stdout
    takes, calls, names, at, known = {}, {}, {}, None, {}
    for line in said.splitlines():
        if head := re.match(r"([0-9a-f]+) <(?!\.L)(.*)>:$", line):
            at, known = int(head[1], 16), {}
            takes[at], calls[at], names[at] = 0, set(), head[2]
            continue
        parts = line.split("\t")
        if at is None or len(parts) < 2:
            continue
        what, to = parts[1].strip(), parts[-1]
        ops = [op.strip() for op in to.split("<")[0].split(",")]
        if what == "lui":
            known[ops[0]] = int(ops[1], 0) << 12
        elif what == "li":
            known[ops[0]] = int(ops[1], 0)
        elif what == "addi" and ops[0] == "sp" and ops[1] == "sp":
            takes[at] += max(-int(ops[2], 0), 0)
        elif what == "addi" and ops[1] in known:
            known[ops[0]] = known[ops[1]] + int(ops[2], 0)
        elif what == "sub" and ops[:2] == ["sp", "sp"]:
            takes[at] += known.get(ops[2], 0)
        if what == "auipc":
            known[ops[0]] = int(parts[0].split(":")[0], 16) + (int(ops[1], 0) << 12)
        elif what in ("jalr", "jr") and (to := re.match(r"(-?0x[0-9a-f]+|0)\((\w+)\)", ops[-1])):
            if to[2] in known:
                calls[at].add((known[to[2]] + int(to[1], 0)) & 0xFFFFFFFF)
        elif what in ("jal", "j") and (to := re.search(r"0x([0-9a-f]+) <", parts[-1])):
            calls[at].add(int(to[1], 16))
    # Into the middle of itself is no call.
    return takes, {f: {t for t in to if t in takes and t != f} for f, to in calls.items()}, names


def deepest(root, takes, calls):
    """The most that a function takes with all it calls, and by which way."""
    done, going = {}, set()

    def go(at):
        if at in done:
            return done[at]
        if at in going:
            # It calls itself: counted once.
            return 0, []
        going.add(at)
        most, way = max((go(to) for to in calls[at]), default=(0, []), key=lambda one: one[0])
        going.discard(at)
        done[at] = takes[at] + most, [at, *way]
        return done[at]

    return go(root)


def main():
    sys.setrecursionlimit(100_000)
    takes, calls, names = functions(sys.argv[1])
    bad = False
    printer = "<hs_printer::Printer as hs_device::machine::Machine>::"
    # The relay (`relay/`) has no motors. It calls what speaks to a printer by a pointer, and
    # that calls the cryptography by one: the most of each is added.
    relay = [
        "<printspool_relay::Relays as hs_device::machine::Machine>::",
        ("<hs_relay::moonraker::Moonraker as hs_relay::Language>::", "<hs_relay::bambu::Bambu as hs_relay::Language>::"),
        "<hs_relay::tls::",
    ]
    levels = [max((deepest(at, takes, calls)[0] for at, name in names.items() if name.startswith(level)), default=0) for level in relay]
    if levels[0]:
        assert all(levels), levels
        most = sum(levels) + INTERRUPT + ABOVE
        print(f"The relay: {most / 1024:.1f} of {RELAY / 1024:.0f} kB of stack ({', '.join(f'{one / 1024:.1f}' for one in levels)})")
        return int(most > RELAY)
    # What runs beside the motors, by an interrupt that comes on top of whatever they are at. That
    # may be interrupted itself.
    beside = [at for at, name in names.items()
              if name.startswith("<embassy_executor::raw::TaskStorage<hs_printer::usb::")]
    if not beside:
        raise SystemExit("nothing is found that runs beside the motors")
    port = INTERRUPT + max(deepest(at, takes, calls)[0] for at in beside)
    for what, is_root, above, room in (
        ("motors", lambda name: name == "hs_printer::motion::run", INTERRUPT + port, MOTION),
        ("network", lambda name: name.startswith(printer), INTERRUPT + ABOVE, HOME),
    ):
        roots = [at for at, name in names.items() if is_root(name)]
        if not roots:
            raise SystemExit(f"nothing to begin with for the core with the {what}")
        most, way = max((deepest(root, takes, calls) for root in roots), key=lambda one: one[0])
        most += above
        bad |= most > room
        print(f"The core with the {what}: {most / 1024:.1f} of {room / 1024:.0f} kB of stack")
        if most > room or "-v" in sys.argv:
            for at in way:
                print(f"  {takes[at]:6} {names[at][:140]}")
    return int(bad)


if __name__ == "__main__":
    sys.exit(main())
