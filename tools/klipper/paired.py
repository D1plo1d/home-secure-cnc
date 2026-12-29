#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""What Klipper's own code makes of chips that say by two wires how warm it is, for
`crates/hs-boards/src/talk.rs` to come to the same: each line of what this prints is the chip as the
settings call it, all that is in it, and how warm, damp and dense the air is and what is in it, or `nan`.
The last ones are how good the air is by what an SGP40 says: where that begins, and what comes of it every
hundred seconds.

    tools/klipper/setup.sh; python3 tools/klipper/paired.py > crates/hs-boards/src/paired.txt
"""
import importlib
import os
import random
import sys

here = os.path.dirname(os.path.abspath(__file__))
klippy = os.path.join(os.environ.get("KLIPPER", f"{here}/../../target/klipper"), "klippy")
sys.path.insert(0, klippy)

chance = random.Random(1)


def crc(first, data):
    for byte in data:
        first ^= byte
        for _ in range(8):
            first = (first << 1 ^ 0x31) & 0xFF if first & 0x80 else first << 1
    return first


class Wires:
    """A chip that has all of `inside`, by its registers, or that and nothing else."""

    def __init__(self, inside, has_places):
        self.inside, self.has_places, self.i2c_address = inside, has_places, 0

    def get_mcu(self):
        return self

    def estimated_print_time(self, at):
        return at

    def i2c_write(self, data, minclock=0):
        pass

    def i2c_read(self, write, count, retry=True):
        at = write[0] if self.has_places else 0
        if not self.has_places and count > len(self.inside):
            return {"response": bytes(count)}
        return {"response": bytes(self.inside[at:at + count])}


class Printer:
    NOW, NEVER = 0.0, 1e99
    command_error = Exception

    def __init__(self):
        self.now, self.events, self.timers = 10.0, [], []

    def get_reactor(self):
        return self

    def monotonic(self):
        return self.now

    def pause(self, until):
        self.now = max(until, self.now)

    def register_timer(self, call):
        self.timers.append(call)

    def update_timer(self, timer, when):
        pass

    def add_object(self, *_):
        pass

    def get_start_args(self):
        return {}

    def register_event_handler(self, _, call):
        self.events.append(call)

    def invoke_shutdown(self, why):
        raise Exception(why)


class Config:
    def __init__(self, printer, kind):
        self.printer, self.kind = printer, kind

    def get_printer(self):
        return self.printer

    def get_name(self):
        return "temperature_sensor air"

    def get(self, key, otherwise=None):
        return self.kind if key == "sensor_type" else otherwise

    def getint(self, key, otherwise=None, **_):
        return otherwise

    getfloat = getboolean = getint


def says(module, name, kind, inside, has_places):
    module = importlib.import_module(f"extras.{module}")
    module.bus.MCU_I2C_from_config = lambda *_, **__: Wires(inside, has_places)
    printer, out = Printer(), []
    sensor = getattr(module, name)(Config(printer, kind))
    sensor.setup_minmax(-1e30, 1e30)
    sensor.setup_callback(lambda _, temp: out.append(temp))
    for call in printer.events:
        call()
    for call in printer.timers[-1:]:
        call(printer.now)
    is_bosch = kind == "BME280"
    chip = getattr(sensor, "chip_type", "")
    damp = getattr(sensor, "humidity", None) if not is_bosch or chip in ("BME280", "BME680") else None
    more = (damp, sensor.pressure if is_bosch else None, (sensor.gas or None) if chip == "BME680" else None)
    more = ("nan" if one is None else repr(float(one)) for one in more)
    print(kind, bytes(inside).hex(), repr(float(out[-1])), *more)


def some(count):
    return bytearray(chance.randbytes(count))


for _ in range(6):
    for chip in (0x55, 0x58, 0x60, 0x61, 0x50):
        inside = some(256)
        inside[0xD0], inside[0x00] = (0, chip) if chip == 0x50 else (chip, 7)
        # It has read what it knows of itself, and has measured something.
        inside[0xF3] = inside[0x73] = 0
        inside[0x03], inside[0x1D] = 0x30, 0x80
        inside[0x2B] |= 0x20 if chance.random() < 0.7 else 0
        if chip == 0x50:
            # Most of what it could know of itself comes to no pressure that there is.
            near = lambda is_it, off: (is_it + chance.randint(-off, off)).to_bytes(2, "little")
            inside[0x36:0x3A] = near(16384, 300) + near(16384, 300)
            inside[0x3C:0x40] = near(10000, 2000) + near(500, 400)
            inside[0x42:0x46] = bytes([*near(1000, 900), chance.randrange(9), chance.randrange(9)])
        says("bme280", "BME280", "BME280", inside, True)
    raw = some(2)
    for kind in ("HTU21D", "SI7021"):
        says("htu21d", "HTU21D", kind, raw + bytes([crc(0, raw)]), False)
    wet = some(2)
    both = raw + bytes([crc(0xFF, raw)]) + wet + bytes([crc(0xFF, wet)])
    says("sht3x", "SHT3X", "SHT3X", both, False)
    # Klipper has it above 128 °C where it is below zero.
    says("lm75", "LM75", "LM75", bytes([raw[0] & 0x7F, raw[1]]), False)
    for kind, name in (("AHT10", "AHT1x"), ("AHT2X", "AHT2x"), ("AHT3X", "AHT3x")):
        says("aht10", name, kind, bytes([0x1C]) + some(5), False)


def chances(at):
    while True:
        at = (at * 1103515245 + 12345) & 0x7FFFFFFF
        yield at >> 16


for seed in range(1, 5):
    from extras import sgp40

    voc, chance, base, found = sgp40.VOCAlgorithm(), chances(seed), 30000, []
    for second in range(20000):
        if second % 700 == 0:
            base = 24000 + next(chance) % 9000
        is_now = voc.process(base + next(chance) % 200)
        if second % 100 == 99:
            found.append(is_now)
    print("VOC", seed, *found)
