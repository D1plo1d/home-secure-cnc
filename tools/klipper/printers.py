# SPDX-License-Identifier: AGPL-3.0-or-later
"""Printers and jobs to compare on, made up from a seed or for one thing each."""

import math
import random

REST = "G4 P2000"


def printer(
    kinematics="cartesian",
    speed=300,
    accel=3000,
    z_speed=10,
    z_accel=100,
    corner=5,
    cruise=0.5,
    advance=0,
    smooth=0.04,
    shapers=None,
    microsteps=16,
    turn=40,
    z_turn=8,
    e_turn=33.5,
    e_speed=None,
    e_accel=None,
    jump=1,
    nozzle=0.4,
):
    """A printer.cfg that both read."""
    pins = iter(f"gpio{n}" for n in range(64))

    def motor(name, turn, microsteps):
        return (
            f"[{name}]\nstep_pin: {next(pins)}\ndir_pin: {next(pins)}\n"
            f"enable_pin: {next(pins)}\nrotation_distance: {turn}\nmicrosteps: {microsteps}\n"
        )

    text = (
        f"[printer]\nkinematics: {kinematics}\nmax_velocity: {speed}\nmax_accel: {accel}\n"
        f"max_z_velocity: {z_speed}\nmax_z_accel: {z_accel}\n"
        f"square_corner_velocity: {corner}\nminimum_cruise_ratio: {cruise}\n"
    )
    if kinematics == "delta":
        text += "delta_radius: 124.4\nminimum_z_position: -5\n"
        for name, arm in zip("abc", (280, 280.3, 279.8)):
            text += motor(f"stepper_{name}", turn, microsteps)
            text += (
                f"endstop_pin: ^{next(pins)}\nposition_endstop: 300\narm_length: {arm}\n"
                "homing_speed: 50\n"
            )
    else:
        for name, turns, size, homing in (
            ("x", turn, 250, 60),
            ("y", turn, 250, 60),
            ("z", z_turn, 200, 8),
        ):
            text += motor(f"stepper_{name}", turns, microsteps if name != "z" else 16)
            text += (
                f"endstop_pin: ^{next(pins)}\nposition_endstop: 0\nposition_max: {size}\n"
                f"homing_speed: {homing}\n"
            )
    text += motor("extruder", e_turn, 16)
    text += (
        f"nozzle_diameter: {nozzle}\nfilament_diameter: 1.75\nheater_pin: {next(pins)}\n"
        "sensor_type: EPCOS 100K B57560G104F\nsensor_pin: analog0\ncontrol: pid\n"
        "pid_kp: 21.5\npid_ki: 1.06\npid_kd: 109\nmin_temp: 0\nmax_temp: 290\n"
        "min_extrude_temp: 0\nmax_extrude_only_distance: 200\n"
        "max_extrude_cross_section: 50\n"
        f"pressure_advance: {advance}\npressure_advance_smooth_time: {smooth}\n"
        f"instantaneous_corner_velocity: {jump}\n"
    )
    if e_speed is not None:
        text += f"max_extrude_only_velocity: {e_speed}\n"
    if e_accel is not None:
        text += f"max_extrude_only_accel: {e_accel}\n"
    if shapers:
        kind, x, y, damping = shapers
        text += (
            f"[input_shaper]\nshaper_type: {kind}\nshaper_freq_x: {x}\nshaper_freq_y: {y}\n"
            f"damping_ratio_x: {damping}\ndamping_ratio_y: {damping}\n"
        )
    return text + "[home_secure]\nfilament_path: 0\n"


class Job:
    """Writes G-code, and knows where it is."""

    def __init__(self, dice, at, reach, layer=0.2):
        self.dice, self.at, self.reach, self.layer = dice, list(at), reach, layer
        self.lines = ["G90", "M83"]
        self.f = None
        # Whether places, and filament, are said from where it is; and what it counts.
        self.from_here, self.e_from_here, self.e = False, True, 0.0

    def count(self, from_here, e_from_here):
        """Changes how places and filament are said. After `G91` both are from here, whatever
        `M82` says."""
        self.from_here, self.e_from_here = from_here, e_from_here
        self.lines += ["M83" if e_from_here else "M82", "G91" if from_here else "G90"]

    def inside(self, x, y):
        low, high = self.reach
        if low < 0:  # A round bed.
            far = math.hypot(x, y)
            return (x, y) if far <= high else (x * high / far, y * high / far)
        return min(max(x, low), high), min(max(y, low), high)

    def go(self, x=None, y=None, z=None, e=None, f=None, digits=3):
        words = []
        # Print Secure joins moves shorter than this to the next one (README.md), which is
        # not what is looked for here.
        here = [round(v, digits) for v in self.inside(*(
            self.at[i] if v is None else v for i, v in enumerate((x, y))))]
        there = [*here, self.at[2] if z is None else round(z, digits)]
        still = there == self.at
        if all(abs(a - b) < 0.006 for a, b in zip(there, self.at)) and not (
            still and abs(e or 0) > 0.01
        ):
            return
        if x is not None or y is not None:
            x, y = self.inside(self.at[0] if x is None else x, self.at[1] if y is None else y)
        for i, (letter, to) in enumerate(zip("XYZ", (x, y, z))):
            if to is not None and round(to, digits) != self.at[i]:
                before, self.at[i] = self.at[i], round(to, digits)
                said = self.at[i] - before if self.from_here else self.at[i]
                words.append(f"{letter}{said:.{digits}f}")
        if e is not None and round(e, 5):
            self.e = round(self.e + round(e, 5), 5)
            said = e if self.from_here or self.e_from_here else self.e
            words.append(f"E{said:.5f}")
        if f is not None:
            f = max(round(f), 60)
            if f != self.f:
                words.append(f"F{f}")
                self.f = f
        if words:
            self.lines.append("G1 " + " ".join(words))

    def say(self, line):
        self.lines.append(line)

    def text(self):
        return "\n".join(self.lines) + "\n"


def spread(dice, low, high):
    """A number between two, as likely to be from one tenth to one as from one to ten."""
    return math.exp(dice.uniform(math.log(low), math.log(high)))


def lines(job, dice, fast):
    """Long lines at any speed."""
    for _ in range(dice.randint(5, 25)):
        x, y = (at + dice.uniform(-60, 60) for at in job.at[:2])
        far = math.dist(job.at[:2], job.inside(x, y))
        job.go(x, y, e=far * dice.choice([0, 0.03, 0.05, 0.1]), f=60 * spread(dice, 10, fast))


def infill(job, dice, fast):
    """Zigzags."""
    along, across = spread(dice, 0.3, 20), dice.uniform(0.2, 0.8)
    turn = dice.uniform(0, math.tau)
    f = 60 * dice.uniform(0.3, 1) * fast
    for i in range(dice.randint(20, 80)):
        x, y = (along * (1 if i % 2 else -1), 0) if dice.random() < 0.7 else (0, across)
        x, y = x * math.cos(turn) - y * math.sin(turn), x * math.sin(turn) + y * math.cos(turn)
        job.go(job.at[0] + x, job.at[1] + y, e=0.04 * math.hypot(x, y), f=f)


def curve(job, dice, fast):
    """Round things in pieces, some with a wave on them."""
    radius, piece = spread(dice, 1, 50), spread(dice, 0.1, 3)
    pieces = min(max(int(math.tau * radius / piece), 6), 900)
    way, begin = dice.choice([1, -1]), dice.uniform(0, math.tau)
    wave, waves = dice.choice([0, 0, 0.05]) * radius, dice.randint(2, 9)
    middle = [job.at[i] - radius * (math.cos, math.sin)[i](begin) for i in range(2)]
    f = 60 * dice.uniform(0.2, 1) * fast
    for i in range(1, pieces + 1):
        angle = begin + way * math.tau * i / pieces
        r = radius + wave * math.sin(waves * (angle - begin))
        x, y = middle[0] + r * math.cos(angle), middle[1] + r * math.sin(angle)
        far = math.dist(job.at[:2], job.inside(x, y))
        job.go(x, y, e=0.04 * far, f=f)


def slices(job, dice, fast):
    """As slicers write it: walls, a way across with filament pulled back, and up."""
    pull = dice.uniform(0.3, 5)
    slow, quick = dice.uniform(20, 0.6 * fast), dice.uniform(0.6 * fast, fast)
    back = 60 * dice.uniform(15, 60)
    for _ in range(dice.randint(2, 4)):
        x0, y0 = job.at[:2]
        size = spread(dice, 2, 40)
        for x, y in ((size, 0), (size, size), (0, size), (0, 0)):
            job.go(x0 + x, y0 + y, e=0.045 * size, f=60 * slow)
        if dice.random() < 0.5:
            # Wipes while it pulls back.
            job.go(x0 + 0.7 * size, y0, e=-0.6 * pull, f=60 * slow)
            job.go(e=-0.4 * pull, f=back)
        else:
            job.go(e=-pull, f=back)
        lift = dice.choice([0, job.layer])
        job.go(z=job.at[2] + lift + job.layer, f=60 * 8)
        job.go(x0 + dice.uniform(-30, 30), y0 + dice.uniform(-30, 30), f=60 * quick)
        if lift:
            job.go(z=job.at[2] - lift, f=60 * 8)
        job.go(e=pull, f=back)


def vase(job, dice, fast):
    """Walls that go up all the way round."""
    radius, pieces = dice.uniform(5, 30), dice.randint(40, 200)
    middle = [job.at[0] - radius, job.at[1]]
    f = 60 * dice.uniform(0.2, 0.8) * fast
    z = job.at[2]
    for i in range(1, 2 * pieces + 1):
        angle = math.tau * i / pieces
        x, y = middle[0] + radius * math.cos(angle), middle[1] + radius * math.sin(angle)
        far = math.dist(job.at[:2], job.inside(x, y))
        job.go(x, y, z + job.layer * i / pieces, 0.04 * far, f)


def wander(job, dice, fast):
    """Anything after anything."""
    for _ in range(dice.randint(20, 120)):
        far, angle = spread(dice, 0.02, 40), dice.uniform(0, math.tau)
        x, y = job.at[0] + far * math.cos(angle), job.at[1] + far * math.sin(angle)
        f = 60 * spread(dice, 5, 1.5 * fast)
        what = dice.random()
        if what < 0.65:
            job.go(x, y, e=dice.choice([0, 0.04, 0.04, 0.2, -0.05]) * far, f=f)
        elif what < 0.75:
            z = min(max(job.at[2] + dice.uniform(-1, 1), 1), 40)
            job.go(x, y, z, 0.04 * far, f)
        elif what < 0.82:
            job.go(z=min(max(job.at[2] + dice.uniform(-1, 1), 1), 40), f=f)
        elif what < 0.92:
            job.go(e=dice.uniform(-2, 2), f=f)
        else:
            job.go(x if dice.random() < 0.5 else None, y, f=f)


def straight(job, dice, fast):
    """One line in many pieces, at changing speeds."""
    angle, pieces = dice.uniform(0, math.tau), dice.randint(10, 100)
    piece = spread(dice, 0.1, 3)
    x0, y0 = job.at[:2]
    f = 60 * dice.uniform(0.2, 1) * fast
    for i in range(1, pieces + 1):
        if dice.random() < 0.15:
            f = 60 * dice.uniform(0.1, 1) * fast
        x, y = x0 + i * piece * math.cos(angle), y0 + i * piece * math.sin(angle)
        far = math.dist(job.at[:2], job.inside(x, y))
        job.go(x, y, e=far * 0.05, f=f)


KINDS = [lines, infill, curve, slices, vase, wander, straight]


def said(job, dice, accel, advance):
    """Something that is not a move, but has to do with how the next ones are planned."""
    what = dice.randrange(11)
    if what == 0:
        job.say(f"M204 S{round(dice.uniform(0.1, 1) * accel)}")
    elif what == 1:
        a, b = (round(dice.uniform(0.1, 1) * accel) for _ in "ab")
        job.say(f"M204 P{a} T{b}")
    elif what == 2:
        job.say(
            f"SET_VELOCITY_LIMIT ACCEL={round(dice.uniform(0.2, 1) * accel)}"
            f" SQUARE_CORNER_VELOCITY={dice.uniform(0.5, 12):.2f}"
        )
    elif what == 3:
        job.say(f"SET_VELOCITY_LIMIT MINIMUM_CRUISE_RATIO={dice.choice([0, 0.3, 0.5, 0.8])}")
    elif what == 4 and advance:
        job.say(f"SET_PRESSURE_ADVANCE ADVANCE={dice.uniform(0.01, 0.1):.4f}")
    elif what == 5:
        job.say(f"M220 S{dice.randint(50, 150)}")
    elif what == 6:
        job.say(f"M221 S{dice.randint(80, 120)}")
    elif what == 7:
        job.e = round(dice.uniform(0, 5), 3)
        job.say(f"G92 E{job.e:.3f}")
    elif what in (8, 9):
        job.count(dice.random() < 0.3, dice.random() < 0.5)
    else:
        job.say(f"M106 S{dice.randrange(256)}")


def made_up(seed):
    """A printer, a place to begin at and a job."""
    dice = random.Random(seed)
    kinematics = dice.choice(["cartesian", "cartesian", "corexy", "corexy", "delta"])
    speed, accel = round(spread(dice, 60, 600)), round(spread(dice, 500, 20000))
    delta = kinematics == "delta"
    advance = dice.choice([0, round(dice.uniform(0.01, 0.1), 4)])
    most = lambda value, limit: round(min(value, limit), 3)
    shapers = None
    if dice.random() < 0.6:
        kind = dice.choice(["zv", "mzv", "mzv", "zvd", "ei", "ei", "2hump_ei", "3hump_ei"])
        low = 45 if "hump" in kind else 25
        shapers = (kind, *(round(dice.uniform(low, 120), 1) for _ in "xy"))
        shapers += (dice.choice([0.1, 0.1, round(dice.uniform(0.02, 0.2), 3)]),)
    config = printer(
        kinematics,
        speed,
        accel,
        z_speed=speed if delta else most(spread(dice, 5, 40), speed),
        z_accel=accel if delta else most(spread(dice, 50, 1000), accel),
        corner=dice.choice([5, 5, 0.1, round(dice.uniform(0.5, 20), 2)]),
        cruise=dice.choice([0.5, 0.5, 0, round(dice.uniform(0, 0.9), 2)]),
        advance=advance,
        # Print Secure rounds the window to a fifth of a millisecond.
        smooth=dice.choice([0.04, 0.04, round(dice.uniform(0.01, 0.05), 3)]),
        shapers=shapers,
        microsteps=dice.choice([16, 16, 32, 64] if speed < 300 else [16, 32]),
        turn=dice.choice([32, 40, 40, 39.87]),
        z_turn=dice.choice([2, 8, 4]),
        e_turn=dice.choice([33.5, 22.6789511, 7.82]),
        e_speed=dice.choice([None, None, round(dice.uniform(20, 120))]),
        e_accel=dice.choice([None, None, round(dice.uniform(300, 10000))]),
        jump=dice.choice([1, 1, round(dice.uniform(0.2, 10), 2)]),
        nozzle=dice.choice([0.4, 0.4, 0.25, 0.8]),
    )
    at = (0, 0, 10) if delta else (120, 120, 10)
    job = Job(dice, at, (-60, 60) if delta else (10, 240))
    for _ in range(dice.randint(3, 6)):
        dice.choice(KINDS)(job, dice, speed)
        for _ in range(dice.choice([0, 1, 1, 2])):
            said(job, dice, accel, advance)
            if dice.random() < 0.7:
                dice.choice(KINDS)(job, dice, speed)
        if dice.random() < 0.7:
            job.say(REST)
    return config, at, job.text()
