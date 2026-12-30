#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares when motors of `[manual_stepper]` step on Print Secure and on Klipper: by themselves
while the head goes on (`SYNC=0`), and as axes of the head's moves (`GCODE_AXIS`).

    manual.py [first] [count]   made-up jobs, by their numbers

The head's own motors are compared in the same way as in `compare.py`. Of the others Klipper's own
steps say where they are in between: when ours step, Klipper has to have them where a step is due,
to within two fifths of a step."""

import multiprocessing
import os
import random
import sys
import tempfile

import numpy as np

import compare
import printers
from ways import mark

NAMES = ("feeder", "gate")
# In steps.
PLACE = 0.4


def made(seed):
    dice = random.Random(seed)
    accel = dice.choice([500, 3000, 10000])
    config = printers.printer(
        kinematics=dice.choice(["cartesian", "corexy"]),
        speed=300,
        accel=accel,
        advance=dice.choice([0, 0.04]),
        shapers=dice.choice([None, ("mzv", 45, 38, 0.1), ("ei", 60, 52, 0.1)]),
        corner=dice.choice([5, 8]),
    )
    limits = {}
    pins = iter(("gpio54", "gpio55", "gpio56", "gpio57"))
    for name in NAMES:
        turn, own = dice.choice([8, 22.7, 40]), dice.choice([0, 100, 800, 4000])
        limits[name] = turn
        config += (
            f"[manual_stepper {name}]\nstep_pin: {next(pins)}\ndir_pin: {next(pins)}\n"
            f"rotation_distance: {turn}\nmicrosteps: 16\n"
            f"velocity: {dice.choice([5, 20, 40])}\naccel: {own}\n"
        )
    x, y = 100.0, 100.0
    e = 0.0
    lines = ["M83", "G92 E0"]
    where = dict.fromkeys(NAMES, 0.0)
    busy = set()

    def alone(name):
        where[name] = round(dice.uniform(-40, 40), 3)
        said = f"MANUAL_STEPPER STEPPER={name} MOVE={where[name]}"
        if dice.random() < 0.6:
            said += f" SPEED={dice.choice([3, 12.5, 45, 60])}"
        if dice.random() < 0.5:
            said += f" ACCEL={dice.choice([0, 60, 900, 5000])}"
        # Print Secure goes on a fiftieth of a second after one is there that all wait for, as
        # it does after everything that is waited for: those are parted from the rest.
        rests = [f"MANUAL_STEPPER STEPPER={name} SYNC=1", printers.REST]
        if dice.random() < 0.75:
            before = rests if name in busy else []
            busy.add(name)
            return [*before, said + " SYNC=0"]
        busy.discard(name)
        return [*rests, said, printers.REST]

    def goes():
        nonlocal x, y
        far = dice.choice([0.4, 3, 20, 60])
        before = x, y
        x = min(max(x + dice.uniform(-far, far), 5), 240)
        y = min(max(y + dice.uniform(-far, far), 5), 240)
        if (x, y) == before:
            # Next to nothing is joined to what comes next (docs/motion.md).
            x -= 1
        said = f"G1 X{x:.3f} Y{y:.3f}"
        if dice.random() < 0.6:
            said += f" E{dice.uniform(0.01, 0.04) * far:.4f}"
        if dice.random() < 0.3:
            said += f" F{dice.choice([1200, 4800, 9000, 15000])}"
        return said

    for _ in range(dice.randint(2, 4)):
        lines.append(printers.REST)
        if dice.random() < 0.5:
            # By themselves.
            for _ in range(dice.randint(5, 30)):
                lines += alone(dice.choice(NAMES)) if dice.random() < 0.25 else [goes()]
            # The last may have to set off with something.
            lines += [goes(), *(f"MANUAL_STEPPER STEPPER={name} SYNC=1" for name in NAMES)]
            busy.clear()
            continue
        axes = dict(zip(NAMES, "AB"))
        for name, letter in axes.items():
            said = f"MANUAL_STEPPER STEPPER={name} GCODE_AXIS={letter}"
            if dice.random() < 0.5:
                said += f" LIMIT_VELOCITY={dice.choice([10, 50])}"
            if dice.random() < 0.5:
                said += f" LIMIT_ACCEL={dice.choice([200, 2000])}"
            if dice.random() < 0.5:
                said += f" INSTANTANEOUS_CORNER_VELOCITY={dice.choice([0, 0.2, 5])}"
            lines.append(said)
        for _ in range(dice.randint(5, 40)):
            before = x, y
            said = goes() if dice.random() < 0.8 else "G1"
            far = np.hypot(x - before[0], y - before[1])
            for name, letter in axes.items():
                if dice.random() < 0.5 or said == "G1":
                    by = dice.uniform(-1, 1) * dice.choice([0.05, 2, 15])
                    # Klipper asks for more steps than there are if it goes much further.
                    where[name] += by if said == "G1" else min(max(by, -2 * far), 2 * far)
                    said += f" {letter}{where[name]:.4f}"
            lines.append(said)
        lines += [f"MANUAL_STEPPER STEPPER={name} GCODE_AXIS=" for name in NAMES]
    return config, [100.0, 100.0, 10.0], "\n".join(lines) + "\n"


def off(us, them, shift):
    """How far from where Klipper has a motor ours are when they step, in steps."""
    (t, d), (when, way) = us, them
    n, there = np.cumsum(d), np.cumsum(way)
    # A step is due halfway to the next place.
    due, theirs = n - 0.5 * d, there - 0.5 * way
    # It rests between them for a while: where it has come to.
    gaps = np.flatnonzero(np.diff(when) > 0.02)
    at = np.r_[when, when[gaps] + 0.01, when[gaps + 1] - 0.01]
    place = np.r_[theirs, there[gaps], there[gaps]]
    order = np.argsort(at, kind="stable")
    return due - np.interp(t - shift, at[order], place[order]), d


def bursts(motor, gap=0.25):
    """What a motor does without a rest in between."""
    breaks = np.flatnonzero(np.diff(motor[0]) > gap) + 1
    return zip(*(np.split(values, breaks) for values in motor))


def judge(klipper, seed):
    config, at, job = made(seed)
    with tempfile.TemporaryDirectory() as place:
        us, them, told, scenes, motion = compare.record(klipper, config, job, at, place)
        words = np.fromfile(os.path.join(place, "steps.bin"), "<u8")
        with np.load(os.path.join(place, "steps.npz")) as found:
            kept = {name: found[f"manual_stepper {name}"] for name in NAMES}
    marks = [name for name, _ in told["named"]]
    ours, theirs = [], []
    for name in NAMES:
        of = words[(words >> 1 & 15) == marks.index(mark(f"manual_stepper {name}"))]
        ours.append(((of >> 5) / 1e6, np.where(of & 1, 1, -1)))
        theirs.append((np.abs(kept[name]), np.sign(kept[name]).astype(int)))
    wrong, steps = [], 0
    if told["bad"]:
        wrong.append(f"{told['bad']} bad pulses")
    a, b = compare.parts([*us, *ours]), compare.parts([*them, *theirs])
    b = b[1:] if len(b) == len(a) + 1 else b
    if len(a) != len(b):
        return [*wrong, f"{len(a)} scenes, {len(b)} of Klipper's"], 0
    totals = [[np.cumsum(d) for _, d in side] for side in ([*us, *ours], [*them, *theirs])]
    for index, ((a0, a1), (b0, b1)) in enumerate(zip(a, b)):
        cut = lambda motor, total, lo, hi: [
            v[(motor[0] >= lo) & (motor[0] <= hi)] for v in (motor[0] - lo, motor[1], total)
        ]
        now = [cut(m, n, a0, a1) for m, n in zip([*us, *ours], totals[0])]
        then = [cut(m, n, b0, b1) for m, n in zip([*them, *theirs], totals[1])]
        late = [compare.match(x, y)[:400] for x, y in zip(now, then)]
        late = np.concatenate(late)
        shift = float(np.median(late)) if len(late) else 0.0
        for name, x, y in zip("XYZE" + "".join(NAMES[0][:1] + NAMES[1][:1]), now, then):
            steps += len(x[0])
            if name in "fg" and abs(len(x[0]) - len(y[0])) > 6:
                wrong.append(f"scene {index}, {name}: {len(x[0])} steps, {len(y[0])} of Klipper's")
            elif name in "fg":
                # The other one may go on while there is a pause, which is a millisecond longer or
                # shorter: what goes on then is compared with the head at that time.
                for mine in bursts(x):
                    if not len(mine[0]):
                        continue
                    near = [
                        compare.match(tuple(v[np.abs(m[0] - mine[0][0]) < 0.4] for v in m), n)
                        for m, n in zip(now[:4], then[:4])
                    ]
                    near.append(compare.match(tuple(v[:400] for v in mine), y))
                    near = np.concatenate(near)
                    # Next to a pause it may be the same place at another time.
                    near = near[np.abs(near - shift) < 0.01]
                    late = float(np.median(near)) if len(near) else shift
                    far, way = off(mine[:2], y[:2], late)
                    far += (mine[2][0] - mine[1][0]) - (y[2][0] - y[1][0])
                    turned = np.r_[True, way[1:] != way[:-1]]
                    bad = (np.abs(far) > PLACE) & ~turned
                    # Where one rests right between two steps rounding may have it make one.
                    if bad.sum() > 2 or np.abs(far[bad]).max(initial=0) > 1.05:
                        worst = np.argmax(np.where(bad, np.abs(far), 0))
                        wrong.append(
                            f"scene {index}, {name}: {bad.sum()} of {len(far)} steps off from"
                            f" {mine[0][np.argmax(bad)]:.4f} s on, by up to {far[worst]:.2f} steps"
                            f" at {mine[0][worst]:.4f} s"
                        )
    try:
        for scene in compare.compare(us, them, scenes, motion):
            wrong += [f"scene {scene['scene']}: {why}" for why in compare.judge(scene)]
    except RuntimeError as why:
        # A motor by itself goes on while the head rests, on both.
        if "scenes" not in str(why):
            raise
    return wrong, steps


def one(seeds, results):
    klipper = compare.Klipper()
    while (seed := seeds.get()) is not None:
        try:
            results.put((seed, *judge(klipper, seed)))
        except Exception as why:  # noqa: BLE001
            results.put((seed, [f"{type(why).__name__}: {why}"], 0))
    results.put(None)


def main():
    if sys.argv[1:2] == ["show"]:
        print("---\n".join(map(str, made(int(sys.argv[2])))))
        return 0
    first, count = (int(v) for v in (sys.argv[1:] + ["1", "40"][len(sys.argv) - 1 :]))
    compare.build_helper()
    seeds, results = multiprocessing.Queue(), multiprocessing.Queue()
    workers = os.cpu_count() or 1
    for seed in [*range(first, first + count), *[None] * workers]:
        seeds.put(seed)
    for _ in range(workers):
        multiprocessing.Process(target=one, args=(seeds, results), daemon=True).start()
    bad, all_steps = 0, 0
    while workers:
        result = results.get()
        if result is None:
            workers -= 1
            continue
        seed, wrong, steps = result
        all_steps += steps
        if wrong:
            bad += 1
            print(f"seed {seed}: " + "\n    ".join(wrong[: int(os.environ.get("TELL", 3))]), flush=True)
    print(f"{count} jobs, {all_steps} steps, {bad} jobs wrong")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
