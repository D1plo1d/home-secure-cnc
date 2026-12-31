// SPDX-License-Identifier: AGPL-3.0-or-later

//! DS18B20s that are not there: what they do is from their data sheet.

use hs_cnc::{OneWire, Pull};

/// What one of them is at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    /// It waits until everybody is told to listen.
    Asleep,
    /// It has heard so many bits of a command to everybody.
    Called(u32, u8),
    /// It compares its number, so many bits of it by now.
    Meant(u32),
    /// Of a command to itself.
    Told(u32, u8),
    /// It says what it knows, so many bits of it by now.
    Says(u32),
}

/// One of them.
#[derive(Clone, Debug)]
pub struct Sensor {
    /// The pin that its wire is on.
    pub pin: u8,
    /// Its number.
    pub number: [u8; 8],
    /// How warm it really is, °C.
    pub warm: f32,
    /// Whether it is plugged in.
    pub there: bool,
    /// Turns a bit of the next thing that it says round.
    pub noise: bool,
    is: Is,
    /// What it says, and how many milliseconds it still takes to measure.
    knows: [u8; 9],
    measures: u32,
    low: bool,
}

fn check(bytes: &[u8]) -> u8 {
    let mut check = 0u8;
    for bit in (0..bytes.len() * 8).map(|i| bytes[i / 8] >> (i % 8) & 1) {
        let mix = (check & 1) ^ bit;
        check = (check >> 1) ^ if mix != 0 { 0x8c } else { 0 };
    }
    check
}

impl Sensor {
    /// The one that these settings are about, switched on just now.
    pub fn new(of: &OneWire) -> Self {
        let mut knows = [0x50, 0x05, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10, 0];
        knows[8] = check(&knows[..8]);
        Self {
            pin: of.pin,
            number: of.number.unwrap_or([0x28, 1, 2, 3, 4, 5, 6, 0x8d]),
            warm: 22.0,
            there: true,
            noise: false,
            is: Is::Asleep,
            knows,
            measures: 0,
            low: false,
        }
    }

    /// A millisecond goes by.
    pub fn waits(&mut self) {
        if self.measures == 1 {
            let [low, high] = ((self.warm * 16.0).round() as i16).to_le_bytes();
            (self.knows[0], self.knows[1]) = (low, high);
            self.knows[6] = 0x10 - (low & 15);
            self.knows[8] = check(&self.knows[..8]);
        }
        self.measures = self.measures.saturating_sub(1);
    }

    /// Something is done with its wire. Whether it keeps that low itself.
    pub fn feels(&mut self, pull: Pull) -> bool {
        if !self.there {
            return false;
        }
        let reset = core::mem::replace(&mut self.low, pull == Pull::Low);
        let bit = match pull {
            Pull::Low => return false,
            Pull::Listen => {
                self.is = if reset { Is::Called(0, 0) } else { Is::Asleep };
                return reset;
            }
            Pull::Zero => 0,
            // Whoever does not look sees that it is let go of.
            Pull::One | Pull::Read => 1,
        };
        let hear = |count: u32, byte: u8| (count + 1, byte | bit << count);
        self.is = match self.is {
            Is::Asleep => Is::Asleep,
            Is::Called(count, byte) => match hear(count, byte) {
                (8, 0xcc) => Is::Told(0, 0),
                (8, 0x55) => Is::Meant(0),
                (8, _) => Is::Asleep,
                (count, byte) => Is::Called(count, byte),
            },
            Is::Meant(count) => {
                let own = self.number[count as usize / 8] >> (count % 8) & 1;
                match (own == bit, count) {
                    (false, _) => Is::Asleep,
                    (true, 63) => Is::Told(0, 0),
                    (true, _) => Is::Meant(count + 1),
                }
            }
            Is::Told(count, byte) => match hear(count, byte) {
                (8, 0x44) => {
                    // With twelve bits that takes 750 ms at the most.
                    self.measures = 750;
                    Is::Asleep
                }
                (8, 0xbe) => Is::Says(0),
                (8, _) => Is::Asleep,
                (count, byte) => Is::Told(count, byte),
            },
            Is::Says(count) => {
                let own = self.knows[count as usize / 8 % 9] >> (count % 8) & 1;
                let wrong = count == 11 && core::mem::take(&mut self.noise);
                self.is = Is::Says(count + 1);
                return (own != 0) == wrong;
            }
        };
        false
    }
}
