// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  the authors of github.com/hyiger/coreone-indx-klipper and of the port to the Core One that it is made from
//
// What a board with src/stm32/phase_exec.c of that Klipper is told, and in which order, follows its klippy/extras/phase_exec.py.
// Which coil gets what, and that a driver is brought back into step before it is let go, is as in Prusa-Firmware-Buddy
// (lib/Marlin/Marlin/src/feature/phase_stepping, GPLv3).

//! Phase stepping: the motors of X and Y go by currents that the board works out from where they are to be, and their
//! drivers only pass them on.
//!
//! A driver goes on counting steps meanwhile, but gets none. So before it makes something of steps again it is told the few
//! that bring it to where in a round of its magnets the motor is. Then nothing moves, and nothing is lost: where a motor is
//! stays what the steps so far say, whatever it goes by.

use hs_cnc::{Evens, Pass, Phased, WAVES};
use hs_motion::Fine;

/// Registers of a TMC2130, and the bit that has it pass on currents.
const GCONF: u8 = 0x00;
const HOLDS: u8 = 0x10;
const DIRECT: u8 = 0x2d;
const ROUND: u8 = 0x6a;
const CHOPS: u8 = 0x6c;
const IS_DIRECT: u32 = 1 << 16;
const FINER: u32 = 1 << 28;
/// The most that a coil gets, of 255: Prusa's `CURRENT_AMPLITUDE`.
const AMP: f32 = 248.0;
/// What it counts in: so many are a round, four whole steps.
const UNITS: f32 = 64.0;
/// How often a second one of the two motors gets another current: Prusa's `REFRESH_FREQ`.
const HERTZ: f32 = 40_000.0;
/// Up to this speed both ways of evening out are mixed, in units a second: ten millimetres a second for 0.32 mm in a round,
/// as that Klipper has it.
const BAND: f32 = 2000.0;
/// How long the board waits until a driver has taken what it was told: `cs_slack` there.
const SLACK: u32 = 50;
/// By so many units it may have been off at most when something new came, in thousandths. From half a round on a motor would
/// be a round off for good.
const OFF: u32 = 16_000;
/// How long an answer may take, how often it is asked for again, and how often it is asked how it goes, in microseconds.
const ANSWER: u64 = 100_000;
const TRIES: u8 = 5;
const LOOKS: u64 = 1_000_000;
/// How long after the last move everything rests, and how long the steps take that bring a driver back into step.
const RESTS: u64 = 5_000;
const APART: u32 = 100;

/// One of the motors.
#[derive(Clone, Copy, Debug)]
pub(crate) struct One {
    /// What goes by its currents on the board, the wires to its driver, and its steps.
    pub exec: u32,
    pub spi: u32,
    pub stepper: u32,
    /// Whether the round goes on as the motor goes forwards, which is so if its pin is the other way round.
    pub up: bool,
    /// What its driver has been told in GCONF, IHOLD_IRUN and CHOPCONF, and how many steps make a whole one.
    pub told: [u32; 3],
    pub parts: u32,
    /// Where in a round it was as it began, and how many steps it had made.
    round: u16,
    steps: i64,
    /// Where it was sent last, and whether it rests there.
    last: i64,
    rests: bool,
    /// A piece that has not been said, as the next may go with it: when it begins, and where it is at first, in the middle and
    /// in the end.
    waits: Option<(u64, u64, [i64; 3])>,
}

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Steps are steps.
    Off,
    /// The drivers are told, one thing after the other.
    Begins(u8),
    On,
    /// It is asked how it went.
    Asks(u8),
    /// The drivers get the steps that they need until then.
    Steps(u64),
    /// They are told to go by steps.
    Ends(u8),
}

/// What is to be done next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Next {
    Nothing,
    /// A driver's register is to have that in it.
    Write(u32, u8, u32),
    /// It is to say what is in it.
    Read(u32, u8),
    /// The board begins to go by currents.
    Start,
    /// This one is to say how it goes.
    Ask(u32),
    /// The board does no more, and these motors get so many steps, forwards or backwards, so many microseconds apart.
    Stop([(u32, bool, u16); 2], u32),
    /// A driver does not answer.
    Fails,
}

/// A piece of the way: when it begins and how long it takes, in ticks, where, how fast, and half of how much faster it gets.
pub(crate) type Piece = (u64, u32, [f32; 3]);

pub(crate) struct Phase {
    pub ones: [One; 2],
    step: Step,
    want: Option<Phased>,
    asked: Option<u64>,
    tries: u8,
    looked: u64,
    /// What evens them out, as the board has it: how much and from where on.
    evens: [[[(i16, u16); WAVES]; 2]; 2],
    /// The pass that has begun, from when to when is listened, and whether its wave has been told to change.
    heard: Option<(Pass, [u64; 2])>,
    sweeps: Option<(usize, u8)>,
}

impl One {
    pub fn new([exec, spi, stepper]: [u32; 3], up: bool, told: [u32; 3], parts: u32) -> Self {
        Self {
            exec,
            spi,
            stepper,
            up,
            told,
            parts,
            round: 0,
            steps: 0,
            last: 0,
            rests: true,
            waits: None,
        }
    }

    /// Where in a round it was as it began.
    pub fn round(&self) -> u16 {
        self.round
    }

    /// Its registers while it goes by currents.
    fn direct(&self) -> [u32; 3] {
        let [all, holds, chops] = self.told;
        // It is always the current for holding that counts then.
        let runs = holds >> 8 & 0x1f;
        [all | IS_DIRECT, holds & !0x1f | runs, chops & !FINER]
    }

    /// Where it is, in units as the round goes.
    fn units(&self, fine: i64) -> f32 {
        let steps = fine as f32 / (1 << 24) as f32 * (UNITS / 4.0) / self.parts as f32;
        if self.up { steps } else { -steps }
    }

    fn at(&self, fine: i64) -> f32 {
        self.units(fine - (self.steps << 24))
    }

    /// Where in a round its driver should be after so many steps.
    fn round_after(&self, steps: i64) -> u16 {
        let by = (steps - self.steps) * i64::from(256 / self.parts);
        let by = if self.up { by } else { -by };
        (i64::from(self.round) + by).rem_euclid(1024) as u16
    }

    /// What says a piece, if so many ticks are a second.
    fn piece(&self, [from, to]: [u64; 2], [a, b, c]: [i64; 3], speed: f32) -> Piece {
        let ticks = to.saturating_sub(from).max(1) as u32;
        let time = ticks as f32 / speed;
        let [b, c] = [b - a, c - a].map(|by| self.units(by));
        let v = (4.0 * b - c) / time;
        let half = 2.0 * (c - 2.0 * b) / (time * time);
        (from, ticks, [self.at(a), v, half])
    }
}

/// The currents that hold a motor at this place in a round, as its driver wants to be told.
fn currents(round: u16) -> u32 {
    let angle = f32::from(round) * core::f32::consts::TAU / 1024.0;
    let of = |share: f32| (libm::roundf(AMP * share) as i32 as u32) & 0x1ff;
    of(libm::sinf(angle)) << 16 | of(libm::cosf(angle))
}

impl Phase {
    pub fn new(ones: [One; 2]) -> Self {
        Self {
            ones,
            step: Step::Off,
            want: None,
            asked: None,
            tries: 0,
            looked: 0,
            evens: [[[(0, 0); WAVES]; 2]; 2],
            heard: None,
            sweeps: None,
        }
    }

    /// The board has begun anew, and drivers are told everything again.
    pub fn forget(&mut self) {
        *self = Self::new(self.ones);
    }

    pub fn set(&mut self, want: Option<Phased>) {
        self.want = want;
    }

    /// Whether the motors go by currents. While that changes it is as before.
    pub fn is_on(&self) -> bool {
        !matches!(self.step, Step::Off | Step::Begins(_))
    }

    /// Whether nobody else may speak to the drivers.
    pub fn has_wires(&self) -> bool {
        self.step != Step::Off
    }

    /// Whether what these motors make is to be told to [`Self::goes`].
    pub fn takes(&self) -> bool {
        matches!(self.step, Step::On | Step::Asks(_))
    }

    /// Whether it is about to begin.
    pub fn is_wanted(&self) -> bool {
        self.want.is_some_and(|want| want.on)
    }

    /// What comes next. `rests` is whether the drivers have been told everything else, `still` since when nothing moves, and
    /// `steps` how many the motors have made.
    pub fn next(&mut self, now: u64, rests: bool, still: u64, steps: [i64; 2]) -> Next {
        if let Some(asked) = self.asked {
            if now.saturating_sub(asked) < ANSWER {
                return Next::Nothing;
            }
            self.asked = None;
            self.tries += 1;
            if self.tries >= TRIES {
                return Next::Fails;
            }
        }
        let is_still = now > still + RESTS;
        match self.step {
            Step::Off if self.is_wanted() && rests && is_still => {
                (self.step, self.tries) = (Step::Begins(0), 0);
                self.next(now, rests, still, steps)
            }
            Step::Off => Next::Nothing,
            Step::Begins(k) => {
                let Some(one) = self.ones.get(usize::from(k / 6)) else {
                    for (one, steps) in self.ones.iter_mut().zip(steps) {
                        (one.steps, one.last) = (steps, steps << 24);
                        (one.rests, one.waits) = (true, None);
                    }
                    (self.step, self.looked) = (Step::On, now);
                    self.evens = Default::default();
                    return Next::Start;
                };
                let [all, holds, chops] = one.direct();
                self.asked = Some(now);
                match k % 6 {
                    // Not on its way between two steps.
                    0 => Next::Write(one.spi, CHOPS, chops),
                    1 => Next::Read(one.spi, ROUND),
                    2 => Next::Write(one.spi, HOLDS, holds),
                    3 => Next::Write(one.spi, DIRECT, currents(one.round)),
                    4 => Next::Write(one.spi, GCONF, all),
                    _ => Next::Write(one.spi, CHOPS, one.told[2]),
                }
            }
            Step::On if !self.is_wanted() && is_still => {
                (self.step, self.tries) = (Step::Asks(0), 0);
                self.next(now, rests, still, steps)
            }
            Step::On if now.saturating_sub(self.looked) > LOOKS => {
                (self.step, self.tries) = (Step::Asks(0), 0);
                self.next(now, rests, still, steps)
            }
            Step::On => Next::Nothing,
            Step::Asks(k) => match self.ones.get(usize::from(k)) {
                Some(one) => {
                    self.asked = Some(now);
                    Next::Ask(one.exec)
                }
                None if self.is_wanted() || !is_still => {
                    (self.step, self.looked) = (Step::On, now);
                    Next::Nothing
                }
                None => {
                    let mut most = 0;
                    let all = [0, 1].map(|i| {
                        let one = &self.ones[i];
                        let round = i64::from(4 * one.parts);
                        // The shorter way round.
                        let by = (steps[i] - one.steps + round / 2).rem_euclid(round) - round / 2;
                        most = most.max(by.unsigned_abs());
                        (one.stepper, (by >= 0) != one.up, by.unsigned_abs() as u16)
                    });
                    for (one, steps) in self.ones.iter_mut().zip(steps) {
                        (one.round, one.steps) = (one.round_after(steps), steps);
                    }
                    self.step = Step::Steps(now + most * u64::from(APART));
                    self.heard = None;
                    Next::Stop(all, APART)
                }
            },
            // They are said a little before their time.
            Step::Steps(until) if now > until + ANSWER => {
                (self.step, self.tries) = (Step::Ends(0), 0);
                self.next(now, rests, still, steps)
            }
            Step::Steps(_) => Next::Nothing,
            Step::Ends(k) => {
                let Some(one) = self.ones.get(usize::from(k / 4)) else {
                    self.step = Step::Off;
                    return Next::Nothing;
                };
                self.asked = Some(now);
                match k % 4 {
                    0 => Next::Read(one.spi, ROUND),
                    1 => Next::Write(one.spi, DIRECT, currents(one.round)),
                    2 => Next::Write(one.spi, GCONF, one.told[0]),
                    _ => Next::Write(one.spi, HOLDS, one.told[1]),
                }
            }
        }
    }

    /// A driver has said that. An error if it is not where it should be.
    pub fn hear(&mut self, spi: u32, value: u32) -> Result<(), ()> {
        let k = match self.step {
            Step::Begins(k) => usize::from(k / 6),
            Step::Ends(k) => usize::from(k / 4),
            _ => return Ok(()),
        };
        let Some(one) = self.ones.get_mut(k) else {
            return Ok(());
        };
        if self.asked.is_none() || one.spi != spi {
            return Ok(());
        }
        let [all, holds, chops] = one.direct();
        let goes_on = match self.step {
            Step::Begins(k) => match k % 6 {
                0 => value == chops,
                1 => {
                    one.round = value as u16 & 1023;
                    true
                }
                2 => value == holds,
                3 => value == currents(one.round),
                4 => value == all,
                _ => value == one.told[2],
            },
            Step::Ends(k) => match k % 4 {
                0 => {
                    let off = (value as i32 - i32::from(one.round) + 512).rem_euclid(1024) - 512;
                    // Half of a step at most, unless it has not counted.
                    if off.unsigned_abs() > 128 / one.parts {
                        return Err(());
                    }
                    true
                }
                1 => value == currents(one.round),
                2 => value == one.told[0],
                _ => value == one.told[1],
            },
            _ => false,
        };
        if goes_on {
            (self.asked, self.tries) = (None, 0);
            self.step = match self.step {
                Step::Begins(k) => Step::Begins(k + 1),
                Step::Ends(k) => Step::Ends(k + 1),
                step => step,
            };
        }
        Ok(())
    }

    /// One of them says how it goes: how much it had no room for, and by how much it was off at most as something new came,
    /// after a rest and in between. An error if that is more than a motor puts up with.
    pub fn is(&mut self, exec: u32, lost: u32, off: [u32; 2]) -> Result<(), ()> {
        let Step::Asks(k) = self.step else {
            return Ok(());
        };
        let asked = self.ones.get(usize::from(k)).map(|one| one.exec);
        if self.asked.is_none() || asked != Some(exec) {
            return Ok(());
        }
        if lost > 0 || off.iter().any(|off| *off > OFF) {
            return Err(());
        }
        (self.asked, self.tries, self.step) = (None, 0, Step::Asks(k + 1));
        Ok(())
    }

    /// The motors go there next, in what is between these two moments of the board's clock, which makes so many ticks a
    /// second at best. Says each piece.
    pub fn goes(
        &mut self,
        clocks: [u64; 2],
        speed: f32,
        fine: &Fine,
        say: &mut impl FnMut(u32, Piece),
    ) {
        for (one, [middle, end]) in self.ones.iter_mut().zip(fine) {
            let way = [one.last, *middle, *end];
            one.last = *end;
            let rests = way == [*end; 3];
            if let Some((from, to, before)) = one.waits.take() {
                let begins = clocks[0].abs_diff(to) < 1 << 16;
                if !rests && begins {
                    // Both in one, if that is as good.
                    let whole = [before[0], before[2], way[2]];
                    let (_, ticks, [at, v, half]) = one.piece([from, clocks[1]], whole, speed);
                    let is_so = |share: f32, is: i64| {
                        let time = share * ticks as f32 / speed;
                        let by = (v + half * time) * time;
                        libm::fabsf(by - one.units(is - before[0])) < GOOD
                    };
                    if is_so(0.25, before[1]) && is_so(0.75, way[1]) {
                        say(one.exec, (from, ticks, [at, v, half]));
                        continue;
                    }
                }
                say(one.exec, one.piece([from, to], before, speed));
            }
            if rests {
                // Once: it is to know that it does not go on.
                if !core::mem::replace(&mut one.rests, true) {
                    say(one.exec, one.piece(clocks, way, speed));
                }
                continue;
            }
            one.rests = false;
            one.waits = Some((clocks[0], clocks[1], way));
        }
    }

    /// Whether one of them moves, or is about to.
    pub fn moves(&self) -> bool {
        self.ones.iter().any(|one| !one.rests)
    }

    /// The next thing that evens a motor out and is not as it is to be: of which one, which way the round goes, which wave,
    /// how much, and from where on.
    pub fn evens(&mut self) -> Option<(u32, u8, u8, i16, u16)> {
        let want = self.want.filter(|_| self.takes())?;
        for (i, one) in self.ones.iter().enumerate() {
            let (evens, sweeps) = match want.pass.filter(|(pass, _)| usize::from(pass.motor) == i) {
                Some((pass, _)) => (pass.evens, pass.wave),
                None => (want.evens[i], 0),
            };
            for wave in 0..WAVES {
                if sweeps == wave as u8 + 1 || self.sweeps == Some((i, wave as u8 + 1)) {
                    continue;
                }
                for way in 0..2 {
                    let is = rounded(&evens, way, wave);
                    let told = &mut self.evens[i][way][wave];
                    if *told != is {
                        *told = is;
                        // The board goes by which way the round goes.
                        let up = (way == 0) == one.up;
                        return Some((one.exec, u8::from(!up), wave as u8 + 1, is.0, is.1));
                    }
                }
            }
        }
        None
    }

    /// The motors begin to move at that time, for all that is known. Says which wave of which one is to become another from
    /// when on and for how long, in microseconds, if that is why.
    pub fn sets_off(&mut self, at: u64) -> Option<(u32, Pass, [u64; 2])> {
        let (pass, ramp) = self.want.filter(|_| self.takes())?.pass?;
        if self
            .heard
            .is_some_and(|(before, _)| is_same(&before, &pass))
        {
            return None;
        }
        let from = at + (ramp * 1e6) as u64;
        let times = [from, from + (pass.seconds * 1e6) as u64];
        self.heard = Some((pass, times));
        if pass.wave == 0 {
            return None;
        }
        let i = usize::from(pass.motor & 1);
        self.sweeps = Some((i, pass.wave));
        Some((self.ones[i].exec, pass, times))
    }

    /// The wave of which one is to be as it was, once that is over.
    pub fn ends_sweep(&mut self) -> Option<(u32, u8)> {
        let (i, wave) = self.sweeps?;
        let goes_on = self.want.and_then(|want| want.pass);
        if goes_on.is_some_and(|(pass, _)| self.heard.is_some_and(|(it, _)| is_same(&it, &pass))) {
            return None;
        }
        self.sweeps = None;
        for way in &mut self.evens[i] {
            way[usize::from(wave) - 1] = (0, 0);
        }
        Some((self.ones[i].exec, wave))
    }

    /// From when to when is listened to a pass, if that has begun.
    pub fn listens(&self, pass: &Pass) -> Option<[u64; 2]> {
        let (heard, times) = self.heard?;
        is_same(&heard, pass).then_some(times)
    }
}

/// How far a motor may be off for less to be said, in units: a third of a micrometre with 0.32 mm in a round.
const GOOD: f32 = 1.0 / 16.0;

fn is_same(a: &Pass, b: &Pass) -> bool {
    (a.motor, a.no) == (b.motor, b.no)
}

/// As the board counts it.
fn rounded(evens: &Evens, way: usize, wave: usize) -> (i16, u16) {
    let [much, from] = evens[way][wave];
    match libm::roundf(much) as i16 {
        0 => (0, 0),
        much => (much, (libm::roundf(from) as i32 & 1023) as u16),
    }
}

/// How many ticks are between two currents, for what is told so many a second.
pub(crate) fn every(speed: f32) -> u32 {
    libm::roundf(speed / HERTZ) as u32
}

/// What it is told besides at first: how much a coil gets, how fast it mixes, and how long it waits.
pub(crate) const FIRST: (u32, f32, u32) = (AMP as u32, BAND, SLACK);

/// Which registers have to be known: [`One::told`].
pub(crate) const TOLD: [u8; 3] = [GCONF, HOLDS, CHOPS];
