#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compares what hs-shake finds to suit a machine with what Klipper's own code finds.

    shapers.py KLIPPER FIND [HOW MANY]

KLIPPER is its source, FIND the example of hs-shake with that name. Needs numpy. The machines are
made up: heads that ring at one to three frequencies, shaken as Klipper does it, and measured with
an accelerometer that is as coarse and as noisy as an ADXL345.
"""

import importlib
import math
import random
import subprocess
import sys

import numpy as np

klipper, find = sys.argv[1:3]
count = int(sys.argv[3]) if len(sys.argv) > 3 else 40
sys.path.insert(0, klipper + "/klippy")
resonance_tester = importlib.import_module("extras.resonance_tester")
shaper_calibrate = importlib.import_module("extras.shaper_calibrate")
SCALE = [0.003774 * 9806.65, 0.003774 * 9806.65, 0.003906 * 9806.65]


class Usual:
    def __init__(self, told):
        self.told = told

    def getfloat(self, name, usual=None, **_):
        return self.told.get(name, usual)

    def get_float(self, name, usual=None, **_):
        return usual


def shaken(told):
    """The acceleration that the head is asked for, 32000 times a second."""
    usual = Usual(told)
    test = resonance_tester.SweepingVibrationsTestGenerator(usual)
    test.prepare_test(usual, False)
    pieces = test.gen_test()
    ends = np.array([end for end, _, _ in pieces])
    accels = np.array([accel for _, accel, _ in pieces])
    at = np.arange(0, ends[-1], 1 / 32000)
    return accels[np.minimum(np.searchsorted(ends, at, side="right"), len(ends) - 1)]


def rings(wanted, hertz, damping):
    """What a head does that rings at this frequency, if it is asked for that."""
    # Worked out in frequencies, with room for it to die down.
    size = 1 << (len(wanted) + 32000).bit_length()
    s = 2j * math.pi * np.fft.rfftfreq(size, 1 / 32000)
    w = 2 * math.pi * hertz
    does = (2 * damping * w * s + w * w) / (s * s + 2 * damping * w * s + w * w)
    return np.fft.irfft(np.fft.rfft(wanted, size) * does, size)[: len(wanted)]


def main():
    dice = random.Random(5)
    noise = np.random.default_rng(5)
    differ = 0
    for number in range(count):
        told = dice.choice(
            [
                {},
                {},
                # A Sovol SV08's.
                {"accel_per_hz": 50.0, "min_freq": 1.0, "max_freq": 100.0, "hz_per_sec": 0.5},
                {"sweeping_period": 0.0, "accel_per_hz": 75.0},
            ]
        )
        # In good time.
        told = dict(told, hz_per_sec=told.get("hz_per_sec", 1.0) * 2)
        wanted = shaken(told)
        hertz = 3200 * dice.uniform(0.97, 1.03)
        corner = dice.choice([5.0, 5.0, 8.0])
        most = 1.5 * told.get("max_freq", 135.0)
        smooth = dice.choice([None, None, 0.2, 0.1])
        text, data = "", None
        # At one place, or at two, where it does not ring quite the same.
        places = dice.choice([1, 1, 2])
        tones = [
            (dice.uniform(18, 120), dice.uniform(0.02, 0.15), dice.uniform(0.2, 1))
            for _ in range(dice.choice([1, 1, 2, 3]))
        ]
        calibrate = shaper_calibrate.ShaperCalibrate(None)
        for place in range(places):
            all_of_it = sum(share for *_, share in tones)
            head = sum(
                rings(wanted, tone * (1 + 0.04 * place), damping) * share / all_of_it
                for tone, damping, share in tones
            )
            at = np.arange(0, len(head) / 32000 - 0.01, 1 / hertz)
            along = np.interp(at, np.arange(len(head)) / 32000, head)
            mix = [along, along * dice.uniform(0, 0.4), along * dice.uniform(0, 0.3) + 9806.65]
            raw = np.stack(
                [
                    np.round((one + noise.normal(0, 150, len(one))) / scale)
                    for one, scale in zip(mix, SCALE)
                ],
                axis=1,
            )
            raw = np.clip(raw, -4096, 4095).astype(int)
            rows = np.column_stack([np.arange(len(raw)) / hertz, raw * np.array(SCALE)])
            new = calibrate.process_accelerometer_data(None, rows)
            data = new if data is None else (data.add_data(new), data)[1]
            text += f"{hertz} {most / 1.5} {corner} {smooth or 'inf'} {len(raw)} "
            text += f"{int(place == 0)} {int(place == places - 1)}\n"
            text += "\n".join(" ".join(map(str, row)) for row in raw) + "\n"
        data.normalize_to_frequencies()
        best, _ = calibrate.find_best_shaper(
            data, max_smoothing=smooth, scv=corner, max_freq=most
        )
        theirs = (best.name, best.freq, best.vibrs, best.smoothing, best.max_accel)
        said = subprocess.run([find], input=text, capture_output=True, text=True, check=True)
        name, *numbers = said.stdout.split()
        ours = (name, *map(float, numbers))
        same = (
            ours[0] == theirs[0]
            and abs(ours[1] - theirs[1]) < 0.45
            and abs(ours[2] - theirs[2]) < 0.004
            and abs(ours[3] - theirs[3]) < 0.004
            and abs(ours[4] / theirs[4] - 1) < 0.02
        )
        differ += not same
        tell = " ".join(f"{tone:.1f}" for tone, *_ in tones)
        print("  " if same else "! ", f"{number}: rings at {tell} Hz.", *ours)
        if not same:
            print("     Klipper:", *theirs)
    print(f"{count} machines, {differ} differ")
    sys.exit(differ > 0)


main()
