#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what a Palette 2 is told, and what the printer does when it asks for something, with Klipper's own
`palette2.py`.

    palettes.py [first] [count]    prints and what a Palette says to them, made up from these seeds

It takes `cargo build --release -p hs-macro --examples` and `tools/klipper/setup.sh`. See README.md.
"""

import logging
import os
import random
import subprocess
import sys

import greenlet

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
PALETTE = os.environ.get("PALETTE", os.path.join(ROOT, "target", "release", "examples", "palette"))
sys.path.insert(0, os.path.join(KLIPPER, "klippy"))
from extras import palette2  # noqa: E402

logging.disable(logging.CRITICAL)
REST = "[palette2]|serial: /dev/serial/by-id/usb-FTDI|[extruder]|min_extrude_temp: 170"
FILES = [("one.mcf.gcode", 1), ("two.gcode", 1), ("three.mcf.gcode", 1)]


class Refused(Exception):
    pass


class World:
    """Klipper around it, as much as that asks for, with a clock of its own."""

    NOW, NEVER = 0.0, 9e15
    command_error = config_error = error = Refused

    def __init__(self, own, events):
        self.own, self.out, self.time, self.timers = own, [], 0.0, []
        self.events, self.bytes, self.nozzle = events, b"", 20.0
        # Until when it moves.
        self.commands, self.moves, self.main = {}, 0.0, greenlet.getcurrent()

    # The reactor.
    def monotonic(self):
        return self.time

    def register_timer(self, call, at):
        self.timers.append([max(at, self.time), call, None])
        return self.timers[-1]

    def unregister_timer(self, timer):
        self.timers = [one for one in self.timers if one is not timer]

    def update_timer(self, timer, at):
        timer[0] = at

    def pause(self, until):
        """Everybody else goes on until then. A timer that waits steps aside, as with Klipper's greenlets."""
        if greenlet.getcurrent() is not self.main:
            self.main.switch(until)
            return self.time
        while True:
            if self.time > 1000:
                raise TimeoutError
            at = min([one[0] for one in self.timers] + [at for at, *_ in self.events[:1]], default=self.NEVER)
            if at > until:
                break
            self.time = max(self.time, at)
            while self.events and self.events[0][0] <= self.time:
                _, kind, what = self.events.pop(0)
                if kind == "P":
                    self.bytes += what.encode() + b"\n"
                else:
                    self.nozzle = float(what)
            for one in [one for one in self.timers if one[0] <= self.time]:
                if not any(one is it for it in self.timers):
                    continue
                runs = one[2] or greenlet.greenlet(one[1])
                again = runs.switch(self.time)
                one[2] = None if runs.dead else runs
                one[0] = max(again, self.time + 0.01)
        self.time = max(self.time, until)
        return self.time

    # The serial port.
    def read(self):
        one, self.bytes = self.bytes[:1], self.bytes[1:]
        return one

    def write(self, data):
        if data.strip():
            self.out.append("says " + data.decode().strip())

    def close(self):
        pass

    # Everything else.
    def get_printer(self):
        return self

    get_reactor = lookup = get_printer

    def load_object(self, *_):
        return self

    def lookup_object(self, *_):
        return self

    def get(self, key, default=None):
        return self.own.get(key, default)

    def getfloat(self, key, default=None, **_):
        value = self.own.get(key, default)
        return value if value is None else float(value)

    def getint(self, key, default=None, **_):
        return int(self.own.get(key, default))

    def register_command(self, name, call, desc=None):
        self.commands[name] = call

    def respond_info(self, _):
        pass

    def create_gcode_command(self, *_):
        pass

    def send_pause_command(self):
        self.out.append("does Pause")

    def send_resume_command(self):
        self.out.append("does Resume")

    def run_script(self, text):
        if text.startswith("SDCARD_PRINT_FILE FILENAME="):
            text = "print " + text.split("=")[1]
        if "G1 E" in text:
            piece, speed = (float(one[1:]) for one in text.split()[-2:])
            self.moves = self.time + piece / speed * 60
        if text != "CLEAR_PAUSE":
            self.out.append("does " + {"CANCEL_PRINT": "Cancel"}.get(text, text))

    def get_file_list(self, **_):
        return FILES

    def get_extruder(self):
        return self

    get_heater = get_extruder

    @property
    def can_extrude(self):
        return self.nozzle >= 170

    def check_busy(self, _):
        return self.moves, self.time, True


class Line:
    error = Refused

    def __init__(self, world, text):
        self.world, self.text = world, text

    def get_commandline(self):
        return self.text

    def get_command(self):
        return self.text.split()[0]

    def respond_info(self, _):
        pass


def theirs(own, lines):
    world = World({"serial": "/dev/x", **own}, sorted((at / 1000, kind, what) for at, kind, what in lines if kind != "G"))
    palette2.serial.Serial = lambda *_, **__: world
    it = palette2.Palette2(world)
    for at, kind, what in lines:
        if kind != "G":
            continue
        world.pause(at / 1000)
        try:
            world.commands[what.split()[0]](Line(world, what))
        except Refused as why:
            world.out.append(f"fails {why}")
    world.pause(max(world.time, lines[-1][0] / 1000) + 30)
    del it
    return world.out


def made_up(seed):
    r = random.Random(seed)
    own = {}
    for key, value in (("feedrate_splice", "0.5"), ("feedrate_normal", "0.9"), ("auto_load_speed", "3"),
                       ("auto_cancel_variation", "0.08")):
        if r.random() < 0.4:
            own[key] = value
    code = lambda: "".join(r.choice("0123456789abcdef") for _ in range(8))
    lines, at = [(0, "H", r.choice(["200", "20"]))], 1000
    job = ["PALETTE_CONNECT"] if r.random() < 0.95 else []
    if r.random() < 0.2:
        job += [r.choice(["PALETTE_CLEAR", "PALETTE_CUT", "PALETTE_SMART_LOAD"])]
    job += ["O21 D0014", f"O22 D{code()}", f"O23 D0001.{code()}", "O24 D0000", "O25 D1ffffff D0 D1ff0000 D0",
            "O26 D0003", "O27 D0002", "O28 D0001", "O29 D0000"]
    job += [f"O30 D{r.randrange(4)} D{code()}" for _ in range(r.randint(1, 4))]
    job += [f"O32 D{r.randrange(9)}{r.randrange(9)} D{code()}" for _ in range(r.randint(0, 2))]
    if r.random() < 0.8:
        job += ["O1 Dprint D0001"]
    for line in job:
        at += r.choice([10, 150, 900])
        lines.append((at, "G", line))
    end = at + 60_000
    for _ in range(r.randint(0, 4)):
        lines.append((r.randrange(at + 12_000, end), "G", r.choice(
            [f"O31 D{r.randrange(9)} L{code()}", "O31 D2 D3", "PALETTE_CUT", "O10 D4", "PALETTE_SMART_LOAD", "O9"])))
    # What it says does not hang on what it hears here.
    beats = r.choice([3000, 5000])
    lines += [(t, "P", "O99") for t in range(1500 + r.randrange(500), end + 20_000, beats)]
    asks = ["O20 D0", "O20 D0", "O20 D1", "O20 D1", "O20 D2", "O20 D4", "O20 D5", "O20 D8", "O34 D1 D100.5 D3",
            "O34 D1 D109.1 D3", "O34 D2 D97.0 D3", "O34 D1 D98", "O40", "O50 D9.0.9 D1", "O50", "O53 D1 D0", "O53 D1 D1",
            "O88 D1a", "O97 U0 D2", "O97 U0 D3", "O97 U39", "O97 U39 D-120", "O97 U39 D-14", "O97 U39 D0", "O97 U25 D0 D1",
            "O97 U25 D1 D1", "O97 U25 D0", "O100", "O102 D0", "O97 X1", "Connection Okay", "O20 D7"]
    for _ in range(r.randint(0, 25)):
        lines.append((r.randrange(at + 6000, end), "P", r.choice(asks)))
    return own, sorted(lines, key=lambda line: line[0])


def main():
    first, count = (int(one) for one in (sys.argv[1:] + ["1", "300"][len(sys.argv) - 1:]))
    wrong = fell = close = 0
    for seed in range(first, first + count):
        own, lines = made_up(seed)
        text = REST + "".join(f"|{key}: {value}" for key, value in own.items()).replace("|", "|", 1)
        text = text.replace("[palette2]", "[palette2]" + "".join(f"|{key}: {value}" for key, value in own.items()))
        text = text.split("|[extruder]")[0] + "|[extruder]|min_extrude_temp: 170"
        said = "\n".join([text] + [f"{at} {kind} {what}" for at, kind, what in lines]) + "\n"
        ours = subprocess.run([PALETTE], input=said, capture_output=True, text=True, check=True).stdout.splitlines()
        try:
            wanted = theirs(own, lines)
        except (TypeError, IndexError, TimeoutError):
            # It is asked for more than there is, and Klipper goes down with that, or it waits for ever.
            fell += 1
            continue
        # What it is told, and what the printer does, each in its order.
        def pick(all, kind):
            all = [one for one in all if one.startswith(kind) and one.strip() not in ("says", "says O99", "does G92 E0")]
            # How often it pushes hangs on when it looks, and what it was told last may have been that somebody is there.
            return [one for one, before in zip(all, ["", *all]) if one != before]

        ours = [one.replace("PAUSE", "Pause") for one in ours]
        kinds = [(pick(ours, kind), pick(wanted, kind)) for kind in ("says", "does", "fails")]
        if any(a != b for a, b in kinds) and all(set(a) == set(b) for a, b in kinds):
            # It is asked for two things within the tenth of a second in which it is told one.
            close += 1
        elif any(a != b for a, b in kinds):
            wrong += 1
            print(seed, own)
            print("  ", *lines, sep="\n   ")
            for kind in ("says", "does", "fails"):
                if pick(ours, kind) != pick(wanted, kind):
                    print("  ", kind, pick(ours, kind), pick(wanted, kind), sep="\n    ")
            print("   ours:", *ours, "   Klipper's:", *wanted, sep="\n    ")
    print(f"{count} prints, {wrong} differ, {close} in their order only, and {fell} that Klipper does not live through")
    sys.exit(wrong > 0 or 100 * close > count)


main()
