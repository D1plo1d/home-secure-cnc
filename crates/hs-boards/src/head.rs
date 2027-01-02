// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// What the head is told and says is as Prusa-Firmware-Buddy 9.2.0 has it (src/module/indx_head/include/indx_head/modbus.hpp,
// errors.hpp, src/puppies/INDX.cpp, https://github.com/prusa3d/Prusa-Firmware-Buddy). How it is started, and what the
// board that it hangs on is told so that it asks it by itself, is hyiger's: klippy/extras/indx_head.py and src/indx_head.c
// (https://github.com/hyiger/coreone-indx-klipper). Rewritten in Rust.

//! The head of Prusa's INDX, which hangs behind the board of a CORE One on the same wire as [`crate::behind`], and
//! keeps the firmware that it has.
//!
//! It heats whatever nozzle is in it by a coil, looks how hot that is, and sees to that by itself. The board asks
//! it some hundred times a second for what its load cell says, and switches its heater off if nobody has said for
//! long that it is to be on, or if the board stops. From then on the board is the only one to speak on that wire:
//! what is for the others goes through it, one question at a time.

use crate::behind::{Place, Says, crc};
use crate::cell::Pace;
use crate::nozzle::Nozzle;
use alloc::vec::Vec;
use hs_cnc::{Does, HEAD_BLIND, HEAD_FAULT, HEAD_LOST, UNKNOWN};

/// Where it is on the wire: until it knows better, as it waits to be started, and then.
const NOBODY: u8 = 0x00;
const LOADER: u8 = 0x12;
pub(crate) const HEAD: u8 = 0x22;
/// What its bootloader says that it is.
const KIND: u8 = 45;
/// Its registers, and how many of each.
const STATUS: u16 = 0x8060;
pub(crate) const STATUS_BYTES: usize = 52;
const CONFIG: usize = 13;
/// The hottest that it takes.
const HOTTEST: f32 = 300.0;

/// All in microseconds. How often the board looks after it, asks for samples, and how it is; and how long it may
/// take to answer. Then after how many in a row that went wrong the board stops.
pub(crate) const PACE: [f32; 4] = [0.000_5, 0.002, 0.1, 0.01];
pub(crate) const ERRORS: u32 = 10;
/// For so long the heater may stay on without anybody saying so again, in seconds: Klipper's.
pub(crate) const HEATS: f32 = 3.0;
/// So often it is said again, as long as somebody wants it.
const REFRESH: u64 = 750_000;
const WANTED: u64 = 1_000_000;
/// The board says what it hears only to somebody who has said lately that he listens, and for how long, in seconds.
const LISTENS: u64 = 250_000;
pub(crate) const LISTENS_FOR: f32 = 1.0;
/// How long it is held in reset, and what it takes then.
const HELD: u64 = 10_000;
const LETS_GO: u64 = 20_000;
const AGAIN: u64 = 50_000;
const LOST: u64 = 400_000;
/// How long its bootloader takes to make out what its firmware is, at most.
const MAKES_OUT: u64 = 800_000;
/// So often something may go wrong while it starts, and the whole of it.
const TRIES: u8 = 20;
const STARTS: u8 = 3;
/// What it has said longer ago counts for nothing.
const STALE: u64 = 1_500_000;
/// How long it may take to look for a nozzle.
const LOOKS: u64 = 2_000_000;
/// Those of its faults with which it has switched itself off, as bits.
const HOT: u16 = 1 << 1 | 1 << 2 | 1 << 3 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14;

/// What can be said to it, by the name of the pin.
const OUTS: [&str; 5] = [
    "indx_head:heater",
    "indx_head:print_fan",
    "indx_head:led_red",
    "indx_head:led_green",
    "indx_head:led_blue",
];
/// Which of its registers is how much is to be taken off from how hot it looks, and how often that may change.
const OFFSET: usize = 7;
const APART: u64 = 95_000;
const HEATER: usize = 0;
const FAN: usize = 1;
const LED: usize = 2;
/// What it says. The first are temperatures.
const READS: [&str; 6] = [
    "indx_head:nozzle",
    "indx_head:board",
    "indx_head:mcu",
    "indx_head:ambient",
    "indx_head:print_fan",
    "indx_head:heatbreak_fan",
];
const TURNS: usize = 4;
/// Whether it has a nozzle.
const HOLDS: &str = "indx_head:nozzle_present";

/// Where a job is that is not on a pin of the board itself.
pub(crate) fn place(does: &Does, name: &str) -> Option<Place> {
    let of = |all: &[&str]| all.iter().position(|it| *it == name);
    match does {
        Does::Speaks(..) => of(&READS[..TURNS]).map(Place::Read),
        Does::Turns(..) => of(&READS[TURNS..]).map(|at| Place::Read(TURNS + at)),
        Does::Feels(_) => (name == HOLDS).then_some(Place::Feel(0)),
        Does::Heats(_) => (name == OUTS[HEATER]).then_some(Place::Out(HEATER)),
        _ => of(&OUTS).filter(|at| *at != HEATER).map(Place::Out),
    }
}

/// What one of its registers is, by where Prusa has it in the block.
#[derive(Clone, Copy)]
enum At {
    Faults = 0,
    Raw = 1,
    Nozzle = 2,
    Rate = 3,
    Power = 4,
    Energy = 5,
    Ambient = 7,
    Board = 8,
    Chip = 9,
    FanTurns = 10,
    FanPower = 11,
    FanWell = 13,
    CoolerTurns = 14,
    CoolerPower = 15,
    CoolerWell = 17,
    Time = 19,
    Holds = 21,
    Token = 22,
    Valid = 23,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Until what gives it its power is there.
    Off,
    Held,
    Boot(Boot),
    /// Its firmware has been started: until that answers.
    Wakes,
    /// The board asks it by itself from now on: until it has said how it is.
    Polls,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Boot {
    /// It is told where it is on the wire, to which it never answers.
    Address,
    Version,
    Kind,
    MakeOut,
    Print,
    Start,
}

/// What the board is to be told.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tells {
    /// To hold it in reset, or to let go of it.
    Reset(bool),
    /// To say this on the wire.
    Wire(Says),
    /// To ask it by itself.
    Poll,
    /// That somebody listens.
    Listens,
    /// What it is to do: which one this is, and whether the heater may stay on for that.
    Config(u8, bool, [u8; 2 * CONFIG]),
}

/// All that is known of it.
pub(crate) struct Head {
    pub oid: u32,
    /// What the machine has on it: what it does, and where.
    pub jobs: Vec<(Does, Place, bool)>,
    outs: [f32; OUTS.len()],
    /// When somebody has said last what those are to be.
    wanted: u64,
    step: Step,
    /// What was said on the wire that it has still to answer, and since when.
    asked: Option<u64>,
    from: u64,
    tries: u8,
    starts: u8,
    print: [u8; 32],
    /// What it was told last, and when; which one that was, and which has got there.
    told: Option<([u16; CONFIG], u64)>,
    sequence: u8,
    /// Its faults that it is to forget, and those that it had when it was started.
    clears: u16,
    had: u16,
    /// Those of [`HOT`] that somebody has been told of.
    told_of: u16,
    /// By how much its nozzle is not as hot as it looks, in hundredths of a degree, and how that is made out.
    offset: i16,
    nozzle: Nozzle,
    is_seen: bool,
    /// How much filament a step is, in millimetres, and whether it goes forwards while the pin is low. The last word.
    each: (f32, bool),
    before: bool,
    /// How warm the chamber is, °C, if that is known.
    pub air: Option<f32>,
    pub shakes: bool,
    /// It is to look anew whether it has a nozzle: a number that it says again then. And since when.
    token: u16,
    asks: u64,
    listens: Option<u64>,
    first: Option<(u32, [u8; STATUS_BYTES / 2])>,
    status: Option<([u16; STATUS_BYTES / 2], u64)>,
    /// How its clock goes by the board's.
    pub pace: Pace,
    pub fault: Option<u8>,
}

impl Head {
    pub fn new(oid: u32, speed: f32, each: (f32, bool)) -> Self {
        Self {
            oid,
            jobs: Vec::new(),
            outs: [0.0; OUTS.len()],
            wanted: 0,
            step: Step::Off,
            asked: None,
            from: 0,
            tries: 0,
            starts: 0,
            print: [0; 32],
            told: None,
            sequence: 0,
            clears: 0,
            had: 0,
            told_of: 0,
            offset: 0,
            nozzle: Nozzle::default(),
            is_seen: false,
            each,
            before: false,
            air: None,
            shakes: false,
            token: 0,
            asks: 0,
            listens: None,
            first: None,
            status: None,
            pace: Pace::new(speed),
            fault: None,
        }
    }

    /// The board that it hangs on knows nothing any more.
    pub fn forget(&mut self) {
        let jobs = core::mem::take(&mut self.jobs);
        *self = Self {
            jobs,
            told_of: self.told_of,
            ..Self::new(self.oid, self.pace.speed, self.each)
        };
    }

    /// These pulses are made, a word each: which bits are the filament's step, and its direction.
    pub fn feeds(&mut self, words: &[u16], [step, dir]: [u16; 2]) {
        for word in words {
            let is = word & step != 0;
            if is && !core::mem::replace(&mut self.before, is) {
                let forwards = (word & dir != 0) != self.each.1;
                self.nozzle.fed += if forwards { self.each.0 } else { -self.each.0 };
            }
            self.before = is;
        }
    }

    /// The same with only the steps of the filament's motor, and whether its direction's pin is high for each.
    pub fn feeds_made(&mut self, steps: impl Iterator<Item = bool>) {
        for way in steps {
            let forwards = way != self.each.1;
            self.nozzle.fed += if forwards { self.each.0 } else { -self.each.0 };
        }
    }

    /// The board is the only one to speak on the wire.
    pub fn is_polled(&self) -> bool {
        matches!(self.step, Step::Polls | Step::Ready)
    }

    /// It waits for something on the wire.
    pub fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    pub fn is_ready(&self, now: u64) -> bool {
        self.step == Step::Ready && self.is(now, At::Valid) == Some(1)
    }

    fn is(&self, now: u64, at: At) -> Option<u16> {
        let (all, when) = self.status?;
        (now.saturating_sub(when) < STALE).then_some(all[at as usize])
    }

    /// What one of [`READS`] is, °C.
    pub fn reads(&self, now: u64, which: usize) -> Option<f32> {
        let of = |at| Some(f32::from(self.is(now, at)? as i16));
        let is_valid = self.is(now, At::Valid)? == 1;
        match which {
            0 => of(At::Nozzle).filter(|_| is_valid).map(|it| it * 0.01),
            1 => of(At::Board),
            2 => of(At::Chip),
            3 => of(At::Ambient).filter(|_| is_valid).map(|it| it * 0.01),
            _ => None,
        }
    }

    /// How fast its fans turn, as `hs_cnc::Controller::set_turns` takes it. It can only tell of the one for the part
    /// while that gets all: until then it is taken for what it says about whether it is well.
    pub fn turns(&self, now: u64) -> impl Iterator<Item = (usize, u16)> {
        self.jobs.iter().filter_map(move |(does, place, _)| {
            let (Does::Turns(fan, _), Place::Read(which)) = (does, place) else {
                return None;
            };
            let all = match which - TURNS {
                0 => [At::FanTurns, At::FanPower, At::FanWell],
                _ => [At::CoolerTurns, At::CoolerPower, At::CoolerWell],
            };
            let [turns, power, well] = all.map(|at| self.is(now, at));
            let turns = match (turns, power, well) {
                (Some(0), Some(1..), Some(1..)) => UNKNOWN,
                (Some(turns), ..) => turns.min(u16::MAX - 1) + 1,
                _ => UNKNOWN,
            };
            Some((usize::from(*fan), turns))
        })
    }

    /// Whether it has a nozzle, if it says so.
    pub fn holds(&self, now: u64) -> Option<bool> {
        let is_new = self.is(now, At::Token)? == self.token;
        match self.is(now, At::Holds)? {
            1 if is_new => Some(true),
            2 if is_new => Some(false),
            _ => None,
        }
    }

    /// The same for `hs_cnc::SWITCHES`.
    pub fn switches(&self, now: u64) -> impl Iterator<Item = (usize, bool)> {
        self.jobs.iter().filter_map(move |(does, place, _)| {
            let (Does::Feels(at), Place::Feel(_)) = (does, place) else {
                return None;
            };
            Some((usize::from(*at), self.holds(now)?))
        })
    }

    /// What there is to tell of how hot its tip is, each time that it has said something new.
    fn see_to_nozzle(&mut self, now: u64) {
        if !core::mem::take(&mut self.is_seen) {
            return;
        }
        let Some(heat) = self.heat(now).filter(|_| self.holds(now) == Some(true)) else {
            (self.offset, self.nozzle) = (0, Nozzle::default());
            return;
        };
        let (offset, is_wrong) = self.nozzle.looks(&heat, self.air);
        self.offset = offset;
        if is_wrong {
            self.fault = Some(HEAD_BLIND);
        }
    }

    /// What is known of how hot it gets: how hot it looks, °C, how fast that changes, °C/s, how much its fan gets, how
    /// warm its board is, and what it has used, in millionths of a joule. `None` without a nozzle.
    pub fn heat(&self, now: u64) -> Option<Heat> {
        self.is(now, At::Valid).filter(|it| *it == 1)?;
        let of = |at| Some(f32::from(self.is(now, at)? as i16));
        let (all, when) = self.status?;
        let energy = u32::from(all[At::Energy as usize]);
        Some(Heat {
            when,
            looks: of(At::Raw)? * 0.01,
            nozzle: of(At::Nozzle)? * 0.01,
            rate: of(At::Rate)? * 0.01,
            board: of(At::Board)?,
            fan: f32::from(self.is(now, At::FanPower)?) / 255.0,
            power: f32::from(self.is(now, At::Power)?) / 255.0,
            energy: energy | u32::from(all[At::Energy as usize + 1]) << 16,
        })
    }

    /// What it is to do: a share of all, or °C.
    pub fn set(&mut self, now: u64, at: usize, value: f32) {
        self.outs[at] = value;
        self.wanted = now;
    }

    fn config(&self, now: u64) -> [u16; CONFIG] {
        let byte = |share: f32| (share.clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
        let two = |low: u16, high: u16| low | high << 8;
        let is_wanted = now.saturating_sub(self.wanted) < WANTED;
        let target = match is_wanted && self.outs[HEATER].is_finite() {
            true => self.outs[HEATER].clamp(0.0, HOTTEST),
            false => 0.0,
        };
        let light: [u16; 3] = core::array::from_fn(|i| byte(self.outs[LED + i]));
        let mode = u16::from(light.iter().any(|it| *it > 0));
        [
            (target + 0.5) as u16,
            byte(if is_wanted { self.outs[FAN] } else { 0.0 }),
            two(light[0], light[1]),
            two(light[2], 0),
            0,
            // How long it takes to change from one colour to the next, in milliseconds.
            0,
            mode,
            self.offset as u16,
            self.token,
            1,
            self.shakes.into(),
            self.clears,
            0,
        ]
    }

    /// What the board is to be told now, if anything. `may` be started once what it gets its power from is there, and
    /// nobody else has asked anything on the wire.
    pub fn next(&mut self, now: u64, may: bool) -> Option<Tells> {
        if self.asked.is_some_and(|at| now.saturating_sub(at) > LOST) {
            self.fails(now);
        }
        if self.asked.is_some() {
            return None;
        }
        if self.is_polled() {
            return self.says(now);
        }
        if !may || now < self.from {
            return None;
        }
        let boot = match self.step {
            Step::Off => {
                (self.step, self.from) = (Step::Held, now + HELD);
                return Some(Tells::Reset(true));
            }
            Step::Held => {
                self.goes_on(now, Step::Boot(Boot::Address), LETS_GO);
                return Some(Tells::Reset(false));
            }
            Step::Boot(boot) => boot,
            _ => {
                self.asked = Some(now);
                return Some(Tells::Wire(Says::reads(HEAD, STATUS, 1)));
            }
        };
        self.asked = Some(now);
        const SALT: [u8; 4] = [0x91, 0x4a, 0x2c, 0xe7];
        Some(Tells::Wire(match boot {
            Boot::Address => Says::of(&[NOBODY, 0x01, LOADER, 0], &[], 2000),
            Boot::Version => Says::of(&[LOADER, 0x00], &[], 0),
            Boot::Kind => Says::of(&[LOADER, 0x03], &[], 0),
            Boot::MakeOut => Says::of(&[LOADER, 0x0f], &SALT, 0),
            Boot::Print => Says::of(&[LOADER, 0x0e, 0, 32], &[], 0),
            Boot::Start => {
                let mut all = [0; 36];
                all[..4].copy_from_slice(&SALT);
                all[4..].copy_from_slice(&self.print);
                Says::of(&[LOADER, 0x05], &all, 100_000)
            }
        }))
    }

    /// While the board asks it by itself.
    fn says(&mut self, now: u64) -> Option<Tells> {
        if self.told.is_none() {
            return self.tells(now, false);
        }
        if self.listens.is_none() {
            self.listens = Some(now);
            return Some(Tells::Listens);
        }
        if self.pace.is_new() && self.status.is_none() && self.tries == 0 {
            self.tries = 1;
            self.asks = now;
            return Some(Tells::Poll);
        }
        if self.listens.is_some_and(|at| now - at > LISTENS) {
            self.listens = Some(now);
            return Some(Tells::Listens);
        }
        if self.step == Step::Polls && now.saturating_sub(self.asks) > LOOKS {
            self.fault = Some(HEAD_LOST);
            self.asks = now;
        }
        // It has forgotten its faults: that is not said twice.
        self.see_to_nozzle(now);
        let (told, at) = self.told?;
        let config = self.config(now);
        let since = now.saturating_sub(at);
        // How hot it looks does not matter as soon as all else.
        let mut same = config;
        same[OFFSET] = told[OFFSET];
        let is_new = told != same || told != config && since > APART;
        (is_new || config[0] > 0 && since > REFRESH)
            .then(|| self.tells(now, config[0] > 0))
            .flatten()
    }

    fn tells(&mut self, now: u64, stays: bool) -> Option<Tells> {
        let config = self.config(now);
        self.sequence = self.sequence.wrapping_add(1);
        self.told = Some((config, now));
        let mut bytes = [0; 2 * CONFIG];
        for (to, one) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(config) {
            *to = one.to_be_bytes();
        }
        Some(Tells::Config(self.sequence, stays, bytes))
    }

    fn goes_on(&mut self, now: u64, step: Step, after: u64) {
        (self.step, self.from, self.tries) = (step, now + after, 0);
    }

    /// Nothing that makes sense has come of what was said on the wire.
    fn fails(&mut self, now: u64) {
        self.asked = None;
        self.tries = self.tries.saturating_add(1);
        self.from = now + AGAIN;
        match self.step {
            Step::Boot(Boot::Address) => self.goes_on(now, Step::Boot(Boot::Version), 2000),
            // It is busy with that, and says nothing.
            Step::Boot(Boot::MakeOut) => self.goes_on(now, Step::Boot(Boot::Print), MAKES_OUT),
            _ if self.tries < TRIES => {
                // It may not have heard where it is to be.
                if self.step == Step::Boot(Boot::Version) {
                    let tries = self.tries;
                    self.step = Step::Boot(Boot::Address);
                    self.tries = tries;
                }
            }
            _ if self.starts < STARTS => {
                self.starts += 1;
                self.goes_on(now, Step::Off, AGAIN);
            }
            _ => self.fault = Some(HEAD_LOST),
        }
    }

    /// What came back on the wire, if anything did.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) {
        if self.asked.is_none() {
            return;
        }
        let tries = self.tries;
        if self.takes(now, bytes).is_none() {
            self.fails(now);
            // It has to be told again and again where it is before it may count as gone.
            if self.step == Step::Boot(Boot::Version) {
                self.tries = tries;
            }
            return;
        }
        self.asked = None;
    }

    fn takes(&mut self, now: u64, bytes: &[u8]) -> Option<()> {
        let Step::Boot(boot) = self.step else {
            // Whether its firmware is there, and what was wrong before that.
            let [HEAD, 4, 2, high, low, end @ ..] = bytes else {
                return None;
            };
            (*end == crc(&bytes[..5]).to_le_bytes()).then_some(())?;
            self.had = u16::from_be_bytes([*high, *low]);
            // Somebody has to know what it has switched itself off for before it is forgotten.
            if self.had & HOT & !core::mem::replace(&mut self.told_of, self.had) != 0 {
                self.fault = Some(HEAD_FAULT + (self.had & HOT).trailing_zeros() as u8);
            }
            self.clears = self.had;
            self.goes_on(now, Step::Polls, 0);
            return Some(());
        };
        let len = usize::from(*bytes.get(2)?);
        let (all, end) = bytes.split_at_checked(3 + len)?;
        let is_well = all[..2] == [LOADER, 0] && end == crc(all).to_le_bytes();
        let body = is_well.then_some(&all[3..])?;
        let next = match boot {
            Boot::Address => Boot::Version,
            Boot::Version => Boot::Kind,
            Boot::Kind => {
                let has = body.get(7..11)?.iter().any(|byte| *byte != 0);
                (body.first() == Some(&KIND) && has).then_some(())?;
                Boot::MakeOut
            }
            Boot::MakeOut => {
                self.goes_on(now, Step::Boot(Boot::Print), MAKES_OUT);
                return Some(());
            }
            Boot::Print => {
                self.print = body.try_into().ok()?;
                Boot::Start
            }
            Boot::Start => {
                (body.first() == Some(&1)).then_some(())?;
                self.goes_on(now, Step::Wakes, AGAIN);
                return Some(());
            }
        };
        self.goes_on(now, Step::Boot(next), 0);
        Some(())
    }

    /// It has heard what it is to do, by its number.
    pub fn is_told(&mut self, sequence: u8) {
        if self.sequence == sequence
            && let Some((told, _)) = &mut self.told
        {
            // Its faults are not to be forgotten twice.
            self.clears &= !told[11];
            told[11] = 0;
        }
    }

    /// How it is, one half after the other, and when that was asked, by the board's clock.
    pub fn is_like(&mut self, now: u64, (low, clock): (u32, u64), offset: usize, bytes: &[u8]) {
        let Ok(half) = <[u8; STATUS_BYTES / 2]>::try_from(bytes) else {
            return;
        };
        if offset == 0 {
            self.first = Some((low, half));
            return;
        }
        let Some((_, first)) = self.first.take().filter(|(at, _)| *at == low) else {
            return;
        };
        let mut all = [0; STATUS_BYTES / 2];
        let both = first.as_chunks::<2>().0.iter().chain(half.as_chunks().0);
        for (to, two) in all.iter_mut().zip(both) {
            *to = u16::from_be_bytes(*two);
        }
        let time = At::Time as usize;
        let micros = u32::from(all[time]) | u32::from(all[time + 1]) << 16;
        self.pace.hear(clock, micros);
        (self.status, self.is_seen) = (Some((all, now)), true);
        let faults = all[At::Faults as usize];
        self.had &= faults;
        let new = faults & !self.had;
        if new & HOT != 0 {
            self.fault = Some(HEAD_FAULT + (new & HOT).trailing_zeros() as u8);
        }
        // It has started anew, or something of no concern.
        self.clears |= new & !HOT;
        if self.step == Step::Polls && self.pace.is_known() {
            self.step = Step::Ready;
        }
    }
}

/// See [`Head::heat`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Heat {
    pub when: u64,
    pub looks: f32,
    pub nozzle: f32,
    pub rate: f32,
    pub board: f32,
    pub fan: f32,
    pub power: f32,
    pub energy: u32,
}
