// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2024  Dmitry Butyugin <dmbutyugin@google.com>

//! How much of each frequency there is in what comes, by Welch's method: windows that overlap by
//! half, as Klipper has them for an accelerometer that measures 3200 times a second.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::f32::consts::PI;
use libm::{cosf, sinf, sqrtf};

/// Samples in one, and how many are new in the next.
pub const WINDOW: usize = 2048;
const HALF: usize = WINDOW / 2;
/// How much each direction counts for one step of it: an ADXL345 is not the same along its Z.
const SCALES: [f32; 3] = [0.003_774, 0.003_774, 0.003_906];

/// What there has been so far.
#[derive(Clone, Debug)]
pub struct Waves {
    /// The last samples, as they came.
    samples: Vec<[i16; 3]>,
    /// How much each counts: Kaiser's window, the first half of it.
    shape: Vec<f32>,
    /// Cosine and sine of each part of half a turn.
    turns: Vec<[f32; 2]>,
    /// Room for working it out.
    room: Vec<[f32; 2]>,
    /// The sum of all windows, up to half the frequency of the samples.
    power: Vec<f32>,
    count: u32,
}

/// Bessel's function I0.
fn bessel(x: f32) -> f32 {
    let quarter = x * x / 4.0;
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..30 {
        term *= quarter / (k * k) as f32;
        sum += term;
    }
    sum
}

impl Waves {
    pub fn new() -> Box<Self> {
        let shape = |i: usize| {
            let at = 2.0 * i as f32 / (WINDOW - 1) as f32 - 1.0;
            bessel(6.0 * sqrtf((1.0 - at * at).max(0.0))) / bessel(6.0)
        };
        let turn = |i: usize| {
            let angle = PI * i as f32 / HALF as f32;
            [cosf(angle), -sinf(angle)]
        };
        Box::new(Self {
            samples: Vec::with_capacity(WINDOW),
            shape: (0..HALF).map(shape).collect(),
            turns: (0..HALF).map(turn).collect(),
            room: vec![[0.0; 2]; WINDOW],
            power: vec![0.0; HALF + 1],
            count: 0,
        })
    }

    /// Forgets everything.
    pub fn begin(&mut self) {
        self.samples.clear();
        self.power.fill(0.0);
        self.count = 0;
    }

    /// Something is missing here: what is on both sides of it is not in one window.
    pub fn skip(&mut self) {
        self.samples.clear();
    }

    /// Whether there was more than one window.
    pub fn is_enough(&self) -> bool {
        self.count > 1
    }

    /// How much there is, from 0 Hz on. Only how the entries compare says anything.
    pub fn power(&self) -> &[f32] {
        &self.power
    }

    pub fn put(&mut self, sample: [i16; 3]) {
        self.samples.push(sample);
        if self.samples.len() < WINDOW {
            return;
        }
        // Two at a time, as one is the real part and the other the imaginary one.
        self.add([Some(0), Some(1)]);
        self.add([Some(2), None]);
        self.count += 1;
        self.samples.copy_within(HALF.., 0);
        self.samples.truncate(HALF);
    }

    /// Adds how much there is of each frequency along these directions.
    fn add(&mut self, axes: [Option<usize>; 2]) {
        let mean = axes.map(|axis| {
            let axis = axis?;
            let sum: i32 = self.samples.iter().map(|at| i32::from(at[axis])).sum();
            Some((axis, sum as f32 / WINDOW as f32))
        });
        for (i, sample) in self.samples.iter().enumerate() {
            let shape = self.shape[i.min(WINDOW - 1 - i)];
            // Where it goes for what follows.
            let to = i.reverse_bits() >> (usize::BITS - WINDOW.trailing_zeros());
            self.room[to] = mean.map(|mean| {
                mean.map_or(0.0, |(axis, mean)| {
                    shape * SCALES[axis] * (f32::from(sample[axis]) - mean)
                })
            });
        }
        self.turn();
        // Those of a real signal are the same from both ends, so that the two do not mix in the
        // sum of both ends.
        for (i, power) in self.power.iter_mut().enumerate() {
            let square = |[real, other]: [f32; 2]| real * real + other * other;
            let ends = [self.room[i], self.room[(WINDOW - i) % WINDOW]];
            let both = square(ends[0]) + square(ends[1]);
            *power += both * if i % HALF == 0 { 0.5 } else { 1.0 };
        }
    }

    /// The fast Fourier transform.
    fn turn(&mut self) {
        let mut half = 1;
        while half < WINDOW {
            let every = HALF / half;
            for from in (0..WINDOW).step_by(2 * half) {
                let (low, high) = self.room[from..from + 2 * half].split_at_mut(half);
                for (i, (low, high)) in low.iter_mut().zip(high).enumerate() {
                    let [cosine, sine] = self.turns[i * every];
                    let turned = [
                        high[0] * cosine - high[1] * sine,
                        high[0] * sine + high[1] * cosine,
                    ];
                    let was = *low;
                    *low = [was[0] + turned[0], was[1] + turned[1]];
                    *high = [was[0] - turned[0], was[1] - turned[1]];
                }
            }
            half *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_at_its_place() {
        let mut waves = Waves::new();
        for i in 0..5 * WINDOW {
            let at = 2.0 * PI * i as f32 / WINDOW as f32;
            let sample = [100.0 * sinf(40.0 * at), 70.0 + 50.0 * cosf(90.0 * at), 25.0];
            waves.put(sample.map(|value| value as i16));
        }
        assert_eq!(waves.count, 9);
        let power = waves.power();
        let most = |from: usize, to: usize| {
            let all = power[from..to].iter().enumerate();
            all.fold((0, 0.0), |most, (i, power)| {
                if *power > most.1 {
                    (from + i, *power)
                } else {
                    most
                }
            })
        };
        let (one, other) = (most(0, 65), most(65, HALF + 1));
        assert_eq!((one.0, other.0), (40, 90));
        assert!((one.1 / other.1 - 4.0).abs() < 0.1, "{one:?} {other:?}");
        assert!(power[60] < one.1 * 1e-5 && power[0] < one.1 * 1e-5);
    }
}
