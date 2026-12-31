// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2019  Kevin O'Connor <kevin@koconnor.net>
//
// The thermistors are Klipper's, from klippy/extras/thermistor.py, adc_temperature.py,
// spi_temperature.py and
// temperature_sensors.cfg (https://www.klipper3d.org), rewritten in Rust.

use crate::tables::{self, Table};
use libm::log;

const KELVIN: f64 = 273.15;

/// The most places of an `[adc_temperature]` of one's own.
pub(crate) const POINTS: usize = 6;

/// A sensor whose voltage a pin reads: a thermistor between the pin and ground, with a resistor
/// to the supply, or what a table has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thermistor {
    curve: Curve,
    /// Klipper's `pullup_resistor`: to the supply, in ohms.
    pull_up: f64,
    /// Klipper's `inline_resistor`: between the pin and the thermistor, in ohms.
    inline: f64,
    /// Steinhart and Hart's.
    c: [f64; 3],
}

/// How a sensor's temperature goes with what the pin reads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Curve {
    /// A thermistor, by `c`.
    Hart,
    /// So many ohms at zero, of platinum, in the thermistor's place.
    Platinum(f32),
    /// 100 Ω of platinum behind an INA826, by its voltage.
    Amplified(Volts),
    /// By its voltage, as in a table.
    Table(&'static Table, Volts),
    /// Of one's own: so many temperatures, and at each its voltage.
    Volts([(f32, f32); POINTS], u8, Volts),
    /// Or its resistance.
    Ohms([(f32, f32); POINTS], u8),
    /// A chip that says it in numbers: which of [`CHIPS`], and for platinum how much of its
    /// resistance at zero one of those is.
    Chip(u8, f32),
}

/// Chips that read a sensor and say so by four wires, as Klipper calls them.
pub const CHIPS: [&str; 4] = ["MAX31855", "MAX31856", "MAX31865", "MAX6675"];

/// The most sensors that are made of others.
pub const COMBINED: usize = 4;

/// A sensor that is made of others: Klipper's `temperature_combined`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combined {
    /// Which one it is itself, and which those are, as bits.
    pub at: u8,
    /// See [`Self::at`].
    pub of: u16,
    /// What is taken of them.
    pub takes: Takes,
    /// How far they may be apart, °C.
    pub apart: f32,
}

/// What is taken of several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// The coldest.
    Least,
    /// The hottest.
    Most,
    /// What they are on average.
    Mean,
}

impl Combined {
    /// What it reads if those read this. Nothing if one of them does not, or they are too far
    /// apart.
    pub(crate) fn reads(&self, readings: &[Option<f32>]) -> Option<f32> {
        let of = readings.iter().enumerate();
        let mut of = of.filter(|(i, _)| self.of >> i & 1 != 0);
        let (mut least, mut most, mut sum, mut count) = (f32::MAX, f32::MIN, 0.0, 0.0);
        of.try_for_each(|(_, reading)| {
            let is = (*reading)?;
            (least, most) = (least.min(is), most.max(is));
            (sum, count) = (sum + is, count + 1.0);
            Some(())
        })?;
        if sum.is_nan() {
            // One of them has not said anything yet.
            return Some(sum);
        }
        (count > 0.0 && most - least <= self.apart).then_some(match self.takes {
            Takes::Least => least,
            Takes::Most => most,
            Takes::Mean => sum / count,
        })
    }
}

/// Chips that measure how warm it is themselves and say so by two wires, as Klipper calls them.
pub const PAIRED: [&str; 13] = [
    "BME280", "HTU21D", "SI7013", "SI7020", "SI7021", "SHT21", "SHT3X", "LM75", "AHT10", "AHT1X",
    "AHT2X", "AHT3X", "SGP40",
];

/// What some of them know of the air besides how warm it is. It is not a number if it is not known.
#[derive(Clone, Copy, Debug)]
pub struct Weather([f32; 4]);

impl Default for Weather {
    fn default() -> Self {
        Self([f32::NAN; 4])
    }
}

impl Weather {
    /// How damp it is, in percent of what it can be, how high its pressure is, in hPa, what is in
    /// it, as the sensor says it, and how good it is, from 1 to 500: 100 is as usual, and less is
    /// better.
    pub fn new(all: [Option<f32>; 4]) -> Self {
        Self(all.map(|is| is.unwrap_or(f32::NAN)))
    }

    /// Whether anything of that is known.
    pub fn is_known(&self) -> bool {
        self.0.iter().any(|is| !is.is_nan())
    }

    /// What of that is known, in the order of [`Self::new`].
    pub fn all(&self) -> [Option<f32>; 4] {
        self.0.map(|is| (!is.is_nan()).then_some(is))
    }
}

/// Of each how many bits come before the temperature, how many are that, and how much one is, °C.
const BITS: [(u32, u32, f32); 4] = [
    (18, 13, 0.25),
    (5, 18, 0.007_812_5),
    (1, 15, 0.0),
    (3, 13, 0.25),
];
/// How platinum resists the more the hotter it is.
const PLATINUM: [f64; 2] = [3.9083e-3, -5.775e-7];

/// Klipper's `adc_voltage`, what the pin reads as all, and `voltage_offset`, what it reads as
/// nothing.
pub(crate) type Volts = [f32; 2];

/// What platinum resists at so many times ten °C, if it is `at_zero` at zero.
fn platinum(at_zero: f64, i: usize) -> Option<(f64, f64)> {
    let t = 10.0 * i as f64;
    (i < 50).then(|| (t, at_zero * (1.0 + PLATINUM[0] * t + PLATINUM[1] * t * t)))
}

/// The temperature for `key`, straight between places, which are the lowest key first, and
/// straight on beyond them.
fn between(places: impl Iterator<Item = (f64, f64)>, key: f64) -> Option<f64> {
    let mut last: Option<(f64, f64)> = None;
    let mut line = None;
    for (t, k) in places {
        if let Some((t0, k0)) = last {
            line = Some((t0, k0, (t - t0) / (k - k0)));
            if key < k {
                break;
            }
        }
        last = Some((t, k));
    }
    line.map(|(t0, k0, gain)| t0 + (key - k0) * gain)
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
            curve: Curve::Hart,
            pull_up,
            inline: 0.0,
            c: [c1, c2, c3],
        }
    }

    /// From its resistance at one temperature, and its beta.
    pub fn beta(pull_up: f64, (t, r): (f64, f64), beta: f64) -> Self {
        Self {
            curve: Curve::Hart,
            pull_up,
            inline: 0.0,
            c: [1.0 / (t + KELVIN) - log(r) / beta, 1.0 / beta, 0.0],
        }
    }

    fn of(curve: Curve, pull_up: f64) -> Self {
        Self {
            curve,
            ..Self::beta(pull_up, (25.0, 100e3), 3950.0)
        }
    }

    /// Not a thermistor, but what Klipper calls this. `volts`: what the pin reads as all, and as
    /// nothing.
    pub(crate) fn amplifier(name: &str, pull_up: f64, volts: Volts) -> Option<Self> {
        let table = match name {
            "AD595" => tables::AD595,
            "AD597" => tables::AD597,
            "AD8494" => tables::AD8494,
            "AD8495" => tables::AD8495,
            "AD8496" => tables::AD8496,
            "AD8497" => tables::AD8497,
            "PT100 INA826" => return Some(Self::of(Curve::Amplified(volts), pull_up)),
            "PT1000" => return Some(Self::of(Curve::Platinum(1000.0), pull_up)),
            _ => return None,
        };
        Some(Self::of(Curve::Table(table, volts), pull_up))
    }

    /// A chip of [`CHIPS`], with so many ohms of platinum at zero and so many to compare that
    /// with, if it is for that.
    pub(crate) fn chip(name: &str, at_zero: f32, reference: f32) -> Option<Self> {
        let kind = CHIPS.iter().position(|chip| *chip == name)?;
        let part = reference / 32_768.0 / at_zero;
        Some(Self::of(Curve::Chip(kind as u8, part), 4_700.0))
    }

    /// Which of [`CHIPS`] it is, if it is one. What it says is for [`Self::said`], and
    /// [`Self::share_at`] is what it says.
    pub fn is_chip(&self) -> Option<u8> {
        match self.curve {
            Curve::Chip(kind, _) => Some(kind),
            _ => None,
        }
    }

    /// The temperature, °C, for what such a chip says.
    pub fn said(&self, value: u32) -> f32 {
        let Curve::Chip(kind, part) = self.curve else {
            return f32::NAN;
        };
        let (before, bits, each) = BITS[usize::from(kind)];
        let value = value >> before;
        if each == 0.0 {
            let [a, b] = PLATINUM;
            let ohms = f64::from(value) * f64::from(part);
            return ((-a + libm::sqrt(a * a - 4.0 * b * (1.0 - ohms))) / (2.0 * b)) as f32;
        }
        let below = value >> bits & 1 != 0;
        let value = (value & ((1 << bits) - 1)) as f32;
        each * if below { -(value + 1.0) } else { value }
    }

    /// What it says at a temperature.
    fn says_at(&self, kind: u8, part: f32, temp: f32) -> f32 {
        let (before, bits, each) = BITS[usize::from(kind)];
        let value = if each == 0.0 {
            let ([a, b], t) = (PLATINUM, f64::from(temp).min(1768.3));
            ((1.0 + a * t + b * t * t) / f64::from(part)) as f32
        } else {
            temp / each
        };
        let value = libm::roundf(value).clamp(0.0, ((1u32 << bits) - 1) as f32) as u32;
        (value << before) as f32
    }

    /// One of one's own, by what it gives, in volts, or resists, in ohms, at some temperatures.
    /// `None` if two of them are the same, or there are too few.
    pub(crate) fn own(
        points: impl Iterator<Item = (f32, f32)>,
        pull_up: f64,
        volts: Option<Volts>,
    ) -> Option<Self> {
        let mut all = [(0.0, 0.0); POINTS];
        let mut count = 0;
        for point in points {
            *all.get_mut(count)? = point;
            count += 1;
        }
        let known = &mut all[..count];
        known.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        if count < 2 || !known.windows(2).all(|two| two[0].1 < two[1].1) {
            return None;
        }
        let curve = match volts {
            Some(volts) => Curve::Volts(all, count as u8, volts),
            None => Curve::Ohms(all, count as u8),
        };
        let new = Self::of(curve, pull_up);
        // All of it can be out of what the pin reads.
        new.read(0.5).is_finite().then_some(new)
    }

    /// The temperature by [`Self::curve`], if that is no thermistor's.
    fn along(&self, share: f64) -> Option<f64> {
        let part = share.clamp(1e-5, 1.0 - 1e-5);
        let ohms = self.pull_up * part / (1.0 - part);
        // Klipper leaves out what the pin cannot read.
        let shares = |volts: Volts| {
            let [all, nothing] = volts.map(f64::from);
            move |(t, v): (f64, f64)| {
                let share = (v - nothing) / all;
                (0.0..=1.0).contains(&share).then_some((t, share))
            }
        };
        let wide = |(t, k): &(f32, f32)| (f64::from(*t), f64::from(*k));
        let resists = |at_zero| (0..).map_while(move |i| platinum(at_zero, i));
        let found = match &self.curve {
            Curve::Hart => return None,
            Curve::Chip(..) => return Some(self.said(share as u32).into()),
            Curve::Platinum(at_zero) => between(resists(f64::from(*at_zero)), ohms),
            Curve::Amplified(volts) => {
                let amplified = |(t, r)| (t, 50.0 * r / (4400.0 + r));
                let all = resists(100.0).map(amplified);
                between(all.filter_map(shares(*volts)), share)
            }
            Curve::Table(table, volts) => {
                between(table.iter().map(wide).filter_map(shares(*volts)), share)
            }
            Curve::Volts(all, count, volts) => {
                let all = all[..usize::from(*count)].iter().map(wide);
                between(all.filter_map(shares(*volts)), share)
            }
            Curve::Ohms(all, count) => between(all[..usize::from(*count)].iter().map(wide), ohms),
        };
        Some(found.unwrap_or(f64::NAN))
    }

    /// The same with a resistor of so many ohms between it and the pin.
    #[must_use]
    pub fn behind(self, inline: f64) -> Self {
        Self { inline, ..self }
    }

    /// The temperature, °C, from the pin's share of the supply voltage, 0 to 1.
    /// Unplugged it is far below zero, and shorted far too hot.
    pub fn read(&self, share: f32) -> f32 {
        if let Some(there) = self.along(f64::from(share)) {
            return there as f32;
        }
        let share = f64::from(share).clamp(1e-5, 1.0 - 1e-5);
        // As good as shorted if there is less than the resistor alone.
        let ohms = self.pull_up * share / (1.0 - share) - self.inline;
        let ln = log(ohms.max(1e-3));
        let [c1, c2, c3] = self.c;
        (1.0 / (c1 + c2 * ln + c3 * ln * ln * ln) - KELVIN) as f32
    }

    /// The pin's share of the supply voltage at a temperature, °C: the other way round.
    pub fn share_at(&self, temperature: f32) -> f32 {
        if let Curve::Chip(kind, part) = self.curve {
            return self.says_at(kind, part, temperature);
        }
        // A thermistor is the lower the hotter it is, and others are not. Twenty halvings are finer than any converter.
        let rises = self.read(0.75) > self.read(0.25);
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            match (self.read(middle) > temperature) != rises {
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

    #[test]
    fn reads_what_is_no_thermistor() {
        let usual = [5.0, 0.0];
        let named = |name| Thermistor::amplifier(name, 4_700.0, usual).unwrap();
        // As Klipper reads them: `tools/klipper/heat.py` compares more.
        for (name, share, wanted) in [
            ("AD595", 2.015 / 5.0, 200.0),
            ("AD595", 1.0, 489.905),
            ("AD8495", 2.01 / 5.0, 400.0),
            ("AD8495", 0.0, -0.625),
            ("PT100 INA826", 50.0 * 100.0 / 4500.0 / 5.0, 0.0),
            ("PT1000", 1000.0 / 5700.0, 0.0),
        ] {
            let read = named(name).read(share);
            assert!((read - wanted).abs() < 0.05, "{name}: {read}, not {wanted}");
            let back = named(name).share_at(wanted);
            assert!((back - share).abs() < 1e-3, "{name}: {back}, not {share}");
        }
        let own = [(20.0, 0.5), (200.0, 2.5), (100.0, 1.5)];
        let own = Thermistor::own(own.into_iter(), 4_700.0, Some([5.0, 0.5])).unwrap();
        assert!((own.read(0.1) - 60.0).abs() < 0.01 && (own.read(0.5) - 250.0).abs() < 0.01);
        let falls = [(0.0, 10_000.0), (100.0, 1_000.0)];
        let falls = Thermistor::own(falls.into_iter(), 1_000.0, None).unwrap();
        assert!((falls.read(0.5) - 100.0).abs() < 0.01);
        assert!((falls.share_at(100.0) - 0.5).abs() < 1e-4);
        assert!(Thermistor::own([(1.0, 1.0)].into_iter(), 1.0, None).is_none());
        assert!(Thermistor::own([(1.0, 1.0), (2.0, 1.0)].into_iter(), 1.0, None).is_none());
    }

    #[test]
    fn reads_what_chips_say() {
        // As Klipper works it out.
        for (name, temp, says) in [
            ("MAX31855", 215.0, 860 << 18),
            ("MAX31856", 215.0, 27_520 << 5),
            ("MAX31865", 215.0, 13_820 << 1),
            ("MAX6675", 215.0, 860 << 3),
        ] {
            let chip = Thermistor::chip(name, 100.0, 430.0).unwrap();
            assert_eq!(chip.share_at(temp), says as f32, "{name}");
            assert!(
                (chip.said(says) - temp).abs() < 0.02,
                "{name}: {}",
                chip.said(says)
            );
        }
        let cold = Thermistor::chip("MAX31855", 100.0, 430.0).unwrap();
        assert_eq!(cold.said(0x2000 << 18), -0.25);
        assert_eq!(cold.share_at(-40.0), 0.0);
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
