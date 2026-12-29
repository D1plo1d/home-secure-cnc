// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2025  Gareth Farrington <gareth@waves.ky>
//
// Where the bed is, from how what the nozzle presses with eases as it goes up again, is made
// out as Klipper's klippy/extras/load_cell_probe.py does (https://www.klipper3d.org),
// rewritten in Rust.

//! A nozzle that feels the bed with a load cell.
//!
//! It goes down until the cell says that it is pushed. By then it has bent a little, so that is
//! too low. So it goes up again, and the place where the push has just gone is where it touches.

use super::eddy::{self, Fit};
use super::{Controller, MOMENTS, Weighed};
use hs_motion::{Move, Room};

/// How long it presses before it goes up, and how long of that counts, in milliseconds: what the
/// stop set ringing has gone by then.
const PRESSES: [u32; 2] = [40, 15];
/// How long it goes up for that counts: Klipper's. What a cell reads drifts.
const EASES: u32 = 300;
/// How long until it is over if the cell says nothing.
const LONGEST: u32 = 1500;
/// Where it was, so many milliseconds each: it does not get much faster in that time.
const EACH: u32 = 4;
pub(super) const PLACES: usize = ((PRESSES[0] + EASES) / EACH) as usize + 1;
/// How often it was weighed: 320 times a second is what the quickest does.
pub(super) const SAMPLES: usize = 120;
/// Of a touch that a coil feels more than that have to have come: it measures 400 times a second.
const TAPPED: usize = 48;
/// As many as there have to be on either side: Klipper's.
const LEAST: usize = 3;

/// How much of what the cell says has to be that the push eases.
const SHOWS: f32 = 0.5;

/// Going up from where it was pushed.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub(super) struct Rise {
    /// [`Controller::moments`] when that began, if it has.
    from: Option<u32>,
    /// It has set off.
    goes: bool,
    /// How many of them are known.
    known: usize,
    pub(super) at: Room<f32>,
    /// How high it was, and how hard it pushed.
    pub(super) felt: Room<(f32, f32)>,
    count: usize,
    /// The cell has said how it was for all of the time.
    is_over: bool,
    /// It is a coil that says so. What it said first, which the others are seen from, and what is
    /// made of them.
    taps: bool,
    first: f32,
    fit: Option<Fit>,
}

impl Rise {
    /// With room for [`PLACES`] and [`SAMPLES`].
    pub(super) fn new(at: Room<f32>, felt: Room<(f32, f32)>) -> Self {
        Self {
            from: None,
            goes: false,
            known: 0,
            at,
            felt,
            count: 0,
            is_over: false,
            taps: false,
            first: 0.0,
            fit: None,
        }
    }

    /// Whether it does.
    pub(super) fn is_on(&self) -> bool {
        self.from.is_some()
    }

    fn begin(&mut self, moments: u32, taps: bool) {
        self.from = Some(moments);
        (self.taps, self.fit) = (taps, None);
        (self.goes, self.known, self.count, self.is_over) = (false, 0, 0, false);
    }

    /// It is over, or nobody wants to know any more.
    pub(super) fn end(&mut self) {
        self.from = None;
    }

    /// So many milliseconds after it began.
    fn since(&self, moments: u32) -> Option<f32> {
        Some(moments.wrapping_sub(self.from?) as f32 / MOMENTS as f32)
    }

    /// It is at that height now.
    pub(super) fn note(&mut self, moments: u32, at: f32) {
        let Some(since) = self.since(moments) else {
            return;
        };
        let to = (since as usize / EACH as usize + 1).min(PLACES);
        if to > self.known {
            self.at[self.known..to].fill(at);
            self.known = to;
        }
    }

    /// It pushed so hard so many milliseconds after it began.
    fn weighs(&mut self, when: f32, grams: f32) {
        let goes = PRESSES[0] as f32;
        let counts = match self.taps {
            true => goes - eddy::EASES[0]..goes + eddy::EASES[1],
            false => goes - PRESSES[1] as f32..f32::MAX,
        };
        self.is_over |= when >= counts.end;
        if !counts.contains(&when) {
            return;
        }
        if self.count == 0 {
            self.first = if self.taps { grams } else { 0.0 };
        }
        let each = when / EACH as f32;
        let (i, part) = (each as usize, each % 1.0);
        self.is_over |= i + 1 >= PLACES;
        if i + 1 < self.known && self.count < SAMPLES {
            let height = self.at[i] + part * (self.at[i + 1] - self.at[i]);
            self.felt[self.count] = (height, grams - self.first);
            self.count += 1;
        }
    }
}

/// Where a line that goes up or down until there and is level from there on fits best what was
/// felt on the way up. `None` if there is too little on one side to say.
/// What it says with that is which share of all that was felt that line is: nearly all if the nozzle and
/// the bed touch and nothing else.
fn eases(felt: &[(f32, f32)]) -> Option<(f32, f32)> {
    let (first, last) = (felt.first()?, felt.last()?);
    let base = ((first.0 + last.0) / 2.0, (first.1 + last.1) / 2.0);
    let all = || felt.iter().map(|(z, g)| (z - base.0, g - base.1));
    let count = felt.len() as f32;
    let sum: f32 = all().map(|(_, g)| g).sum();
    // How far off it is, but for what is the same for every place.
    let off = |split: f32| {
        let below = all()
            .map(|(z, g)| (z - split, g))
            .filter(|(z, _)| *z <= 0.0);
        let [z, zz, zg] = below.fold([0.0; 3], |[a, b, c], (z, g)| [a + z, b + z * z, c + z * g]);
        let whole = count * zz - z * z;
        if whole <= 1e-12 {
            return f32::MAX;
        }
        let level = (sum * zz - z * zg) / whole;
        let slope = (count * zg - z * sum) / whole;
        -(level * sum + slope * zg)
    };
    let (mut low, mut high) = (first.0 - base.0, last.0 - base.0);
    let (mut best, mut least) = (low, f32::MAX);
    while high - low > 0.000_05 {
        let middle = (low + high) / 2.0;
        let guess = match best < middle {
            true => (best + high) / 2.0,
            false => (low + best) / 2.0,
        };
        let is = off(guess);
        if is < least {
            match guess > best {
                true => low = best,
                false => high = best,
            }
            (best, least) = (guess, is);
        } else if guess > best {
            high = guess;
        } else {
            low = guess;
        }
    }
    let below = all().filter(|(z, _)| *z <= best).count();
    let enough = below >= LEAST && felt.len() - below >= LEAST;
    // Nor is it one if it says no more than that what was felt goes up and down a little.
    let level: f32 = all().map(|(_, g)| g * g).sum::<f32>() - sum * sum / count;
    let share = (-least - sum * sum / count) / level.max(1e-9);
    (enough && share > SHOWS).then_some((base.0 + best, share))
}

impl<const N: usize> Controller<N> {
    /// What feels the bed has measured something: the load cell of its `[load_cell_probe]`, or its
    /// coil. Only while [`Self::is_weighing`] does that matter.
    pub(super) fn weighs(&mut self, weighed: &Weighed) {
        // What was worked out last is still to be made.
        let ago = (weighed.ago + self.engine.lag() + self.delay) * 1000.0;
        if let Some(now) = self.rise.since(self.moments) {
            self.rise.weighs(now - ago, weighed.is);
        }
        if self.has_coil() {
            self.hears(weighed.is, weighed.height, ago);
        }
    }

    /// Whether [`Inputs::weighs`](super::Inputs) is waited for.
    pub fn is_weighing(&self) -> bool {
        self.rise.is_on() || self.listens()
    }

    /// Goes up from where the nozzle is pushed, by `lift` millimetres and as fast as that says, and
    /// makes out where it has let go. To be asked again and again: `None` until that is known, and
    /// then nothing if it does not show.
    pub(super) fn rises(
        &mut self,
        axis: usize,
        [by, speed]: [f32; 2],
        taps: Option<f32>,
    ) -> Option<Option<f32>> {
        let moments = self.moments;
        let rise = &mut self.rise;
        let Some(since) = rise.since(moments) else {
            rise.begin(moments, taps.is_some());
            return None;
        };
        let since = since as u32;
        if !rise.goes {
            if since >= PRESSES[0] {
                rise.goes = true;
                let mut to = self.engine.end();
                to[axis] += by;
                let up = Move {
                    to,
                    extrude: 0.0,
                    speed,
                    beam: hs_motion::Beam::Off,
                    mark: self.engine.mark(),
                };
                let _ = self.engine.push_anywhere(up);
                self.engine.go();
            }
            return None;
        }
        if !rise.is_over && since < LONGEST {
            return None;
        }
        let felt = &rise.felt[..rise.count];
        let found = match taps {
            None => eases(felt).filter(|_| rise.is_over),
            Some(most) if rise.is_over && felt.len() > TAPPED => {
                let fit = match &mut rise.fit {
                    Some(fit) => fit,
                    none => none.insert(Fit::new(felt)?),
                };
                if !fit.goes_on(felt) {
                    return None;
                }
                self.tapped = fit.is(felt, most, rise.first);
                self.tapped.is_right.then_some((self.tapped.at, 1.0))
            }
            Some(_) => None,
        };
        self.rise.end();
        self.clear = found.map_or(0.0, |(_, share)| share);
        Some(found.map(|(at, _)| at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    /// What a cell says 320 times a second of a nozzle that goes up from `from` below the bed,
    /// speeding up by 500 mm/s² to 10 mm/s, if it takes so many grams to push it down by a
    /// millimetre.
    fn felt(from: f32, stiff: f32, noise: f32) -> Vec<(f32, f32)> {
        let mut seed = 7_u32;
        (0..110)
            .map(|i| {
                let t = (i as f32 / 320.0 - 0.015).max(0.0);
                let up = match t < 0.02 {
                    true => 250.0 * t * t,
                    false => 0.1 + 10.0 * (t - 0.02),
                };
                let z = 7.0 - from + up.min(2.0);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let off = noise * ((seed >> 16 & 0x7fff) as f32 / 16_384.0 - 1.0);
                (z, 473.0 - stiff * (7.0 - z).max(0.0) + off)
            })
            .collect()
    }

    #[test]
    fn the_bed_is_where_the_push_has_gone() {
        for (from, stiff, noise, within) in [
            (0.05, 1500.0, 0.0, 0.0002),
            (0.05, 1500.0, 2.0, 0.003),
            (0.02, 4000.0, 2.0, 0.003),
            (0.2, 400.0, 2.0, 0.006),
            // Whichever way round the cell is.
            (0.05, -1500.0, 2.0, 0.003),
        ] {
            let (found, share) = eases(&felt(from, stiff, noise)).unwrap();
            assert!(share > 0.97, "{share}");
            assert!((found - 7.0).abs() < within, "{found} for {from}, {stiff}");
        }
    }

    #[test]
    fn a_push_that_does_not_show_is_no_place() {
        // It went up without ever having been pushed, or stayed pushed all of the way.
        assert_eq!(eases(&felt(-0.5, 1500.0, 0.0)[60..]), None);
        assert_eq!(eases(&felt(-0.5, 1500.0, 2.0)), None);
        assert_eq!(eases(&felt(0.05, 1500.0, 0.0)[..4]), None);
        assert_eq!(eases(&[]), None);
    }
}
