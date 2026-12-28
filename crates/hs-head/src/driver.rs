// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
//
// How a TMC2208 or TMC2209 is set and spoken to, from Klipper's klippy/extras/tmc2209.py,
// tmc2208.py, tmc2130.py, tmc.py and tmc_uart.py (https://www.klipper3d.org), rewritten in
// Rust.

use hs_cnc::DriverConfig;

/// Counts what was written.
const COUNT: u8 = 0x02;
/// What has gone wrong with it.
const TROUBLE: u8 = 0x01;
/// How often it is asked for something before it is given up.
const TRIES: u8 = 5;
/// Its own clock, hertz.
const CLOCK: f32 = 12_000_000.0;
/// How many of its registers are set.
const REGISTERS: usize = 8;

/// `cs`, for so many amperes.
fn bits(config: &DriverConfig, amperes: f32, fine: bool) -> i32 {
    let volts = if fine { 0.18 } else { 0.32 };
    let bits = 32.0 * (config.sense + 0.020) * amperes * core::f32::consts::SQRT_2 / volts;
    ((bits + 0.5) as i32 - 1).clamp(0, 31)
}

fn amperes(config: &DriverConfig, bits: i32, fine: bool) -> f32 {
    let volts = if fine { 0.18 } else { 0.32 };
    (bits + 1) as f32 * volts / (32.0 * (config.sense + 0.020) * core::f32::consts::SQRT_2)
}

/// What goes into each register.
pub fn registers(config: &DriverConfig) -> [(u8, u32); REGISTERS] {
    let mut fine = true;
    let mut run = bits(config, config.run, true);
    if run == 31 {
        let most = amperes(config, 31, true);
        let coarse = bits(config, config.run, false);
        let other = amperes(config, coarse, false);
        let off = |amperes: f32| libm::fabsf(config.run - amperes);
        if most < config.run && off(other) < off(most) {
            (fine, run) = (false, coarse);
        }
    }
    let hold = bits(config, config.hold.min(config.run), fine);
    let parts = 8 - config.microsteps.trailing_zeros();
    let quiet = config.quiet_below;
    let below = quiet.filter(|v| *v > 0.0).map_or(0xfffff, |v| {
        // How long it takes for a 256th of a whole step at that speed.
        let part = 1.0 / config.steps_per_mm / (1u32 << parts) as f32;
        ((CLOCK * part / v + 0.5) as u32).min(0xfffff)
    });
    [
        // What it has noticed so far.
        (TROUBLE, 7),
        // SLAVECONF: it waits before it answers.
        (0x03, 2 << 8),
        // GCONF: told by wire how many microsteps, filtered pulses, and whether it is never
        // quiet.
        (
            0x00,
            1 << 6 | 1 << 7 | 1 << 8 | u32::from(quiet.is_none()) << 2,
        ),
        // CHOPCONF
        (
            0x6c,
            3 | 5 << 4
                | 2 << 15
                | u32::from(fine) << 17
                | parts << 24
                | u32::from(config.interpolate) << 28,
        ),
        // IHOLD_IRUN
        (0x10, hold as u32 | (run as u32) << 8 | 8 << 16),
        // TPOWERDOWN
        (0x11, 20),
        // TPWMTHRS
        (0x13, below),
        // PWMCONF
        (
            0x70,
            36 | 14 << 8 | 1 << 16 | 1 << 18 | 1 << 19 | 8 << 24 | 12 << 28,
        ),
    ]
}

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

/// What it is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Finding out how much was written before.
    Count,
    /// Writing this one.
    Write(usize),
    /// Finding out whether that arrived.
    Wrote(usize),
    /// Looking whether it is well.
    Look,
}

/// A driver, and how far it is set up.
pub struct Driver {
    address: u8,
    registers: [(u8, u32); REGISTERS],
    step: Step,
    /// How much was written, as it says.
    count: u8,
    tries: u8,
    /// Something has been said, and there is no answer yet.
    asked: Option<u64>,
    looked: u64,
}

/// How long an answer may take, in microseconds, and how often to look whether it is well.
const ANSWER: u64 = 100_000;
const LOOK: u64 = 1_000_000;

impl Driver {
    pub fn new(config: &DriverConfig) -> Self {
        Self {
            address: config.address,
            registers: registers(config),
            step: Step::Count,
            count: 0,
            tries: 0,
            asked: None,
            looked: 0,
        }
    }

    /// Whether it has been told everything.
    pub fn is_set(&self) -> bool {
        self.step == Step::Look
    }

    /// What to say next: the bytes, and how many come back. An error if it has not answered
    /// often enough.
    pub fn say(&mut self, now: u64) -> Result<Option<([u8; 10], usize, u8)>, ()> {
        match self.asked {
            Some(at) if now.saturating_sub(at) < ANSWER => return Ok(None),
            Some(_) => self.fails()?,
            None => {}
        }
        if self.step == Step::Look && now.saturating_sub(self.looked) < LOOK {
            return Ok(None);
        }
        self.asked = Some(now);
        let ((bytes, len), back) = match self.step {
            Step::Count | Step::Wrote(_) => (reads(self.address, COUNT), 10),
            Step::Look => (reads(self.address, TROUBLE), 10),
            Step::Write(i) => {
                let (register, value) = self.registers[i];
                (writes(0xf5, self.address, register | 0x80, value), 0)
            }
        };
        Ok(Some((bytes, len, back)))
    }

    fn fails(&mut self) -> Result<(), ()> {
        self.asked = None;
        self.tries += 1;
        if let Step::Wrote(i) = self.step {
            self.step = Step::Write(i);
        }
        if self.tries < TRIES { Ok(()) } else { Err(()) }
    }

    /// What came back. An error if it is not well.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) -> Result<(), ()> {
        if self.asked.take().is_none() {
            return Ok(());
        }
        let step = self.step;
        if let Step::Write(i) = step {
            self.step = Step::Wrote(i);
            return Ok(());
        }
        let register = if step == Step::Look { TROUBLE } else { COUNT };
        let Some(value) = answer(register, bytes) else {
            return self.fails();
        };
        match step {
            Step::Look => {
                self.looked = now;
                self.tries = 0;
                // It has started anew and forgotten everything, or has switched itself off.
                return if value & 7 == 0 { Ok(()) } else { Err(()) };
            }
            Step::Wrote(i) if value as u8 != self.count.wrapping_add(1) => {
                self.count = value as u8;
                self.step = Step::Write(i);
                return self.fails();
            }
            Step::Wrote(i) => {
                let next = i + 1;
                self.looked = now;
                self.step = match next < REGISTERS {
                    true => Step::Write(next),
                    false => Step::Look,
                };
            }
            _ => self.step = Step::Write(0),
        }
        (self.count, self.tries) = (value as u8, 0);
        Ok(())
    }
}
