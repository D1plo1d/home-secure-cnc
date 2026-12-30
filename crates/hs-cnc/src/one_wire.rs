// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020  Alan Lord <alanslists@gmail.com>
// Copyright (C) 2020  Kevin O'Connor <kevin@koconnor.net>
//
// What the settings say and when it is a fault are Klipper's, from klippy/extras/ds18b20.py and
// src/linux/sensor_ds18b20.c (https://www.klipper3d.org), rewritten in Rust.

//! DS18B20 and its kin: sensors that say how warm it is over one wire, several of them on the same if need be. With
//! Klipper the kernel of the computer talks to them, and here it is this, a bit every millisecond.

use crate::HEATERS;

/// The most of them.
pub const WIRED: usize = HEATERS - crate::BOARD_SENSORS;

/// What such a sensor's `sensor_type` is.
pub(crate) const KIND: &str = "DS18B20";

/// So many bad readings one after another may be: `DS18_MAX_CONSECUTIVE_ERRORS`.
const ERRORS: u8 = 4;
/// How long they take to find out how warm it is, in milliseconds.
const MEASURES: u32 = 760;

/// What they are told, from their data sheet: everybody is meant, one of them is, measure, and say it.
const ALL: u8 = 0xcc;
const ONE: u8 = 0x55;
const MEASURE: u8 = 0x44;
const SAY: u8 = 0xbe;

/// One of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OneWire {
    /// Which of the machine's sensors it is.
    pub at: u8,
    /// The pin that its wire is on.
    pub pin: u8,
    /// Its number, of which there is only one in the world: Klipper's `serial_no`. `None` if it is alone on its wire.
    pub number: Option<[u8; 8]>,
    /// How often it is asked, in seconds: `ds18_report_time`.
    pub every: f32,
}

impl OneWire {
    /// The number that Linux calls `28-0123456789ab`.
    pub(crate) fn number(text: &str) -> Option<[u8; 8]> {
        let (family, rest) = text.trim().split_once('-')?;
        if family.len() != 2 || rest.len() != 12 {
            return None;
        }
        let is_hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_hex(family) || !is_hex(rest) {
            return None;
        }
        let rest = u64::from_str_radix(rest, 16).ok()?.to_le_bytes();
        let mut number = [0; 8];
        number[0] = u8::from_str_radix(family, 16).ok()?;
        number[1..7].copy_from_slice(&rest[..6]);
        number[7] = check(&number[..7]);
        Some(number)
    }
}

/// What is to be done with a wire. A resistor keeps it high, and everybody may pull it low.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    /// Low, and it stays so until the next of these, which has to be 480 µs away at least.
    Low,
    /// Let go of it, and say 70 µs after that whether somebody else pulls it low.
    Listen,
    /// Low for 60 µs, and let go of it.
    Zero,
    /// Low for 3 µs, and let go of it.
    One,
    /// The same, and say whether it is high 12 µs after it became low.
    Read,
}

/// The number at the end that says whether the others are right.
fn check(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |check, byte| {
        (0..8).fold(check ^ byte, |c, _| (c >> 1) ^ (0x8c * (c & 1)))
    })
}

/// How warm it is, °C, by what the sensor has said. `None` if that makes no sense.
fn degrees(family: u8, says: &[u8; 9]) -> Option<f32> {
    if check(&says[..8]) != says[8] || *says == [0; 9] {
        return None;
    }
    let raw = i16::from_le_bytes([says[0], says[1]]);
    // A DS18S20.
    if family == 0x10 {
        let (left, whole) = (f32::from(says[6]), f32::from(says[7]));
        if whole == 0.0 {
            return None;
        }
        return Some(f32::from(raw >> 1) - 0.25 + (whole - left) / whole);
    }
    // That is what it says after it was switched on, before it has measured anything.
    if raw == 0x0550 && says[6] == 0x0c {
        return None;
    }
    Some(f32::from(raw) / 16.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Doing {
    /// Until it is time again.
    Rests,
    /// Everybody on the wire of this one is told to measure.
    Starts(u8),
    /// They do.
    Waits,
    /// This one is asked.
    Asks(u8),
}

/// All of a machine's.
#[derive(Clone, Debug)]
pub struct Wires {
    all: [Option<OneWire>; WIRED],
    /// What each has said last. Not a number before that.
    says: [f32; WIRED],
    bad: [u8; WIRED],
    doing: Doing,
    /// Since the last time that all were asked, in microseconds.
    since: u32,
    /// How far this is: the wire is pulled low, it is listened to, and then come the bits.
    step: u16,
    heard: [u8; 9],
}

impl Default for Wires {
    fn default() -> Self {
        Self::new([None; WIRED])
    }
}

impl Wires {
    /// These.
    pub const fn new(all: [Option<OneWire>; WIRED]) -> Self {
        Self {
            all,
            says: [f32::NAN; WIRED],
            bad: [0; WIRED],
            doing: Doing::Rests,
            since: u32::MAX,
            step: 0,
            heard: [0; 9],
        }
    }

    /// The pins that they are on, as bits.
    pub fn pins(&self) -> u64 {
        let all = self.all.iter().flatten();
        all.fold(0, |pins, one| pins | 1 << one.pin)
    }

    /// Puts what they say in place of what there is, °C: not a number until they have said something, and nothing
    /// once they do not answer any more.
    pub fn read(&self, readings: &mut [Option<f32>]) {
        for (i, one) in self.all.iter().enumerate() {
            let Some(one) = one else { continue };
            if let Some(to) = readings.get_mut(usize::from(one.at)) {
                *to = (self.bad[i] <= ERRORS).then_some(self.says[i]);
            }
        }
    }

    /// Goes on by a bit. To be called about every millisecond, `passed` microseconds after the last time and never
    /// less than 500 µs. `pull` does something with the wire on a pin, and says what is asked.
    pub fn tend(&mut self, passed: u32, mut pull: impl FnMut(u8, Pull) -> bool) {
        let every = self.all.iter().flatten().map(|one| one.every);
        let every = every.fold(f32::MAX, f32::min);
        if every == f32::MAX {
            return;
        }
        self.since = self.since.saturating_add(passed);
        match self.doing {
            Doing::Rests => {
                if self.since as f32 >= every * 1e6 {
                    self.since = 0;
                    self.start(0);
                }
            }
            Doing::Waits => {
                if self.since >= MEASURES * 1000 {
                    self.ask(0);
                }
            }
            Doing::Starts(i) => {
                let Some(one) = self.all[usize::from(i)] else {
                    return self.start(i + 1);
                };
                let done = match self.talk(one.pin, &[ALL, MEASURE], 0, &mut pull) {
                    // Whoever is not there is missing when it is asked.
                    None => true,
                    Some(done) => done,
                };
                if done {
                    self.start(i + 1);
                }
            }
            Doing::Asks(i) => {
                let at = usize::from(i);
                let Some(one) = self.all[at] else {
                    return self.ask(i + 1);
                };
                let mut tells = [ONE, 0, 0, 0, 0, 0, 0, 0, 0, SAY];
                let tells = match one.number {
                    Some(number) => {
                        tells[1..9].copy_from_slice(&number);
                        &tells[..]
                    }
                    None => &[ALL, SAY],
                };
                let heard = match self.talk(one.pin, tells, 72, &mut pull) {
                    None => None,
                    Some(true) => degrees(one.number.map_or(0x28, |number| number[0]), &self.heard),
                    Some(false) => return,
                };
                match heard {
                    Some(degrees) => (self.says[at], self.bad[at]) = (degrees, 0),
                    None => self.bad[at] = self.bad[at].saturating_add(1),
                }
                self.ask(i + 1);
            }
        }
    }

    /// The first from `i` on whose wire none before it has.
    fn start(&mut self, i: u8) {
        self.step = 0;
        let is_first = |i: &u8| {
            let i = usize::from(*i);
            let pin = |one: &Option<OneWire>| one.map(|one| one.pin);
            let own = pin(&self.all[i]);
            own.is_some() && !self.all[..i].iter().any(|other| pin(other) == own)
        };
        self.doing = (i..WIRED as u8)
            .find(is_first)
            .map_or(Doing::Waits, Doing::Starts);
    }

    fn ask(&mut self, i: u8) {
        (self.step, self.heard) = (0, [0; 9]);
        self.doing = (i..WIRED as u8)
            .find(|i| self.all[usize::from(*i)].is_some())
            .map_or(Doing::Rests, Doing::Asks);
    }

    /// Goes on with telling this and hearing so many bits after it. Whether that is all, or nothing if nobody is there.
    fn talk(
        &mut self,
        pin: u8,
        tells: &[u8],
        hears: u16,
        pull: &mut impl FnMut(u8, Pull) -> bool,
    ) -> Option<bool> {
        let step = self.step;
        self.step += 1;
        let told = 8 * tells.len() as u16;
        match step {
            0 => {
                pull(pin, Pull::Low);
            }
            1 => {
                if !pull(pin, Pull::Listen) {
                    return None;
                }
            }
            _ if step - 2 < told => {
                let bit = step - 2;
                let is_one = tells[usize::from(bit / 8)] >> (bit % 8) & 1 != 0;
                pull(pin, if is_one { Pull::One } else { Pull::Zero });
            }
            _ => {
                let bit = step - 2 - told;
                if pull(pin, Pull::Read) {
                    self.heard[usize::from(bit / 8)] |= 1 << (bit % 8);
                }
            }
        }
        Some(self.step == 2 + told + hears)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_as_linux_has_them() {
        // From the data sheet of its kin, and from Maxim's note on how to check them.
        assert_eq!(check(&[0x02, 0x1c, 0xb8, 0x01, 0x00, 0x00, 0x00]), 0xa2);
        let number = OneWire::number("28-000005e2fdc3").unwrap();
        assert_eq!(number[..7], [0x28, 0xc3, 0xfd, 0xe2, 0x05, 0, 0]);
        assert_eq!(check(&number), 0);
        for wrong in [
            "12345678",
            "28-",
            "28-000005e2fdcg",
            "28000005e2fdc3",
            "28-+00005e2fdc",
        ] {
            assert_eq!(OneWire::number(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn what_they_say_is_as_in_their_data_sheet() {
        let says = |raw: u16, left: u8| {
            let [low, high] = raw.to_le_bytes();
            let mut says = [low, high, 0x4b, 0x46, 0x7f, 0xff, left, 0x10, 0];
            says[8] = check(&says[..8]);
            says
        };
        for (raw, is) in [
            (0x07d0, 125.0),
            (0x0191, 25.0625),
            (0x00a2, 10.125),
            (0x0008, 0.5),
            (0, 0.0),
            (0xfff8, -0.5),
            (0xff5e, -10.125),
            (0xfe6f, -25.0625),
            (0xfc90, -55.0),
        ] {
            assert_eq!(degrees(0x28, &says(raw, 0x10)), Some(is));
        }
        // 85 °C, and what it says before it has measured.
        assert_eq!(degrees(0x28, &says(0x0550, 0x10)), Some(85.0));
        assert_eq!(degrees(0x28, &says(0x0550, 0x0c)), None);
        assert_eq!(degrees(0x10, &says(0x0032, 0x0c)), Some(25.0));
        // The kernel's own example.
        let kernel = [0x31, 0x00, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10, 0x77];
        assert_eq!(degrees(0x28, &kernel), Some(3.0625));
        let mut wrong = kernel;
        wrong[0] ^= 4;
        assert_eq!(degrees(0x28, &wrong), None);
        // A wire that is connected to ground.
        assert_eq!(degrees(0x28, &[0; 9]), None);
        assert_eq!(degrees(0x28, &[0xff; 9]), None);
    }
}
