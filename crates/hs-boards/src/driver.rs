// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
//
// How what drives a motor is spoken to, from Klipper's klippy/extras/tmc_uart.py, tmc2130.py and
// tmc.py (https://www.klipper3d.org), rewritten in Rust.

use crate::tmc::{KINDS, Registers};
use alloc::boxed::Box;
use alloc::vec::Vec;
use hs_cnc::Drives;

/// Counts what was written, of one with a single wire.
const COUNT: u8 = 0x02;
/// What has gone wrong with it.
const TROUBLE: u8 = 0x01;
/// Of a TMC2660: its last register, and what there has it say how it is.
const SAYS: (u8, u32) = (0x0e, 0x20);
/// What makes the clock of a TMC5262: its register, what is in that once it runs, the bit that has it begin to and is
/// clear once it does, the one that watches over it, and those that say what is wrong with it, which ones clear.
const CLOCK: u8 = 0x0b;
const RUNS: u32 = 15 << 5 | WATCHES | 1 << 2;
const BEGINS: u32 = 1;
const WATCHES: u32 = 1 << 3;
const STOOD: [u32; 2] = [3 << 13, 7 << 12];
/// How long that may take, in microseconds.
const STARTS: u64 = 500_000;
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
    /// The same of one that is told twenty bits at a time.
    Short([u8; 3]),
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
    /// What a job has said.
    Change,
    /// That it feels being held up in the middle of a print.
    Crash,
}

/// How far its clock is, as in `_handle_pll_init` of Klipper's tmc5262.py.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Clock {
    /// Whether it runs as it is to.
    Runs,
    /// Nobody watches over it now,
    Free,
    /// it begins anew,
    Begins,
    /// it does so until then,
    Until(u64),
    /// what was wrong before is of no matter,
    Clears,
    /// and nothing is now.
    Well,
}

/// What it is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Finding out how much was written before.
    Count,
    /// Seeing to its clock: how far that is.
    Clock(Clock),
    /// Writing this one of a list.
    Write(usize),
    /// Finding out whether that arrived.
    Wrote(usize),
    /// Looking whether it is well.
    Look,
    /// Finding out where in a round of its magnets it has the motor.
    Round,
    /// Finding out what is in one of its registers.
    Read,
}

impl Clock {
    /// What it is told then. Nothing if it is asked.
    fn says(self) -> Option<u32> {
        match self {
            Self::Runs | Self::Until(_) | Self::Well => None,
            Self::Free => Some(RUNS & !WATCHES),
            Self::Begins => Some(RUNS | BEGINS),
            Self::Clears => Some(RUNS | STOOD[0]),
        }
    }
}

/// A driver, and how far it is set up.
pub struct Driver {
    /// What its wire is called on the board.
    pub oid: u32,
    /// Which of the machine's motors it drives: `Motor::number`.
    pub motor: u8,
    /// What it is told, now, and as it was set up if that is something else.
    registers: Registers,
    was: Option<Box<Registers>>,
    /// What a job has said that it has not been told yet.
    changes: Vec<(u8, u32)>,
    /// Its address on one wire. One with four has none.
    address: Option<u8>,
    /// What connects its wire to it, and how: outputs of the board, and whether they are high.
    pub select: Vec<(u32, bool)>,
    /// How many are behind each other, and which it is, from 1.
    pub chain: [u8; 2],
    lists: [Vec<(u8, u32)>; 5],
    list: List,
    /// What it was told before `List::Change`.
    over: List,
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
    /// Where in a round it has its motor, of 1024, and whether that is to be found out.
    round: Option<u16>,
    measures: bool,
    /// The register that somebody wants to know, and what is in it.
    reads: Option<u8>,
    read: Option<(u8, u32)>,
    /// Whether the pin that says which way it goes is the other way round.
    pub backwards: bool,
}

/// What says that: four whole steps are a round, and it begins there when it is switched on.
const ROUND: u8 = 0x6a;

/// How long an answer may take, in microseconds, and how often to look whether it is well.
const ANSWER: u64 = 100_000;
const LOOK: u64 = 1_000_000;

impl Driver {
    /// One that is told these, all of them at first.
    pub fn new(
        [oid, motor]: [u32; 2],
        address: Option<u8>,
        chain: [u8; 2],
        registers: Registers,
    ) -> Self {
        let mut new = Self {
            oid,
            motor: motor as u8,
            registers,
            was: None,
            changes: Vec::new(),
            address,
            select: Vec::new(),
            chain,
            lists: Default::default(),
            list: List::All,
            over: List::All,
            then: None,
            step: Step::Count,
            count: None,
            tries: 0,
            asked: None,
            looked: 0,
            fresh: true,
            round: None,
            measures: false,
            reads: None,
            read: None,
            backwards: false,
        };
        new.list();
        new
    }

    /// Whether it is told twenty bits at a time, and nothing can be read back.
    fn is_short(&self) -> bool {
        KINDS[usize::from(self.registers.kind)] == "tmc2660"
    }

    /// Whether its clock has to be made to run.
    fn has_clock(&self) -> bool {
        KINDS[usize::from(self.registers.kind)] == "tmc5262"
    }

    /// The bits of what has gone wrong with it.
    fn troubles(&self) -> u32 {
        if self.has_clock() { 0x3f } else { 7 }
    }

    /// Where it begins to be told a list.
    fn begins(&self) -> Step {
        match self.has_clock() {
            true => Step::Clock(Clock::Runs),
            false => Step::Write(0),
        }
    }

    /// Puts down what there is to say to it.
    fn list(&mut self) {
        let mut all = Vec::with_capacity(self.registers.all.len() + 1);
        if !self.is_short() {
            // What it has noticed so far.
            all.push((TROUBLE, self.troubles()));
        }
        all.extend_from_slice(&self.registers.all);
        let [feel, rest] = self.registers.feels.clone();
        let change = core::mem::take(&mut self.lists[List::Change as usize]);
        self.lists = [all, feel, rest, change, self.registers.crash.clone()];
    }

    /// Does what a job says.
    pub fn change(&mut self, says: Drives) {
        let list = match self.list {
            List::Change => self.over,
            list => list,
        };
        if list == List::Crash && self.then.is_none() {
            // That comes behind what is new, and stands.
            self.then = Some(List::Crash);
        }
        if says == Drives::Again {
            // All that is another is among that.
            self.changes.clone_from(&self.registers.all);
            return;
        }
        if says == Drives::AsSetUp {
            let Some(was) = self.was.take() else { return };
            self.registers = *was;
            self.changes.clone_from(&self.registers.all);
            return self.list();
        }
        self.was
            .get_or_insert_with(|| Box::new(self.registers.clone()));
        let all = self.registers.change(says);
        self.is_new(all);
    }

    /// Nothing has moved for a while, or something does again.
    pub fn idles(&mut self, idles: bool) {
        let all = self.registers.idles(idles);
        if !all.is_empty() {
            self.is_new(all);
        }
    }

    /// These registers are others now.
    fn is_new(&mut self, all: Vec<(u8, u32)>) {
        for (register, value) in all {
            match self.changes.iter_mut().find(|(at, _)| *at == register) {
                Some(told) => told.1 = value,
                None => self.changes.push((register, value)),
            }
        }
        // What it is in the middle of being told goes on as it is, with what is new in it.
        self.list();
    }

    /// As if nothing had been said to it yet.
    pub fn forget(&mut self) {
        (self.list, self.then, self.step) = (List::All, None, Step::Count);
        self.changes.clear();
        (self.count, self.tries, self.asked) = (None, 0, None);
        (self.looked, self.fresh) = (0, true);
        (self.round, self.measures) = (None, false);
        (self.reads, self.read) = (None, None);
    }

    /// Finds out what is in that register: [`Self::read`]. Of one that is told twenty bits at a time it is one of its
    /// three answers.
    pub fn reads(&mut self, register: u8) {
        (self.reads, self.read) = (Some(register), None);
    }

    /// The register, and what is in it, once that is known.
    pub fn read(&self) -> Option<(u8, u32)> {
        self.read
    }

    /// The register that it was told as this one of all, and what.
    pub fn written(&self, i: usize) -> Option<(u8, u32)> {
        self.registers.all.get(i).copied()
    }

    /// What is in one of its registers, as far as it was told.
    pub fn holds(&self, register: u8) -> u32 {
        self.registers.of(register)
    }

    /// How many steps make a whole one.
    pub fn parts(&self) -> u32 {
        256 >> self.registers.parts()
    }

    /// Whether it has nothing to say, and nobody has anything to tell it.
    pub fn rests(&self) -> bool {
        let rests = matches!(self.is_told(), Some(List::All | List::Rest | List::Change));
        rests && !self.is_asked() && self.reads.is_none() && !self.measures
    }

    /// Finds out where in a round of its magnets it has its motor, which has to stand still.
    pub fn measure(&mut self) {
        (self.round, self.measures) = (None, true);
    }

    /// That, once it is known, as steps go forwards, and how many steps such a round has. An error while it is
    /// not known yet.
    pub fn round(&self) -> Result<Option<(u16, u16)>, ()> {
        if self.measures {
            return Err(());
        }
        let steps = 1024 >> self.registers.parts();
        let round = self.round.map(|at| match self.backwards {
            // Klipper's `TMCCommandHelper` has it so: a pin that is high goes down.
            true => at,
            false => 1023 - at,
        });
        Ok(round.map(|at| {
            (
                ((u32::from(at) * steps + 512) / 1024 % steps) as u16,
                steps as u16,
            )
        }))
    }

    /// Has it be told this, once it has been told what comes before that.
    pub fn tell(&mut self, list: List) {
        if !self.lists[list as usize].is_empty() {
            self.then = Some(list);
        }
    }

    /// Whether it has been told everything, and what last.
    pub fn is_told(&self) -> Option<List> {
        let rests = self.then.is_none() && self.changes.is_empty();
        (self.step == Step::Look && rests).then_some(self.list)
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
        if self.step == Step::Look && !self.changes.is_empty() {
            self.lists[List::Change as usize] = core::mem::take(&mut self.changes);
            (self.over, self.list) = (self.list, List::Change);
            self.step = self.begins();
        }
        if self.step == Step::Look
            && let Some(list) = self.then.take()
        {
            (self.list, self.step) = (list, Step::Write(0));
        }
        if self.step == Step::Look && self.measures {
            self.step = Step::Round;
        }
        if self.step == Step::Look && self.reads.is_some() {
            self.step = Step::Read;
        }
        if self.step == Step::Look && now.saturating_sub(self.looked) < LOOK {
            return Ok(None);
        }
        let Some(address) = self.address else {
            // What it is asked for it says while it is told the next, whatever that is.
            let (register, value) = match self.step {
                Step::Look | Step::Round | Step::Read => (TROUBLE, 0),
                Step::Count => {
                    self.step = self.begins();
                    match self.step {
                        Step::Write(i) => self.write(i),
                        _ => (CLOCK, 0),
                    }
                }
                Step::Clock(_) => (CLOCK, 0),
                Step::Write(i) | Step::Wrote(i) => self.write(i),
            };
            self.asked = Some(now);
            if self.is_short() {
                // How it is it says if its last register is told to ask for that.
                let (register, value) = match self.step {
                    Step::Look => (SAYS.0, self.registers.of(SAYS.0) | SAYS.1),
                    // The first of its answers.
                    Step::Round => (SAYS.0, self.registers.of(SAYS.0) & !0x30),
                    Step::Read => {
                        let rest = self.registers.of(SAYS.0) & !0x30;
                        (SAYS.0, rest | u32::from(self.wanted() & 3) << 4)
                    }
                    _ => (register, value),
                };
                let [_, a, b, c] = value.to_be_bytes();
                return Ok(Some(Ask::Short([register | a, b, c])));
            }
            let [a, b, c, d] = value.to_be_bytes();
            return Ok(Some(match self.step {
                Step::Look => Ask::Spi([register, 0, 0, 0, 0], [register, 0, 0, 0, 0]),
                Step::Clock(clock) => match clock.says() {
                    Some(value) => {
                        let [a, b, c, d] = value.to_be_bytes();
                        Ask::Spi([CLOCK | 0x80, a, b, c, d], [0; 5])
                    }
                    None => Ask::Spi([CLOCK, 0, 0, 0, 0], [CLOCK, 0, 0, 0, 0]),
                },
                Step::Round => Ask::Spi([ROUND, 0, 0, 0, 0], [ROUND, 0, 0, 0, 0]),
                Step::Read => {
                    let register = self.wanted();
                    Ask::Spi([register, 0, 0, 0, 0], [register, 0, 0, 0, 0])
                }
                _ => Ask::Spi([register | 0x80, a, b, c, d], [0; 5]),
            }));
        };
        self.asked = Some(now);
        let ((bytes, len), back) = match self.step {
            Step::Count | Step::Clock(_) | Step::Wrote(_) => (reads(address, COUNT), 10),
            Step::Look => (reads(address, TROUBLE), 10),
            Step::Round => (reads(address, ROUND), 10),
            Step::Read => (reads(address, self.wanted()), 10),
            Step::Write(i) => {
                let (register, value) = self.write(i);
                (writes(0xf5, address, register | 0x80, value), 0)
            }
        };
        Ok(Some(Ask::Uart(bytes, len, back)))
    }

    fn wanted(&self) -> u8 {
        self.reads.unwrap_or(TROUBLE)
    }

    /// That is what is in the register that was asked for.
    fn is_read(&mut self, value: u32) -> Result<(), ()> {
        self.read = self.reads.take().map(|register| (register, value));
        (self.step, self.tries) = (Step::Look, 0);
        Ok(())
    }

    /// Its clock is so far, and it has said this. An error if it does not run.
    fn clock(&mut self, now: u64, clock: Clock, value: u32) -> Result<(), ()> {
        self.tries = 0;
        let next = match clock {
            Clock::Runs if value & (RUNS | STOOD[1] | 3 | 0x1f << 5) == RUNS => None,
            Clock::Runs => Some(Clock::Free),
            Clock::Free => Some(Clock::Begins),
            Clock::Begins => {
                // Where in a round it has its motor is another then.
                self.round = None;
                Some(Clock::Until(now + STARTS))
            }
            Clock::Until(_) if value & BEGINS == 0 => Some(Clock::Clears),
            Clock::Until(end) if now >= end => return Err(()),
            Clock::Until(_) => Some(clock),
            Clock::Clears => Some(Clock::Well),
            Clock::Well if value & STOOD[1] != 0 => return Err(()),
            Clock::Well => None,
        };
        self.step = next.map_or(Step::Write(0), Step::Clock);
        Ok(())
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
        if self.step == Step::Look && self.list == List::Change {
            self.list = self.over;
        }
    }

    /// The same for one that says twenty bits: too hot, a wire at ground, or no amperes at all,
    /// as after it was switched on.
    fn hear_short(&mut self, now: u64, bytes: &[u8]) -> Result<(), ()> {
        let [a, b, c] = *bytes else {
            return self.fails();
        };
        let value = u32::from_be_bytes([0, a, b, c]);
        if matches!(value, 0 | 0xff_ffff) {
            return self.fails();
        }
        match self.step {
            Step::Read => return self.is_read(value),
            Step::Round => return self.is_at(value >> 14),
            Step::Write(i) => self.goes_on(now, i),
            _ if value & 0x1a0 != 0 || value >> 14 & 0x1f == 0 => {
                // It may be so for a moment.
                self.looked = 0;
                return self.fails();
            }
            _ => (self.looked, self.tries) = (now, 0),
        }
        Ok(())
    }

    fn is_at(&mut self, round: u32) -> Result<(), ()> {
        self.round = Some(round as u16 & 1023);
        (self.measures, self.step, self.tries) = (false, Step::Look, 0);
        Ok(())
    }

    /// How it is, as it says.
    fn is_well(&mut self, now: u64, trouble: u32) -> Result<(), ()> {
        (self.looked, self.tries) = (now, 0);
        if core::mem::take(&mut self.fresh) {
            return Ok(());
        }
        // It has started anew and forgotten everything, or has switched itself off.
        if trouble & self.troubles() == 0 {
            Ok(())
        } else {
            Err(())
        }
    }

    /// What came back. An error if it is not well.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) -> Result<(), ()> {
        if self.asked.take().is_none() {
            return Ok(());
        }
        let step = self.step;
        if self.is_short() {
            return self.hear_short(now, bytes);
        }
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
                Step::Clock(clock) => match clock.says() {
                    Some(told) if value != told => self.fails(),
                    _ => self.clock(now, clock, value),
                },
                Step::Look => self.is_well(now, value),
                Step::Round => self.is_at(value),
                Step::Read => self.is_read(value),
                _ => self.fails(),
            };
        }
        if let Step::Write(i) = step {
            self.step = Step::Wrote(i);
            return Ok(());
        }
        let register = match step {
            Step::Look => TROUBLE,
            Step::Round => ROUND,
            Step::Read => self.wanted(),
            _ => COUNT,
        };
        let Some(value) = answer(register, bytes) else {
            return self.fails();
        };
        match step {
            Step::Look => return self.is_well(now, value),
            Step::Round => return self.is_at(value),
            Step::Read => return self.is_read(value),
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
