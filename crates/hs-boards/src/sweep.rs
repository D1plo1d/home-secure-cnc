// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// How the place of a nozzle is made out of what a coil says is as Prusa-Firmware-Buddy 9.2.0 has it
// (lib/Marlin/Marlin/src/feature/contactless_offset/contactless_offset.cpp,
// https://github.com/prusa3d/Prusa-Firmware-Buddy). That the middle one is taken of shifts that are equally good is
// hyiger's (https://github.com/hyiger/coreone-indx-klipper, klippy/extras/tool_offset_sweep.py). Rewritten in Rust.

//! Where a nozzle is over a coil that it goes across, there and back at one speed, and there and back at another.
//!
//! What the coil says each time is about the same on both sides of where the nozzle is right over it. So there is a
//! moment for each of the four. The coil is late, nobody knows by how much. But that puts the four moments at
//! different places, and there is one lateness with which they are the same place.

use alloc::vec;
use alloc::vec::Vec;
use libm::{floorf, sqrtf, tanf};

/// How the head goes: millimetres, seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// How far.
    pub long: f32,
    /// How fast there and back at first, and then.
    pub speeds: [f32; 2],
    /// How soon it is as fast.
    pub accel: f32,
    /// How long it stands before, in between and after.
    pub rest: f32,
}

/// Fewer samples say nothing.
const LEAST: usize = 100;
/// So many samples more to each side keep the ends of the filters out.
const EDGE: usize = 10;
/// Faster changes are noise, Hz.
const SMOOTH: f32 = 50.0;
/// Of so many samples one is made to find out roughly where it is the same on both sides, and where the four are.
const ROUGHLY: usize = 8;
const COARSE: usize = 4;
/// The four are no further than this from where they should be, in seconds, and it is no later.
const OFF: f32 = 0.5;
/// Half of the way from what is spread evenly to all of it in the four.
const ENOUGH: f32 = 0.5;
/// Only so much around the middle counts in the end: what is flat on both sides pulls it away.
const MIDDLE: f32 = 0.5;
/// How finely the lateness is looked for, in seconds, and how far apart the four may be for that, in millimetres.
const STEP: f32 = 0.0001;
const APART: f32 = 0.1;
/// A nozzle that goes slower is nowhere, mm/s.
const SLOW: f32 = 1.0;
const NONE: f32 = 1e-10;

impl Sweep {
    /// How long one of the four takes.
    fn takes(&self, speed: f32) -> f32 {
        let gains = speed * speed / self.accel;
        match gains >= self.long {
            true => 2.0 * sqrtf(self.long / self.accel),
            false => 2.0 * speed / self.accel + (self.long - gains) / speed,
        }
    }

    /// When each begins, and how long it takes.
    fn four(&self) -> [(f32, f32); 4] {
        let [slow, fast] = self.speeds.map(|speed| self.takes(speed));
        let rest = self.rest;
        let from = 2.0 * (rest + slow) + rest;
        [
            (rest, slow),
            (2.0 * rest + slow, slow),
            (from, fast),
            (from + rest + fast, fast),
        ]
    }

    /// How long all of it takes.
    pub fn all(&self) -> f32 {
        let [.., (from, takes)] = self.four();
        from + takes + self.rest
    }

    /// Where it is then, from where it began, and how fast it goes.
    fn at(&self, when: f32) -> (f32, f32) {
        let mut at = (0.0, 0.0);
        for (i, (from, takes)) in self.four().into_iter().enumerate() {
            let t = when - from;
            if t <= 0.0 {
                break;
            }
            let gains = (self.speeds[i / 2] / self.accel).min(0.5 * takes);
            let speed = self.accel * gains;
            let half = 0.5 * speed * gains;
            let (gone, goes) = match () {
                () if t >= takes => (self.long, 0.0),
                () if t < gains => (0.5 * self.accel * t * t, self.accel * t),
                () if t < takes - gains => (half + speed * (t - gains), speed),
                () => {
                    let left = takes - t;
                    (
                        self.long - 0.5 * self.accel * left * left,
                        self.accel * left,
                    )
                }
            };
            at = match i % 2 {
                0 => (gone, goes),
                _ => (self.long - gone, goes),
            };
        }
        at
    }
}

/// Where the coil is from where the head began, in millimetres, and how sure that is, from 0 to 1. `samples` are what it
/// said, each `every` seconds, and the first of them `late` seconds after the head began to stand there.
pub fn find(samples: &[i32], every: f32, late: f32, sweep: &Sweep) -> Option<(f32, f32)> {
    let makes_sense = samples.len() >= LEAST && every > 0.0 && sweep.long > 0.0;
    if !makes_sense || sweep.accel <= 0.0 || sweep.speeds.iter().any(|speed| *speed <= 0.0) {
        return None;
    }
    // Less than all of it, or a single precision loses what matters.
    let base = samples[0];
    let all: Vec<f32> = samples.iter().map(|it| (it - base) as f32).collect();
    let peaks = pieces(&all, every, late, sweep).map(|[from, to]| match from < to {
        true => middle(&all, from, to, every),
        false => from as f32 * every,
    });
    Some(place(peaks, sweep))
}

/// From which sample to which each of the four is.
fn pieces(all: &[f32], every: f32, late: f32, sweep: &Sweep) -> [[usize; 2]; 4] {
    let n = all.len();
    let four = sweep.four();
    if let Some(shift) = shift(all, every, sweep) {
        let peaks = four.map(|(from, takes)| ((from + 0.5 * takes) / every) as i32 + shift);
        let bound = |i: usize| ((peaks[i] + peaks[i + 1]) / 2).clamp(0, n as i32) as usize;
        let bounds = [EDGE.min(n), bound(0), bound(1), bound(2), n - EDGE];
        return [0, 1, 2, 3].map(|i| [bounds[i], bounds[i + 1]]);
    }
    let mut out = four.map(|(from, takes)| {
        [from - late, from + takes - late].map(|at| ((at / every).max(0.0) as usize).min(n))
    });
    out[0][0] = out[0][0].max(EDGE);
    out[3][1] = out[3][1].min(n - EDGE);
    out
}

/// By how many samples the four are later than they should be, if it can be seen where they are.
fn shift(all: &[f32], every: f32, sweep: &Sweep) -> Option<i32> {
    let mut energy = fewer(&medians(all), COARSE);
    straighten(&mut energy);
    let every = every * COARSE as f32;
    let count = energy.len() as i32;
    let mut sums = vec![0.0f32; energy.len() + 1];
    for (i, it) in energy.iter().enumerate() {
        sums[i + 1] = sums[i] + it * it;
    }
    let round = |seconds: f32| (seconds / every + 0.5) as i32;
    let four = sweep
        .four()
        .map(|(from, takes)| (round(from + 0.5 * takes), round(0.5 * takes).max(1)));
    let most = round(OFF);
    let scores: Vec<f32> = (-most..=most)
        .map(|k| {
            let of = |(at, half): &(i32, i32)| {
                let from = (at + k - half).clamp(0, count) as usize;
                let to = (at + k + half).clamp(0, count) as usize;
                if to > from {
                    sums[to] - sums[from]
                } else {
                    0.0
                }
            };
            four.iter().map(of).sum()
        })
        .collect();
    let best = scores.iter().copied().fold(0.0, f32::max);
    let share = four.iter().map(|(_, half)| 2 * half).sum::<i32>() as f32 / count as f32;
    let even = sums[energy.len()] * share;
    if even <= NONE || best < even * (1.0 + ENOUGH * (1.0 / share - 1.0)) {
        return None;
    }
    // All with which the four are in their pieces are equally good.
    let is_good = |it: &f32| *it >= best * 0.999;
    let first = scores.iter().position(|it| *it == best)?;
    let from = first
        - scores[..first]
            .iter()
            .rev()
            .take_while(|it| is_good(it))
            .count();
    let to = first
        + scores[first + 1..]
            .iter()
            .take_while(|it| is_good(it))
            .count();
    let k = ((from + to) / 2) as i32 - most;
    // At the end it is likely further away.
    (k.abs() < most - 1).then_some(k * COARSE as i32)
}

/// When it is the same on both sides, in seconds from the first sample.
fn middle(all: &[f32], from: usize, to: usize, every: f32) -> f32 {
    let half = (from as f32 + 0.5 * (to - from) as f32) * every;
    let (low, high) = (from.saturating_sub(EDGE), (to + EDGE).min(all.len()));
    if to - from < 10 {
        return half;
    }
    // One of five delays. The same backwards does the opposite.
    let forth = medians(&all[low..high]);
    let mut back: Vec<f32> = all[low..high].iter().rev().copied().collect();
    back = medians(&back);
    let mut it: Vec<f32> = forth
        .iter()
        .zip(back.iter().rev())
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    if !level(&mut it) {
        return half;
    }
    smooth(&mut it, every);
    straighten(&mut it);
    let it = &it[from - low..to - low];
    let mut rises: Vec<f32> = it.windows(2).map(|two| two[1] - two[0]).collect();
    level(&mut rises);

    let n = it.len();
    let most = (n / 2).min((OFF / every) as usize) as i32;
    let (few, few_rises) = (fewer(it, ROUGHLY), fewer(&rises, ROUGHLY));
    let rough = most / ROUGHLY as i32;
    let near = Same::of(&few, &few_rises).best(-rough, rough) * ROUGHLY as i32;
    let by = 2 * ROUGHLY as i32;
    let whole = Same::of(it, &rises);
    let best = whole.best((near - by).max(-most), (near + by).min(most));
    // Again with only what is around that.
    let kept = ((n as f32 * MIDDLE + 0.5) as usize).clamp(4, n);
    let axis = 0.5 * (n as f32 - 1.0 - best as f32);
    let start = floorf(axis - 0.5 * (kept as f32 - 1.0) + 0.5).max(0.0) as usize;
    let start = start.min(n - kept);
    let part = Same::of(
        &it[start..start + kept],
        &rises[start..(start + kept).min(rises.len())],
    );
    let most = (kept / 2) as i32;
    let lag = part.finely(part.best((-5).max(-most), 5.min(most)), most);
    let lag = (n as i32 - 2 * start as i32 - kept as i32) as f32 + lag;
    let at = (0.5 * (n as f32 - 1.0 - lag)).clamp(0.0, n as f32 - 1.0);
    (from as f32 + at) * every
}

/// How much something is like itself the other way round: what it is, and how it rises, which then falls.
struct Same<'a> {
    is: &'a [f32],
    rises: &'a [f32],
}

impl<'a> Same<'a> {
    fn of(is: &'a [f32], rises: &'a [f32]) -> Self {
        Self { is, rises }
    }

    /// The same, with the one way round moved by that. What is looked for is in the last digits: a flat top.
    fn by(all: &[f32], lag: i32) -> f64 {
        let n = all.len() as i32;
        let (low, high) = ((-lag).max(0), (n - 1 - lag).min(n - 1));
        (low..=high)
            .map(|i| f64::from(all[i as usize]) * f64::from(all[(n - 1 - lag - i) as usize]))
            .sum()
    }

    /// Both together for all of these, each as a share of the most of it.
    fn scores(&self, from: i32, to: i32) -> Vec<f64> {
        let of = |all: &[f32], sign: f64| -> Vec<f64> {
            let all: Vec<f64> = (from..=to).map(|lag| sign * Self::by(all, lag)).collect();
            let most = all.iter().fold(0.0f64, |most, it| most.max(it.abs()));
            let by = if most > 1e-10 { 1.0 / most } else { 0.0 };
            all.iter().map(|it| it * by).collect()
        };
        let (is, rises) = (of(self.is, 1.0), of(self.rises, -1.0));
        is.iter().zip(rises).map(|(a, b)| a + b).collect()
    }

    fn best(&self, from: i32, to: i32) -> i32 {
        let mut best = (from, f64::NEG_INFINITY);
        for (lag, score) in (from..=to).zip(self.scores(from, to)) {
            if score > best.1 {
                best = (lag, score);
            }
        }
        best.0
    }

    /// Between the samples.
    fn finely(&self, best: i32, most: i32) -> f32 {
        if best - 1 < -most || best + 1 > most {
            return best as f32;
        }
        let around = self.scores(best - 1, best + 1);
        let bends = around[0] - 2.0 * around[1] + around[2];
        match bends > -1e-10 {
            true => best as f32,
            false => best as f32 + ((around[0] - around[2]) / (2.0 * bends)) as f32,
        }
    }
}

/// The place that all four moments are the most alike for, and how much they are.
fn place(peaks: [f32; 4], sweep: &Sweep) -> (f32, f32) {
    let all = sweep.all();
    let off = OFF.max(0.1 * all);
    let low = peaks.iter().fold(-off, |low, at| low.max(at - all));
    let high = peaks.iter().fold(off, |high, at| high.min(*at));
    let (low, high) = if high > low { (low, high) } else { (-off, off) };
    // The slower the better it is known.
    let weights = [0, 0, 1, 1].map(|i: usize| 1.0 / sweep.speeds[i]);
    let sum: f32 = weights.iter().sum();
    let mut best = (0.0, f32::INFINITY);
    for step in (low / STEP) as i32..=(high / STEP) as i32 {
        let late = step as f32 * STEP;
        let places = peaks.map(|at| sweep.at(at - late));
        if places.iter().any(|(_, speed)| *speed < SLOW) {
            continue;
        }
        let of = |f: &dyn Fn(f32) -> f32| {
            let all = places.iter().zip(weights);
            all.map(|((at, _), weight)| weight * f(*at)).sum::<f32>() / sum
        };
        let mean = of(&|at| at);
        let strays = of(&|at| (at - mean) * (at - mean));
        if strays < best.1 {
            best = (mean, strays);
        }
    }
    let (at, strays) = best;
    (at, (1.0 - sqrtf(strays / 4.0) / APART).max(0.0))
}

/// The middle one of five in a row; the first five as they are.
fn medians(all: &[f32]) -> Vec<f32> {
    let of = |i: usize| {
        if i < 5 {
            return all[i];
        }
        let mut five = [0, 1, 2, 3, 4].map(|k| all[i - k]);
        five.sort_unstable_by(f32::total_cmp);
        five[2]
    };
    (0..all.len()).map(of).collect()
}

fn fewer(all: &[f32], by: usize) -> Vec<f32> {
    let of = |some: &[f32]| some.iter().sum::<f32>() / by as f32;
    all.chunks_exact(by).map(of).collect()
}

/// Around nothing, and by one. `false` if it is always the same.
fn level(all: &mut [f32]) -> bool {
    let n = all.len().max(1) as f32;
    let mean = all.iter().sum::<f32>() / n;
    let strays = all.iter().map(|it| (it - mean) * (it - mean)).sum::<f32>();
    let by = sqrtf(strays / n);
    if by < NONE {
        return false;
    }
    all.iter_mut().for_each(|it| *it = (*it - mean) / by);
    true
}

/// Takes away how it rises from one end to the other.
fn straighten(all: &mut [f32]) {
    let n = all.len() as f32;
    let middle = 0.5 * (n - 1.0);
    let mean = all.iter().sum::<f32>() / n.max(1.0);
    let (mut up, mut wide) = (0.0, 0.0);
    for (i, it) in all.iter().enumerate() {
        let x = i as f32 - middle;
        up += x * (it - mean);
        wide += x * x;
    }
    let slope = if wide > NONE { up / wide } else { 0.0 };
    for (i, it) in all.iter_mut().enumerate() {
        *it -= mean + slope * (i as f32 - middle);
    }
}

/// Takes out what is faster than [`SMOOTH`], forth and back, so that nothing is later for it.
fn smooth(all: &mut [f32], every: f32) {
    let c = tanf(core::f32::consts::PI * (SMOOTH * every).min(0.45));
    let root = core::f32::consts::SQRT_2 * c;
    let a0 = 1.0 + root + c * c;
    let b = c * c / a0;
    let [a1, a2] = [2.0 * (c * c - 1.0) / a0, (1.0 - root + c * c) / a0];
    let n = all.len();
    let pad = (10 * (1.0 / (core::f32::consts::TAU * SMOOTH * every)) as usize).min(n - 1);
    let (first, last) = (2.0 * all[0], 2.0 * all[n - 1]);
    let mut long: Vec<f32> = (1..=pad).rev().map(|i| first - all[i]).collect();
    long.extend_from_slice(all);
    long.extend((1..=pad).map(|i| last - all[n - 1 - i]));
    for _ in 0..2 {
        let (mut one, mut two) = (0.0, 0.0);
        for it in &mut long {
            let out = b * *it + one;
            one = 2.0 * b * *it - a1 * out + two;
            two = b * *it - a2 * out;
            *it = out;
        }
        long.reverse();
    }
    all.copy_from_slice(&long[pad..pad + n]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    const X: Sweep = Sweep {
        long: 6.0,
        speeds: [20.0, 30.0],
        accel: 2000.0,
        rest: 0.35,
    };

    /// What a coil at that place says, so much too late, with some noise.
    fn says(sweep: &Sweep, at: f32, late: f32, every: f32, begins: f32, noise: f32) -> Vec<i32> {
        let mut seed = 7u32;
        let count = ((sweep.all() + 0.15 - begins) / every) as usize;
        (0..count)
            .map(|i| {
                let when = begins + i as f32 * every - late;
                let from = sweep.at(when.clamp(0.0, sweep.all())).0 - at;
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let random = (seed >> 16) as f32 / 32768.0 - 1.0;
                let near = 1.0 / (1.0 + from * from / 2.0);
                40_000_000 + (120_000.0 * near + noise * random) as i32
            })
            .collect()
    }

    #[test]
    fn it_goes_there_and_back() {
        let (at, speed) = X.at(0.2);
        assert_eq!((at, speed), (0.0, 0.0));
        let four = X.four();
        for (i, (from, takes)) in four.into_iter().enumerate() {
            let (at, speed) = X.at(from + 0.5 * takes);
            assert!((at - 3.0).abs() < 1e-3 && (speed - X.speeds[i / 2]).abs() < 1e-3);
        }
        assert!(X.at(X.all()).0.abs() < 1e-4);
    }

    #[test]
    fn it_finds_a_nozzle() {
        let y = Sweep { long: 12.0, ..X };
        for sweep in [X, y] {
            for by in [-0.9, -0.33, 0.0, 0.41, 0.8] {
                for (late, begins) in [(0.0, 0.0), (0.03, 0.05), (0.12, -0.05)] {
                    let at = 0.5 * sweep.long + by;
                    let all = says(&sweep, at, late, 0.0013, begins, 200.0);
                    let (found, sure) = find(&all, 0.0013, begins, &sweep).unwrap();
                    let what = format!("{at} {late} {begins}: {found} {sure}");
                    // Away from the middle this is as good as Prusa's way gets with one that is as wide.
                    assert!((found - at).abs() < 0.04 && sure > 0.9, "{what}");
                }
            }
        }
    }

    #[test]
    fn where_there_is_none_it_is_not_sure() {
        let mut sure = 0;
        for i in 0..20 {
            let all = says(&X, 90.0 + i as f32, 0.0, 0.0013, 0.0, 300.0);
            let (_, is) = find(&all, 0.0013, 0.0, &X).unwrap();
            sure += usize::from(is > 0.9);
        }
        assert!(sure <= 2, "{sure}");
        assert_eq!(find(&[1; 40], 0.0013, 0.0, &X), None);
        let (_, is) = find(&[5; 900], 0.0013, 0.0, &X).unwrap();
        assert!((0.0..=1.0).contains(&is));
    }
}
