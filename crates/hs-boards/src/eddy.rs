// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2026  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2024  Eric Callahan <arksine.code@gmail.com>
//
// What an LDC1612 is told, how high it is by the frequency that it measures, and what becomes of
// that as it gets warmer are as Klipper's klippy/extras/ldc1612.py, probe_eddy_current.py,
// trigger_analog.py and temperature_probe.py have them (https://www.klipper3d.org), rewritten in
// Rust.

//! A coil that is the nearer to the metal of the bed the faster it swings.
//!
//! An LDC1612 on a board counts that. How high the coil is by how fast it swings was found out
//! once, for every so many hundredths of a millimetre.

use crate::scale::Filter;
use crate::wiring::{Pair, Pin};
use alloc::vec::Vec;

/// How often it measures in a second: Klipper's.
pub(crate) const HERTZ: f32 = 400.0;
/// How long the coil is left to settle before it is measured, in seconds.
const SETTLES: f32 = 0.005;
/// The most that the chip counts to.
pub(crate) const MOST: i32 = 0x03ff_ffff;
/// How high it is if it is further away than it was ever seen, or nearer.
const FAR: f32 = 99.9;
/// The registers that say who it is, and what they say.
const WHO: [(u8, u16); 2] = [(0x7e, 0x5449), (0x7f, 0x3055)];

/// One of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Eddy {
    /// How it is spoken to.
    pub pair: Pair,
    /// The pin by which it says that it has measured, if there is one.
    pub ready: Option<Pin>,
    /// How fast it is clocked, and the fastest that the coil swings, in Hz.
    pub clock: f32,
    /// See [`Self::clock`].
    pub fastest: f32,
    /// How hard it drives the coil: 0 to 31.
    pub current: u8,
    /// How high it is for how fast it swings, the slowest first: Hz and millimetres.
    pub curve: Vec<(f64, f64)>,
    /// How low the head goes until it stops, in millimetres.
    pub low: f32,
    /// What becomes of all that as it gets warmer.
    pub drift: Option<Drift>,
}

/// How fast it swings at some heights, by how warm it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Drift {
    /// The sensor that says so: one of [`SENSORS`](hs_cnc::SENSORS).
    pub sensor: u8,
    /// How warm it was as [`Eddy::curve`] was found out, °C.
    pub warm: f64,
    /// The lowest first, each as `a + b t + c t²`.
    at: Vec<[f64; 3]>,
    /// The slowest that it swings by those. Below that nobody knows.
    least: f64,
}

fn is([a, b, c]: [f64; 3], warm: f64) -> f64 {
    a + b * warm + c * warm * warm
}

impl Drift {
    /// With what it was found to do from the lowest height on, each as `a + b t + c t²`.
    pub fn new(sensor: u8, warm: f64, at: Vec<[f64; 3]>) -> Self {
        let least = at.last().map_or(f64::MAX, |last| {
            let all = (0..=120).map(|warm| is(*last, f64::from(warm)));
            all.fold(f64::MAX, f64::min)
        });
        Self {
            sensor,
            warm,
            at,
            least,
        }
    }

    /// How fast it would swing if it were as warm as `to` and not as `from`.
    fn turned(&self, hertz: f64, from: f64, to: f64) -> f64 {
        if hertz < self.least {
            return hertz;
        }
        let mut nearer: Option<[f64; 3]> = None;
        for here in &self.at {
            let slow = is(*here, from);
            if hertz >= slow {
                let Some(nearer) = nearer else {
                    return hertz + is(*here, to) - slow;
                };
                let share = ((hertz - slow) / (is(nearer, from) - slow)).clamp(0.0, 1.0);
                return (1.0 - share) * is(*here, to) + share * is(nearer, to);
            }
            nearer = Some(*here);
        }
        hertz
    }
}

/// Where a line through both is at `x`.
fn between([a, b]: [(f64, f64); 2], x: f64) -> f64 {
    a.1 + (x - a.0) * (b.1 - a.1) / (b.0 - a.0)
}

impl Eddy {
    /// By how much its clock is divided before it counts, so that the coil is slow enough.
    fn slower(&self) -> f32 {
        libm::ceilf(4.0 * self.fastest / self.clock).max(1.0)
    }

    /// How fast the coil swings for each that the chip counts, in Hz.
    pub fn per_count(&self) -> f64 {
        f64::from(self.clock) * f64::from(self.slower()) / f64::from(1 << 28)
    }

    /// What it is asked first, one after the other, and what it has to say: the register.
    pub(crate) fn who(at: usize) -> Option<(u8, u16)> {
        WHO.get(at).copied()
    }

    /// What it is told then.
    pub(crate) fn tells(&self, at: usize) -> Option<[u8; 3]> {
        let whole = |x: f32| (x + 0.5) as u16;
        let (register, to) = *[
            (0x08, whole(self.clock / (16.0 * HERTZ))),
            (0x0c, 0),
            (0x10, whole(SETTLES * self.clock / 16.0)),
            (0x14, (self.slower() as u16) << 12 | 1),
            (0x19, 0x1f << 11 | 1),
            // One coil, and what is faster than 10 MHz is no signal.
            (0x1b, 0x0208 | 5),
            (0x1a, 1 | 1 << 12 | 1 << 10 | 1 << 9),
            (0x1e, u16::from(self.current) << 11),
        ]
        .get(at)?;
        let [high, low] = to.to_be_bytes();
        Some([register, high, low])
    }

    /// How high it is if it swings so fast and is so warm.
    pub(crate) fn height(&self, hertz: f64, warm: Option<f32>) -> f32 {
        let hertz = match (&self.drift, warm) {
            (Some(drift), Some(warm)) => drift.turned(hertz, warm.into(), drift.warm),
            _ => hertz,
        };
        let at = self.curve.partition_point(|(known, _)| *known <= hertz);
        match at {
            0 => FAR,
            _ if at >= self.curve.len() => -FAR,
            _ => between([self.curve[at - 1], self.curve[at]], hertz) as f32,
        }
    }

    /// What it counts to where the head is to stop. `None` if it was never seen there.
    pub(crate) fn stops(&self, warm: Option<f32>) -> Option<i32> {
        let low = f64::from(self.low);
        // The nearer the faster, so this goes the other way round.
        let at = self.curve.partition_point(|(_, height)| *height > low);
        if at == 0 || at >= self.curve.len() {
            return None;
        }
        let turned = [at - 1, at].map(|i| (self.curve[i].1, self.curve[i].0));
        let hertz = between(turned, low);
        let hertz = match (&self.drift, warm) {
            (Some(drift), Some(warm)) => drift.turned(hertz, drift.warm, warm.into()),
            _ => hertz,
        };
        Some((hertz / self.per_count() + 0.5) as i32)
    }
}

/// What makes of how fast it swings by how much that changes from one time to the next, without
/// what trembles: Klipper's fourth-order Butterworth at 25 Hz, and then the difference.
pub(crate) const FILTER: [[f64; 5]; 3] = [
    [
        0.000_933_498_612_954_844_2,
        0.001_866_997_225_909_688_3,
        0.000_933_498_612_954_844_2,
        -1.365_117_237_239_297_5,
        0.477_592_250_072_517_1,
    ],
    [
        1.0,
        2.0,
        1.0,
        -1.611_727_096_457_434_8,
        0.744_520_838_205_434_4,
    ],
    [1.0, -1.0, 0.0, 0.0, 0.0],
];
/// Bits behind the point of those: as many as fit the largest of them.
pub(crate) const FILTER_BITS: u32 = 29;

/// The same as the board has it.
pub(crate) fn filter() -> Filter {
    let parts = FILTER.map(|part| part.map(|by| fixed(by, FILTER_BITS)));
    Filter {
        parts: parts.into(),
        bits: FILTER_BITS,
    }
}

/// So many whole ones and parts, with so many bits behind the point.
pub(crate) fn fixed(value: f64, bits: u32) -> i32 {
    libm::round(value * libm::pow(2.0, bits.into())) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn eddy() -> Eddy {
        let hertz = |z: f64| 3_000_000.0 + 80_000.0 * libm::exp(-z / 1.2);
        Eddy {
            pair: Pair {
                soft: None,
                bus: None,
                speed: 400_000,
                address: 0x2a,
            },
            ready: None,
            clock: 12e6,
            fastest: 5e6,
            current: 15,
            curve: (0..=100)
                .rev()
                .map(|i| (hertz(f64::from(i) * 0.04), f64::from(i) * 0.04))
                .collect(),
            low: 0.5,
            drift: None,
        }
    }

    #[test]
    fn how_high_it_is_shows_by_how_fast_it_swings() {
        let mut eddy = eddy();
        let hertz = |z: f64| 3_000_000.0 + 80_000.0 * libm::exp(-z / 1.2);
        for z in [0.05, 0.5, 1.234, 3.9] {
            assert!((f64::from(eddy.height(hertz(z), None)) - z).abs() < 0.000_3);
        }
        assert_eq!(eddy.height(hertz(4.1), None), 99.9);
        assert_eq!(eddy.height(hertz(-0.1), None), -99.9);
        let stops = eddy.stops(None).unwrap();
        assert!((f64::from(stops) * eddy.per_count() - hertz(0.5)).abs() < 10.0);
        // The registers as Klipper has them for a clock of 12 MHz.
        assert_eq!(eddy.tells(0), Some([0x08, 0x07, 0x53]));
        assert_eq!(eddy.tells(2), Some([0x10, 0x0e, 0xa6]));
        assert_eq!(eddy.tells(3), Some([0x14, 0x20, 0x01]));
        assert_eq!(eddy.tells(7), Some([0x1e, 0x78, 0x00]));
        // Warm, it swings slower by 100 Hz for each °C, wherever it is.
        let at = (0..9).map(|i| [hertz(0.05 + 0.5 * f64::from(i)) + 3000.0, -100.0, 0.0]);
        eddy.drift = Some(Drift::new(2, 30.0, at.collect()));
        let height = eddy.height(hertz(1.0) - 2000.0, Some(50.0));
        assert!((height - 1.0).abs() < 0.001, "{height}");
        let warm = eddy.stops(Some(50.0)).unwrap();
        let slower = f64::from(stops - warm) * eddy.per_count();
        assert!((slower - 2000.0).abs() < 1.0, "{slower}");
        assert!((eddy.height(hertz(1.0), Some(30.0)) - 1.0).abs() < 0.001);
    }

    #[test]
    fn the_filter_fits() {
        let most = FILTER.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        let by = |bits: u32| most * libm::pow(2.0, bits.into());
        assert!(by(FILTER_BITS) < f64::from(i32::MAX) && by(FILTER_BITS + 1) > f64::from(i32::MAX));
    }
}
