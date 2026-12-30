// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2025  Gareth Farrington <gareth@waves.ky>
// Copyright (C) 2020-2026  Kevin O'Connor <kevin@koconnor.net>
//
// What a load cell's chip is told, when the board is to stop for it, and when it has taken which
// sample are as Klipper's klippy/extras/hx71x.py, load_cell_probe.py, trigger_analog.py and
// bulk_sensor.py have them (https://www.klipper3d.org), rewritten in Rust.

//! What a board reads by itself to feel the bed: a load cell, which says how hard the nozzle is
//! pushed, or a coil, which says how near the metal of the bed is ([`Eddy`]).
//!
//! The board stops the motors that lower the nozzle as soon as that is pushed harder than it was at
//! rest by so much, or the coil is so near. All of what it has read comes here as well, some
//! samples at a time, and later: when each was taken is made out from how many there have been.

use crate::eddy::{self, Eddy};
use crate::scale::{Chip, Filter, Step};
use crate::wiring;
use alloc::vec::Vec;
use hs_cnc::{Gathered, Weight};

/// Why the board says that it has stopped if the cell says what it never should: this, and a
/// little more for each of the reasons.
pub(crate) const WRONG: u32 = 240;
/// How often the board looks for a sample in the time that one takes: Klipper's.
pub(crate) const LOOKS: f32 = 10.0;
/// So many may be missing until the board stops: Klipper's.
pub(crate) const MISSES: u32 = 3;
/// Bits behind the point of what the board makes of a sample, in grams: Klipper's.
const GRAMS: f32 = 32_768.0;
/// Bytes of a sample.
const SAMPLE: usize = 4;
/// Samples that wait here for whoever takes one every millisecond.
const WAIT: usize = 64;
/// How often it is asked how many there have been, in microseconds, and how many of its answers
/// count. Between two there is no whole number of samples, so that they say more together.
const ASKS: u64 = 51_000;
const ANSWERS: usize = 8;
/// How long it has been still before it counts how the cell stands at rest, in microseconds.
const STILL: u64 = 20_000;
/// How long it goes on measuring after nobody wanted it any more, in microseconds: how fast it
/// does that shows the better the longer it goes.
const LINGERS: u64 = 10_000_000;
/// How often in a row its wires may go wrong.
const FAILS: u8 = 3;
/// How long a chip on two wires has to answer, in microseconds.
const ANSWER: u64 = 200_000;
/// So many samples of a coil in a row may be no good. It is only that it is too far away from
/// anything at times.
const BLIND: u16 = 200;
/// And so many of a load cell.
const SILLY: u16 = 12;

/// How something counts microseconds that has a clock of its own, by the board's clock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pace {
    /// Ticks of the board's in a second.
    pub speed: f32,
    /// What both have said at first, and the last few times.
    first: Option<(f64, u64)>,
    all: [(f64, u64); ANSWERS],
    count: usize,
}

impl Pace {
    pub fn new(speed: f32) -> Self {
        Self {
            speed,
            first: None,
            all: [(0.0, 0); ANSWERS],
            count: 0,
        }
    }

    /// Nothing has been heard yet.
    pub fn is_new(&self) -> bool {
        self.count == 0
    }

    /// It is known well enough to say when something was.
    pub fn is_known(&self) -> bool {
        self.count >= 3
    }

    /// The last that it has said, which wraps round after an hour.
    fn last(&self) -> Option<u64> {
        let last = self.count.checked_sub(1)?;
        Some(self.all[last % ANSWERS].1)
    }

    fn whole(&self, micros: u32) -> u64 {
        let Some(last) = self.last() else {
            // So that there is something before that.
            return u64::from(micros) + (1 << 32);
        };
        let ahead = micros.wrapping_sub(last as u32) as i32;
        last.saturating_add_signed(ahead.into())
    }

    /// Its clock says this, and the board's that.
    pub fn hear(&mut self, clock: u64, micros: u32) {
        let micros = self.whole(micros);
        if self.last().is_some_and(|last| micros < last) {
            // It has started anew.
            *self = Self::new(self.speed);
            return self.hear(clock, micros as u32);
        }
        let answer = (clock as f64, micros);
        self.first.get_or_insert(answer);
        self.all[self.count % ANSWERS] = answer;
        self.count += 1;
    }

    /// When that was, by the board's clock.
    pub fn when(&self, micros: u32) -> Option<f64> {
        let (last, (first, from)) = (self.last()?, self.first?);
        let usual = f64::from(self.speed) * 1e-6;
        let known = self.count.min(ANSWERS);
        let (latest, _) = self.all[(self.count - 1) % ANSWERS];
        let passed = (last - from) as f64;
        // Each answer is off by some hundred microseconds.
        let every = match passed > 5e6 {
            true => ((latest - first) / passed).clamp(0.99 * usual, 1.01 * usual),
            false => usual,
        };
        let since = |is: u64| is as i64 - last as i64;
        let all = self.all[..known].iter();
        let sum: f64 = all.map(|(at, is)| at - since(*is) as f64 * every).sum();
        Some(sum / known as f64 + since(self.whole(micros)) as f64 * every)
    }
}

/// What it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Is {
    /// It weighs.
    Load(wiring::Cell),
    /// It measures eddy currents.
    Coil(Eddy),
}

impl Is {
    /// How often it takes a sample, in seconds.
    fn hertz(&self) -> f32 {
        match self {
            Self::Load(cell) => cell.hertz,
            Self::Coil(_) => eddy::HERTZ,
        }
    }
}

impl Is {
    /// What the other channel of a load cell's chip is for.
    pub(crate) fn second(&self) -> Option<wiring::Second> {
        match self {
            Self::Load(cell) => cell.second,
            Self::Coil(_) => None,
        }
    }
}

/// What the chip of a coil is told or asked before it measures.
pub(crate) enum Tells {
    /// To set a register.
    Set([u8; 3]),
    /// What a register says.
    Ask(u8),
    /// This, by four wires, and whether it is to answer.
    Say(Vec<u8>, bool),
}

/// The most that a chip with 24 bits says.
const FULL: i32 = 8_388_607;

/// What somebody wants to know of a load cell.
#[derive(Debug)]
struct Gather {
    /// So many samples, over so many seconds.
    count: u32,
    seconds: f32,
    /// What it came to so far.
    sum: f64,
    is: Gathered,
    /// Those that differ, in order.
    differ: Vec<i32>,
    /// Which was the first, and what was wrong before that.
    first: Option<u64>,
    errors: [u32; 2],
}

/// Which input the other channel is for the chip (B, eight times as strong), and that every so many-th sample is of
/// that: Prusa's.
pub(crate) const SECOND: u32 = 4;
pub(crate) const DUTY: u32 = 13;
/// How a board that measures both in turn says which it was, that it has not settled again after the other, and
/// that something is wrong.
const OF_SECOND: u32 = 1 << 24;
const STALE: u32 = 1 << 25;
const NONSENSE: u32 = 3 << 30;
/// Samples that say nothing yet after the chip was told something else.
const SETTLES: u64 = 4;
/// How what five samples say one after the other shows a jump: Prusa's.
const JUMP: [f32; 5] = [-0.193_981_1, -0.592_259, 0.0, 0.592_259, 0.193_981_1];

/// One of them.
pub(crate) struct Cell {
    /// What reads it, what stops for it, and what makes grams of what that reads. Then what a coil's
    /// chip is spoken to by.
    pub oids: [u32; 4],
    pub is: Is,
    /// How warm a coil is, if anything says so.
    pub warm: Option<f32>,
    /// What its chip has been told so far, and when it was asked something that it is to answer.
    told: usize,
    waits: Option<u64>,
    /// So many samples in a row were no good.
    blind: u16,
    /// The board has been told to measure, and since when.
    pub(crate) on: Option<u64>,
    /// When somebody has wanted that last.
    pub(crate) wanted: u64,
    fails: u8,
    /// Samples that have come, or got lost, and how many there are in a message.
    count: u64,
    each: u64,
    heard: u64,
    next: Option<u16>,
    /// So many ticks are said to be between two.
    usual: f64,
    asked: u64,
    /// What it has answered: its clock, and how many there were by then. Then the first of all.
    answers: [(f64, f64); ANSWERS],
    answered: usize,
    first: (f64, f64),
    /// Exactly when one was read.
    exact: Option<f64>,
    /// What it reads at rest is made out from what is taken from this time on.
    rest: Option<f64>,
    sum: (f64, u32),
    /// What that was.
    pub tare: f32,
    /// Which one it was, and what it said.
    samples: Vec<(u64, i32)>,
    /// What it said in the last half of a second, and which of that is the oldest.
    recent: Vec<i32>,
    oldest: usize,
    /// How often it was wrong, and how many may have got lost, all in all and since it began.
    errors: [u32; 2],
    late: u32,
    gathers: Option<Gather>,
    /// It measures both channels in turn.
    both: bool,
    /// The last that the other has said, and whether there is filament.
    hall: [Option<i32>; 3],
    is_there: Option<bool>,
    /// The last that this one has said, and which was the last that jumped.
    last: [f32; 5],
    jumped: Option<u64>,
    /// How what reads it by itself counts the time, if that is so: then [`Self::samples`] has that instead.
    pub pace: Option<Pace>,
}

/// What a board is told so that it stops at the right moment.
pub(crate) struct Stops {
    pub offset: i32,
    pub scale: i32,
    pub bits: u32,
    pub range: [i32; 2],
    pub force: i32,
    /// What it stops for: Klipper's numbers for that.
    pub rule: u32,
    /// What is at rest is made out from the first sample.
    pub anew: bool,
    /// What comes goes through this first.
    pub filter: Filter,
}

impl Cell {
    pub fn new(oids: [u32; 4], is: Is, speed: f32) -> Self {
        Self {
            oids,
            warm: None,
            told: 0,
            waits: None,
            blind: 0,
            on: None,
            wanted: 0,
            fails: 0,
            count: 0,
            each: 1,
            heard: 0,
            next: None,
            usual: f64::from(speed) / f64::from(is.hertz()),
            is,
            asked: 0,
            answers: [(0.0, 0.0); ANSWERS],
            answered: 0,
            first: (0.0, 0.0),
            exact: None,
            rest: None,
            sum: (0.0, 0),
            tare: 0.0,
            samples: Vec::with_capacity(WAIT),
            recent: Vec::new(),
            oldest: 0,
            errors: [0; 2],
            late: 0,
            gathers: None,
            both: false,
            hall: [None; 3],
            is_there: None,
            last: [f32::NAN; 5],
            jumped: None,
            pace: None,
        }
    }

    /// Which input the nozzle's is, and how much stronger an HX717 makes it.
    pub fn gain(&self) -> u32 {
        match &self.is {
            Is::Load(cell) => match cell.chip {
                Chip::Hx(_, _, gain) => gain.into(),
                _ => 0,
            },
            Is::Coil(_) => 0,
        }
    }

    /// What its chip is told before it measures, if that is a load cell's.
    fn steps(&self) -> &[Step] {
        match &self.is {
            Is::Load(cell) => cell.chip.steps(),
            Is::Coil(_) => &[],
        }
    }

    /// Klipper's name for its chip on a board, if that is a load cell's.
    pub fn chip(&self) -> Option<usize> {
        match &self.is {
            Is::Load(cell) => Some(cell.chip.which()),
            Is::Coil(_) => None,
        }
    }

    /// Which of the machine's load cells it is.
    pub fn number(&self) -> Option<u8> {
        match &self.is {
            Is::Load(cell) => Some(cell.which),
            Is::Coil(_) => None,
        }
    }

    /// What it has said of late.
    pub fn weight(&self) -> Option<Weight> {
        self.number()?;
        let len = self.recent.len();
        if len == 0 {
            return None;
        }
        let all = || self.recent.iter().copied();
        let sum: f64 = all().map(f64::from).sum();
        Some(Weight {
            counts: [
                (sum / len as f64) as f32,
                all().min()? as f32,
                all().max()? as f32,
            ],
            rest: self.tare,
            errors: self.errors.map(|count| count.min(65_535) as u16),
            hertz: self.hertz(),
        })
    }

    /// Has it put down what it says from now on.
    pub fn gather(&mut self, count: u32, seconds: f32) {
        self.gathers = Some(Gather {
            count,
            seconds,
            sum: 0.0,
            is: Gathered {
                least: i32::MAX,
                most: i32::MIN,
                ..Gathered::default()
            },
            differ: Vec::new(),
            first: None,
            errors: self.errors,
        });
    }

    /// What that came to, once there is enough of it.
    pub fn gathered(&mut self) -> Option<Gathered> {
        let hertz = self.hertz();
        let every = self.every() / (self.usual * f64::from(hertz));
        let now = self.gathers.as_ref()?;
        let last = now.first? + u64::from(now.is.count.saturating_sub(1));
        let seconds = (last.max(self.count.saturating_sub(1)) - now.first?) as f64 * every;
        if now.is.count < now.count.max(1) || seconds < now.seconds.into() {
            return None;
        }
        let now = self.gathers.take()?;
        let since = |i: usize| self.errors[i] - now.errors[i];
        Some(Gathered {
            average: (now.sum / f64::from(now.is.count)) as f32,
            differ: now.differ.len() as u16,
            errors: [since(0), since(1)],
            hertz: [(1.0 / every) as f32, hertz],
            ..now.is
        })
    }

    /// Puts down what it has said.
    fn keep(&mut self, counts: i32) {
        let room = (self.hertz() / 2.0) as usize;
        if self.recent.len() < room.max(1) {
            self.recent.push(counts);
        } else {
            self.recent[self.oldest] = counts;
            self.oldest = (self.oldest + 1) % self.recent.len();
        }
        let Some(now) = &mut self.gathers else { return };
        now.first.get_or_insert(self.count);
        now.sum += f64::from(counts);
        now.is.count += 1;
        now.is.full += u32::from(!(-FULL..FULL).contains(&counts));
        now.is.least = now.is.least.min(counts);
        now.is.most = now.is.most.max(counts);
        if now.differ.len() < 999
            && let Err(at) = now.differ.binary_search(&counts)
        {
            now.differ.insert(at, counts);
        }
    }

    /// The board has started anew.
    pub fn forget(&mut self) {
        (self.on, self.wanted, self.fails, self.rest) = (None, 0, 0, None);
        (self.told, self.waits) = (0, None);
    }

    /// What the chip of a coil is to be told next. Until it has been told all of it, it cannot
    /// measure.
    pub fn tells(&mut self, now: u64) -> Option<Tells> {
        if let Some(at) = self.waits {
            if now.saturating_sub(at) > ANSWER {
                (self.waits, self.told) = (None, 0);
                self.fails = self.fails.saturating_add(1);
            }
            return None;
        }
        let Is::Coil(coil) = &self.is else {
            let step = self.steps().get(self.told)?.clone();
            let answers = step.hears.is_some();
            match answers {
                true => self.waits = Some(now),
                false => self.told += 1,
            }
            return Some(Tells::Say(step.says, answers));
        };
        if let Some((register, _)) = Eddy::who(self.told) {
            self.waits = Some(now);
            return Some(Tells::Ask(register));
        }
        let set = coil.tells(self.told - 2)?;
        self.told += 1;
        Some(Tells::Set(set))
    }

    /// Its chip has answered.
    pub fn is_told(&mut self, bytes: &[u8]) {
        if self.waits.take().is_none() {
            return;
        }
        if let Some(step) = self.steps().get(self.told) {
            let hears = step.hears.iter().flatten();
            let is_right = bytes.len() >= step.says.len()
                && hears
                    .zip(bytes)
                    .all(|((mask, is), said)| said & mask == *is);
            match is_right {
                true => self.told += 1,
                false => (self.told, self.fails) = (0, self.fails.saturating_add(1)),
            }
            return;
        }
        let (Some((_, is)), [high, low, ..]) = (Eddy::who(self.told), bytes) else {
            return;
        };
        if u16::from_be_bytes([*high, *low]) == is {
            self.told += 1;
        } else {
            (self.told, self.fails) = (0, self.fails.saturating_add(1));
        }
    }

    /// Whether its chip has still to be told something.
    pub(crate) fn is_new(&self) -> bool {
        match &self.is {
            Is::Load(cell) => self.told < cell.chip.steps().len(),
            Is::Coil(coil) => self.told < 2 || coil.tells(self.told - 2).is_some(),
        }
    }

    /// Nobody wants it any more, not even in a moment: what is on its other channel counts now.
    pub fn lets_go(&mut self) {
        self.wanted = 0;
    }

    /// Whether somebody wants it to measure.
    pub fn is_wanted(&self, now: u64) -> bool {
        self.wanted > 0 && now.saturating_sub(self.wanted) < LINGERS
    }

    /// Whether the board is to be told to measure, or to end, and to measure both channels. `None` if it does what it
    /// should. With something on the other channel it always measures, both in turn unless the nozzle feels something.
    pub fn turns(&mut self, now: u64, wanted: bool, is_ready: bool) -> Option<(bool, bool)> {
        if wanted {
            self.wanted = now;
        }
        // One with nothing else to do always says something, for whoever wants to know.
        let always = is_ready && self.chip().is_some() && self.is.second().is_none();
        let alone = self.is_wanted(now) || always;
        let both = self.is.second().is_some() && is_ready && !alone;
        let wants = alone || both;
        if wanted && (self.on.is_none() || self.both) && self.fails == 0 {
            // It has all of the time that it takes to begin.
            self.heard = now;
        }
        if wants == self.on.is_some() && (!wants || both == self.both) || wants && self.is_new() {
            return None;
        }
        self.both = both;
        (self.hall, self.last, self.jumped) = ([None; 3], [f32::NAN; 5], None);
        self.on = wants.then_some(now);
        self.heard = now;
        (self.count, self.next, self.answered, self.exact) = (0, None, 0, None);
        (self.sum, self.blind, self.late) = ((0.0, 0), 0, 0);
        if !wants {
            // Its chip may have been off by the time it is wanted again.
            self.told = 0;
        }
        self.samples.clear();
        Some((wants, both))
    }

    /// Whether it says nothing any more, or only what it never should.
    pub fn is_lost(&self, now: u64) -> bool {
        // A message has twelve or so, and the slow ones take some to begin.
        let patience = 300_000 + (32e6 / self.is.hertz()) as u64;
        self.fails >= FAILS || self.on.is_some() && now.saturating_sub(self.heard) > patience
    }

    /// Whether it is to be asked how many there have been.
    pub fn asks(&mut self, now: u64) -> bool {
        if self.pace.is_some() {
            return false;
        }
        let asks = self.next.is_some() && now.saturating_sub(self.asked) >= ASKS;
        if asks {
            self.asked = now;
        }
        asks
    }

    /// It has read so many by now, in messages and bytes.
    /// Since it began it may have come too late for so many.
    pub fn answers(&mut self, clock: u64, sequence: u16, [buffered, late]: [u32; 2]) {
        self.errors[1] += late.saturating_sub(self.late);
        self.late = late;
        let Some(next) = self.next else { return };
        let ahead = i64::from(sequence.wrapping_sub(next) as i16) * self.each as i64;
        let count = self.count as i64 + ahead + i64::from(buffered) / SAMPLE as i64;
        let answer = (clock as f64, count as f64);
        if self.answered == 0 {
            self.first = answer;
        }
        self.answers[self.answered % ANSWERS] = answer;
        self.answered += 1;
    }

    /// The board says exactly when it has read one.
    pub fn read_at(&mut self, clock: u64) {
        self.exact = Some(clock as f64);
    }

    /// Ticks between two.
    fn every(&self) -> f64 {
        let Some(last) = self.answered.checked_sub(1) else {
            return self.usual;
        };
        let (clock, count) = self.answers[last % ANSWERS];
        let counted = count - self.first.1;
        // It may be off by one.
        match counted > 50.0 {
            true => ((clock - self.first.0) / counted).clamp(0.8 * self.usual, 1.2 * self.usual),
            false => self.usual,
        }
    }

    /// When the first was read, or would have been at this pace, by the board's clock.
    fn begins(&self) -> Option<f64> {
        let known = self.answered.min(ANSWERS);
        if known == 0 {
            return None;
        }
        let every = self.every();
        let all = self.answers[..known].iter();
        // On average the last was read half of the way to the next ago.
        let sum: f64 = all
            .map(|(clock, count)| clock - (count - 0.5) * every)
            .sum();
        let begins = sum / known as f64;
        let Some(exact) = self.exact else {
            return Some(begins);
        };
        let which = libm::round((exact - begins) / every);
        Some(exact - which * every)
    }

    /// Makes out anew how it stands at rest, with what is taken from a moment after `clock` on.
    pub fn rests(&mut self, clock: u64, speed: f64) {
        self.rest = Some(clock as f64 + STILL as f64 * 1e-6 * speed);
        self.sum = (0.0, 0);
    }

    /// When it is to stop, as soon as that is known: how a cell stands at rest, or that a coil
    /// measures. `taps` by how much less fast a coil is to swing in a second, in Hz, as the nozzle
    /// pushes, or zero to stop at a certain height.
    /// `press` is `Heeds::press`.
    pub fn stops(&mut self, taps: f32, press: [f32; 3]) -> Option<Stops> {
        let or = |i: usize, usual: f32| if press[i] > 0.0 { press[i] } else { usual };
        let cell = match &self.is {
            Is::Load(cell) => cell,
            Is::Coil(coil) => {
                self.next?;
                // In thousandths of a hertz.
                let scale = 1000.0 * coil.per_count();
                let bits = 30 - libm::floor(libm::log2(scale.max(1.0))) as u32;
                let taps = f64::from(taps / eddy::HERTZ);
                return Some(match taps > 0.0 {
                    true => Stops {
                        offset: 0,
                        scale: eddy::fixed(scale, bits),
                        bits,
                        range: [0, eddy::MOST],
                        force: (1000.0 * taps + 0.5) as i32,
                        rule: 2,
                        anew: true,
                        filter: eddy::filter(),
                    },
                    false => Stops {
                        offset: 0,
                        scale: 1,
                        bits: 0,
                        range: [0, eddy::MOST],
                        // Never, if it was not found out what is where.
                        force: coil.stops(self.warm).unwrap_or(-1),
                        rule: 1,
                        anew: false,
                        filter: Filter::default(),
                    },
                });
            }
        };
        let wanted = libm::ceilf(or(2, cell.tare) * cell.hertz).max(2.0);
        if (self.sum.1 as f32) < wanted {
            return None;
        }
        let tare = libm::round(self.sum.0 / f64::from(self.sum.1));
        (self.rest, self.sum, self.tare) = (None, (0.0, 0), tare as f32);
        let scale = f64::from(GRAMS / cell.per_gram);
        // As many bits behind the point as fit.
        let bits = (0..31)
            .rev()
            .find(|bits| scale * f64::from(1_u32 << bits) < f64::from(i32::MAX));
        let bits = bits.unwrap_or(0);
        let middle = cell.rest.map_or(tare, f64::from);
        let most = f64::from(or(1, cell.limit) * cell.per_gram);
        let end = |at: f64| at.clamp(-8_388_607.0, 8_388_606.0) as i32;
        Some(Stops {
            offset: -tare as i32,
            scale: libm::round(scale * f64::from(1_u32 << bits)) as i32,
            bits,
            range: [end(middle - most), end(middle + most)],
            force: (or(0, cell.force) * GRAMS) as i32,
            // Whichever way it is pushed.
            rule: 0,
            anew: false,
            filter: cell.filter.clone(),
        })
    }

    /// How often it takes a sample, in seconds.
    pub fn hertz(&self) -> f32 {
        self.is.hertz()
    }

    /// The next sample: when it was taken, by the board's clock, and grams more than at rest; or how
    /// fast a coil swings, in Hz, and how high it is by that.
    pub fn next(&mut self) -> Option<(f64, [f32; 2])> {
        let begins = match self.pace {
            Some(_) => 0.0,
            None => self.begins()?,
        };
        if self.samples.is_empty() {
            return None;
        }
        let (which, counts) = self.samples.remove(0);
        let is = match &self.is {
            Is::Load(cell) => [(counts as f32 - self.tare) / cell.per_gram, 0.0],
            Is::Coil(coil) => {
                let hertz = f64::from(counts) * coil.per_count();
                [hertz as f32, coil.height(hertz, self.warm)]
            }
        };
        let when = match self.pace {
            Some(pace) => pace.when(which as u32)?,
            None => begins + which as f64 * self.every(),
        };
        Some((when, is))
    }

    /// When the last that jumped was taken, by the board's clock, once for each.
    pub fn jumped(&mut self) -> Option<f64> {
        let which = self.jumped.take()?;
        Some(self.begins()? + which as f64 * self.every())
    }

    /// What the other channel says, and whether that means that there is filament: as Prusa's has it, nearer to what
    /// it said with some, and as before while it is about in the middle.
    pub fn hall(&self) -> Option<(i32, Option<bool>)> {
        self.is.second()?;
        Some((self.hall[0]?, self.is_there))
    }

    /// Filament's sensor has said something.
    fn hears_second(&mut self, says: i32) {
        self.hall = [Some(says), self.hall[0], self.hall[1]];
        let [Some(a), Some(b), Some(c)] = self.hall else {
            return;
        };
        let middle = a.max(b).min(a.min(b).max(c));
        let Some([without, with]) = self.is.second().and_then(|second| second.knows) else {
            return;
        };
        if !hs_cnc::HALL_SAYS.contains(&middle) {
            self.is_there = None;
            return;
        }
        let half = (without + with) / 2;
        if self.is_there.is_none() || (middle - half).abs() >= (with - without).abs() / 6 {
            self.is_there = Some((middle > half) == (with > half));
        }
    }

    /// The nozzle was pushed so hard while filament is pushed through it.
    fn pushes(&mut self, counts: i32) {
        self.last.rotate_left(1);
        self.last[4] = counts as f32;
        let most = self.is.second().map_or(0.0, |second| second.jump);
        let jump: f32 = self.last.iter().zip(JUMP).map(|(v, k)| v * k).sum();
        if most != 0.0 && jump * most.signum() > most.abs() {
            self.jumped = Some(self.count);
        }
    }

    /// The same if each says when it was taken.
    fn hears_paced(&mut self, now: u64, sequence: u16, bytes: &[u8], pace: Pace) {
        let (samples, _) = bytes.as_chunks::<8>();
        let missing = sequence.wrapping_sub(self.next.unwrap_or(sequence));
        self.errors[1] += u32::from(missing);
        self.next = Some(sequence.wrapping_add(1));
        self.heard = now;
        for sample in samples {
            let [micros, counts] = [0, 4].map(|at| {
                let four = sample[at..at + 4].try_into().unwrap_or_default();
                u32::from_le_bytes(four)
            });
            let counts = counts as i32;
            if counts.unsigned_abs() > 0x0080_0000 {
                self.errors[0] += 1;
                continue;
            }
            self.keep(counts);
            self.count += 1;
            if let (Some(when), Some(rest)) = (pace.when(micros), self.rest)
                && when > rest
            {
                self.sum = (self.sum.0 + f64::from(counts), self.sum.1 + 1);
            }
            if self.samples.len() == WAIT {
                self.samples.remove(0);
            }
            self.samples.push((micros.into(), counts));
        }
    }

    /// Samples have come from it. Whether its wires went wrong, and it has to begin anew.
    pub fn hear(&mut self, now: u64, sequence: u16, bytes: &[u8]) -> bool {
        // One that is still from before it began anew does not count.
        if self.on.is_none() || self.next.is_none() && sequence > 3 {
            return false;
        }
        if let Some(pace) = self.pace {
            self.hears_paced(now, sequence, bytes, pace);
            return false;
        }
        let (samples, _) = bytes.as_chunks::<SAMPLE>();
        let missing = sequence.wrapping_sub(self.next.unwrap_or(0));
        self.each = samples.len().max(1) as u64;
        self.count += u64::from(missing) * self.each;
        self.next = Some(sequence.wrapping_add(1));
        self.heard = now;
        let begins = self.begins();
        let every = self.every();
        let is_coil = matches!(self.is, Is::Coil(_));
        for sample in samples {
            let mut counts = match is_coil {
                true => i32::from_be_bytes(*sample),
                false => i32::from_le_bytes(*sample),
            };
            if is_coil && !(1..=eddy::MOST).contains(&counts) {
                // One that says nothing counts for when the others were.
                self.count += 1;
                self.blind += 1;
                if self.blind < BLIND {
                    continue;
                }
                self.fails = self.fails.saturating_add(1);
                (self.on, self.next, self.told) = (None, None, 0);
                return true;
            }
            let marks = counts as u32;
            // What has 24 bits is never more than this.
            let is_wrong = match self.both {
                true => marks & NONSENSE != 0,
                false => !is_coil && counts.unsigned_abs() > 0x0080_0000,
            };
            if is_wrong {
                self.errors[0] += 1;
                self.blind += 1;
                // Klipper has only an HX711 begin anew at once.
                if self.chip() != Some(0) && self.blind < SILLY {
                    self.count += 1;
                    continue;
                }
                self.fails = self.fails.saturating_add(1);
                (self.on, self.next, self.told, self.blind) = (None, None, 0, 0);
                return true;
            }
            (self.fails, self.blind) = (0, 0);
            if self.both {
                counts = counts << 8 >> 8;
                match () {
                    () if self.count < SETTLES || marks & STALE != 0 => {}
                    () if marks & OF_SECOND != 0 => self.hears_second(counts),
                    () => {
                        self.keep(counts);
                        self.pushes(counts);
                    }
                }
                self.count += 1;
                continue;
            }
            if self.is.second().is_some() && self.count < SETTLES {
                self.count += 1;
                continue;
            }
            if !is_coil {
                self.keep(counts);
            }
            if let (Some(begins), Some(rest)) = (begins, self.rest)
                && begins + self.count as f64 * every > rest
            {
                self.sum = (self.sum.0 + f64::from(counts), self.sum.1 + 1);
            }
            if self.samples.len() == WAIT {
                self.samples.remove(0);
            }
            self.samples.push((self.count, counts));
            self.count += 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> Cell {
        let pin = |name: &str| wiring::Pin {
            name: name.into(),
            pull: 0,
            inverted: false,
        };
        let is = wiring::Cell {
            which: 0,
            chip: crate::scale::Chip::Hx(pin("P0"), pin("P1"), 1),
            filter: Filter::default(),
            hertz: 320.0,
            per_gram: 50.0,
            force: 75.0,
            limit: 2000.0,
            rest: None,
            tare: 0.02,
            second: None,
        };
        Cell::new([0, 1, 2, 0], Is::Load(is), 64e6)
    }

    #[test]
    fn it_is_known_when_a_sample_was_taken() {
        let mut cell = cell();
        assert_eq!(cell.turns(1, true, true), Some((true, false)));
        // It takes 323.7 a second instead, from a certain moment on.
        let (from, every) = (1.0e6, 64e6 / 323.7);
        let taken = |i: u64| from + i as f64 * every;
        let mut next = 0;
        let mut worst = 0.0_f64;
        cell.rests(0, 64e6);
        for ms in 1..3000_u64 {
            let (now, clock) = (ms * 1000, ms * 64_000);
            // Twelve at a time.
            while taken(next + 11) < clock as f64 {
                let mut bytes = [0; 48];
                for (i, to) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *to = (100_000 + next as i32 + i as i32).to_le_bytes();
                }
                assert!(!cell.hear(now, (next / 12) as u16, &bytes));
                next += 12;
            }
            if cell.asks(now) {
                let count = libm::floor((clock as f64 - from) / every) as u64 + 1;
                let (sequence, rest) = (count / 12, count % 12);
                cell.answers(clock, sequence as u16, [4 * rest as u32, 0]);
            }
            // As the board stops, that is known to the tick.
            if ms == 2000 {
                cell.read_at(taken(640) as u64);
            }
            while let Some((when, [grams, _])) = cell.next() {
                let which = libm::roundf(grams * 50.0 + cell.tare) as u64 - 100_000;
                if (2000..2400).contains(&ms) {
                    worst = worst.max((when - taken(which)).abs() / 64e6);
                }
            }
        }
        assert!(worst < 0.000_3, "{worst}");
        let stops = cell.stops(0.0, [0.0; 3]).unwrap();
        // A push of 75 g there is where it stops, as Klipper's board works that out.
        let grams = |counts: i64| (counts * i64::from(stops.scale)) >> stops.bits;
        assert!(grams(74 * 50) < stops.force.into() && grams(76 * 50) >= stops.force.into());
        assert!((stops.range[1] + stops.offset - 100_000).abs() < 2);
        assert!(cell.stops(0.0, [0.0; 3]).is_none());
    }

    #[test]
    fn what_goes_wrong_is_known() {
        let mut cell = cell();
        assert_eq!(cell.turns(5, true, true), Some((true, false)));
        assert!(!cell.is_lost(300_000) && cell.is_lost(500_000));
        for _ in 0..3 {
            assert!(!cell.is_lost(6));
            // Whatever is from before is passed over.
            assert!(!cell.hear(6, 77, &0x4000_0000_i32.to_le_bytes()));
            assert!(cell.hear(6, 0, &i32::MIN.to_le_bytes()));
            assert_eq!(cell.turns(6, true, true), Some((true, false)));
        }
        assert!(cell.is_lost(6));
    }
    #[test]
    fn the_other_channel_is_the_filaments() {
        let mut cell = cell();
        let Is::Load(load) = &mut cell.is else {
            unreachable!()
        };
        load.second = Some(wiring::Second {
            knows: Some([10_000, 40_000]),
            jump: 700_000.0,
        });
        assert_eq!(cell.turns(1, false, false), None);
        assert_eq!(cell.turns(1, false, true), Some((true, true)));
        assert_eq!(cell.hall(), None);
        let mut sequence = 0;
        let mut says = |cell: &mut Cell, load: [i32; 2], second: i32| {
            for i in 0..39 {
                let raw = match i % 13 {
                    0 => second as u32 | OF_SECOND,
                    // It has not settled, and says anything.
                    1 | 2 => STALE | 0x7f_ffff,
                    _ => load[usize::from(i > 20)] as u32 & 0xff_ffff,
                };
                assert!(!cell.hear(5, sequence, &raw.to_le_bytes()));
                sequence += 1;
            }
        };
        // It is below zero, and does not change. The very first says nothing yet.
        says(&mut cell, [-400_000; 2], 39_000);
        says(&mut cell, [-400_000; 2], 39_000);
        cell.answers(1_000_000, 78, [0, 0]);
        assert_eq!(
            (cell.hall(), cell.jumped()),
            (Some((39_000, Some(true))), None)
        );
        // Not far enough from the middle, then far enough.
        says(&mut cell, [-400_000; 2], 23_000);
        assert_eq!(cell.hall(), Some((23_000, Some(true))));
        says(&mut cell, [-400_000; 2], 12_000);
        assert_eq!(cell.hall(), Some((12_000, Some(false))));
        // It jumps one way, and the other way that does not count.
        says(&mut cell, [600_000, -400_000], 100);
        assert_eq!(cell.hall(), Some((100, None)));
        cell.jumped();
        says(&mut cell, [600_000, -400_000], 100);
        cell.last = [f32::NAN; 5];
        cell.jumped = None;
        says(&mut cell, [-400_000, 600_000], 40_000);
        assert!(cell.jumped().is_some() && cell.jumped().is_none());
        // It feels something, on its own.
        assert_eq!(cell.turns(9, true, true), Some((true, false)));
        assert_eq!(cell.turns(10, false, true), None);
        assert_eq!(cell.turns(9 + LINGERS, false, true), Some((true, true)));
    }
}
