// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2024  Stefan Dej <meteyou@gmail.com>
// Copyright (C) 2024  Pedro Lamas <pedrolamas@gmail.com>
//
// As Klipper's klippy/extras/sgp40.py has it (https://www.klipper3d.org), rewritten in Rust.

//! How good the air is, from 1 to 500, by what an SGP40 says of it once a second: 100 is as it has
//! usually been lately.

use libm::{exp, fabs, sqrt};

const LEAST: f64 = 20_000.0;
const GAIN: f64 = 230.0;
const SCALE: f64 = 64.0;
const MEAN_SCALE: f64 = 8.0;
const MOST_UP: f64 = 32_767.0;
/// The same for the middle and for how far it is from there: how long at first, in seconds, how
/// quickly that ends, and what counts for how much in an hour and at first.
const MEAN: [f64; 3] = [3600.0 * 0.75, 0.01, 20.0];
const SPREAD: [f64; 3] = [3600.0 * 1.45, 0.01, 2500.0];
const HOURS: f64 = 12.0;
const DAY: f64 = 1.0 / 3600.0;

/// All that it goes by.
#[derive(Clone, Debug)]
pub(crate) struct Voc {
    up: f64,
    raw: f64,
    is: f64,
    /// Where the middle is, from where that is counted, and how far it usually is from there.
    begun: bool,
    mean: f64,
    offset: f64,
    spread: f64,
    up_gamma: f64,
    up_gate: f64,
    gated: f64,
    model: [f64; 2],
    low: Option<[f64; 3]>,
}

fn falls(sample: f64, from: f64, by: f64) -> f64 {
    match by * (sample - from) {
        x if x < -50.0 => 1.0,
        x if x > 50.0 => 0.0,
        x => 1.0 / (1.0 + exp(x)),
    }
}

impl Voc {
    pub fn new() -> Self {
        Self {
            up: 0.0,
            raw: 0.0,
            is: 0.0,
            begun: false,
            mean: 0.0,
            offset: 0.0,
            spread: 50.0,
            up_gamma: 0.0,
            up_gate: 0.0,
            gated: 0.0,
            model: [50.0, 0.0],
            low: None,
        }
    }

    /// Takes what it says now.
    pub fn takes(&mut self, raw: u16) -> f64 {
        if self.up <= 45.0 {
            self.up += 1.0;
            return 0.0;
        }
        if 0 < raw && raw < 65_000 {
            self.raw = f64::from(raw).clamp(LEAST + 1.0, LEAST + 32_767.0) - LEAST;
        }
        let [spread, mean] = self.model;
        let is = (self.raw - mean) / -(spread + 220.0) * GAIN;
        self.is = self.smoothed(Self::bent(is)).max(0.5);
        if self.raw > 0.0 {
            self.learns(self.raw);
            self.model = [self.spread, self.mean + self.offset];
        }
        libm::floor(self.is + 0.5)
    }

    /// From nothing to 500, with 100 in the middle.
    fn bent(sample: f64) -> f64 {
        match -0.0065 * (sample - 213.0) {
            x if x < -50.0 => 500.0,
            x if x > 50.0 => 0.0,
            // Klipper has a shift here that is nothing with 100 in the middle.
            x => 500.0 / (1.0 + exp(x)),
        }
    }

    fn smoothed(&mut self, sample: f64) -> f64 {
        let [mut fast, mut slow, mut out] = self.low.unwrap_or([sample; 3]);
        let step = |was: f64, tau: f64| {
            let part = 1.0 / (tau + 1.0);
            (1.0 - part) * was + part * sample
        };
        (fast, slow) = (step(fast, 20.0), step(slow, 500.0));
        let tau = 480.0 * exp(-0.2 * fabs(fast - slow)) + 20.0;
        out = step(out, tau);
        self.low = Some([fast, slow, out]);
        out
    }

    /// How much what it says now is to count, for the middle and for how far it is from there.
    fn counts(&mut self) -> [f64; 2] {
        for up in [&mut self.up_gamma, &mut self.up_gate] {
            *up += if *up < MOST_UP - 1.0 { 1.0 } else { 0.0 };
        }
        let gate = |up: f64, is: f64, [long, quick, _]: [f64; 3]| {
            let threshold = 340.0 + (510.0 - 340.0) * falls(up, long, quick);
            falls(is, threshold, 0.09)
        };
        let hourly = |scale: f64| scale * DAY / (HOURS + DAY);
        let at_first = |scale: f64, [.., tau]: [f64; 3]| scale / (tau + 1.0);

        let early = falls(self.up_gamma, MEAN[0], MEAN[1]);
        let scale = MEAN_SCALE * SCALE;
        let mean = hourly(scale) + (at_first(scale, MEAN) - hourly(scale)) * early;
        let open = gate(self.up_gate, self.is, MEAN);

        let later = falls(self.up_gamma, SPREAD[0], SPREAD[1]) - early;
        let spread = hourly(SCALE) + (at_first(SCALE, SPREAD) - hourly(SCALE)) * later;
        let open_too = gate(self.up_gate, self.is, SPREAD);

        self.gated = (self.gated + 1.0 / 60.0 * ((1.0 - open) * 1.3 - 0.3)).max(0.0);
        if self.gated > 180.0 {
            self.up_gate = 0.0;
        }
        [open * mean, open_too * spread]
    }

    fn learns(&mut self, raw: f64) {
        if !self.begun {
            (self.begun, self.offset, self.mean) = (true, raw, 0.0);
            return;
        }
        if fabs(self.mean) >= 100.0 {
            self.offset += self.mean;
            self.mean = 0.0;
        }
        let raw = raw - self.offset;
        let [mean, spread] = self.counts();
        let off = (raw - self.mean) / SCALE;
        let far = self.spread + fabs(off);
        let more = if far > 1440.0 {
            (far / 1440.0) * (far / 1440.0)
        } else {
            1.0
        };
        let was = self.spread * (self.spread / (SCALE * more));
        self.spread = sqrt(more * (SCALE - spread)) * sqrt(was + spread * off / more * off);
        self.mean += mean * off / MEAN_SCALE;
    }
}
