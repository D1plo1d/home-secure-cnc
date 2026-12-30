#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares where an axis is by where its motor stands in a round of its magnets with Klipper's own `endstop_phase.py`,
and what `ENDSTOP_PHASE_CALIBRATE` makes of that.

    phases.py [first] [count]    `[endstop_phase stepper_z]` sections made up from these seeds

It takes `cargo build --release -p hs-macro --examples` and `tools/klipper/setup.sh`. See README.md.
"""

import os
import random
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
PHASE = os.environ.get("PHASE", os.path.join(ROOT, "target", "release", "examples", "phase"))
sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
from extras import endstop_phase  # noqa: E402

REST = """[printer]|kinematics: cartesian|max_velocity: 300|max_accel: 3000|max_z_velocity: 15|max_z_accel: 100
[stepper_x]|rotation_distance: 40|microsteps: 16|endstop_pin: ^PA0|position_endstop: 0|position_max: 200
[stepper_y]|rotation_distance: 40|microsteps: 16|endstop_pin: ^PA1|position_endstop: 0|position_max: 200
[heater_bed]|sensor_type: EPCOS 100K B57560G104F|control: watermark|min_temp: 0|max_temp: 110
[extruder]|microsteps: 16|rotation_distance: 7.8|nozzle_diameter: 0.4|sensor_type: EPCOS 100K B57560G104F|control: watermark|min_temp: 0|max_temp: 250
[home_secure]|filament_path: 60""".replace("\n", "|")


class Refused(Exception):
    pass


class Printer:
    command_error = Refused

    def __init__(self):
        self.said = []

    def register_event_handler(self, *_):
        pass

    def get_start_args(self):
        return {}

    def load_object(self, *_):
        pass

    def lookup_object(self, name, *usual):
        return self if name == "gcode" else usual[0]

    def respond_info(self, text):
        self.said.append(text)

    def register_command(self, *_, **__):
        pass


class Config:
    """As much of Klipper's own as `endstop_phase.py` asks for."""

    error = Refused

    def __init__(self, printer, name, all):
        self.printer, self.name, self.all = printer, name, all

    def get_printer(self):
        return self.printer

    def get_name(self):
        return self.name

    def getsection(self, name):
        return Config(self.printer, name, self.all)

    def get(self, key, usual=None, **_):
        return self.all[self.name].get(key, usual)

    def getint(self, key, usual=None, **_):
        return int(self.get(key, usual))

    def getfloat(self, key, usual=None, **_):
        value = self.get(key, usual)
        return value if value is None else float(value)

    def getboolean(self, key, usual=None, **_):
        return str(self.get(key, usual)) == "True"

    def getintlist(self, key, sep, count):
        return [int(one) for one in self.get(key).split(sep)]


class Rail:
    def __init__(self, end):
        self.position_endstop = end

    def get_homing_info(self):
        return self


def theirs(motor, own, seen):
    printer = Printer()
    all = {"stepper_z": motor, "endstop_phase stepper_z": own}
    endstop_phase.stepper.parse_step_distance = lambda config: (
        config.getfloat("rotation_distance"), 200 * config.getint("microsteps"))
    try:
        phase = endstop_phase.EndstopPhase(Config(printer, "endstop_phase stepper_z", all))
    except Refused:
        return None, None
    phase.phase_calc.lookup_tmc()
    rail, offs = Rail(float(motor["position_endstop"])), []
    for at in seen:
        off = phase.align_endstop(rail)
        try:
            offs.append(off + phase.get_homed_offset(None, at))
        except Refused:
            offs.append(None)
    stats = endstop_phase.EndstopPhases(Config(printer, "endstop_phase", all))
    return offs, stats.generate_stats("stepper_z", phase.phase_calc) + tuple(printer.said)


def is_between(case, off):
    """Whether the switch is just between two whole steps, so that a hair says which of them is zero."""
    motor, own, _ = case
    whole = float(motor["rotation_distance"]) / 200
    past = float(motor["position_endstop"]) / whole % 1
    return "endstop_align_zero" in own and abs(past - 0.5) < 1e-6 and abs(abs(off) - whole) < 2e-6


def made_up(seed):
    r = random.Random(seed)
    microsteps = r.choice([4, 8, 16, 32, 64, 128, 256])
    phases = microsteps * 4
    motor = {
        "rotation_distance": r.choice(["8", "2", "40", "1.6"]), "microsteps": str(microsteps),
        "position_endstop": "%.3f" % r.uniform(-1, 1.5), "position_max": "200",
    }
    step = float(motor["rotation_distance"]) / 200 / microsteps
    own = {}
    if r.random() < 0.6:
        of = r.choice([phases, 64, 1024])
        own["trigger_phase"] = "%d/%d" % (r.randrange(of), of)
    if r.random() < 0.5:
        own["endstop_accuracy"] = "%.7f" % ((r.randrange(phases) + 0.6) * step)
    if r.random() < 0.5:
        own["endstop_align_zero"] = "True"
    if not own:
        own["endstop_align_zero"] = "False"
    middle, wide = r.randrange(phases), r.choice([1, 3, phases // 4, phases])
    return motor, own, [(middle + r.randint(-wide, wide)) % phases for _ in range(r.randint(1, 12))]


def main():
    first, count = (int(one) for one in (sys.argv[1:] + ["1", "300"][len(sys.argv) - 1:]))
    cases = [made_up(seed) for seed in range(first, first + count)]
    text = ""
    for motor, own, seen in cases:
        lines = ["[stepper_z]", "endstop_pin: ^PA2", "position_min: -5"] + [f"{key}: {value}" for key, value in motor.items()]
        lines += ["[endstop_phase stepper_z]"] + [f"{key}: {value}" for key, value in own.items()]
        text += "|".join(lines) + "|" + REST + "\n" + " ".join(map(str, seen)) + "\n"
    said = subprocess.run([PHASE], input=text, capture_output=True, text=True, check=True).stdout.splitlines()
    wrong = 0
    for number, (case, offs, best) in enumerate(zip(cases, said[::2], said[1::2])):
        wanted, stats = theirs(*case)
        if offs == "refused" or wanted is None:
            is_same = offs == "refused" and wanted is None and "endstop_accuracy" in best
        else:
            ours = [None if one == "no" else float(one) for one in offs.split()]
            is_same = len(ours) == len(wanted) and all(
                (a is None) == (b is None) and (a is None or abs(a - b) < 2e-6 or is_between(case, a - b))
                for a, b in zip(ours, wanted))
            at, of, low, high = best.split()
            is_same &= stats == (int(at), int(of), f"stepper_z: trigger_phase={at}/{of} (range {low} to {high})")
        if not is_same:
            wrong += 1
            print(first + number, *case, offs, wanted, best, stats, sep="\n  ")
    print(f"{count} machines, {wrong} differ")
    sys.exit(wrong > 0)


main()
