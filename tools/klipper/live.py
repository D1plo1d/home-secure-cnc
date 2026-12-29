# SPDX-License-Identifier: AGPL-3.0-or-later
"""Runs Klipper as a printer would, with a clock and a heater that are not there.

    live.py <klipper>

`reference.py` has Klipper write its steps to a file, as fast as it can. It never waits then,
for heat or for anything else, and does not look after its heaters. Here it does: its clock
goes to whatever comes next as soon as there is nothing left to do, and its thermistors read
what blocks of metal would be, or what they are told. Klipper itself is not changed, only

- told by `Args` that it has real boards, wherever it asks because of what it is to do, and
  not because of how to talk to them;
- asked for all of the power that it has worked out: it keeps changes of less than a
  twentieth to itself for a while, to have less to send (`MIN_PWM_CHANGE_RATIO`);
- told how hot a heater is before its first reading, where it would take it for 25 °C, and so
  for one that gets hot or cold quickly.

With `exact` false the last two are left as they are.

Each line of standard input is a job in JSON, and is answered by one: see `run`.
"""

import json
import logging
import os
import sys
import types

from reference import Kept, read_all

# These ask whether there are boards because of what they do then.
LIVE = {
    "toolhead",
    "extras.motion_queuing",
    "extras.heaters",
    "extras.verify_heater",
    "extras.statistics",
}
READ_EVERY = 0.3
TICK = 0.1
# Boards have been on for a while when Klipper takes its first reading.
BEGIN = 10.0


class Args(dict):
    """What Klipper was started with."""

    def get(self, key, otherwise=None):
        if key == "debugoutput":
            frame = sys._getframe(1)
            while frame.f_code.co_name in ("is_fileoutput", "get_start_args"):
                frame = frame.f_back
            if frame.f_globals.get("__name__") in LIVE:
                return None
        return super().get(key, otherwise)


class Block:
    """A block of metal: `hs_cnc::Block`, step by step."""

    def __init__(self, gain, loss):
        self.gain, self.loss, self.now, self.seen = gain, loss, 22.0, 22.0

    def step(self, power, seconds):
        self.now += (self.gain * power - self.loss * (self.now - 22.0)) * seconds
        self.seen += (self.now - self.seen) * min(seconds, 1.0)


class Heated:
    """A heater of Klipper's, what it heats, and all that it has it do."""

    def __init__(self, printer, name, block, trace, exact):
        self.heater = printer.lookup_object("heaters").lookup_heater(name)
        self.printer, self.name, self.exact = printer, name, exact
        self.block = Block(*block)
        self.trace, self.at = trace, 0
        self.sensor = self.heater.sensor
        self.adc = self.sensor.mcu_adc
        self.wrong, self.until = 0, BEGIN
        # When it is to have which power, and what it was given.
        self.plan, self.power, self.reads = [], 0.0, []
        pwm = self.heater.mcu_pwm
        send = pwm.set_pwm

        def set_pwm(when, value):
            self.plan.append((when, value))
            self.reads[-1][2] = value
            return send(when, value)

        pwm.set_pwm = set_pwm

    def heat(self, until):
        """The block goes on, as often as Print Secure's simulation has it."""
        while self.until < until - 1e-9:
            while self.plan and self.plan[0][0] <= self.until:
                self.power = self.plan.pop(0)[1]
            self.block.step(self.power, TICK)
            self.until += TICK

    def read(self, now):
        """Has Klipper take a reading, as its boards do: one that is out of range four
        times in a row stops the printer."""
        if self.trace is None:
            self.heat(now)
            share = self.sensor.adc_convert.calc_adc(self.block.seen)
        elif self.at < len(self.trace):
            share = self.trace[self.at]
        else:
            return False
        self.at += 1
        self.reads.append([now, None, None, None, None])
        bad = not self.adc._min_sample <= share <= self.adc._max_sample
        self.wrong = self.wrong + 1 if bad else 0
        if self.wrong >= self.adc._range_check_count:
            self.printer.invoke_shutdown("ADC out of range")
            return False
        if self.at == 1 and self.exact and hasattr(self.heater.control, "prev_temp"):
            self.heater.control.prev_temp = self.sensor.adc_convert.calc_temp(share)
        self.adc._last_state = (share, now)
        self.adc._callback([(now, share)])
        row = self.reads[-1]
        row[1] = self.heater.last_temp
        # What it has it do does not change if it says nothing.
        if row[2] is None:
            row[2] = self.reads[-2][2] if len(self.reads) > 1 else 0.0
        row[3] = self.heater.smoothed_temp
        row[4] = not self.heater.check_busy(now)
        return True


class Sensed:
    """What something reads that heats nothing: the bed warms it."""

    def __init__(self, sensor, block, bed, began):
        self.sensor, self.adc, self.bed = sensor, sensor.mcu_adc, bed
        self.block, self.until = Block(*block), BEGIN
        # A fan's control has added up how cold it was since then.
        fan = sensor.temperature_callback.__self__
        control = getattr(fan, "control", None)
        if hasattr(control, "prev_temp_integ"):
            control.prev_temp_time = BEGIN - READ_EVERY
            missing = fan.target_temp - self.block.now
            for _ in range(max(0, round((BEGIN - began) / READ_EVERY) - 1)):
                more = control.prev_temp_integ + missing * READ_EVERY
                if 0 <= control.Kp * missing + control.Ki * more <= fan.max_speed:
                    control.prev_temp_integ = more

    def read(self, now):
        while self.until < now - 1e-9:
            self.block.step(self.bed.power if self.bed else 0.0, TICK)
            self.until += TICK
        share = self.sensor.adc_convert.calc_adc(self.block.seen)
        self.adc._last_state = (share, now)
        self.adc._callback([(now, share)])


def recorded(out, over):
    """Writes down what every pin is told: those of the board that is not there."""
    import mcu
    from extras import neopixel, pwm_cycle_time

    def watch(kind, name):
        tell, begin = getattr(kind, name), kind.setup_start_value

        def told(self, when, value):
            if not over:
                out["pins"].setdefault(self._pin, []).append((when, float(value)))
            return tell(self, when, value)

        def begins(self, start, shutdown):
            out["pins"].setdefault(self._pin, []).append((0.0, float(start)))
            return begin(self, start, shutdown)

        setattr(kind, name, told)
        kind.setup_start_value = begins

    cycles = pwm_cycle_time.MCU_pwm_cycle
    turn, start = cycles.set_pwm_cycle, cycles.__init__

    def turned(self, when, value, cycle):
        if not over:
            out["pins"].setdefault(self._pin, []).append((when, float(value)))
        return turn(self, when, value, cycle)

    def starts(self, pin, cycle, begin, shutdown):
        start(self, pin, cycle, begin, shutdown)
        out["pins"].setdefault(self._pin, []).append((0.0, float(begin)))

    cycles.set_pwm_cycle, cycles.__init__ = turned, starts
    watch(mcu.MCU_pwm, "set_pwm")
    watch(mcu.MCU_digital_out, "set_digital")
    send = neopixel.PrinterNeoPixel.send_data

    def sent(self, when=None):
        if not over and self.color_data != self.old_color_data:
            out["lights"].append((when, list(self.color_data)))
        return send(self, when)

    neopixel.PrinterNeoPixel.send_data = sent


def clocked(reactor):
    """A reactor whose time is not the world's."""

    class Clock(reactor.Reactor):
        def __init__(self):
            super().__init__()
            self.now = 0.0
            self.monotonic = self.look

        def look(self):
            # Some time goes by whatever is done, or it may wait for a moment that never comes.
            self.now += 1e-6
            return self.now

        def _calc_sleep_time(self, eventtime):
            self.now += super()._calc_sleep_time(eventtime)
            return 0.0

    return Clock()


def run(klipper, task):
    """`config` and `job` are files. Then, all of them if need be: `blocks`, how fast each
    heater gets hot at full power and how much it loses; `traces`, what a sensor reads each
    time instead; `began`, since when a fan that cools takes it as cold; `sets`, what is asked of a heater when, where less than nothing has it
    find out its settings; `until`, how long it goes on at least."""
    import gcode
    import reactor
    from extras import adc_temperature, heaters, motion_queuing
    from klippy import Printer

    adc_temperature.LinearInterpolate = straight(adc_temperature.LinearInterpolate)

    motion_queuing.MOVE_HISTORY_EXPIRE = 1e9
    if task.get("exact", True):
        heaters.MIN_PWM_CHANGE_RATIO = 0.0
    gcode.os = types.SimpleNamespace(**{**vars(os), "read": read_all})
    kept = Kept()
    logging.getLogger().handlers[:] = [kept]
    main = clocked(reactor)
    out = {"fan": [], "nozzle_fan": [], "enable": [], "targets": [], "said": [], "tuned": {}}
    out["pins"], out["lights"] = {}, []
    out["lines"] = []
    all_heated, sensed = [], []
    with open(task["job"], "rb") as commands:
        printer = Printer(
            main,
            None,
            Args(
                config_file=task["config"],
                apiserver=None,
                start_reason="startup",
                debuginput=task["job"],
                gcode_fd=commands.fileno(),
                debugoutput=os.devnull,
                dictionary=os.path.join(klipper, "out", "klipper.dict"),
                software_version="?",
                cpu_info="?",
            ),
        )
        # When it stopped of itself, and when the job was over: then it lets go of all it has.
        stopped, over = [], []
        recorded(out, over)

        def noted(what, notes):
            def then(when, value):
                if not over:
                    notes.append((when, value))
                return what(when, value)

            return then

        def connect():
            # With a file in place of a board it is always the beginning.
            for _, board in printer.lookup_objects("mcu"):
                board.__dict__.pop("estimated_print_time", None)
            names = [n.split()[-1] for n in printer.lookup_object("heaters").available_heaters]
            for name in names:
                block = task.get("blocks", {}).get(name, (5.0, 0.012))
                trace = task.get("traces", {}).get(name)
                one = Heated(printer, name, block, trace, task.get("exact", True))
                all_heated.append(one)
                heater, set_temp = one.heater, one.heater.set_temp

                def then(degrees, set_temp=set_temp, name=name):
                    set_temp(degrees)
                    if not over:
                        out["targets"].append((main.now, name, degrees))

                heater.set_temp = then
            bed = next((one for one in all_heated if one.name == "heater_bed"), None)
            for kind in ("temperature_fan", "temperature_sensor"):
                for name, found in printer.lookup_objects(kind):
                    if hasattr(found.sensor, "adc_convert"):
                        block = task.get("blocks", {}).get(name.split()[-1], (0.6, 0.008))
                        sensed.append(Sensed(found.sensor, block, bed, task.get("began", 0.0)))

        def tune(heater, name, degrees):
            """`PID_CALIBRATE`, but that nothing waits for it."""
            from extras import pid_calibrate

            finds = pid_calibrate.ControlAutoTune(heater, degrees)
            before = heater.set_control(finds)
            heater.set_temp(degrees)

            def look(now):
                if finds.check_busy(now, 0.0, 0.0):
                    return now + 0.1
                # It takes the cycle in the middle. Of those as long as that, to a thousandth of
                # a second, rounding says which it is.
                peaks = finds.peaks
                long = [peaks[i][0] - peaks[i - 2][0] for i in range(4, len(peaks))]
                middle = sorted(long)[len(long) // 2]
                same = [i + 4 for i, one in enumerate(long) if abs(one - middle) < 1e-3]
                out["tuned"][name] = [finds.calc_pid(i) for i in same]
                heater.set_control(before)
                return main.NEVER

            main.register_timer(look, main.now + 0.1)

        def ready():
            # When everything before each line is done.
            toolhead = printer.lookup_object("toolhead")
            process = gcode_._process_commands

            def note(commands, need_ack=True):
                for command in commands:
                    at, last = len(out["lines"]), toolhead.lookahead.get_last()
                    out["lines"].append(toolhead.print_time)
                    if last is not None:
                        last.timing_callbacks.append(
                            lambda when, at=at: out["lines"].__setitem__(at, when)
                        )
                    process([command], need_ack)

            gcode_._process_commands = note
            for name, into in (("fan", "fan"), ("heater_fan", "nozzle_fan")):
                for found, fan in printer.lookup_objects(name):
                    pin = fan.fan.mcu_fan
                    pin.set_pwm = noted(pin.set_pwm, out[into])
            lines = printer.lookup_object("stepper_enable").enable_lines
            for name, line in lines.items():


                def then(when, on, name=name):
                    if not over:
                        out["enable"].append((when, name, on))

                line.register_state_callback(then)

            def look(now):
                for one in all_heated:
                    if printer.is_shutdown() or not one.read(BEGIN + READ_EVERY * one.at):
                        if one.trace is not None:
                            main.end()
                        return main.NEVER
                for other in sensed:
                    other.read(BEGIN + READ_EVERY * (one.at - 1))
                return BEGIN + READ_EVERY * one.at

            main.register_timer(look, BEGIN)
            for when, name, degrees in task.get("sets", ()):
                heater = printer.lookup_object("heaters").lookup_heater(name)

                def ask(now, heater=heater, name=name, degrees=degrees):
                    if degrees < 0:
                        tune(heater, name, -degrees)
                    else:
                        heater.set_temp(degrees)
                    return main.NEVER

                main.register_timer(ask, BEGIN + when)

        def shut():
            stopped.append((main.now, printer.get_state_message()[0]))
            main.end()

        printer.register_event_handler("klippy:connect", connect)
        printer.register_event_handler("klippy:ready", ready)
        printer.register_event_handler("klippy:shutdown", shut)

        # It is over when the job is read, and what still goes on then.
        def wait():
            if main.now < task.get("until", 0):
                return False
            over.append(main.now)
            return True

        printer.register_event_handler("gcode:debuginput_exit", wait)
        gcode_ = printer.lookup_object("gcode")
        gcode_.register_output_handler(lambda text: out["said"].append((main.now, text)))
        result = printer.run()
    out["result"] = result
    out["stopped"] = stopped[0] if stopped else None
    out["errors"] = kept.said
    out["reads"] = {one.name: one.reads for one in all_heated}
    toolhead = printer.lookup_object("toolhead", None)
    out["end"] = toolhead.print_time if toolhead else None
    out["now"] = main.now
    return out


def straight(klippers):
    """Klipper's lines between the places of a table, all of them.

    Where three places are on one line it forgets the second and the third, and draws the next
    line from the first: up to 0.2 °C off. Print Secure does not."""

    if hasattr(klippers, "is_straight"):
        return klippers

    class Straight(klippers):
        is_straight = True

        def __init__(self, samples):
            samples = sorted(samples)
            super().__init__(samples)
            pairs = list(zip(samples, samples[1:]))
            slopes = [(b - a) / (y - x) for (x, a), (y, b) in pairs]
            self.keys = [y for _, (y, _) in pairs] + [9999999999999.0]
            self.slopes = [(k, b - y * k) for k, (_, (y, b)) in zip(slopes, pairs)]
            self.slopes.append(self.slopes[-1])

    return Straight


def main():
    klipper = os.path.abspath(sys.argv[1])
    sys.path.insert(0, os.path.join(klipper, "klippy"))
    logging.getLogger().setLevel(logging.INFO)
    for line in sys.stdin:
        task = json.loads(line)
        reading, writing = os.pipe()
        child = os.fork()
        if not child:
            os.close(reading)
            try:
                said = run(klipper, task)
            except BaseException as why:  # noqa: BLE001
                import traceback

                said = {"result": f"{type(why).__name__}: {why}", "trace": traceback.format_exc()}
            with os.fdopen(writing, "w") as answer:
                json.dump(said, answer)
            os._exit(0)
        os.close(writing)
        with os.fdopen(reading) as answer:
            print(answer.read() or '{"result": "it died"}', flush=True)
        os.waitpid(child, 0)


if __name__ == "__main__":
    main()
