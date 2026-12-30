# SPDX-License-Identifier: AGPL-3.0-or-later
"""Has Klipper itself run jobs, and writes down when it takes every step.

    reference.py <klipper>

Reads lines from standard input: a printer.cfg, a job and where to put the steps, with tabs
in between. Answers each with a line: `ok`, or what went wrong.

Klipper is not changed, only asked to remember its steps for longer, and not to round their
times (see `MAX_STEPCOMPRESS_ERROR`): its reading of the
settings and the G-code, its look-ahead, its shaping and its step times are what a printer
gets. What comes out is a numpy archive:

- `stepper_x` and so on, and `extruder`: when each motor steps, in seconds, less than nothing
  for backwards.
- `plan`: a row for each move: when it begins, how long it speeds up, goes on and slows down,
  how fast it begins, goes and ends, its acceleration and its length; where X, Y, Z and E
  begin, how far each goes for a millimetre of it, and the pressure advance.
- `shapers`: the impulses of the shapers of X, Y and Z, a row of shares and one of delays for
  each, every time that they changed, and `shaped`: from when on.
- `smooth`: the window that the extruder is smoothed over, in seconds, every time that it
  changed, and `smoothed`: from when on.
"""

import logging
import os
import sys
import types

import numpy as np

EVERYTHING = 1 << 62


class Kept(logging.Handler):
    """Keeps what Klipper has to complain about."""

    def __init__(self):
        super().__init__(logging.WARNING)
        self.said, self.warned = [], []

    def emit(self, record):
        said = self.format(record).strip().splitlines()
        into = self.said if record.levelno >= logging.ERROR else self.warned
        into.append(" / ".join([said[0], said[-1]]))


def expand(stepper):
    """Every step of a motor, from the pieces that Klipper sends to its boards."""
    room = 1 << 16
    while True:
        data, count = stepper.dump_steps(room, 0, EVERYTHING)
        if count < room:
            break
        room *= 4
    import chelper

    ffi, _ = chelper.get_ffi()
    kind = np.dtype(
        [
            ("first", "<u8"),
            ("last", "<u8"),
            ("at", "<i8"),
            ("interval", "<i8"),
            ("steps", "<i4"),
            ("add", "<i4"),
        ]
    )
    assert ffi.sizeof("struct pull_history_steps") == kind.itemsize
    rows = np.frombuffer(ffi.buffer(data, count * kind.itemsize), kind)[::-1]
    rows = rows[rows["steps"] != 0]
    if not len(rows):
        return np.zeros(0)
    counts = np.abs(rows["steps"]).astype(np.int64)
    begins = np.cumsum(counts) - counts
    k = np.arange(counts.sum()) - np.repeat(begins, counts)
    of = lambda name: np.repeat(rows[name].astype(np.int64), counts)
    clock = of("first") + k * of("interval") + of("add") * (k * (k + 1) // 2)
    assert np.all(np.diff(clock) >= 0)
    freq = stepper.get_mcu().seconds_to_clock(1.0)
    return clock / freq * np.sign(of("steps"))


def read_all(file, _):
    data = b""
    while piece := os.read(file, 1 << 20):
        data += piece
    return data


def lays(move):
    """Whether Klipper has pressure advance for it."""
    return move.axes_r[3] > 0.0 and bool(move.axes_d[0] or move.axes_d[1])


def run(klipper, config, job, out):
    import gcode
    import reactor
    import stepper
    from extras import motion_queuing
    from klippy import Printer

    motion_queuing.MOVE_HISTORY_EXPIRE = 1e9
    # Between two pieces of a file Klipper has time for other things, and without a board to
    # wait for takes the pause for the end of the job: it comes to rest in the middle of it.
    # No printer does that. So it gets the file in one piece.
    gcode.os = types.SimpleNamespace(**{**vars(os), "read": read_all})
    # Klipper lets a step come up to 25 µs early, to have less to send. Here it is held to
    # the moment that it has worked out, to a tick of 20 ns.
    stepper.MAX_STEPCOMPRESS_ERROR = 0.0
    kept = Kept()
    logger = logging.getLogger()
    logger.handlers[:] = [kept]
    main = reactor.Reactor()
    with open(job, "rb") as commands:
        printer = Printer(
            main,
            None,
            {
                "config_file": config,
                "apiserver": None,
                "start_reason": "startup",
                "debuginput": job,
                "gcode_fd": commands.fileno(),
                "debugoutput": os.devnull,
                "dictionary": os.path.join(klipper, "out", "klipper.dict"),
                "software_version": "?",
                "cpu_info": "?",
            },
        )

        rows, shapers, windows = [], [], []

        def watch():
            toolhead = printer.lookup_object("toolhead")
            process = toolhead._process_lookahead
            queue = toolhead.lookahead
            flush = queue.flush
            last = []

            def note_flush(lazy=False):
                last[:] = flush(lazy=lazy)
                return list(last)

            def note_process(lazy=False):
                last.clear()
                process(lazy=lazy)
                if not last:
                    return
                spent = sum(m.accel_t + m.cruise_t + m.decel_t for m in last)
                at = toolhead.print_time - spent
                for m in last:
                    rows.append(
                        (at, m.accel_t, m.cruise_t, m.decel_t)
                        + (m.start_v, m.cruise_v, m.end_v, m.accel, m.move_d)
                        + tuple(m.start_pos[:4])
                        + tuple(m.axes_r[:4])
                        + (m.advance if lays(m) else 0.0,)
                    )
                    at += m.accel_t + m.cruise_t + m.decel_t

            add = queue.add_move

            def note_add(move):
                pressure = toolhead.get_extruder().extruder_stepper.pressure_advance
                move.advance = pressure
                return add(move)

            queue.add_move = note_add
            queue.flush = note_flush
            toolhead._process_lookahead = note_process

            def shapes():
                found = shaper.get_shapers() if shaper else [None] * 3
                out = np.zeros((3, 2, 5))
                out[:, 0, 0] = 1.0
                for axis, one in zip(out, found):
                    count, shares, delays = one.get_shaper() if one else (0, [], [])
                    if count:
                        axis[0, :count], axis[1, :count] = shares, delays
                return out

            def window():
                return pressure.pressure_advance_smooth_time if pressure.pressure_advance else 0.0

            shaper = printer.lookup_object("input_shaper", None)
            pressure = toolhead.get_extruder().extruder_stepper
            shapers.append((0.0, shapes()))
            windows.append((0.0, window()))

            # The jobs here have both rest for two seconds before they change any of it.
            def watched(what, notes, look):
                def then(*args):
                    done = what(*args)
                    notes.append((toolhead.print_time - 1.0, look()))
                    return done

                return then

            pressure._set_pressure_advance = watched(
                pressure._set_pressure_advance, windows, window
            )
            if shaper:
                shaper._update_input_shaping = watched(
                    shaper._update_input_shaping, shapers, shapes
                )

        printer.register_event_handler("klippy:ready", watch)
        result = printer.run()
        steps = {}
        if result == "exit" and not kept.said:
            kin = printer.lookup_object("toolhead").get_kinematics()
            for stepper in kin.get_steppers():
                steps[stepper.get_name()] = expand(stepper)
            for _, manual in printer.lookup_objects("manual_stepper"):
                for stepper in manual.get_steppers():
                    steps[stepper.get_name()] = expand(stepper)
            extruder = printer.lookup_object("extruder")
            steps["extruder"] = expand(extruder.extruder_stepper.stepper)
            for when, what, notes in (
                ("shaped", "shapers", shapers),
                ("smoothed", "smooth", windows),
            ):
                steps[when], steps[what] = (np.array(all) for all in zip(*notes))
    main.finalize()
    if result != "exit" or kept.said:
        return f"{result}: {'; '.join((kept.said or kept.warned)[:2]) or printer.get_state_message()}"
    np.savez(out, plan=np.array(rows).reshape(-1, 18), **steps)
    return "ok"


def main():
    klipper = os.path.abspath(sys.argv[1])
    sys.path.insert(0, os.path.join(klipper, "klippy"))
    logging.getLogger().setLevel(logging.INFO)
    for line in sys.stdin:
        config, job, out = line.rstrip("\n").split("\t")
        # Each in a process of its own: Klipper keeps much of what it does in C.
        reading, writing = os.pipe()
        child = os.fork()
        if not child:
            try:
                said = run(klipper, config, job, out)
            except BaseException as why:  # noqa: BLE001
                said = f"{type(why).__name__}: {why}"
            os.write(writing, said.replace("\n", " ")[:4000].encode())
            os._exit(0)
        os.close(writing)
        with os.fdopen(reading) as answer:
            said = answer.read()
        os.waitpid(child, 0)
        print(said or "it died", flush=True)


if __name__ == "__main__":
    main()
