#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares every step that Print Secure's motors take with those of Klipper.

    compare.py fuzz [first] [count]  printers and jobs made up from these seeds
    compare.py seed <number> [dir]   one of them, in more detail, and kept in a directory
    compare.py bends [first] [count] the same with objects left out, skew, a bed that leans and
                                     towers to find a setting with; and `bend <number> [dir]`
    compare.py ways [first] [count]  the first again, on CoreXZ and the hybrids of CoreXY and CoreXZ
    compare.py job <printer.cfg> <job.gcode> [X Y Z]

Both get the same printer.cfg and the same G-code. Klipper (`reference.py`) says when its
own code steps; of Print Secure the pulses on the pins of a simulated chip count
(`tools/motion-sim/src/bin/steps.rs`). See README.md.

With `LOOK_AHEAD=far` Print Secure keeps more moves than fit on the chip. Then all has to be
the same; without it a job of very short moves is slower where Klipper looks further ahead.
"""

import json
import multiprocessing
import os
import subprocess
import sys
import tempfile

import numpy as np

import printers
from motion import SHARE, Motion

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KLIPPER = os.environ.get("KLIPPER", os.path.join(ROOT, "target", "klipper"))
STEPS = os.environ.get("STEPS", os.path.join(ROOT, "target", "release", "steps"))
# What parts a job into scenes that are compared each by itself: both stand still.
REST = "G4 P2000"
# How far off a step may be: in seconds, in seconds for each second since both began, and in
# millimetres at the speed that the motor has there.
CLOSE = 5e-6
DRIFT = 2e-6
PLACE = 0.001
# To count by: from a thousandth of a µs or µm on, each a hundredth more than the last.
SIZES = 1.01 ** np.arange(-700, 1800)


class Klipper:
    """Klipper, kept at hand to run one job after the other."""

    def __init__(self):
        self.process = subprocess.Popen(
            [sys.executable, os.path.join(HERE, "reference.py"), KLIPPER],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )

    def run(self, config, job, out):
        self.process.stdin.write(f"{config}\t{job}\t{out}\n")
        self.process.stdin.flush()
        return self.process.stdout.readline().strip()


def without(config, *sections):
    """A printer.cfg without the sections that are not Klipper's."""
    kept, keep = [], True
    for line in config.splitlines():
        if line.startswith("["):
            keep = line.strip("[]") not in sections
        if keep:
            kept.append(line)
    return "\n".join(kept) + "\n"


def setting(config, section, key, otherwise=None):
    inside = False
    for line in config.splitlines():
        if line.startswith("["):
            inside = line == f"[{section}]"
        elif inside and line.split(":")[0].strip() == key:
            return line.split(":", 1)[1].strip()
    return otherwise


def towers(config):
    """Where a delta's towers stand, and how long the arm of each is."""
    radius = float(setting(config, "printer", "delta_radius"))
    first = setting(config, "stepper_a", "arm_length")
    for name, angle in zip("abc", (210, 330, 90)):
        section = f"stepper_{name}"
        angle = np.radians(float(setting(config, section, "angle", angle)))
        arm = float(setting(config, section, "arm_length", first))
        yield (radius * np.cos(angle), radius * np.sin(angle)), arm


# So much of X, Y and Z for each motor.
MIXES = {
    "corexy": [[1, 1, 0], [1, -1, 0], [0, 0, 1]],
    "corexz": [[1, 0, 1], [0, 1, 0], [1, 0, -1]],
    "hybrid_corexy": [[1, -1, 0], [0, 1, 0], [0, 0, 1]],
    "hybrid_corexz": [[1, 0, -1], [0, 1, 0], [0, 0, 1]],
}


def head(config, stands):
    """Where the head is with the motors there, for Klipper to begin from the same."""
    a, b, c = stands
    kinematics = setting(config, "printer", "kinematics")
    if kinematics in MIXES:
        return [float(v) for v in np.linalg.solve(np.array(MIXES[kinematics], float), [a, b, c])]
    if kinematics != "delta":
        return [a, b, c]
    places, arms = zip(*towers(config))
    spheres, arms = np.column_stack([places, [a, b, c]]), np.array(arms)
    # The lower of the two places that are an arm's length from all three.
    x = spheres[1] - spheres[0]
    d = np.linalg.norm(x)
    x /= d
    y = spheres[2] - spheres[0]
    i = x @ y
    y = y - i * x
    j = np.linalg.norm(y)
    y /= j
    z = np.cross(x, y)
    u = (arms[0] ** 2 - arms[1] ** 2 + d * d) / (2 * d)
    v = (arms[0] ** 2 - arms[2] ** 2 + i * i + j * j - 2 * i * u) / (2 * j)
    w = np.sqrt(arms[0] ** 2 - u * u - v * v)
    both = [spheres[0] + u * x + v * y + s * w * z for s in (1, -1)]
    return list(min(both, key=lambda p: p[2]))


def record(klipper, config, job, at, place):
    """Runs a job on both. Returns the steps of each motor of both, how Print Secure went
    and Klipper's plan."""
    ours, theirs = (os.path.join(place, n) for n in ("ours.cfg", "theirs.cfg"))
    with open(ours, "w") as file:
        file.write(config)
    with open(theirs, "w") as file:
        file.write(without(config, "home_secure"))
        file.write("[mcu]\nserial: /dev/null\n[force_move]\nenable_force_move: True\n")
    name = os.path.join(place, "job.gcode")
    with open(name, "w") as file:
        file.write(job)
    out = os.path.join(place, "steps.bin")
    done = subprocess.run(
        [STEPS, ours, name, out, *(f"{v:.4f}" for v in at)],
        capture_output=True,
        text=True,
    )
    if done.returncode:
        raise RuntimeError(f"Print Secure: {done.stderr.strip()[:500]}")
    told = json.loads(done.stdout)
    if not told["done"]:
        raise RuntimeError(f"Print Secure: {told}")
    words = np.fromfile(out, "<u8")
    us = []
    for motor in range(4):
        of = words[(words >> 1 & 15) == motor]
        us.append(((of >> 5) / 1e6, np.where(of & 1, 1, -1)))
    # Klipper begins with its motors at the same places between two steps.
    x, y, z = head(config, told["stands"][:3])
    with open(name, "w") as file:
        file.write(f"SET_KINEMATIC_POSITION X={x:.9f} Y={y:.9f} Z={z:.9f}\nG90\n")
        file.write("G1 X{:.4f} Y{:.4f} Z{:.4f} F600\n".format(*at))
        file.write(f"{REST}\nG1 F1500\n{job}")
    npz = os.path.join(place, "steps.npz")
    said = klipper.run(theirs, name, npz)
    if said != "ok":
        raise RuntimeError(f"Klipper: {said}")
    with np.load(npz) as found:
        them = [(np.abs(found[m]), np.sign(found[m]).astype(int)) for m in "xyze"]
        plan = found["plan"]
        kinematics = setting(config, "printer", "kinematics")
        motion = Motion(
            plan,
            (found["shaped"], found["shapers"]),
            (found["smoothed"], found["smooth"]),
            list(towers(config)) if kinematics == "delta" else None,
            MIXES.get(kinematics),
        )
    # Where the motors stood when both began.
    motion.stands = [*(told["stands"][:3]), 0.0]
    begins = plan[:, 0]
    ends = begins + plan[:, 1:4].sum(axis=1)
    rests = np.flatnonzero(begins[1:] - ends[:-1] > 1.0)
    scenes = [
        plan[a:b]
        for a, b in zip(np.r_[0, rests + 1], np.r_[rests + 1, len(plan)])
    ]
    return us, them, told, scenes, motion


def parts(motors, gap=1.2):
    """The times at which everything has stood still for a while."""
    times = np.sort(np.concatenate([t for t, _ in motors]))
    if not len(times):
        return []
    breaks = np.flatnonzero(np.diff(times) > gap)
    begins = times[np.r_[0, breaks + 1]]
    ends = times[np.r_[breaks, len(times) - 1]]
    return list(zip(begins, ends))


def match(us, them):
    """By how much ours is later than Klipper's, for each step that both take to the same
    place in the same direction. Each motor is when it steps, which way, and where that brings
    it."""
    (t_us, d_us, n_us), (t_them, d_them, n_them) = us, them
    if not len(t_us) or not len(t_them):
        return np.zeros(0)
    a, b = (2 * n.astype(float) + (d > 0) for n, d in ((n_us, d_us), (n_them, d_them)))
    span = 4 * (max(t_us[-1], t_them[-1]) + 1)
    keys = a * span + t_us
    order = np.argsort(keys)
    keys = keys[order]
    wanted = b * span + t_them
    after = np.clip(np.searchsorted(keys, wanted), 1, max(len(keys) - 1, 1))
    if len(keys) == 1:
        near = np.zeros(len(wanted), int)
    else:
        near = np.where(
            np.abs(keys[after] - wanted) < np.abs(keys[after - 1] - wanted),
            after,
            after - 1,
        )
    found = a[order[near]] == b
    return t_us[order[near[found]]] - t_them[found]


def apart(us, them):
    """How many steps the two are apart at most."""
    times = np.concatenate([us[0], them[0]])
    if not len(times):
        return 0
    change = np.concatenate([us[1], -them[1]])
    begin = [n[0] - d[0] if len(n) else None for _, d, n in (us, them)]
    begin = 0 if None in begin else begin[0] - begin[1]
    path = np.cumsum(change[np.argsort(times, kind="stable")])
    return int(np.abs(begin + path).max())


def lengths(config):
    """How far a step of each motor goes, in millimetres."""
    names = "abc" if setting(config, "printer", "kinematics") == "delta" else "xyz"
    for section in [*(f"stepper_{name}" for name in names), "extruder"]:
        turn = float(setting(config, section, "rotation_distance"))
        yield turn / 200 / float(setting(config, section, "microsteps"))


def gains(plan, begin):
    """How much sooner Klipper is by then than its own rules have it, in seconds.

    Where the head goes straight back the way it came, both have it come to rest. Rounding
    has Klipper take some of these corners at less than a hundredth of a millimetre a second
    instead, which saves it a microsecond or two each time.
    """
    if plan is None:
        return lambda t: 0.0 * t
    way = plan[:, SHARE : SHARE + 3]
    back = np.r_[False, np.linalg.norm(way[1:] + way[:-1], axis=1) < 1e-7]
    slow = back & (plan[:, 4] > 0) & np.any(way != 0, axis=1)
    when, saved = plan[slow, 0] - begin, np.cumsum(2 * plan[slow, 4] / plan[slow, 7])
    return lambda t: np.r_[0.0, saved][np.searchsorted(when, t)]


def settle(us, shift, begin, motion):
    """What is still wrong with how much later ours are, by the first steps of all motors: a
    quick one tells the time better than a slow one."""
    late, speed = [np.zeros(0)], [np.zeros(0)]
    for i, (t, d, n) in enumerate(us):
        t, d = begin + t[:400] - shift, d[:400]
        if len(t) < 2:
            continue
        there, before, after = (motion.motor(i, t + by) for by in (0, -5e-6, 5e-6))
        going = (after - before) / 1e-5
        steady = np.r_[False, d[1:] == d[:-1]] & (np.abs(going) > 1.0)
        off = there - motion.stands[i] - (n[:400] - 0.5 * d) * motion.length[i]
        late.append(off[steady] / going[steady])
        speed.append(np.abs(going[steady]))
    late, speed = np.concatenate(late), np.concatenate(speed)
    if not len(late):
        return 0.0
    order = np.argsort(late)
    share = np.cumsum(speed[order]) / speed.sum()
    found = float(late[order][np.searchsorted(share, 0.5)])
    # Anything else is no matter of a few steps.
    return found if abs(found) < 2e-4 else 0.0


def compare(us, them, scenes, motion, length):
    """What is different in each scene. `length` is that of each motor's steps."""
    ours, theirs = parts(us), parts(them)
    found = []
    # The first of Klipper's is only its way to the place where the job begins, which it may
    # be at already as far as whole steps go.
    if len(theirs) - len(ours) == 1:
        theirs = theirs[1:]
    if len(theirs) != len(ours):
        raise RuntimeError(f"{len(ours)} scenes, {len(theirs)} of Klipper's")
    motion.length = length
    us, them = ([(t, d, np.cumsum(d)) for t, d in motors] for motors in (us, them))
    for index, ((a0, a1), (b0, b1)) in enumerate(zip(ours, theirs)):

        def cut(motor, lo, hi):
            inside = (motor[0] >= lo) & (motor[0] <= hi)
            return motor[0][inside] - lo, motor[1][inside], motor[2][inside]

        us_now = [cut(m, a0, a1) for m in us]
        them_now = [cut(m, b0, b1) for m in them]
        matches = [match(a, b) for a, b in zip(us_now, them_now)]
        # Everything is as late as the slowest filter, by design.
        begin = np.concatenate([late[:400] for late in matches])
        shift = float(np.median(begin)) if len(begin) else 0.0
        shift += settle(us_now, shift, b0, motion)
        plan = next(
            (s for s in scenes if s[0, 0] - 0.5 < b0 and b1 < s[-1, :4].sum() + 0.5), None
        )
        scene = {
            "gains": gains(plan, b0),
            "scene": index,
            "seconds": float(b1 - b0),
            "drift": float(
                np.median([late[-50:].mean() - shift for late in matches if len(late)] or [0.0])
            ),
            "motors": [],
            "plan": plan,
            "start": b0,
        }
        for i, (theirs_now, (t_us, d_us, n_us), one) in enumerate(
            zip(them_now, us_now, length)
        ):
            t, d, n = theirs_now
            if not len(t) and not len(t_us):
                scene["motors"].append(None)
                continue
            # Ours in Klipper's time.
            ours = t_us - shift
            ours = ours - scene["gains"](ours)
            # Where Klipper has the motor when it steps, and where it does when ours does,
            # less where a step is due: halfway to the next place that a motor can be at.
            off = [
                motion.motor(i, b0 + when) - motion.stands[i] - (place - 0.5 * way) * one
                for when, way, place in ((t, d, n), (ours, d_us, n_us))
            ]
            # Next to where it turns round, or may have since the last scene.
            turned = np.r_[True, d_us[1:] != d_us[:-1]] if len(t_us) else np.zeros(0, bool)
            scene["motors"].append(
                {
                    "at": ours,
                    "way": d_us,
                    "turned": turned,
                    "length": one,
                    "off": off[1],
                    "speed": np.abs(
                        motion.motor(i, b0 + ours + 5e-6)
                        - motion.motor(i, b0 + ours - 5e-6)
                    )
                    / 1e-5,
                    # What is wrong with the sums here, which should be next to nothing.
                    "sums": np.abs(off[0]).max(initial=0),
                    "steps": len(t),
                    "more": len(t_us) - len(t),
                    "apart": apart((ours, d_us, n_us), theirs_now),
                }
            )
        found.append(scene)
    return found


def judge(scene):
    """What of a scene is not as it should be. When a motor of ours steps, Klipper has to have
    it where a step is due, to within `PLACE` and as far as it goes in the time that the two
    may be apart. The first step after it has turned round may come up to a quarter of a step
    later (README.md)."""
    wrong = []
    for name, motor in zip("XYZE", scene["motors"]):
        if motor is None:
            continue
        if motor["sums"] > 2e-5:
            wrong.append(f"{name}: Klipper's own steps are {motor['sums']:.6f} mm off")
        # Less than nothing for too early.
        off = motor["off"] * motor["way"]
        late = np.where(motor["turned"], 0.25 * motor["length"], 0.0)
        speed = motor["speed"]
        drift = (CLOSE + DRIFT * motor["at"]) * speed
        bad = (off < -PLACE - drift) | (off > PLACE + late + drift)
        if bad.any():
            worst = np.argmax(np.where(bad, np.abs(off), 0))
            wrong.append(
                f"{name}: {bad.sum()} of {len(off)} steps off from"
                f" {motor['at'][np.argmax(bad)]:.4f} s on, up to {1e3 * off[worst]:.2f} um at"
                f" {motor['at'][worst]:.4f} s, {speed[worst]:.1f} mm/s"
            )
        most = np.ceil(((PLACE + drift) / motor["length"]).max(initial=0))
        if motor["apart"] > 1 + most * (drift.max(initial=0) > PLACE):
            wrong.append(f"{name}: {motor['apart']} steps apart")
    return wrong


def measures(motor):
    """How far off each step is, in µs and in µm, but for those after a motor has turned round.
    Below 1 mm/s times say little: there a motor takes long to get anywhere."""
    off = np.abs(motor["off"])
    quick = ~motor["turned"] & (motor["speed"] > 1.0)
    return 1e6 * off[quick] / motor["speed"][quick], 1e3 * off[~motor["turned"]]


def tell(scene):
    """What there is to see of a scene."""
    lines = [
        f"  scene {scene['scene']}: {scene['seconds']:.3f} s,"
        f" ours {1e6 * scene['drift']:+.0f} us later at the end"
    ]
    for name, motor in zip("XYZE", scene["motors"]):
        if motor is None or not len(motor["off"]):
            continue
        late, off = measures(motor)
        middle, most = np.quantile(late, (0.5, 0.99)) if len(late) else (0, 0)
        lines.append(
            f"    {name}: {motor['steps']} steps; when: half within {middle:.2f} us, 99%"
            f" {most:.2f}, all {late.max(initial=0):.2f}; where: all within"
            f" {off.max(initial=0):.2f} um; {motor['turned'].sum()} turns, {motor['more']:+d} steps"
        )
    return "\n".join(lines + [f"    WRONG {why}" for why in judge(scene)])


def made(seed):
    """`BENDS=1`: with what is done to a move on its way to the motors."""
    return (printers.bent if os.environ.get("BENDS") else printers.made_up)(seed)


def one(klipper, config, at, job):
    with tempfile.TemporaryDirectory() as place:
        us, them, told, scenes, motion = record(klipper, config, job, at, place)
    return compare(us, them, scenes, motion, list(lengths(config))), told


def tally(values):
    """How many there are of each size, and the largest."""
    counts, _ = np.histogram(np.maximum(values, SIZES[0]), SIZES)
    return counts, values.max(initial=0)


def work(seeds, results):
    """Compares made-up jobs until there are none left."""
    klipper = Klipper()
    while (seed := seeds.get()) is not None:
        try:
            scenes, told = one(klipper, *made(seed))
            wrong = [f"scene {s['scene']}: {w}" for s in scenes for w in judge(s)]
            if told["bad"]:
                wrong.append(f"{told['bad']} bad pulses")
            motors = [m for s in scenes for m in s["motors"] if m is not None]
            late, off = (
                np.concatenate([np.zeros(0), *all]) for all in zip(*map(measures, motors))
            )
            turns = sum(int(m["turned"].sum()) for m in motors)
            seconds = sum(s["seconds"] for s in scenes)
            tallies = tally(late), tally(off)
            results.put((seed, wrong, tallies, turns, len(scenes), seconds))
        except Exception as why:  # noqa: BLE001
            nothing = tally(np.zeros(0)), tally(np.zeros(0))
            wrong = [f"{type(why).__name__}: {why}"]
            results.put((seed, wrong, nothing, 0, 0, 0))
    results.put(None)


def build_helper():
    """Klipper compiles its C code when it is first used. Two that do so at once get in each
    other's way, so it is done before there are several."""
    code = "import sys; sys.path.insert(0, sys.argv[1]); import chelper; chelper.get_ffi()"
    klippy = os.path.join(KLIPPER, "klippy")
    subprocess.run([sys.executable, "-c", code, klippy], check=True)


def fuzz(first, count):
    build_helper()
    seeds, results = multiprocessing.Queue(), multiprocessing.Queue()
    workers = os.cpu_count() or 1
    for seed in range(first, first + count):
        seeds.put(seed)
    for _ in range(workers):
        seeds.put(None)
        multiprocessing.Process(target=work, args=(seeds, results), daemon=True).start()
    bad, all_tallies, turns, scenes, times = 0, [], 0, 0, []
    while workers:
        result = results.get()
        if result is None:
            workers -= 1
            continue
        seed, wrong, tallies, turned, parted, seconds = result
        all_tallies.append(tallies)
        turns += turned
        scenes += parted
        times.append(seconds)
        if wrong:
            bad += 1
            print(f"seed {seed}: " + "\n    ".join(wrong[: int(os.environ.get("TELL", 1))]), flush=True)
    late, off = zip(*all_tallies)
    steps = sum(counts.sum() for counts, _ in off) + turns
    print(
        f"{count} jobs, {scenes} scenes, {sum(times) / 60:.1f} minutes;"
        f" {steps} steps, at {turns} of which a motor turns round"
    )
    for what, tallies, unit in (("when", late, "us"), ("where", off, "um")):
        counts, most = zip(*tallies)
        share = np.cumsum(sum(counts)) / max(sum(c.sum() for c in counts), 1)
        half, nearly, all_but = (SIZES[1:][np.searchsorted(share, q)] for q in (0.5, 0.99, 0.9999))
        print(
            f"{what}: half of the steps within {half:.3f} {unit}, 99% {nearly:.3f},"
            f" 99.99% {all_but:.3f}, all {max(most):.3f}"
        )
    print(f"{bad} jobs wrong")
    return 1 if bad else 0


def ways(kinematics, first, count):
    os.environ["KINEMATICS"] = kinematics
    print(kinematics)
    return fuzz(first, count)


def main():
    what, *rest = sys.argv[1:] or ["fuzz"]
    if what in ("bends", "bend"):
        os.environ["BENDS"] = "1"
        what = {"bends": "fuzz", "bend": "seed"}[what]
    if what == "job":
        config, job = (open(name).read() for name in rest[:2])
        at = [float(v) for v in rest[2:5]] or [100.0, 100.0, 10.0]
        scenes, told = one(Klipper(), config, at, job)
        print(told)
        for scene in scenes:
            print(tell(scene))
        return int(any(judge(scene) for scene in scenes))
    if what == "seed":
        config, at, job = made(int(rest[0]))
        if len(rest) > 1:
            for name, text in (("printer.cfg", config), ("job.gcode", job)):
                with open(os.path.join(rest[1], name), "w") as file:
                    file.write(text)
        scenes, told = one(Klipper(), config, at, job)
        for scene in scenes:
            print(tell(scene))
        return int(any(judge(scene) for scene in scenes))
    if what == "fuzz":
        first, count = (int(v) for v in (rest + ["1", "100"][len(rest) :]))
        return fuzz(first, count)
    if what == "ways":
        # Those that hardly any printer has.
        return any([
            ways(way, *(int(v) for v in (rest + ["1", "10"][len(rest) :])))
            for way in ("corexz", "hybrid_corexy", "hybrid_corexz")
        ])
    raise SystemExit(__doc__)


if __name__ == "__main__":
    sys.exit(main())
