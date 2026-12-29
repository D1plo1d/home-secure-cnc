// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
//
// How what drives a motor is spoken to, from Klipper's klippy/extras/tmc_uart.py, tmc2130.py and
// tmc.py (https://www.klipper3d.org), rewritten in Rust.

use alloc::vec::Vec;

/// Counts what was written, of one with a single wire.
const COUNT: u8 = 0x02;
/// What has gone wrong with it.
const TROUBLE: u8 = 0x01;
/// How often it is asked for something before it is given up.
const TRIES: u8 = 5;

fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc, |crc: u8, bit| {
            let one = (crc >> 7) ^ (byte >> bit & 1);
            (crc << 1) ^ if one != 0 { 7 } else { 0 }
        })
    })
}

/// Each byte with a low bit before it and a high one behind it, as they are on the wire.
fn framed(bytes: &[u8]) -> ([u8; 10], usize) {
    let mut out = [0; 10];
    let mut at = 0;
    for byte in bytes {
        let bits = u16::from(*byte) << 1 | 0x200;
        for bit in 0..10 {
            out[at / 8] |= ((bits >> bit & 1) as u8) << (at % 8);
            at += 1;
        }
    }
    (out, at.div_ceil(8))
}

fn writes(sync: u8, address: u8, register: u8, value: u32) -> ([u8; 10], usize) {
    let [a, b, c, d] = value.to_be_bytes();
    let mut bytes = [sync, address, register, a, b, c, d, 0];
    bytes[7] = crc8(&bytes[..7]);
    framed(&bytes)
}

fn reads(address: u8, register: u8) -> ([u8; 10], usize) {
    let mut bytes = [0xf5, address, register, 0];
    bytes[3] = crc8(&bytes[..3]);
    framed(&bytes)
}

/// What a register holds, from what came back.
fn answer(register: u8, bytes: &[u8]) -> Option<u32> {
    let byte = |n: usize| {
        let at = 10 * n + 1;
        let two = u16::from(*bytes.get(at / 8)?) | u16::from(*bytes.get(at / 8 + 1)?) << 8;
        Some((two >> (at % 8)) as u8)
    };
    let value = u32::from_be_bytes([byte(3)?, byte(4)?, byte(5)?, byte(6)?]);
    (writes(0x05, 0xff, register, value).0[..] == *bytes).then_some(value)
}

/// What it is told next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// By one wire: the bytes, how many of them, and how many come back.
    Uart([u8; 10], usize, u8),
    /// By four: this, and then this, for which there is an answer.
    Spi([u8; 5], [u8; 5]),
}

/// What it is to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// All that it has to know.
    All,
    /// That it feels its end from now on, or no longer.
    Feel,
    /// See `Feel`.
    Rest,
    /// That it feels being held up in the middle of a print.
    Crash,
}

/// What it is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Finding out how much was written before.
    Count,
    /// Writing this one of a list.
    Write(usize),
    /// Finding out whether that arrived.
    Wrote(usize),
    /// Looking whether it is well.
    Look,
}

/// A driver, and how far it is set up.
pub struct Driver {
    /// What its wire is called on the board.
    pub oid: u32,
    /// Its address on one wire. One with four has none.
    address: Option<u8>,
    /// How many are behind each other, and which it is, from 1.
    pub chain: [u8; 2],
    lists: [Vec<(u8, u32)>; 4],
    list: List,
    /// What comes after that.
    then: Option<List>,
    step: Step,
    /// How much was written, as it says.
    count: Option<u8>,
    tries: u8,
    /// Something has been said, and there is no answer yet.
    asked: Option<u64>,
    looked: u64,
    /// What it says for the first time of how it is, is of before.
    fresh: bool,
}

/// How long an answer may take, in microseconds, and how often to look whether it is well.
const ANSWER: u64 = 100_000;
const LOOK: u64 = 1_000_000;

impl Driver {
    /// One that is told these, all of them at first.
    pub fn new(oid: u32, address: Option<u8>, chain: [u8; 2], lists: [Vec<(u8, u32)>; 4]) -> Self {
        Self {
            oid,
            address,
            chain,
            lists,
            list: List::All,
            then: None,
            step: Step::Count,
            count: None,
            tries: 0,
            asked: None,
            looked: 0,
            fresh: true,
        }
    }

    /// As if nothing had been said to it yet.
    pub fn forget(&mut self) {
        (self.list, self.then, self.step) = (List::All, None, Step::Count);
        (self.count, self.tries, self.asked) = (None, 0, None);
        (self.looked, self.fresh) = (0, true);
    }

    /// Has it be told this, once it has been told what comes before that.
    pub fn tell(&mut self, list: List) {
        if !self.lists[list as usize].is_empty() {
            self.then = Some(list);
        }
    }

    /// Whether it has been told everything, and what last.
    pub fn is_told(&self) -> Option<List> {
        (self.step == Step::Look && self.then.is_none()).then_some(self.list)
    }

    /// Whether it waits for an answer.
    pub fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    fn write(&self, i: usize) -> (u8, u32) {
        self.lists[self.list as usize][i]
    }

    /// What to say next. An error if it has not answered often enough.
    pub fn say(&mut self, now: u64) -> Result<Option<Ask>, ()> {
        match self.asked {
            Some(at) if now.saturating_sub(at) < ANSWER => return Ok(None),
            Some(_) => self.fails()?,
            None => {}
        }
        if self.step == Step::Look
            && let Some(list) = self.then.take()
        {
            (self.list, self.step) = (list, Step::Write(0));
        }
        if self.step == Step::Look && now.saturating_sub(self.looked) < LOOK {
            return Ok(None);
        }
        let Some(address) = self.address else {
            // What it is asked for it says while it is told the next, whatever that is.
            let (register, value) = match self.step {
                Step::Look => (TROUBLE, 0),
                Step::Count => {
                    self.step = Step::Write(0);
                    self.write(0)
                }
                Step::Write(i) | Step::Wrote(i) => self.write(i),
            };
            self.asked = Some(now);
            let [a, b, c, d] = value.to_be_bytes();
            return Ok(Some(match self.step {
                Step::Look => Ask::Spi([register, 0, 0, 0, 0], [register, 0, 0, 0, 0]),
                _ => Ask::Spi([register | 0x80, a, b, c, d], [0; 5]),
            }));
        };
        self.asked = Some(now);
        let ((bytes, len), back) = match self.step {
            Step::Count | Step::Wrote(_) => (reads(address, COUNT), 10),
            Step::Look => (reads(address, TROUBLE), 10),
            Step::Write(i) => {
                let (register, value) = self.write(i);
                (writes(0xf5, address, register | 0x80, value), 0)
            }
        };
        Ok(Some(Ask::Uart(bytes, len, back)))
    }

    fn fails(&mut self) -> Result<(), ()> {
        self.asked = None;
        self.tries += 1;
        if let Step::Wrote(i) = self.step {
            self.step = Step::Write(i);
        }
        if self.tries < TRIES { Ok(()) } else { Err(()) }
    }

    /// The next of the list, or what comes when that is done.
    fn goes_on(&mut self, now: u64, i: usize) {
        self.tries = 0;
        self.looked = now;
        self.step = match i + 1 < self.lists[self.list as usize].len() {
            true => Step::Write(i + 1),
            false => Step::Look,
        };
    }

    /// How it is, as it says.
    fn is_well(&mut self, now: u64, trouble: u32) -> Result<(), ()> {
        (self.looked, self.tries) = (now, 0);
        if core::mem::take(&mut self.fresh) {
            return Ok(());
        }
        // It has started anew and forgotten everything, or has switched itself off.
        if trouble & 7 == 0 { Ok(()) } else { Err(()) }
    }

    /// What came back. An error if it is not well.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) -> Result<(), ()> {
        if self.asked.take().is_none() {
            return Ok(());
        }
        let step = self.step;
        if self.address.is_none() {
            // Its own five of all that have come.
            let at = 5 * usize::from(self.chain[0] - self.chain[1]);
            let Some([_, value @ ..]) = bytes.get(at..at + 5) else {
                return self.fails();
            };
            let value = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
            return match step {
                Step::Write(i) if value == self.write(i).1 => {
                    self.goes_on(now, i);
                    Ok(())
                }
                Step::Look => self.is_well(now, value),
                _ => self.fails(),
            };
        }
        if let Step::Write(i) = step {
            self.step = Step::Wrote(i);
            return Ok(());
        }
        let register = if step == Step::Look { TROUBLE } else { COUNT };
        let Some(value) = answer(register, bytes) else {
            return self.fails();
        };
        match step {
            Step::Look => return self.is_well(now, value),
            Step::Wrote(i) => {
                let wanted = self.count.map(|count| count.wrapping_add(1));
                self.count = Some(value as u8);
                if wanted != self.count {
                    self.step = Step::Write(i);
                    return self.fails();
                }
                self.goes_on(now, i);
            }
            _ => (self.count, self.step) = (Some(value as u8), Step::Write(0)),
        }
        self.tries = 0;
        Ok(())
    }
}
