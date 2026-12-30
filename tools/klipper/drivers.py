#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""What is in the registers of motor drivers, from Klipper's klippy/extras/tmc*.py.

    drivers.py make                     writes chips.rs and dump.txt of crates/hs-boards/src
    drivers.py compare [first] [last]   sets up made-up drivers with Klipper's code and with ours
                                        (cargo build --release -p hs-boards --example drivers)
"""

import os
import random
import re
import subprocess
import sys

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.join(here, "..", "..")
klippy = os.path.join(root, "target", "klipper", "klippy")
sys.path.insert(0, klippy)

CHIPS = ["tmc2130", "tmc2208", "tmc2209", "tmc2240", "tmc5160", "tmc2660", "tmc5262"]
# In the order that `hs_cnc::Chip` has them, what they are told by, and the most amperes.
WIRES = {
    "tmc2130": ("Wire::Spi", 2.0),
    "tmc2208": ("Wire::Uart(0)", 2.0),
    "tmc2209": ("Wire::Uart(3)", 2.0),
    "tmc2240": ("Wire::Either(7)", 0.0),
    "tmc5160": ("Wire::Spi", 10.0),
    "tmc2660": ("Wire::Short", 2.4),
    "tmc5262": ("Wire::Spi", 0.0),
}
# What Klipper has in these whatever anybody says.
FIXED = {
    "tmc5262": ["en_pwm_mode", "tpwmthrs", "tcoolthrs", "thigh", "do0_error", "do0_scope_en", "clock_divider",
                "clk_sys_sel", "clk_fsm_ena", "step_dir", "sgt", "current_range_scale"],
}


def module(name):
    import importlib

    return importlib.import_module("extras." + name)


def usual(name):
    """What is written if nobody says otherwise."""
    text = open(os.path.join(klippy, "extras", name + ".py")).read()
    found = re.findall(r'set_config_field\(config, "(\w+)", (\w+)\)', text)
    if "TMCWaveTableHelper(" in text:
        tmc = open(os.path.join(klippy, "extras", "tmc.py")).read()
        found = re.findall(r'set_config_field\(config, "(\w+)", (\w+)\)', tmc) + found
    return [(field, {"True": 1, "False": 0}.get(value) if value in ("True", "False") else int(value, 0)) for field, value in found]


def make():
    out = [
        "// SPDX-License-Identifier: GPL-3.0-only",
        "// Copyright (C) 2018-2023  Kevin O'Connor <kevin@koconnor.net>",
        "// Copyright (C) 2018-2023  Eric Callahan, Stephan Oelze and others (klippy/extras/tmc*.py)",
        "//",
        "// Made by tools/klipper/drivers.py from Klipper (https://www.klipper3d.org).",
        "",
        "use crate::tmc::{Table, Wire};",
        "",
        "/// By `hs_cnc::Chip`.",
        "pub const TABLES: [Table; %d] = [" % len(CHIPS),
    ]
    for name in CHIPS:
        m = module(name)
        wire, most = WIRES[name]
        signed = getattr(m, "SignedFields", None) or module("tmc2208").SignedFields
        homing = FIXED.get(name) or ["tpwmthrs", "en_spreadcycle", "en_pwm_mode", "diag0_stall", "diag1_stall",
                  "tcoolthrs", "thigh", "sg4_thrs"]
        own = ["mres", "intpol", "vsense", "irun", "ihold", "globalscaler", "current_range",
               "pdn_disable", "senddelay", "mstep_reg_select", "cs", "sdoff"]
        wanted = [field for field, _ in usual(name)] + homing + own
        fields, registers = [], []
        for register, masks in m.Fields.items():
            if "@" in register:
                continue
            for field, mask in masks.items():
                if field in wanted and register not in ("DRV_STATUS",):
                    if register not in registers:
                        registers.append(register)
                    fields.append((field, registers.index(register), mask, field in signed))
        out += ["    Table {", "        wire: %s," % wire, "        hertz: %.1f," % getattr(m, "TMC_FREQUENCY", 0.0),
                "        most: %.1f," % most, "        registers: &["]
        for register in registers:
            out.append("            0x%02x, // %s" % (m.Registers[register], register))
        out += ["        ],", "        fields: &["]
        for field, at, mask, is_signed in fields:
            out.append('            ("%s", %d, 0x%x, %s),' % (field, at, mask, str(is_signed).lower()))
        out += ["        ],", "        usual: &["]
        out += ['            ("%s", 0x%x),' % one for one in usual(name)]
        out += ["        ],", "    },"]
    out += ["];", ""]
    path = os.path.join(root, "crates", "hs-boards", "src", "chips.rs")
    open(path, "w").write("\n".join(out))
    subprocess.run(["rustfmt", "--edition", "2024", path], check=True)


    # What `DUMP_TMC` shows: each register, its address, whether it is asked for, and its fields.
    lines = []
    for name in CHIPS:
        m = module(name)
        signed = getattr(m, "SignedFields", None) or module("tmc2208").SignedFields
        asked = list(m.ReadRegisters)
        lines.append(name)
        for register in asked + [one for one in m.Registers if one not in asked]:
            at = asked.index(register) if "@" in register else m.Registers[register]
            what = m.Fields.get(register, {})
            if name == "tmc2208" and register == "IOIN":
                # Which of two kinds it is says one of its bits.
                for of in ("TMC222x", "TMC220x"):
                    all = sorted((mask, field) for field, mask in m.Fields["IOIN@" + of].items())
                    lines.append(" ".join(["IOIN@" + of, "%x" % at, "r"] + ["%s%s:%x" % (field, "-" * (field in signed), mask) for mask, field in all]))
                continue
            all = sorted((mask, field) for field, mask in what.items())
            fields = ["%s%s:%x" % (field, "-" * (field in signed), mask) for mask, field in all]
            lines.append(" ".join([register, "%x" % at, "r" if register in asked else "w"] + fields))
    path = os.path.join(root, "crates", "hs-boards", "src", "dump.txt")
    open(path, "w").write("\n".join(lines) + "\n")


class Wrong(Exception):
    pass


def compare(first, last):
    """Klipper's classes, with everything around them made up."""
    import collections

    class Section:
        error = Wrong

        def __init__(self, printer, config, name):
            self.printer, self.config, self.name = printer, config, name

        def get_name(self):
            return self.name

        def get_printer(self):
            return self.printer

        def getsection(self, name):
            return Section(self.printer, self.config, name)

        def has_section(self, name):
            return name in self.config

        def get(self, key, default="must", **_):
            if key in self.config[self.name]:
                return self.config[self.name][key]
            if default == "must":
                raise Wrong(key)
            return default

        def _number(self, kind, key, default, minval=None, maxval=None, above=None, below=None, **_):
            value = self.get(key, default)
            if value is None or key not in self.config[self.name]:
                return value
            value = kind(value)
            if (minval is not None and value < minval or maxval is not None and value > maxval
                    or above is not None and value <= above):
                raise Wrong(key)
            return value

        def getfloat(self, key, default="must", **more):
            return self._number(float, key, default, **more)

        def getint(self, key, default="must", **more):
            return self._number(int, key, default, **more)

        def getboolean(self, key, default="must", **_):
            value = self.get(key, default)
            return value if isinstance(value, (bool, int)) else value.lower() in ("1", "true", "yes", "on")

        def getchoice(self, key, choices, default="must", **_):
            return choices[int(self.get(key, default))]

        def getlists(self, key, default="must", **_):
            return default

        def getfloatlist(self, *_, **__):
            return ()

    class Anything:
        def __getattr__(self, _):
            return Anything()

        def __call__(self, *_, **__):
            return Anything()

    class Printer(Anything):
        def lookup_object(self, name, *_):
            return Anything()

    class Homes:
        def get_mcu_endstops(self):
            return [None]

    import extras.tmc as tmc
    import extras.tmc2130 as tmc2130
    import extras.tmc_uart as tmc_uart

    held = {}

    class Told:
        def __init__(self, config, names, fields, *more):
            held["fields"], held["names"] = fields, names
            self.fields, self.hertz = fields, more[-1]
            self.name_to_reg = names
            self.said = []

        def get_fields(self):
            return self.fields

        def get_tmc_frequency(self):
            return self.hertz

        def set_register(self, name, value, *_):
            self.said.append((self.name_to_reg[name], value & 0xFFFFFFFF))

    pins = {}
    keep = tmc.TMCVirtualPinHelper

    class Pin(keep):
        def __init__(self, config, chip):
            super().__init__(config, chip)
            held["pin"], held["chip"] = self, chip

    tmc.TMCVirtualPinHelper = Pin

    def helper(config, chip, *_, **__):
        tmc.TMCMicrostepHelper(config, chip)
        return Anything()

    tmc.TMCCommandHelper = helper
    tmc2130.MCU_TMC_SPI = lambda config, names, fields, hertz: Told(config, names, fields, hertz)
    tmc_uart.MCU_TMC_uart = lambda config, names, fields, most, hertz: Told(config, names, fields, hertz)
    module("tmc2660").MCU_TMC2660_SPI = lambda config, names, fields: Told(config, names, fields, None)
    for name in CHIPS:
        m = module(name)
        for one, what in (("tmc", tmc), ("tmc2130", tmc2130), ("tmc_uart", tmc_uart)):
            if hasattr(m, one):
                setattr(m, one, what)
    short = module("tmc2660").TMC2660CurrentHelper

    class Short(short):
        def __init__(self, config, chip):
            super().__init__(config, chip)
            held["power"], held["chip"] = self, chip

    module("tmc2660").TMC2660CurrentHelper = Short
    binary = os.path.join(root, "target", "release", "examples", "drivers")
    bad = 0
    for seed in range(first, last + 1):
        r = random.Random(seed)
        kind = r.choice(CHIPS)
        m = module(kind)
        wire, most = WIRES[kind]
        section = {"run_current": "%.3f" % r.uniform(0.1, most or 2.0)}
        if kind == "tmc5262":
            section["run_current"] = "%.3f" % r.uniform(0.1, 4.2)
        if kind != "tmc2660" and r.random() < 0.6:
            section["hold_current"] = "%.3f" % r.uniform(0.1, most or 2.0)
        if kind == "tmc2660" or kind not in ("tmc2240", "tmc5262") and r.random() < 0.7:
            section["sense_resistor"] = r.choice(["0.110", "0.150", "0.075", "0.050"])
        if kind == "tmc2660" and r.random() < 0.7:
            section["idle_current_percent"] = str(r.randint(0, 100))
        if kind == "tmc2240" and r.random() < 0.5:
            section["rref"] = r.choice(["12000", "15000", "24000"])
        if kind == "tmc5262" and r.random() < 0.5:
            section["rref"] = r.choice(["10000", "12000", "13500", "14000"])
        if "Uart" in wire or kind == "tmc2240" and r.random() < 0.5:
            section["uart_pin"] = "PA1"
        else:
            section["cs_pin"] = "PA1"
        if r.random() < 0.5:
            section["interpolate"] = r.choice(["True", "False"])
        for key in ("stealthchop_threshold", "coolstep_threshold", "high_velocity_threshold"):
            has = {"stealthchop_threshold": kind not in ("tmc2660", "tmc5262"), "coolstep_threshold": kind not in ("tmc2208", "tmc2660", "tmc5262"),
                   "high_velocity_threshold": kind in ("tmc2130", "tmc2240", "tmc5160")}[key]
            if has and r.random() < 0.6:
                section[key] = r.choice(["0", "999999", "%.2f" % r.uniform(0.5, 400)])
        diag = kind not in ("tmc2208", "tmc2660", "tmc5262") and r.random() < 0.6
        if diag:
            section[r.choice(["diag0_pin", "diag1_pin"]) if kind not in ("tmc2209",) else "diag_pin"] = "PB1"
        signed = getattr(m, "SignedFields", None) or module("tmc2208").SignedFields
        for field, value in usual(kind):
            if r.random() < 0.15:
                register = next(name for name, all in m.Fields.items() if field in all and "@" not in name)
                mask = m.Fields[register][field]
                top = mask // (mask & -mask)
                low, high = (-(top // 2 + 1), top // 2) if field in signed else (0, top)
                value = r.randint(low, high)
                section["driver_" + field.upper()] = str(bool(value)) if top == 1 else str(value)
        motor = {"microsteps": str(r.choice([1, 2, 4, 8, 16, 32, 64, 128, 256])),
                 "rotation_distance": "%.4f" % r.choice([40, 8, 22.67, 3.7, r.uniform(1, 60)])}
        config = {kind + " stepper_x": section, "stepper_x": motor}
        import stepper

        stepper.parse_step_distance = lambda c, *_: (float(c.get("rotation_distance")), 200 * int(c.get("microsteps")))
        text = "".join("[%s]\n%s" % (s, "".join("%s: %s\n" % kv for kv in all.items())) for s, all in config.items())
        said = subprocess.run([binary], input=text, capture_output=True, text=True)
        held.clear()
        try:
            getattr(m, kind.upper())(Section(Printer(), config, kind + " stepper_x"))
        except Wrong as why:
            if not said.returncode:
                bad += 1
                print("seed %d: Klipper does not take %s\n%s" % (seed, why, text))
            continue
        fields = held["fields"]
        names = held["names"]
        theirs = [{names[name]: value & 0xFFFFFFFF for name, value in fields.registers.items()}]
        if diag:
            chip = held["chip"]
            held["pin"].handle_homing_move_begin(Homes())
            theirs.append(dict(chip.said))
            chip.said.clear()
            held["pin"].handle_homing_move_end(Homes())
            theirs.append(dict(chip.said))
        if int(section.get("idle_current_percent", 100)) < 100:
            chip, power = held["chip"], held["power"]
            theirs += [{}, {}]
            stands = dict(theirs[0])
            for current in (power.current * float(power.idle_current_percentage) / 100.0, power.current):
                chip.said.clear()
                power._update_current(current, 0.0)
                # Here what is there already is not written once more.
                theirs.append({at: value for at, value in chip.said if stands.get(at) != value})
                stands.update(theirs[-1])
        ours = []
        for line in said.stdout.splitlines():
            pairs = [pair.split("=") for pair in line.split()]
            ours.append({int(a, 16): int(b, 16) for a, b in pairs})
        if ours[: len(theirs)] != theirs or [list(one) for one in ours[: len(theirs)]] != [list(one) for one in theirs]:
            bad += 1
            print("seed %d differs\n%s" % (seed, text))
            for a, b in zip(theirs, ours + [{}] * 3):
                for key in sorted(set(a) | set(b)):
                    if a.get(key) != b.get(key):
                        print("  %02x: Klipper %s, here %s" % (key, a.get(key) and hex(a[key]), b.get(key) and hex(b[key])))
            print(said.stderr[-500:])
            if bad > 3:
                break
    print("%d drivers, %d differ" % (last - first + 1, bad))
    # And what is said of what they hold.
    r, asks, says = random.Random(first), [], []
    for _ in range(4 * (last - first + 1)):
        kind = r.choice(CHIPS)
        m = module(kind)
        signed = getattr(m, "SignedFields", None) or module("tmc2208").SignedFields
        fields = tmc.FieldHelper(m.Fields, signed, m.FieldFormatters)
        name = r.choice(list(m.Registers) if kind != "tmc2660" else m.ReadRegisters + list(m.Registers))
        value = r.getrandbits(32) & r.choice([0xFFFFFFFF, r.getrandbits(32), 0])
        asks.append("%s %s %d" % (kind, name, value))
        if kind == "tmc2208" and name == "IOIN":
            name = "IOIN@TMC220x" if value & 0x100 else "IOIN@TMC222x"
        # A round of 256 steps cannot be halved more often than that.
        says.append(fields.pretty_format(name, value))
    ours = subprocess.run([binary, "says"], input="\n".join(asks), capture_output=True, text=True, check=True).stdout.splitlines()
    differ = [(a, b, c) for a, b, c in zip(asks, says, ours) if b != c]
    print("%d registers, %d said in another way" % (len(says), len(differ)))
    for one in differ[:4]:
        print("  %s\n  %s\n  %s" % one)
    bad += len(differ)
    sys.exit(bool(bad))


if sys.argv[1:2] == ["make"]:
    make()
elif sys.argv[1:2] == ["compare"]:
    compare(*(int(n) for n in sys.argv[2:4])) if len(sys.argv) > 3 else compare(1, 200)
else:
    sys.exit(__doc__)
