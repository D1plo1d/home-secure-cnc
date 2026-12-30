// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2022  Fabrice Gallet <tircown@gmail.com>
//
// Which way the motors turn, how far a head gets and where it has to go slower are Klipper's,
// from klippy/kinematics/ and klippy/chelper/kin_*.c: polar, deltesian, rotary_delta, winch and
// generic_cartesian (https://www.klipper3d.org), rewritten in Rust.

//! Machines that move in ways that few do.

use libm::{atan2f, cosf, sinf, sqrtf};

/// Three arms with an elbow each, which motors turn at the shoulder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Elbows {
    /// How far the shoulders are from the middle, and how high, in millimetres.
    pub shoulder: [f32; 2],
    /// Which way each looks: cosine and sine.
    pub looks: [[f32; 2]; 3],
    /// How long the arms are above the elbow, and below, in millimetres.
    pub upper: [f32; 3],
    /// See [`Self::upper`].
    pub lower: [f32; 3],
}

impl Elbows {
    /// With shoulders that look so many degrees round.
    pub fn new(shoulder: [f32; 2], angles: [f32; 3], upper: [f32; 3], lower: [f32; 3]) -> Self {
        Self {
            shoulder,
            looks: angles.map(|angle| {
                let angle = angle.to_radians();
                [cosf(angle), sinf(angle)]
            }),
            upper,
            lower,
        }
    }

    /// How far each elbow is round its shoulder from where the arm is level, in millimetres along
    /// that way: upwards is more.
    pub fn turns(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| {
            let [cos, sin] = self.looks[i];
            // Seen from the shoulder, along the way that it looks.
            let aside = y * cos - x * sin;
            let out = x * cos + y * sin - self.shoulder[0];
            let up = z - self.shoulder[1];
            let upper2 = self.upper[i] * self.upper[i];
            let lower2 = self.lower[i] * self.lower[i] - aside * aside;
            let by = 1.0 / up;
            let c1 = 0.5 * by * (out * out + up * up + upper2 - lower2);
            let c2 = out * by;
            let scale = c2 * c2 + 1.0;
            // Not a number where no arm reaches: nothing is let that far.
            let elbow = c1 * c2 + sqrtf((scale * upper2 - c1 * c1).max(0.0));
            atan2f(c1 * scale - c2 * elbow, elbow) * self.upper[i]
        })
    }

    /// Where an elbow is that has turned so far.
    fn elbow(&self, i: usize, turned: f32) -> [f32; 3] {
        let angle = turned / self.upper[i];
        let out = self.shoulder[0] + self.upper[i] * cosf(angle);
        let [cos, sin] = self.looks[i];
        [
            out * cos,
            out * sin,
            self.shoulder[1] + self.upper[i] * sinf(angle),
        ]
    }

    /// Where the head is with the elbows there.
    pub fn head(&self, turned: [f32; 3]) -> [f32; 3] {
        crate::delta::below([0, 1, 2].map(|i| self.elbow(i, turned[i])), self.lower)
    }

    /// How high the elbows are with the head there.
    pub fn elbows(&self, at: [f32; 3]) -> [f32; 3] {
        let turned = self.turns(at);
        [0, 1, 2].map(|i| self.elbow(i, turned[i])[2])
    }

    /// Whether the arms can be so, and the head hang between them.
    pub(crate) fn is_sound(&self) -> bool {
        (0..3).all(|i| {
            (20.0..=2000.0).contains(&self.upper[i])
                && (20.0..=2000.0).contains(&self.lower[i])
                && self.lower[i] > self.shoulder[0]
                // It hangs all below the shoulders.
                && self.shoulder[1] > 0.0
        }) && {
            let [a, b, c] = self.looks;
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            libm::fabsf(area) > 0.01
        }
    }
}

/// Two arms that hold a head between two towers, each from a carriage. They move it along X and Z,
/// and Y goes by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    /// How long the left arm is, and the right one, in millimetres.
    pub arms: [f32; 2],
    /// How far each carriage is from the middle, as the arms see it.
    pub towers: [f32; 2],
}

impl Pair {
    /// How far above the head each carriage is.
    pub fn rise(&self, x: f32) -> [f32; 2] {
        let [left, right] = [x + self.towers[0], x - self.towers[1]];
        [(left, self.arms[0]), (right, self.arms[1])]
            .map(|(out, arm)| sqrtf((arm * arm - out * out).max(0.0)))
    }

    /// Where the head is, X and Z, with the carriages so high.
    pub fn head(&self, [left, right]: [f32; 2]) -> [f32; 2] {
        let arm2 = self.arms.map(|arm| f64::from(arm) * f64::from(arm));
        let (dx, dz) = (
            f64::from(self.towers[0]) + f64::from(self.towers[1]),
            f64::from(right) - f64::from(left),
        );
        let apart = libm::hypot(dx, dz);
        let along = (apart * apart + arm2[0] - arm2[1]) / (2.0 * apart);
        let down = libm::sqrt((arm2[0] - along * along).max(0.0));
        let x = along * dx / apart + down * dz / apart - f64::from(self.towers[0]);
        let z = along * dz / apart - down * dx / apart + f64::from(left);
        [x as f32, z as f32]
    }

    pub(crate) fn is_sound(&self) -> bool {
        (0..2).all(|i| {
            (20.0..=2000.0).contains(&self.arms[i]) && (1.0..self.arms[i]).contains(&self.towers[i])
        })
    }
}

/// How far a point is from the middle of where a line goes past it.
fn passes([from, to]: [[f32; 2]; 2]) -> f32 {
    let along = [to[0] - from[0], to[1] - from[1]];
    let length = sqrtf(along[0] * along[0] + along[1] * along[1]);
    let dot = -along[0] * from[0] - along[1] * from[1];
    if dot <= 0.0 {
        sqrtf(from[0] * from[0] + from[1] * from[1])
    } else if dot >= length * length {
        sqrtf(to[0] * to[0] + to[1] * to[1])
    } else {
        libm::fabsf(along[0] * from[1] - along[1] * from[0]) / length
    }
}

/// Nearer to the middle than this many millimetres the head is in it: no way that the bed may be
/// turned is another place then.
pub(crate) const MIDDLE: f32 = 1e-3;

/// How fast a bed may turn under the head, in radians a second: nearer to the middle it goes
/// slower.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swing(pub f32);

impl Swing {
    /// How much of its speed it may have between two places that it goes between so fast.
    pub(crate) fn pace(&self, from: [f32; 2], to: [f32; 2], speed: f32) -> f32 {
        // Straight outwards from the middle, or into it, the bed has nothing to do.
        let is_middle = |[x, y]: [f32; 2]| x * x + y * y < MIDDLE * MIDDLE;
        if is_middle(from) || is_middle(to) {
            return 1.0;
        }
        // Right through the middle it would have to be the other way round at once.
        let near = passes([from, to]).max(0.01);
        (self.0 * near / speed).min(1.0)
    }
}

/// How far each cable is from the head to where it goes over its winch.
pub(crate) fn cable(anchor: &[f32; 3], at: [f32; 3]) -> f32 {
    let [x, y, z] = [0, 1, 2].map(|i| anchor[i] - at[i]);
    sqrtf(x * x + y * y + z * z)
}

/// Where the head is with cables of those lengths: of the two places that there are, the one on the
/// side of the winches where the machine's zero is.
pub(crate) fn hold(anchors: &[[f32; 3]; 3], lengths: [f32; 3]) -> [f32; 3] {
    let at = crate::delta::below(*anchors, lengths);
    let [a, b, c] = *anchors;
    let sub = |to: [f32; 3]| [0, 1, 2].map(|i| to[i] - a[i]);
    let across = cross(sub(b), sub(c));
    let dot = |to: [f32; 3]| (0..3).map(|i| to[i] * across[i]).sum::<f32>();
    let (is, should) = (dot(sub(at)), dot(sub([0.0; 3])));
    if is * should >= 0.0 {
        return at;
    }
    let by = 2.0 * is / dot(across);
    [0, 1, 2].map(|i| at[i] - by * across[i])
}

fn cross(b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    [
        b[1] * c[2] - b[2] * c[1],
        b[2] * c[0] - b[0] * c[2],
        b[0] * c[1] - b[1] * c[0],
    ]
}

/// Whether there are three of them that hold it in one place.
pub(crate) fn holds(anchors: &[[f32; 3]; 3]) -> bool {
    let [a, b, c] = anchors;
    let (b, c) = (
        [0, 1, 2].map(|i| b[i] - a[i]),
        [0, 1, 2].map(|i| c[i] - a[i]),
    );
    let across = cross(b, c);
    across.iter().map(|v| v * v).sum::<f32>() > 1e4
}

/// How much of X, Y and Z a motor goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share([i32; 3]);

/// Bits behind the point of those.
const PARTS: u32 = 20;

impl Share {
    /// Of X, Y and Z, so much for each millimetre: up to a hundred.
    pub fn new(of: [f32; 3]) -> Self {
        Self(of.map(|of| libm::roundf(of.clamp(-100.0, 100.0) * (1 << PARTS) as f32) as i32))
    }

    /// The same as numbers.
    pub fn of(&self) -> [f32; 3] {
        self.0.map(|of| of as f32 / (1 << PARTS) as f32)
    }

    /// Where that motor is.
    pub(crate) fn at(&self, position: [i64; 3]) -> i64 {
        let mut sum = 0_i64;
        for (of, at) in self.0.into_iter().zip(position) {
            if of != 0 {
                sum = sum.wrapping_add(at.wrapping_mul(of.into()));
            }
        }
        (sum + (1 << (PARTS - 1))) >> PARTS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_is_where_the_elbows_say() {
        let elbows = Elbows::new(
            [33.9, 412.9],
            [30.0, 150.2, 270.0],
            [170.0, 170.4, 169.7],
            [320.0, 320.0, 321.0],
        );
        assert!(elbows.is_sound());
        for at in [[0.0, 0.0, 0.0], [60.0, -30.0, 12.5], [-70.0, 40.0, 180.0]] {
            let head = elbows.head(elbows.turns(at));
            for (is, should) in head.into_iter().zip(at) {
                assert!((is - should).abs() < 0.004, "{head:?}, not {at:?}");
            }
        }
    }

    #[test]
    fn the_head_is_where_two_arms_say() {
        let pair = Pair {
            arms: [217.0, 218.0],
            towers: [160.0, 159.0],
        };
        assert!(pair.is_sound());
        for (x, z) in [(0.0, 0.0), (45.0, 12.5), (-44.0, 180.0)] {
            let [is, up] = pair.head(pair.rise(x).map(|rise| rise + z));
            assert!((is - x).abs() < 2e-3 && (up - z).abs() < 2e-3, "{is} {up}");
        }
    }

    #[test]
    fn cables_hold_the_head_from_below_and_above() {
        let anchors = [
            [0.0, -2000.0, -100.0],
            [2000.0, 1000.0, -100.0],
            [-2000.0, 1000.0, -90.0],
        ];
        for (from, at) in [
            (anchors, [20.0, -30.0, 40.0]),
            (
                anchors.map(|[x, y, z]| [x, y, z + 900.0]),
                [100.0, 30.0, 40.0],
            ),
        ] {
            let head = hold(&from, from.map(|anchor| cable(&anchor, at)));
            for (is, should) in head.into_iter().zip(at) {
                assert!((is - should).abs() < 0.02, "{head:?}, not {at:?}");
            }
        }
    }

    #[test]
    fn a_line_goes_past_the_middle() {
        assert_eq!(passes([[3.0, -4.0], [3.0, 4.0]]), 3.0);
        assert_eq!(passes([[3.0, 4.0], [30.0, 40.0]]), 5.0);
        assert_eq!(passes([[30.0, 40.0], [3.0, 4.0]]), 5.0);
        let swing = Swing(2.0);
        assert_eq!(swing.pace([3.0, -4.0], [3.0, 4.0], 60.0), 0.1);
        assert_eq!(swing.pace([3.0, -4.0], [3.0, 4.0], 5.0), 1.0);
        assert_eq!(swing.pace([0.0; 2], [3.0, 4.0], 60.0), 1.0);
    }

    #[test]
    fn a_motor_goes_by_its_share() {
        let share = Share::new([1.0, -0.5, 0.0]);
        let at = [250 << 20, 101 << 20, 77].map(i64::from);
        assert_eq!(share.at(at), (250 << 20) - (101 << 19));
        assert_eq!(share.of(), [1.0, -0.5, 0.0]);
    }
}
