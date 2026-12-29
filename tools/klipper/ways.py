# SPDX-License-Identifier: AGPL-3.0-or-later
"""How the motors of every kind of machine go with the head: Klipper's `chelper/kin_*.c` written
down once more, to check both by."""

import re

import numpy as np

# So much of X, Y and Z for each motor.
MIXES = {
    "cartesian": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
    "corexy": [[1, 1, 0], [1, -1, 0], [0, 0, 1]],
    "corexz": [[1, 0, 1], [0, 1, 0], [1, 0, -1]],
    "hybrid_corexy": [[1, -1, 0], [0, 1, 0], [0, 0, 1]],
    "hybrid_corexz": [[1, 0, -1], [0, 1, 0], [0, 0, 1]],
}
# What Print Secure has for a radian of a bed that turns, in millimetres.
RADIAN = 100.0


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


def mixed(by):
    return lambda at: sum(share * at(k) for k, share in enumerate(by) if share)


def tower(place, arm):
    return lambda at: at(2) + np.sqrt(arm**2 - (place[0] - at(0)) ** 2 - (place[1] - at(1)) ** 2)


def elbow(radius, height, angle, upper, lower):
    cos, sin = np.cos(np.radians(angle)), np.sin(np.radians(angle))

    def goes(at):
        x, y = at(0), at(1)
        # The angle at which a circle round the shoulder and one round the head meet.
        out, up = x * cos + y * sin - radius, at(2) - height
        aside = y * cos - x * sin
        far2 = out**2 + up**2
        along = (far2 + upper**2 - (lower**2 - aside**2)) / (2 * np.sqrt(far2))
        # Of the two places the elbow is at the outer one.
        return upper * (np.arctan2(up, out) + np.arccos(along / upper))

    return goes


def cable(anchor):
    return lambda at: np.sqrt(sum((anchor[k] - at(k)) ** 2 for k in range(3)))


class Way:
    """A motor: what Klipper calls it, where it is with the head at a place, how far it goes with
    a step, and after how far it is at the same place again."""

    def __init__(self, config, name, goes, radian=None, steep=1):
        self.name, self.goes = name, goes
        teeth = 1.0
        for pair in filter(None, (setting(config, name, "gear_ratio") or "").split(",")):
            a, b = pair.split(":")
            teeth *= float(a) / float(b)
        steps = 200 * float(setting(config, name, "microsteps")) * teeth
        turn = 2 * np.pi * radian if radian else float(setting(config, name, "rotation_distance"))
        self.length = turn / steps
        # How many times as fast as the head it may go: what is wrong with where the head is is as
        # much larger here.
        self.steep = steep
        self.period = 2 * np.pi * RADIAN if radian == RADIAN else None


def ways(config):
    """All motors but the extruder's."""
    kind = setting(config, "printer", "kinematics")
    of = lambda section, key, otherwise=None: float(setting(config, section, key, otherwise))
    if kind in MIXES:
        return [Way(config, f"stepper_{n}", mixed(by)) for n, by in zip("xyz", MIXES[kind])]
    if kind == "delta":
        return [Way(config, f"stepper_{n}", tower(*t)) for n, t in zip("abc", towers(config))]
    if kind == "rotary_delta":
        found = []
        for name, angle in zip("abc", (30, 150, 270)):
            section = f"stepper_{name}"
            upper, lower = (
                of(section, key, setting(config, "stepper_a", key))
                for key in ("upper_arm_length", "lower_arm_length")
            )
            goes = elbow(
                of("printer", "shoulder_radius"),
                of("printer", "shoulder_height"),
                of(section, "angle", angle),
                upper,
                lower,
            )
            found.append(Way(config, section, goes, upper))
        return found
    if kind == "deltesian":
        left, right = "stepper_left", "stepper_right"
        found = []
        for section, side in ((left, -1), (right, 1)):
            arm, out = (
                of(section, key, setting(config, left, key)) for key in ("arm_length", "arm_x_length")
            )
            goes = lambda at, arm=arm, out=side * out: at(2) + np.sqrt(arm**2 - (out - at(0)) ** 2)
            found.append(Way(config, section, goes, steep=3))
        return [found[0], Way(config, "stepper_y", mixed([0, 1, 0])), found[1]]
    if kind == "polar":
        return [
            Way(config, "stepper_bed", lambda at: RADIAN * np.arctan2(at(1), at(0)), RADIAN),
            Way(config, "stepper_arm", lambda at: np.hypot(at(0), at(1))),
            Way(config, "stepper_z", mixed([0, 0, 1])),
        ]
    if kind == "winch":
        names = (f"stepper_{n}" for n in "abcdefg")
        return [
            Way(config, name, cable([of(name, f"anchor_{n}") for n in "xyz"]))
            for name in names
            if f"[{name}]" in config
        ]
    if kind == "generic_cartesian":
        found = []
        for name in re.findall(r"^\[(stepper .*)\]", config, re.M):
            by = [0.0] * 3
            text = setting(config, name, "carriages").replace(" ", "").replace("-", "+-")
            for term in filter(None, text.split("+")):
                sign = -1 if term.startswith("-") else 1
                factor, _, carriage = term.lstrip("-").rpartition("*")
                axis = setting(config, f"carriage {carriage}", "axis", carriage)
                by["xyz".index(axis)] += sign * float(factor or 1)
            found.append(Way(config, name, mixed(by)))
        return found
    raise ValueError(kind)


def mark(name):
    """What Print Secure knows a name by."""
    found = 0xCBF29CE484222325
    for byte in name.encode():
        found = (found ^ byte) * 0x100000001B3 & (1 << 64) - 1
    return found


def head(all_ways, stands, near):
    """Where the head is with the first three motors there, somewhere near that place."""
    at = np.array(near, float)

    def where(at):
        return np.array([float(way.goes(lambda k: at[k])) for way in all_ways[:3]])

    def off(at):
        by = np.array(stands) - where(at)
        for i, way in enumerate(all_ways[:3]):
            if way.period:
                by[i] = (by[i] + way.period / 2) % way.period - way.period / 2
        return by

    for _ in range(50):
        by = off(at)
        if np.abs(by).max() < 1e-10:
            break
        slopes = [(where(at + d) - where(at - d)) / 2e-4 for d in 1e-4 * np.eye(3)]
        at += np.linalg.solve(np.column_stack(slopes), by)
    assert np.abs(off(at)).max() < 1e-7, (at, stands)
    return list(at)
