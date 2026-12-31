// SPDX-License-Identifier: AGPL-3.0-or-later

//! The head is held up in the middle of a print: it has run into something.
//!
//! The drivers of X and Y feel that, and the board stops both at once. Where they are nobody
//! knows from then on, but how high the head is, is still known. So the nozzle gets off the
//! print as it does after a power cut ([`Controller::put_aside`]), X and Y home up there, the
//! job is read again up to a little before the place where it happened, and it goes on.

use super::{Back, Controller, Fault, Kind, MOMENTS, Place, Returning, State, Trouble};
use crate::EXTRUDERS;

/// What [`Controller::arms`] says while a print runs that is to notice this. No axis has that number.
pub const CRASHES: u8 = 200;
/// The same for what stops for [`Probe::weighs`](crate::Probe) as the bed is felt.
pub const TOUCHES: u8 = 201;
/// The same if that is to stop as soon as the nozzle touches: [`Controller::coil`].
pub const TAPS: u8 = 202;
/// The same for a nozzle that feels for what stands beside it: X and Y stop.
pub const SIDES: u8 = 203;
/// It goes on by itself unless this happens so many times, each soon after the one before:
/// Prusa's.
pub(super) const CRASHES_MOST: u32 = 3;
/// How soon, in milliseconds: Prusa's as well.
const SOON: u32 = 45_000;
/// Every so many milliseconds is written down which line was being made, and for so long.
const NOTES: u32 = 16;
const NOTED: usize = 24;
/// It goes back by so much more than it has to, in seconds: a motor is not felt to be held up
/// before it is.
const MORE: f32 = 0.05;
/// The same for a nozzle that has come off.
const SURE: f32 = 0.3;

/// How often the head was held up in this job, and what was being made of late.
#[derive(Clone, Copy, Debug)]
pub(super) struct Crashes {
    /// How often of late, and in all of the job, and when last.
    pub count: u32,
    pub all: u16,
    last: u32,
    /// It goes on by itself this time.
    pub goes_on: bool,
    marks: [u32; NOTED],
    at: u32,
    /// What the job says of it: `CRASH_DETECTION`.
    pub minds: Minds,
}

/// What is to happen if the head is held up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Minds {
    /// It goes on by itself.
    GoesOn,
    /// Everything stops: it is where nobody could go on from by reading the job again, as in the dock of a nozzle.
    Stops,
    /// Nothing: it stands at the end of an axis.
    Nothing,
}

impl Crashes {
    pub const NONE: Self = Self {
        count: 0,
        all: 0,
        last: 0,
        goes_on: false,
        marks: [0; NOTED],
        at: 0,
        minds: Minds::GoesOn,
    };

    /// It is making this line at the moment.
    pub fn note(&mut self, moments: u32, mark: u32) {
        let at = moments / (NOTES * MOMENTS);
        // Whatever there was no look at was as it is now.
        let missed = at.wrapping_sub(self.at).min(NOTED as u32);
        for k in 0..missed {
            self.marks[(at.wrapping_sub(k) as usize) % NOTED] = mark;
        }
        self.at = at;
    }

    /// What it was making so many seconds ago.
    fn before(&self, seconds: f32) -> u32 {
        let by = (seconds * 1000.0 / NOTES as f32) as u32 + 1;
        self.marks[self.at.wrapping_sub(by.min(NOTED as u32 - 1)) as usize % NOTED]
    }
}

impl<const N: usize> Controller<N> {
    /// Has the drivers feel it while a print runs, and only then.
    pub(super) fn guard(&mut self) {
        let is_on = self.arms == Some(CRASHES);
        // Drivers that are told their currents feel nothing: nor does it go together with Prusa's firmware.
        let wants = self.profile.more.crashes
            && !self.uses_phase()
            && self.state == State::Running
            && self.job
            && self.tool == Kind::Printer
            && self.homed == [true; 3]
            && self.crashes.minds != Minds::Nothing
            && self.seek.is_none();
        if wants && self.arms.is_none() {
            self.arms = Some(CRASHES);
        } else if is_on && !wants && !self.halted {
            self.arms = None;
        }
    }

    /// The head has been held up, so many seconds ago.
    pub(super) fn crashed(&mut self, late: f32) {
        if self.arms != Some(CRASHES) || self.halted || self.state != State::Running {
            return;
        }
        // What is worked out now is only made later.
        let ahead = self.is_ahead() as f32 / 1000.0;
        let ago = late + self.engine.lag() + self.delay + ahead + MORE;
        let at = self.crashes.before(ago);
        let goes_on = at > 0 && self.crashes.minds == Minds::GoesOn;
        let Some(place) = self.place().filter(|_| goes_on) else {
            // Nothing is on the bed yet that would be a pity.
            return self.stop(Fault::Crashed);
        };
        let place = Place {
            at: at.min(place.at),
            ..place
        };
        let soon = self.crashes.all > 0 && self.now.wrapping_sub(self.crashes.last) < SOON;
        self.crashes.count = if soon { self.crashes.count + 1 } else { 1 };
        self.crashes.all = self.crashes.all.saturating_add(1);
        self.crashes.last = self.now;
        self.halted = true;
        self.goes_back(place, false);
    }

    /// Stops in the middle of it all, to go on from there later.
    fn goes_back(&mut self, place: Place, bare: bool) {
        // Those of the others go on for a moment, and so nobody loses count of them.
        self.engine.brake(self.profile.engine.limits.accel);
        self.forget();
        self.returning = Some(Returning {
            place,
            step: Back::Crash,
            parks: true,
            put: None,
            crashed: true,
            bare,
            end: [0.0; 3],
            laid: None,
            fed: 0.0,
            furthest: 0.0,
            said: [0.0; EXTRUDERS],
            riders: self.riders(),
        });
        self.state = State::Returning;
    }

    /// A nozzle that can be changed may come off while it prints. Then the head stops at once, gets out of the way, and a
    /// person has a look: as Prusa's does it, like after a crash.
    pub(super) fn look_for_nozzle(&mut self) {
        let prints = self.state == State::Running && self.job && self.tool == Kind::Printer;
        if self.profile.more.nozzle.is_none() || !prints || self.halted {
            return;
        }
        if self.crashes.minds != Minds::GoesOn {
            // It is just being changed, or stands at the end of an axis.
            self.holds &= self.crashes.minds != Minds::Stops;
            return;
        }
        if !self.is_bare() {
            self.holds = true;
            return;
        }
        if !core::mem::take(&mut self.holds) {
            return;
        }
        // The head takes a moment to be sure of it.
        let at = self.crashes.before(self.engine.lag() + self.delay + SURE);
        let place = self.place().filter(|_| at > 0 && self.homed == [true; 3]);
        if let Some(nozzle) = self.nozzle_of(self.train.extruder.into()) {
            let _ = self.heat(nozzle, 0.0);
        }
        match place {
            Some(place) => {
                let at = at.min(place.at);
                self.goes_back(Place { at, ..place }, true);
            }
            None => self.fail(Trouble::Nozzle),
        }
    }

    /// How high the head is, once nothing moves any more and the motors of X and Y do again what
    /// they are told.
    pub(super) fn is_loose(&mut self) -> Option<f32> {
        if !self.engine.is_done() || self.ahead > 0 {
            return None;
        }
        (self.arms, self.halted) = (None, false);
        if self.armed != Some(None) {
            return None;
        }
        self.unfollow();
        self.homed = [false, false, true];
        Some(self.engine.position()[2])
    }

    /// Goes back to where it was held up, as after a power cut. The job is still the same one.
    pub(super) fn reads_again(&mut self, place: &Place, bare: bool) -> bool {
        let (crashes, jobs, began) = (self.crashes, self.jobs, self.began);
        self.job = false;
        if self.return_to(place).is_err() {
            self.stop(Fault::Crashed);
            return false;
        }
        (self.crashes, self.jobs, self.began) = (crashes, jobs, began);
        if let Some(returning) = &mut self.returning {
            returning.crashed = true;
            returning.bare = bare;
        }
        true
    }

    /// How often the head was held up in this job.
    pub(super) fn crash_count(&self) -> u16 {
        self.crashes.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_known_what_was_made_a_moment_ago() {
        let mut crashes = Crashes::NONE;
        for ms in 0..5000_u32 {
            crashes.note(ms * MOMENTS, ms);
        }
        for ago in [0.0, 0.03, 0.1, 0.25] {
            let before = 4999 - crashes.before(ago);
            let least = (ago * 1000.0) as u32;
            assert!((least..least + 33).contains(&before), "{ago} {before}");
        }
        // Not longer ago than is written down.
        assert!(crashes.before(9.0) > 4999 - 400);
    }
}
