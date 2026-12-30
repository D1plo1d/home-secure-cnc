// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2026  Kevin O'Connor <kevin@koconnor.net>
//
// What a BLTouch is told, in which order, and what it has to say to that are as Klipper's
// klippy/extras/bltouch.py has it (https://www.klipper3d.org), rewritten in Rust.

//! A probe with a pin that comes out and goes in as it is told, by how long pulses are.

/// What it can be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinSays {
    /// Its pin goes in, or comes out.
    In,
    /// See `In`.
    Out,
    /// It says all the time that it is pressed while its pin is in.
    Touch,
    /// Its pin goes in and out, until it is told something else.
    Test,
    /// It forgets that something was wrong.
    Reset,
    /// It says what it has to say with 5 V, or by connecting its wire to ground.
    Volts,
    /// See `Volts`.
    Drain,
    /// It stays with that for good.
    Store,
}

impl PinSays {
    /// All of them, with Klipper's names.
    pub const ALL: [(&'static str, Self); 8] = [
        ("pin_up", Self::In),
        ("pin_down", Self::Out),
        ("touch_mode", Self::Touch),
        ("self_test", Self::Test),
        ("reset", Self::Reset),
        ("set_5V_output_mode", Self::Volts),
        ("set_OD_output_mode", Self::Drain),
        ("output_mode_store", Self::Store),
    ];

    /// How long each pulse is for that, in microseconds. One comes every 20 ms.
    pub fn pulse(self) -> u16 {
        match self {
            Self::In => 1475,
            Self::Out => 650,
            Self::Touch => 1165,
            Self::Test => 1780,
            Self::Reset => 2190,
            Self::Volts => 1988,
            Self::Drain => 2091,
            Self::Store => 1884,
        }
    }
}

/// How such a probe is to be treated: `[bltouch]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinHow {
    /// Whether its pin goes in between two times that the same place is felt.
    pub stows: bool,
    /// Whether it is told to touch as its pin is out.
    pub touches: bool,
    /// With 5 V (`true`), or by connecting its wire to ground, if it is to be told that once.
    pub volts: Option<bool>,
    /// Whether it says that nothing is pressed with its pin in, and that something is if it is told to touch
    /// then: that is how it is known that it is well.
    pub says_in: bool,
    /// See `says_in`.
    pub says_touch: bool,
    /// How long its pin takes, in milliseconds.
    pub takes: u32,
}

impl PinHow {
    /// As Klipper has it.
    pub const USUAL: Self = Self {
        stows: true,
        touches: false,
        volts: None,
        says_in: true,
        says_touch: true,
        takes: 680,
    };
}

/// The least that it is told anything, how long it takes to forget what was wrong, how long it may take to
/// say what it should, and for how long nobody looks again whether it is well, in milliseconds.
const LEAST: u32 = 100;
const FORGETS: u32 = 1000;
const ANSWERS: u32 = 100;
const WELL: u32 = 5 * 60 * 1000;
/// How often.
const TRIES: u8 = 3;

/// Where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// It is told how to say things.
    Mode,
    /// It forgets, as it cannot be seen whether its pin is in.
    Forget,
    /// Its pin goes in.
    In,
    /// Is it?
    IsIn,
    /// It is told to forget what was wrong, for its pin to go in then.
    Again,
    /// Its pin is in, and it knows.
    Rests,
    /// Before its pin comes out: it goes in, it is told to touch, and has to say that.
    Before,
    Touch,
    Touches,
    BeforeAgain,
    /// Its pin comes out.
    Out,
    /// It is told to touch then.
    OutTouch,
    /// It is out.
    Feels,
    /// It is told something once: `BLTOUCH_DEBUG`. After that it is told nothing.
    Told,
    Silent,
}

/// It.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pin {
    how: PinHow,
    /// Where its pin is to be.
    out: bool,
    step: Step,
    since: u32,
    tries: u8,
    /// When it was seen last that it is well.
    well: Option<u32>,
    told: PinSays,
}

/// How it is with what is wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Is {
    /// Not yet.
    Coming,
    /// It is there.
    There,
    /// It does not do what it is told.
    Broken,
}

impl Pin {
    pub fn new(how: PinHow) -> Self {
        let step = match how.volts {
            Some(_) => Step::Mode,
            None => Self::first(&how),
        };
        Self {
            how,
            out: false,
            step,
            since: 0,
            tries: 0,
            well: None,
            told: PinSays::In,
        }
    }

    /// How its pin begins to go in.
    fn first(how: &PinHow) -> Step {
        if how.says_in { Step::In } else { Step::Forget }
    }

    /// What it is told now.
    pub fn says(&self) -> Option<PinSays> {
        Some(match self.step {
            Step::Mode => match self.how.volts {
                Some(true) => PinSays::Volts,
                _ => PinSays::Drain,
            },
            Step::Forget | Step::Again | Step::BeforeAgain => PinSays::Reset,
            Step::In | Step::IsIn | Step::Rests | Step::Before => PinSays::In,
            Step::Touch | Step::Touches | Step::OutTouch => PinSays::Touch,
            // The head moves then, and it remembers what it was told last.
            Step::Feels if self.how.touches => return None,
            Step::Out | Step::Feels => PinSays::Out,
            Step::Told => self.told,
            Step::Silent => return None,
        })
    }

    fn goes(&mut self, now: u32, step: Step) {
        (self.step, self.since) = (step, now);
    }

    /// Its pin goes in, whatever it was at.
    pub fn goes_in(&mut self, now: u32) {
        (self.out, self.tries) = (false, 0);
        self.goes(now, Self::first(&self.how));
    }

    /// Tells it something.
    pub fn tell(&mut self, now: u32, says: PinSays) {
        self.told = says;
        self.goes(now, Step::Told);
    }

    /// Whether it has been told that for long enough.
    pub fn is_told(&self) -> bool {
        self.step == Step::Silent
    }

    /// Has its pin come out or go in. `pressed`: what it says.
    pub fn wants(&mut self, now: u32, out: bool, pressed: bool) -> Is {
        if self.out != out || matches!(self.step, Step::Told | Step::Silent) {
            (self.out, self.tries) = (out, 0);
            let is_well = |well: u32| now.wrapping_sub(well) < WELL;
            let step = match out {
                false => Self::first(&self.how),
                true if !self.how.says_touch || self.well.is_some_and(is_well) => Step::Out,
                true => Step::Before,
            };
            self.goes(now, step);
        }
        self.goes_on(now, pressed)
    }

    /// Goes on with what it is in the middle of.
    pub fn goes_on(&mut self, now: u32, pressed: bool) -> Is {
        let how = self.how;
        let long = now.wrapping_sub(self.since);
        let takes = how.takes.max(LEAST);
        let (after, next) = match self.step {
            Step::Rests | Step::Feels => return Is::There,
            Step::Silent => return Is::Coming,
            Step::Mode => (LEAST, Self::first(&how)),
            Step::Forget => (LEAST, Step::In),
            Step::In if how.says_in => (takes, Step::IsIn),
            Step::In => (takes, Step::Rests),
            Step::IsIn if !pressed => (0, Step::Rests),
            Step::Again => (FORGETS, Step::In),
            Step::Before => (takes, Step::Touch),
            Step::Touch => (LEAST, Step::Touches),
            Step::Touches if pressed => {
                self.well = Some(now);
                (0, Step::Out)
            }
            Step::BeforeAgain => (FORGETS, Step::Before),
            Step::IsIn | Step::Touches if long < ANSWERS => return Is::Coming,
            Step::IsIn | Step::Touches => {
                if self.tries + 1 >= TRIES {
                    return Is::Broken;
                }
                self.tries += 1;
                let is_in = self.step == Step::IsIn;
                (
                    0,
                    if is_in {
                        Step::Again
                    } else {
                        Step::BeforeAgain
                    },
                )
            }
            Step::Out if how.touches => (takes, Step::OutTouch),
            Step::Out => (takes, Step::Feels),
            Step::OutTouch => (LEAST, Step::Feels),
            Step::Told => (takes, Step::Silent),
        };
        if long < after {
            return Is::Coming;
        }
        if matches!(next, Step::Rests | Step::Feels) {
            self.tries = 0;
        }
        self.goes(now, next);
        match next {
            Step::Rests | Step::Feels => Is::There,
            _ => Is::Coming,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long it takes, in milliseconds, with one that says that it is pressed if this has it so.
    fn takes(pin: &mut Pin, from: u32, out: bool, pressed: impl Fn(PinSays) -> bool) -> (u32, Is) {
        for now in (from..).step_by(10) {
            let is = pin.wants(now, out, pressed(pin.says().unwrap_or(PinSays::Touch)));
            if is != Is::Coming {
                return (now - from, is);
            }
        }
        unreachable!()
    }

    #[test]
    fn it_is_seen_whether_it_is_well() {
        let well = |says: PinSays| says == PinSays::Touch;
        let mut pin = Pin::new(PinHow::USUAL);
        let (long, is) = takes(&mut pin, 0, false, well);
        assert!(is == Is::There && (680..720).contains(&long), "{long}");
        // The first time it is looked at whether it says anything.
        let (long, is) = takes(&mut pin, 1000, true, well);
        assert!(is == Is::There && (1460..1560).contains(&long), "{long}");
        takes(&mut pin, 4000, false, well);
        let (long, is) = takes(&mut pin, 5000, true, well);
        assert!(is == Is::There && (680..720).contains(&long), "{long}");
        takes(&mut pin, 6000, false, well);
        let (long, _) = takes(&mut pin, 400_000, true, well);
        assert!(long > 1400, "{long}");
        // Its wire is off, and it hangs.
        let mut pin = Pin::new(PinHow::USUAL);
        takes(&mut pin, 0, false, |_| false);
        assert_eq!(takes(&mut pin, 0, true, |_| false).1, Is::Broken);
        let mut pin = Pin::new(PinHow::USUAL);
        assert_eq!(takes(&mut pin, 0, false, |_| true).1, Is::Broken);
        // One that says neither.
        let how = PinHow {
            says_in: false,
            says_touch: false,
            touches: true,
            volts: Some(true),
            ..PinHow::USUAL
        };
        let mut pin = Pin::new(how);
        assert_eq!(pin.says(), Some(PinSays::Volts));
        assert_eq!(takes(&mut pin, 0, false, |_| true).1, Is::There);
        assert_eq!(takes(&mut pin, 9000, true, |_| false).1, Is::There);
        assert_eq!(pin.says(), None);
    }
}
