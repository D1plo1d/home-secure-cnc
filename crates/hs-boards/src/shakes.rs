// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2020-2023  Kevin O'Connor <kevin@koconnor.net>
//
// What an ADXL345 is told and what it says is as Klipper's klippy/extras/adxl345.py has it, and
// that of the others as lis2dw.py, lis3dh.py, bmi160.py, mpu9250.py and icm20948.py beside it do
// (https://www.klipper3d.org), rewritten in Rust.

//! An accelerometer on a board, which the board asks by itself, and which says a sample some
//! thousand times a second.

use alloc::vec::Vec;

use crate::words::Say;
use hs_cnc::Taped;

/// Samples that wait here for whoever calls every millisecond: more than come in ten.
const WAIT: usize = 192;
/// It says something at least so often while it measures, in microseconds.
const OFTEN: u64 = 200_000;
/// How long it may take to say who it is, in microseconds.
const ANSWERS: u64 = 300_000;
/// How long the next that it is told waits, in microseconds: some want to be told slowly.
const SLOWLY: u64 = 2000;

/// What comes next for one to begin to measure, or to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// One of its registers is set to that.
    Set(u8, u8),
    /// The same if it is spoken to by four wires.
    Four(u8, u8),
    /// It says who it is, in this register. The board would never end reading some that are not
    /// there.
    Who(u8),
    /// It needs so many milliseconds.
    Wait(u8),
    /// The board asks it from now on, or no more.
    Ask,
}

/// How a sample is put together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Packs {
    /// As Klipper has it for an ADXL345: 13 bits for each direction.
    Tight,
    /// Two bytes for each, the low one first, or the high one.
    Low,
    /// See `Low`.
    High,
    /// Ten bits for each, and that some got lost before it, twice: as the head of an INDX has it.
    Ten,
    /// When it was asked, and how far a motor has turned, or that this is not known.
    Turns,
}

/// What there is to know of a kind.
struct Kind {
    /// How many samples a second it is told to take.
    hertz: f32,
    packs: Packs,
    /// What it can call itself.
    ids: &'static [u8],
    begins: &'static [Next],
    ends: &'static [Next],
}

use Next::{Ask, Four, Set, Wait, Who};

/// In the order of [`hs_cnc::ACCELEROMETERS`].
const KINDS: [Kind; hs_cnc::ACCELEROMETERS.len() + 1] = [
    Kind {
        hertz: 3200.0,
        packs: Packs::Tight,
        ids: &[0xe5],
        begins: &[
            Who(0x00),
            Set(0x2d, 0x00),
            Set(0x31, 0x0b),
            Set(0x38, 0x00),
            Set(0x2c, 0x0f),
            Set(0x38, 0x90),
            Ask,
            Set(0x2d, 0x08),
        ],
        ends: &[Set(0x2d, 0x00), Ask],
    },
    Kind {
        hertz: 1600.0,
        packs: Packs::Low,
        ids: &[0x44],
        begins: &[
            Who(0x0f),
            // Nobody speaks to it by two wires.
            Four(0x21, 0x06),
            Set(0x25, 0x34),
            Set(0x2e, 0xc0),
            Set(0x20, 0x94),
            Ask,
            Set(0x2e, 0xc0),
        ],
        ends: &[Set(0x2e, 0x00), Ask, Set(0x2e, 0x00)],
    },
    Kind {
        hertz: 1344.0,
        packs: Packs::Low,
        ids: &[0x33],
        begins: &[
            Who(0x0f),
            Set(0x20, 0x97),
            Set(0x21, 0x00),
            Set(0x23, 0x38),
            Set(0x24, 0x40),
            Set(0x2e, 0x80),
            Ask,
            Set(0x2e, 0x80),
        ],
        ends: &[Set(0x2e, 0x00), Ask, Set(0x2e, 0x00)],
    },
    Kind {
        hertz: 1600.0,
        packs: Packs::Low,
        ids: &[0xd1],
        begins: &[
            // Something is read, for it to know that there are four wires.
            Four(0xff, 0x00),
            Wait(10),
            Who(0x00),
            Set(0x7e, 0x11),
            Wait(50),
            Set(0x40, 0x2c),
            Set(0x41, 0x0c),
            Set(0x45, 0x00),
            Set(0x47, 0x40),
            Set(0x7e, 0xb0),
            Wait(10),
            Ask,
        ],
        ends: &[Set(0x7e, 0x10), Ask],
    },
    Kind {
        hertz: 4000.0,
        packs: Packs::High,
        ids: &[0x68, 0x69, 0x70, 0x71, 0x73, 0x74, 0x75],
        begins: &[
            Who(0x75),
            Set(0x6b, 0x00),
            Set(0x6c, 0x07),
            Wait(20),
            Set(0x19, 0x00),
            Set(0x1a, 0x01),
            Set(0x1c, 0x10),
            Set(0x1d, 0x08),
            Set(0x23, 0x00),
            Set(0x6a, 0x04),
            Set(0x6a, 0x40),
            Ask,
            Set(0x23, 0x08),
        ],
        ends: &[Set(0x23, 0x00), Ask, Set(0x6b, 0x40), Set(0x6c, 0x3f)],
    },
    Kind {
        hertz: 4500.0,
        packs: Packs::High,
        ids: &[0xea],
        begins: &[
            Set(0x7f, 0x00),
            Who(0x00),
            Set(0x06, 0x01),
            Set(0x07, 0x07),
            Set(0x7f, 0x20),
            Set(0x10, 0x00),
            Set(0x11, 0x00),
            Set(0x14, 0x06),
            Set(0x7f, 0x00),
            Set(0x67, 0x00),
            Set(0x68, 0x1f),
            Set(0x68, 0x00),
            Set(0x03, 0x40),
            Ask,
            Set(0x67, 0x10),
        ],
        ends: &[Set(0x67, 0x00), Ask, Set(0x06, 0x41), Set(0x07, 0x3f)],
    },
    // An AIS2IH, that only the head itself speaks to.
    Kind {
        hertz: 1600.0,
        packs: Packs::Ten,
        ids: &[],
        begins: &[Ask],
        ends: &[Ask],
    },
    // What says how far a motor has turned. How it is to measure it is told before that.
    Kind {
        hertz: 2500.0,
        packs: Packs::Turns,
        ids: &[],
        begins: &[Ask],
        ends: &[Ask],
    },
];

/// Which of those is the one in the head of an INDX.
pub(crate) const IN_HEAD: u8 = KINDS.len() as u8 - 2;
/// And which is no accelerometer.
pub(crate) const TURNS: u8 = KINDS.len() as u8 - 1;

/// Something that is recorded: [`Taped`].
#[derive(Clone, Debug)]
struct Tape {
    /// What has come, and how many got lost after that.
    samples: Vec<Taped>,
    lost: u16,
    /// When the first message came and how many samples there were in it, when the last did, and how many there were
    /// after the first.
    first: Option<(u64, u32)>,
    last: u64,
    count: u32,
}

impl Tape {
    fn put(&mut self, sample: Option<[i16; 3]>) {
        let lost = self.lost;
        let room = self.samples.capacity() - self.samples.len();
        match sample {
            Some(sample) if room > usize::from(lost > 0) => {
                if lost > 0 {
                    self.samples.push(Taped::Skips(lost));
                    self.lost = 0;
                }
                self.samples.push(Taped::Sample(sample));
            }
            _ => self.lost = lost.saturating_add(1),
        }
    }

    /// How many samples there were in a second, and when the first was.
    fn ends(&self, usual: f32) -> Taped {
        let (first, whole) = self.first.unwrap_or_default();
        let time = self.last.saturating_sub(first) as f32 * 1e-6;
        // Of a few nobody can tell.
        let hertz = match self.count > 100 && time > 0.0 {
            true => self.count as f32 / time,
            false => usual,
        };
        let before = (whole as f32 / hertz * 1e6) as u64;
        Taped::Ends(hertz, first.saturating_sub(before))
    }
}

/// One of them.
pub(crate) struct Shakes {
    /// Which of [`hs_cnc::accelerometers`] it is.
    pub which: u8,
    /// Which of [`hs_cnc::ACCELEROMETERS`] it is.
    pub kind: u8,
    /// Whether it is spoken to by two wires.
    pub is_pair: bool,
    /// What asks it, and what it is spoken to by.
    pub oids: [u32; 2],
    pub wanted: bool,
    /// The board has been told.
    pub is_on: bool,
    /// Whether it is about to begin, or to end, what comes next for that, and when.
    does: Option<(bool, usize, u64)>,
    /// Nobody answers. The board would stop if it asked one that is not there by two wires.
    is_gone: bool,
    /// Since when it is asked who it is.
    asked: Option<u64>,
    /// What it has said, or that something of that got lost.
    pub samples: Vec<Option<[i16; 3]>>,
    /// The number that the next message has.
    next: Option<u16>,
    /// When the first and the last came, and how many samples there were since the first.
    times: [u64; 2],
    count: u32,
    /// How often it is asked, in seconds, if that is not for its kind to say.
    every: Option<f32>,
    tape: Option<Tape>,
}

impl Shakes {
    pub fn new([which, kind]: [u8; 2], is_pair: bool, oids: [u32; 2]) -> Self {
        Self {
            which,
            kind,
            is_pair,
            oids,
            wanted: false,
            is_on: false,
            does: None,
            is_gone: false,
            asked: None,
            samples: Vec::with_capacity(WAIT),
            next: None,
            times: [0; 2],
            count: 0,
            every: None,
            tape: None,
        }
    }

    /// The same, asked every so many seconds.
    pub fn every(mut self, seconds: f32) -> Self {
        self.every = Some(seconds);
        self
    }

    /// Whether somebody wants to know what it says.
    pub fn is_wanted(&self) -> bool {
        self.wanted || self.tape.is_some()
    }

    /// Whether what it says is recorded.
    pub fn is_recorded(&self) -> bool {
        self.tape.is_some()
    }

    /// Records what it says, or does no more, and hands on what has come.
    pub fn record(&mut self, on: bool, mut tell: impl FnMut(Taped)) {
        if on && self.tape.is_none() {
            if !self.wanted {
                self.begin();
            }
            self.tape = Some(Tape {
                samples: Vec::with_capacity(WAIT),
                lost: 0,
                first: None,
                last: 0,
                count: 0,
            });
            tell(Taped::Begins);
        }
        let usual = match self.every {
            Some(every) => 1.0 / every,
            None => self.is().hertz,
        };
        let Some(tape) = &mut self.tape else { return };
        tape.samples.drain(..).for_each(&mut tell);
        if !on {
            if tape.lost > 0 {
                tell(Taped::Skips(tape.lost));
            }
            tell(tape.ends(usual));
            self.tape = None;
        }
    }

    /// The board has started anew.
    pub fn forget(&mut self) {
        (self.is_on, self.does, self.asked) = (false, None, None);
        self.begin();
    }

    fn is(&self) -> &'static Kind {
        &KINDS[usize::from(self.kind) % KINDS.len()]
    }

    /// What sets one of a kind up, and has the board ask it.
    pub fn words(kind: u8) -> (Say, Say) {
        match kind {
            0 => (Say::ConfigShakes, Say::Shakes),
            1 | 2 => (Say::ConfigLis, Say::Lis),
            3 => (Say::ConfigBmi, Say::Bmi),
            4 => (Say::ConfigMpu, Say::Mpu),
            IN_HEAD => (Say::ConfigHeadShakes, Say::HeadShakes),
            TURNS => (Say::ConfigAngle, Say::Angle),
            _ => (Say::ConfigIcm, Say::Icm),
        }
    }

    /// See [`Self::words`].
    pub fn asks(&self) -> Say {
        Self::words(self.kind).1
    }

    /// How long the board waits until it asks again, in seconds.
    pub fn rests(&self) -> f32 {
        self.every.unwrap_or(4.0 / self.is().hertz)
    }

    /// Whether there is something to tell it.
    pub fn is_due(&self, now: u64) -> bool {
        match self.does {
            Some((_, _, from)) => now >= from,
            None => self.is_on != self.is_wanted() && !self.is_gone,
        }
    }

    /// There was no answer by its two wires.
    pub fn is_missing(&mut self) {
        if !self.is_on {
            (self.does, self.asked, self.is_gone) = (None, None, true);
        }
    }

    /// It has said who it is.
    pub fn is_called(&mut self, id: Option<u8>) {
        if self.asked.take().is_some() && !id.is_some_and(|id| self.is().ids.contains(&id)) {
            self.is_missing();
        }
    }

    /// What comes next, if it is time for that.
    pub fn next(&mut self, now: u64) -> Option<Next> {
        if let Some(since) = self.asked {
            if now.saturating_sub(since) > ANSWERS {
                self.is_missing();
            }
            return None;
        }
        if !self.is_due(now) {
            return None;
        }
        let (on, at, _) = self.does.unwrap_or((self.is_wanted(), 0, 0));
        let all = if on { self.is().begins } else { self.is().ends };
        let Some(next) = all.get(at) else {
            self.does = None;
            return None;
        };
        let wait = match next {
            Next::Wait(ms) => u64::from(*ms) * 1000,
            _ => SLOWLY,
        };
        self.does = Some((on, at + 1, now + wait));
        match next {
            Next::Ask => self.is_on = on,
            Next::Who(_) => self.asked = Some(now),
            _ => {}
        }
        Some(*next)
    }

    /// Nothing that it has said counts any more.
    pub fn begin(&mut self) {
        self.samples.clear();
        (self.next, self.times, self.count) = (None, [0; 2], 0);
        self.is_gone = false;
    }

    /// Whether it has said something of late.
    pub fn says(&self, now: u64) -> bool {
        self.next.is_some() && now.saturating_sub(self.times[1]) < OFTEN
    }

    /// When the last came.
    pub fn last(&self) -> u64 {
        self.times[1]
    }

    /// How many samples it takes in a second, going by when they came.
    pub fn hertz(&self) -> f32 {
        let time = self.times[1].saturating_sub(self.times[0]).max(1);
        self.count as f32 / (time as f32 * 1e-6)
    }

    fn put(&mut self, sample: Option<[i16; 3]>) {
        if let Some(tape) = &mut self.tape {
            tape.put(sample);
        }
        if !self.wanted {
            return;
        }
        if self.samples.len() + 1 < WAIT {
            self.samples.push(sample);
        } else if self.samples.len() < WAIT {
            self.samples.push(None);
        }
    }

    /// Something has come from it.
    pub fn hear(&mut self, now: u64, sequence: u16, bytes: &[u8]) {
        if !self.is_wanted() || !self.is_on {
            return;
        }
        let packs = self.is().packs;
        let size = match packs {
            Packs::Tight => 5,
            Packs::Ten => 4,
            Packs::Turns => 3,
            Packs::Low | Packs::High => 6,
        };
        let samples = bytes.chunks_exact(size);
        // Whatever is not one was a fault on the wires between them. Those that are always all
        // the same say so if nothing is there at all.
        let is_one = |sample: &[u8]| packs != Packs::Tight || sample[4] & 0x80 == 0;
        let is_same = |byte: u8| packs != Packs::Turns && bytes.iter().all(|is| *is == byte);
        if !samples.clone().any(is_one) || packs != Packs::Tight && (is_same(0) || is_same(255)) {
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
        if let Some(tape) = &mut self.tape {
            let count = samples.len() as u32;
            let lost = u32::from(missing.unwrap_or(0)) * count;
            match tape.first {
                None => tape.first = Some((now, count)),
                Some(_) => tape.count += lost + count,
            }
            tape.last = now;
            // The one that follows is the first of them.
            tape.lost = tape
                .lost
                .saturating_add(lost.saturating_sub(1).min(u16::MAX.into()) as u16);
        }
        if missing.is_some() {
            self.put(None);
        }
        for sample in samples.filter(|sample| is_one(sample)) {
            if packs == Packs::Ten && sample[3] & 0xc0 != 0 {
                self.put(None);
            }
            if packs == Packs::Turns && sample[0] == 0xff {
                self.put(None);
                continue;
            }
            self.put(Some(match (packs, sample) {
                (Packs::Tight, &[x, y, z, xz, yz]) => read(&[x, y, z, xz, yz]),
                (Packs::Ten, &[a, b, c, d]) => {
                    let all = u32::from_le_bytes([a, b, c, d]);
                    // The highest of ten bits is for less than nothing.
                    [0, 10, 20].map(|from| ((all >> from) as i16) << 6 >> 6)
                }
                (Packs::Turns, _) => [i16::from_le_bytes([sample[1], sample[2]]), 0, 0],
                (Packs::Low, _) => {
                    [0, 2, 4].map(|at| i16::from_le_bytes([sample[at], sample[at + 1]]))
                }
                _ => [0, 2, 4].map(|at| i16::from_be_bytes([sample[at], sample[at + 1]])),
            }));
        }
    }
}

/// What it has measured along each of its directions.
fn read(&[x, y, z, xz, yz]: &[u8; 5]) -> [i16; 3] {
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
        let mut shakes = Shakes::new([0, 0], false, [0, 1]);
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

    #[test]
    fn what_most_say_is_two_bytes_each() {
        for (kind, bytes) in [
            (1, i16::to_le_bytes as fn(i16) -> [u8; 2]),
            (4, i16::to_be_bytes),
        ] {
            let mut shakes = Shakes::new([0, kind], true, [0, 1]);
            (shakes.wanted, shakes.is_on) = (true, true);
            let sample = [300, -2, -32768];
            shakes.hear(1, 0, &sample.map(bytes).concat().repeat(8));
            assert_eq!(shakes.samples, [Some(sample); 8]);
            for nothing in [0, 255] {
                shakes.begin();
                shakes.hear(1, 0, &[nothing; 48]);
                assert!(!shakes.says(1));
            }
        }
    }

    #[test]
    fn the_head_of_an_indx_says_ten_bits() {
        let mut shakes = Shakes::new([0, IN_HEAD], false, [0, 1]);
        (shakes.wanted, shakes.is_on) = (true, true);
        let [x, y, z] = [300, -2, -512].map(|it: i32| it as u32 & 0x3ff);
        let one = x | y << 10 | z << 20;
        let bytes = [one, one | 1 << 30, one | 1 << 31].map(u32::to_le_bytes);
        shakes.hear(1, 0, bytes.as_flattened());
        let is = Some([300, -2, -512]);
        assert_eq!(shakes.samples, [is, None, is, None, is]);
    }

    #[test]
    fn it_is_told_one_after_the_other() {
        for kind in 0..KINDS.len() as u8 {
            let mut shakes = Shakes::new([0, kind], true, [0, 1]);
            for wanted in [true, false] {
                shakes.wanted = wanted;
                let mut asks = 0;
                for ms in 0..200 {
                    match shakes.next(ms * 1000) {
                        Some(Next::Ask) => asks += 1,
                        Some(Next::Who(_)) => shakes.is_called(shakes.is().ids.first().copied()),
                        _ => {}
                    }
                }
                assert!(asks == 1 && shakes.is_on == wanted && !shakes.is_due(1 << 40));
            }
            if [IN_HEAD, TURNS].contains(&kind) {
                continue;
            }
            // Another chip, or none, is never asked for samples.
            for who in [Some(0xff), None] {
                shakes.begin();
                shakes.wanted = true;
                for ms in 0..1000 {
                    let next = shakes.next(ms * 1000);
                    assert_ne!(next, Some(Next::Ask));
                    if let (Some(Next::Who(_)), Some(_)) = (next, who) {
                        shakes.is_called(who);
                    }
                }
                assert!(shakes.is_gone && !shakes.is_due(1 << 40));
            }
        }
    }
}
