// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2019  Mustafa YILDIZ <mydiz@hotmail.com>
//
// How how thick filament is changes how much of it is pushed is Klipper's, from
// klippy/extras/hall_filament_width_sensor.py and tsl1401cl_filament_width_sensor.py
// (https://www.klipper3d.org), rewritten in Rust.

//! What feels filament besides the first switch or wheel: more of those, and what measures how thick
//! it is.

use super::{Controller, GONE_FOR};
use crate::{FEELERS, FilamentSensor, Gauge};
use hs_motion::{AXES, E, millimetres};

/// What one of them has felt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Felt {
    /// Whether there was any since the last look, and at how many in a row there was none.
    seen: bool,
    gone: u8,
    /// The pin of a wheel, and how far the filament was meant to be when that changed last.
    turned: (bool, i64),
}

impl Felt {
    pub const NEW: Self = Self {
        seen: true,
        gone: 0,
        turned: (false, 0),
    };
}

/// How often it is worked out how much to push, in milliseconds: Klipper's.
const EVERY: u32 = 1000;
/// How many measurements there are on the way from where it is measured to the nozzle at most.
const KEPT: usize = 64;

/// How thick filament is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Thick {
    pub is_on: bool,
    pub pushes: bool,
    pub tells: bool,
    /// What the pins say, as shares of their supply, and what that comes to, in millimetres.
    raw: [f32; 2],
    is: f64,
    /// Where filament will have got to when what was measured is in the nozzle, and how thick it is
    /// there: the oldest first.
    all: [(f32, f32); KEPT],
    count: usize,
    first: f32,
    /// How thick it is in the nozzle.
    pub used: f64,
    /// When that was worked out last, and when it was measured.
    since: u32,
    heard: u32,
    /// Something has to be put right again: it was switched off, nothing is pushed for it any more,
    /// or what was measured is forgotten.
    ends: bool,
    stops: bool,
    clears: bool,
    /// How often it was put down.
    noted: u16,
}

/// What [`Stands`](crate::Stands) says of that.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thickness {
    /// How thick it is where it is measured, in millimetres, and what the pins of that say.
    pub is: f32,
    /// See [`Self::is`].
    pub raw: [u16; 2],
    /// Whether it is measured, whether more or less is pushed for that, and whether each
    /// measurement is said.
    pub is_on: bool,
    /// See [`Self::is_on`].
    pub pushes: bool,
    /// See [`Self::is_on`].
    pub tells: bool,
    /// How often it was put down.
    pub count: u16,
    /// By what all filament that a job pushes is multiplied: `M221`.
    pub flow: f32,
}

impl Thick {
    pub const NONE: Self = Self {
        is_on: false,
        pushes: true,
        tells: false,
        raw: [0.0; 2],
        is: 0.0,
        all: [(0.0, 0.0); KEPT],
        count: 0,
        first: 0.0,
        used: 0.0,
        since: 0,
        heard: 0,
        ends: false,
        stops: false,
        clears: false,
        noted: 0,
    };

    /// As the settings have it.
    pub fn new(gauge: Option<&Gauge>) -> Self {
        let Some(gauge) = gauge else {
            return Self::NONE;
        };
        Self {
            is_on: gauge.is_on,
            pushes: gauge.pushes,
            tells: gauge.tells,
            is: gauge.usual,
            used: gauge.usual,
            ..Self::NONE
        }
    }

    pub fn says(&self, flow: f64) -> Thickness {
        Thickness {
            is: self.is as f32,
            raw: self.raw.map(|raw| libm::roundf(raw * 10_000.0) as u16),
            is_on: self.is_on,
            pushes: self.pushes,
            tells: self.tells,
            count: self.noted,
            flow: flow as f32,
        }
    }

    /// The pins say this now, half a second after they said something last.
    fn hears(&mut self, gauge: &Gauge, raw: [f32; 2]) {
        self.raw = raw;
        let round = |is: f64, by: f64| libm::rint(is * by) / by;
        let Some([low, high]) = gauge.known else {
            self.is = round(f64::from(raw[0]) * 5.0, 100.0);
            return;
        };
        if !self.is_on {
            self.is = gauge.usual;
            return;
        }
        let sum: f64 = raw
            .iter()
            .map(|raw| libm::rint(f64::from(*raw) * 10_000.0))
            .sum();
        let new = (high.1 - low.1) / (high.0 - low.0) * (sum - low.0) + low.1;
        self.is = (5.0 * self.is + round(new, 100.0)) / 6.0;
    }

    /// Puts down how thick it is, with filament at `at`, if it is time for that.
    fn notes(&mut self, gauge: &Gauge, at: f32) {
        let next = at + gauge.delay;
        // So that there is room for all on the way.
        let every = gauge.every.max(gauge.delay / (KEPT - 1) as f32);
        if self.count == 0 {
            self.first = next;
        } else if self.count == KEPT || self.all[self.count - 1].0 + every > next {
            return;
        }
        self.all[self.count] = (next, self.is as f32);
        self.count += 1;
        self.noted = self.noted.wrapping_add(1);
    }

    /// How much is to be pushed from now on, in percent, if that is to be said.
    fn goes_on(&mut self, gauge: &Gauge, at: f32) -> Option<f64> {
        let clears = core::mem::take(&mut self.clears);
        let stops = core::mem::take(&mut self.stops);
        let ends = core::mem::take(&mut self.ends);
        if clears || ends {
            self.count = 0;
        }
        self.is_on &= !ends;
        let first = (clears || stops || ends).then_some(100.0);
        if !self.is_on {
            return first;
        }
        self.notes(gauge, at);
        if self.is <= gauge.range[0] {
            self.count = 0;
            return self.pushes.then_some(100.0).or(first);
        }
        let (when, thick) = self.all[0];
        if when <= at {
            self.used = thick.into();
            self.all.copy_within(1..self.count, 0);
            self.count -= 1;
        } else if gauge.known.is_none() {
            // Klipper's older one says nothing before the first is there.
            return first;
        } else if self.first == when {
            self.used = match gauge.now_while_waiting {
                true => self.is,
                false => gauge.usual,
            };
        }
        let near = (self.used - gauge.usual).abs() <= gauge.most + 1e-6;
        let percent = match near {
            true => libm::rint(gauge.usual * gauge.usual / (self.used * self.used) * 100.0),
            false => 100.0,
        };
        self.pushes.then_some(percent).or(first)
    }
}

impl<const N: usize> Controller<N> {
    /// What the switches and wheels say now, and with `at` where filament is.
    pub(super) fn feels(&mut self, now: [bool; FEELERS], at: [i64; AXES]) {
        for ((felt, now), feeler) in self.felts.iter_mut().zip(now).zip(&self.profile.feelers) {
            let Some(feeler) = feeler else { continue };
            match feeler.kind {
                FilamentSensor::Wheel(_) if felt.turned.0 != now => felt.turned = (now, at[E]),
                FilamentSensor::Switch => felt.seen |= now,
                _ => {}
            }
        }
    }

    /// A job begins, or goes on: how far filament is counts from here.
    pub(super) fn feels_from(&mut self, at: i64) {
        self.felts.iter_mut().for_each(|felt| felt.turned.1 = at);
    }

    /// Whether filament has not turned a wheel for so long that it is stuck, of those that are to end
    /// a print by that.
    pub(super) fn feels_stuck(&self, at: i64) -> bool {
        let mut all = self.felts.iter().zip(&self.profile.feelers).enumerate();
        all.any(|(i, (felt, feeler))| {
            let Some(feeler) = feeler else { return false };
            matches!(feeler.kind, FilamentSensor::Wheel(every)
                if feeler.pauses && self.watches(i + 1) && millimetres(at - felt.turned.1) > every)
        })
    }

    /// Whether this one counts: `SET_FILAMENT_SENSOR`. The first is 0.
    pub(super) fn watches(&self, which: usize) -> bool {
        self.unwatched >> which & 1 == 0
    }

    /// Which of them feel filament, as bits, the first lowest.
    pub(super) fn feelers(&self) -> u8 {
        let thick = |kind: FilamentSensor| {
            let gauge = self.profile.more.gauge;
            kind == FilamentSensor::Thickness
                && gauge.is_none_or(|gauge| {
                    let range = gauge.range[0]..=gauge.range[1];
                    // What is switched off says nothing against it.
                    !self.thick.is_on || range.contains(&self.thick.is)
                })
        };
        let at = self.engine.place()[E];
        let first = match self.profile.sensor {
            FilamentSensor::None => true,
            FilamentSensor::Switch => self.gone < GONE_FOR,
            FilamentSensor::Wheel(every) => millimetres(at - self.wheel.2) <= every,
            FilamentSensor::Thickness => thick(FilamentSensor::Thickness),
        };
        let others = self.felts.iter().zip(&self.profile.feelers).enumerate();
        others.fold(u8::from(first), |all, (i, (felt, feeler))| {
            let is = feeler.is_some_and(|feeler| match feeler.kind {
                FilamentSensor::None => true,
                FilamentSensor::Switch => felt.gone < GONE_FOR,
                FilamentSensor::Wheel(every) => millimetres(at - felt.turned.1) <= every,
                kind => thick(kind),
            });
            all | u8::from(is) << (i + 1)
        })
    }

    /// Every tenth of a second. Whether there is no filament any more, by one of them that is to end a
    /// print by that.
    pub(super) fn feels_none(&mut self) -> bool {
        for felt in &mut self.felts {
            felt.gone = match core::mem::take(&mut felt.seen) {
                true => 0,
                false => felt.gone.saturating_add(1),
            };
        }
        let there = self.feelers();
        let kinds = self.profile.feelers.map(|feeler| {
            let kind = feeler.filter(|feeler| feeler.pauses);
            kind.map_or(FilamentSensor::None, |feeler| feeler.kind)
        });
        let first = match self.profile.pauses {
            true => self.profile.sensor,
            false => FilamentSensor::None,
        };
        let mut all = core::iter::once(first).chain(kinds).enumerate();
        all.any(|(i, kind)| {
            let says = match kind {
                FilamentSensor::None | FilamentSensor::Wheel(_) => false,
                FilamentSensor::Switch => true,
                FilamentSensor::Thickness => self.thick.is_on,
            };
            says && self.watches(i) && there >> i & 1 == 0
        })
    }

    /// What a pin that measures how thick filament is has of its supply: which of the two.
    pub fn hear_thickness(&mut self, raw: [Option<f32>; 2]) {
        let Some(gauge) = self.profile.more.gauge else {
            return;
        };
        if self.now.wrapping_sub(self.thick.heard) < EVERY / 2 {
            return;
        }
        let both = [raw[0], raw[1].or(gauge.known.is_none().then_some(0.0))];
        if let [Some(a), Some(b)] = both {
            self.thick.heard = self.now;
            self.thick.hears(&gauge, [a, b]);
        }
    }

    /// Every second: how much to push for how thick it is.
    pub(super) fn see_to_thickness(&mut self) {
        let Some(gauge) = self.profile.more.gauge else {
            return;
        };
        if self.now.wrapping_sub(self.thick.since) < EVERY {
            return;
        }
        self.thick.since = self.now;
        let at = self.engine.end_of_filament() as f32;
        if let Some(percent) = self.thick.goes_on(&gauge, at) {
            self.modes.flow = percent / 100.0;
        }
    }

    /// `ENABLE_FILAMENT_WIDTH_SENSOR` and what goes with it: switched on or off, more or less is pushed
    /// for it, or each measurement is said.
    pub(super) fn set_thickness(&mut self, [on, pushes, tells]: [Option<bool>; 3], clears: bool) {
        let thick = &mut self.thick;
        match on {
            Some(true) => {
                (thick.is_on, thick.ends) = (true, false);
                let mut all = core::iter::once(self.profile.sensor)
                    .chain(self.profile.feelers.iter().flatten().map(|it| it.kind));
                if let Some(at) = all.position(|kind| kind == FilamentSensor::Thickness) {
                    self.unwatched &= !(1 << at);
                }
            }
            Some(false) => {
                thick.ends = thick.is_on;
                if !thick.is_on {
                    thick.count = 0;
                    self.modes.flow = 1.0;
                }
            }
            None => {}
        }
        if let Some(pushes) = pushes {
            thick.stops = !pushes && (thick.stops || thick.pushes);
            thick.pushes = pushes;
        }
        thick.tells = tells.unwrap_or(thick.tells);
        if clears {
            thick.count = 0;
            thick.clears = thick.is_on;
            if !thick.is_on {
                self.modes.flow = 1.0;
            }
        }
    }

    /// Whether there is filament, if a switch says so, or what measures how thick it is.
    pub(super) fn has_filament(&self) -> Option<bool> {
        let kind = self.profile.sensor;
        matches!(kind, FilamentSensor::Switch | FilamentSensor::Thickness)
            .then(|| self.feelers() & 1 != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinner_filament_is_pushed_further_once_it_is_there() {
        let gauge = Gauge {
            pins: [None; 2],
            known: Some([(9500.0, 1.5), (10_500.0, 2.0)]),
            usual: 1.75,
            delay: 70.0,
            most: 0.2,
            range: [1.0, 1.95],
            every: 10.0,
            is_on: true,
            pushes: true,
            tells: false,
            now_while_waiting: false,
        };
        let mut thick = Thick::new(Some(&gauge));
        // 1.70 mm is (1.7 - 1.5) / 0.5 of the way from 9500 to 10500.
        for _ in 0..100 {
            thick.hears(&gauge, [0.49, 0.50]);
        }
        assert!((thick.is - 1.70).abs() < 1e-6, "{}", thick.is);
        // Until it has got to the nozzle nothing changes.
        assert_eq!(thick.goes_on(&gauge, 0.0), Some(100.0));
        assert_eq!(thick.goes_on(&gauge, 69.0), Some(100.0));
        assert_eq!(thick.goes_on(&gauge, 71.0), Some(106.0));
        // Too thick to be true.
        for _ in 0..100 {
            thick.hears(&gauge, [0.60, 0.60]);
        }
        assert_eq!(thick.goes_on(&gauge, 79.0), Some(106.0));
        for at in [150.0, 160.0, 170.0] {
            let _ = thick.goes_on(&gauge, at);
        }
        assert_eq!(thick.goes_on(&gauge, 250.0), Some(100.0));
        // There is none.
        for _ in 0..200 {
            thick.hears(&gauge, [0.1, 0.1]);
        }
        assert_eq!(thick.goes_on(&gauge, 251.0), Some(100.0));
        assert_eq!(thick.count, 0);
    }
}
