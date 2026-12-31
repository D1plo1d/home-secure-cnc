#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares the tables that the app makes of what sensors have measured with Klipper's.

    tapes.py [first] [count]    recordings made up from these seeds

Klipper's own code works out how much there is of each frequency, writes that down, and makes
turns of a motor of what an angle sensor says; `web/shop-app/tapes.js` does it from the bytes
that a device has kept. Needs Node.
"""

import json
import math
import os
import random
import struct
import subprocess
import sys
import tempfile

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
from extras import angle, shaper_calibrate  # noqa: E402

GAP = -32768
APP = """
const fs = require("fs"), [, app, dir] = process.argv;
require(app);
const tape = JSON.parse(fs.readFileSync(`${dir}/tape`)), bytes = new Uint8Array(fs.readFileSync(`${dir}/bytes`));
fs.writeFileSync(`${dir}/table`, hsTapes.table(tape, bytes));
if (tape.map) fs.writeFileSync(`${dir}/spectrum`, hsTapes.spectrum(tape, bytes));
"""


def made(tape, data):
    """What the app makes of a recording."""
    with tempfile.TemporaryDirectory() as where:
        with open(os.path.join(where, "tape"), "w") as file:
            json.dump(tape, file)
        with open(os.path.join(where, "bytes"), "wb") as file:
            file.write(data)
        app = os.path.join(ROOT, "web", "shop-app", "tapes.js")
        subprocess.run(["node", "-e", APP, app, where], check=True)
        out = {}
        for name in ("table", "spectrum"):
            path = os.path.join(where, name)
            if os.path.exists(path):
                with open(path) as file:
                    out[name] = file.read().splitlines()
        return out


def numbers(lines):
    return np.array([[float(part) for part in line.split(",")] for line in lines[1:]])


def shakes(dice):
    """An accelerometer, some of whose samples got lost."""
    hertz = dice.choice([3154.3, 1602.2, 1344.7, 4021.0])
    steps = [dice.uniform(0.5, 40) * dice.choice([-1, 1]) for _ in range(3)]
    order = dice.sample(range(3), 3)
    rings = [dice.uniform(20, 120) for _ in range(3)]
    began = dice.randrange(10**6, 10**12)
    data, rows, at = bytearray(), [], 0
    for i in range(int(hertz * dice.uniform(1, 8))):
        if i and dice.random() < 0.0005:
            lost = dice.randrange(1, 900)
            data += struct.pack("<6h", GAP, GAP, GAP, lost, 0, 0)
            at += lost
        wave = [300 * math.sin(2 * math.pi * rings[k] * i / hertz) for k in range(3)]
        raw = [int(part + dice.gauss(0, 9)) for part in wave]
        data += struct.pack("<3h", *raw)
        time = began / 1e6 + at / hertz
        rows.append((time, *(round(raw[order[k]] * steps[k], 6) for k in range(3))))
        at += 1
    tape = {
        "map": [part for k in range(3) for part in (order[k], repr(steps[k]))],
        "from": f"{began // 10**6}.{began % 10**6:06d}",
        "hertz": hertz,
    }
    out = made(tape, data)
    assert out["table"][0] == "#time,accel_x,accel_y,accel_z", out["table"][0]
    assert np.abs(numbers(out["table"]) - np.array(rows)).max() < 3e-6

    calibrate = object.__new__(shaper_calibrate.ShaperCalibrate)
    calibrate.numpy, calibrate.error = np, Exception
    data = calibrate.calc_freq_response("it", np.array(rows))
    data.set_numpy(np)
    with tempfile.NamedTemporaryFile("r") as file:
        calibrate.save_calibration_data(file.name, data, None, 200.0)
        wanted = file.read().splitlines()
    assert wanted[0] == out["spectrum"][0] and len(wanted) == len(out["spectrum"])
    theirs, ours = numbers(wanted), numbers(out["spectrum"])
    # The last digit may be rounded the other way.
    assert np.abs(theirs[:, 0] - ours[:, 0]).max() < 0.11
    assert (np.abs(theirs[:, 1:] - ours[:, 1:]) <= 2e-3 * np.abs(theirs[:, 1:]) + 1e-9).all()


def turns(dice):
    """An angle sensor whose magnet does not sit well, and that `ANGLE_CALIBRATE` has seen."""
    off, back = dice.random(), dice.random() < 0.5

    def says(turned):
        bend = 0.02 * math.sin(2 * math.pi * turned)
        return (turned + off + bend) * 65536 % 65536

    known = [round(says((-i if back else i) / 200 % 1), 1) for i in range(200)]
    data, seen, last, turned = bytearray(), [], None, 0
    at, speed = dice.random(), 0.0
    for _ in range(5000):
        speed = min(0.05, max(-0.05, speed + dice.gauss(0, 0.0004)))
        at += speed
        now = int(says(at % 1)) & 0xFFFF
        if now == 0x8000:
            now += 1
        by = 0 if last is None else (now - last + 0x8000) % 0x10000 - 0x8000
        turned, last = now if last is None else turned + by, now
        seen.append((0.0, turned))
        data += struct.pack("<H", now)
    theirs = object.__new__(angle.AngleCalibration)
    theirs.load_calibration(known)
    # Where the motor should be nobody wants to know.
    theirs.mcu_pos_offset = 0.0
    theirs.mcu_stepper = type("", (), {"mcu_to_commanded_position": lambda *_: 0})()
    theirs.apply_calibration(seen)
    tape = {"from": "5.000001", "hertz": 2500, "calibrate": ", ".join(map(str, known))}
    out = made(tape, data)["table"]
    assert out[0] == "#time,angle" and len(out) == len(seen) + 1
    off = np.abs(numbers(out)[:, 1] - np.array([is_ for _, is_ in seen]))
    # Of 65,536ths of a turn, by how the sums are done.
    assert off.max() <= 1, off.max()


def main():
    first, count = (int(arg) for arg in (sys.argv[1:] + ["1", "20"])[:2])
    for seed in range(first, first + count):
        shakes(random.Random(f"shakes {seed}"))
        turns(random.Random(f"turns {seed}"))
    print(f"{count} accelerometers and {count} angle sensors: the same tables")


main()
