#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what Print Secure and Klipper do with everything that is not a motor's step.

    outputs.py [first] [count]    printers and jobs made up from these seeds
    outputs.py show <seed> [dir]  one of them, in more detail, and kept in a directory

Both get the same printer.cfg and G-code, and heaters that get hot alike. Klipper runs as on a
printer, only with a clock that is not real (`live.py`), and Print Secure on simulated pins.
What is compared:

- the part's fan and the nozzle's: how fast, and when;
- the heaters: what they are asked to be, in which order, and how long a job waits for them;
- when the motors are switched off;
- how long `G4` takes.

When each move of the job begins, which `compare.py` has shown to be the same but for that, says
which moment of one is which of the other.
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
from compare import ROOT, STEPS, without
from ways import head, ways
from heat import Live

ROWS = ("ms", "fan", "nozzle_fan", "power", "bed_power", "heat", "bed", "to", "bed_to", "holds",
        "at", "heating")
# In seconds: how late a fan may be, as it is seen to ten times a second, and how far apart the
# nozzle's fans may be, as Klipper looks once a second, and heats a little later.
FAN, NOZZLE_FAN = 0.2, 1.6
# What is over sooner than this one of the two may not see, as when a job changes its mind.
QUICK = 0.25
# How soon Print Secure sees that a heater is there: at its next reading, or the one after if it
# is so by a hair.
LOOK = 0.65
# How far ahead of the head Klipper reads a job, where it waits for heat. And once its motors have
# stood still it reads some of the job before they go on, which takes it up to a second.
# What it says after a wait is when it last looked, and a quarter of a second.
AHEAD, BUFFER, SOONER = 2.6, 1.15, 0.85
# And with `G4`: to be shorter than what the motors are behind for the shaping is not possible.
DWELL = 0.07
PLACED = 5
MOTORS = 0.35
# How often a heater is read, and what each side calls the two.
STEP = 0.3
HEATERS = ("extruder", "heat"), ("heater_bed", "bed")


def made_up(seed):
    """A printer.cfg, where to begin, a job, and how its heaters behave."""
    dice = random.Random(f"outputs {seed}")
    r = lambda a, b, d=3: round(dice.uniform(a, b), d)
    kinematics = dice.choice(["cartesian", "corexy", "delta"])
    speed, accel = dice.randint(80, 400), dice.randint(1500, 10000)
    delta = kinematics == "delta"
    config = printers.printer(
        kinematics,
        speed,
        accel,
        z_speed=speed if delta else 15,
        z_accel=accel if delta else 300,
        shapers=dice.choice([None, ("mzv", 60, 45, 0.1)]),
        advance=dice.choice([0, 0.04]),
    ).replace("min_extrude_temp: 0\n", "")
    config += (
        "[heater_bed]\nheater_pin: gpio50\nsensor_type: Generic 3950\nsensor_pin: analog1\n"
        "control: pid\npid_kp: 54\npid_ki: 0.77\npid_kd: 948\nmin_temp: 0\nmax_temp: 110\n"
    )
    config += "[fan]\npin: gpio51\n"
    if dice.random() < 0.3:
        config += f"max_power: {r(0.4, 1, 2)}\n"
    if dice.random() < 0.4:
        config += f"kick_start_time: {dice.choice([0, 0.3, 0.5, 1.0])}\n"
    if dice.random() < 0.4:
        config += f"off_below: {r(0.05, 0.4, 2)}\n"
    # Without one Klipper has none, and Print Secure does as if.
    config += "[heater_fan hotend]\npin: gpio52\n"
    if dice.random() < 0.4:
        config += f"heater_temp: {r(30, 90, 1)}\n"
    if dice.random() < 0.4:
        config += f"fan_speed: {r(0.3, 1, 2)}\n"
    if dice.random() < 0.3:
        config += f"max_power: {r(0.5, 1, 2)}\nshutdown_speed: 0\n"
    if dice.random() < 0.3:
        config += f"kick_start_time: {dice.choice([0, 0.5])}\n"
    blocks = {
        "extruder": (r(4, 9), r(0.01, 0.016, 4)),
        "heater_bed": (r(1.0, 2.0), r(0.004, 0.007, 4)),
    }
    at = (0, 0, 10) if delta else (120, 120, 10)
    job = printers.Job(dice, at, (-60, 60) if delta else (10, 240))
    nozzle, bed = dice.randint(185, 250), dice.randint(40, 80)
    begins = [
        [f"M140 S{bed}", f"M104 S{nozzle}", f"M190 S{bed}", f"M109 S{nozzle}"],
        [f"M190 S{bed}", f"M109 S{nozzle}"],
        [f"M104 S150", f"M190 S{bed}", f"M109 S{nozzle}"],
        [f"M109 S{nozzle}"],
        [f"SET_HEATER_TEMPERATURE HEATER=extruder TARGET={nozzle}",
         f"TEMPERATURE_WAIT SENSOR=extruder MINIMUM={nozzle - 5}"],
    ]
    for line in dice.choice(begins):
        job.say(line)
    for _ in range(dice.randint(4, 9)):
        dice.choice(printers.KINDS)(job, dice, speed)
        for _ in range(dice.choice([1, 1, 2])):
            what = dice.randrange(12)
            if what < 4:
                job.say(f"M106 S{dice.choice([0, 255, dice.randint(1, 255), r(1, 255, 2)])}")
            elif what == 4:
                job.say(dice.choice(["M107", "M106", "M106 S300", "M106 P0 S100"]))
            elif what == 5:
                nozzle = max(185, min(260, nozzle + dice.randint(-15, 15)))
                job.say(f"M104 S{nozzle}")
            elif what == 6:
                nozzle = max(185, min(260, nozzle + dice.randint(-15, 15)))
                job.say(f"M109 S{nozzle}")
            elif what == 7:
                bed = max(35, min(90, bed + dice.randint(-8, 8)))
                job.say(f"{dice.choice(['M140', 'M190'])} S{bed}")
            elif what == 8:
                job.say(f"G4 {dice.choice(['P20', 'P333', 'P1500', 'P1000', 'P75.5'])}")
            elif what == 9:
                job.say(f"TEMPERATURE_WAIT SENSOR=extruder MINIMUM={nozzle - 25}")
            elif what == 10:
                job.say(f"SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET={bed}")
            else:
                job.say("M400")
        # Fans that change while the head goes on, and some room for that.
        job.say("G4 P400" if dice.random() < 0.3 else "M118 what nobody knows")
    dice.choice(printers.KINDS)(job, dice, speed)
    ends = dice.randrange(4)
    if ends < 3:
        job.say(dice.choice(["M107", "M106 S0"]))
        job.say(dice.choice(["TURN_OFF_HEATERS", "M104 S0\nM140 S0"]))
    if ends < 2:
        job.say(dice.choice(["M84", "M18", "M84 X Y E"]))
    # Time to see what comes of it.
    job.say(printers.REST)
    return config, at, job.text(), blocks


class Moments:
    """Which moment of one is which of the other, by when each move of the job begins."""

    def __init__(self, job, ours, theirs):
        """`ours` is how many bytes of the job are done, or being done, since when; `theirs`
        when all is done that comes before each line."""
        ends, at = [], 0
        for line in job.splitlines(keepends=True):
            at += len(line)
            ends.append(at)
        moves = [i for i, line in enumerate(job.splitlines()) if re.match(r"G[0123] .*[XYZE]", line)]
        reached = np.maximum.accumulate([a for _, a in ours])
        when = np.array([t for t, _ in ours])
        # Both begin.
        self.lines, self.them, self.us = [0], [theirs[0]], [when[0]]
        for i in moves:
            k = np.searchsorted(reached, ends[i])
            # What is over within a millisecond was not seen.
            if k < len(when) and reached[k] == ends[i]:
                self.lines.append(i)
                self.them.append(theirs[i])
                self.us.append(when[k])
        self.them, self.us = np.array(self.them), np.array(self.us)
        self.ends, self.reached, self.seen, self.theirs = ends, reached, when, theirs

    def waits(self, waits, heating):
        """The lines that wait for heat, with from when to when Print Secure waited for those
        that come right after each other: it says which line it is at once they are all done."""
        them, before = [], 0
        for i in waits:
            done = min(np.searchsorted(self.reached, self.ends[i]), len(self.seen) - 1)
            if them and them[-1][2] == done:
                them[-1][0].append(i)
                continue
            on = [k for k in range(before, done) if heating[k]]
            # There may be a `G4` before or after it.
            them.append([[i], on[0] if on else done, done, on[-1] + 1 if on else done])
            before = done
        return [(of, float(self.seen[a]), float(self.seen[b])) for of, a, _, b in them]

    def when(self, at):
        """Between when ours has to do what Klipper does then."""
        # A fan's change can be told from the move that follows it right away only so well.
        first = max(np.searchsorted(self.them, at - 0.15, side="right") - 1, 0)
        last = np.searchsorted(self.them, at + 0.15, side="right")
        more = (self.us - self.them)[first : last + 1]
        return at + more.min(), at + more.max()


def levels(rows):
    """Only when something changes."""
    out = []
    for when, value in rows:
        if not out or abs(out[-1][1] - value) > 1e-9:
            out.append((when, value))
    return out


def lasting(rows, quick=QUICK):
    """Only what stays for a while."""
    ends = [t for t, _ in rows[1:]] + [np.inf]
    return levels([(t, v) for (t, v), end in zip(rows, ends) if end - t >= quick])


def fans(name, steps, ours, theirs, late, close, begin=0.0):
    """Whether a fan does the same at the same time."""
    ours, theirs = levels([(0.0, begin), *ours]), levels([(0.0, begin), *theirs])
    alike = lambda: len(ours) == len(theirs) and all(
        abs(a - b) <= 2e-3 for (_, a), (_, b) in zip(ours, theirs)
    )
    # What takes about as long as that only one of the two may count as over sooner.
    for quick in (QUICK, 2.2 * QUICK):
        if alike():
            break
        ours, theirs = lasting(ours, quick), lasting(theirs, quick)
        # What one did not see may have been worth a kick to the other, of a second at most.
        late, close = late + 1, close + 1
    if not alike():
        values = [[round(v, 3) for _, v in of] for of in (ours, theirs)]
        return [f"{name}: {values[0]}, Klipper {values[1]}"]
    wrong = []
    for (us, value), (them, _) in zip(ours[1:], theirs[1:]):
        low, high = steps.when(them)
        if not low - close <= us <= high + late:
            wrong.append(
                f"{name}: goes to {value:.3f} at {us:.3f} s, Klipper between {low:.3f} and {high:.3f}"
            )
    return wrong


class Heat:
    """How hot a heater said that it is, and when it was there, by Klipper's own rule. That a
    `Heater` finds the same, given the same readings, is what `heat.py` shows."""

    def __init__(self, rows):
        rows = levels(rows)
        first = rows[1][0] if len(rows) > 1 else 0.0
        times, temps = np.array(rows).T
        self.at = np.arange(first % STEP, times[-1] + 60, STEP)
        self.temp = temps[np.maximum(np.searchsorted(times, self.at + 0.05, side="right") - 1, 0)]
        # What was read, from what that was smoothed to, and how fast that changes.
        read = np.diff(self.temp, prepend=self.temp[0]) / STEP
        read[1:] += self.temp[:-1]
        read[0] = self.temp[0]
        self.slope = np.zeros(len(read))
        for i in range(1, len(read)):
            self.slope[i] = self.slope[i - 1] * (1 - STEP) + read[i] - read[i - 1]

    def there(self, wanted, at_least):
        if at_least:
            return self.temp >= wanted
        return (abs(self.temp - wanted) <= 1) & (abs(self.slope) <= 0.1)

    def until(self, there, begins, looks):
        """When it is there, for one that begins to look then, and looks so often."""
        i = np.searchsorted(self.at, begins + looks * np.arange(round(1000 / looks)), side="right") - 1
        i = i[i < len(there)]
        found = np.flatnonzero(there[np.maximum(i, 0)])
        return begins + looks * found[0] if len(found) else np.inf


def waits_for(line):
    """The heater that a line waits for, how hot, and whether hotter will do."""
    if found := re.match(r"M(109|190) S([\d.]+)", line):
        return {"109": "extruder", "190": "heater_bed"}[found[1]], float(found[2]), False
    if found := re.match(r"TEMPERATURE_WAIT SENSOR=(\w+) MINIMUM=([\d.]+)", line):
        return found[1], float(found[2]), True
    return None


def compare(live, seed, place, tell=False):
    """What is different, in words, and how much longer each wait took."""
    config, at, job, blocks = made_up(seed)
    ours, theirs = (os.path.join(place, name) for name in ("ours.cfg", "theirs.cfg"))
    with open(ours, "w") as file:
        file.write(config)
    with open(theirs, "w") as file:
        file.write(without(config, "home_secure"))
        file.write("[mcu]\nserial: /dev/null\n[force_move]\nenable_force_move: True\n")
    name, steps, rows = (os.path.join(place, n) for n in ("job.gcode", "steps.bin", "out.bin"))
    with open(name, "w") as file:
        file.write(job)
    done = subprocess.run(
        [STEPS, ours, name, steps, *map(str, at)],
        capture_output=True,
        text=True,
        env={**os.environ, "LOOK_AHEAD": "far", "OUTPUTS": rows, "HEAT_LATE": "4", "BLOCKS": ",".join(
            map(str, (*blocks["extruder"], *blocks["heater_bed"])))},
    )
    if done.returncode:
        return [f"Print Secure: {done.stderr.strip()[:300]}"], []
    told = json.loads(done.stdout)
    if not told["done"]:
        return [f"Print Secure: {told}"], []
    x, y, z = head(ways(config), told["stands"][:3], at)
    with open(name, "w") as file:
        # So many lines more: `PLACED`.
        file.write(f"SET_KINEMATIC_POSITION X={x:.9f} Y={y:.9f} Z={z:.9f}\nG90\n")
        file.write("G1 X{:.4f} Y{:.4f} Z{:.4f} F600\n".format(*at))
        # Until Klipper has had a reading or two.
        file.write(f"G4 P12000\nG1 F1500\n{job}")
    said = live.run(config=theirs, job=name, blocks=blocks)
    if said["result"] != "exit" or said["errors"] or said["stopped"]:
        return [f"Klipper: { {k: said.get(k) for k in ('result', 'errors', 'stopped')} }"], []
    out = np.fromfile(rows, "<f8").reshape(-1, len(ROWS))
    of = {name: out[:, i] for i, name in enumerate(ROWS)}
    of["ms"] = of["ms"] / 1000
    of = {name: values.tolist() for name, values in of.items()}
    wrong = []
    pairs = lambda name: list(zip(of["ms"], of[name]))
    # Klipper has some lines before the job.
    time = Moments(job, pairs("at"), said["lines"][PLACED:])
    # A finished job switches all of it off by itself, which Klipper leaves to the job.
    ends = told["ends"] / 1000 - 0.001
    fan = [(t, v) for t, v in pairs("fan") if t < ends]
    wrong += fans("the part's fan", time, fan, said["fan"], FAN, FAN)
    nozzle = [(t, v) for t, v in pairs("nozzle_fan") if t < ends]
    wrong += fans("the nozzle's fan", time, nozzle, said["nozzle_fan"], NOZZLE_FAN, NOZZLE_FAN)
    for mine, which in (("to", "extruder"), ("bed_to", "heater_bed")):
        a = [v for t, v in levels([(0, 0.0), *pairs(mine)]) if t < ends]
        b = [v for _, v in levels([(0, 0.0)] + [(t, v) for t, n, v in said["targets"] if n == which])]
        # What is changed again before the head gets there is not seen on one of the two.
        if not np.allclose(a[-1:], b[-1:]) or not set(np.round(a, 2)) <= set(np.round(b, 2)):
            wrong.append(f"{which}: asked to be {a}, Klipper {b}")
    offs = [t for t, _, on in said["enable"] if not on]
    lets = [t for t, v in levels(pairs("holds")) if not v and t < ends + 1]
    if bool(offs) != bool([t for t in lets if t < ends]):
        wrong.append(f"motors: off at {lets}, Klipper at {offs}")
    elif offs:
        low, high = time.when(offs[0])
        if not low - MOTORS <= lets[0] <= high + MOTORS:
            wrong.append(f"motors: off at {lets[0]:.3f}, Klipper between {low:.3f} and {high:.3f}")
    ours_heat = {which: Heat(pairs(name)) for which, name in HEATERS}
    theirs_heat = {which: Heat([(r[0], r[3]) for r in said["reads"][which]]) for which, _ in HEATERS}
    waits, lines = [], job.splitlines()
    held = np.zeros((len(lines) + 1, 2))
    waiting = [i for i, line in enumerate(lines) if waits_for(line)]
    for group, a, b in time.waits(waiting, of["heating"]):
        held[group[0], 0] = b - a
        # What it decides is seen at the pins only a little later, or after a `G4`.
        rest = re.match(r"G4 P([\d.]+)", lines[group[-1] + 1])
        soon, now, them = a - 0.2 - (float(rest[1]) / 1000 if rest and a == b else 0), a, 0.0
        for i in group:
            which, wanted, at_least = waits_for(lines[i])
            there = ours_heat[which].there(wanted, at_least)
            soon, now = (ours_heat[which].until(there, at, 0.1) for at in (soon, now))
            # Klipper reads a line before the head is there, and looks once a second from then on.
            c, d = time.theirs[i : i + 2]
            held[i, 1] = d - c
            them += d - c
            heat = theirs_heat[which]
            there = heat.there(wanted, at_least)
            due = [heat.until(there, c - early, 1.0) for early in np.arange(0, AHEAD, 0.1)]
            if not min(due) - SOONER <= d <= max(max(due), c) + BUFFER:
                wrong.append(f"{lines[i]}: Klipper waits from {c:.3f} s to {d:.3f}, and it is "
                             f"there between {min(due):.3f} and {max(due):.3f}")
        said_so = ", ".join(lines[i] for i in group)
        waits.append((said_so, round(a, 3), b - a, them))
        if not min(soon, now) - LOOK <= b <= max(soon, now) + LOOK:
            wrong.append(f"{said_so} waits from {a:.3f} s to {b:.3f}, and it is there at {now:.3f}")
    for i, (k, n) in enumerate(zip(time.lines, time.lines[1:])):
        us, them = (float(of[i + 1] - of[i]) for of in (time.us, time.them))
        rests = held[k:n].sum(axis=0)
        more = (us - rests[0]) - (them - rests[1])
        if not -BUFFER - SOONER * bool(rests[1]) <= more <= DWELL:
            wrong.append(f"takes {us - rests[0]:.3f} s at {time.us[i]:.1f} s but for the heaters, "
                         f"Klipper {them - rests[1]:.3f} s")
    if tell:
        print(config, job[:6000], sep="\n")
        print("fan", levels(fan), "\nKlipper", said["fan"])
        print("nozzle fan", levels(nozzle), "\nKlipper", said["nozzle_fan"])
        print("targets", levels(pairs("to")), levels(pairs("bed_to")), "\nKlipper", said["targets"])
        print("motors", levels(pairs("holds")), "\nKlipper", said["enable"])
        print("waits", waits)
    return wrong, waits


def main():
    args = sys.argv[1:]
    live = Live()
    if args[:1] == ["show"]:
        with tempfile.TemporaryDirectory() as place:
            for line in compare(live, int(args[1]), (args + [place])[2], tell=True)[0]:
                print("WRONG", line)
        return 0
    first, count = (int(a) for a in (args + ["1", "100"][len(args) :])[:2])
    bad, all_waits = 0, []
    with tempfile.TemporaryDirectory() as place:
        for seed in range(first, first + count):
            try:
                wrong, waits = compare(live, seed, place)
            except Exception as why:  # noqa: BLE001
                wrong, waits = [f"{type(why).__name__}: {why}"], []
            all_waits += waits
            if wrong:
                bad += 1
                print(f"seed {seed}:", *(w[:400] for w in wrong), sep="\n    ", flush=True)
    more = np.array([ours - theirs for _, _, ours, theirs in all_waits] or [0.0])
    print(f"{count} jobs, {len(all_waits)} waits: Print Secure's are longer by {more.mean():+.2f} s"
          f" on average, between {more.min():+.2f} and {more.max():+.2f} s. {bad} jobs differ")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
