// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2024  Dmitry Butyugin <dmbutyugin@google.com>
//
// Klipper's klippy/extras/shaper_calibrate.py (https://www.klipper3d.org), rewritten in Rust so
// that nothing has to be kept but what each window of the measurement adds to the sum.

//! Which input shaper suits a printer: from what an accelerometer on its head has measured while
//! that was shaken at one frequency after the other, as Klipper's `SHAPER_CALIBRATE` finds it.
//!
//! [`Finder`] is for the core with the network. It is told every sample as it comes, and works
//! out the rest in pieces that take no longer than a millisecond or two.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod even;
mod waves;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::f32::consts::{PI, SQRT_2};
use hs_cnc::{Passed, Rang, Rings, Shaken, Shaking, Shaped};
use hs_motion::Shaper;
use libm::{cosf, expf, sinf, sqrtf};
use waves::{WINDOW, Waves};

/// Those that are tried, in this order, and from which frequency on: lower ones are too slow.
const TRIED: [(&str, f32); 5] = [
    ("zv", 21.0),
    ("mzv", 23.0),
    ("ei", 29.0),
    ("2hump_ei", 39.0),
    ("3hump_ei", 48.0),
];
/// Up to which frequency, and how far apart, in Hz.
const MOST: f32 = 150.0;
const STEP: f32 = 0.2;
/// Below twice this, in Hz, there is mostly noise.
const LEAST: f32 = 5.0;
/// How soon the ringing may die down: nobody knows that of a machine.
const DAMPINGS: [f32; 3] = [0.075, 0.1, 0.15];
/// What the shapers are made for.
const DAMPING: f32 = 0.1;
/// A shaper leaves a twentieth of the ringing at best.
const LEFT: f32 = 1.0 / 20.0;
/// By how much corners may be rounded for the most acceleration that is said to go with a shaper,
/// in millimetres.
const SMOOTH: f32 = 0.12;

/// How the head shook at one place.
#[derive(Clone, Debug)]
struct Place {
    /// Hz from one entry to the next.
    apart: f32,
    /// How much of it there was at each frequency, and how much of that is no more than a shaper
    /// leaves anyway.
    power: Vec<f32>,
    floor: f32,
    /// All above that.
    all: f32,
}

/// What a shaper at one frequency would do.
#[derive(Clone, Copy, Debug)]
struct Try {
    hertz: f32,
    /// How much of the ringing it leaves, and by how much it rounds corners, in millimetres.
    left: f32,
    smooth: f32,
    score: f32,
}

/// One shaper, and what it would do.
#[derive(Clone, Copy, Debug)]
struct Choice {
    which: usize,
    is: Try,
}

/// Where it is.
#[derive(Clone, Debug)]
struct Search {
    which: usize,
    /// How many frequencies are still to be tried with it.
    next: usize,
    tries: Vec<Try>,
    /// The one that leaves least.
    least: Option<Try>,
    best: Option<Choice>,
    /// What each came to.
    all: Vec<Choice>,
}

/// Finds it. See the crate's documentation.
#[derive(Clone, Debug, Default)]
pub struct Finder {
    how: Option<Shaking>,
    waves: Option<Box<Waves>>,
    places: Vec<Place>,
    /// Nothing was measured at one of them.
    failed: bool,
    search: Option<Search>,
    /// The same for what evens motors out.
    evener: even::Evener,
    passed: Option<(Shaking, Option<Passed>)>,
}

/// How many frequencies there are to try.
fn tries(which: usize) -> usize {
    libm::ceilf((MOST - TRIED[which].1) / STEP) as usize
}

/// By how much a shaper rounds a corner, in millimetres, at this acceleration and with this speed
/// through a right angle.
fn smoothing(shaper: &Shaper, accel: f32, corner: f32) -> f32 {
    let half = accel * 0.5;
    let mean: f32 = shaper.impulses().map(|(at, share)| at * share).sum();
    let (mut right, mut back) = (0.0, 0.0);
    for (at, share) in shaper.impulses() {
        let late = at - mean;
        if late >= 0.0 {
            right += share * (corner + half * late) * late;
        }
        back += share * half * late * late;
    }
    (right * SQRT_2).max(back)
}

/// The most acceleration that does not round corners too much, in mm/s².
fn most_accel(shaper: &Shaper, corner: f32) -> f32 {
    let suits = |accel| smoothing(shaper, accel, corner) <= SMOOTH;
    if !suits(0.0) {
        return 0.0;
    }
    let (mut low, mut high) = (0.0, 1e6);
    for _ in 0..32 {
        let middle = 0.5 * (low + high);
        match suits(middle) {
            true => low = middle,
            false => high = middle,
        }
    }
    low
}

impl Place {
    /// What is left of the ringing at worst.
    fn left(&self, shaper: &Shaper) -> f32 {
        let last = shaper.impulses().fold(0.0, |last, (at, _)| at.max(last));
        let mut worst = 0.0_f32;
        for damping in DAMPINGS {
            let rings = sqrtf(1.0 - damping * damping);
            let mut left = 0.0;
            for (i, power) in self.power.iter().enumerate() {
                // It would count for nothing even if all of it were left.
                if *power <= self.floor {
                    continue;
                }
                let turn = 2.0 * PI * self.apart * i as f32;
                let (mut sine, mut cosine) = (0.0, 0.0);
                for (at, share) in shaper.impulses() {
                    let share = share * expf(-damping * turn * (last - at));
                    sine += share * sinf(turn * rings * at);
                    cosine += share * cosf(turn * rings * at);
                }
                let share = sqrtf(sine * sine + cosine * cosine);
                left += (share * power - self.floor).max(0.0);
            }
            worst = worst.max(left / self.all);
        }
        worst
    }
}

impl Search {
    fn new() -> Self {
        Self {
            which: 0,
            next: tries(0),
            tries: Vec::new(),
            least: None,
            best: None,
            all: Vec::new(),
        }
    }

    /// Tries one more. False once there is nothing left to try.
    fn on(&mut self, places: &[Place], how: &Shaking) -> bool {
        let (name, from) = TRIED[self.which];
        if let Some(next) = self.next.checked_sub(1) {
            self.next = next;
            let hertz = from + STEP * next as f32;
            let shaper = Shaper::named(name, None, hertz, DAMPING).unwrap_or(Shaper::NONE);
            let smooth = smoothing(&shaper, 5000.0, how.corner);
            if smooth <= how.smooth || self.least.is_none() {
                let left = places.iter().map(|place| place.left(&shaper));
                let left = left.fold(0.0, f32::max);
                let tried = Try {
                    hertz,
                    left,
                    smooth,
                    score: smooth * (left * sqrtf(left) + left * 0.2 + 0.01),
                };
                self.tries.push(tried);
                if self.least.is_none_or(|least| least.left > left) {
                    self.least = Some(tried);
                }
                return true;
            }
            // Lower ones round corners even more. Then it is the one that leaves least.
            self.choose(self.least);
        } else {
            // One that is not much worse than that, but rounds corners much less.
            let mut chosen = self.least;
            for tried in self.tries.iter().rev() {
                if let (Some(least), Some(now)) = (self.least, chosen)
                    && tried.left < least.left * 1.1 + 0.0005
                    && tried.score < now.score
                {
                    chosen = Some(*tried);
                }
            }
            self.choose(chosen);
        }
        if self.which + 1 == TRIED.len() {
            return false;
        }
        self.which += 1;
        self.next = tries(self.which);
        self.tries.clear();
        self.least = None;
        true
    }

    /// Compares what one shaper came to with the best so far.
    fn choose(&mut self, tried: Option<Try>) {
        let Some(is) = tried else { return };
        let which = self.which;
        let mut now = Choice { which, is };
        let is_better = self.best.is_none_or(|Choice { is: best, .. }| {
            is.score * 1.2 < best.score
                || is.score * 1.05 < best.score && is.smooth * 1.1 < best.smooth
        });
        if is_better {
            self.best = Some(now);
        }
        for tried in self.tries.iter().rev() {
            if let Some(best) = &mut self.best
                && tried.left < best.is.left
                && tried.smooth < best.is.smooth
            {
                now.is = *tried;
                *best = now;
            }
        }
        self.all.push(now);
    }

    /// What it came to. ZV leaves the most, so that any that leaves less is better.
    fn end(self) -> Option<Choice> {
        let best = self.best?;
        let mut others = self.all.iter().filter(|other| other.which != 0);
        let other = others.find(|other| other.is.left * 1.1 < best.is.left);
        Some(match other {
            Some(other) if best.which == 0 => *other,
            _ => best,
        })
    }
}

impl Finder {
    /// Nothing measured yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether [`Self::work`] has something to do.
    pub fn is_busy(&self) -> bool {
        self.search.is_some() || self.passed.is_some()
    }

    /// Takes what there was next.
    pub fn hear(&mut self, shaken: &Shaken) {
        if self.evens(shaken) {
            return;
        }
        match shaken {
            Shaken::Begins(how) => {
                if how.is_first {
                    self.places.clear();
                    (self.failed, self.search) = (false, None);
                }
                self.how = Some(*how);
                self.waves.get_or_insert_with(Waves::new).begin();
            }
            Shaken::Sample(sample) => {
                if let Some(waves) = &mut self.waves {
                    waves.put(*sample);
                }
            }
            Shaken::Tape(..) => {}
            Shaken::Skips => {
                if let Some(waves) = &mut self.waves {
                    waves.skip();
                }
            }
            Shaken::Ends(hertz) => {
                let place = self.place(*hertz);
                self.failed |= place.is_none();
                self.places.extend(place);
                if self.how.is_some_and(|how| how.is_last) {
                    // Room for that is only needed while something is measured.
                    self.waves = None;
                    self.search = Some(Search::new());
                }
            }
        }
    }

    /// How it shook at the place that is over now, if there is enough to say so.
    /// Whether it was about a [`Pass`](hs_cnc::Pass).
    fn evens(&mut self, shaken: &Shaken) -> bool {
        match (*shaken, self.how) {
            (Shaken::Begins(how), _) => {
                let Some((pass, tune)) = how.pass else {
                    return false;
                };
                self.how = Some(how);
                self.evener.begins(pass, tune);
                return true;
            }
            (_, Some(Shaking { pass: None, .. }) | None) | (Shaken::Tape(..), _) => return false,
            (Shaken::Sample(sample), _) => self.evener.hears(Some(sample)),
            (Shaken::Skips, _) => self.evener.hears(None),
            (Shaken::Ends(_), _) => {
                let how = self.how.take();
                self.passed = how.map(|how| (how, self.evener.ends()));
            }
        }
        true
    }

    fn place(&self, hertz: f32) -> Option<Place> {
        let (how, waves) = (self.how?, self.waves.as_ref()?);
        let apart = hertz / WINDOW as f32;
        if !(0.5..=4.0).contains(&apart) || !waves.is_enough() {
            return None;
        }
        // Klipper looks at half as much again as it was shaken at.
        let count = (1.5 * how.most).max(MOST - STEP) / apart;
        let power = waves.power().iter().take(count as usize + 1);
        if !how.finds {
            let power: Vec<f32> = power.copied().collect();
            let all: f32 = power.iter().sum();
            return (all > 0.0).then_some(Place {
                apart,
                power,
                floor: 0.0,
                all,
            });
        }
        let power: Vec<f32> = power
            .enumerate()
            .map(|(i, power)| {
                let at = apart * i as f32;
                let power = power / (at + 0.1);
                let near = 2.0 * LEAST / (at + 0.1);
                match at < 2.0 * LEAST {
                    true => power * expf(1.0 - near * near),
                    false => power,
                }
            })
            .collect();
        let floor = power.iter().fold(0.0, |most: f32, power| most.max(*power)) * LEFT;
        let all: f32 = power.iter().map(|power| (power - floor).max(0.0)).sum();
        (all > 0.0).then_some(Place {
            apart,
            power,
            floor,
            all,
        })
    }

    /// Where it rings most, at all places together.
    fn rings(&self) -> Rings {
        let mut out = [[0.0; 2]; 5];
        let Some(first) = self.places.first() else {
            return out;
        };
        // Accelerometers of several kinds have their own frequencies.
        let at = |i: usize| -> f32 {
            let hertz = first.apart * i as f32;
            let of = |place: &Place| {
                let near = hertz / place.apart + 0.5;
                place.power.get(near as usize).copied().unwrap_or(0.0)
            };
            self.places.iter().map(of).sum()
        };
        // Below that there is mostly the way that it sways.
        let from = (LEAST / first.apart) as usize + 1;
        for i in from..first.power.len().saturating_sub(1) {
            let [before, power, after] = [i - 1, i, i + 1].map(at);
            if power < before || power <= after {
                continue;
            }
            if let Some(to) = out.iter().position(|[_, other]| power > *other) {
                out[to..].rotate_right(1);
                // Between two it is where a parabola through all three has its top.
                let bend = before - 2.0 * power + after;
                let off = if bend < 0.0 {
                    0.5 * (before - after) / bend
                } else {
                    0.0
                };
                out[to] = [first.apart * (i as f32 + off), power];
            }
        }
        let most = out[0][1];
        for [_, power] in &mut out {
            *power /= most.max(f32::MIN_POSITIVE);
            // What is so little is noise.
            *power = if *power < LEFT { 0.0 } else { *power };
        }
        out
    }

    /// Goes on with it. Once that is done, says what was shaken, and what has come of it, if
    /// anything was measured.
    pub fn work(&mut self) -> Option<(Shaking, Option<Rang>)> {
        if let Some((how, passed)) = self.passed.take() {
            return Some((how, passed.map(Rang::Passed)));
        }
        let how = self.how?;
        if !how.finds {
            self.search.take()?;
            let rings = (!self.failed).then(|| Rang::Rings(self.rings()));
            self.places.clear();
            return Some((how, rings));
        }
        let search = self.search.as_mut()?;
        if !self.failed && search.on(&self.places, &how) {
            return None;
        }
        let found = self.search.take().filter(|_| !self.failed);
        let found = found.and_then(Search::end);
        self.places.clear();
        let shaped = found.and_then(|Choice { which, is }| {
            let name = TRIED[which].0;
            let shaper = Shaper::named(name, None, is.hertz, DAMPING)?;
            Some(Shaped {
                name,
                hertz: is.hertz,
                left: is.left,
                smooth: is.smooth,
                accel: most_accel(&shaper, how.corner),
            })
        });
        Some((how, shaped.map(Rang::Suits)))
    }
}
