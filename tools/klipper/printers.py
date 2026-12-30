# SPDX-License-Identifier: AGPL-3.0-or-later
"""Printers and jobs to compare on, made up from a seed or for one thing each."""

import math
import os
import random

REST = "G4 P2000"


def switch(pins, at, most, speed):
    return f"endstop_pin: ^{next(pins)}\nposition_endstop: {at}\nposition_max: {most}\nhoming_speed: {speed}\n"


def rotary_delta(motor, pins, turn, z_turn, microsteps, more):
    text = "shoulder_radius: 33.9\nshoulder_height: 412.9\nminimum_z_position: -5\n"
    for name, upper, lower in zip("abc", (170, 170.2, 169.9), (320, 320.1, 319.7)):
        text += motor(f"stepper_{name}", None, microsteps)
        text += (
            f"gear_ratio: 107:16, 60:16\nendstop_pin: ^{next(pins)}\nposition_endstop: 252\n"
            f"upper_arm_length: {upper}\nlower_arm_length: {lower}\nhoming_speed: 50\n"
        )
    return text


def deltesian(motor, pins, turn, z_turn, microsteps, more):
    text = "".join(f"{key}: {value}\n" for key, value in (more or {}).items())
    for name in ("left", "right"):
        text += motor(f"stepper_{name}", turn, microsteps)
        text += f"endstop_pin: ^{next(pins)}\nposition_endstop: 268\nhoming_speed: 50\n"
        text += "arm_length: 217\narm_x_length: 160\n"
    return text + motor("stepper_y", turn, microsteps) + switch(pins, 0, 250, 60)


def polar(motor, pins, turn, z_turn, microsteps, more):
    text = f"max_angular_velocity: {more or 6}\n" + motor("stepper_bed", None, microsteps)
    text += "gear_ratio: 80:16\n" + motor("stepper_arm", turn, microsteps)
    text += switch(pins, 200, 200, 50)
    return text + motor("stepper_z", z_turn, 16) + switch(pins, 0, 200, 8)


def winch(motor, pins, turn, z_turn, microsteps, more):
    text = ""
    for name, at in (
        ("a", (0, -900, -100)),
        ("b", (950, 700, -100)),
        ("c", (-900, 720, -110)),
        ("d", (0, 0, 1200)),
    ):
        text += motor(f"stepper_{name}", turn, microsteps, name == "d")
        text += "".join(f"anchor_{axis}: {at}\n" for axis, at in zip("xyz", at))
    return text


# What the motors of a machine may go by that says so of each.
MIXED = (
    ("x+y", "x-y", "z"),
    ("x", "x-y", "z"),
    ("x", "y", "z", "x-0.5*y"),
    ("x+0.25*z", "y-0.25*z", "z"),
    ("x+y", "x-y", "z", "x", "y"),
)


def generic_cartesian(motor, pins, turn, z_turn, microsteps, more):
    text = ""
    for name, most, speed in (("x", 250, 60), ("side", 250, 60), ("z", 200, 8)):
        text += f"[carriage {name}]\n" + switch(pins, 0, most, speed)
        text += "axis: y\n" if name == "side" else ""
    for i, by in enumerate(more or MIXED[0]):
        turns, fine = (z_turn, 16) if by == "z" else (turn, microsteps)
        text += motor(f"stepper m{i}", turns, fine, i > 2)
        text += f"carriages: {by.replace('y', 'side')}\n"
    return text


KINDS_OF = {
    "rotary_delta": rotary_delta,
    "deltesian": deltesian,
    "polar": polar,
    "winch": winch,
    "generic_cartesian": generic_cartesian,
}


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
    back=None,
    more=None,
):
    """A printer.cfg that both read."""
    pins = iter(f"gpio{n}" for n in range(54))

    # Those that motors beyond the first of each axis may be on.
    spare = iter(("gpio54", "gpio55", "gpio56", "gpio57"))

    def motor(name, turn, microsteps, is_more=False):
        own = spare if is_more else pins
        return (
            f"[{name}]\nstep_pin: {next(own)}\ndir_pin: {next(own)}\n"
            f"enable_pin: {next(pins)}\nmicrosteps: {microsteps}\n"
            + (f"rotation_distance: {turn}\n" if turn else "")
        )

    text = (
        f"[printer]\nkinematics: {kinematics}\nmax_velocity: {speed}\nmax_accel: {accel}\n"
        # Klipper has neither for a winch, and only the first for arms with elbows.
        + (f"max_z_velocity: {z_speed}\n" if kinematics != "winch" else "")
        + (f"max_z_accel: {z_accel}\n" if kinematics not in ("winch", "rotary_delta") else "")
        + f"square_corner_velocity: {corner}\nminimum_cruise_ratio: {cruise}\n"
    )
    if kinematics in KINDS_OF:
        text += KINDS_OF[kinematics](motor, pins, turn, z_turn, microsteps, more)
    elif kinematics == "delta":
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
            # A belt that goes by two axes is as fine for both.
            ("z", turn if "xz" in kinematics else z_turn, 200, 8),
        ):
            text += motor(f"stepper_{name}", turns, microsteps if name != "z" or "xz" in kinematics else 16)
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
    if back:
        text += "[firmware_retraction]\n" + "".join(f"{k}: {v}\n" for k, v in back.items())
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
        # What is taken off places to say them, what of that is `SET_GCODE_OFFSET`'s, and the
        # states that were saved.
        self.zero, self.offset, self.saved = [0.0] * 3, [0.0] * 4, {}
        # Pressure advance.
        self.advance = 0

    def move_zero(self, by, goes):
        """`SET_GCODE_OFFSET`."""
        words = []
        for i, add in by.items():
            add = round(add, 3)
            to = round(self.offset[i] + add, 3)
            if self.dice.random() < 0.5:
                words.append(f"{'XYZE'[i]}={to:.3f}")
            else:
                words.append(f"{'XYZE'[i]}_ADJUST={add:.3f}")
            self.offset[i] = to
            if i < 3:
                self.zero[i] = round(self.zero[i] + add, 3)
                if goes:
                    self.at[i] = round(self.at[i] + add, 3)
        if goes:
            words.append("MOVE=1")
            if self.dice.random() < 0.5:
                words.append(f"MOVE_SPEED={self.dice.uniform(5, 100):.1f}")
        self.say("SET_GCODE_OFFSET " + " ".join(words))

    def save(self, name):
        self.saved[name] = (
            self.from_here,
            self.e_from_here,
            self.e,
            list(self.zero),
            list(self.offset),
            list(self.at),
            self.f,
        )
        self.say(f"SAVE_GCODE_STATE NAME={name}")

    def restore(self, name, goes):
        (self.from_here, self.e_from_here, self.e, zero, offset, at, self.f) = self.saved[name]
        self.zero, self.offset = list(zero), list(offset)
        words = f"RESTORE_GCODE_STATE NAME={name}"
        if goes:
            self.at = list(at)
            words += " MOVE=1"
            if self.dice.random() < 0.5:
                words += f" MOVE_SPEED={self.dice.uniform(5, 200):.1f}"
        self.say(words)

    def count(self, from_here, e_from_here):
        """Changes how places and filament are said. After `G91` both are from here, whatever
        `M82` says."""
        self.from_here, self.e_from_here = from_here, e_from_here
        self.lines += ["M83" if e_from_here else "M82", "G91" if from_here else "G90"]

    def inside(self, x, y):
        low, high = self.reach
        if isinstance(low, tuple):  # A side of the bed.
            return min(max(x, low[0]), high[0]), min(max(y, low[1]), high[1])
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
        if e is not None and e > 0 and here != self.at[:2]:
            # At the edge there may be next to nothing left of a line, and no motor pushes that
            # much filament in that time.
            e = min(e, 0.5 * math.dist(here, self.at[:2]))
        if x is not None or y is not None:
            x, y = self.inside(self.at[0] if x is None else x, self.at[1] if y is None else y)
        for i, (letter, to) in enumerate(zip("XYZ", (x, y, z))):
            if to is not None and round(to, digits) != self.at[i]:
                before, self.at[i] = self.at[i], round(to, digits)
                said = self.at[i] - (before if self.from_here else self.zero[i])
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


# What people have in their printer.cfg. Each of them leaves the head and how places are said as
# it was, so that it is known where the job goes on.
MACROS = '''
[gcode_macro PURGE_LINE]
description: Lays down a line as long as there is room for
variable_count: 0
variable_speeds: [1200, 2400.5, 900]
gcode:
    {% set LENGTH = params.LENGTH|default(20)|float %}  # so long
    {% set AMOUNT = params.AMOUNT|default(0.04)|float %}
    {% set at = printer.toolhead.position %}
    {% set way = -1 if at.x > 0 else 1 %}
    {% if at.x + way * LENGTH > printer.toolhead.axis_maximum.x - 1
          or at.x + way * LENGTH < printer.toolhead.axis_minimum.x + 1 %}
        {% set way = -way %}
    {% endif %}
    SAVE_GCODE_STATE NAME=purge
    G91
    M83
    {% for speed in speeds %}
        G1 X{way * LENGTH} Y0.4 E{LENGTH * AMOUNT} F{speed}
        {% if not loop.last %}
            G1 X{ -way * LENGTH } Y{'%.2f' % 0.3} F{ (speed * 2)|int }
        {% endif %}
    {% endfor %}
    SET_GCODE_VARIABLE MACRO=PURGE_LINE VARIABLE=count VALUE={count + 1}
    _RETURN NAME=purge

[gcode_macro _RETURN]
gcode:
    {% set count = printer["gcode_macro PURGE_LINE"].count|int %}
    {% if 'NAME' not in params %}
        { action_raise_error("where to?") }
    {% endif %}
    RESTORE_GCODE_STATE NAME={params.NAME} MOVE=1 MOVE_SPEED={ [20 + 10 * count, 100]|min }

[gcode_macro SPIRAL]
variable_state: {'turns': 1, "way": -1}
gcode:
    {% set r = params.R|default(3)|float %}
    {% set n = params.N|default(12)|int %}
    {% set f = (printer.toolhead.max_velocity * 60 * 0.3)|round(1) %}
    {% set x, y = printer.gcode_move.gcode_position.x, printer.gcode_move.gcode_position[1] %}
    {% set ns = namespace(dx=r, dy=0.0) %}
    SAVE_GCODE_STATE NAME="around it"
    G90
    {% for i in range(n * state.turns) %}
        {% set k = 1.0 / n %}
        {% set ns.dx = (ns.dx - ns.dy * state.way * 6.2 * k) %}
        {% set ns.dy = (ns.dy + ns.dx * state.way * 6.2 * k)|round(4) %}
        G1 X{ x + ns.dx - r } Y{ "%.4f" % (y + ns.dy) } F{f}
    {% else %}
        M118 nothing to do
    {% endfor %}
    SET_GCODE_VARIABLE MACRO=SPIRAL VARIABLE=state VALUE="{ {'turns': 2, 'way': -state.way} }"
    _RETURN NAME='"around it"'

[gcode_macro G4]
rename_existing: G4.1
gcode:
    {% if params.P is defined and params.P|int > 5000 %}
        G4.1 P5000
    {% else %}
        G4.1 {rawparams}
    {% endif %}

[gcode_macro M900]
gcode:
    {% if 'K' in params and printer.extruder.pressure_advance > 0 %}
        SET_PRESSURE_ADVANCE ADVANCE={params.K}
    {% endif %}

[gcode_macro set_accel]
gcode:
    {% set most = printer.configfile.settings.printer.max_accel %}
    SET_VELOCITY_LIMIT ACCEL={ [params.ACCEL|float, most]|min } {% if params.SCV %}SQUARE_CORNER_VELOCITY={params.SCV}{% endif %}
'''


KINDS = [lines, infill, curve, slices, vase, wander, straight]


def enough(value):
    """Nothing shorter than what Print Secure joins to the next move, unless it is nothing."""
    return value if abs(value) >= 0.006 else 0.0


def said(job, dice, accel, advance, shaped, macros):
    """Something that is not a move, but has to do with how the next ones go."""
    what = dice.randrange(25 if macros else 20)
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
        if job.advance == 0:
            # Turned on, it waits for the motors to rest first (docs/motion.md).
            job.say(REST)
        job.advance = 1
        job.say(f"SET_PRESSURE_ADVANCE ADVANCE={dice.uniform(0.01, 0.1):.4f}")
    elif what == 5:
        job.say(f"M220 S{dice.randint(50, 150)}" if dice.random() < 0.8 else "M220")
    elif what == 6:
        job.say(f"M221 S{dice.randint(80, 120)}")
    elif what == 7:
        job.e = round(dice.uniform(0, 5), 3)
        job.say(f"G92 E{job.e:.3f}")
    elif what in (8, 9):
        job.count(dice.random() < 0.3, dice.random() < 0.5)
    elif what == 10:
        axes = dice.sample(range(4), dice.randint(1, 3))
        goes = dice.random() < 0.5
        by = {i: enough(dice.uniform(*((-0.5, 0.5) if i > 1 else (-4, 4)))) for i in axes}
        if not goes and 3 in by:
            # The filament is called something else from then on.
            job.e = round(job.e, 5)
            job.say("G92 E0" if not job.e_from_here else "M221 S100")
            job.e = 0.0
            job.say(f"G92 E{job.e:.3f}")
            by.pop(3)
        if by:
            job.move_zero(by, goes)
    elif what == 11:
        job.save(dice.choice(["one", "Two", '"a name"', "default"]))
    elif what == 12 and job.saved:
        name = dice.choice(list(job.saved))
        far = math.dist(job.saved[name][5], job.at)
        job.restore(name, dice.random() < 0.6 and (far == 0 or far > 0.02))
    elif what == 13:
        words = []
        for i in dice.sample(range(3), dice.randint(1, 3)):
            to = round(dice.uniform(-20, 20), 3)
            words.append(f"{'XYZ'[i]}{to:.3f}")
            job.zero[i] = round(job.at[i] - to, 3)
        job.say("G92 " + " ".join(words))
    elif what in (14, 15):
        job.say("G10")
        if dice.random() < 0.7:
            wander(job, dice, 60)
        if dice.random() < 0.3:
            job.say(
                f"SET_RETRACTION RETRACT_LENGTH={enough(dice.uniform(0, 4)):.3f}"
                f" RETRACT_SPEED={dice.uniform(5, 60):.2f}"
                f" UNRETRACT_EXTRA_LENGTH={dice.choice([0, 0.1])}"
            )
        job.say("G11")
    elif what == 16 and shaped:
        # Both have to rest for these, or what is changed counts for the end of a move with
        # Klipper, and with Print Secure it does not.
        job.say(REST)
        kind = dice.choice(["zv", "MZV", "zvd", "ei", "2hump_ei", "3hump_ei"])
        low = 48 if "hump" in kind else 30
        words = [f"SHAPER_TYPE={kind}"]
        words += [f"SHAPER_FREQ_{i}={dice.uniform(low, 120):.1f}" for i in "XY"]
        if dice.random() < 0.4:
            words.append(f"SHAPER_FREQ_Z={dice.choice([0, round(dice.uniform(50, 100), 1)])}")
        if dice.random() < 0.5:
            words.append(f"DAMPING_RATIO_X={dice.uniform(0.02, 0.2):.3f}")
        dice.shuffle(words)
        job.say("SET_INPUT_SHAPER " + " ".join(words))
    elif what == 17:
        job.say(REST)
        job.advance = dice.choice([0, round(dice.uniform(0.01, 0.1), 4)])
        job.say(
            f"SET_PRESSURE_ADVANCE ADVANCE={job.advance}"
            f" SMOOTH_TIME={dice.uniform(0.01, 0.05):.3f}"
        )
    elif what == 18:
        job.say(dice.choice([
            "M486 AStart of part 1", "UNKNOWN_COMMAND A=1", "G29.1", "M118 over there: 1/2",
            'RESPOND TYPE=echo MSG="half; way"', "T0", "M205 X8 Y8", "M73 P10 R3",
        ]))
    elif what in (20, 21, 22, 23):
        # Where there is room for it.
        low, high = job.reach
        # On a side of the bed there is not as much.
        lows, highs = (v if isinstance(v, tuple) else (v, v) for v in (low, high))
        middle = [(a + b) / 2 for a, b in zip(lows, highs)]
        job.go(*(at + dice.uniform(-20, 20) for at in middle), f=6000)
        if what > 21:
            how = ["SPIRAL", f"spiral R={dice.uniform(0.5, 5):.1f}", "SPIRAL N=40 R=4"]
            return job.say(dice.choice(how))
        length = f" LENGTH={dice.uniform(2, 40):.2f}" if dice.random() < 0.7 else ""
        amount = f" amount='{dice.choice([0, 0.03, 0.08])}'" if dice.random() < 0.7 else ""
        job.say(f"PURGE_LINE{length}{amount} ; one")
    elif what == 24:
        job.say(
            dice.choice([
                f"M900 K{dice.uniform(0.01, 0.08):.3f}",
                f"SET_ACCEL ACCEL={round(dice.uniform(0.2, 2) * accel)}",
                f"Set_Accel ACCEL={round(dice.uniform(0.2, 1) * accel)} SCV={dice.uniform(1, 9):.1f}",
            ])
        )
    else:
        job.say(f"M106 S{dice.randrange(256)}")


def made_up(seed):
    """A printer, a place to begin at and a job."""
    dice = random.Random(seed)
    kinematics = dice.choice(["cartesian", "cartesian", "corexy", "corexy", "delta"])
    kinematics = os.environ.get("KINEMATICS", kinematics)
    speed, accel = round(spread(dice, 60, 600)), round(spread(dice, 500, 20000))
    delta = kinematics in ("delta", "rotary_delta")
    # A carriage goes up to three times as fast as the head.
    steep = delta or kinematics == "deltesian"
    round_bed = delta or kinematics == "winch"
    if dice.random() < 0.3:
        # As fast as any there is, and faster. A delta's carriages go three times as fast.
        speed = round(spread(dice, 600, 1500 if steep else 2000))
        accel = round(spread(dice, 5000, 100000))
    advance = dice.choice([0, round(dice.uniform(0.01, 0.1), 4)])
    most = lambda value, limit: round(min(value, limit), 3)
    shapers = None
    if dice.random() < 0.6:
        kind = dice.choice(["zv", "mzv", "mzv", "zvd", "ei", "ei", "2hump_ei", "3hump_ei"])
        low = 45 if "hump" in kind else 25
        shapers = (kind, *(round(dice.uniform(low, 120), 1) for _ in "xy"))
        shapers += (dice.choice([0.1, 0.1, round(dice.uniform(0.02, 0.2), 3)]),)
        # Some say more than the name.
        tells = int(10 * shapers[1])
        if kind in ("mzv", "ei") and tells % 3 == 0 and min(shapers[1:3]) > 45:
            more = {"ei": ["(v_tol=0.02)", "(0.1)"],
                    "mzv": ["(n=4, t=1.1)", "(5, 1.4)", "(n=4,tau=1)", "(t=0.6)", "(tau=0.8)"]}[kind]
            shapers = (kind + more[tells // 3 % len(more)], *shapers[1:])
    # Of machines that hardly any printer is.
    more = {
        "deltesian": {"slow_ratio": dice.choice([2, 2.5, 3])},
        "polar": round(spread(dice, 2, 40), 2),
        "generic_cartesian": MIXED[seed % len(MIXED)],
    }.get(kinematics) if kinematics in KINDS_OF else None
    config = printer(
        kinematics,
        speed,
        accel,
        more=more,
        z_speed=speed if delta else most(spread(dice, 5, 40), speed),
        z_accel=accel if delta else most(spread(dice, 50, 1000), accel),
        corner=dice.choice([5, 5, 0.1, round(dice.uniform(0.5, 20), 2)]),
        cruise=dice.choice([0.5, 0.5, 0, round(dice.uniform(0, 0.9), 2)]),
        advance=advance,
        # Print Secure rounds the window to a fifth of a millisecond.
        smooth=dice.choice([0.04, 0.04, round(dice.uniform(0.01, 0.05), 3)]),
        shapers=shapers,
        microsteps=dice.choice([16, 16, 32, 64] if speed < 300 else [16] if steep and speed > 600 else [16, 32]),
        turn=dice.choice([32, 40, 40, 39.87] if speed <= 1600 else [40, 40, 39.87]),
        z_turn=dice.choice([2, 8, 4]),
        # A geared extruder would be asked for more steps than there are (docs/motion.md).
        e_turn=dice.choice([33.5, 22.6789511, 7.82] if speed <= 600 else [33.5, 22.6789511]),
        e_speed=dice.choice([None, None, round(dice.uniform(20, 120))]),
        e_accel=dice.choice([None, None, round(dice.uniform(300, 10000))]),
        jump=dice.choice([1, 1, round(dice.uniform(0.2, 10), 2)]),
        nozzle=dice.choice([0.4, 0.4, 0.25, 0.8]),
        back=dice.choice([
            None,
            {"retract_length": round(enough(dice.uniform(0, 5)), 3), "retract_speed": dice.randint(5, 60)},
            {
                "retract_length": 1.2345678,
                "retract_speed": 33.33,
                "unretract_extra_length": 0.05,
                "unretract_speed": 12.7,
            },
        ]),
    )
    # The macros count on a bed that is a box, or nearly.
    macros = dice.random() < 0.6 and kinematics not in ("polar", "winch")
    if macros:
        config += MACROS
    at, reach = (0, 0, 10) if round_bed else (120, 120, 10), (-60, 60) if round_bed else (10, 240)
    if kinematics == "deltesian":
        # Far enough out that it goes slower there.
        at, reach = (10, 120, 10), ((-45, 10), (45, 240))
    if kinematics == "polar":
        # Never near the middle, where Klipper would have the bed turn round in no time.
        side = dice.choice([-1, 1])
        at, reach = (80 * side, 5, 10), (tuple(sorted([25 * side, 140 * side])), None)
        reach = (reach[0][0], -70), (reach[0][1], 70)
    job = Job(dice, at, reach)
    job.advance = advance
    for _ in range(dice.randint(3, 6)):
        dice.choice(KINDS)(job, dice, speed)
        for _ in range(dice.choice([0, 1, 1, 2])):
            said(job, dice, accel, advance, shapers, macros)
            if dice.random() < 0.7:
                dice.choice(KINDS)(job, dice, speed)
        if dice.random() < 0.7:
            job.say(REST)
    return config, at, job.text()


def bent(seed):
    """The same, with what is done to a move between the G-code and the machine: objects that are
    left out, axes that are not square, a bed that leans, and settings that change with the
    height."""
    config, at, text = made_up(seed)
    dice = random.Random(f"bent {seed}")
    r = lambda a, b, d=4: round(dice.uniform(a, b), d)
    config += "[exclude_object]\n[skew_correction]\n"
    config += f"[skew_correction mine]\nxy_skew: {r(-0.01, 0.01, 6)}\nxz_skew: {r(-0.01, 0.01, 6)}\nyz_skew: {r(-0.01, 0.01, 6)}\n"
    if dice.random() < 0.3:
        config += f"[bed_tilt]\nx_adjust: {r(-0.003, 0.003, 6)}\ny_adjust: {r(-0.003, 0.003, 6)}\nz_adjust: {r(-0.1, 0.1)}\n"
    delta = "kinematics: delta" in config
    job = Job(dice, at, (-60, 60) if delta else (15, 235))
    fast, accel = (float(v) for v in (
        config.split("max_velocity: ")[1].split()[0], config.split("max_accel: ")[1].split()[0]))
    advance = "pressure_advance: 0\n" not in config
    names = ["cube", "Benchy.stl_id_0_copy_0", '"a b"', "part-3"]
    square = lambda: f"{r(139, 143, 2)},{r(139, 143, 2)},{r(99.5, 100.5, 2)}"

    def skews():
        job.say(dice.choice([
            f"SET_SKEW XY={square()}",
            f"SET_SKEW XY={square()} XZ={square()} YZ={square()}",
            "SKEW_PROFILE LOAD=mine",
            "SKEW_PROFILE LOAD=nobodys",
            "SET_SKEW CLEAR=1",
        ]))
        # Klipper takes some of these to be about places that are said whole.
        job.go(*(at[i] + r(-20, 20) for i in range(2)), z=job.at[2] + 0.5, f=3000)

    def tower():
        what = ["COMMAND=SET_VELOCITY_LIMIT PARAMETER=ACCEL", "COMMAND=M204 PARAMETER=S", "COMMAND=SET_VELOCITY_LIMIT PARAMETER=VELOCITY"]
        if advance:
            what.append("COMMAND=SET_PRESSURE_ADVANCE PARAMETER=ADVANCE")
        what = dice.choice(what)
        most = 0.05 if "ADVANCE" in what else fast if "PARAMETER=VELOCITY" in what else accel
        # Never more than the machine's own: held to that here, and not by Klipper.
        start = f"START={0.3 * most:.5f}"
        job.say(f"TUNING_TOWER {what} {start} " + dice.choice([
            f"FACTOR={0.005 * most:.5f}",
            f"FACTOR={0.005 * most:.5f} BAND={dice.choice([0.5, 1, 2])}",
            f"STEP_DELTA={0.004 * most:.5f} STEP_HEIGHT={dice.choice([0.4, 1])} SKIP=1",
        ]))
        for _ in range(dice.randint(2, 4)):
            dice.choice([vase, slices, infill])(job, dice, fast)
            job.go(z=min(job.at[2] + r(0.2, 1.5), 60), f=600)

    # Klipper trips over it if the first object is left out while a tower is made.
    towers = dice.random() < 0.6
    if towers:
        job.say("EXCLUDE_OBJECT NAME=nobody")
    # So that it is known how far back the filament is.
    for _ in range(6):
        job.go(job.at[0] + r(1, 9), job.at[1] + r(-9, 9), e=0.5, f=3000)
    for _ in range(dice.randint(4, 8)):
        what = dice.random()
        if what < 0.2:
            skews()
        elif what < 0.45 and towers:
            tower()
        for name in dice.sample(names, dice.randint(1, 3)):
            job.say(f"EXCLUDE_OBJECT_START NAME={name}")
            if dice.random() < 0.3:
                job.say(dice.choice([f"EXCLUDE_OBJECT NAME={name}", "EXCLUDE_OBJECT CURRENT=1"]))
            for _ in range(dice.choice([1, 1, 2])):
                dice.choice(KINDS)(job, dice, fast)
            job.say(dice.choice(["EXCLUDE_OBJECT_END", f"EXCLUDE_OBJECT_END NAME={name}"]))
            if dice.random() < 0.6:
                job.go(e=-0.8, f=1800)
                job.go(job.at[0] + r(-30, 30), job.at[1] + r(-30, 30), f=60 * fast)
                job.go(e=0.8, f=1800)
        if dice.random() < 0.2:
            job.say(dice.choice(["EXCLUDE_OBJECT RESET=1", f"EXCLUDE_OBJECT RESET=1 NAME={names[0]}"]))
        if dice.random() < 0.5:
            job.say(REST)
    return config, at, job.text()
