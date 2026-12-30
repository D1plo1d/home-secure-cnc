// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2026  Dmitry Butyugin <dmbutyugin@google.com>
//
// The impulses of the shapers that let a little ringing through (EI and those with humps)
// are Klipper's, from klippy/extras/shaper_defs.py (https://www.klipper3d.org), rewritten in
// Rust.

use crate::SAMPLE_HZ;
use core::f32::consts::{PI, SQRT_2};
use libm::{expf, sqrtf};

/// How many impulses a shaper may have.
pub(crate) const IMPULSES: usize = 5;

/// How much of the ringing the shapers that let some through do.
const LETS: f32 = 0.05;

/// An input shaper: it makes a move in two to five overlapping parts, timed
/// so that the ringing one part starts is cancelled by the next.
///
/// These are the ones that Klipper has, with its names. Each
/// needs the frequency the machine rings at along the axis, in hertz, and how
/// quickly it dies down (damping ratio, about 0.1 for a printer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaper {
    /// Delay in seconds, and share of the move; shares add up to one. Those that are not
    /// there have none.
    pub(crate) impulses: [(f32, f32); IMPULSES],
}

impl Shaper {
    /// The names that [`Self::named`] knows, and how much damping Klipper lets each be told
    /// of at most.
    pub const NAMES: [(&'static str, f32); 6] = [
        ("zv", 0.99),
        ("mzv", 0.99),
        ("zvd", 0.99),
        ("ei", 0.4),
        ("2hump_ei", 0.3),
        ("3hump_ei", 0.2),
    ];

    /// No shaping.
    pub const NONE: Self = Self {
        impulses: [(0.0, 1.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
    };

    /// The one with this name in Klipper's settings, and what stands behind that in brackets: how much of the ringing
    /// `ei` lets through, or how many parts `mzv` has, and how many periods those take.
    pub fn named(name: &str, tells: Option<[f32; 2]>, hertz: f32, damping: f32) -> Option<Self> {
        if let Some(tells) = tells {
            return match name {
                "ei" => Some(Self::ei_that_lets(tells[0], hertz, damping)),
                "mzv" => Self::many(tells, hertz, damping),
                _ => None,
            };
        }
        Some(match name {
            "zv" => Self::zv(hertz, damping),
            "mzv" => Self::mzv(hertz, damping),
            "zvd" => Self::zvd(hertz, damping),
            "ei" => Self::ei(hertz, damping),
            "2hump_ei" => Self::two_humps(hertz, damping),
            "3hump_ei" => Self::three_humps(hertz, damping),
            _ => return None,
        })
    }

    /// Two parts, half a period apart. The quickest that is easy on the motors;
    /// the frequency has to be known well.
    pub fn zv(hertz: f32, damping: f32) -> Self {
        Self::spaced(hertz, damping, 0.5, [1.0, 1.0, 0.0])
    }

    /// Three parts, three eighths of a period apart. Forgives a little error in
    /// the frequency, for three quarters of a period: a good default.
    pub fn mzv(hertz: f32, damping: f32) -> Self {
        // Turned by 135° each, 1, √2 and 1 add up to nothing.
        Self::spaced(hertz, damping, 0.375, [1.0, SQRT_2, 1.0])
    }

    /// So many parts, over so many periods, that leave nothing of the ringing at the frequency given and at some above
    /// it. `None` for more than there is room for, or if there are none that do.
    fn many([parts, periods]: [f32; 2], hertz: f32, damping: f32) -> Option<Self> {
        let count = parts as usize;
        let (n, t) = (f64::from(parts), f64::from(periods));
        let fits = (3..=IMPULSES).contains(&count) && n == count as f64;
        if !fits || !(t > 0.0 && n > 2.0 * t + 1.0 + 1e-7) {
            return None;
        }
        // The shares of a machine that rings on for ever: the least squares of more equations than there are shares.
        let tau = t * (n - 2.0) / (n - 2.0 * t - 1.0);
        let mut sums = [[0.0_f64; IMPULSES + 1]; IMPULSES];
        let mut add = |row: &dyn Fn(f64) -> f64, is: f64| {
            for (i, sums) in sums.iter_mut().enumerate() {
                for (j, sum) in sums.iter_mut().enumerate().take(IMPULSES) {
                    *sum += row(i as f64) * row(j as f64);
                }
                sums[IMPULSES] += row(i as f64) * is;
            }
        };
        add(&|_| 1.0, 1.0);
        for i in 0..count - 1 {
            let by = 2.0 * core::f64::consts::PI * (1.0 + i as f64 / tau) * t / (n - 1.0);
            add(&|j| libm::cos(by * j), 0.0);
            add(&|j| libm::sin(by * j), 0.0);
        }
        for i in 0..count {
            let best = (i..count).max_by(|a, b| {
                let [a, b] = [a, b].map(|at| libm::fabs(sums[*at][i]));
                a.total_cmp(&b)
            })?;
            sums.swap(i, best);
            let own = sums[i];
            if libm::fabs(own[i]) < 1e-10 {
                return None;
            }
            for (j, other) in sums.iter_mut().enumerate().take(count) {
                let by = other[i] / own[i];
                for (to, of) in other.iter_mut().zip(own).filter(|_| j != i) {
                    *to -= by * of;
                }
            }
        }
        let (hertz, damping) = sensible(hertz, damping);
        let slowed = sqrtf(1.0 - damping * damping);
        let left = expf(-2.0 * PI * periods * damping / ((parts - 1.0) * slowed));
        let (mut impulses, mut lasts) = (Self::NONE.impulses, 1.0);
        for i in 0..count {
            let share = (sums[i][IMPULSES] / sums[i][i]) as f32;
            if share < -0.00001 {
                return None;
            }
            let after = i as f32 * periods / (parts - 1.0) / (hertz * slowed);
            impulses[i] = (after, share.max(0.0) * lasts);
            lasts *= left;
        }
        let sum: f32 = impulses.iter().map(|(_, share)| share).sum();
        impulses.iter_mut().for_each(|(_, share)| *share /= sum);
        Some(Self { impulses })
    }

    /// Three parts, half a period apart: ZV twice.
    pub fn zvd(hertz: f32, damping: f32) -> Self {
        Self::spaced(hertz, damping, 0.5, [1.0, 2.0, 1.0])
    }

    /// Three parts, half a period apart. Lets 5% of the ringing through at the
    /// frequency given, to let little more through some way either side.
    pub fn ei(hertz: f32, damping: f32) -> Self {
        Self::ei_that_lets(LETS, hertz, damping)
    }

    fn ei_that_lets(lets: f32, hertz: f32, damping: f32) -> Self {
        let (hertz, damping) = sensible(hertz, damping);
        let period = 1.0 / (hertz * sqrtf(1.0 - damping * damping));
        let (v, d) = (lets, damping);
        let first =
            (0.24968 + 0.24961 * v) + ((0.80008 + 1.23328 * v) + (0.49599 + 3.17316 * v) * d) * d;
        let last =
            (0.25149 + 0.21474 * v) + ((-0.83249 + 1.41498 * v) + (0.85181 - 4.90094 * v) * d) * d;
        let middle = 0.4999
            + (((0.46159 + 8.57843 * v) * v)
                + (((4.26169 - 108.644 * v) * v) + ((1.75601 + 336.989 * v) * v) * d) * d)
                * d;
        let mut impulses = Self::NONE.impulses;
        impulses[0] = (0.0, first);
        impulses[1] = (middle * period, 1.0 - first - last);
        impulses[2] = (period, last);
        Self { impulses }
    }

    /// Four parts over a period and a half, for frequencies that are not known well.
    pub fn two_humps(hertz: f32, damping: f32) -> Self {
        Self::fitted(
            hertz,
            damping,
            &[
                ([0.0; 4], [0.16054, 0.76699, 2.26560, -1.22750]),
                (
                    [0.49890, 0.16270, -0.54262, 6.16180],
                    [0.33911, 0.45081, -2.58080, 1.73650],
                ),
                (
                    [0.99748, 0.18382, -1.58270, 8.17120],
                    [0.34089, -0.61533, -0.68765, 0.42261],
                ),
                (
                    [1.49920, -0.09297, -0.28338, 1.85710],
                    [0.15997, -0.60246, 1.00280, -0.93145],
                ),
            ],
        )
    }

    /// Five parts over two periods, for frequencies that are hardly known.
    pub fn three_humps(hertz: f32, damping: f32) -> Self {
        Self::fitted(
            hertz,
            damping,
            &[
                ([0.0; 4], [0.11275, 0.76632, 3.29160, -1.44380]),
                (
                    [0.49974, 0.23834, 0.44559, 12.4720],
                    [0.23698, 0.61164, -2.57850, 4.85220],
                ),
                (
                    [0.99849, 0.29808, -2.36460, 23.3990],
                    [0.30008, -0.19062, -2.14560, 0.13744],
                ),
                (
                    [1.49870, 0.10306, -2.01390, 17.0320],
                    [0.23775, -0.73297, 0.46885, -2.08650],
                ),
                (
                    [1.99960, -0.28231, 0.61536, 5.40450],
                    [0.11244, -0.45439, 0.96382, -1.46000],
                ),
            ],
        )
    }

    /// Delays, in periods, and shares, each as a cubic of the damping.
    fn fitted(hertz: f32, damping: f32, parts: &[([f32; 4], [f32; 4])]) -> Self {
        let (hertz, damping) = sensible(hertz, damping);
        let cubic = |by: &[f32; 4]| by.iter().rev().fold(0.0, |sum, by| sum * damping + by);
        let sum: f32 = parts.iter().map(|(_, share)| cubic(share)).sum();
        let mut impulses = Self::NONE.impulses;
        for (impulse, (delay, share)) in impulses.iter_mut().zip(parts) {
            *impulse = (cubic(delay) / hertz, cubic(share) / sum);
        }
        Self { impulses }
    }

    fn spaced(hertz: f32, damping: f32, periods: f32, parts: [f32; 3]) -> Self {
        let (hertz, damping) = sensible(hertz, damping);
        let slowed = sqrtf(1.0 - damping * damping);
        let spacing = periods / (hertz * slowed);
        // What is left of the ringing by the next part.
        let left = expf(-2.0 * PI * periods * damping / slowed);
        let parts = [parts[0], parts[1] * left, parts[2] * left * left];
        let sum: f32 = parts.iter().sum();
        let mut impulses = Self::NONE.impulses;
        for (i, part) in parts
            .into_iter()
            .enumerate()
            .filter(|(_, part)| *part > 0.0)
        {
            impulses[i] = (i as f32 * spacing, part / sum);
        }
        Self { impulses }
    }

    /// The parts that it makes a move in: how many seconds after the first each is, and its share.
    pub fn impulses(&self) -> impl Iterator<Item = (f32, f32)> {
        self.impulses.into_iter().filter(|(_, share)| *share > 0.0)
    }

    /// How late the shaped motion runs on average, in samples.
    pub(crate) fn lag(&self) -> f32 {
        self.impulses
            .iter()
            .map(|(delay, share)| delay * share)
            .sum::<f32>()
            * SAMPLE_HZ as f32
    }
}

fn sensible(hertz: f32, damping: f32) -> (f32, f32) {
    (hertz.clamp(5.0, 1000.0), damping.clamp(0.0, 0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Klipper's own code has for 48 Hz and a damping of 0.13: milliseconds and shares.
    #[test]
    fn says_more_in_brackets() {
        // What Klipper's `init_shaper` makes of these, at 60 Hz.
        type Known<'a> = (&'a str, [f32; 2], &'a [(f32, f32)]);
        let known: [Known<'_>; 3] = [
            (
                "mzv",
                [5.0, 1.4],
                &[
                    (0.0, 0.12212),
                    (5.8627, 0.30131),
                    (11.7254, 0.33248),
                    (17.5882, 0.19366),
                    (23.4509, 0.05045),
                ],
            ),
            (
                "mzv",
                [4.0, 1.1],
                &[
                    (0.0, 0.20722),
                    (6.1419, 0.38439),
                    (12.2838, 0.30494),
                    (18.4257, 0.10346),
                ],
            ),
            (
                "ei",
                [0.02, 0.0],
                &[(0.0, 0.34274), (8.4047, 0.47436), (16.7506, 0.1829)],
            ),
        ];
        for (name, tells, wanted) in known {
            let shaper = Shaper::named(name, Some(tells), 60.0, 0.1).unwrap();
            assert_eq!(shaper.impulses().count(), wanted.len());
            for ((after, share), (ms, by)) in shaper.impulses().zip(wanted) {
                assert!((after * 1000.0 - ms).abs() < 0.001, "{after} {ms}");
                assert!((share - by).abs() < 0.0001, "{share} {by}");
            }
        }
        for no in [[2.0, 0.4], [4.0, 1.6], [3.5, 0.7], [6.0, 1.0]] {
            assert_eq!(Shaper::named("mzv", Some(no), 60.0, 0.1), None, "{no:?}");
        }
    }

    #[test]
    fn impulses_are_klippers() {
        let all: [(&str, &[(f32, f32)]); 6] = [
            ("zv", &[(0.0000, 0.60154), (10.5058, 0.39846)]),
            (
                "mzv",
                &[(0.0000, 0.38798), (7.8794, 0.40286), (15.7587, 0.20916)],
            ),
            (
                "zvd",
                &[(0.0000, 0.36186), (10.5058, 0.47938), (21.0116, 0.15877)],
            ),
            (
                "ei",
                &[(0.0000, 0.38525), (10.6475, 0.44129), (21.0116, 0.17345)],
            ),
            (
                "2hump_ei",
                &[
                    (0.0000, 0.29569),
                    (10.9254, 0.35773),
                    (21.0954, 0.25008),
                    (30.9668, 0.09650),
                ],
            ),
            (
                "3hump_ei",
                &[
                    (0.0000, 0.26483),
                    (11.7845, 0.28358),
                    (21.8476, 0.23934),
                    (31.5725, 0.14580),
                    (41.3578, 0.06645),
                ],
            ),
        ];
        for (name, should) in all {
            let shaper = Shaper::named(name, None, 48.0, 0.13).unwrap();
            for (i, (delay, share)) in shaper.impulses.into_iter().enumerate() {
                let (d, s) = should.get(i).copied().unwrap_or((0.0, 0.0));
                assert!((delay * 1000.0 - d).abs() < 1e-3, "{name} {i}: {delay}");
                assert!((share - s).abs() < 2e-5, "{name} {i}: {share}");
            }
        }
        assert_eq!(Shaper::named("mzv(n=4)", None, 48.0, 0.1), None);
    }
}
