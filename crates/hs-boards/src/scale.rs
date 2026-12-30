// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2024-2025  Gareth Farrington <gareth@waves.ky>
// Copyright (C) 2026  Dmitry Butyugin <dmbutyugin@google.com>
// Copyright (C) 2026  Xiaoyue Cui <2508041672@qq.com>
// Copyright (C) 2026  Kevin O'Connor <kevin@koconnor.net>
//
// What the chips that read a load cell are told, and what their numbers are made of, are Klipper's:
// klippy/extras/hx71x.py, cs1237.py, ads1220.py, ads131m0x.py, trigger_analog.py and
// load_cell_probe.py (https://www.klipper3d.org), rewritten in Rust.

//! The chips that read a load cell, and what takes away from what they say what no push is.

use crate::wiring::{Pin, Wires, four};
use alloc::vec::Vec;
use hs_cnc::{Config, Why, Wrong};

/// Which chip it is, and how it is spoken to.
#[derive(Clone, Debug, PartialEq)]
pub enum Chip {
    /// An HX711 or HX717: what it says it on, what it is asked by, and which of its inputs, and how
    /// much stronger it makes that: 1 to 4.
    Hx(Pin, Pin, u8),
    /// A CS1237: the same, and what it is told of how to measure.
    Cs(Pin, Pin, u8),
    /// An ADS1220: its wires, the pin that says that there is something new, and what it is told
    /// before it measures.
    Ads1220(Wires, Pin, Vec<Step>),
    /// An ADS131M02 or M04: the same, which of its inputs, and how many it has.
    Ads131(Wires, Pin, Vec<Step>, [u8; 2]),
    /// Whatever is in the head of an INDX, which reads it by itself and says when.
    Head,
}

/// Something that a chip is told, and what it has to say then, if that matters: which bits of it,
/// and how they are.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// What it is told.
    pub says: Vec<u8>,
    /// What it answers.
    pub hears: Option<Vec<(u8, u8)>>,
}

impl Chip {
    /// The pin that something new shows on.
    pub fn data(&self) -> Option<&Pin> {
        match self {
            Self::Hx(data, ..) | Self::Cs(data, ..) => Some(data),
            Self::Ads1220(_, ready, _) | Self::Ads131(_, ready, ..) => Some(ready),
            Self::Head => None,
        }
    }

    /// What it is told before it measures.
    pub fn steps(&self) -> &[Step] {
        match self {
            Self::Hx(..) | Self::Cs(..) | Self::Head => &[],
            Self::Ads1220(.., steps) | Self::Ads131(_, _, steps, _) => steps,
        }
    }

    /// Klipper's name for it on a board.
    pub(crate) fn which(&self) -> usize {
        match self {
            Self::Hx(..) => 0,
            Self::Cs(..) => 1,
            Self::Ads1220(..) => 2,
            Self::Ads131(..) => 3,
            Self::Head => 4,
        }
    }
}

fn wrong(section: &'static str, key: &'static str, why: Why) -> Wrong {
    Wrong { section, key, why }
}

/// Which of these a setting is, the usual one first if nothing is said.
fn which(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    key: &'static str,
    all: &[&str],
) -> Result<usize, Wrong> {
    match config.get(section, key) {
        None => Ok(0),
        Some(is) => {
            let is = is.trim();
            let same = |known: &&str| {
                let both = (known.parse::<f64>(), is.parse::<f64>());
                **known == *is || matches!(both, (Ok(a), Ok(b)) if a == b)
            };
            all.iter()
                .position(same)
                .ok_or(wrong(kind, key, Why::Unsupported))
        }
    }
}

/// Which chip a section has, and how often a second it takes a sample.
pub(crate) fn read(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    pin: &dyn Fn(&'static str) -> Result<Option<Pin>, Wrong>,
) -> Result<(Chip, f32), Wrong> {
    let of = (section, kind);
    let needs = |key| pin(key)?.ok_or(wrong(kind, key, Why::Missing));
    let one = |key, all: &[&str]| which(config, of, key, all);
    let hx = |rates: &[&str], gains: &[&str]| -> Result<(Chip, f32), Wrong> {
        let hertz = rates[one("sample_rate", rates)?].parse().unwrap_or(80.0);
        let gain = one("gain", gains)? as u8 + 1;
        Ok((
            Chip::Hx(needs("dout_pin")?, needs("sclk_pin")?, gain),
            hertz,
        ))
    };
    let bit = |is: bool, at: u32| u8::from(is) << at;
    match config.get(section, "sensor_type").map(str::trim) {
        Some("hx717") => hx(
            &["320", "80", "20", "10"],
            &["A-128", "B-64", "A-64", "B-8"],
        ),
        Some("hx711") => hx(&["80", "10"], &["A-128", "B-32", "A-64"]),
        Some("cs1237") => {
            const RATES: [(&str, u8); 4] = [("640", 2), ("10", 0), ("40", 1), ("1280", 3)];
            const GAINS: [(&str, u8); 4] = [("128", 3), ("1", 0), ("2", 1), ("64", 2)];
            let rate = RATES[one("sample_rate", &RATES.map(|(name, _)| name))?];
            let gain = GAINS[one("gain", &GAINS.map(|(name, _)| name))?].1;
            let off = config.get(section, "reference_output").is_some()
                && !config.is_yes(section, "reference_output");
            let how = bit(off, 6) | rate.1 << 4 | gain << 2;
            let chip = Chip::Cs(needs("dout_pin")?, needs("sclk_pin")?, how);
            Ok((chip, rate.0.parse().unwrap_or(640.0)))
        }
        Some("ads1220") => {
            // Those of its two ways to go that have the same rate are the slower.
            const RATES: [(&str, u8, bool); 13] = [
                ("660", 4, true),
                ("20", 0, false),
                ("45", 1, false),
                ("90", 1, true),
                ("175", 3, false),
                ("330", 4, false),
                ("600", 5, false),
                ("1000", 6, false),
                ("40", 0, true),
                ("180", 2, true),
                ("350", 3, true),
                ("1200", 5, true),
                ("2000", 6, true),
            ];
            const INPUTS: [&str; 12] = [
                "AIN0_AIN1",
                "AIN0_AIN2",
                "AIN0_AIN3",
                "AIN1_AIN2",
                "AIN1_AIN3",
                "AIN2_AIN3",
                "AIN1_AIN0",
                "AIN3_AIN2",
                "AIN0_AVSS",
                "AIN1_AVSS",
                "AIN2_AVSS",
                "AIN3_AVSS",
            ];
            let (rate, at, fast) = RATES[one("sample_rate", &RATES.map(|(name, ..)| name))?];
            let gains = ["128", "1", "2", "4", "8", "16", "32", "64"];
            let gain = [7, 0, 1, 2, 3, 4, 5, 6][one("gain", &gains)?];
            let input = one("input_mux", &INPUTS)? as u8;
            let bare = input >= 8 || config.is_yes(section, "pga_bypass");
            let from = one("vref", &["internal", "REF0", "REF1", "analog_supply"])? as u8;
            if from == 2 && !matches!(input, 3 | 9 | 10) {
                return Err(wrong(kind, "vref", Why::Clash));
            }
            let set = [
                input << 4 | gain << 1 | bit(bare, 0),
                at << 5 | bit(fast, 4) | 1 << 2,
                from << 6,
                0,
            ];
            let exactly = |all: [u8; 4]| {
                let first = core::iter::once((0, 0));
                Some(first.chain(all.map(|is| (0xff, is))).collect())
            };
            let asks = Vec::from([0x23, 0, 0, 0, 0]);
            let step = |says: &[u8], hears| Step {
                says: says.into(),
                hears,
            };
            let steps = Vec::from([
                step(&[0x06], None),
                step(&asks, exactly([0; 4])),
                step(&[0x43, set[0], set[1], set[2], set[3]], None),
                step(&asks, exactly(set)),
                step(&[0x08], None),
            ]);
            let speed = if fast { 512_000.0 } else { 256_000.0 };
            let wires = four(config, of, pin, (speed, 1), [1, 1])?;
            let chip = Chip::Ads1220(wires, needs("data_ready_pin")?, steps);
            Ok((chip, rate.parse().unwrap_or(660.0)))
        }
        Some(name @ ("ads131m02" | "ads131m04")) => {
            let channels = if name == "ads131m02" { 2 } else { 4 };
            let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
            let channel = or("adc_channel", 0.0, 0.0..=f32::from(channels - 1))? as u8;
            let range = 300_000.0..=8_400_000.0;
            let clock = match config.get(section, "pwm_clock") {
                Some(name) => {
                    let name = name.split_ascii_whitespace();
                    let is_it = |section: &&str| section.split_ascii_whitespace().eq(name.clone());
                    let clock = config.sections().find(is_it);
                    let clock = clock.ok_or(wrong(kind, "pwm_clock", Why::Missing))?;
                    config.number_in(clock, kind, "frequency", 0.0, range)?
                }
                None => or("clock_freq", 0.0, range)?,
            };
            let gains = ["128", "1", "2", "4", "8", "16", "32", "64"];
            let gain = [7, 0, 1, 2, 3, 4, 5, 6][one("gain", &gains)?];
            // How long it rests between two that it takes the other way round, if it does.
            let chop = match config.is_yes(section, "enable_global_chop") {
                false => None,
                true => {
                    let rests = or("global_chop_delay", 16.0, 2.0..=65_536.0)? as u32;
                    if !rests.is_power_of_two() {
                        return Err(wrong(kind, "global_chop_delay", Why::Unsupported));
                    }
                    Some(rests)
                }
            };
            let hertz = |over: u32| match chop {
                Some(rests) => clock / (2.0 * (rests as f32 + 3.0 * over as f32)),
                None => clock / (2.0 * over as f32),
            };
            let wanted = or("sample_rate", 500.0, f32::MIN_POSITIVE..=1e6)?;
            // The nearest to what is wanted, and of two the first.
            let mut best = (8, hertz(64));
            for i in 0..8 {
                let is = hertz(128 << i);
                if (is - wanted).abs() < (best.1 - wanted).abs() {
                    best = (i, is);
                }
            }
            if (best.1 - wanted).abs() >= 0.5 * wanted {
                return Err(wrong(kind, "sample_rate", Why::Unsupported));
            }
            let frame = |all: &[u16]| {
                let mut out = Vec::with_capacity(12);
                for i in 0..4 {
                    let [high, low] = all.get(i).unwrap_or(&0).to_be_bytes();
                    out.extend([high, low, 0]);
                }
                out
            };
            let tells = |all: &[u16]| Step {
                says: frame(all),
                hears: None,
            };
            let hears = |mask: u16, is: u16| {
                let ([a, b], [c, d]) = (mask.to_be_bytes(), is.to_be_bytes());
                Step {
                    says: frame(&[0]),
                    hears: Some(Vec::from([(a, c), (b, d)])),
                }
            };
            let asks = |register: u16| tells(&[0xa000 | register << 7]);
            let who = u16::from(0x20 | channels) << 8;
            let mut steps = Vec::from([
                asks(0),
                hears(0xff00, who),
                tells(&[0x11]),
                // The second of its bytes says which it is, though Klipper takes it for the same.
                hears(0xfff8, 0xff20),
            ]);
            let all: u16 = (0..channels).map(|i| gain << (4 * i)).sum();
            let chops = chop.map_or(0, |rests| (rests.ilog2() as u16 - 1) << 9 | 0x100);
            for (register, value) in [
                (2, 0x100),
                (3, best.0 << 2 | 1 << (channel + 8) | 2),
                (4, all),
                (6, chops),
            ] {
                steps.push(tells(&[0x6000 | register << 7, value]));
                steps.push(asks(register));
                steps.push(hears(0xffff, value));
            }
            steps.push(asks(1));
            steps.push(hears(0xbffc, 0x100));
            let wires = four(config, of, pin, (4e6, 1), [1, 1])?;
            let chip = Chip::Ads131(wires, needs("data_ready_pin")?, steps, [channel, channels]);
            Ok((chip, best.1))
        }
        // Prusa's: src/puppy/indx_head has its chip measure so often.
        Some("indx_head") => Ok((Chip::Head, 366.0)),
        Some(_) => Err(wrong(kind, "sensor_type", Why::Unsupported)),
        None => Err(wrong(kind, "sensor_type", Why::Missing)),
    }
}

// ---- What no push is ----

/// Five numbers for each part of a filter, and how many bits they have behind the point: Klipper's
/// `sos_filter`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// The parts, one after the other.
    pub parts: Vec<[i32; 5]>,
    /// The bits.
    pub bits: u32,
}

impl Filter {
    /// With as many bits as fit. What a part has as its fourth is always one.
    pub fn new(parts: &[[f64; 5]]) -> Self {
        let all = || parts.iter().flatten();
        if all().all(|value| *value == libm::trunc(*value)) {
            let parts = parts.iter().map(|part| part.map(|value| value as i32));
            return Self {
                parts: parts.collect(),
                bits: 0,
            };
        }
        let most = all().fold(1.0_f64, |most, value| most.max(value.abs()));
        let bits = 31 - (32 - (most as u32).leading_zeros());
        let fixed = |bits: u32| {
            let by = f64::from(1_u32 << bits);
            let all = move |value: f64| libm::rint(value * by);
            parts.iter().map(move |part| part.map(all))
        };
        let fits = |value: f64| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value);
        let bits = match fixed(bits).flatten().all(fits) {
            true => bits,
            false => bits - 1,
        };
        let parts = fixed(bits).map(|part| part.map(|value| value as i32));
        Self {
            parts: parts.collect(),
            bits,
        }
    }
}

/// What takes away what is slower than `hertz`, or what is faster (`low`): Butterworth's, of the
/// first or second order, as SciPy has it. By how many samples there are for one round of that.
fn butterworth(ratio: f64, order: u8, low: bool) -> [f64; 5] {
    let warped = libm::tan(core::f64::consts::PI / ratio);
    if order == 1 {
        let a = (warped - 1.0) / (warped + 1.0);
        return match low {
            true => {
                let b = warped / (warped + 1.0);
                [b, b, 0.0, a, 0.0]
            }
            false => {
                let b = 1.0 / (warped + 1.0);
                [b, -b, 0.0, a, 0.0]
            }
        };
    }
    let square = warped * warped;
    let by = 1.0 / (1.0 + core::f64::consts::SQRT_2 * warped + square);
    let a = [
        2.0 * (square - 1.0) * by,
        (1.0 - core::f64::consts::SQRT_2 * warped + square) * by,
    ];
    match low {
        true => [square * by, 2.0 * square * by, square * by, a[0], a[1]],
        false => [by, -2.0 * by, by, a[0], a[1]],
    }
}

/// What takes away one tone, and so much around it.
fn notch(ratio: f64, quality: f64) -> [f64; 5] {
    let at = 2.0 * core::f64::consts::PI / ratio;
    let gain = 1.0 / (1.0 + libm::tan(at / quality / 2.0));
    let middle = -2.0 * libm::cos(at) * gain;
    [gain, middle, gain, middle, 2.0 * gain - 1.0]
}

/// What a load cell says goes through this first, if somebody wants that: what makes it drift, or
/// buzz, is no push.
pub(crate) fn filter(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    hertz: f32,
) -> Result<Filter, Wrong> {
    let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
    let half = libm::floorf(hertz / 2.0);
    let has = |key| config.get(section, key).is_some();
    let ratio = |at: f32| f64::from(hertz) / f64::from(at);
    let order = |key| -> Result<u8, Wrong> {
        let order = or(key, 2.0, 1.0..=2.0)?;
        match order % 1.0 {
            0.0 => Ok(order as u8),
            _ => Err(wrong(kind, key, Why::Number)),
        }
    };
    let (mut parts, mut range) = (Vec::new(), [0.0, half]);
    let (slow, fast) = (order("drift_filter_delay")?, order("buzz_filter_delay")?);
    let key = "drift_filter_cutoff_frequency";
    if has(key) {
        range[0] = or(key, 0.0, 0.1..=20.0)?;
        parts.push(butterworth(ratio(range[0]), slow, false));
    }
    let key = "buzz_filter_cutoff_frequency";
    if has(key) {
        let least = (half - 1.0).min(80.0);
        range[1] = or(key, 0.0, least..=half)?;
        if range[1] == least || range[1] == half {
            return Err(wrong(kind, key, Why::Number));
        }
        parts.push(butterworth(ratio(range[1]), fast, true));
    }
    let quality = or("notch_filter_quality", 2.0, 0.5..=6.0)?;
    let key = "notch_filter_frequencies";
    for (i, tone) in config.pieces(section, key).enumerate() {
        let tone = tone.parse::<f32>().ok();
        let tone = tone.filter(|tone| i < 2 && range[0] < *tone && *tone < range[1]);
        let tone = tone.ok_or(wrong(kind, key, Why::Number))?;
        parts.push(notch(ratio(tone), quality.into()));
    }
    Ok(Filter::new(&parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As SciPy 1.18 has them: `butter(order, f, btype, fs=320, output="sos")` and `iirnotch`.
    #[test]
    fn what_no_push_is_goes_as_with_scipy() {
        for (is, wanted) in here().iter().zip(SCIPY) {
            for (is, wanted) in is.iter().zip(wanted) {
                assert!((is - wanted).abs() < 1e-12, "{is} for {wanted}");
            }
        }
    }

    fn here() -> [[f64; 5]; 5] {
        [
            butterworth(320.0 / 0.8, 2, false),
            butterworth(320.0 / 3.0, 1, false),
            butterworth(320.0 / 100.0, 2, true),
            butterworth(320.0 / 90.0, 1, true),
            notch(320.0 / 50.0, 2.0),
        ]
    }

    const SCIPY: [[f64; 5]; 5] = [
        [
            0.9889542480671399,
            -1.9779084961342799,
            0.9889542480671399,
            -1.9777864837767636,
            0.9780305084917958,
        ],
        [
            0.9713821585893695,
            -0.9713821585893695,
            0.0,
            -0.942764317178739,
            0.0,
        ],
        [
            0.41816334576189873,
            0.8363266915237975,
            0.41816334576189873,
            0.4629380252910406,
            0.20971535775655462,
        ],
        [
            0.5492457016785821,
            0.5492457016785821,
            0.0,
            0.09849140335716426,
            0.0,
        ],
        [
            0.7996884668409618,
            -0.8885662157318434,
            0.7996884668409618,
            -0.8885662157318432,
            0.5993769336819234,
        ],
    ];
}
