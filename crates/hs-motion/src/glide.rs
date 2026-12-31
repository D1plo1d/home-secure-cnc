// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::plan::Limits;
use crate::{AXES, Segment, TICK_HZ, units};

/// Goes along a straight line from rest to rest: faster and faster, evenly for a while, and slower and slower. For what
/// has to know beforehand when it goes how fast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    /// Which way that is: one millimetre of it.
    pub along: [f32; 3],
    /// How fast it gets, in mm/s, and how soon, in mm/s².
    pub speed: f32,
    /// See `speed`.
    pub accel: f32,
    /// How long it stays that fast, in seconds.
    pub seconds: f32,
}

/// That, and how far it has come.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gliding {
    how: Glide,
    at: [i64; AXES],
    /// How much of it has been handed out.
    legs: u8,
}

impl Glide {
    /// How long it takes to get as fast as it does.
    pub fn ramp(&self) -> f32 {
        self.speed / self.accel
    }

    /// How far it goes, in millimetres.
    pub fn far(&self) -> f32 {
        self.speed * (self.ramp() + self.seconds)
    }
}

impl Gliding {
    /// From here, within these limits. `None` if that makes no sense, or there is no room.
    pub fn new(how: Glide, limits: &Limits, at: [i64; AXES]) -> Option<Self> {
        let long: f32 = how.along.iter().map(|part| part * part).sum();
        let is_sound = (0.999..1.001).contains(&long)
            && (0.01..=limits.speed).contains(&how.speed)
            && (1.0..=limits.accel).contains(&how.accel)
            && (0.0..=60.0).contains(&how.seconds);
        let far = how.far();
        let has_room = (0..3).all(|i| {
            let ends = at[i] + units(far * how.along[i]);
            how.along[i] == 0.0 || (units(limits.min[i])..=units(limits.max[i])).contains(&ends)
        });
        (is_sound && has_room).then_some(Self { how, at, legs: 0 })
    }

    pub fn is_over(&self) -> bool {
        self.legs > 2
    }

    /// The next piece of it, or `None` once it rests.
    pub fn next_segment(&mut self, mark: u32) -> Option<Segment> {
        loop {
            let how = &self.how;
            let (speed, accel, seconds) = match self.legs {
                0 => (0.0, how.accel, how.ramp()),
                1 => (how.speed, 0.0, how.seconds),
                2 => (how.speed, -how.accel, how.ramp()),
                _ => return None,
            };
            self.legs += 1;
            let ticks = libm::roundf(seconds * TICK_HZ as f32) as u32;
            if ticks == 0 {
                continue;
            }
            let mut direction = [0.0; AXES];
            direction[..3].copy_from_slice(&how.along);
            let piece = Segment {
                ticks,
                start: self.at,
                direction,
                speed,
                half_accel: 0.5 * accel,
                advance: 0.0,
                beam: [0.0; 2],
                ends_moving: self.legs < 3,
                mark,
            };
            self.at = piece.at(ticks).0;
            return Some(piece);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UNITS_PER_MM, millimetres};

    #[test]
    fn it_goes_as_far_and_as_long_as_it_says() {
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
        let part = core::f32::consts::FRAC_1_SQRT_2;
        let how = Glide {
            along: [part, -part, 0.0],
            speed: 40.0,
            accel: 1000.0,
            seconds: 2.0,
        };
        let at = [units(80.0), units(200.0), 0, 0];
        let mut gliding = Gliding::new(how, &limits, at).unwrap();
        let (mut ticks, mut ends) = (0, at);
        while let Some(piece) = gliding.next_segment(0) {
            assert_eq!(piece.start, ends);
            ends = piece.at(piece.ticks).0;
            ticks += piece.ticks;
        }
        assert!(gliding.is_over());
        assert!((ticks as f32 / TICK_HZ as f32 - 2.08).abs() < 1e-4);
        let gone = [0, 1].map(|i| (ends[i] - at[i]) as f32 / UNITS_PER_MM);
        assert!((gone[0] - how.far() * part).abs() < 1e-3 && (gone[0] + gone[1]).abs() < 1e-3);
        assert!(millimetres(ends[0]) > 130.0);
        // There is no room for more than that.
        let more = Glide {
            seconds: 9.0,
            ..how
        };
        assert!(Gliding::new(more, &limits, at).is_none());
    }
}
