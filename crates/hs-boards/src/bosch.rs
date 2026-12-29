// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020  Eric Callahan <arksine.code@gmail.com>
//
// What these chips are told, and what comes of what they say, is as Klipper's
// klippy/extras/bme280.py has it (https://www.klipper3d.org), rewritten in Rust.

//! Bosch's chips that measure the air around them: how warm it is, how damp, how high its pressure
//! is, and one what is in it.

use crate::talk::{Reading, Say};
use Say::{Again, Read, Write};
#[cfg(test)]
use libm::fabs;

/// Which of them it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Unknown,
    Bmp180,
    Bmp280,
    Bme280,
    Bmp388,
    Bme680,
}
use Kind::{Bme280, Bme680, Bmp180, Bmp280, Bmp388, Unknown};

/// How it is to measure: how many samples it takes for each, as powers of two, how much it smooths
/// them, and how hot (°C) and for how long (ms) it heats what is in the air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bosch {
    /// Of how warm it is.
    pub temp: u8,
    /// Of how damp it is.
    pub damp: u8,
    /// Of how high the pressure is.
    pub press: u8,
    /// How much it is smoothed.
    pub filter: u8,
    /// See above.
    pub heats: [u16; 2],
}

/// One of them.
#[derive(Clone, Debug)]
pub(crate) struct Chip {
    how: Bosch,
    is: Kind,
    /// What it knows of itself, from two places, and of its heater.
    notes: [u8; 42],
    own: [u8; 4],
    /// One out of four times what is in the air is measured, too, which takes long.
    round: u8,
    gas: f64,
}

/// By how much what is in the air counts in each of its ranges.
const RANGES: [(f64, f64); 16] = [
    (1.0, 8_000_000.0),
    (1.0, 4_000_000.0),
    (1.0, 2_000_000.0),
    (1.0, 1_000_000.0),
    (1.0, 499_500.499_5),
    (0.99, 248_262.164_8),
    (1.0, 125_000.0),
    (0.992, 63_004.032_26),
    (1.0, 31_281.281_28),
    (1.0, 15_625.0),
    (0.998, 7_812.5),
    (0.995, 3_906.25),
    (1.0, 1_953.125),
    (0.99, 976.562_5),
    (1.0, 488.281_25),
    (1.0, 244.140_625),
];

/// Where it goes on from once all is set up.
const fn first(is: Kind) -> u8 {
    match is {
        Bmp180 => 3,
        Bmp388 => 5,
        Bme680 => 11,
        _ => 7,
    }
}

impl Chip {
    pub fn new(how: Bosch) -> Self {
        Self {
            how,
            is: Unknown,
            notes: [0; 42],
            own: [0; 4],
            round: 0,
            gas: f64::NAN,
        }
    }

    /// From the beginning.
    pub fn forget(&mut self) {
        *self = Self::new(self.how);
    }

    pub fn says(&self, at: u8) -> Say {
        let Bosch {
            temp,
            damp,
            press,
            filter,
            heats,
        } = self.how;
        let filter = (filter & 7) << 2;
        // The longest that a sample of all of them takes, and some more.
        let takes = 5 + 5 * (1 << temp.min(5) | 1 << damp.min(5) | 1 << press.min(5)) / 2;
        match (self.is, at) {
            // Which of its kin it is. One of them says so elsewhere.
            (Unknown, 0) => Read([0xd0, 0], 1, 1),
            (Unknown, _) => Read([0x00, 0], 1, 1),
            (Bmp388, 1) => Write([0x1b, 0x33, 0], 2, 2),
            (_, 1) => Write([0xe0, 0xb6, 0], 2, 500),
            (Bmp180, 2) => Read([0xaa, 0], 1, 22),
            (Bmp180, 3) => Write([0xf4, 0x2e, 0], 2, 10),
            (Bmp180, 4) => Read([0xf6, 0], 1, 2),
            (Bmp180, 5) => Write([0xf4, 0x34 | (press & 3) << 6, 0], 2, 30),
            (Bmp180, 6) => Read([0xf6, 0], 1, 3),
            (Bmp388, 2) => Read([0x31, 0], 1, 21),
            (Bmp388, 3) => Write([0x1c, 0, 0], 2, 2),
            (Bmp388, 4) => Write([0x1d, 2, 0], 2, 50),
            (Bmp388, 5) => Read([0x04, 0], 1, 6),
            (_, 2) => Read([0x88, 0], 1, 26),
            // One of them has none of this, and says what it likes there.
            (_, 3) => Read([0xe1, 0], 1, 16),
            (Bmp280 | Bme280, 4) => Write([0xf5, 4 << 5 | filter, 0], 2, 2),
            (Bmp280, 5) => Again(6, 0),
            (Bme280, 5) => Write([0xf2, damp, 0], 2, 2),
            // It goes on measuring from then on.
            (Bmp280 | Bme280, 6) => Write([0xf4, temp << 5 | press << 2 | 3, 0], 2, 50),
            (Bmp280, 7) => Read([0xf7, 0], 1, 6),
            (Bme280, 7) => Read([0xf7, 0], 1, 8),
            (Bme680, 4) => Read([0x00, 0], 1, 3),
            (Bme680, 5) => Read([0x04, 0], 1, 1),
            (Bme680, 6) => Write([0x75, filter, 0], 2, 2),
            (Bme680, 7) => Write([0x72, damp & 7, 0], 2, 2),
            (Bme680, 8) => Write([0x64, long(heats[1]), 0], 2, 2),
            (Bme680, 9) => Write([0x5a, self.heat(heats[0].into()), 0], 2, 2),
            (Bme680, 10) => Write([0x50, 96, 0], 2, 2),
            // Those that are asked for each have to be told so.
            (Bme680, 11) => Write([0x71, if self.round == 0 { 0x10 } else { 0 }, 0], 2, 2),
            (Bme680, 12) => {
                let heats = if self.round == 0 { heats[1] } else { 0 };
                let all = temp << 5 | press << 2 | 1;
                Write([0x74, all, 0], 2, takes + heats)
            }
            (Bme680, 13) => Read([0x1d, 0], 1, 15),
            (is, _) => Again(first(is), 800),
        }
    }

    /// What it has answered to that, and what comes of it. `Err` if it makes no sense, and
    /// otherwise where it goes on if that is not the next.
    pub fn hears(&mut self, at: u8, bytes: &[u8]) -> Result<(Option<u8>, Option<Reading>), ()> {
        let raw = |i: usize| {
            f64::from(u32::from_be_bytes([0, bytes[i], bytes[i + 1], bytes[i + 2]]) >> 4)
        };
        match (self.is, at) {
            (Unknown, _) => {
                self.is = match bytes[0] {
                    0x55 => Bmp180,
                    0x58 => Bmp280,
                    0x60 => Bme280,
                    0x61 => Bme680,
                    0x50 => Bmp388,
                    _ if at == 0 => return Ok((None, None)),
                    _ => return Err(()),
                };
                return Ok((Some(1), None));
            }
            (_, 2) => {
                self.notes[..bytes.len()].copy_from_slice(bytes);
                return Ok((None, None));
            }
            (Bmp280 | Bme280 | Bme680, 3) => {
                self.notes[26..].copy_from_slice(bytes);
                return Ok((None, None));
            }
            (Bme680, 4) => {
                self.own[..3].copy_from_slice(bytes);
                return Ok((None, None));
            }
            (Bme680, 5) => {
                self.own[3] = bytes[0];
                return Ok((None, None));
            }
            (Bmp180, 4) => {
                // There is room for that: it knows less of itself than the others.
                self.notes[40..].copy_from_slice(bytes);
                return Ok((None, None));
            }
            _ => {}
        }
        let mut air = Reading::default();
        match self.is {
            Bmp180 => {
                let warm = f64::from(u16::from_be_bytes([self.notes[40], self.notes[41]]));
                let [temp, fine] = self.temp_180(warm);
                let press = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
                let press = press >> (8 - (self.how.press & 3));
                air.temp = temp;
                air.press = self.press_180(fine, press.into()) / 100.0;
            }
            Bmp388 => {
                let all = |i: usize| {
                    f64::from(u32::from_le_bytes([
                        bytes[i],
                        bytes[i + 1],
                        bytes[i + 2],
                        0,
                    ]))
                };
                // It has not measured anything yet.
                if all(3) == 8_388_608.0 {
                    return Ok((None, None));
                }
                air.temp = self.temp_388(all(3));
                air.press = self.press_388(air.temp, all(0)) / 100.0;
            }
            Bmp280 | Bme280 => {
                if raw(3) == 524_288.0 {
                    return Ok((None, None));
                }
                let fine = self.fine(
                    [self.u16(0).into(), self.i16(2).into(), self.i16(4).into()],
                    raw(3),
                );
                air.temp = fine / 5120.0;
                air.press = self.press_280(fine, raw(0)) / 100.0;
                if self.is == Bme280 {
                    let damp = u16::from_be_bytes([bytes[6], bytes[7]]);
                    air.damp = self.damp_280(fine, damp.into());
                }
            }
            _ => {
                // It is not done yet, or was not asked.
                if bytes[0] & 0x20 != 0 {
                    return Ok((Some(at), None));
                }
                let has = bytes[0] & 0x80 != 0 && raw(5) != 524_288.0;
                let (gas, state) = (bytes[13], bytes[14]);
                if self.round == 0 && state & 0x20 != 0 {
                    let gas = u16::from(gas) << 2 | u16::from(state) >> 6;
                    self.gas = self.gas_680(gas.into(), (state & 0x0f).into());
                }
                self.round = (self.round + 1) % 4;
                if !has {
                    return Ok((None, None));
                }
                let dig = [self.u16(34).into(), self.i16(2).into(), self.i8(4).into()];
                let fine = self.fine(dig, raw(5));
                air.temp = fine / 5120.0;
                air.press = self.press_680(fine, raw(2)) / 100.0;
                let damp = u16::from_be_bytes([bytes[8], bytes[9]]);
                air.damp = self.damp_680(air.temp, damp.into());
                air.gas = self.gas;
            }
        }
        Ok((None, Some(air)))
    }

    // What it knows of itself, by where that is.

    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.notes[at], self.notes[at + 1]])
    }

    fn i16(&self, at: usize) -> i16 {
        self.u16(at) as i16
    }

    fn i8(&self, at: usize) -> i8 {
        self.notes[at] as i8
    }

    /// Of the first of them, the other way round.
    fn old(&self, i: usize) -> f64 {
        let is = u16::from_be_bytes([self.notes[2 * i], self.notes[2 * i + 1]]);
        // Three of them are never less than nothing.
        match i {
            3..=5 => is.into(),
            _ => (is as i16).into(),
        }
    }

    // What the numbers come to. Those of the names are the chips' own.

    fn fine(&self, [t1, t2, t3]: [f64; 3], raw: f64) -> f64 {
        let part = raw / 131_072.0 - t1 / 8192.0;
        (raw / 16384.0 - t1 / 1024.0) * t2 + part * part * t3
    }

    fn press_280(&self, fine: f64, raw: f64) -> f64 {
        let p = |i: usize| f64::from(self.i16(4 + 2 * i));
        let mut a = fine / 2.0 - 64_000.0;
        let b = a * a * p(6) / 32_768.0 + a * p(5) * 2.0;
        let b = b / 4.0 + p(4) * 65_536.0;
        a = (p(3) * a * a / 524_288.0 + p(2) * a) / 524_288.0;
        a = (1.0 + a / 32_768.0) * f64::from(self.u16(6));
        if a == 0.0 {
            return 0.0;
        }
        let is = (1_048_576.0 - raw - b / 4096.0) * 6250.0 / a;
        let a = p(9) * is * is / 2_147_483_648.0;
        is + (a + is * p(8) / 32_768.0 + p(7)) / 16.0
    }

    fn press_680(&self, fine: f64, raw: f64) -> f64 {
        let (word, byte) = (|at| f64::from(self.i16(at)), |at| f64::from(self.i8(at)));
        let mut a = fine / 2.0 - 64_000.0;
        let b = a * a * byte(17) / 131_072.0 + a * word(14) * 2.0;
        let b = b / 4.0 + word(12) * 65_536.0;
        a = (f64::from(self.notes[10]) * a * a / 16_384.0 + word(8) * a) / 524_288.0;
        a = (1.0 + a / 32_768.0) * f64::from(self.u16(6));
        if a == 0.0 {
            return 0.0;
        }
        let is = (1_048_576.0 - raw - b / 4096.0) * 6250.0 / a;
        let a = word(22) * is * is / 2_147_483_648.0;
        let part = is / 256.0;
        let c = part * part * part * (f64::from(self.notes[24]) / 131_072.0);
        is + (a + is * word(20) / 32_768.0 + c + byte(16) * 128.0) / 16.0
    }

    /// Twelve bits in two bytes, of which it shares the one with another.
    fn twelve(high: u8, low: u8) -> f64 {
        f64::from(i16::from_be_bytes([high, low << 4]) >> 4)
    }

    fn damp_280(&self, fine: f64, raw: f64) -> f64 {
        let own = &self.notes[26..];
        let h1 = f64::from(self.notes[25]);
        let (h2, h3) = (f64::from(self.i16(26)), f64::from(own[2]));
        let h4 = Self::twelve(own[3], own[4] & 0x0f);
        let h5 = Self::twelve(own[5], own[4] >> 4);
        let h6 = f64::from(own[6] as i8);
        let is = fine - 76_800.0;
        let a = raw - (h4 * 64.0 + h5 / 16_384.0 * is);
        let b = 1.0 + h6 / 67_108_864.0 * is * (1.0 + h3 / 67_108_864.0 * is);
        let is = a * (h2 / 65_536.0 * b);
        (is * (1.0 - h1 * is / 524_288.0)).clamp(0.0, 100.0)
    }

    fn damp_680(&self, temp: f64, raw: f64) -> f64 {
        let own = &self.notes[26..];
        let byte = |at: usize| f64::from(own[at] as i8);
        let h1 = Self::twelve(own[2], own[1] & 0x0f);
        let h2 = Self::twelve(own[0], own[1] >> 4);
        let a = raw - (h1 * 16.0 + byte(3) / 2.0 * temp);
        let warm = 1.0 + byte(4) / 16_384.0 * temp + byte(5) / 1_048_576.0 * temp * temp;
        let b = a * (h2 / 262_144.0 * warm);
        let c = f64::from(own[6]) / 16_384.0 + byte(7) / 2_097_152.0 * temp;
        (b + c * b * b).clamp(0.0, 100.0)
    }

    /// What is in the air resists so much, in ohms: the more the cleaner it is.
    fn gas_680(&self, raw: f64, range: usize) -> f64 {
        let (by, whole) = RANGES[range];
        let is = (1340.0 + 5.0 * f64::from(self.own[3])) * by;
        is * whole / (raw - 512.0 + is)
    }

    /// How its heater is told to be so hot.
    fn heat(&self, wanted: f64) -> u8 {
        let g1 = f64::from(self.i8(38));
        let g2 = f64::from(self.i16(36));
        // Of how warm it is around it nothing is known yet.
        let is = (g1 / 16.0 + 49.0) * (1.0 + (g2 / 32_768.0 * 0.0005 + 0.002_35) * wanted);
        let range = f64::from((self.own[2] & 0x30) >> 4);
        let by = f64::from(self.own[0] as i8);
        let to = 3.4 * (is * (4.0 / (4.0 + range)) * (1.0 / (1.0 + by * 0.002)) - 25.0);
        to as i32 as u8
    }

    fn temp_180(&self, raw: f64) -> [f64; 2] {
        let one = (raw - self.old(5)) * self.old(4) / 32_768.0;
        let fine = one + self.old(9) * 2048.0 / (one + self.old(10));
        [(fine + 8.0) / 160.0, fine]
    }

    fn press_180(&self, fine: f64, raw: f64) -> f64 {
        let often = self.how.press & 3;
        let b6 = fine - 4000.0;
        let square = b6 * b6 / 4096.0;
        let x3 = self.old(7) * square / 2048.0 + self.old(1) * b6 / 2048.0;
        let whole = (self.old(0) * 4.0 + x3) as i64;
        let b3 = ((whole << often) + 2) as f64 / 4.0;
        let x3 = self.old(2) * b6 / 8192.0 + self.old(6) * square / 65_536.0;
        let b4 = self.old(3) * ((x3 + 2.0) / 4.0 + 32_768.0) / 32_768.0;
        let is = (raw - b3) * f64::from(50_000 >> often) * 2.0 / b4;
        let part = is / 256.0;
        let x1 = part * part * 3038.0 / 65_536.0;
        is + (x1 - 7357.0 * is / 65_536.0 + 3791.0) / 16.0
    }

    fn temp_388(&self, raw: f64) -> f64 {
        let part = raw - f64::from(self.u16(0)) * 256.0;
        let t2 = f64::from(self.u16(2)) / 1_073_741_824.0;
        let t3 = f64::from(self.i8(4)) / 281_474_976_710_656.0;
        (t2 * part + part * part * t3).clamp(-40.0, 85.0)
    }

    fn press_388(&self, temp: f64, raw: f64) -> f64 {
        let (word, byte) = (|at| f64::from(self.i16(at)), |at| f64::from(self.i8(at)));
        let (two, three) = (temp * temp, temp * temp * temp);
        let base = f64::from(self.u16(11)) * 8.0
            + f64::from(self.u16(13)) / 64.0 * temp
            + byte(15) / 256.0 * two
            + byte(16) / 32_768.0 * three;
        let by = (word(5) - 16_384.0) / 1_048_576.0
            + (word(7) - 16_384.0) / 536_870_912.0 * temp
            + byte(9) / 4_294_967_296.0 * two
            + byte(10) / 137_438_953_472.0 * three;
        let square = (word(17) + byte(19) * temp) / 281_474_976_710_656.0;
        let cube = byte(20) / 36_893_488_147_419_103_232.0;
        let is = base + raw * by + raw * raw * square + raw * raw * raw * cube;
        is.clamp(30_000.0, 125_000.0)
    }
}

/// How long its heater is on, as it is told that: so many milliseconds, times four so many times.
fn long(ms: u16) -> u8 {
    if ms >= 4032 {
        return 0xff;
    }
    let (mut ms, mut times) = (ms, 0);
    while ms > 0x3f {
        (ms, times) = (ms / 4, times + 1);
    }
    (ms + times * 64) as u8
}

/// Whether two are the same but for rounding, for the tests.
#[cfg(test)]
pub(crate) fn is_close(a: f64, b: f64) -> bool {
    fabs(a - b) <= fabs(b) * 1e-6 + 1e-5
}
