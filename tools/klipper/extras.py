#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what PrintSpool and Klipper do with what not every printer has.

    extras.py [first] [count]    printers and jobs made up from these seeds
    extras.py show <seed> [dir]  one of them, in more detail, and kept in a directory

More fans, pins, lights, servos and a chamber heater: `outputs.py` has the rest, and says how the
two are run and how a moment of one is found in the other. What is compared is what each pin is
told, and when; and every colour that the lights of a chain get, one byte after the other.
"""

import json
import os
import random
import re
import subprocess
import sys
import tempfile

import numpy as np

import printers
from compare import STEPS, without
from ways import head, ways
from heat import Live
from outputs import FAN, NOZZLE_FAN, PLACED, ROWS, Moments, fans, levels

SPARE = [55, 54, 56, 57, 1, 49, 9, 8, 7]
# The same pin by the name that Klipper's stand-in for a board has for it.
THERE = {str(pin): str(100 + i) for i, pin in enumerate(SPARE)}
THEIRS = {"gpio54": "analog2", "gpio55": "analog3"}
# A fan that cools is told of a small change only every 4.2 s, at other moments in the two; and
# how far apart the two may be, as what it goes by gets warm at slightly different moments.
# When the job begins on Klipper's clock.
WAITS = 12.25
# Klipper keeps a tenth of a second between two changes of a pin.
EARLY = 0.35
COOLS, SHARE = 4.5, 0.08


def for_klipper(config):
    """The same with the names of its stand-in's pins, of which the motors have the first."""
    for ours, theirs in THEIRS.items():
        config = config.replace(ours, theirs)
    return re.sub(r"(?<=gpio)\d+", lambda n: THERE.get(n[0], n[0]), config)


class Made:
    """A printer.cfg, a job, and which pin is whose."""

    def __init__(self, seed):
        dice = random.Random(f"extras {seed}")
        r = lambda a, b, d=3: round(dice.uniform(a, b), d)
        maybe = lambda share, text: text if dice.random() < share else ""
        speed, accel = dice.randint(80, 300), dice.randint(1500, 8000)
        config = printers.printer("corexy", speed, accel, z_speed=15, z_accel=300)
        config = config.replace("min_extrude_temp: 0\n", "")
        config += (
            "[heater_bed]\nheater_pin: gpio50\nsensor_type: Generic 3950\nsensor_pin: analog1\n"
            "control: pid\npid_kp: 54\npid_ki: 0.77\npid_kd: 948\nmin_temp: 0\nmax_temp: 110\n"
            "[heater_fan hotend]\npin: gpio52\n"
        )
        self.at = (120, 120, 10)
        pins = SPARE[:]
        dice.shuffle(pins)
        # A thermistor may be on two of them.
        pins = [n for n in pins if n not in (54, 55)]
        pin = lambda: f"{dice.choice(['', '', '!'])}gpio{pins.pop()}"
        self.asked, self.rules, self.cools, says = [], [], [], []
        number = lambda text: int(re.search(r"\d+", text)[0])
        chamber = dice.random() < 0.4
        if chamber:
            config += (f"[heater_generic chamber]\nheater_pin: {pin()}\nsensor_type: Generic 3950\n"
                       "sensor_pin: gpio54\nmin_temp: 0\nmax_temp: 80\n"
                       f"{dice.choice(['control: watermark', 'control: pid' + chr(10) + 'pid_kp: 60' + chr(10) + 'pid_ki: 1' + chr(10) + 'pid_kd: 300'])}\n")
        kinds = ["fan_generic", "fan_generic", "heater_fan", "controller_fan", "temperature_fan",
                 "output_pin", "output_pin", "pwm_cycle_time", "led", "servo", "servo", "multi"]
        dice.shuffle(kinds)
        for n, kind in enumerate(kinds):
            if len(pins) < 2:
                break
            name = f"{dice.choice(['a', 'my', 'the'])}_{kind}{n}"
            p = pin()
            own = f"[{kind} {name}]\npin: {p}\n"
            if kind == "fan_generic":
                own += maybe(0.4, f"max_power: {r(0.4, 1, 2)}\n")
                own += maybe(0.4, f"kick_start_time: {dice.choice([0, 0.3, 0.5])}\n")
                own += maybe(0.4, f"off_below: {r(0.05, 0.4, 2)}\n")
                says.append(lambda name=name: f"SET_FAN_SPEED FAN={name} SPEED={dice.choice([0, 1, r(0, 1.2, 2)])}")
                self.asked.append(number(p))
            elif kind == "heater_fan":
                heaters = ["extruder", "heater_bed", "extruder, heater_bed"] + ["chamber"] * chamber
                # The first that is the nozzle's is something else on this board: `hotend` is it.
                own += f"heater: {dice.choice(heaters)}\nheater_temp: {r(30, 70, 1)}\n"
                own += maybe(0.5, f"fan_speed: {r(0.3, 1, 2)}\n")
                self.rules.append(number(p))
            elif kind == "controller_fan":
                own += maybe(0.5, f"fan_speed: {r(0.5, 1, 2)}\n")
                own += maybe(0.6, f"idle_timeout: {dice.randint(1, 8)}\n")
                own += maybe(0.5, f"idle_speed: {r(0.2, 0.9, 2)}\n")
                own += maybe(0.5, "heater: heater_bed\n")
                self.rules.append(number(p))
            elif kind == "temperature_fan":
                if self.cools:
                    pins.append(number(p))
                    continue
                own += "sensor_type: Generic 3950\nsensor_pin: gpio55\nmin_temp: 0\nmax_temp: 90\n"
                own += f"target_temp: {r(22, 30, 1)}\n" + maybe(0.6, f"min_speed: {r(0, 0.5, 2)}\n")
                own += maybe(0.5, f"max_speed: {r(0.6, 1, 2)}\n")
                own += dice.choice(["control: watermark\nmax_delta: 1\n",
                                    f"control: pid\npid_kp: {r(10, 80, 1)}\npid_ki: {r(0.2, 4, 2)}\npid_kd: {r(1, 60, 1)}\n"])
                # Klipper does this as it reads the line, which is before the head gets there.
                says.append(lambda name=name: f"M400\nSET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN={name} "
                            f"TARGET={r(20, 35, 1)}")
                self.cools.append(number(p))
            elif kind in ("output_pin", "pwm_cycle_time"):
                pwm = kind != "output_pin" or dice.random() < 0.6
                scale = dice.choice([1, 255, 10]) if pwm else 1
                own += "pwm: True\n" if pwm and kind == "output_pin" else ""
                own += f"cycle_time: {r(0.01, 0.2)}\n" if pwm else ""
                own += f"scale: {scale}\n" if scale != 1 else ""
                own += maybe(0.5, f"value: {round(r(0, 1, 2) * scale, 2) if pwm else 1}\n")
                more = kind == "pwm_cycle_time" and dice.random() < 0.5
                says.append(lambda name=name, scale=scale, pwm=pwm, more=more:
                            f"SET_PIN PIN={name} VALUE={round(r(0, 1, 2) * scale, 2) if pwm else dice.choice([0, 1])}"
                            + (" CYCLE_TIME=0.05" if more else ""))
                self.asked.append(number(p))
            elif kind == "led":
                q = pin()
                own = f"[led {name}]\nred_pin: {p}\nwhite_pin: {q}\n" + maybe(0.5, f"initial_RED: {r(0, 1, 2)}\n")
                says.append(lambda name=name: f"SET_LED LED={name} RED={r(0, 1, 2)} WHITE={r(0, 1, 2)}")
                self.asked += [number(p), number(q)]
            elif kind == "servo":
                least, most = r(0.0005, 0.001, 5), r(0.0018, 0.0025, 5)
                own += f"minimum_pulse_width: {least}\nmaximum_pulse_width: {most}\nmaximum_servo_angle: {dice.choice([180, 270, 90])}\n"
                # Klipper thinks that it is off before it is told anything, wherever it began.
                own += maybe(0.4, f"initial_angle: {dice.randint(0, 90)}\n")
                later = "initial_angle" not in own
                says.append(lambda name=name, later=later: f"SET_SERVO SERVO={name} "
                            + dice.choice([f"ANGLE={dice.randint(-10, 300)}", f"WIDTH={r(0, 0.003, 5)}", *["WIDTH=0"] * later]))
                self.asked.append(number(p))
            else:
                q = pin()
                own = f"[multi_pin {name}]\npins: {p}, {q}\n[fan_generic {name}]\npin: multi_pin:{name}\n"
                says.append(lambda name=name: f"SET_FAN_SPEED FAN={name} SPEED={r(0, 1, 2)}")
                self.asked += [number(p), number(q)]
            config += own
        self.order = None
        if dice.random() < 0.6:
            count, self.order = dice.randint(1, 12), dice.choice(["GRB", "RGB", "GRBW", "BRG", "RGBW"])
            config += f"[neopixel chain]\npin: gpio42\nchain_count: {count}\ncolor_order: {self.order}\n"
            config += maybe(0.5, f"initial_RED: {r(0, 1, 2)}\ninitial_BLUE: {r(0, 1, 2)}\n")
            says.append(lambda: f"SET_LED LED=chain GREEN={r(0, 1, 2)} BLUE={r(0, 1, 2)} WHITE={r(0, 1, 2)}"
                        + (f" INDEX={dice.randint(1, count)}" if dice.random() < 0.6 else "")
                        + (" TRANSMIT=0" if dice.random() < 0.3 else ""))
            self.count = count
        self.config = config
        self.blocks = {"extruder": (6, 0.012), "heater_bed": (1.6, 0.005), "chamber": (1.2, 0.01)}
        fan = re.search(r"\[temperature_fan (\w+)\]", config)
        if fan:
            self.blocks[fan[1]] = (0.5, 0.01)
        job = printers.Job(dice, self.at, (10, 240))
        job.say(f"M104 S{dice.randint(185, 230)}")
        job.say(f"M140 S{dice.randint(40, 70)}")
        if chamber:
            job.say(f"SET_HEATER_TEMPERATURE HEATER=chamber TARGET={dice.randint(35, 50)}")
        # As without that nothing may come out of the nozzle.
        job.say("M109 S200")
        job.say("G4 P1000")
        for _ in range(dice.randint(5, 10)):
            dice.choice(printers.KINDS)(job, dice, speed)
            for _ in range(dice.choice([1, 2, 3]) if says else 0):
                job.say(dice.choice(says)())
            job.say("G4 P400" if dice.random() < 0.4 else "M118 what nobody knows")
        if dice.random() < 0.5:
            job.say("TURN_OFF_HEATERS")
            job.say("M84")
            job.say("G4 P9000")
        job.say(printers.REST)
        self.job = job.text()

    def theirs(self):
        """The same, in Klipper's own words for the pins of its stand-in."""
        config = without(self.config, "home_secure")
        at = config.index("[heater_bed]")
        config = config[:at] + for_klipper(config[at:])
        return config + "[mcu]\nserial: /dev/null\n[force_move]\nenable_force_move: True\n"


def alike(rows):
    """What differs by a rounding does not."""
    out = []
    for when, value in rows:
        out.append((when, out[-1][1] if out and abs(out[-1][1] - value) < 1e-5 else value))
    return out


def share_at(rows, at):
    times = [t for t, _ in rows]
    return rows[max(np.searchsorted(times, at, side="right") - 1, 0)][1]


def cooled(name, time, ours, theirs, ends):
    """Whether a fan that cools goes as fast at the same time."""
    ours, theirs = levels([(0.0, 0.0), *ours]), levels([(0.0, 0.0), *theirs])
    wrong = 0
    # What each knows from before the job is not the same, and is soon forgotten.
    grid = np.arange(time.them[0] + 20, time.them[-1], 0.5)
    for at in grid:
        low, high = time.when(at)
        near = [share_at(ours, t) for t in np.arange(low - COOLS, high + COOLS, 0.1)]
        them = share_at(theirs, at)
        wrong += not min(near) - SHARE <= them <= max(near) + SHARE
    if wrong > 0.02 * len(grid) + 1:
        return [f"{name}: {wrong} of {len(grid)} moments differ"]
    return []


def lights(made, time, told, theirs):
    """Whether the lights are told the same colours in the same order at the same time."""
    now, ours = [[0] * 4 for _ in range(made.count)], []
    for ms, light, *colour, shows in told:
        for i in range(made.count):
            if light in (0, i + 1):
                now[i] = colour
        if shows:
            wire = [one["RGBW".index(c)] for one in now for c in made.order]
            if not ours or ours[-1][1] != wire:
                ours.append((ms / 1000, wire))
    dark = [0] * (made.count * len(made.order))
    ours = [row for i, row in enumerate(ours) if i or row[1] != dark]
    theirs = [row for i, row in enumerate(theirs) if i or row[1] != dark]
    if [wire for _, wire in ours] != [wire for _, wire in theirs]:
        a, b = ([w for _, w in of] for of in (ours, theirs))
        at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        return [f"lights: {len(a)} and {len(b)} times, change {at} differs: {a[at:at + 1]}, Klipper {b[at:at + 1]}"]
    wrong = []
    for (us, _), (them, _) in zip(ours, theirs):
        if them is None:
            continue
        low, high = time.when(them)
        if us > 0 and not low - EARLY <= us <= high + FAN and them > 1:
            wrong.append(f"lights: change at {us:.3f} s, Klipper between {low:.3f} and {high:.3f}")
    return wrong


def compare(live, seed, place, tell=False):
    made = Made(seed)
    ours, theirs, name, steps, rows, slots = (
        os.path.join(place, n) for n in ("ours.cfg", "theirs.cfg", "job.gcode", "steps.bin", "out.bin", "slots.bin")
    )
    for path, text in ((ours, made.config), (theirs, made.theirs()), (name, made.job)):
        with open(path, "w") as file:
            file.write(text)
    if tell:
        print(made.config, made.job[:4000], sep="\n")
    blocks = [made.blocks[k] for k in ("extruder", "heater_bed", "chamber")]
    blocks.append(next((v for k, v in made.blocks.items() if "temperature_fan" in k), (0.5, 0.01)))
    done = subprocess.run(
        [STEPS, ours, name, steps, *map(str, made.at)],
        capture_output=True,
        text=True,
        env={**os.environ, "LOOK_AHEAD": "far", "OUTPUTS": rows, "SLOTS": slots, "HEAT_LATE": "4",
             "BLOCKS": ",".join(str(v) for pair in blocks for v in pair)},
    )
    if done.returncode:
        return [f"PrintSpool: {done.stderr.strip()[:300]}"]
    told = json.loads(done.stdout)
    if not told["done"]:
        return [f"PrintSpool: { {k: told[k] for k in ('done', 'ended')} }"]
    x, y, z = head(ways(made.config), told["stands"][:3], made.at)
    with open(name, "w") as file:
        file.write(f"SET_KINEMATIC_POSITION X={x:.9f} Y={y:.9f} Z={z:.9f}\nG90\n")
        file.write("G1 X{:.4f} Y{:.4f} Z{:.4f} F600\n".format(*made.at))
        file.write(f"G4 P12000\nG1 F1500\n{made.job}")
    out = np.fromfile(rows, "<f8").reshape(-1, len(ROWS))
    # When ours was switched on, by Klipper's clock, which waits a little before the job.
    said = live.run(config=theirs, job=name, blocks=made.blocks, began=WAITS - out[0, 0] / 1000)
    if said["result"] != "exit" or said["errors"] or said["stopped"]:
        return [f"Klipper: { {k: said.get(k) for k in ('result', 'errors', 'stopped', 'trace')} }"]
    time = Moments(made.job, list(zip(out[:, 0] / 1000, out[:, ROWS.index("at")])), said["lines"][PLACED:])
    pins = np.fromfile(slots, "<f8").reshape(-1, 1 + len(told["slots"]))
    ends = told["ends"] / 1000 - 0.001
    wrong = []
    for number, bits in [(n, bits) for bits in told["slots"] for n in SPARE if bits >> n & 1]:
        k = told["slots"].index(bits)
        us = [(t / 1000, v) for t, v in pins[:, [0, k + 1]].tolist() if t / 1000 < ends]
        them = said["pins"].get(f"gpio{THERE[str(number)]}", [])
        # Who begins as what: the job of ours begins later than its machine.
        us, them = alike([(0.0, us[0][1]), *us[1:]]), alike([tuple(row) for row in them])
        what = f"gpio{number}"
        if tell:
            print(what, levels(us)[:40], "\nKlipper", levels(them)[:40])
        if number in made.asked:
            if abs(us[0][1] - (them or [(0, 0.0)])[0][1]) > 2e-3:
                wrong.append(f"{what}: begins as {us[0]}, Klipper as {them[:1]}")
            # Klipper may say again what it is at.
            them = alike([us[0], *them[1:]])
            wrong += fans(what, time, us[1:], them[1:], FAN, EARLY, us[0][1])
        elif number in made.rules:
            # Its motors hold, and what goes by that goes, before its job begins.
            while len(them) > 1 and them[1][0] < time.them[0] + 1 and abs(us[0][1] - them[0][1]) > 2e-3:
                them = [(0.0, them[1][1]), *them[2:]]
            wrong += fans(what, time, us[1:], them[1:], NOZZLE_FAN, NOZZLE_FAN, us[0][1])
        elif number in made.cools:
            wrong += cooled(what, time, us, them, ends)
    if made.order:
        wrong += lights(made, time, told["colours"], said["lights"])
        if tell:
            print("lights", told["colours"][:20], "\nKlipper", said["lights"][:10])
    return wrong


def main():
    args = sys.argv[1:]
    live = Live()
    if args[:1] == ["show"]:
        with tempfile.TemporaryDirectory() as place:
            for line in compare(live, int(args[1]), (args + [place])[2], tell=True):
                print("WRONG", line)
        return 0
    first, count = (int(a) for a in (args + ["1", "100"][len(args) :])[:2])
    bad = 0
    with tempfile.TemporaryDirectory() as place:
        for seed in range(first, first + count):
            try:
                wrong = compare(live, seed, place)
            except Exception as why:  # noqa: BLE001
                wrong = [f"{type(why).__name__}: {why}"]
            if wrong:
                bad += 1
                print(f"seed {seed}:", *(w[:500] for w in wrong), sep="\n    ", flush=True)
    print(f"{count} jobs with more fans, pins, lights and the like. {bad} differ")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
