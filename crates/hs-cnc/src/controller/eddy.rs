// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021-2026  Kevin O'Connor <kevin@koconnor.net>
//
// When a coil is listened to, and where the bed is by how fast it swings as the nozzle lets go of
// that, are as Klipper's klippy/extras/probe_eddy_current.py has them (https://www.klipper3d.org),
// rewritten in Rust.

//! A coil beside the nozzle that swings the faster the nearer it is to the metal of the bed.
//!
//! It feels the bed in three ways. The head goes down until the coil is as near as it is to be,
//! stands still, and listens. Or it stays as high as it goes across, and listens there, or while it
//! goes past (`METHOD=scan` and `rapid_scan`). Or the nozzle itself touches (`METHOD=tap`): what is
//! under the coil goes down with it from then on, so it does not get any faster.

use super::{Controller, Leveling, MOMENTS, Purpose};
use crate::profile::{Probe, Samples};
use hs_motion::{Beam, Move, Room};

/// What a board is to do with a coil.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heeds {
    /// By how much it is to swing less fast in a second for the motors to stop as the nozzle touches,
    /// in Hz, while [`Controller::arms`] is [`TAPS`](super::TAPS).
    pub taps: f32,
    /// How warm it is does not matter: `TEMPERATURE_PROBE_ENABLE ENABLE=0`.
    pub is_bare: bool,
    /// How hard the nozzle is to push a load cell for the motors to stop, how hard is too hard, both
    /// in grams, and for how long it is made out before how that stands at rest, in seconds: those
    /// that are to be other than as usual, and zero for the others.
    pub press: [f32; 3],
}

/// How the bed is to be felt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct How {
    pub samples: Samples,
    /// How fast to go down, if not as usual, mm/s.
    pub speed: Option<f32>,
    /// How high to go across, if not as usual, in millimetres.
    pub high: Option<f32>,
    pub way: Way,
}

impl How {
    /// As usual, so often.
    pub const fn usual(samples: Samples) -> Self {
        Self {
            samples,
            speed: None,
            high: None,
            way: Way::Usual,
        }
    }
}

/// What it is felt by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Way {
    /// Whatever the probe does.
    Usual,
    /// The nozzle pushes a load cell: [`Heeds::press`].
    Press([f32; 3]),
    /// The nozzle touches it, once a coil swings slower by so much for each millimetre, in Hz.
    Tap(f32),
    /// A coil listens from where it goes across, for so many milliseconds.
    Scan(f32),
    /// The same as it goes past.
    Sweep(f32),
}

/// How long it stands still before it listens, in milliseconds: Klipper's.
const STILL: f32 = 50.0;
/// How long it listens if nobody says for how long.
pub(super) const LISTENS: f32 = 100.0;
/// How long it is waited for, in milliseconds. A chip that has just been switched on takes some.
const PATIENCE: f32 = 3000.0;
/// What was heard is kept for a third of a second.
pub(super) const HEARD: usize = 128;
/// So many places are known to have been passed before it is known what was heard there.
const PASSED: usize = 8;
/// So near it has to come for it to be there, in millimetres.
const NEAR: f32 = 1.0;
/// Further away or nearer than that it has never been seen: Klipper's is 99.9.
const FAR: f32 = 99.0;
/// How long before it goes up again what is heard counts, and for how long then, in
/// milliseconds: Klipper's.
pub(super) const EASES: [f32; 2] = [10.0, 150.0];
/// How far it has to go up in that time, and how far the nozzle can have bent, in millimetres:
/// Klipper's.
const LIFTS: f64 = 0.35;
const BENDS: core::ops::RangeInclusive<f64> = 0.03..=0.25;

/// When something was heard, how fast the coil swung, and how high it was by that.
pub(super) type Heard = (u32, f32, f32);

/// What a coil was heard to do of late.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub(super) struct Listen {
    pub heard: Room<Heard>,
    count: usize,
    /// When it began to stand still.
    since: Option<u32>,
    /// Places that it has gone past: when, and how high it was.
    passed: [(u32, f32); PASSED],
    /// How many of those there have been, and are known, and how many it is on its way to or past.
    past: [usize; 3],
    /// How far it was from the next the last time.
    from: f32,
    /// What [`Told::Heard`](super::Told) says.
    pub told: [f32; 3],
}

/// So many moments are so many milliseconds.
fn ms(moments: i32) -> f32 {
    moments as f32 / MOMENTS as f32
}

impl Listen {
    /// With room for [`HEARD`].
    pub(super) fn new(heard: Room<Heard>) -> Self {
        Self {
            heard,
            count: 0,
            since: None,
            passed: [(0, 0.0); PASSED],
            past: [0; 3],
            from: f32::MAX,
            told: [0.0; 3],
        }
    }

    /// Whether it listens as it stands still.
    pub(super) fn is_on(&self) -> bool {
        self.since.is_some()
    }

    pub(super) fn begin(&mut self) {
        (self.since, self.past, self.from) = (None, [0; 3], f32::MAX);
    }

    fn hears(&mut self, when: u32, hertz: f32, height: f32) {
        self.heard[self.count % HEARD] = (when, hertz, height);
        self.count += 1;
    }

    /// The last that was heard.
    fn last(&self) -> Option<u32> {
        let last = self.count.checked_sub(1)?;
        Some(self.heard[last % HEARD].0)
    }

    /// How fast it swung on average from one moment to another, how high it was by that, and how much
    /// half of that was off by at most. Nothing yet if it is still to be heard, and nothing in it if
    /// nothing was.
    fn mean(&self, from: u32, to: u32) -> Option<Option<[f32; 3]>> {
        let last = self.last()?;
        if (last.wrapping_sub(to) as i32) < 0 {
            return None;
        }
        let all = self.heard[..self.count.min(HEARD)].iter();
        let during = move || {
            all.clone().filter(move |(when, ..)| {
                when.wrapping_sub(from) as i32 >= 0 && to.wrapping_sub(*when) as i32 >= 0
            })
        };
        let Some((_, base, _)) = during().next() else {
            return Some(None);
        };
        let count = during().count() as f32;
        let hertz: f32 = during().map(|(_, hertz, _)| hertz - base).sum();
        let height: f32 = during().map(|(.., height)| height).sum();
        let hertz = hertz / count;
        let mut off = [0.0; HEARD];
        let mut known = 0;
        for (to, (_, is, _)) in off.iter_mut().zip(during()) {
            *to = libm::fabsf(is - base - hertz);
            known += 1;
        }
        let off = &mut off[..known];
        off.sort_unstable_by(f32::total_cmp);
        let middle = (off[(known - 1) / 2] + off[known / 2]) / 2.0;
        // One that was out of sight is as good as all of them.
        let seen = during().all(|(.., height)| libm::fabsf(*height) < FAR);
        let height = if seen { height / count } else { f32::NAN };
        Some(Some([base + hertz, height, middle]))
    }
}

/// Where it bends in what was heard as the nozzle went up from where it pushed.
#[derive(Clone, Debug)]
pub(super) struct Fit {
    /// Between these it is, seen from the middle, and there it fits best so far.
    ends: [f64; 2],
    best: f64,
    off: f64,
    line: [f64; 4],
    base: f32,
}

/// What it came to: whether that was a touch, how far it was pushed down, where it let go, how fast
/// the coil swung there, by how much slower with each millimetre below that and above, and by how
/// much that changes: Klipper's `z_contact`, `freq_contact`, `depress_slope`, `slope`, `slope2`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tapped {
    /// Whether that was a touch.
    pub is_right: bool,
    /// How far down it was pushed, in millimetres.
    pub pushed: f32,
    /// Where it let go, in millimetres.
    pub at: f32,
    /// How fast the coil swung there, in Hz.
    pub hertz: f32,
    /// How much faster with each millimetre up to there, and from there on, and how that changes.
    pub slopes: [f32; 3],
}

/// Solves so many equations, or says that they do not say enough.
fn solve<const N: usize>(mut by: [[f64; N]; N], mut to: [f64; N]) -> Option<[f64; N]> {
    for i in 0..N {
        let most = (i..N).max_by(|a, b| by[*a][i].abs().total_cmp(&by[*b][i].abs()))?;
        by.swap(i, most);
        to.swap(i, most);
        if by[i][i].abs() < 1e-10 {
            return None;
        }
        for row in i + 1..N {
            let share = by[row][i] / by[i][i];
            let above = by[i];
            for (is, above) in by[row].iter_mut().zip(above) {
                *is -= share * above;
            }
            to[row] -= share * to[i];
        }
    }
    let mut out = [0.0; N];
    for i in (0..N).rev() {
        let rest: f64 = (i + 1..N).map(|k| by[i][k] * out[k]).sum();
        out[i] = (to[i] - rest) / by[i][i];
    }
    Some(out)
}

/// The best straight line up to there, and the best curve from there on, that meet there: how much is
/// off, but for what is the same for every place, and how high it is there and how steep.
fn fits(felt: &[(f32, f32)], base: f32, bend: f64) -> Option<(f64, [f64; 4])> {
    // Sums of each to the power of 0 to 4, and of those and what was heard, below and above.
    let mut low = [0.0_f64; 2];
    let mut high = [0.0_f64; 4];
    let (mut all, mut to_low, mut to_high) = (0.0_f64, 0.0_f64, [0.0_f64; 2]);
    for (z, hertz) in felt {
        let (z, hertz) = (f64::from(z - base) - bend, f64::from(*hertz));
        all += hertz;
        let square = z * z;
        if z <= 0.0 {
            low = [low[0] + z, low[1] + square];
            to_low += hertz * z;
        } else {
            high[0] += z;
            high[1] += square;
            high[2] += square * z;
            high[3] += square * square;
            to_high = [to_high[0] + hertz * z, to_high[1] + hertz * square];
        }
    }
    let count = felt.len() as f64;
    let to = [all, to_low, to_high[0], to_high[1]];
    let is = solve(
        [
            [count, low[0], high[0], high[1]],
            [low[0], low[1], 0.0, 0.0],
            [high[0], 0.0, high[1], high[2]],
            [high[1], 0.0, high[2], high[3]],
        ],
        to,
    )?;
    // It never gets steeper the further away it is.
    let is = match is[3] < 0.0 {
        false => is,
        true => {
            let [a, b, c] = solve(
                [
                    [count, low[0], high[0]],
                    [low[0], low[1], 0.0],
                    [high[0], 0.0, high[1]],
                ],
                [all, to_low, to_high[0]],
            )?;
            [a, b, c, 0.0]
        }
    };
    Some((-is.iter().zip(to).map(|(is, to)| is * to).sum::<f64>(), is))
}

impl Fit {
    pub(super) fn new(felt: &[(f32, f32)]) -> Option<Self> {
        let (first, last) = (felt.first()?.0, felt.last()?.0);
        let base = (first + last) / 2.0;
        let ends = [first, last].map(|end| f64::from(end - base));
        Some(Self {
            ends,
            best: ends[0],
            off: f64::MAX,
            line: [0.0; 4],
            base,
        })
    }

    /// Looks at one more place. To be asked again and again, as each takes a while: whether it is
    /// known now.
    pub(super) fn goes_on(&mut self, felt: &[(f32, f32)]) -> bool {
        let [low, high] = &mut self.ends;
        if *high - *low <= 0.000_05 {
            return true;
        }
        let middle = (*low + *high) / 2.0;
        let guess = match self.best < middle {
            true => (self.best + *high) / 2.0,
            false => (*low + self.best) / 2.0,
        };
        let (off, line) = fits(felt, self.base, guess).unwrap_or((f64::MAX, [0.0; 4]));
        if off < self.off {
            match guess > self.best {
                true => *low = self.best,
                false => *high = self.best,
            }
            (self.best, self.off, self.line) = (guess, off, line);
        } else if guess > self.best {
            *high = guess;
        } else {
            *low = guess;
        }
        false
    }

    /// What it came to, if the coil was to swing slower by `most` for each millimetre. `first` is what
    /// is added to how fast it swung.
    pub(super) fn is(&self, felt: &[(f32, f32)], most: f32, first: f32) -> Tapped {
        let ends = [felt.first(), felt.last()].map(|end| end.map_or(0.0, |end| end.0));
        let [low, high] = ends.map(|end| f64::from(end - self.base));
        let [hertz, below, slope, bends] = self.line;
        let pushed = self.best - low;
        let is_right = high - low >= LIFTS
            && below - slope >= f64::from(most)
            && slope < 0.0
            && bends >= 0.0
            && BENDS.contains(&pushed);
        Tapped {
            is_right,
            pushed: pushed as f32,
            at: self.base + self.best as f32,
            hertz: first + hertz as f32,
            slopes: [below, slope, bends].map(|is| is as f32),
        }
    }
}

impl<const N: usize> Controller<N> {
    /// What feels the bed this time, and how: the nozzle itself if it is to touch.
    pub(super) fn feeler_for(&self, how: &How) -> Option<Probe> {
        let probe = self.feeler()?;
        let speed = how.speed.unwrap_or(probe.speed);
        Some(match how.way {
            Way::Tap(_) => Probe {
                offset: [0.0; 2],
                height: 0.0,
                speed: how.speed.unwrap_or(5.0),
                ..probe
            },
            _ => Probe { speed, ..probe },
        })
    }

    /// What is to be known of a coil that feels the bed.
    pub fn coil(&self) -> Heeds {
        let taps = match self.leveling {
            Some(Leveling {
                how:
                    How {
                        way: Way::Tap(most),
                        speed,
                        ..
                    },
                ..
            }) => most * speed.unwrap_or(5.0),
            _ => 0.0,
        };
        let press = match self.leveling {
            Some(Leveling {
                how:
                    How {
                        way: Way::Press(press),
                        ..
                    },
                ..
            }) => press,
            _ => [self.pushes().unwrap_or(0.0), 0.0, 0.0],
        };
        Heeds {
            press,
            taps,
            is_bare: self.is_bare,
        }
    }

    /// Whether a coil is to measure now.
    pub(super) fn listens(&self) -> bool {
        self.leveling.is_some() && self.has_coil()
    }

    /// Whether the bed is felt by a coil or a load cell of which nobody has found out yet what it
    /// does.
    pub(super) fn is_blind(&self) -> bool {
        if self.profile.probe.is_some_and(|probe| !probe.is_known) {
            return true;
        }
        let eddy = self.profile.probe.and_then(|probe| probe.eddy);
        eddy.is_some_and(|eddy| !eddy.is_known)
    }

    pub(super) fn has_coil(&self) -> bool {
        self.profile.probe.is_some_and(|probe| probe.eddy.is_some())
    }

    /// A coil swung so fast so many milliseconds ago, and was so high by that.
    pub(super) fn hears(&mut self, hertz: f32, height: f32, ago: f32) {
        let ago = (ago * MOMENTS as f32) as i32 as u32;
        self.listen
            .hears(self.moments.wrapping_sub(ago), hertz, height);
    }

    /// Stands still and listens, for so many milliseconds. To be asked again and again: `None` until
    /// that is known, and then nothing if nothing was heard. Otherwise how fast the coil swings, how
    /// high it is by that, and by how much half of that was off.
    pub(super) fn still(&mut self, long: f32) -> Option<Option<[f32; 3]>> {
        let now = self.moments;
        let since = *self.listen.since.get_or_insert(now);
        let after = |ms: f32| since.wrapping_add((ms * MOMENTS as f32) as u32);
        let mean = self.listen.mean(after(STILL), after(STILL + long));
        let is_late = ms(now.wrapping_sub(since) as i32) > PATIENCE;
        let found = match mean {
            // It has only begun to measure since.
            Some(None) if !is_late => {
                self.listen.since = Some(now);
                return None;
            }
            None if !is_late => return None,
            found => found.flatten(),
        };
        self.listen.since = None;
        Some(found)
    }

    /// Goes over all places at one go, and says how high the bed was at the next. To be asked again
    /// and again: `None` until something is known, and then nothing if nothing was heard there.
    pub(super) fn sweeps(
        &mut self,
        now: &Leveling,
        probe: &Probe,
        [height, across]: [f32; 2],
        long: f32,
    ) -> Option<Option<f32>> {
        let up = self.profile.up();
        // It is heard from the first place on.
        let is_heard = self.listen.last().is_some_and(|last| {
            let ago = ms(self.moments.wrapping_sub(last) as i32);
            ago < 2.0 * STILL
        });
        let place = |controller: &Self, at: usize| {
            let Purpose::Mesh(bed) = &now.purpose else {
                return None;
            };
            // Those that are known already are behind.
            let on = at - controller.listen.past[1];
            let (_, [x, y]) = controller.grid(bed).after(now.spot, on)?;
            let mut to = controller.engine.end();
            (to[0], to[1], to[up]) = (x - probe.offset[0], y - probe.offset[1], height);
            Some(to)
        };
        let [_, known, _] = self.listen.past;
        while self.listen.past[2] < known + PASSED
            && !self.engine.is_full()
            && let Some(to) = place(self, self.listen.past[2])
        {
            let first = self.listen.past[2] == 0;
            if first && !is_heard {
                let since = *self.listen.since.get_or_insert(self.moments);
                let late = ms(self.moments.wrapping_sub(since) as i32) > PATIENCE;
                return late.then_some(None);
            }
            // Off a round bed's edge it is as its neighbour.
            if self.engine.reaches(to) {
                let _ = self.engine.push_anywhere(Move {
                    to,
                    extrude: 0.0,
                    speed: across,
                    beam: Beam::Off,
                    mark: self.engine.mark(),
                });
            }
            self.listen.past[2] += 1;
            if place(self, self.listen.past[2]).is_none() {
                self.engine.go();
            }
        }
        // Whether it has just gone past the next.
        let [past, known, _] = self.listen.past;
        if past < known + PASSED
            && let Some(to) = place(self, past)
        {
            let at = self.engine.position();
            let far = libm::hypotf(at[0] - to[0], at[1] - to[1]);
            let was = core::mem::replace(&mut self.listen.from, far);
            let there = far > was && was < NEAR || far == 0.0;
            let is_out = !self.engine.reaches(to);
            if (there || is_out) && self.listen.past[2] > past {
                let at = if is_out { f32::NAN } else { at[up] };
                self.listen.passed[past % PASSED] = (self.moments, at);
                self.listen.past[0] += 1;
                self.listen.from = f32::MAX;
            }
        }
        if known >= self.listen.past[0] {
            return None;
        }
        let (when, at) = self.listen.passed[known % PASSED];
        if at.is_nan() {
            self.listen.past[1] += 1;
            return Some(Some(at));
        }
        let half = (long / 2.0 * MOMENTS as f32) as u32;
        let heard = self
            .listen
            .mean(when.wrapping_sub(half), when.wrapping_add(half));
        let heard = match heard {
            None if ms(self.moments.wrapping_sub(when) as i32) < PATIENCE => return None,
            heard => heard.flatten(),
        };
        self.listen.past[1] += 1;
        Some(
            heard
                .map(|[_, height, _]| at - height)
                .filter(|at| at.is_finite()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec;
    use std::vec::Vec;

    /// What a coil does while the nozzle goes up from `down` below the bed at 5 mm/s, which it does
    /// from 10 ms on.
    fn felt(down: f32, noise: f32) -> Vec<(f32, f32)> {
        let mut seed = 5_u32;
        (0..64)
            .map(|i| {
                let t = (i as f32 / 400.0 - 0.01).max(0.0);
                let z = 7.0 - down + 5.0 * t;
                let over = (z - 7.0).max(0.0);
                let swings = 60_000.0 * libm::expf(-over / 1.2) - 60_000.0;
                // The bed goes with it, all but a little.
                let pushed = -8000.0 * (z - 7.0).min(0.0);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let off = noise * ((seed >> 16 & 0x7fff) as f32 / 16_384.0 - 1.0);
                (z, swings + pushed + off)
            })
            .collect()
    }

    #[test]
    fn where_the_nozzle_lets_go_shows() {
        for (down, noise, within) in [(0.05, 0.0, 0.004), (0.12, 5.0, 0.005), (0.2, 20.0, 0.01)] {
            let felt = felt(down, noise);
            let mut fit = Fit::new(&felt).unwrap();
            let mut times = 0;
            while !fit.goes_on(&felt) {
                times += 1;
            }
            assert!(times < 40, "{times}");
            let is = fit.is(&felt, 5000.0, 3e6);
            assert!(is.is_right, "{is:?}");
            assert!((is.at - 7.0).abs() < within, "{is:?}");
            assert!((is.pushed - down).abs() < within, "{is:?}");
            assert!((is.slopes[0] + 8000.0).abs() < 1500.0, "{is:?}");
            // It was too steep for that.
            assert!(!fit.is(&felt, 60_000.0, 3e6).is_right);
        }
        // It never touched.
        let felt: Vec<_> = felt(-0.3, 5.0);
        let mut fit = Fit::new(&felt).unwrap();
        while !fit.goes_on(&felt) {}
        assert!(!fit.is(&felt, 5000.0, 3e6).is_right);
    }

    #[test]
    fn it_fits_as_with_klipper() {
        // What `TapBestFit` of its probe_eddy_current.py makes of the same.
        for (down, noise, klipper) in [
            (
                0.12,
                5.0,
                [6.998_610_4, 13.927, -7981.916, -48_950.65, 16_170.83],
            ),
            (
                0.2,
                20.0,
                [6.999_094_4, 13.908, -7986.268, -49_247.106, 16_820.24],
            ),
        ] {
            let felt = felt(down, noise);
            let mut fit = Fit::new(&felt).unwrap();
            while !fit.goes_on(&felt) {}
            let is = fit.is(&felt, 5000.0, 0.0);
            let [below, slope, bends] = is.slopes;
            let is = [is.at, is.hertz, below, slope, bends];
            for ((is, klipper), within) in
                is.iter().zip(klipper).zip([0.000_05, 1.0, 3.0, 20.0, 20.0])
            {
                assert!((is - klipper).abs() < within, "{is}, not {klipper}");
            }
        }
    }

    #[test]
    fn what_was_heard_counts_from_when_to_when() {
        let mut listen = Listen::new(vec![Heard::default(); HEARD].into());
        assert_eq!(listen.mean(0, 10), None);
        for i in 0..300_u32 {
            listen.hears(i * 10, 3e6 + (i % 2) as f32 * 4.0, i as f32 * 0.01);
        }
        let [hertz, height, off] = listen.mean(2500, 2699).unwrap().unwrap();
        assert_eq!((hertz, off), (3_000_002.0, 2.0));
        assert!((height - 2.595).abs() < 0.001);
        assert_eq!(listen.mean(2900, 3100), None);
        assert_eq!(listen.mean(2981, 2985), Some(None));
    }
}
