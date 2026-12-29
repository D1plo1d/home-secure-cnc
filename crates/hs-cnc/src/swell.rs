// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2022  Robert Pazdzior <robertp@norbital.com>
// Copyright (C) 2022  Jeremy Tan <jeremytkw98@gmail.com>
//
// What these do is Klipper's, from klippy/extras/z_thermal_adjust.py and
// axis_twist_compensation.py (https://www.klipper3d.org), rewritten in Rust.

//! A frame that gets longer as it gets warm, and a gantry that is twisted, so that the probe
//! hangs lower or higher than the nozzle does.

use crate::MESH;
use libm::{fabs, fabsf, floorf};

/// `[z_thermal_adjust]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swelling {
    /// Which of the machine's sensors: [`SENSORS`](crate::SENSORS).
    pub sensor: u8,
    /// Millimetres for each °C.
    pub by: f32,
    /// Its readings are smoothed over so many seconds.
    pub smooth: f32,
    /// Not above this height, and never by more than this.
    pub below: f32,
    /// See [`Self::below`].
    pub most: f32,
}

/// How much that is by now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Swells {
    pub(crate) by: f32,
    pub(crate) is_on: bool,
    /// How warm it is, and was when Z homed, °C.
    pub(crate) now: f32,
    pub(crate) from: f32,
    pub(crate) lifts: f64,
}

impl Swells {
    pub(crate) fn new(config: Option<&Swelling>) -> Self {
        Self {
            by: config.map_or(0.0, |config| config.by),
            is_on: true,
            now: 0.0,
            from: 0.0,
            lifts: 0.0,
        }
    }

    /// Its sensor reads this, `seconds` after the last time.
    pub(crate) fn read(&mut self, config: &Swelling, temp: f32, seconds: f32) {
        self.now += (temp - self.now) * (seconds / config.smooth).min(1.0);
    }

    /// Z has homed.
    pub(crate) fn homed(&mut self) {
        (self.from, self.lifts) = (self.now, 0.0);
    }

    /// How much higher the head has to go for a move to this height. Differences of less than a
    /// step, in millimetres, are none.
    pub(crate) fn lift(&mut self, config: &Swelling, height: f64, step: f32) -> f64 {
        if height < f64::from(config.below) {
            let by = f64::from(-self.by * (self.now - self.from));
            if fabs(by - self.lifts) > f64::from(step) {
                let most = f64::from(config.most);
                self.lifts = by.clamp(-most, most);
            }
        }
        self.lifts
    }
}

/// How much higher a bed is than the probe says, along an axis: `[axis_twist_compensation]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Twist {
    /// The first and the last place.
    pub from: f32,
    /// See [`Self::from`].
    pub to: f32,
    /// How many there are, and by how much at each.
    pub count: u8,
    /// See [`Self::count`].
    pub by: [f32; MESH],
}

impl Twist {
    pub(crate) fn at(&self, place: f32) -> f32 {
        let last = usize::from(self.count) - 1;
        let apart = (self.to - self.from) / last as f32;
        if last == 0 || fabsf(apart) < 1e-3 {
            return self.by[0];
        }
        // It goes on beyond the ends.
        let along = (place - self.from) / apart;
        let i = (floorf(along).max(0.0) as usize).min(last - 1);
        self.by[i] + (along - i as f32) * (self.by[i + 1] - self.by[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_twist_is_worked_out_between_places() {
        let mut by = [0.0; MESH];
        by[..3].copy_from_slice(&[0.1, -0.1, 0.3]);
        let twist = Twist {
            from: 20.0,
            to: 220.0,
            count: 3,
            by,
        };
        for (place, wanted) in [
            (20.0, 0.1),
            (70.0, 0.0),
            (170.0, 0.1),
            (240.0, 0.38),
            (0.0, 0.14),
        ] {
            assert!((twist.at(place) - wanted).abs() < 1e-5, "{place}");
        }
    }

    #[test]
    fn a_frame_that_gets_warm_lifts_the_head_less() {
        let config = Swelling {
            sensor: 2,
            by: 0.01,
            smooth: 2.0,
            below: 50.0,
            most: 0.08,
        };
        let mut now = Swells::new(Some(&config));
        for _ in 0..100 {
            now.read(&config, 25.0, 0.3);
        }
        now.homed();
        for _ in 0..100 {
            now.read(&config, 30.0, 0.3);
        }
        assert!((now.lift(&config, 10.0, 0.0025) + 0.05).abs() < 1e-4);
        // Too high up it stays as it was.
        now.read(&config, 100.0, 2.0);
        assert!((now.lift(&config, 60.0, 0.0025) + 0.05).abs() < 1e-4);
        assert!((now.lift(&config, 10.0, 0.0025) + 0.08).abs() < 1e-6);
    }
}
