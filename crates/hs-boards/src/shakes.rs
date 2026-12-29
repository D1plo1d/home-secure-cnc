// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2023  Kevin O'Connor <kevin@koconnor.net>
//
// What an ADXL345 is told and what it says is as Klipper's klippy/extras/adxl345.py has it
// (https://www.klipper3d.org), rewritten in Rust.

//! An accelerometer on a board, which the board asks by itself, and which says a sample 3200
//! times a second.

use alloc::vec::Vec;

/// How many samples a second it is told to take, and how long the board waits until it asks
/// again, in seconds.
const HERTZ: f32 = 3200.0;
pub(crate) const RESTS: f32 = 4.0 / HERTZ;
/// Bytes of one.
const SAMPLE: usize = 5;
/// Samples that wait here for whoever calls every millisecond: more than come in ten.
const WAIT: usize = 192;
/// It says something at least so often while it measures, in microseconds.
const OFTEN: u64 = 200_000;

/// What each of its registers is set to, for it to begin or to end: that it rests, so and so many
/// bits, how often, and that it keeps some; and then that it begins.
pub(crate) fn told(on: bool) -> impl Iterator<Item = [u8; 2]> + Clone {
    const BEGINS: [[u8; 2]; 6] = [
        [0x2d, 0x00],
        [0x31, 0x0b],
        [0x38, 0x00],
        [0x2c, 0x0f],
        [0x38, 0x90],
        [0x2d, 0x08],
    ];
    let count = if on { BEGINS.len() } else { 1 };
    BEGINS.into_iter().take(count)
}

/// One of them.
pub(crate) struct Shakes {
    /// What asks it, and what it is spoken to by.
    pub oids: [u32; 2],
    pub axes: [bool; 2],
    pub wanted: bool,
    /// The board has been told.
    pub is_on: bool,
    /// What it has said, or that something of that got lost.
    pub samples: Vec<Option<[i16; 3]>>,
    /// The number that the next message has.
    next: Option<u16>,
    /// When the first and the last came, and how many samples there were since the first.
    times: [u64; 2],
    count: u32,
}

impl Shakes {
    pub fn new(oids: [u32; 2], axes: [bool; 2]) -> Self {
        Self {
            oids,
            axes,
            wanted: false,
            is_on: false,
            samples: Vec::with_capacity(WAIT),
            next: None,
            times: [0; 2],
            count: 0,
        }
    }

    /// The board has started anew.
    pub fn forget(&mut self) {
        self.is_on = false;
        self.begin();
    }

    /// Nothing that it has said counts any more.
    pub fn begin(&mut self) {
        self.samples.clear();
        (self.next, self.times, self.count) = (None, [0; 2], 0);
    }

    /// Whether it has said something of late.
    pub fn says(&self, now: u64) -> bool {
        self.next.is_some() && now.saturating_sub(self.times[1]) < OFTEN
    }

    /// How many samples it takes in a second, going by when they came.
    pub fn hertz(&self) -> f32 {
        let time = self.times[1].saturating_sub(self.times[0]).max(1);
        self.count as f32 / (time as f32 * 1e-6)
    }

    fn put(&mut self, sample: Option<[i16; 3]>) {
        if self.samples.len() + 1 < WAIT {
            self.samples.push(sample);
        } else if self.samples.len() < WAIT {
            self.samples.push(None);
        }
    }

    /// Something has come from it.
    pub fn hear(&mut self, now: u64, sequence: u16, bytes: &[u8]) {
        if !self.wanted || !self.is_on {
            return;
        }
        let (samples, _) = bytes.as_chunks::<SAMPLE>();
        // Whatever is not one was a fault on the wires between them.
        if samples.iter().all(|sample| sample[4] & 0x80 != 0) {
            return;
        }
        let missing = match self.next {
            None => {
                self.times = [now; 2];
                self.count = 0;
                None
            }
            Some(next) => {
                let missing = sequence.wrapping_sub(next);
                self.count += (u32::from(missing) + 1) * samples.len() as u32;
                Some(missing).filter(|missing| *missing > 0)
            }
        };
        (self.next, self.times[1]) = (Some(sequence.wrapping_add(1)), now);
        if missing.is_some() {
            self.put(None);
        }
        for sample in samples {
            if sample[4] & 0x80 == 0 {
                self.put(Some(read(sample)));
            }
        }
    }
}

/// What it has measured along each of its directions.
fn read(&[x, y, z, xz, yz]: &[u8; SAMPLE]) -> [i16; 3] {
    let all = [
        u16::from(x) | u16::from(xz & 0x1f) << 8,
        u16::from(y) | u16::from(yz & 0x1f) << 8,
        u16::from(z) | u16::from(xz & 0xe0) << 3 | u16::from(yz & 0x60) << 6,
    ];
    // Thirteen bits, the highest of which is for less than nothing.
    all.map(|value| (value << 3) as i16 >> 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_put_together() {
        // As Klipper's `adxl_query` packs what the chip says.
        for wanted in [
            [0, 1, -1],
            [4095, -4096, 256],
            [-257, 300, -2000],
            [-1, -1, -1],
        ] {
            let [x, y, z] = wanted.map(|value: i16| (value as u16 & 0x1fff).to_le_bytes());
            let high = |[_, high]: [u8; 2]| {
                high | (high & 0x10) << 1 | (high & 0x10) << 2 | (high & 0x10) << 3
            };
            let packed = [
                x[0],
                y[0],
                z[0],
                high(x) & 0x1f | high(z) << 5,
                high(y) & 0x1f | (high(z) << 2) & 0x60,
            ];
            assert_eq!(read(&packed), wanted);
        }
    }

    #[test]
    fn it_is_known_how_many_come_in_a_second() {
        let mut shakes = Shakes::new([0, 1], [true, true]);
        (shakes.wanted, shakes.is_on) = (true, true);
        let mut skips = 0;
        for i in 0..3000_u32 {
            // One of them gets lost, and the numbers begin anew once in a while.
            if i != 700 {
                shakes.hear(u64::from(i) * 3125 + 9, (i + 65000) as u16, &[0; 50]);
            }
            skips += shakes.samples.drain(..).filter(Option::is_none).count();
        }
        assert_eq!(skips, 1);
        assert!((shakes.hertz() - 3200.0).abs() < 0.1, "{}", shakes.hertz());
        // What is no accelerometer says nothing.
        shakes.begin();
        shakes.hear(1, 0, &[0xff; 50]);
        assert!(shakes.samples.is_empty() && !shakes.says(1));
    }
}
