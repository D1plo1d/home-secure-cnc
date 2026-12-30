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

//! Chips that measure how warm it is and say so by two wires, through whichever board they are on.
//! What some of them know of the air besides that nobody here asks for.

use Say::{Again, Read, Write};

/// How long they may be silent until nobody goes by what they have said, in microseconds, and how
/// long one is left alone that does not answer.
pub(crate) const STALE: u64 = 8_000_000;
const ALONE: u64 = 1_000_000;
/// How long an answer may take.
const LATE: u64 = 1_000_000;

/// What one is told next.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Say {
    /// So many of these bytes, and then it needs so many milliseconds.
    Write([u8; 3], u8, u16),
    /// This many are told, and so many read.
    Read([u8; 2], u8, u8),
    /// It goes on from there after so many milliseconds.
    Again(u8, u16),
}

/// Which of Bosch's it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Bosch {
    #[default]
    Unknown,
    Bmp180,
    /// And a BME280.
    Bmp280,
    Bmp388,
    Bme680,
}

/// A talk with one of them.
#[derive(Clone, Debug)]
pub(crate) struct Talk {
    /// Which of [`hs_cnc::PAIRED`].
    kind: u8,
    /// How often it takes a sample for one that it says, and how much that is smoothed, for those
    /// that can be told: `bme280_oversample_temp` and `bme280_iir_filter`.
    how: [u8; 2],
    is: Bosch,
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
            ..Self::new(0, [0; 2])
        }
    }

    /// Whether it is such a one.
    pub fn is_share(&self) -> bool {
        self.measures.is_some()
    }

    pub fn new(kind: u8, how: [u8; 2]) -> Self {
        Self {
            kind,
            how,
            is: Bosch::Unknown,
            at: 0,
            from: 0,
            asked: None,
            notes: [0.0; 4],
            measures: None,
        }
    }

    /// The board has started anew, or it has not answered: from the beginning.
    pub fn forget(&mut self, from: u64) {
        *self = Self {
            from,
            measures: self.measures,
            ..Self::new(self.kind, self.how)
        };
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
        let [often, smooth] = self.how;
        let name = hs_cnc::PAIRED[usize::from(self.kind)];
        match (name, self.is, self.at) {
            // Which of its kin it is. One of them says so elsewhere.
            ("BME280", Bosch::Unknown, 0) => Read([0xd0, 0], 1, 1),
            ("BME280", Bosch::Unknown, _) => Read([0x00, 0], 1, 1),
            ("BME280", Bosch::Bmp388, 1) => Write([0x1b, 0x32, 0], 2, 2),
            ("BME280", _, 1) => Write([0xe0, 0xb6, 0], 2, 500),
            ("BME280", Bosch::Bmp180, 2) => Read([0xb2, 0], 1, 4),
            ("BME280", Bosch::Bmp180, 3) => Read([0xbc, 0], 1, 4),
            ("BME280", Bosch::Bmp180, 4) => Write([0xf4, 0x2e, 0], 2, 10),
            ("BME280", Bosch::Bmp180, 5) => Read([0xf6, 0], 1, 2),
            ("BME280", Bosch::Bmp280, 2) => Read([0x88, 0], 1, 6),
            ("BME280", Bosch::Bmp280, 3) => Write([0xf5, 4 << 5 | (smooth & 7) << 2, 0], 2, 2),
            // It goes on measuring from then on.
            ("BME280", Bosch::Bmp280, 4) => Write([0xf4, often << 5 | 3, 0], 2, 50),
            ("BME280", Bosch::Bmp280, 5) => Read([0xfa, 0], 1, 3),
            ("BME280", Bosch::Bmp388, 2) => Read([0x31, 0], 1, 5),
            ("BME280", Bosch::Bmp388, 3) => Write([0x1c, 0, 0], 2, 2),
            ("BME280", Bosch::Bmp388, 4) => Write([0x1d, 2, 0], 2, 50),
            ("BME280", Bosch::Bmp388, 5) => Read([0x07, 0], 1, 3),
            ("BME280", Bosch::Bme680, 2) => Read([0xe9, 0], 1, 2),
            ("BME280", Bosch::Bme680, 3) => Read([0x8a, 0], 1, 3),
            ("BME280", Bosch::Bme680, 4) => Write([0x75, (smooth & 7) << 2, 0], 2, 2),
            ("BME280", Bosch::Bme680, 5) => Write([0x74, often << 5 | 1, 0], 2, 50),
            ("BME280", Bosch::Bme680, 6) => Read([0x22, 0], 1, 3),
            // Those that are asked for each have to be told so.
            ("BME280", Bosch::Bmp180, _) => Again(4, 800),
            ("BME280", _, _) => Again(5, 800),
            ("LM75", _, 0) => Read([0x00, 0], 1, 2),
            ("LM75", _, _) => Again(0, 800),
            ("SHT3X", _, 0) => Write([0x30, 0x93, 0], 2, 2),
            ("SHT3X", _, 1) => Write([0x30, 0xa2, 0], 2, 2),
            ("SHT3X", _, 2) => Write([0x22, 0x36, 0], 2, 20),
            ("SHT3X", _, 3) => Read([0xe0, 0x00], 2, 6),
            ("SHT3X", _, _) => Again(3, 1000),
            ("AHT10" | "AHT1X", _, 0) => Write([0xe1, 0x08, 0x00], 3, 40),
            ("AHT2X", _, 0) => Write([0xbe, 0x08, 0x00], 3, 100),
            ("AHT3X", _, 0) => Again(1, 100),
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", _, 1) => Write([0xac, 0x33, 0x00], 3, 110),
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", _, 2) => Read([0, 0], 0, 6),
            // It gets warm itself if it is asked much more often.
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", _, _) => Again(1, 2000),
            // An HTU21D and all that are like it.
            (_, _, 0) => Write([0xfe, 0, 0], 1, 150),
            (_, _, 1) => Write([0xf3, 0, 0], 1, 100),
            (_, _, 2) => Read([0, 0], 0, 3),
            _ => Again(1, 2000),
        }
    }

    /// What it is told now, if it is time for that: how many of these bytes, and how many it is to
    /// answer with.
    pub fn next(&mut self, now: u64) -> Option<([u8; 3], u8, u8)> {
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
            Write(bytes, len, ms) => {
                (self.at, self.from) = (self.at + 1, after(ms));
                Some((bytes, len, 0))
            }
            Read([a, b], len, reads) => {
                self.asked = Some(now);
                Some(([a, b, 0], len, reads))
            }
        }
    }

    /// It has answered, or nobody has: `is_there`. How warm it is, °C, if that is what it said.
    pub fn hear(&mut self, now: u64, is_there: bool, bytes: &[u8]) -> Option<f32> {
        if !is_there {
            // This one says so, too, if it has not measured anything new.
            let waits = hs_cnc::PAIRED[usize::from(self.kind)] == "SHT3X" && self.at == 3;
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
            return Some(says as f32 * measures.share);
        }
        let low = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let signed = |value: u16| f64::from(value as i16);
        let temp = match (hs_cnc::PAIRED[usize::from(self.kind)], self.is, at) {
            ("BME280", Bosch::Unknown, _) => {
                self.at = 1;
                self.is = match bytes[0] {
                    0x55 => Bosch::Bmp180,
                    0x58 | 0x60 => Bosch::Bmp280,
                    0x61 => Bosch::Bme680,
                    0x50 => Bosch::Bmp388,
                    _ if at == 0 => return None,
                    _ => {
                        self.forget(now + ALONE);
                        return None;
                    }
                };
                return None;
            }
            ("BME280", Bosch::Bmp180, 2) => {
                (self.notes[0], self.notes[1]) = (high(0).into(), high(2).into());
                return None;
            }
            ("BME280", Bosch::Bmp180, 3) => {
                (self.notes[2], self.notes[3]) = (signed(high(0)), signed(high(2)));
                return None;
            }
            ("BME280", Bosch::Bmp280, 2) => {
                self.notes = [low(0).into(), signed(low(2)), signed(low(4)), 0.0];
                return None;
            }
            ("BME280", Bosch::Bmp388, 2) => {
                self.notes = [
                    f64::from(low(0)) * 256.0,
                    f64::from(low(2)) / 1_073_741_824.0,
                    f64::from(bytes[4] as i8) / 281_474_976_710_656.0,
                    0.0,
                ];
                return None;
            }
            ("BME280", Bosch::Bme680, 2) => {
                self.notes[0] = low(0).into();
                return None;
            }
            ("BME280", Bosch::Bme680, 3) => {
                (self.notes[1], self.notes[2]) = (signed(low(0)), f64::from(bytes[2] as i8));
                return None;
            }
            ("BME280", Bosch::Bmp180, _) => {
                let [ac5, ac6, mc, md] = self.notes;
                let one = (f64::from(high(0)) - ac6) * ac5 / 32768.0;
                (one + mc * 2048.0 / (one + md) + 8.0) / 160.0
            }
            ("BME280", Bosch::Bmp388, _) => {
                let raw = f64::from(low(0)) + f64::from(bytes[2]) * 65536.0;
                // It has not measured anything yet.
                if raw == 8_388_608.0 {
                    return None;
                }
                let [t1, t2, t3, _] = self.notes;
                let part = raw - t1;
                (t2 * part + part * part * t3).clamp(-40.0, 85.0)
            }
            ("BME280", _, _) => {
                let raw = u32::from(high(0)) << 4 | u32::from(bytes[2]) >> 4;
                if raw == 0x80000 {
                    return None;
                }
                let ([t1, t2, t3, _], raw) = (self.notes, f64::from(raw));
                let part = raw / 131_072.0 - t1 / 8192.0;
                ((raw / 16384.0 - t1 / 1024.0) * t2 + part * part * t3) / 5120.0
            }
            ("LM75", ..) => f64::from(bytes[0] as i8) + f64::from(bytes[1] >> 7) * 0.5,
            ("SHT3X", ..) => {
                self.notes[0] = 0.0;
                (check(0xff, &bytes[..2]) == bytes[2])
                    .then(|| -45.0 + 175.0 * f64::from(high(0)) / 65535.0)?
            }
            ("AHT10" | "AHT1X" | "AHT2X" | "AHT3X", ..) => {
                // It is not done yet.
                if bytes[0] & 0x80 != 0 {
                    return None;
                }
                let raw = u32::from(bytes[3] & 0x0f) << 16 | u32::from(high(4));
                f64::from(raw) * 200.0 / 1_048_576.0 - 50.0
            }
            _ => (check(0, &bytes[..2]) == bytes[2])
                .then(|| 0.002_681 * f64::from(high(0)) - 46.85)?,
        };
        Some(temp as f32)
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

    /// What `tools/klipper/paired.py` has Klipper's own code make of the same.
    #[test]
    fn klipper_makes_the_same_of_it() {
        let mut count = 0;
        for line in include_str!("paired.txt").lines() {
            let mut parts = line.split(' ');
            let (Some(name), Some(hex), Some(wanted)) = (parts.next(), parts.next(), parts.next())
            else {
                panic!("{line}");
            };
            let digit = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            let inside: Vec<u8> = (0..hex.len()).step_by(2).map(digit).collect();
            let kind = hs_cnc::PAIRED.iter().position(|it| *it == name).unwrap();
            let mut talk = Talk::new(kind as u8, [2, 1]);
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
            let wanted: f64 = wanted.parse().unwrap();
            let is = f64::from(found[0]);
            assert!(
                (is - wanted).abs() <= wanted.abs() * 1e-6 + 1e-5,
                "{name} {is} {wanted}"
            );
            count += 1;
        }
        assert_eq!(count, 72);
    }

    #[test]
    fn what_does_not_answer_is_asked_again() {
        for kind in 0..hs_cnc::PAIRED.len() as u8 {
            let mut talk = Talk::new(kind, [2, 1]);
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
