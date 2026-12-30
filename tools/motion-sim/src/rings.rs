// SPDX-License-Identifier: AGPL-3.0-or-later

//! A head that rings, and an ADXL345 on it that measures that.

use std::collections::VecDeque;

/// How often it is worked out where the head is, in microseconds.
pub const RINGS_US: usize = 50;
/// A driver goes evenly from one step to the next, and so does its motor: over about a
/// millisecond.
const EVEN: usize = 20;
/// What a step of the accelerometer is, in mm/s²: some four thousandths of what falls.
const STEP: [f64; 3] = [
    0.003_774 * 9806.65,
    0.003_774 * 9806.65,
    0.003_906 * 9806.65,
];
/// How much it says by chance, in steps.
const NOISE: f64 = 4.0;

/// The head, on belts that give way along X and along Y, and what carries it that does along Z.
#[derive(Clone, Debug)]
pub struct Rings {
    /// At how many Hz it rings along each, and how soon that dies down.
    pub hertz: [f64; 3],
    /// See `hertz`.
    pub damping: [f64; 3],
    /// How many times a second it is measured. No two of these are the same.
    pub samples_a_second: f64,
    /// What has been measured.
    pub samples: Vec<[i16; 3]>,
    before: VecDeque<[f64; 3]>,
    at: [f64; 3],
    speed: [f64; 3],
    until: f64,
    chance: u32,
}

impl Rings {
    /// One that rings at these frequencies along X and Y, in Hz.
    pub fn new([x, y]: [f64; 2]) -> Self {
        Self {
            hertz: [x, y, 61.0],
            damping: [0.06, 0.08, 0.05],
            samples_a_second: 3154.0,
            samples: Vec::new(),
            before: VecDeque::new(),
            at: [f64::NAN; 3],
            speed: [0.0; 3],
            until: 0.0,
            chance: 1,
        }
    }

    /// The motors have it be there now.
    pub(crate) fn go(&mut self, place: [f64; 4]) {
        let wanted = [place[0], place[1], place[2]];
        self.before.push_back(wanted);
        if self.before.len() <= EVEN {
            return;
        }
        self.before.pop_front();
        let time = RINGS_US as f64 * 1e-6;
        let mut pulls = [0.0; 3];
        for i in 0..3 {
            let mean = self.before.iter().map(|at| at[i]).sum::<f64>() / EVEN as f64;
            if self.at[i].is_nan() {
                self.at[i] = mean;
            }
            let turns = 2.0 * std::f64::consts::PI * self.hertz[i];
            pulls[i] =
                turns * turns * (mean - self.at[i]) - 2.0 * self.damping[i] * turns * self.speed[i];
            self.speed[i] += pulls[i] * time;
            self.at[i] += self.speed[i] * time;
        }
        pulls[2] += 9806.65;
        self.until -= time;
        if self.until <= 0.0 {
            self.until += 1.0 / self.samples_a_second;
            let mut noise = || {
                self.chance = self
                    .chance
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                (f64::from(self.chance >> 16) / 65536.0 - 0.5) * 2.0 * NOISE
            };
            let sample = [0, 1, 2].map(|i| (pulls[i] / STEP[i] + noise()).round() as i16);
            self.samples.push(sample);
        }
    }
}
