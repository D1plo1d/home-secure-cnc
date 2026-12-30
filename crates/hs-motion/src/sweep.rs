// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2025  Dmitry Butyugin <dmbutyugin@google.com>
//
// The way that the head is shaken is that of Klipper's klippy/extras/resonance_tester.py
// (https://www.klipper3d.org), rewritten in Rust.

use crate::plan::Limits;
use crate::{AXES, Segment, TICK_HZ, UNITS_PER_MM, units};
use core::f32::consts::SQRT_2;

/// Shakes the head to and fro along one line, at one frequency after the other, while it sways to and fro
/// so that its motors never rest at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// Which way that is: one millimetre of it.
    pub along: [f32; 3],
    /// The first frequency, and the last, in Hz.
    pub hertz: [f32; 2],
    /// How much higher it is a second later, in Hz.
    pub faster: f32,
    /// How hard it is shaken, in mm/s² for each Hz.
    pub accel: f32,
    /// How hard it sways, in mm/s², and how long there and back takes, in seconds. Nothing for
    /// not at all.
    pub sway: [f32; 2],
    /// Whether it is shaped meanwhile as it is otherwise.
    pub is_shaped: bool,
}

/// That, and how far it has come.
#[derive(Clone, Debug)]
pub(crate) struct Sweeping {
    how: Sweep,
    /// Where that ends that has been handed out, and how fast it is there, in mm/s.
    at: [i64; AXES],
    speed: f32,
    /// How far it may go, in units, and how hard it slows down at the end, in mm/s².
    range: [[i64; 2]; 3],
    brakes: f32,
    hertz: f32,
    /// Which way it is pushed in this quarter of a round, whether that is the second of two that
    /// are the same but for that, and how long it still takes, in seconds.
    push: f32,
    is_second: bool,
    quarter: f32,
    /// Which way it sways, for how much longer, and for which share of a round after that.
    sways: f32,
    until: f32,
    share: f32,
    is_ending: bool,
    is_over: bool,
    is_short: bool,
}

impl Sweep {
    fn is_sound(&self) -> bool {
        let [from, to] = self.hertz;
        let long: f32 = self.along.iter().map(|part| part * part).sum();
        (0.999..1.001).contains(&long)
            && (1.0..=to).contains(&from)
            && to <= 300.0
            && (0.05..=10.0).contains(&self.faster)
            && self.accel > 0.0
            && to * self.accel <= 200_000.0
            && (0.0..=10_000.0).contains(&self.sway[0])
            && (self.sway[1] == 0.0 || (0.1..=10.0).contains(&self.sway[1]))
    }

    /// The most acceleration that there is, in mm/s², and about the highest speed, in mm/s.
    pub fn most(&self) -> [f32; 2] {
        let [sway, round] = self.sway;
        let sway = if round > 0.0 { sway } else { 0.0 };
        // Each push takes half as long as one round of its frequency, and the sway a quarter of its own to its
        // highest speed.
        let speed = 0.25 * self.accel + 0.25 * sway * round;
        [self.hertz[1] * self.accel + sway, speed]
    }
}

impl Sweeping {
    /// From here, within these limits. `None` if that makes no sense.
    pub fn new(how: Sweep, limits: &Limits, at: [i64; AXES]) -> Option<Self> {
        if !how.is_sound() {
            return None;
        }
        let [sway, round] = how.sway;
        let sways = round > 0.0 && sway > 0.0;
        // It begins in the middle of its way, so that it stays about here.
        let first = SQRT_2 / 8.0;
        Some(Self {
            at,
            speed: 0.0,
            range: [0, 1, 2].map(|i| [units(limits.min[i]), units(limits.max[i])]),
            // What each axis takes of it is less than all.
            brakes: match how.along[2] != 0.0 {
                true => limits.accel.min(limits.axis_accel[2]).max(10.0),
                false => limits.accel.max(100.0),
            },
            hertz: how.hertz[0],
            push: 1.0,
            is_second: false,
            quarter: 0.25 / how.hertz[0],
            sways: if sways { sway } else { 0.0 },
            until: if sways { round * first } else { f32::INFINITY },
            share: first + 0.25,
            is_ending: false,
            is_over: false,
            is_short: false,
            how,
        })
    }

    /// Slows down now.
    pub fn stop(&mut self) {
        self.is_ending = true;
    }

    /// Whether all of it has been handed out.
    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// Whether it could not be done, for want of room.
    pub fn is_short(&self) -> bool {
        self.is_short
    }

    /// Where it has got to, in Hz.
    pub fn hertz(&self) -> f32 {
        self.hertz
    }

    fn piece(&self, seconds: f32, accel: f32, ends_moving: bool) -> Segment {
        let mut direction = [0.0; AXES];
        direction[..3].copy_from_slice(&self.how.along);
        Segment {
            ticks: libm::roundf(seconds * TICK_HZ as f32) as u32,
            start: self.at,
            direction,
            speed: self.speed,
            half_accel: 0.5 * accel,
            advance: 0.0,
            beam: [0.0; 2],
            ends_moving,
            mark: 0,
        }
    }

    /// The next piece of it, or `None` once it rests.
    pub fn next_segment(&mut self, mark: u32) -> Option<Segment> {
        if self.is_over {
            return None;
        }
        while !self.is_ending {
            if self.hertz > self.how.hertz[1] {
                break;
            }
            let time = self.quarter.min(self.until);
            let accel = self.push * self.how.accel * self.hertz + self.sways;
            if time == self.until {
                self.quarter -= time;
                self.until = self.how.sway[1] * self.share;
                (self.share, self.sways) = (0.5, -self.sways);
            } else {
                self.until -= time;
                self.quarter = 0.0;
            }
            if self.quarter <= 0.0 {
                if self.is_second {
                    self.hertz += 0.5 / self.hertz * self.how.faster;
                } else {
                    self.push = -self.push;
                }
                self.is_second = !self.is_second;
                self.quarter = 0.25 / self.hertz;
            }
            let piece = self.piece(time, accel, true);
            if piece.ticks == 0 {
                continue;
            }
            let (at, speed) = (piece.at(piece.ticks).0, piece.speed_at(piece.ticks));
            // It has to be able to stop from there.
            let goes_on = speed * libm::fabsf(speed) / (2.0 * self.brakes) * UNITS_PER_MM;
            let along = self.how.along;
            let ends = |i: usize| at[i] + (goes_on * along[i]) as i64;
            let has_room = |i: usize| (self.range[i][0]..=self.range[i][1]).contains(&ends(i));
            if (0..3).any(|i| along[i] != 0.0 && !has_room(i)) {
                self.is_short = true;
                break;
            }
            (self.at, self.speed) = (at, speed);
            return Some(Segment { mark, ..piece });
        }
        self.is_ending = true;
        let accel = -libm::copysignf(self.brakes, self.speed);
        let piece = self.piece(-self.speed / accel, accel, false);
        self.speed = 0.0;
        if piece.ticks == 0 {
            self.is_over = true;
            return None;
        }
        self.at = piece.at(piece.ticks).0;
        Some(Segment { mark, ..piece })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Klipper's own code has for the first pieces of its usual test: when each ends, in
    /// seconds, and its acceleration.
    #[test]
    fn shakes_as_klipper_does() {
        let how = Sweep {
            along: [1.0, 0.0, 0.0],
            is_shaped: false,
            hertz: [5.0, 135.0],
            faster: 1.0,
            accel: 60.0,
            sway: [400.0, 1.2],
        };
        let klipper: &[(f32, f32)] = &[
            (0.05, 700.0),
            (0.1, 100.0),
            (0.14902, 94.0),
            (0.19804, 706.0),
            (0.21213, 711.88),
            (0.24613, -88.12),
            (0.29423, -711.88),
            (0.34145, -717.65),
            (0.38867, -82.35),
            (0.43506, -76.68),
            (0.48146, -723.32),
            (0.52707, -728.89),
            (0.57268, -71.11),
            (0.61754, -65.64),
            (0.6624, -734.36),
            (0.70655, -739.74),
            (0.72426, -60.26),
            (0.7507, 739.74),
            (0.79417, 745.04),
            (0.83765, 54.96),
            (0.88047, 49.74),
            (0.9233, 750.26),
            (0.9655, 755.4),
            (1.00771, 44.6),
            (1.04932, 39.54),
            (1.09094, 760.46),
            (1.13198, 765.46),
            (1.17303, 34.54),
            (1.21352, 29.62),
            (1.25402, 770.38),
            (1.294, 775.24),
            (1.32426, 24.76),
            (1.33397, -775.24),
            (1.37344, -780.04),
            (1.41291, -19.96),
            (1.45189, -15.22),
            (1.49088, -784.77),
            (1.5294, -789.45),
            (1.56791, -10.55),
            (1.60597, -5.92),
        ];
        let limits = Limits {
            speed: 300.0,
            accel: 5_000.0,
            axis_speed: [300.0; 4],
            axis_accel: [5_000.0; 4],
            feed: 500.0,
            corner_speed: 5.0,
            cruise_ratio: 0.5,
            extruder_jump: 1.0,
            min: [0.0; 3],
            max: [250.0; 3],
            round: None,
            swing: None,
        };
        let middle = [units(125.0), 0, 0, 0];
        let mut sweeping = Sweeping::new(how, &limits, middle).unwrap();
        let (mut time, mut count, mut before) = (0.0_f64, 0, middle);
        let mut range = [f32::MAX, f32::MIN];
        while let Some(piece) = sweeping.next_segment(0) {
            assert_eq!(piece.start, before);
            before = piece.at(piece.ticks).0;
            time += f64::from(piece.ticks) / f64::from(TICK_HZ);
            if let Some((until, accel)) = klipper.get(count) {
                assert!((time - f64::from(*until)).abs() < 2e-5, "{count}: {time}");
                assert!((2.0 * piece.half_accel - accel).abs() < 0.1, "{count}");
            }
            count += 1;
            let at = crate::millimetres(before[0]);
            range = [range[0].min(at), range[1].max(at)];
            assert_eq!(before[1..], middle[1..]);
        }
        assert!(!sweeping.is_short && sweeping.speed == 0.0);
        assert!((129.9..130.3).contains(&time), "{time}");
        assert!(range[0] > 90.0 && range[1] < 160.0, "{range:?}");

        // Next to the end of its way there is no room for that.
        let edge = [units(1.0), 0, 0, 0];
        let mut sweeping = Sweeping::new(how, &limits, edge).unwrap();
        while let Some(piece) = sweeping.next_segment(0) {
            assert!(piece.at(piece.ticks).0[0] >= 0);
        }
        assert!(sweeping.is_short);

        // The other way, along two at once.
        let along = [-0.6, 0.8, 0.0];
        let middle = [units(125.0), units(125.0), 0, 0];
        let mut sweeping = Sweeping::new(Sweep { along, ..how }, &limits, middle).unwrap();
        let mut far = 0;
        while let Some(piece) = sweeping.next_segment(0) {
            let to = piece.at(piece.ticks).0;
            let [x, y] = [0, 1].map(|i| to[i] - middle[i]);
            assert!((8 * x + 6 * y).abs() < 10_000, "{x} {y}");
            far = far.max(y.abs());
        }
        assert!(!sweeping.is_short && far > units(5.0));
    }
}
