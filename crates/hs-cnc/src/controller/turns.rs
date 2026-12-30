// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2021  Kevin O'Connor <kevin@koconnor.net>
//
// Where an axis is by where its motor stands in a round of its magnets, from Klipper's
// klippy/extras/endstop_phase.py (https://www.klipper3d.org), rewritten in Rust.

//! A switch closes a little earlier or later each time. A motor, though, stands at the same place in a round of its
//! magnets whenever the axis is at the same place, and what drives it says which.

use super::{Homing, MOMENTS, Rounds};
use crate::config::wrong;
use crate::{Config, Controller, Fault, Why, Words, Wrong};

/// What is known of a motor's rounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// How many steps one has.
    pub of: u16,
    /// Whether what drives it says where in one it is. Or else that counts from when it was switched on.
    pub says: bool,
    /// What the axis goes by that: `[endstop_phase stepper_z]`. Or else it is only written down.
    pub own: Option<Goes>,
}

/// See [`Turn::own`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goes {
    /// Where in a round it is when the switch closes. Or else that of the first time counts.
    pub at: Option<u16>,
    /// How many steps further from there the switch may close.
    pub within: u16,
    /// Zero is to be where the motor stands at a whole step.
    pub aligns: bool,
}

impl Goes {
    /// By how much an axis is further than its switch says, in millimetres, if that is at `end` and its motor is at
    /// this step of so many of a round then, each `by` millimetres, and `meant` to be at another. Nothing if that is
    /// too far off.
    pub fn off(&self, meant: u16, [at, of]: [u16; 2], by: f32, end: f32) -> Option<f32> {
        let mut off = 0.0;
        if self.aligns {
            // Where the switch is said to be is another then, so that zero is at a whole step.
            let whole = of / 4;
            let past = f32::from((meant + whole / 2) % whole) - f32::from(whole / 2);
            // As it was written, for what is just between two steps.
            let end = libm::round(f64::from(end) * 1e6) / 1e6;
            let whole = f64::from(whole) * (1.0 / (libm::round(1e3 / f64::from(by)) / 1e3));
            off = ((end / whole + 0.5) as i32 as f64 * whole - end) as f32 + past * by;
        }
        let further = (i32::from(at) - i32::from(meant)).rem_euclid(of.into());
        let (of, within) = (i32::from(of), i32::from(self.within));
        let further = match further {
            _ if further >= of - within => further - of,
            _ if further > within => return None,
            _ => further,
        };
        Some(off + further as f32 * by)
    }
}

/// Where a motor was when its switch closed the last time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turned {
    /// Where in a round, of how many steps.
    pub at: u16,
    /// See [`Self::at`].
    pub of: u16,
    /// The steps that it had made, forwards less backwards.
    pub steps: i32,
    /// Another number each time.
    pub no: u8,
}

/// How far finding that out has got.
#[derive(Clone, Copy, Debug)]
pub(super) struct Turns {
    /// It has been asked where the motors stand, and what has come of that.
    asked: Option<Option<Rounds>>,
    /// Since which of [`Controller::moments`] the axis rests, if it waits for that.
    since: Option<u32>,
    /// What was said the last time.
    was: Option<(u16, u16)>,
    /// Where the first time was: see [`Goes::at`].
    known: [Option<u16>; 3],
    pub last: [Option<Turned>; 3],
}

impl Turns {
    pub const NEW: Self = Self {
        asked: None,
        since: None,
        was: None,
        known: [None; 3],
        last: [None; 3],
    };
}

/// What the settings say of the motors of X, Y and Z, whose names these are and which make so many steps for a
/// millimetre. Nothing if they do not say anything of all that.
pub(crate) fn turns(
    config: &Config<'_>,
    names: &[[u64; 2]; 4],
    steps_per_mm: [f32; 3],
) -> Result<Option<[Option<Turn>; 3]>, Wrong> {
    const S: &str = "endstop_phase";
    fn own(section: &str) -> Option<&str> {
        let (kind, of) = section.split_once(' ')?;
        (kind == S).then(|| of.trim())
    }
    if !config.has(S) && !config.sections().any(|section| own(section).is_some()) {
        return Ok(None);
    }
    let mut out = [None; 3];
    for section in config.sections() {
        let Some((kind, of)) = section.split_once(' ') else {
            continue;
        };
        let mark = Words::mark(of.trim().as_bytes());
        let Some(line) = names[..3].iter().position(|[name, _]| *name == mark) else {
            match own(section) {
                // It is another one's, or there is none of that name.
                Some(_) => return Err(wrong(S, "trigger_phase", Why::Unsupported)),
                None => continue,
            }
        };
        let is_ours = kind.starts_with("tmc") || kind == S;
        if !is_ours {
            continue;
        }
        let parts = config.number_in(of.trim(), "stepper_z", "microsteps", 16.0, 1.0..=256.0)?;
        let turn = out[line].get_or_insert(Turn {
            of: parts as u16 * 4,
            says: false,
            own: None,
        });
        if kind != S {
            turn.says = true;
            continue;
        }
        let at = match config.get(section, "trigger_phase") {
            None => None,
            Some(text) => {
                let both = text.split_once('/');
                let both = both.and_then(|(at, of)| {
                    Some((
                        at.trim().parse::<u32>().ok()?,
                        of.trim().parse::<u32>().ok()?,
                    ))
                });
                let both = both.filter(|(at, of)| at < of && *of <= 65_536);
                let (at, of) = both.ok_or(wrong(S, "trigger_phase", Why::Number))?;
                let at = at as f32 / of as f32 * f32::from(turn.of) + 0.5;
                Some(at as u16 % turn.of)
            }
        };
        let within = match config.get(section, "endstop_accuracy") {
            None => turn.of / 2 - 1,
            Some(_) => {
                let far = config.number_in(section, S, "endstop_accuracy", 0.0, 1e-6..=1e3)?;
                let far = if at.is_some() { far / 2.0 } else { far };
                libm::ceilf(far * steps_per_mm[line]).min(65_535.0) as u16
            }
        };
        if within >= turn.of / 2 {
            return Err(wrong(S, "endstop_accuracy", Why::Number));
        }
        turn.own = Some(Goes {
            at,
            within,
            aligns: config.is_yes(section, "endstop_align_zero"),
        });
    }
    Ok(Some(out))
}

impl<const N: usize> Controller<N> {
    /// What `Inputs::rounds` says.
    pub(super) fn hears_rounds(&mut self, rounds: Option<Rounds>) {
        if let (Some(says @ None), Some(_)) = (&mut self.phases.asked, rounds) {
            *says = rounds;
        }
    }

    /// The switch of this axis has closed there, and it rests. Finds out where in a round its motor was then, and so by
    /// how much the axis is further than it seems. Nothing while that takes some time.
    pub(super) fn turned(&mut self, homing: &Homing, hit: f32) -> Option<Result<f32, Fault>> {
        let axis = homing.axis;
        let line = match self.turns_bed() {
            // The arm has the second.
            true if axis == 0 => 1,
            _ => axis,
        };
        // The other one of two carriages has a motor of its own.
        let is_first = self
            .homes_first(axis)
            .is_none_or(|first| match homing.riders {
                0 => first == 1,
                _ => first == 0,
            });
        let turn = self.profile.more.turns.and_then(|turns| turns[line]);
        let Some(turn) = turn.filter(|_| is_first) else {
            return Some(Ok(0.0));
        };
        let steps_per_mm = self.profile.engine.machine.steppers[line].steps_per_mm;
        let steps = self.engine.steps()[line];
        let (of, now) = match turn.says {
            false => (turn.of, steps.rem_euclid(turn.of.into())),
            true => {
                // The motor has to have got there, and its board to have been asked.
                let arrives = 12 + u32::from(self.far) + (self.delay * 1000.0) as u32;
                let since = *self.phases.since.get_or_insert(self.moments);
                let waited = self.moments.wrapping_sub(since) / MOMENTS;
                let says = match self.phases.asked {
                    // How far behind it is depends on its board. It is there once it says the same twice.
                    Some(Some(says)) if says[line] != self.phases.was => {
                        self.phases.was = says[line];
                        (self.phases.asked, self.phases.since) = (None, None);
                        return None;
                    }
                    None if waited < arrives => return None,
                    None => {
                        self.rounds += 1;
                        self.phases.asked = Some(None);
                        return None;
                    }
                    Some(None) if waited < arrives + 1000 => return None,
                    Some(says) => says,
                };
                (self.phases.asked, self.phases.since) = (None, None);
                self.phases.was = None;
                match says.and_then(|says| says[line]) {
                    Some((is, of)) => (of, is.into()),
                    None => return Some(Err(Fault::Phase(axis))),
                }
            }
        };
        // How far it went on after that.
        let mut at = self.engine.end();
        let is = self.motor_at(line, at);
        at[axis] = hit;
        let past = libm::roundf((is - self.motor_at(line, at)) * steps_per_mm) as i64;
        let at = (now - past).rem_euclid(of.into()) as u16;
        let no = self.phases.last[line].map_or(0, |last| last.no);
        self.phases.last[line] = Some(Turned {
            at,
            of,
            steps: (steps - past) as i32,
            no: no.wrapping_add(1),
        });
        let Some(own) = turn.own else {
            return Some(Ok(0.0));
        };
        let by = 1.0 / steps_per_mm;
        let Some(meant) = own.at.or(self.phases.known[line]) else {
            self.phases.known[line] = Some(at);
            return Some(Ok(0.0));
        };
        let end = self.profile.home[axis].at;
        let Some(off) = own.off(meant, [at, of], by, end) else {
            return Some(Err(Fault::Phase(axis)));
        };
        // Of two motors that move an axis together one alone does half of it.
        let share = match self.apart {
            true => 1.0,
            false => self.profile.engine.machine.kinematics.alone(line)[axis],
        };
        Some(Ok(off * share))
    }

    /// Where that motor is with the head there, in millimetres.
    fn motor_at(&self, line: usize, at: [f32; 3]) -> f32 {
        match self.apart {
            true => at[line],
            false => self.profile.engine.machine.kinematics.motors(at)[line],
        }
    }

    /// Where the motors of X, Y and Z were when their switches closed the last time, if that is known.
    pub fn last_turns(&self) -> [Option<Turned>; 3] {
        self.phases.last
    }
}
