// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019  Maks Zolin <mzolin@vorondesign.com>
// Copyright (C) 2018-2019  Eric Callahan <arksine.code@gmail.com>
// Copyright (C) 2019  Kevin O'Connor <kevin@koconnor.net>
//
// How several motors that lift the same thing make it level, from Klipper's
// klippy/extras/quad_gantry_level.py and z_tilt.py (https://www.klipper3d.org), rewritten in
// Rust.

use crate::TILTS;

/// The most motors that make Z's steps.
pub const LIFTS: usize = 4;

/// Klipper's `[quad_gantry_level]` or `[z_tilt]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifts {
    /// Whether it is the first of the two: a gantry that hangs at four corners, and twists.
    pub quad: bool,
    /// Where to feel, as the nozzle's place.
    pub places: [Option<[f32; 2]>; TILTS],
    /// Where the motors are, or for a gantry only two corners that are opposite to each other.
    pub at: [Option<[f32; 2]>; LIFTS],
    /// How many motors there are.
    pub count: u8,
    /// How often it is done again at most, until the places are no further apart than that.
    pub retries: u8,
    /// See `retries`.
    pub tolerance: f32,
    /// Further than that it does not go.
    pub most: f32,
    /// How high to go across, in millimetres, and how fast, mm/s.
    pub across: [f32; 2],
}

/// The line through two points, as its slope and its height at zero.
fn line([x0, y0]: [f64; 2], [x1, y1]: [f64; 2]) -> [f64; 2] {
    if y0 == y1 {
        return [0.0, y0];
    }
    let slope = (y1 - y0) / (x1 - x0);
    [slope, y0 - slope * x0]
}

impl Lifts {
    /// How much further each motor has to lift than the others, from where the bed was felt and how
    /// high it was. Nothing if that makes no sense.
    pub fn adjust(&self, felt: &[[f32; 3]]) -> Option<[f32; LIFTS]> {
        let out = match self.quad {
            true => self.gantry(felt)?,
            false => self.plane(felt)?,
        };
        let out = out.map(|by| by as f32);
        let fine = out.iter().all(|by| by.is_finite() && *by <= self.most);
        fine.then_some(out)
    }

    fn gantry(&self, felt: &[[f32; 3]]) -> Option<[f64; LIFTS]> {
        let [[x0, y0, z0], [x1, y1, z1], [x2, _, z2], [x3, _, z3]] = felt else {
            return None;
        };
        let [[ax, ay], [bx, by]] = [self.at[0]?, self.at[1]?].map(|at| at.map(f64::from));
        // Seen from the gantry the bed is the other way round.
        let point = |x: &f32, z: &f32| [f64::from(*x), -f64::from(*z)];
        let front = line(point(x0, z0), point(x3, z3));
        let back = line(point(x1, z1), point(x2, z2));
        let (y0, y1) = (f64::from(*y0), f64::from(*y1));
        let at = |[slope, zero]: [f64; 2], x: f64| slope * x + zero;
        let left = line([y0, at(front, ax)], [y1, at(back, ax)]);
        let right = line([y0, at(front, bx)], [y1, at(back, bx)]);
        let heights = [at(left, ay), at(left, by), at(right, by), at(right, ay)];
        let middle = heights.iter().sum::<f64>() / 4.0;
        Some(heights.map(|height| middle - height))
    }

    fn plane(&self, felt: &[[f32; 3]]) -> Option<[f64; LIFTS]> {
        // The least squares for a + b x + c y.
        let mut m = [[0.0f64; 3]; 3];
        let mut res = [0.0f64; 3];
        for [x, y, z] in felt {
            let row = [1.0, f64::from(*x), f64::from(*y)];
            for i in 0..3 {
                for k in 0..3 {
                    m[i][k] += row[i] * row[k];
                }
                res[i] += row[i] * f64::from(*z);
            }
        }
        // As Klipper solves it: with two motors one of the ways has nothing that says how it
        // leans, and it does not then.
        for i in (0..3).rev() {
            let most = (0..=i).rev().max_by(|a, b| {
                let [a, b] = [a, b].map(|j| libm::fabs(m[*j][i]));
                a.total_cmp(&b)
            })?;
            m.swap(i, most);
            res.swap(i, most);
            let by = match libm::fabs(m[i][i]) < 1e-10 {
                true => 0.0,
                false => 1.0 / m[i][i],
            };
            m[i].iter_mut().for_each(|v| *v *= by);
            res[i] *= by;
            for j in 0..i {
                let share = m[j][i];
                for k in 0..=i {
                    m[j][k] -= share * m[i][k];
                }
                res[j] -= share * res[i];
            }
        }
        for i in 1..3 {
            res[i] -= (0..i).map(|k| m[i][k] * res[k]).sum::<f64>();
        }
        let mut out = [0.0; LIFTS];
        for (out, at) in out.iter_mut().zip(&self.at[..usize::from(self.count)]) {
            let [x, y] = (*at)?.map(f64::from);
            *out = res[0] + x * res[1] + y * res[2];
        }
        Some(out)
    }
}

/// How far the levelling has got.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Levels {
    /// How often it may still be done again, and the tolerance: `RETRIES`, `RETRY_TOLERANCE`.
    pub retries: u8,
    pub tolerance: f32,
    pub tried: u8,
    /// How far apart the places were the last time, and how often that has become more.
    pub before: Option<f32>,
    pub worse: u8,
}

/// What comes after the motors have been moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// It is level.
    Done,
    /// It is felt again.
    Again,
    /// It does not get level.
    Fails,
}

impl Levels {
    /// What to do after the places were so far apart.
    pub fn next(&mut self, apart: f32) -> Next {
        if self.retries == 0 {
            return Next::Done;
        }
        match self.before.replace(apart) {
            Some(before) if apart > before + 1e-7 => self.worse += 1,
            _ => self.worse = self.worse.saturating_sub(1),
        }
        if self.worse > 1 {
            return Next::Fails;
        }
        if apart <= self.tolerance {
            return Next::Done;
        }
        self.tried += 1;
        match self.tried > self.retries {
            true => Next::Fails,
            false => Next::Again,
        }
    }
}

/// Moving one motor after the other until all have caught up with the highest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lifting {
    /// How much further each has to go, and which comes first: the one that goes furthest.
    pub by: [f32; LIFTS],
    pub order: [u8; LIFTS],
    pub count: u8,
    /// How many of them go now. None has been told yet if there are none.
    pub at: u8,
    pub then: Next,
}

impl Lifting {
    pub fn new(by: [f32; LIFTS], count: u8, then: Next) -> Self {
        let mut order: [u8; LIFTS] = core::array::from_fn(|i| i as u8);
        let all = &mut order[..usize::from(count)];
        all.sort_unstable_by(|a, b| by[usize::from(*b)].total_cmp(&by[usize::from(*a)]));
        Self {
            by,
            order,
            count,
            at: 0,
            then,
        }
    }

    /// Those that go now, as bits.
    pub fn lifts(&self) -> u8 {
        let now = &self.order[..usize::from(self.at)];
        now.iter().fold(0, |all, i| all | 1 << i)
    }

    /// How far they go until the next goes with them.
    pub fn gap(&self) -> f32 {
        let [now, next] = [self.at - 1, self.at].map(|at| self.order[usize::from(at)]);
        self.by[usize::from(now)] - self.by[usize::from(next)]
    }

    /// How far the first has gone.
    pub fn most(&self) -> f32 {
        self.by[usize::from(self.order[0])]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_is_level_for_every_motor() {
        let height = |x: f32, y: f32| 0.3 + 0.004 * x - 0.002 * y;
        let mut lifts = Lifts {
            quad: false,
            places: [None; TILTS],
            at: [
                Some([-20.0, 0.0]),
                Some([150.0, 300.0]),
                Some([320.0, 0.0]),
                None,
            ],
            count: 3,
            retries: 0,
            tolerance: 0.0,
            most: 100.0,
            across: [5.0, 50.0],
        };
        let felt = [[10.0, 10.0], [150.0, 280.0], [290.0, 10.0]];
        let felt = felt.map(|[x, y]| [x, y, height(x, y)]);
        let by = lifts.adjust(&felt).unwrap();
        for (by, at) in by.iter().zip(&lifts.at[..3]) {
            let [x, y] = at.unwrap();
            assert!((by - height(x, y)).abs() < 1e-4, "{by}");
        }
        // Two motors, and two places on a line.
        lifts.count = 2;
        lifts.at = [Some([-20.0, 100.0]), Some([320.0, 100.0]), None, None];
        let felt = [[10.0, 100.0], [290.0, 100.0]].map(|[x, y]| [x, y, height(x, y)]);
        let by = lifts.adjust(&felt).unwrap();
        assert!((by[1] - by[0] - 0.004 * 340.0).abs() < 1e-4, "{by:?}");
        // One that is far off is not believed.
        lifts.most = 0.5;
        assert_eq!(lifts.adjust(&felt), None);
    }

    #[test]
    fn it_gives_up_if_it_gets_worse() {
        let mut levels = Levels {
            retries: 5,
            tolerance: 0.05,
            tried: 0,
            before: None,
            worse: 0,
        };
        assert_eq!(levels.next(0.2), Next::Again);
        assert_eq!(levels.next(0.3), Next::Again);
        assert_eq!(levels.next(0.4), Next::Fails);
        (levels.worse, levels.tried) = (0, 0);
        assert_eq!(levels.next(0.04), Next::Done);
    }
}
