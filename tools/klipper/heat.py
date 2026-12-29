#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares how Print Secure looks after its heaters with how Klipper does.

    heat.py [first] [count]   heaters and readings made up from these seeds
    heat.py show <seed>       one of them, in more detail

Both get the same printer.cfg, the same readings on the pins of their thermistors, and are
asked for the same temperatures. Klipper is its own host software (`live.py`), Print Secure
`tools/motion-sim/src/bin/heat.rs`. Then have to be the same, at every reading: how hot it is,
how much power it gets, whether it counts as there; what is found wrong, and when; and the
settings that `PID_CALIBRATE` finds out.
"""

import json
import logging
import math
import os
import random
import subprocess
import sys
import tempfile

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
HEAT = os.environ.get("HEAT", os.path.join(ROOT, "target", "release", "heat"))
EVERY = 0.3
logging.disable(logging.CRITICAL)
BEGIN = 10.0
NAMES = ("extruder", "heater_bed")
SENSORS = {
    "EPCOS 100K B57560G104F": 100e3,
    "Generic 3950": 100e3,
    "ATC Semitec 104GT-2": 100e3,
    "ATC Semitec 104NT-4-R025H42G": 100e3,
    "SliceEngineering 450": 500e3,
    "TDK NTCG104LH104JT1": 100e3,
    "Honeywell 100K 135-104LAG-J01": 100e3,
    "NTC 100K MGB18-104F39050L32": 100e3,
}
# What is no thermistor.
AMPLIFIERS = ("AD595", "AD597", "AD8494", "AD8495", "AD8496", "AD8497", "PT100 INA826", "PT1000")
WRONG = {0: None, 1: "sensor", 2: "sensor", 3: "slow", 4: "slow"}


class Live:
    """Klipper, kept at hand to run one job after the other."""

    def __init__(self):
        self.process = subprocess.Popen(
            [sys.executable, os.path.join(HERE, "live.py"), KLIPPER],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )

    def run(self, **task):
        self.process.stdin.write(json.dumps(task) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())


def frame():
    """What a printer has besides."""
    text = "[printer]\nkinematics: cartesian\nmax_velocity: 300\nmax_accel: 3000\n"
    pins = iter(f"gpio{n}" for n in range(30))
    for name in (*(f"stepper_{a}" for a in "xyz"), "extruder"):
        text += (
            f"[{name}]\nstep_pin: {next(pins)}\ndir_pin: {next(pins)}\n"
            f"enable_pin: {next(pins)}\nrotation_distance: 40\nmicrosteps: 16\n"
        )
        if name != "extruder":
            text += f"endstop_pin: ^{next(pins)}\nposition_endstop: 0\nposition_max: 200\n"
    return text + "nozzle_diameter: 0.4\nfilament_diameter: 1.75\n"


class Made:
    """Two heaters, what they read and what is asked of them."""

    def __init__(self, seed):
        dice = random.Random(f"heat {seed}")
        self.config = frame()
        self.traces, self.asks, self.range = {}, [], {}
        count = dice.choice([400, 1000, 2500])
        self.tunes = dice.random() < 0.2
        columns = []
        for at, name in enumerate(NAMES):
            columns += self.heater(dice, name, at == 1, count)
        self.told = np.column_stack([columns[0], columns[2], columns[1], columns[3]])

    def heater(self, dice, name, is_bed, count):
        r = lambda a, b, d=3: round(dice.uniform(a, b), d)
        kind = dice.choice([*SENSORS, "mine", *AMPLIFIERS, "volts", "ohms"])
        low, high = dice.choice([0, 0, -10, 10]), 120 if is_bed else dice.choice([250, 300])
        text = "[heater_bed]\n" if is_bed else ""
        text += f"heater_pin: gpio{40 + is_bed}\nsensor_pin: analog{int(is_bed)}\n"
        own = kind in ("mine", "volts", "ohms")
        text += f"sensor_type: {kind + ' ' + name if own else kind}\n"
        self.range[name] = (low, high)
        text += f"min_temp: {low}\nmax_temp: {high}\n"
        pull_up = 4700
        volts = [5.0, 0.0]
        amplifies = kind in (*AMPLIFIERS, "volts") and kind != "PT1000"
        if amplifies and dice.random() < 0.5:
            volts = [dice.choice([3.3, 5.0, 6.6]), dice.choice([0.0, 0.1, -0.2])]
            text += f"adc_voltage: {volts[0]}\nvoltage_offset: {volts[1]}\n"
        if not amplifies and dice.random() < 0.3:
            pull_up = dice.choice([1000, 2200, 4700, 10000])
            text += f"pullup_resistor: {pull_up}\n"
        inline = 0
        if kind in (*SENSORS, "mine") and dice.random() < 0.15:
            inline = r(0, 60, 1)
            text += f"inline_resistor: {inline}\n"
        if dice.random() < 0.3:
            text += f"max_power: {r(0.2, 1)}\n"
        if dice.random() < 0.3:
            text += f"smooth_time: {dice.choice([0.1, 0.3, 0.5, 2.0, 4.0, r(0.05, 5)])}\n"
        if dice.random() < 0.25:
            text += "control: watermark\n"
            if dice.random() < 0.5:
                text += f"max_delta: {r(0.2, 5)}\n"
        else:
            ki = 0 if dice.random() < 0.05 else r(0.05, 5)
            text += f"control: pid\npid_kp: {r(5, 80)}\npid_ki: {ki}\npid_kd: {r(0, 1000)}\n"
        if dice.random() < 0.3:
            text += f"[verify_heater {name}]\n"
            for key, a, b in (
                ("max_error", 20, 400),
                ("check_gain_time", 5, 90),
                ("hysteresis", 1, 15),
                ("heating_gain", 0.5, 6),
            ):
                if dice.random() < 0.5:
                    text += f"{key}: {r(a, b, 1)}\n"
        if kind == "mine":
            # Klipper has to have read of it before.
            own = f"[thermistor mine {name}]\ntemperature1: 25\nresistance1: 100000\n"
            if dice.random() < 0.5:
                own += f"beta: {r(3500, 4400, 0)}\n"
            else:
                a, b = r(1300, 2000, 1), r(180, 280, 2)
                own += f"temperature2: 150\nresistance2: {a}\ntemperature3: 250\nresistance3: {b}\n"
            self.config = own + self.config
        if kind in ("volts", "ohms"):
            own = f"[adc_temperature {kind} {name}]\n"
            count_of, up = dice.choice([2, 3, 5, 12]), kind == "volts" or dice.random() < 0.5
            for i in range(count_of):
                part = (i if up else count_of - 1 - i) / (count_of - 1)
                bend = part + r(0.0, 0.3) * part * (1 - part)
                at = 0.3 + 2.5 * bend if kind == "volts" else 500 + 9000 * bend
                own += f"temperature{i + 1}: {round(-20 + 360 * i / (count_of - 1), 2)}\n"
                own += f"{'voltage' if kind == 'volts' else 'resistance'}{i + 1}: {at:.4f}\n"
            self.config = own + self.config
        self.config += text
        share = pin(self.config, name, pull_up, inline, volts)
        temps, asks = self.day(dice, is_bed, high, low, count)
        self.asks += [(i, name, to) for i, to in enumerate(asks) if not math.isnan(to)]
        shares = np.array([share(t) for t in temps])
        self.traces[name] = shares.tolist()
        return [shares, np.array(asks)]

    def day(self, dice, is_bed, high, low, count):
        """How hot it is each time, by something like a heater that does as it is asked, more
        or less, or that goes wrong."""
        asks = [math.nan] * count
        most = 0.8 * high
        gain, loss = (1.5, 0.008) if is_bed else (5.0, 0.013)
        gain *= dice.uniform(0.5, 1.6)
        noise = dice.choice([0, 0.02, 0.1, 0.5])
        now = seen = dice.choice([22.0, 22.0, dice.uniform(15, 40), dice.uniform(60, most)])
        target, power, temps = 0.0, 0.0, []
        when = dice.randrange(1, 12)
        fault = dice.choice([None] * 6 + ["off", "short", "loose", "weak", "spike", "slip"])
        begins = dice.randrange(count)
        tuned = None
        for i in range(count):
            if i == when and tuned is None:
                if self.tunes and dice.random() < 0.7:
                    target = tuned = round(dice.uniform(60, most), dice.choice([0, 1]))
                    asks[i] = -target
                else:
                    target = dice.choice([0, round(dice.uniform(low + 25, high), 1)])
                    asks[i] = target
                    when += dice.choice([dice.randrange(1, 60), dice.randrange(60, 700)])
            if tuned:
                # It swings from past the one to past the other.
                power = 1.0 if seen < tuned - 2.5 else 0.0 if seen >= tuned else power
            else:
                power = min(1.0, max(0.0, (target - seen) / 12 + 0.25 * bool(target)))
            on = 0.0 if fault == "loose" and i > begins else power
            on *= 0.15 if fault == "weak" and i > begins else 1.0
            for _ in range(3):
                now += (gain * on - loss * (now - 22)) * 0.1
                seen += (now - seen) * 0.1
            temp = seen + dice.gauss(0, noise)
            if i > begins:
                if fault == "off":
                    temp = -200.0
                elif fault == "short":
                    temp = 900.0
                elif fault == "spike" and i < begins + dice.randrange(1, 9):
                    temp = dice.choice([-200.0, 900.0])
                elif fault == "slip":
                    temp = 22 + (temp - 22) * math.exp(-(i - begins) / 100)
            temps.append(temp)
        return temps, asks


class Told:
    """What Klipper's own classes ask of a section."""

    def __init__(self, all):
        self.all = all

    def getfloat(self, key, *_, **__):
        return self.all[key]

    def get_name(self):
        return "it"


def pin(config, name, pull_up, inline, volts):
    """What a pin has at a temperature: Klipper's own sums, the other way round."""
    sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
    from extras import adc_temperature, thermistor
    from live import straight

    adc_temperature.LinearInterpolate = straight(adc_temperature.LinearInterpolate)

    name = section(config, name)["sensor_type"]
    kind = name.split()[0]
    if name in AMPLIFIERS or kind in ("volts", "ohms"):
        told = Told({"pullup_resistor": pull_up, "adc_voltage": volts[0], "voltage_offset": volts[1]})
        of, own = section(config, f"adc_temperature {name}"), []
        for i in range(1, 100):
            if f"temperature{i}" in of:
                at = of.get(f"voltage{i}", of.get(f"resistance{i}"))
                own.append((float(of[f"temperature{i}"]), float(at)))
        by_volts = {**dict(adc_temperature.DefaultVoltageSensors), **({name: own} if kind == "volts" else {})}
        by_ohms = {**dict(adc_temperature.DefaultResistanceSensors), **({name: own} if kind == "ohms" else {})}
        one = (
            adc_temperature.LinearVoltage(told, by_volts[name])
            if name in by_volts
            else adc_temperature.LinearResistance(told, by_ohms[name])
        )
        return lambda temp: min(1.0, max(0.0, one.calc_adc(temp)))
    known = os.path.join(KLIPPER, "klippy", "extras", "temperature_sensors.cfg")
    with open(known) as file:
        of = section(config, f"thermistor {name}") or section(file.read(), f"thermistor {name}")
    one = thermistor.Thermistor(pull_up, inline)
    if "beta" in of:
        names = ("temperature1", "resistance1", "beta")
        one.setup_coefficients_beta(*(float(of[key]) for key in names))
    else:
        points = [float(of[f"{what}{i}"]) for i in "123" for what in ("temperature", "resistance")]
        one.setup_coefficients(*points)

    def share(temp):
        return min(1.0, max(0.0, one.calc_adc(temp)))

    return share


def section(text, heading):
    inside, found = False, {}
    for line in text.splitlines():
        if line.startswith("["):
            inside = line.strip() == f"[{heading}]"
        elif inside and ":" in line and not line.startswith("#"):
            key, value = line.split(":", 1)
            found[key.strip()] = value.strip()
    return found


def notices(config, name, temps, targets):
    """When Klipper's own check would find that a heater does not do as it should, for each
    tenth of a second that its look, once a second, may begin at. `None` where it does not."""
    from types import SimpleNamespace as Any

    from extras.verify_heater import HeaterCheck

    said = section(config, f"verify_heater {name}")
    
    for tenth in range(10):
        one = object.__new__(HeaterCheck)
        never = object()
        one.heater_name = name
        one.printer = Any(invoke_shutdown=lambda _: None, get_reactor=lambda: Any(NEVER=never))
        one.hysteresis = float(said.get("hysteresis", 5))
        one.max_error = float(said.get("max_error", 120))
        one.heating_gain = float(said.get("heating_gain", 2))
        usual = 60 if name == "heater_bed" else 20
        one.check_gain_time = float(said.get("check_gain_time", usual))
        one.approaching_target = one.starting_approach = False
        one.last_target = one.goal_temp = one.error = 0.0
        one.goal_systime = math.inf
        found, now = None, tenth / 10
        while (at := int(now / EVERY + 1e-6)) < len(temps):
            one.heater = Any(get_temp=lambda _: (temps[at], targets[at]))
            if one.check_event(now) is never:
                found = now
                break
            now += 1.0
        yield found


def compare(live, seed, place, tell=False):
    """What is different, in words."""
    made = Made(seed)
    ours = os.path.join(place, "ours.cfg")
    theirs = os.path.join(place, "theirs.cfg")
    with open(ours, "w") as file:
        file.write(made.config + "[home_secure]\nfilament_path: 100\n")
    with open(theirs, "w") as file:
        file.write(made.config + "[mcu]\nserial: /dev/null\n")
    job = os.path.join(place, "none.gcode")
    open(job, "w").close()
    told, out = (os.path.join(place, name) for name in ("told.bin", "out.bin"))
    made.told.astype("<f8").tofile(told)
    done = subprocess.run([HEAT, ours, told, out], capture_output=True, text=True)
    if done.returncode:
        return [f"Print Secure: {done.stderr.strip()}"], 0
    us = np.fromfile(out, "<f8").reshape(-1, 2, 9)
    # A little before the reading that they count for.
    sets = [((i - 0.5) * EVERY, name, to) for i, name, to in made.asks]
    until = (len(us) + 2) * EVERY + BEGIN
    said = live.run(config=theirs, job=job, traces=made.traces, sets=sets, until=until)
    if len(said.get("reads", ())) < 2:
        return [f"Klipper: {said}"], 0
    wrong, count = [], 0
    stops = said["stopped"]
    # Once one of the two has stopped the printer nothing of the other counts any more.
    faults = us[:, :, 4]
    first = [np.flatnonzero(faults[:, i]) for i in range(2)]
    first = min((int(f[0]), i) for i, f in enumerate(first) if len(f)) if faults.any() else None
    ends = len(us)
    if first:
        ends = first[0]
    if stops:
        ends = min(ends, int((stops[0] - BEGIN) / EVERY))
    # Klipper looks once a second whether a heater does as it should, and this at the first
    # reading after a second. Which moment that is can make a difference of some seconds, or
    # decide whether a heater that just about does is found to: so whenever Klipper might
    # have looked will do.
    slow = []
    for i, name in enumerate(NAMES):
        slow.append(list(notices(made.config, name, us[:, i, 2], us[:, i, 8])))

    def might(at, i):
        """Whether Klipper might have stopped then, for that heater."""
        known = [t for t in slow[i] if t is not None]
        return known and min(known) - EVERY - 0.05 <= at <= max(known) + 1.05

    theirs = stops and ("sensor" if "ADC" in stops[1] else "slow")
    at = stops and stops[0] - BEGIN
    mine = first and WRONG[int(faults[first])]
    when = first and first[0] * EVERY
    alike = (theirs, mine) == ("sensor", "sensor") and abs(at - when) < 0.01
    # Klipper counts a reading or three out of range as how hot it is, which can be enough for
    # it to stop. Print Secure waits whether there are four.
    noise = any(
        ((of := said["reads"][name][: ends + 4]) and min(row[1] or 0 for row in of) < low - 1)
        or max(row[1] or 0 for row in of) > high + 1
        for name, (low, high) in made.range.items()
    )
    if noise and theirs == "slow":
        alike = True
    elif stops and theirs == "slow":
        if not any(might(at, i) for i in range(2)):
            wrong.append(f"Klipper stops at {at:.1f} s, where it should not: {slow}")
        alike = first and mine == "slow" and might(when, first[1])
        # It may have been late enough for what came next.
        alike = alike or any(None in times or max(times) >= (when or 0) for times in slow)
    elif first and mine == "slow" and (not stops or when < at):
        alike = might(when, first[1]) and (None in slow[first[1]] or stops)
    if (stops or first) and not alike:
        wrong.append(f"Klipper stops at {at} s ({theirs}), Print Secure at {when} s ({mine})")
    for i, name in enumerate(NAMES):
        rows = np.array(said["reads"][name], dtype=float)[:ends]
        # From a reading out of range on only what is found wrong counts: Klipper goes by the
        # first three of them, and Print Secure gives no power (docs/machine.md).
        low, high = made.range[name]
        bad = np.flatnonzero((rows[:, 1] < low) | (rows[:, 1] > high))
        rows = rows[: bad[0]] if len(bad) else rows
        mine = us[: len(rows), i]
        count += len(rows)
        for what, a, b, close in (
            ("reads", 0, 1, 0.01),
            ("power", 1, 2, 5e-3),
            ("smoothed", 2, 3, 0.01),
        ):
            off = np.abs(mine[:, a] - rows[:, b])
            # A thermistor that is nearly all of the resistance there is reads no better.
            many = (off > close).sum() > 2 + len(off) / 1000
            if len(off) and (many or off.max() > 5 * close):
                at = int(off.argmax())
                wrong.append(
                    f"{name}: {what} differs by up to {off.max():.4g}, at {at * EVERY:.1f} s: "
                    f"{mine[at, a]:.4f} and {rows[at, b]:.4f}; {(off > close).sum()} times"
                )
        # Nothing waits for one that is off.
        apart = np.flatnonzero((mine[:, 3] != rows[:, 4]) & (mine[:, 8] > 0))
        # Right at the edge the last digit counts.
        if len(apart) > 2 and not made.tunes:
            wrong.append(f"{name}: there or not differs {len(apart)} times, first at {apart[0] * EVERY:.1f} s")
        found = said["tuned"].get(name)
        settled = us[:, i, 5:8][np.flatnonzero(us[:, i, 5])]
        if noise:
            pass
        elif bool(found) != bool(len(settled)) and ends == len(us):
            wrong.append(f"{name}: tuned: Klipper {found}, Print Secure {settled[:1]}")
        elif found and len(settled) and not any(np.allclose(one, settled[0], rtol=2e-3) for one in found):
            wrong.append(f"{name}: tuned: Klipper {found}, Print Secure {settled[0]}")
        if tell:
            print(name, "asked for", [a for a in made.asks if a[1] == name])
            print("  tuned", found, settled[:1])
    if tell:
        print(made.config)
        print("Klipper stops", stops, "Print Secure", first)
    return wrong, count


def main():
    args = sys.argv[1:]
    live = Live()
    with tempfile.TemporaryDirectory() as place:
        if args[:1] == ["show"]:
            for line in compare(live, int(args[1]), place, tell=True)[0]:
                print(line)
            return 0
        first, count = (int(a) for a in (args + ["1", "300"][len(args) :])[:2])
        bad, rows = 0, 0
        for seed in range(first, first + count):
            wrong, looked = compare(live, seed, place)
            rows += looked
            if wrong:
                bad += 1
                print(f"seed {seed}:", *wrong, sep="\n    ")
    print(f"{count} pairs of heaters, {rows} readings: {bad} differ")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
