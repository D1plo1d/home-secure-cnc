#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what `ANGLE_CALIBRATE` makes of what a sensor has said at each step of a motor with Klipper's own `angle.py`.

    angles.py [first] [count]    motors made up from these seeds

It takes `cargo build --release -p hs-macro --examples` and `tools/klipper/setup.sh`. See README.md.
"""

import os
import random
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
ANGLE = os.environ.get("ANGLE", os.path.join(ROOT, "target", "release", "examples", "angle"))
sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
from extras import angle  # noqa: E402


class Refused(Exception):
    pass


class Klipper(angle.AngleCalibration):
    """One whose motor has already turned."""

    command_error = Refused

    def __init__(self, seen):
        self.seen, self.name, self.calibration = seen, "angle one", []
        self.printer, self.said = self, ""

    def lookup_object(self, _):
        return self

    def get_microsteps(self):
        return 16, len(self.seen) // 2

    def do_calibration_moves(self):
        half = len(self.seen) // 2
        return dict(enumerate(self.seen[:half])), {half - i - 1: self.seen[half + i] for i in range(half)}

    def respond_info(self, text):
        self.said = text

    def remove_section(self, _):
        pass

    def set(self, _section, _key, value):
        self.said += "\n" + value.replace("\n", "")

    def says(self):
        try:
            self.cmd_ANGLE_CALIBRATE(self)
        except Refused as why:
            return f"{why}\n"
        return self.said


def made_up(seed):
    """What a sensor said at each step there, and then at each back."""
    rng = random.Random(seed)
    steps, way = rng.choice([200, 200, 400, 100, 8]), rng.choice([1, -1])
    begins, noise, late = rng.uniform(-2e5, 2e5), rng.choice([0, 1, 3, 20]), rng.uniform(0, 40)
    # Of a sensor that says nothing new.
    stuck = rng.randrange(steps) if rng.random() < 0.1 else None
    noise = 0 if stuck is not None else noise
    places = [begins + way * i * 65536 / steps for i in range(steps)]
    if stuck is not None:
        places[stuck] = places[stuck - 1]
    back = [place - way * late for place in reversed(places)]
    return [[round(place + rng.gauss(0, noise)) for _ in range(rng.randrange(1, 60))] for place in places + back]


def is_same(ours, wanted):
    """What is just between two tenths may be rounded either way."""
    if ours[0] != wanted[0] or bool(ours[1]) != bool(wanted[1]):
        return False
    pairs = [[float(it) for it in text.split(",") if it] for text in (ours[1], wanted[1])]
    return len(pairs[0]) == len(pairs[1]) and all(abs(a - b) < 0.11 for a, b in zip(*pairs))


def main():
    first, count = (int(it) for it in (sys.argv[1:] + ["1", "300"][len(sys.argv) - 1:])[:2])
    all = [made_up(seed) for seed in range(first, first + count)]
    lines = []
    for seen in all:
        parts = []
        for said in seen:
            mean = sum(said) / len(said)
            parts += [len(said), repr(mean), repr(sum((it - mean) ** 2 for it in said) / len(said))]
        lines.append(" ".join(map(str, parts)))
    out = subprocess.run([ANGLE], input="\n".join(lines) + "\n", capture_output=True, text=True, check=True)
    ours = out.stdout.split("\n")
    wrong = refused = 0
    for i, seen in enumerate(all):
        wanted = Klipper(seen).says()
        refused += wanted.endswith("\n")
        if not is_same(ours[2 * i:2 * i + 2], wanted.split("\n")):
            wrong += 1
            print(f"{first + i}:\n{ours[2 * i]}\n{ours[2 * i + 1][:200]}\nKlipper:\n{wanted[:300]}")
    print(f"{count} motors, {wrong} differ, and {refused} of which nobody can make anything")
    sys.exit(wrong > 0)


if __name__ == "__main__":
    main()
