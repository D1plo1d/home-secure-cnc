// SPDX-License-Identifier: AGPL-3.0-or-later

//! Phase stepping, and `PHASE_STEPPING_CALIBRATE`: X and Y go by currents while a print runs and nothing speaks against it.
//! That changes only at rest, and nothing moves before the boards say that it has. For what evens a motor out the head goes
//! to and fro along its belt, and waits each time for what the other core makes of that: [`Command::Shaped`].

use super::crash::Minds;
use super::{Beam, Controller, Kind, Rang, Refusal, Shaking, State, Told, Trouble};
use crate::phase::{Evens, Pass, Passed, Phased};
use hs_motion::{Fine, Glide};

/// How long it rests before it goes, how long an accelerometer may take to begin, and the other core to say what comes next,
/// in milliseconds.
const RESTS: u32 = 100;
const BEGINS: u32 = 5_000;
const FINDS: u32 = 60_000;
/// How soon it gets as fast as it is to be, in mm/s², and how long it shakes from that, in seconds: Prusa's
/// `VIBRATION_SETTLE_TIME`.
const ACCEL: f32 = 1000.0;
pub(crate) const SETTLES: f32 = 0.2;

/// How that stands.
#[derive(Clone, Copy, Debug)]
pub(super) struct Phasing {
    /// Whether it is used: as the settings have it, or as somebody has said since, and as a job has said for itself.
    uses: bool,
    pub job: Option<bool>,
    /// What the boards were told last, and what they say. Nothing if none of them can.
    is: bool,
    pub seen: Option<bool>,
    evening: Option<Evening>,
}

/// How far it is with finding out how uneven the motors are.
#[derive(Clone, Copy, Debug)]
struct Evening {
    pass: Pass,
    /// Whether Y's motor comes after that.
    both: bool,
    step: Step,
    since: u32,
    /// What was found out before it rests again.
    early: Option<Option<Rang>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Go,
    Rest,
    /// It goes along.
    Goes,
    /// What was heard is looked at.
    Find,
}

impl Phasing {
    pub fn new(uses: bool) -> Self {
        Self {
            uses,
            job: None,
            is: false,
            seen: None,
            evening: None,
        }
    }
}

impl<const N: usize> Controller<N> {
    /// Whether X and Y go like that when they can.
    pub(super) fn uses_phase(&self) -> bool {
        let now = &self.phasing;
        now.seen.is_some() && now.job.unwrap_or(now.uses)
    }

    fn wants_phase(&self) -> bool {
        let prints = matches!(self.state, State::Running | State::Resuming)
            && self.job
            && self.tool == Kind::Printer
            && self.crashes.minds == Minds::GoesOn;
        let speaks_against = self.seek.is_some()
            || self.arms().is_some()
            || self.until.is_some()
            || self.force.is_some()
            || self.turning.is_some()
            || self.limp & 0b11 != 0
            // Their drivers can be told nothing meanwhile.
            || self.drives.iter().any(Option::is_some);
        (self.uses_phase() && prints || self.phasing.evening.is_some())
            && [self.homed[0], self.homed[1]] == [true; 2]
            && !speaks_against
    }

    /// Has the boards begin with it, or end it, if nothing moves. Whether everything else has to wait for that.
    pub(super) fn waits_for_phase(&mut self) -> bool {
        let Some(seen) = self.phasing.seen else {
            self.phasing.is = false;
            return false;
        };
        if self.engine.is_still() {
            self.phasing.is = self.wants_phase();
        }
        self.phasing.is != seen
    }

    /// Whether the drivers can be told something.
    pub(super) fn hears_drives(&self) -> bool {
        !self.phasing.is && self.phasing.seen != Some(true)
    }

    /// What the boards are to do about it, if there is anything of the kind.
    pub fn phased(&self) -> Option<Phased> {
        let phase = self.profile.more.phase.as_ref()?;
        // Not on its way to where that begins.
        let goes = |now: &Evening| match now.step {
            Step::Rest => self.engine.is_done(),
            step => step == Step::Goes,
        };
        let pass = self.phasing.evening.filter(goes).map(|now| {
            let glide = self.glide(&now.pass);
            (now.pass, glide.ramp() + SETTLES)
        });
        Some(Phased {
            on: self.phasing.is,
            evens: phase.evens,
            pass,
        })
    }

    /// Where the motors of X and Y are in the middle and at the end of what was rendered last, and how many steps each has
    /// made by then.
    pub fn fine(&self) -> (Fine, [i64; 2]) {
        let [x, y, ..] = self.engine.steps();
        (self.engine.fine(), [x, y])
    }

    /// `PHASE_STEPPING`: whether it is used from now on, or in this job.
    pub(super) fn use_phase(&mut self, uses: bool) {
        match self.job {
            true => self.phasing.job = Some(uses),
            false => self.phasing.uses = uses,
        }
    }

    /// Whether it is used, if that is there to be used.
    pub(super) fn phase_is_used(&self) -> Option<bool> {
        self.phasing.seen.map(|_| self.uses_phase())
    }

    fn glide(&self, pass: &Pass) -> Glide {
        let along = self
            .profile
            .engine
            .machine
            .kinematics
            .alone(pass.motor.into());
        // So far does the head go for each millimetre of the belt.
        let long = libm::sqrtf(along.iter().map(|part| part * part).sum());
        let way = if pass.back { -1.0 } else { 1.0 };
        let limits = &self.profile.engine.limits;
        Glide {
            along: along.map(|part| way * part / long),
            speed: pass.speed * long,
            accel: ACCEL.min(limits.accel),
            seconds: pass.seconds + 2.0 * SETTLES,
        }
    }

    pub(super) fn even_out(&mut self, motor: u8, both: bool) {
        let Some(phase) = &self.profile.more.phase else {
            return self.fail(Trouble::CannotDo);
        };
        self.phasing.evening = Some(Evening {
            pass: Pass::first(motor, &phase.tune),
            both,
            step: Step::Go,
            since: self.now,
            early: None,
        });
        self.state = State::Homing;
    }

    pub(super) fn is_evening(&self) -> bool {
        self.phasing.evening.is_some()
    }

    /// Which motor it is found out about how uneven it is.
    pub(super) fn evens_out(&self) -> Option<u8> {
        self.phasing.evening.map(|now| now.pass.motor)
    }

    pub(super) fn end_evening(&mut self) {
        self.phasing.evening = None;
    }

    /// What is to be listened to: see [`Controller::shakes`].
    pub(super) fn listens_to(&self) -> Option<Shaking> {
        let now = self.phasing.evening?;
        let (phase, shakes) = (self.profile.more.phase?, self.profile.more.shakes?);
        Some(Shaking {
            axis: now.pass.motor,
            along: self.glide(&now.pass).along,
            chip: shakes.chips[usize::from(now.pass.motor)]?,
            finds: false,
            is_first: true,
            is_last: true,
            most: 0.0,
            smooth: 0.0,
            corner: 0.0,
            at: None,
            is_named: false,
            pass: Some((now.pass, phase.tune)),
        })
    }

    fn gives_up(&mut self, trouble: Trouble) -> bool {
        self.phasing.evening = None;
        self.go_on(true);
        self.fail(trouble);
        true
    }

    pub(super) fn even_on(&mut self) -> bool {
        let Some(mut now) = self.phasing.evening else {
            return false;
        };
        let (Some(true), Some(shakes)) = (self.phasing.seen, self.profile.more.shakes) else {
            return self.gives_up(Trouble::CannotDo);
        };
        let is_done = self.engine.is_done();
        let waited = self.now.wrapping_sub(now.since);
        let next = match now.step {
            Step::Go if is_done => {
                let glide = self.glide(&now.pass);
                let Some(middle) = shakes.places[0] else {
                    return self.gives_up(Trouble::CannotDo);
                };
                // Its middle is there.
                let half = 0.5 * glide.far();
                let from = core::array::from_fn(|i| middle[i] - half * glide.along[i]);
                let to = core::array::from_fn(|i| middle[i] + half * glide.along[i]);
                if !self.engine.reaches(from) || !self.engine.reaches(to) {
                    return self.gives_up(Trouble::OutOfBounds);
                }
                let up = self.profile.up();
                let mut over = self.engine.end();
                over[up] = over[up].max(from[up]);
                for to in [over, [from[0], from[1], over[2]], from] {
                    if to != self.engine.end() {
                        let _ = self.push(to, 0.0, shakes.speed, Beam::Off);
                    }
                }
                self.engine.go();
                Step::Rest
            }
            Step::Rest if !is_done => {
                now.since = self.now;
                Step::Rest
            }
            Step::Rest if waited > RESTS && self.measured => {
                if !self.engine.glide(self.glide(&now.pass)) {
                    return self.gives_up(Trouble::CannotDo);
                }
                Step::Goes
            }
            Step::Rest if waited > BEGINS => return self.gives_up(Trouble::NoShake),
            Step::Goes if is_done => Step::Find,
            Step::Goes if !self.measured => {
                // It goes on to where it was to go.
                return false;
            }
            Step::Find if now.early.is_some() => {
                let found = now.early.take().flatten();
                self.phasing.evening = Some(now);
                let _ = self.evened(found);
                return true;
            }
            Step::Find if waited > FINDS => return self.gives_up(Trouble::NoShake),
            step => step,
        };
        let goes_on = next != now.step;
        if goes_on {
            (now.step, now.since) = (next, self.now);
        }
        self.phasing.evening = Some(now);
        goes_on
    }

    /// What came of the last way along.
    pub(super) fn evened(&mut self, found: Option<Rang>) -> Result<(), Refusal> {
        let goes = |now: &Evening| matches!(now.step, Step::Goes | Step::Find);
        let mut now = self.phasing.evening.filter(goes).ok_or(Refusal::Nothing)?;
        if now.step == Step::Goes {
            now.early = Some(found);
            self.phasing.evening = Some(now);
            return Ok(());
        }
        let motor = now.pass.motor;
        match found {
            Some(Rang::Passed(Passed::Next(pass))) if pass.motor == motor => {
                (now.pass, now.step, now.since) = (pass, Step::Go, self.now);
                self.phasing.evening = Some(now);
                return Ok(());
            }
            Some(Rang::Passed(Passed::Evens(evens, left))) => {
                self.set_evens(motor, evens);
                self.tell(Told::Evens(motor, evens, left));
            }
            Some(Rang::Passed(Passed::Useless)) => {
                self.gives_up(Trouble::Useless);
                return Ok(());
            }
            _ => {
                self.gives_up(Trouble::NoShake);
                return Ok(());
            }
        }
        match (now.both, &self.profile.more.phase) {
            (true, Some(phase)) => {
                now.pass = Pass::first(1, &phase.tune);
                (now.both, now.step, now.since) = (false, Step::Go, self.now);
                self.phasing.evening = Some(now);
            }
            _ => {
                self.phasing.evening = None;
                self.go_on(true);
            }
        }
        Ok(())
    }

    /// It is so from now on, and not only for this job.
    pub(super) fn set_evens(&mut self, motor: u8, evens: Evens) {
        if let Some(phase) = &mut self.profile.more.phase {
            phase.evens[usize::from(motor & 1)] = evens;
        }
    }
}
