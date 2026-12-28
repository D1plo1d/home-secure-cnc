// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2019  Kevin O'Connor <kevin@koconnor.net>
//
// The thermistors are Klipper's, from klippy/extras/thermistor.py and
// temperature_sensors.cfg (https://www.klipper3d.org), rewritten in Rust.

use libm::log;

const KELVIN: f64 = 273.15;

/// A thermistor between the pin and ground, with a resistor to the supply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thermistor {
    /// Klipper's `pullup_resistor`: to the supply, in ohms.
    pull_up: f64,
    /// Klipper's `inline_resistor`: between the pin and the thermistor, in ohms.
    inline: f64,
    /// Steinhart and Hart's.
    c: [f64; 3],
}

impl Thermistor {
    /// Klipper's `EPCOS 100K B57560G104F`, with 4.7 kΩ to the supply.
    pub fn epcos() -> Self {
        Self::three_points(4_700.0, [(25.0, 100e3), (150.0, 1641.9), (250.0, 226.15)])
    }

    /// Klipper's `Generic 3950`, with 4.7 kΩ to the supply.
    pub fn generic_3950() -> Self {
        Self::three_points(4_700.0, [(25.0, 100e3), (150.0, 1770.0), (250.0, 230.0)])
    }

    /// The one that Klipper calls this, with `pull_up` ohms to the supply.
    pub fn named(name: &str, pull_up: f64) -> Option<Self> {
        let three = |points| Some(Self::three_points(pull_up, points));
        let beta = |beta| Some(Self::beta(pull_up, (25.0, 100e3), beta));
        match name {
            "EPCOS 100K B57560G104F" => three([(25.0, 100e3), (150.0, 1641.9), (250.0, 226.15)]),
            "Generic 3950" => three([(25.0, 100e3), (150.0, 1770.0), (250.0, 230.0)]),
            "ATC Semitec 104GT-2" => three([(20.0, 126_800.0), (150.0, 1360.0), (300.0, 80.65)]),
            "ATC Semitec 104NT-4-R025H42G" => {
                three([(25.0, 100e3), (160.0, 1074.0), (300.0, 82.78)])
            }
            "SliceEngineering 450" => three([(25.0, 500e3), (200.0, 3734.0), (400.0, 240.0)]),
            "TDK NTCG104LH104JT1" => three([(25.0, 100e3), (50.0, 31_230.0), (125.0, 2066.0)]),
            "Honeywell 100K 135-104LAG-J01" => beta(3974.0),
            "NTC 100K MGB18-104F39050L32" => beta(4100.0),
            "NTC 100K beta 3950" => beta(3950.0),
            _ => None,
        }
    }

    /// From its resistance, in ohms, at three temperatures, °C, coldest first.
    pub fn three_points(pull_up: f64, points: [(f64, f64); 3]) -> Self {
        let inv = points.map(|(t, _)| 1.0 / (t + KELVIN));
        let ln = points.map(|(_, r)| log(r));
        let ln3 = ln.map(|l| l * l * l);
        let (inv12, inv13) = (inv[0] - inv[1], inv[0] - inv[2]);
        let (ln12, ln13) = (ln[0] - ln[1], ln[0] - ln[2]);
        let (cube12, cube13) = (ln3[0] - ln3[1], ln3[0] - ln3[2]);
        let c3 = (inv12 - inv13 * ln12 / ln13) / (cube12 - cube13 * ln12 / ln13);
        if c3 <= 0.0 {
            return Self::beta(pull_up, points[0], ln13 / inv13);
        }
        let c2 = (inv12 - c3 * cube12) / ln12;
        let c1 = inv[0] - c2 * ln[0] - c3 * ln3[0];
        Self {
            pull_up,
            inline: 0.0,
            c: [c1, c2, c3],
        }
    }

    /// From its resistance at one temperature, and its beta.
    pub fn beta(pull_up: f64, (t, r): (f64, f64), beta: f64) -> Self {
        Self {
            pull_up,
            inline: 0.0,
            c: [1.0 / (t + KELVIN) - log(r) / beta, 1.0 / beta, 0.0],
        }
    }

    /// The same with a resistor of so many ohms between it and the pin.
    #[must_use]
    pub fn behind(self, inline: f64) -> Self {
        Self { inline, ..self }
    }

    /// The temperature, °C, from the pin's share of the supply voltage, 0 to 1.
    /// Unplugged it is far below zero, and shorted far too hot.
    pub fn read(&self, share: f32) -> f32 {
        let share = f64::from(share).clamp(1e-5, 1.0 - 1e-5);
        // As good as shorted if there is less than the resistor alone.
        let ohms = self.pull_up * share / (1.0 - share) - self.inline;
        let ln = log(ohms.max(1e-3));
        let [c1, c2, c3] = self.c;
        (1.0 / (c1 + c2 * ln + c3 * ln * ln * ln) - KELVIN) as f32
    }

    /// The pin's share of the supply voltage at a temperature, °C: the other way round.
    pub fn share_at(&self, temperature: f32) -> f32 {
        // The hotter it is, the lower. Twenty halvings are finer than any converter.
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            match self.read(middle) > temperature {
                true => low = middle,
                false => high = middle,
            }
        }
        (low + high) / 2.0
    }
}

/// What a converter reads for voltages that are known, so that nothing has to be
/// known of the converter itself but that it is straight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    zero: f32,
    half: f32,
}

impl Scale {
    /// From what it reads for ground and for half the thermistors' supply.
    /// `None` unless they are about where they should be: `zero` within 5% of
    /// `full` from where `expected` says, and half between 15% and 60% of the
    /// way from there to `full`.
    pub fn new(zero: f32, half: f32, expected: f32, full: f32) -> Option<Self> {
        let room = full - expected;
        let good = (zero - expected).abs() <= 0.05 * full
            && (0.15 * room..=0.6 * room).contains(&(half - zero));
        good.then_some(Self { zero, half })
    }

    /// The share of the supply voltage, 0 to 1, of something that reads `raw`.
    pub fn share(&self, raw: f32) -> f32 {
        (raw - self.zero) / (2.0 * (self.half - self.zero))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(ohms: f32) -> f32 {
        ohms / (ohms + 4_700.0)
    }

    #[test]
    fn reads_klippers_thermistors() {
        let epcos = Thermistor::epcos();
        for (ohms, wanted) in [(100e3, 25.0), (1641.9, 150.0), (226.15, 250.0)] {
            let read = epcos.read(share(ohms));
            assert!((read - wanted).abs() < 0.1, "{read}, not {wanted}");
        }
        // Worked out from the beta equation, the other way round.
        let beta = Thermistor::beta(4_700.0, (25.0, 100e3), 3950.0);
        for (ohms, wanted) in [(336_206.0, 0.0), (6975.0, 100.0), (626.0, 210.0)] {
            let read = beta.read(share(ohms));
            assert!((read - wanted).abs() < 0.2, "{read}, not {wanted}");
        }
        // Unplugged and shorted are out of any heater's range.
        assert!(epcos.read(1.0) < 0.0 && epcos.read(1.2) < 0.0);
        assert!(epcos.read(0.0) > 500.0 && epcos.read(-0.1) > 500.0);
    }

    /// The ESP32-S31's converter reads about 2198 for ground and 4393 at most,
    /// and nobody has said exactly for what voltage.
    #[test]
    fn needs_to_know_nothing_of_the_converter() {
        let epcos = Thermistor::epcos();
        for zero in [2150.0, 2198.0, 2250.0] {
            for supply in [1500.0, 2195.0, 2600.0] {
                let reads = |share: f32| (zero + supply * share).min(4393.0);
                let scale = Scale::new(reads(0.0), reads(0.5), 2198.0, 4393.0).unwrap();
                for (ohms, wanted) in [(1641.9, 150.0), (226.15, 250.0)] {
                    let read = epcos.read(scale.share(reads(share(ohms))));
                    assert!((read - wanted).abs() < 0.2, "{read}, not {wanted}");
                }
            }
        }
        // Pins that are not wired to what they should be.
        for (zero, half) in [
            (2198.0, 2198.0),
            (2198.0, 4393.0),
            (3300.0, 3300.0),
            (0.0, 1100.0),
            (4393.0, 2198.0),
            (f32::NAN, 3300.0),
        ] {
            assert_eq!(Scale::new(zero, half, 2198.0, 4393.0), None);
        }
    }
}
