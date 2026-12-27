# SPDX-License-Identifier: AGPL-3.0-or-later
"""Where Klipper has the motors at any moment, worked out from its plan.

This is the mathematics of its step generation written down once more, in closed form, to say
how far a motor of ours is from where it should be when it steps. `compare.py` checks it
against Klipper's own steps every time.
"""

import numpy as np

# Columns of the plan (`reference.py`).
BEGIN, UP, EVEN, DOWN, V0, V, V1, ACCEL = range(8)
START, SHARE, ADVANCE = 9, 13, 17


class Motion:
    def __init__(self, plan, shapers, smooth, towers=None, crossed=False):
        self.shapers, self.smooth = shapers, float(smooth)
        self.towers, self.crossed = towers, crossed
        rows = []
        for m in plan:
            at, along = m[BEGIN], 0.0
            if rows:
                rest = at - rows[-1][0] - rows[-1][1]
                if rest > 1e-9:
                    rows.append([rows[-1][0] + rows[-1][1], rest, 0.0, 0.0, 0.0, m])
            for time, speed, accel in (
                (m[UP], m[V0], m[ACCEL]),
                (m[EVEN], m[V], 0.0),
                (m[DOWN], m[V], -m[ACCEL]),
            ):
                if time > 0:
                    rows.append([at, time, along, speed, accel, m])
                    along += (speed + 0.5 * accel * time) * time
                    at += time
        last = plan[-1].copy()
        last[START : START + 4] += last[8] * last[SHARE : SHARE + 4]
        rows.append([rows[-1][0] + rows[-1][1], 1e3, 0.0, 0.0, 0.0, last])
        of = np.array([r[5] for r in rows])
        self.t = np.array([r[0] for r in rows])
        along, speed, accel = (np.array([r[i] for r in rows]) for i in (2, 3, 4))
        share = of[:, SHARE : SHARE + 4]
        # For each axis its place, speed and half its acceleration when each piece begins.
        self.place = of[:, START : START + 4] + share * along[:, None]
        self.speed = share * speed[:, None]
        self.half = share * 0.5 * accel[:, None]
        # The extruder with what pressure adds, integrated twice. That gets large in a long
        # job, and what is asked of it is small: it takes more than double precision.
        ahead = of[:, ADVANCE].astype(np.longdouble)
        self.origin = self.place[0, 3]
        c0 = self.place[:, 3] - self.origin + ahead * self.speed[:, 3]
        c1 = self.speed[:, 3] + 2 * ahead * self.half[:, 3]
        self.poly = np.stack([c0, c1, self.half[:, 3]])
        length = np.diff(self.t, append=self.t[-1]).astype(np.longdouble)
        once = ((c0 + (c1 / 2 + self.half[:, 3] / 3 * length) * length) * length)
        self.once = np.r_[0, np.cumsum(once)[:-1]]
        twice = self.once * length + (
            c0 / 2 + (c1 / 6 + self.half[:, 3] / 12 * length) * length
        ) * length**2
        self.twice = np.r_[0, np.cumsum(twice)[:-1]]

    def axis(self, i, t):
        k = np.clip(np.searchsorted(self.t, t, side="right") - 1, 0, None)
        s = np.maximum(t - self.t[k], 0)
        return self.place[k, i] + (self.speed[k, i] + self.half[k, i] * s) * s

    def shaped(self, i, t):
        shares, delays = self.shapers[i]
        shares = shares / shares.sum()
        middle = shares @ delays
        return sum(a * self.axis(i, t - d + middle) for a, d in zip(shares, delays))

    def extruder(self, t):
        h = self.smooth / 2
        if not h:
            return self.axis(3, t)

        t = np.asarray(t, np.longdouble)

        def twice(t):
            k = np.clip(np.searchsorted(self.t, t, side="right") - 1, 0, None)
            s = np.maximum(t - self.t[k], 0)
            c0, c1, c2 = self.poly[:, k]
            return self.twice[k] + (self.once[k] + (c0 / 2 + (c1 / 6 + c2 / 12 * s) * s) * s) * s

        # A triangle is what is left of a kink, a rise and a kink.
        smoothed = (twice(t + h) - 2 * twice(t) + twice(t - h)) / h**2
        return self.origin + smoothed.astype(float)

    def motor(self, i, t):
        if i == 3:
            return self.extruder(t)
        if self.towers is not None:
            x, y, z = self.shaped(0, t), self.shaped(1, t), self.axis(2, t)
            tower, arm = self.towers[i]
            return z + np.sqrt(arm**2 - (tower[0] - x) ** 2 - (tower[1] - y) ** 2)
        if i == 2:
            return self.axis(2, t)
        if self.crossed:
            x, y = self.shaped(0, t), self.shaped(1, t)
            return x + y if i == 0 else x - y
        return self.shaped(i, t)
