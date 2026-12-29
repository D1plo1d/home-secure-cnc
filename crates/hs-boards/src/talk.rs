// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020  Eric Callahan <arksine.code@gmail.com>
// Copyright (C) 2020  Lucio Tarantino <lucio.tarantino@gmail.com>
// Copyright (C) 2020  Boleslaw Ciesielski <combolek@users.noreply.github.com>
// Copyright (C) 2023  Scott Mudge <mail@scottmudge.com>
// Copyright (C) 2024  Timofey Titovets <nefelim4ag@gmail.com>
// Copyright (C) 2025  Lev Voronov <minicx@disroot.org>
//
// What these chips are told, and what comes of what they say, is as Klipper's klippy/extras has it
// (bme280.py, htu21d.py, lm75.py, aht10.py and sht3x.py, https://www.klipper3d.org), rewritten in
// Rust.

//! Chips that measure how warm it is and say so by two wires, through whichever board they are on,
//! and what some of them know of the air besides.

use crate::bosch::{Bosch, Chip};
use crate::voc::Voc;
use Say::{Again, Long, Read, Write};
use hs_cnc::Weather;

/// How long they may be silent until nobody goes by what they have said, in microseconds, and how
/// long one is left alone that does not answer.
pub(crate) const STALE: u64 = 8_000_000;
const ALONE: u64 = 1_000_000;
/// How long an answer may take.
const LATE: u64 = 1_000_000;

/// What one is told next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Say {
    /// So many of these bytes, and then it needs so many milliseconds.
    Write([u8; 3], u8, u16),
    /// The same of eight.
    Long([u8; 8], u16),
    /// This many are told, and so many read.
    Read([u8; 2], u8, u8),
    /// It goes on from there after so many milliseconds.
    Again(u8, u16),
}

/// What one of them says, as it is: how warm (°C), damp (%) and dense (hPa) the air is, and what is in
/// it. Nothing that is no number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    pub temp: f64,
    pub damp: f64,
    pub press: f64,
    pub gas: f64,
    /// From 1 to 500.
    pub quality: f64,
}

impl Default for Reading {
    fn default() -> Self {
        let none = f64::NAN;
        Self {
            temp: none,
            damp: none,
            press: none,
            gas: none,
            quality: none,
        }
    }
}

impl Reading {
    fn warm(temp: f64) -> Self {
        Self {
            temp,
            ..Self::default()
        }
    }

    /// What there is of that but how warm it is.
    pub fn air(&self) -> Weather {
        let known = |is: f64| (!is.is_nan()).then_some(is as f32);
        Weather {
            damp: known(self.damp),
            press: known(self.press),
            gas: known(self.gas),
            quality: known(self.quality),
        }
    }
}

/// How one is told to measure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// As it does by itself.
    Usual,
    /// One of Bosch's.
    Bosch(Bosch),
    /// An SGP40: whether it is told to begin anew first, and which of the machine's sensors say how
    /// warm and how damp the air is.
    Air([Option<u8>; 2]),
}

/// A talk with one of them.
#[derive(Clone, Debug)]
pub(crate) struct Talk {
    /// Which of [`hs_cnc::PAIRED`].
    kind: u8,
    how: How,
    bosch: Option<Chip>,
    voc: Option<Voc>,
    /// How warm and how damp the air is, for one that has to be told.
    around: [f64; 2],
    at: u8,
    from: u64,
    asked: Option<u64>,
    /// What it knows of itself.
    notes: [f64; 4],
    measures: Option<Measures>,
}

/// How a chip that measures voltages is told to measure one: an ADS1115 or its kin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    /// What it is told for that.
    pub how: u16,
    /// What share of its supply one more of what it says is.
    pub share: f32,
    /// Whether what it says is only in the highest twelve bits.
    pub is_short: bool,
    /// Which of those is it that take turns, and of how many.
    pub turn: [u8; 2],
}

/// How long each of them has its turn, in microseconds.
const TURN: u64 = 100_000;

impl Talk {
    /// With a chip that measures voltages. It says what share of the supply that is.
    pub fn measures(how: Measures) -> Self {
        Self {
            measures: Some(how),
            ..Self::new(0, How::Usual)
        }
    }

    /// Whether it is such a one.
    pub fn is_share(&self) -> bool {
        self.measures.is_some()
    }

    pub fn new(kind: u8, how: How) -> Self {
        Self {
            kind,
            how,
            bosch: match how {
                How::Bosch(how) => Some(Chip::new(how)),
                _ => None,
            },
            voc: matches!(how, How::Air(_)).then(Voc::new),
            around: [25.0, 50.0],
            at: 0,
            from: 0,
            asked: None,
            notes: [0.0; 4],
            measures: None,
        }
    }

    /// The board has started anew, or it has not answered: from the beginning.
    pub fn forget(&mut self, from: u64) {
        (self.at, self.from, self.asked, self.notes) = (0, from, None, [0.0; 4]);
        if let Some(chip) = &mut self.bosch {
            chip.forget();
        }
    }

    fn says(&self) -> Say {
        if let Some(measures) = self.measures {
            let [high, low] = measures.how.to_be_bytes();
            return match self.at {
                // At its slowest here it takes 8 ms for that.
                0 => Write([1, high, low], 3, 12),
                1 => Read([1, 0], 1, 2),
                2 => Read([0, 0], 1, 2),
                // Klipper asks a sensor every 300 ms.
                _ => Again(0, 200),
            };
        }
        if let Some(chip) = &self.bosch {
            return chip.says(self.at);
        }
        let name = hs_cnc::PAIRED[usize::from(self.kind)];
        match (name, self.at) {
            ("LM75", 0) => Read([0x00, 0], 1, 2),
            ("LM75", _) => Again(0, 800),
            ("SHT3X", 0) => Write([0x30, 0x93, 0], 2, 2),
            ("SHT3X", 1) => Write([0x30, 0xa2, 0], 2, 2),
            ("SHT3X", 2) => Write([0x22, 0x36, 0], 2, 20),
            ("SHT3X", 3) => Read([0xe0, 0x00], 2, 6),
            ("SHT3X", _) => Again(3, 1000),
            ("AHT10" | "AHT1X", 0) => Write([0xe1, 0x08, 0x00], 3, 40),
            ("AHT2X", 0) => Write([0xbe, 0x08, 0x00], 3, 100),
            ("AHT3X", 0) => Again(1, 100),
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", 1) => Write([0xac, 0x33, 0x00], 3, 110),
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", 2) => Read([0, 0], 0, 6),
            // It gets warm itself if it is asked much more often.
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", _) => Again(1, 2000),
            ("SGP40", 0) => Write([0x36, 0x15, 0], 2, 2),
            // It looks at itself.
            ("SGP40", 1) => Write([0x28, 0x0e, 0], 2, 330),
            ("SGP40", 2) => Read([0, 0], 0, 3),
            // How good the air is goes by once a second, and by how warm and damp it is.
            ("SGP40", 3) => {
                let [temp, damp] = self.around;
                let part = |share: f64| {
                    let [a, b] = (libm::rint(share * 65_535.0) as u16).to_be_bytes();
                    [a, b, check(0xff, &[a, b])]
                };
                let [a, b, c] = part(damp / 100.0);
                let [d, e, f] = part((temp + 45.0) / 175.0);
                Long([0x26, 0x0f, a, b, c, d, e, f], 950)
            }
            ("SGP40", 4) => Read([0, 0], 0, 3),
            ("SGP40", _) => Again(3, 50),
            // An HTU21D and all that are like it.
            (_, 0) => Write([0xfe, 0, 0], 1, 150),
            (_, 1) => Write([0xf3, 0, 0], 1, 100),
            (_, 2) => Read([0, 0], 0, 3),
            (_, 3) => Write([0xf5, 0, 0], 1, 100),
            (_, 4) => Read([0, 0], 0, 3),
            _ => Again(1, 2000),
        }
    }

    /// What it is told now, if it is time for that: how many of these bytes, and how many it is to
    /// answer with.
    pub fn next(&mut self, now: u64) -> Option<([u8; 8], u8, u8)> {
        if self.asked.is_some_and(|at| now.saturating_sub(at) > LATE) {
            self.forget(now + ALONE);
        }
        if self.asked.is_some() || now < self.from {
            return None;
        }
        // The others on that chip must not come in between.
        if let Some(Measures {
            turn: [own, all], ..
        }) = self.measures
            && self.at == 0
            && now / TURN % u64::from(all) != own.into()
        {
            return None;
        }
        let after = |ms: u16| now + u64::from(ms) * 1000;
        match self.says() {
            Again(at, ms) => {
                (self.at, self.from) = (at, after(ms));
                None
            }
            Write([a, b, c], len, ms) => {
                (self.at, self.from) = (self.at + 1, after(ms));
                Some(([a, b, c, 0, 0, 0, 0, 0], len, 0))
            }
            Long(bytes, ms) => {
                (self.at, self.from) = (self.at + 1, after(ms));
                Some((bytes, 8, 0))
            }
            Read([a, b], len, reads) => {
                self.asked = Some(now);
                Some(([a, b, 0, 0, 0, 0, 0, 0], len, reads))
            }
        }
    }

    /// Which of the machine's sensors say how warm and how damp the air is, if this one has to be
    /// told.
    pub fn needs(&self) -> Option<[Option<u8>; 2]> {
        match self.how {
            How::Air(which) => Some(which),
            _ => None,
        }
    }

    /// What those say. Without one for how damp it is that is worked out for air that is half as
    /// damp as it can be at 25 °C.
    pub fn is_around(&mut self, temp: Option<f32>, damp: Option<f32>) {
        let vapour = |temp: f64| 17.62 * temp / (243.12 + temp);
        if let Some(temp) = temp {
            self.around[0] = f64::from(temp).clamp(-45.0, 130.0);
        }
        self.around[1] = match (temp, damp) {
            (_, Some(damp)) => f64::from(damp).clamp(0.0, 100.0),
            (Some(_), None) => {
                let off = vapour(25.0) - vapour(self.around[0]);
                (libm::exp(off.min(10.0)) * 50.0).clamp(0.0, 100.0)
            }
            _ => 50.0,
        };
    }

    /// It has answered, or nobody has: `is_there`. What it said, if that is all of it.
    pub fn hear(&mut self, now: u64, is_there: bool, bytes: &[u8]) -> Option<Reading> {
        let name = hs_cnc::PAIRED[usize::from(self.kind)];
        if !is_there {
            // This one says so, too, if it has not measured anything new.
            let waits = name == "SHT3X" && self.at == 3 && self.bosch.is_none();
            match waits && self.notes[0] < 5.0 {
                true => {
                    self.notes[0] += 1.0;
                    (self.asked, self.from) = (None, now + 500_000);
                }
                false => self.forget(now + ALONE),
            }
            return None;
        }
        self.asked.take()?;
        let Read(_, _, wanted) = self.says() else {
            return None;
        };
        let Some(bytes) = bytes.get(..usize::from(wanted)) else {
            self.forget(now + ALONE);
            return None;
        };
        let at = self.at;
        self.at += 1;
        let high = |i: usize| u16::from_be_bytes([bytes[i], bytes[i + 1]]);
        if let Some(measures) = self.measures {
            if at == 1 {
                // It has measured that, and nothing else, once it rests.
                if high(0) != measures.how {
                    self.forget(now + TURN / 2);
                }
                return None;
            }
            let says = i32::from(high(0) >> if measures.is_short { 4 } else { 0 });
            return Some(Reading::warm(f64::from(says) * f64::from(measures.share)));
        }
        if let Some(chip) = &mut self.bosch {
            let Ok((goes_on, reading)) = chip.hears(at, bytes) else {
                self.forget(now + ALONE);
                return None;
            };
            if let Some(to) = goes_on {
                // It is not done yet if that is the same again.
                self.from = if to == at { now + 20_000 } else { self.from };
                self.at = to;
            }
            return reading;
        }
        match name {
            "LM75" => Some(Reading::warm(
                f64::from(bytes[0] as i8) + f64::from(bytes[1] >> 7) * 0.5,
            )),
            "SHT3X" => {
                self.notes[0] = 0.0;
                let damp = 100.0 * f64::from(high(3)) / 65_535.0;
                let is_sound = |i: usize| check(0xff, &bytes[i..i + 2]) == bytes[i + 2];
                is_sound(0).then(|| Reading {
                    damp: if is_sound(3) { damp } else { f64::NAN },
                    ..Reading::warm(-45.0 + 175.0 * f64::from(high(0)) / 65_535.0)
                })
            }
            "AHT10" | "AHT1X" | "AHT2X" | "AHT3X" => {
                // It is not done yet.
                if bytes[0] & 0x80 != 0 {
                    return None;
                }
                let raw = u32::from(bytes[3] & 0x0f) << 16 | u32::from(high(4));
                let damp = u32::from_be_bytes([0, bytes[1], bytes[2], bytes[3]]) >> 4;
                Some(Reading {
                    // Klipper has it in whole ones.
                    damp: libm::floor(f64::from(damp) * 100.0 / 1_048_576.0),
                    ..Reading::warm(f64::from(raw) * 200.0 / 1_048_576.0 - 50.0)
                })
            }
            "SGP40" => {
                let voc = self.voc.as_mut()?;
                if at == 2 || check(0xff, &bytes[..2]) != bytes[2] {
                    return None;
                }
                let [temp, damp] = self.around;
                Some(Reading {
                    damp,
                    gas: high(0).into(),
                    quality: voc.takes(high(0)),
                    ..Reading::warm(temp)
                })
            }
            _ => {
                if check(0, &bytes[..2]) != bytes[2] {
                    return None;
                }
                // How warm it is first, and then how damp.
                let is = f64::from(high(0));
                let part = if at == 2 { 0 } else { 1 };
                self.notes[part] = match part {
                    0 => 0.002_681 * is - 46.85,
                    _ => (0.001_907 * f64::from(high(0) ^ 2) - 6.0).clamp(0.0, 100.0),
                };
                self.notes[2 + part] = 1.0;
                let known = |part: usize| match self.notes[2 + part] > 0.0 {
                    true => self.notes[part],
                    false => f64::NAN,
                };
                (!known(0).is_nan()).then(|| Reading {
                    damp: known(1),
                    ..Reading::warm(known(0))
                })
            }
        }
    }
}

/// What these end with, for others to see that nothing got lost.
fn check(from: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(from, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| (crc << 1) ^ ((crc >> 7) * 0x31))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const HOW: How = How::Bosch(Bosch {
        temp: 2,
        damp: 2,
        press: 2,
        filter: 1,
        heats: [320, 150],
    });

    fn talk(kind: usize) -> Talk {
        Talk::new(
            kind as u8,
            match hs_cnc::PAIRED[kind] {
                "BME280" => HOW,
                "SGP40" => How::Air([None; 2]),
                _ => How::Usual,
            },
        )
    }

    /// What `tools/klipper/paired.py` has Klipper's own code make of the same.
    #[test]
    fn klipper_makes_the_same_of_it() {
        let mut count = 0;
        for line in include_str!("paired.txt").lines() {
            let mut parts = line.split(' ');
            let (Some(name), Some(hex)) = (parts.next(), parts.next()) else {
                panic!("{line}");
            };
            let wanted: Vec<f64> = parts.map(|part| part.parse().unwrap()).collect();
            if name == "VOC" {
                is_as_good(hex.parse().unwrap(), &wanted);
                count += 1;
                continue;
            }
            let digit = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            let inside: Vec<u8> = (0..hex.len()).step_by(2).map(digit).collect();
            let kind = hs_cnc::PAIRED.iter().position(|it| *it == name).unwrap();
            let mut talk = talk(kind);
            let mut found = Vec::new();
            for ms in 0..20_000 {
                let now = ms * 1000;
                let Some((bytes, _, reads)) = talk.next(now) else {
                    continue;
                };
                if reads > 0 {
                    let from = if inside.len() == 256 { bytes[0] } else { 0 };
                    let says = &inside[usize::from(from)..][..usize::from(reads)];
                    found.extend(talk.hear(now, true, says));
                }
            }
            // It goes on saying so.
            assert!(found.len() > 7, "{name} {found:?}");
            // The first may not have measured all.
            let Reading {
                temp,
                damp,
                press,
                gas,
                ..
            } = found[4];
            for (is, wanted) in [temp, damp, press, gas].into_iter().zip(&wanted) {
                assert!(
                    is.is_nan() && wanted.is_nan() || crate::bosch::is_close(is, *wanted),
                    "{name} {:?} {wanted:?}",
                    found[4]
                );
            }
            count += 1;
        }
        assert_eq!(count, 76);
    }

    fn is_as_good(seed: u32, wanted: &[f64]) {
        let mut at = seed;
        let mut chance = || {
            at = at.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            at >> 16
        };
        let (mut voc, mut base) = (Voc::new(), 0);
        for second in 0..20_000 {
            if second % 700 == 0 {
                base = 24_000 + chance() % 9000;
            }
            let is = voc.takes((base + chance() % 200) as u16);
            if second % 100 == 99 {
                assert_eq!(is, wanted[second / 100], "{seed}: {second}");
            }
        }
    }

    #[test]
    fn what_does_not_answer_is_asked_again() {
        for kind in 0..hs_cnc::PAIRED.len() {
            let mut talk = talk(kind);
            // Nobody is there; or what it says gets lost.
            for is_there in [Some(false), None] {
                let mut tells = 0;
                for ms in 0..30_000 {
                    if talk.next(ms * 1000).is_some() {
                        tells += 1;
                        if let Some(is_there) = is_there {
                            assert_eq!(talk.hear(ms * 1000, is_there, &[]), None);
                        }
                    }
                }
                assert!((10..=80).contains(&tells), "{kind} {tells}");
                talk.forget(0);
            }
        }
    }
}
