// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2023-2026  Prusa Research a.s. (www.prusa3d.com)
//
// How it is found out what evens a motor out follows Prusa-Firmware-Buddy's
// lib/Marlin/Marlin/src/feature/phase_stepping/calibration.cpp: which waves matter, at which speed it is listened to them, and that
// first where a wave begins and then how much of it there is becomes another while the head goes along. The arithmetic is another one:
// every sample counts, and not only those where the least was heard.

//! What evens a motor out: from what an accelerometer has heard while the head went along its belt again and again, as
//! [`Pass`] has it.
//!
//! A motor that is a little ahead and a little behind so many times in each round of its magnets shakes the head as many times
//! a round. If its current is ahead by as much where it is behind, that is gone. So for each way it goes and each of these waves
//! there are two numbers to find.

use alloc::vec::Vec;
use core::f32::consts::{PI, TAU};
use hs_cnc::{Evens, LISTENS, MOST_EVEN, Pass, Passed, Tune};
use libm::{atan2f, cosf, sinf, sqrtf};

/// Those that are looked for: Prusa's `enabled_harmonics`. The one that comes twice in a round is by far the most with motors
/// of 400 steps.
const LOOKED: [u8; 2] = [2, 4];
/// So many speeds are tried until one is twice another. The second wave shakes as often at the one as the fourth does at the other.
const FINE: u32 = 7;
/// No more than this share of how often an accelerometer listens can be told from something slower.
const HEARD: f32 = 0.42;
/// It is measured a little slower than where it shakes most: `peak_speed_shift`.
const BESIDE: f32 = 0.9;
/// How long it listens for the ways that change something: `fine_movement_duration`.
const LONG: f32 = 2.0;
/// Where a wave begins goes round so many times meanwhile.
const TURNS: f32 = 2.0;
/// How much is tried first, in 1024ths of a round, and how often as much again at most as was tried before.
const FIRST: f32 = 4.0;
const FAR: f32 = 2.5;
const TRIES: u8 = 4;
/// At most so much is tried: `max_magnitude`, a share of a round.
const MOST: f32 = 0.4 / TAU * 1024.0;
/// A piece that is looked at together: so many rounds, `analysis_window_periods`.
const ROUNDS: f32 = 10.0;
/// It has to become less by so much to be worth anything.
const WORTH: f32 = 0.95;
/// How often the same way is gone again if something that was heard got lost.
const AGAIN: u8 = 3;

/// What is being found out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// How it shakes at each speed, both ways.
    Speeds(u16),
    /// How it shakes at the right one if nothing is done.
    Bare(u8),
    /// Where the wave begins, for so many times.
    From(u8, u8),
    /// How much of it there is.
    Much(u8),
}

/// See the module's documentation.
#[derive(Clone, Debug, Default)]
pub struct Evener {
    now: Option<Now>,
    samples: Vec<[i16; 3]>,
    lost: bool,
    again: u8,
}

#[derive(Clone, Debug)]
struct Now {
    pass: Pass,
    tune: Tune,
    step: Step,
    /// How much of the waves there was at each speed.
    speeds: Vec<[f32; LOOKED.len()]>,
    /// How often it shakes where it does so most.
    hertz: f32,
    /// Which wave it is about.
    which: usize,
    evens: Evens,
    left: [f32; 2],
    /// For each way: how much it shakes with nothing, how that goes with where the wave begins, and with how much of it there is.
    bare: [f32; 2],
    turns: [[f32; 2]; 2],
    bows: [Bow; 2],
    from: [f32; 2],
    much: [f32; 2],
}

/// The parabola that is nearest to all.
#[derive(Clone, Copy, Debug, Default)]
struct Bow {
    x: [f64; 5],
    y: [f64; 3],
}

impl Bow {
    fn add(&mut self, x: f32, y: f32) {
        let (x, y) = (f64::from(x), f64::from(y));
        let mut power = 1.0;
        for i in 0..5 {
            self.x[i] += power;
            if i < 3 {
                self.y[i] += power * y;
            }
            power *= x;
        }
    }

    /// What it is made of: how high it is at zero, how steep there, and how bent.
    fn is(&self) -> Option<[f64; 3]> {
        let [a, b, c, d, e] = self.x;
        let of = |m: [[f64; 3]; 3]| {
            m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
                - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
        };
        let all = [[a, b, c], [b, c, d], [c, d, e]];
        let whole = of(all);
        if libm::fabs(whole) < 1e-9 {
            return None;
        }
        Some(core::array::from_fn(|k| {
            let mut one = all;
            for (row, y) in one.iter_mut().zip(self.y) {
                row[k] = y;
            }
            of(one) / whole
        }))
    }
}

/// How much of a wave there is in these samples that comes so often in each, along all three axes together. The square of it.
fn strength(samples: &[[i16; 3]], often: f32) -> f32 {
    let count = samples.len();
    if count < 8 {
        return 0.0;
    }
    let mean: [f32; 3] = core::array::from_fn(|i| {
        samples.iter().map(|it| f32::from(it[i])).sum::<f32>() / count as f32
    });
    // Both go round as they are multiplied: a little slower than one after the other, but nearly nothing to reckon.
    let turn = |angle: f32| [cosf(angle), sinf(angle)];
    let times = |[a, b]: [f32; 2], [c, d]: [f32; 2]| [a * c - b * d, a * d + b * c];
    let (by, slow) = (turn(TAU * often), turn(TAU / count as f32));
    let (mut at, mut fade) = ([1.0, 0.0], turn(PI / count as f32));
    let mut sums = [[0.0_f32; 2]; 3];
    for sample in samples {
        let share = 1.0 - fade[0];
        for (sum, (is, mean)) in sums.iter_mut().zip(sample.iter().zip(mean)) {
            let is = (f32::from(*is) - mean) * share;
            sum[0] += is * at[0];
            sum[1] += is * at[1];
        }
        (at, fade) = (times(at, by), times(fade, slow));
    }
    let all: f32 = sums.iter().flatten().map(|sum| sum * sum).sum();
    4.0 * all / (count * count) as f32
}

impl Now {
    fn new(pass: Pass, tune: Tune) -> Self {
        Self {
            pass,
            tune,
            step: Step::Speeds(0),
            speeds: Vec::new(),
            hertz: 0.0,
            which: 0,
            evens: Evens::default(),
            left: [0.0; 2],
            bare: [0.0; 2],
            turns: [[0.0; 2]; 2],
            bows: [Bow::default(); 2],
            from: [0.0; 2],
            much: [FIRST; 2],
        }
    }

    fn wave(&self) -> u8 {
        LOOKED[self.which]
    }

    /// More of this wave would have a motor go backwards.
    fn most(&self) -> f32 {
        MOST.min(MOST_EVEN / f32::from(self.wave()))
    }

    fn speed(&self, i: u16) -> f32 {
        self.tune.speeds[0] * libm::exp2f(f32::from(i) / FINE as f32)
    }

    /// Goes through pieces of what was heard: how far the pass was in the middle of each, and how much of its wave there was.
    fn pieces(&self, samples: &[[i16; 3]], mut each: impl FnMut(f32, f32)) {
        let hertz = samples.len() as f32 / self.pass.seconds;
        let rounds = self.pass.speed / self.tune.round;
        let often = f32::from(self.wave()) * rounds / hertz;
        let long = ((ROUNDS * hertz / rounds) as usize).clamp(32, samples.len().max(32));
        let mut at = 0;
        while at + long <= samples.len() {
            let middle = (at + long / 2) as f32 / samples.len() as f32;
            each(middle, strength(&samples[at..at + long], often));
            at += long / 2;
        }
    }

    /// Makes something of a pass. Says what comes next.
    fn takes(&mut self, samples: &[[i16; 3]]) -> Passed {
        let way = usize::from(self.pass.back);
        match self.step {
            Step::Speeds(k) => {
                let hertz = samples.len() as f32 / self.pass.seconds;
                let speed = self.pass.speed;
                let often = |wave: u8| f32::from(wave) * speed / self.tune.round / hertz;
                let is = LOOKED.map(|wave| match often(wave) < HEARD {
                    // As much of it is no surprise the faster it goes.
                    true => strength(samples, often(wave)) / speed,
                    false => 0.0,
                });
                if way == 0 {
                    self.speeds.push(is);
                } else if let Some(last) = self.speeds.last_mut() {
                    for (last, is) in last.iter_mut().zip(is) {
                        *last += is;
                    }
                }
                // Both ways, and then the next.
                let next = k + 1;
                if self.speed(next / 2) <= 1.001 * self.tune.speeds[1] {
                    self.step = Step::Speeds(next);
                } else {
                    let Some(hertz) = self.loudest() else {
                        return Passed::Useless;
                    };
                    self.hertz = hertz;
                    self.step = Step::Bare(0);
                }
            }
            Step::Bare(k) => {
                let (mut all, mut count) = (0.0, 0);
                self.pieces(samples, |_, is| (all, count) = (all + is, count + 1));
                self.bare[way] = all / count.max(1) as f32;
                self.turns = [[0.0; 2]; 2];
                self.step = match k {
                    0 => Step::Bare(1),
                    _ => Step::From(0, 0),
                };
            }
            Step::From(times, k) => {
                self.turns_with(samples, way);
                self.step = Step::From(times, k + 1);
                if k == 3 {
                    self.begins(times);
                }
            }
            Step::Much(k) => {
                let (from, to) = (self.pass.from[0], self.pass.to[0]);
                let mut bow = self.bows[way];
                // The board only knows whole ones, and leaves off what is over.
                self.pieces(samples, |at, is| {
                    bow.add(from + libm::truncf((to - from) * at), is);
                });
                self.bows[way] = bow;
                self.step = Step::Much(k + 1);
                if k == 3 {
                    self.settles();
                    self.which += 1;
                    if self.which == LOOKED.len() {
                        return self.ends();
                    }
                    (self.step, self.much) = (Step::Bare(0), [FIRST; 2]);
                }
            }
        }
        self.pass = self.next();
        Passed::Next(self.pass)
    }

    /// How often it shakes where all of the waves are loud: what the head is on rings there, whichever wave it is that has it do so.
    fn loudest(&self) -> Option<f32> {
        let count = self.speeds.len();
        let most: [f32; LOOKED.len()] = core::array::from_fn(|w| {
            let all = self.speeds.iter().map(|all| all[w]);
            all.fold(0.0, f32::max)
        });
        let last = f32::from(LOOKED[LOOKED.len() - 1]);
        // From the fastest wave at the slowest speed on.
        let share = |i: usize| -> Option<f32> {
            let mut sum = 0.0;
            for (w, wave) in LOOKED.iter().enumerate() {
                let slower = libm::log2f(last / f32::from(*wave)) * FINE as f32;
                let at = i + libm::roundf(slower) as usize;
                let is = self.speeds.get(at).filter(|_| most[w] > 0.0)?[w];
                if is == 0.0 {
                    return None;
                }
                sum += is / most[w];
            }
            Some(sum)
        };
        let all = (0..count).filter_map(|i| Some((i, share(i)?)));
        let (at, _) = all.fold(None, |best: Option<(usize, f32)>, one| match best {
            Some(best) if best.1 >= one.1 => Some(best),
            _ => Some(one),
        })?;
        Some(last * self.speed(at as u16) / self.tune.round)
    }

    /// Where the wave begins went round once and again: how much there was goes up and down with that once a turn.
    fn turns_with(&mut self, samples: &[[i16; 3]], way: usize) {
        let (from, to) = (self.pass.from[1], self.pass.to[1]);
        let (mut sums, mut all, mut count) = ([0.0_f32; 2], 0.0, 0);
        let mut both = [0.0_f32; 2];
        self.pieces(samples, |at, is| {
            let angle = (from + (to - from) * at) * TAU / 1024.0;
            let turn = [cosf(angle), sinf(angle)];
            for i in 0..2 {
                sums[i] += is * turn[i];
                both[i] += turn[i];
            }
            (all, count) = (all + is, count + 1);
        });
        let count = count.max(1) as f32;
        let mean = all / count;
        for i in 0..2 {
            // One with that and one against it, so that it is no matter if the time is a little off. So it is half of each.
            self.turns[way][i] += (sums[i] - mean * both[i]) / count;
        }
    }

    /// Where it has to begin, and about how much there has to be of it. Tries once more if that is far from what was tried.
    fn begins(&mut self, times: u8) {
        let most = self.most();
        let mut again = times == 0;
        for way in 0..2 {
            let [c, s] = self.turns[way];
            let goes = sqrtf(c * c + s * s);
            // It is least on the other side from where it is most.
            // That is from nothing to a whole round.
            self.from[way] = ((atan2f(s, c) + PI) * 1024.0 / TAU).min(1023.0);
            // Both together are `a² + b² + 2ab cos`, of which `a` is there anyway, and `b` goes with how much was tried.
            let right = self.much[way] * 2.0 * self.bare[way] / goes.max(f32::MIN_POSITIVE);
            let next = right.clamp(1.5, (FAR * self.much[way]).min(most));
            again |= next > 1.5 * self.much[way] || next < self.much[way] / 1.5;
            self.much[way] = next;
        }
        self.turns = [[0.0; 2]; 2];
        self.bows = [Bow::default(); 2];
        self.step = match again && times + 1 < TRIES {
            true => Step::From(times + 1, 0),
            false => Step::Much(0),
        };
    }

    /// How much there has to be.
    fn settles(&mut self) {
        let wave = usize::from(self.wave());
        for way in 0..2 {
            let most = (2.0 * self.much[way]).max(4.0);
            let found = self.bows[way]
                .is()
                .filter(|[_, by, bend]| *bend > 0.0 && *by < 0.0);
            let (much, left) = match found {
                Some([high, by, bend]) if high > 0.0 => {
                    let much = libm::round(-by / (2.0 * bend)).clamp(0.0, most.into());
                    let left = (high + by * much + bend * much * much) / high;
                    (much as f32, sqrtf(left.max(0.0) as f32))
                }
                _ => (0.0, 1.0),
            };
            let is_worth_it = left < WORTH && much > 0.0;
            self.evens[way][wave - 1] = match is_worth_it {
                true => [much.min(self.most()), self.from[way]],
                false => [0.0; 2],
            };
            self.left[way] += if is_worth_it { left } else { 1.0 } / LOOKED.len() as f32;
        }
    }

    fn ends(&self) -> Passed {
        match self.left.iter().all(|left| *left >= WORTH) {
            true => Passed::Useless,
            false => Passed::Evens(self.evens, self.left),
        }
    }

    /// The next pass.
    fn next(&self) -> Pass {
        let no = self.pass.no.wrapping_add(1);
        if let Step::Speeds(k) = self.step {
            return Pass {
                no,
                back: k % 2 != 0,
                speed: self.speed(k / 2),
                seconds: LISTENS,
                ..self.pass
            };
        }
        let speed = BESIDE * self.hertz * self.tune.round / f32::from(self.wave());
        let k = match self.step {
            Step::Bare(k) | Step::From(_, k) | Step::Much(k) => k,
            Step::Speeds(_) => 0,
        };
        let way = usize::from(k % 2);
        let much = self.much[way];
        let ends = match self.step {
            // A whole number of rounds: then all of it counts alike.
            Step::From(..) => [[much, 0.0], [much, TURNS * 1024.0]],
            Step::Much(_) => {
                let from = libm::roundf(self.from[way]);
                // One more than that, or the last has no time at all.
                let most = libm::floorf(MOST_EVEN / f32::from(self.wave()));
                let to = libm::ceilf(2.0 * much).clamp(4.0, most) + 1.0;
                [[0.0, from], [to, from]]
            }
            _ => [[0.0; 2]; 2],
        };
        // Up, and down again.
        let [from, to] = if k < 2 { ends } else { [ends[1], ends[0]] };
        Pass {
            no,
            motor: self.pass.motor,
            back: way != 0,
            speed,
            seconds: if matches!(self.step, Step::Bare(_)) {
                1.0
            } else {
                LONG
            },
            evens: self.evens,
            wave: if matches!(self.step, Step::Bare(_)) {
                0
            } else {
                self.wave()
            },
            from,
            to,
        }
    }
}

impl Evener {
    /// A pass begins.
    pub fn begins(&mut self, pass: Pass, tune: Tune) {
        if pass.no == 0
            || self
                .now
                .as_ref()
                .is_none_or(|now| now.pass.motor != pass.motor)
        {
            (self.now, self.again) = (Some(Now::new(pass, tune)), 0);
        }
        self.samples.clear();
        self.lost = false;
    }

    /// Something was heard, or got lost.
    pub fn hears(&mut self, sample: Option<[i16; 3]>) {
        match sample {
            Some(sample) if self.samples.len() < 40_000 => self.samples.push(sample),
            _ => self.lost = true,
        }
    }

    /// It is over. Says what comes next, or nothing if nobody has said anything.
    pub fn ends(&mut self) -> Option<Passed> {
        let now = self.now.as_mut()?;
        if self.lost || self.samples.len() < 64 {
            self.again += 1;
            if self.again > AGAIN {
                self.now = None;
                return None;
            }
            // The same once more. It has another number, as another one is gone.
            now.pass.no = now.pass.no.wrapping_add(1);
            return Some(Passed::Next(now.pass));
        }
        self.again = 0;
        let next = now.takes(&self.samples);
        if !matches!(next, Passed::Next(_)) {
            self.now = None;
            self.samples = Vec::new();
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests;
