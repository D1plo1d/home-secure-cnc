// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2021  Kevin O'Connor <kevin@koconnor.net>
//
// Which way the carriages go, how far out and how high a head may, and where it has
// to go slower are Klipper's, from klippy/kinematics/delta.py
// (https://www.klipper3d.org), rewritten in Rust.

use libm::sqrtf;

/// Three arms that hold the head, each from a carriage on a tower of its own.
///
/// What it works out is what Klipper's `kinematics/delta.py` does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Delta {
    /// How long each arm is, in millimetres.
    pub arms: [f32; 3],
    /// Where each tower stands, as the arms see it, from the middle.
    pub towers: [[f32; 2]; 3],
}

impl Delta {
    /// Towers `radius` from the middle, each at an angle, in degrees.
    pub fn new(radius: f32, arms: [f32; 3], angles: [f32; 3]) -> Self {
        Self {
            arms,
            towers: angles.map(|angle| {
                let angle = angle.to_radians();
                [radius * libm::cosf(angle), radius * libm::sinf(angle)]
            }),
        }
    }

    /// How far above the head each carriage is.
    pub fn rise(&self, x: f32, y: f32) -> [f32; 3] {
        [0, 1, 2].map(|i| {
            let (dx, dy) = (self.towers[i][0] - x, self.towers[i][1] - y);
            // Not a number where no arm reaches: nothing is let that far.
            sqrtf((self.arms[i] * self.arms[i] - dx * dx - dy * dy).max(0.0))
        })
    }

    /// Where the head is with the carriages at these heights: the lower of the two
    /// places that are an arm's length from all three.
    pub fn head(&self, carriages: [f32; 3]) -> [f32; 3] {
        let at = |i: usize| [self.towers[i][0], self.towers[i][1], carriages[i]];
        below([0, 1, 2].map(at), self.arms)
    }

    /// Whether the arms can be so, and the head hang between them.
    pub(crate) fn is_sound(&self) -> bool {
        self.arms.iter().all(|arm| (20.0..=2000.0).contains(arm))
            && self.rise(0.0, 0.0).iter().all(|rise| *rise > 5.0)
            && {
                let [a, b, c] = self.towers;
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                // In a row, or two in one place, there is no telling.
                libm::fabsf(area) > 100.0
            }
    }
}

/// The lower of the two places that are an arm's length from all three.
pub(crate) fn below(from: [[f32; 3]; 3], arms: [f32; 3]) -> [f32; 3] {
    let at = |i: usize| from[i].map(f64::from);
    let sub = |a: [f64; 3], b: [f64; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
    let add = |a: [f64; 3], b: [f64; 3], by: f64| [0, 1, 2].map(|k| a[k] + by * b[k]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let arm = |i: usize| f64::from(arms[i]) * f64::from(arms[i]);
    // Where three spheres meet, seen from the first carriage.
    let (b, c) = (sub(at(1), at(0)), sub(at(2), at(0)));
    let d = libm::sqrt(dot(b, b));
    let ex = b.map(|v| v / d);
    let i = dot(ex, c);
    let ey = add(c, ex, -i);
    let ey = ey.map(|v| v / libm::sqrt(dot(ey, ey)));
    let ez = [
        ex[1] * ey[2] - ex[2] * ey[1],
        ex[2] * ey[0] - ex[0] * ey[2],
        ex[0] * ey[1] - ex[1] * ey[0],
    ];
    let j = dot(ey, c);
    let x = (arm(0) - arm(1) + d * d) / (2.0 * d);
    let y = (arm(0) - arm(2) - x * x + (x - i) * (x - i) + j * j) / (2.0 * j);
    let z = libm::sqrt((arm(0) - x * x - y * y).max(0.0));
    let down = if ez[2] > 0.0 { -z } else { z };
    let head = add(add(add(at(0), ex, x), ey, y), ez, down);
    head.map(|v| v as f32)
}

/// How a machine gets narrower towards the top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Narrows {
    /// It does not.
    Never,
    /// As the carriages of three towers come to their ends: how far these are from the middle, and
    /// the shortest arm.
    Towers([f32; 2]),
    /// By a millimetre for each that it is higher, up to there.
    Cone(f32),
    /// Two carriages come to their ends, so high each, by how far out X is.
    Pair(crate::Pair, [f32; 2]),
}

/// Where a machine gets to that is not a box, and where it has to go slower.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// As far from the middle as it goes, in millimetres.
    pub reach: f32,
    /// Up to this height, the whole of that. Higher up the carriages come to their
    /// ends, and it gets narrower.
    pub full_to: f32,
    /// How.
    pub narrows: Narrows,
    /// Further out than the first of these it goes at half its speed, and further
    /// than the second at a quarter: a carriage there moves much further than the
    /// head.
    pub slow: [f32; 2],
}

impl Round {
    /// How many times as fast as [`Limits::speed`](crate::Limits::speed) a carriage goes, at
    /// the most: where it would be more, the head goes slower.
    pub const STEEPEST: f32 = 3.0;

    /// For arms that reach the middle from towers `radius` away and whose
    /// carriages stop at a height of `top`; a bed of radius `bed`.
    pub fn new(delta: &Delta, radius: f32, bed: f32, tops: [f32; 3]) -> Self {
        let arm = delta.arms.iter().copied().fold(f32::MAX, f32::min);
        // How far out a carriage moves `ratio` times as fast as the head.
        let at = |ratio: f32| (ratio * arm / sqrtf(ratio * ratio + 1.0) - radius).max(0.0);
        let full_to = [0, 1, 2]
            .map(|i| tops[i] - delta.arms[i])
            .into_iter()
            .fold(f32::MAX, f32::min);
        Self {
            reach: bed.min(arm - radius).min(at(4.0 * Self::STEEPEST)).max(1.0),
            full_to,
            narrows: Narrows::Towers([radius, arm]),
            slow: [at(Self::STEEPEST), at(2.0 * Self::STEEPEST)],
        }
    }

    /// Whether it is as wide everywhere: two carriages only let X go as far, whatever Y is.
    pub fn is_round(&self) -> bool {
        !matches!(self.narrows, Narrows::Pair(..))
    }

    /// One that is as round everywhere.
    pub fn flat(reach: f32) -> Self {
        Self {
            reach,
            full_to: f32::MAX,
            narrows: Narrows::Never,
            slow: [f32::MAX; 2],
        }
    }

    /// Whether it gets there.
    pub(crate) fn reaches(&self, [x, y, z]: [f32; 3]) -> bool {
        if let Narrows::Pair(..) = self.narrows {
            return z <= self.top(x);
        }
        let reach = self.reach_at(z);
        x * x + y * y <= reach * reach
    }

    /// The place nearest to one, at the same height, that it does get to.
    pub(crate) fn nearest(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        if let Narrows::Pair(..) = self.narrows {
            return [x, y, z.min(self.top(x))];
        }
        let (far, reach) = (sqrtf(x * x + y * y), self.reach_at(z));
        if far <= reach {
            return [x, y, z];
        }
        // A hair less, or rounding puts it outside again.
        let share = reach * 0.9999 / far;
        [x * share, y * share, z]
    }

    /// How high two carriages let it go there.
    fn top(&self, x: f32) -> f32 {
        let Narrows::Pair(pair, tops) = self.narrows else {
            return f32::MAX;
        };
        if self.full_to == f32::MAX {
            return self.full_to;
        }
        let [left, right] = pair.rise(x);
        // The middle is where it finds its place.
        self.full_to
            .max((tops[0] - left).min(tops[1] - right) + 0.001)
    }

    fn reach_at(&self, z: f32) -> f32 {
        if z <= self.full_to {
            return self.reach;
        }
        let narrow = match self.narrows {
            Narrows::Towers([radius, arm]) => {
                let left = (arm - (z - self.full_to)).max(0.0);
                radius - sqrtf((arm * arm - left * left).max(0.0))
            }
            Narrows::Cone(top) => top - z,
            Narrows::Never | Narrows::Pair(..) => self.reach,
        };
        // The top of the middle is where it finds its place.
        self.reach.min(narrow).max(0.05)
    }

    /// Whether all of a move goes no faster than Z may, however little of it is along Z: three
    /// arms with elbows.
    pub(crate) fn is_slow_in_z(&self) -> bool {
        matches!(self.narrows, Narrows::Cone(_))
    }

    /// How much of its speed it may have between two places.
    pub(crate) fn pace(&self, from: [f32; 3], to: [f32; 3]) -> f32 {
        if matches!(self.narrows, Narrows::Pair(..)) && from[0] == to[0] {
            return 1.0;
        }
        let far = |[x, y, _]: [f32; 3]| match self.narrows {
            Narrows::Pair(..) => x * x,
            _ => x * x + y * y,
        };
        let out = far(from).max(far(to));
        if out > self.slow[1] * self.slow[1] {
            0.25
        } else if out > self.slow[0] * self.slow[0] {
            0.5
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_is_where_the_arms_say() {
        // Arms and towers that are none of them quite the same.
        let delta = Delta::new(100.0, [217.0, 217.4, 216.8], [210.2, 330.0, 89.7]);
        assert!(delta.is_sound());
        for (x, y, z) in [(0.0, 0.0, 0.0), (60.0, -30.0, 12.5), (-70.0, 40.0, 180.0)] {
            let rise = delta.rise(x, y);
            let head = delta.head(rise.map(|r| r + z));
            for (is, should) in head.into_iter().zip([x, y, z]) {
                assert!((is - should).abs() < 2e-3, "{head:?} at {x} {y} {z}");
            }
        }
        assert!(!Delta::new(100.0, [90.0; 3], [210.0, 330.0, 90.0]).is_sound());
        assert!(!Delta::new(100.0, [217.0; 3], [210.0, 210.0, 90.0]).is_sound());
    }

    #[test]
    fn it_is_narrower_at_the_top() {
        let delta = Delta::new(100.0, [217.0; 3], [210.0, 330.0, 90.0]);
        let rise = delta.rise(0.0, 0.0)[0];
        let round = Round::new(&delta, 100.0, 90.0, [300.0 + rise; 3]);
        assert!(round.reaches([0.0, 0.0, 300.0]) && !round.reaches([5.0, 0.0, 300.0]));
        assert!(round.reaches([89.0, 0.0, 200.0]) && !round.reaches([91.0, 0.0, 200.0]));
        // Whatever it lets by, no carriage goes past its end.
        for step in 0..2000 {
            let (r, z) = ((step % 40) as f32 * 2.3, 250.0 + (step / 40) as f32);
            for angle in 0..12 {
                let angle = angle as f32 * 0.52;
                let (x, y) = (r * angle.cos(), r * angle.sin());
                if round.reaches([x, y, z]) {
                    let top = delta.rise(x, y).map(|up| up + z);
                    assert!(top.iter().all(|t| *t <= 300.0 + rise + 0.1), "{top:?}");
                }
            }
        }
    }
}
