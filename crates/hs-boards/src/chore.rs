// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2026  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2021  Dmitry Butyugin <dmbutyugin@google.com>
//
// How a Smart Effector is told how hard it has to be pushed, how the best current for an LDC1612 is found, and how
// the registers of accelerometers are read are as Klipper's klippy/extras/smart_effector.py, ldc1612.py and
// adxl345.py have them (https://www.klipper3d.org), rewritten in Rust.

//! What somebody wants a board to do or to find out once: [`hs_cnc::Want`].

use alloc::vec::Vec;
use hs_cnc::{Got, Shook, Want};

use crate::angle::Asking;

/// How long each bit for a Smart Effector takes, and how much earlier the board is told, in microseconds.
const BIT: u64 = 1000;
pub(crate) const EARLY: u64 = 100_000;
/// How long an answer may take, in microseconds.
const ANSWER: u64 = 300_000;

/// How far it is.
#[derive(Clone, Debug)]
pub(crate) struct Chore {
    pub want: Want,
    pub step: u8,
    /// When it goes on, or since when somebody is asked.
    pub at: u64,
    pub asks: Option<Asked>,
    pub got: Option<Got>,
    /// For a Smart Effector: when its pin is to be another, and how.
    pub turns: Vec<(u64, bool)>,
    pub shook: Sums,
    /// For what says how far a motor has turned.
    pub asking: Asking,
    pub since: Option<u64>,
    /// Where a motor stood in its round the last time.
    pub was: Option<u16>,
}

/// Who is asked: the number of its wires, and by which wires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub oid: u32,
    pub is_pair: bool,
}

impl Chore {
    pub fn new(want: Want) -> Self {
        Self {
            want,
            step: 0,
            at: 0,
            asks: None,
            got: None,
            turns: Vec::new(),
            shook: Sums::default(),
            asking: Asking::default(),
            since: None,
            was: None,
        }
    }

    /// Somebody has not answered.
    pub fn is_late(&self, now: u64) -> bool {
        self.asks.is_some() && now.saturating_sub(self.at) > ANSWER
    }
}

/// When the pin of a Smart Effector changes, from when it begins on, for these bytes, and when that is over.
pub(crate) fn bits(bytes: &[u8]) -> (Vec<(u64, bool)>, u64) {
    let mut all = Vec::new();
    for byte in bytes {
        let bit = |at: u8| byte >> at & 1 != 0;
        all.extend([false, false, true, false]);
        all.extend([bit(7), bit(6), bit(5), bit(4), !bit(4)]);
        all.extend([bit(3), bit(2), bit(1), bit(0), !bit(0)]);
    }
    // It ends as it began.
    all.push(false);
    let mut was = false;
    let mut out = Vec::new();
    for (i, is) in all.iter().enumerate() {
        if core::mem::replace(&mut was, *is) != *is {
            out.push((i as u64 * BIT, *is));
        }
    }
    (out, (all.len() as u64 + 1) * BIT)
}

/// What an accelerometer says for a while.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sums {
    count: u32,
    last: [i16; 3],
    sums: [f64; 3],
    squares: [f64; 3],
}

impl Sums {
    pub fn add(&mut self, sample: [i16; 3]) {
        (self.count, self.last) = (self.count + 1, sample);
        for (i, is) in sample.into_iter().enumerate() {
            self.sums[i] += f64::from(is);
            self.squares[i] += f64::from(is) * f64::from(is);
        }
    }

    pub fn shook(&self) -> Shook {
        let count = f64::from(self.count.max(1));
        let average = self.sums.map(|sum| sum / count);
        Shook {
            count: self.count,
            last: self.last,
            average: average.map(|is| is as f32),
            strays: core::array::from_fn(|i| {
                let square = self.squares[i] / count - average[i] * average[i];
                libm::sqrt(square.max(0.0)) as f32
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smart_effector_hears_each_byte_with_a_check() {
        // 131 is 1000 0011: 0010 1000 1 0011 0.
        let (turns, over) = bits(&[131]);
        let mut is = [false; 15];
        for (at, high) in &turns {
            is[(at / BIT) as usize..].fill(*high);
        }
        let shown: Vec<u8> = is.iter().map(|is| u8::from(*is)).collect();
        assert_eq!(shown, [0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0, 0]);
        assert_eq!(over, 16_000);
    }
}
