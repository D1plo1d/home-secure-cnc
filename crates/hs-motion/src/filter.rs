// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::SAMPLE_HZ;
use crate::shaper::{IMPULSES, Shaper};
use libm::roundf;

/// Samples kept of each axis: 102 ms.
const KEPT: usize = 1024;
/// Longest half of the extruder's smoothing window, in samples.
const HALF_WINDOW: usize = 256;

/// The last positions of an axis, by their low 32 bits. Only differences
/// between them are used, and no axis goes 2 m in 100 ms.
#[derive(Clone, Debug)]
struct Past<const N: usize> {
    ring: [i32; N],
    at: usize,
}

impl<const N: usize> Past<N> {
    const fn new() -> Self {
        Self {
            ring: [0; N],
            at: 0,
        }
    }

    fn fill(&mut self, position: i64) {
        self.ring = [position as i32; N];
    }

    fn push(&mut self, position: i64) {
        self.at = (self.at + 1) % N;
        self.ring[self.at] = position as i32;
    }

    /// The position `ago` samples back.
    fn ago(&self, ago: usize) -> i32 {
        self.ring[(self.at + N - ago) % N]
    }
}

/// Input shaping of one axis, with a delay that keeps the axes in step.
#[derive(Clone, Debug)]
pub(crate) struct Shaped {
    past: Past<KEPT>,
    /// How many samples ago, and what share in 2^-30.
    taps: [(usize, i32); IMPULSES],
}

impl Shaped {
    /// `lag` is how late the axis should run on average, in samples.
    /// `None` if the shaper takes longer than the samples kept.
    pub(crate) fn new(shaper: &Shaper, lag: usize) -> Option<Self> {
        let early = lag as f32 - shaper.lag();
        let mut taps = [(0, 0); IMPULSES];
        let mut rest = 1 << 30;
        // The first impulse takes what rounding leaves, so that the shares add
        // up to exactly one and an axis at rest is exactly where it should be.
        for i in (0..IMPULSES).rev() {
            let (delay, share) = shaper.impulses[i];
            let samples = roundf(early + delay * SAMPLE_HZ as f32);
            if !(samples >= 0.0 && samples < KEPT as f32) {
                return None;
            }
            let share = if i == 0 {
                rest
            } else {
                roundf(share * (1 << 30) as f32) as i32
            };
            rest -= share;
            taps[i] = (samples as usize, share);
        }
        Some(Self {
            past: Past::new(),
            taps,
        })
    }

    pub(crate) fn reset(&mut self, position: i64) {
        self.past.fill(position);
    }

    pub(crate) fn next(&mut self, position: i64) -> i64 {
        self.past.push(position);
        let now = position as i32;
        let mut sum = 0i64;
        for (ago, share) in self.taps {
            let behind = self.past.ago(ago).wrapping_sub(now);
            sum = sum.wrapping_add(i64::from(behind) * i64::from(share));
        }
        position.wrapping_add((sum + (1 << 29)) >> 30)
    }
}

/// The extruder's smoothing: a weighted average over a window, heaviest in the
/// middle. Pressure advance asks for sudden jumps; this spreads them out.
///
/// The triangle is made of two plain running averages one after the other, so
/// that a sample costs the same however long the window is. The sums are whole
/// numbers, so they never drift.
#[derive(Clone, Debug)]
pub(crate) struct Smoothed {
    past: Past<KEPT>,
    delay: usize,
    half: usize,
    first: i64,
    middle: Past<HALF_WINDOW>,
    second: i64,
}

impl Smoothed {
    /// Samples a window of `seconds` makes the extruder late by.
    pub(crate) fn lag(seconds: f32) -> usize {
        Self::half(seconds) - 1
    }

    fn half(seconds: f32) -> usize {
        (roundf(0.5 * seconds * SAMPLE_HZ as f32) as usize).max(1)
    }

    /// `None` if the window or the lag is longer than the samples kept.
    pub(crate) fn new(seconds: f32, lag: usize) -> Option<Self> {
        let half = Self::half(seconds);
        let delay = lag.checked_sub(half - 1)?;
        (half < HALF_WINDOW && delay + half < KEPT).then(|| Self {
            past: Past::new(),
            delay,
            half,
            first: 0,
            middle: Past::new(),
            second: 0,
        })
    }

    /// The same with another window, at rest: say where it is afterwards.
    pub(crate) fn set_window(&mut self, seconds: f32) {
        let half = Self::half(seconds).min(self.delay + self.half);
        // It stays as late as it was.
        self.delay = self.delay + self.half - half;
        self.half = half;
    }

    pub(crate) fn reset(&mut self, position: i64) {
        self.past.fill(position);
        self.middle.fill(position);
        self.first = position.wrapping_mul(self.half as i64);
        self.second = self.first;
    }

    pub(crate) fn next(&mut self, position: i64) -> i64 {
        let half = self.half as i64;
        let average = |sum: i64| (sum + half / 2).div_euclid(half);

        self.past.push(position);
        let change = self
            .past
            .ago(self.delay)
            .wrapping_sub(self.past.ago(self.delay + self.half));
        self.first = self.first.wrapping_add(i64::from(change));
        let middle = average(self.first);

        self.middle.push(middle);
        let change = self.middle.ago(0).wrapping_sub(self.middle.ago(self.half));
        self.second = self.second.wrapping_add(i64::from(change));
        average(self.second)
    }
}
