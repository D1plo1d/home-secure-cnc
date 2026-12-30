// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021-2022  Kevin O'Connor <kevin@koconnor.net>
//
// How chips are asked how far a motor has turned is as Klipper's klippy/extras/angle.py and src/sensor_angle.c have it
// (https://www.klipper3d.org), rewritten in Rust.

//! Chips that say how far a motor has turned, by a magnet at the end of its shaft: `[angle]`.

use alloc::collections::VecDeque;
use hs_cnc::Angles;

/// Which of [`hs_cnc::ANGLES`] each is.
pub(crate) const AS5047D: u8 = 1;
pub(crate) const TLE5012B: u8 = 2;
pub(crate) const MT6826S: u8 = 4;
/// Where the last of them has its angle, and where it is told to begin finding out itself how its magnet sits.
const MT_ANGLE: u16 = 0x003;
/// How often one is asked again whose answer cannot be right.
const TRIES: u8 = 5;

/// How fast and in which way each is spoken to.
pub(crate) const fn how(kind: u8) -> (f32, u8) {
    match kind {
        AS5047D => (1.0 / 0.000_000_350, 1),
        TLE5012B => (4e6, 1),
        _ => (1e7, 3),
    }
}

/// One of them, as a board has it.
#[derive(Clone, Debug)]
pub(crate) struct Sensor {
    pub which: u8,
    pub kind: u8,
    pub oid: u32,
    /// Whether it has been told how it is to measure.
    pub begun: bool,
}

/// What it is told or asked next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Op {
    /// These bytes, of which nobody wants to know an answer.
    Say(&'static [u8]),
    /// What is in a register.
    Read(u16),
    /// That this is in it from now on.
    Write(u16, u16),
    /// That of what is in it these bits are off, and those on.
    Mask(u16, u16, u16),
    /// That this is in it.
    Check(u16, u16),
    /// How far the motor has turned.
    Angle,
    /// How warm the chip is, among other things.
    Warm,
}

/// What comes next, and what has come of it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Asking {
    pub ops: VecDeque<Op>,
    tries: u8,
    pub word: u32,
    samples: Samples,
    warm: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Samples {
    count: u32,
    first: u16,
    sum: f64,
    squares: f64,
}

impl Samples {
    fn add(&mut self, is: u16) {
        if self.count == 0 {
            self.first = is;
        }
        // It may go through zero.
        let by = f64::from(is.wrapping_sub(self.first) as i16);
        self.count += 1;
        self.sum += by;
        self.squares += by * by;
    }
}

/// The check that some of them send with what they say.
fn crc(begin: u8, by: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(begin, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            crc << 1 ^ if crc & 0x80 != 0 { by } else { 0 }
        })
    })
}

/// What a TLE5012B is told first: which register it is about, and whether that is to be read.
fn word(at: u16, reads: bool) -> [u8; 2] {
    let lock = if (0x05..=0x11).contains(&at) {
        0x5000
    } else {
        0
    };
    let read = if reads { 0x8000 } else { 0 };
    (read | lock | (at & 0x3f) << 4 | 1).to_be_bytes()
}

impl Sensor {
    /// What it is told before it measures.
    pub fn begins(&self) -> VecDeque<Op> {
        let ops: &[Op] = match self.kind {
            0 => &[Op::Say(&[0x32, 0])],
            AS5047D => &[
                Op::Say(&[0xff, 0xfc]),
                Op::Say(&[0x40, 0x01]),
                Op::Say(&[0xc0, 0]),
            ],
            TLE5012B => &[
                Op::Read(0),
                Op::Mask(0x06, 0xc003, 0x4000),
                Op::Mask(0x08, 0x0007, 0x0001),
                Op::Mask(0x0e, 0x0003, 0),
            ],
            // Nearer than 0.003° is the same.
            MT6826S => &[Op::Mask(0x00d, 0x07, 0x05)],
            _ => &[],
        };
        ops.iter().copied().collect()
    }

    /// What comes before it is asked that, if anything.
    pub fn before(&self, op: Op) -> Option<&'static [u8]> {
        (self.kind == AS5047D && op == Op::Angle).then_some(&[0x7f, 0xfe])
    }

    /// The bytes that it is sent for that, and whether it answers.
    pub fn sends(&self, op: Op) -> ([u8; 6], usize, bool) {
        let mut out = [0; 6];
        let mut put = |bytes: &[u8]| out[..bytes.len()].copy_from_slice(bytes);
        let (len, answers) = match (op, self.kind) {
            (Op::Say(bytes), _) => {
                put(bytes);
                (bytes.len(), false)
            }
            (Op::Angle, 0) => {
                put(&[0x32]);
                (2, true)
            }
            (Op::Angle, AS5047D) => {
                put(&[0xc0]);
                (2, true)
            }
            (Op::Angle, TLE5012B) => {
                put(&word(2, true));
                (6, true)
            }
            (Op::Warm, _) => {
                put(&word(5, true));
                (6, true)
            }
            (Op::Read(at) | Op::Mask(at, ..) | Op::Check(at, _), TLE5012B) => {
                put(&word(at, true));
                (6, true)
            }
            (Op::Write(at, is), TLE5012B) => {
                put(&word(at, false));
                out[2..4].copy_from_slice(&is.to_be_bytes());
                (6, true)
            }
            (Op::Angle, MT6826S) => {
                put(&(0x3000 | MT_ANGLE).to_be_bytes());
                (6, true)
            }
            (Op::Read(at) | Op::Mask(at, ..) | Op::Check(at, _), MT6826S) => {
                put(&(0x3000 | at).to_be_bytes());
                (if at == MT_ANGLE { 6 } else { 3 }, true)
            }
            (Op::Write(at, is), MT6826S) => {
                put(&(0x6000 | at).to_be_bytes());
                out[2] = is as u8;
                (3, false)
            }
            // The rest has one register that anybody wants to know.
            _ => {
                put(&[0x83]);
                (3, true)
            }
        };
        (out, len, answers)
    }

    /// What it has said, if that can be right.
    fn says(&self, op: Op, sent: &[u8; 6], bytes: &[u8]) -> Option<u32> {
        let mut said = [0; 6];
        let len = bytes.len().min(6);
        said[..len].copy_from_slice(&bytes[..len]);
        let pair = |at: usize| u16::from_be_bytes([said[at], said[at + 1]]);
        let is_even = |word: u16| word.count_ones().is_multiple_of(2);
        Some(
            match (op, self.kind) {
                (Op::Angle, 0) => {
                    (pair(0) & 0x8000 == 0).then_some(())?;
                    pair(0) << 1
                }
                (Op::Angle, AS5047D) => {
                    let is = pair(0);
                    (is_even(is) && is & 0x4000 == 0).then_some(())?;
                    is << 2
                }
                (_, TLE5012B) => {
                    let all = [sent[0], sent[1], said[2], said[3]];
                    (!crc(0xff, 0x1d, &all) == said[5]).then_some(())?;
                    // It says whether it has measured since it was asked last.
                    let is_new = op != Op::Angle || said[2] & 0x80 != 0;
                    is_new.then_some(())?;
                    if op == Op::Angle {
                        pair(2) << 1
                    } else {
                        pair(2)
                    }
                }
                (Op::Angle, MT6826S) => {
                    let is_so = crc(0, 7, &said[2..5]) == said[5] && said[4] & 2 == 0;
                    is_so.then_some(())?;
                    pair(2)
                }
                (Op::Read(MT_ANGLE), MT6826S) => {
                    return Some(u32::from_be_bytes([said[2], said[3], said[4], said[5]]));
                }
                (_, MT6826S) => said[2].into(),
                (Op::Angle, _) => {
                    let is = pair(1);
                    (is_even(is) && is & 2 == 0).then_some(())?;
                    is & 0xfffc
                }
                _ => pair(1),
            }
            .into(),
        )
    }
}

impl Asking {
    /// It has said this. False if there is no hope for it.
    pub fn hears(&mut self, sensor: &Sensor, bytes: &[u8]) -> bool {
        let Some(op) = self.ops.front().copied() else {
            return true;
        };
        let (sent, ..) = sensor.sends(op);
        let Some(is) = sensor.says(op, &sent, bytes) else {
            // Of many samples one may be wrong.
            self.tries += u8::from(op != Op::Angle);
            return self.tries < TRIES;
        };
        self.tries = 0;
        if op == Op::Angle {
            self.samples.add(is as u16);
            return true;
        }
        self.ops.pop_front();
        match op {
            Op::Read(_) => self.word = is,
            Op::Mask(at, off, on) => {
                let to = is as u16 & !off | on;
                self.ops.push_front(Op::Check(at, to));
                self.ops.push_front(Op::Write(at, to));
            }
            Op::Check(_, to) => return is == to.into(),
            Op::Warm => {
                let is = (is << 7) as i16 >> 7;
                self.warm = Some((f32::from(is) + 152.0) / 2.776);
            }
            _ => {}
        }
        true
    }

    pub fn angles(&self) -> Angles {
        let count = f64::from(self.samples.count.max(1));
        let average = self.samples.sum / count;
        let strays = self.samples.squares / count - average * average;
        Angles {
            count: self.samples.count,
            average: (f64::from(self.samples.first) + average) as f32,
            strays: strays.max(0.0) as f32,
            warm: self.warm,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensor(kind: u8) -> Sensor {
        Sensor {
            which: 0,
            kind,
            oid: 0,
            begun: false,
        }
    }

    #[test]
    fn a_tle5012b_is_asked_as_by_klipper() {
        let one = sensor(TLE5012B);
        assert_eq!(one.sends(Op::Read(0)).0[..2], [0x80, 0x01]);
        assert_eq!(one.sends(Op::Read(0x06)).0[..2], [0xd0, 0x61]);
        assert_eq!(
            one.sends(Op::Write(0x08, 0x1234)).0,
            [0x50, 0x81, 0x12, 0x34, 0, 0]
        );
        // Klipper's: 0x05 is what these two come to.
        assert_eq!(crc(0xff, 0x1d, &[0x84, 0x23]), 0x05);
    }

    #[test]
    fn samples_go_through_zero() {
        let mut asking = Asking::default();
        for is in [65_530, 4, 65_534, 0] {
            asking.samples.add(is);
        }
        let is = asking.angles();
        assert_eq!((is.count, is.average), (4, 65_535.0));
        assert!((is.strays - 13.0).abs() < 0.01, "{}", is.strays);
    }

    #[test]
    fn what_is_wrong_is_not_counted() {
        let one = sensor(AS5047D);
        let says = |bytes: [u8; 2]| one.says(Op::Angle, &[0; 6], &bytes);
        assert_eq!(says([0x00, 0x03]), Some(12));
        assert_eq!((says([0x80, 0x03]), says([0x40, 0x01])), (None, None));
        let one = sensor(3);
        assert_eq!(one.says(Op::Angle, &[0; 6], &[0, 0x10, 0x05]), None);
        assert_eq!(one.says(Op::Angle, &[0; 6], &[0, 0x10, 0x04]), Some(0x1004));
    }
}
