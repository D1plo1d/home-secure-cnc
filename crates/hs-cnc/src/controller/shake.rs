// SPDX-License-Identifier: AGPL-3.0-or-later

//! `SHAPER_CALIBRATE` and `TEST_RESONANCES`: the head goes to where it is to be shaken, and is, while something
//! measures that. Then it waits for what the other core makes of it: [`Command::Shaped`].

use super::{Beam, Controller, Rang, Refusal, ShakePlan, Shaking, State, Told, Trouble};
use hs_motion::Sweep;
use libm::fabsf;

/// How long it rests before it is shaken, so that nothing rings any more; how long an
/// accelerometer may take to begin or to end; and the other core to find out what suits. In
/// milliseconds.
const RESTS: u32 = 500;
const BEGINS: u32 = 3_000;
const FINDS: u32 = 600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Go to the next place.
    Go,
    /// Rest there.
    Rest,
    /// Wait for the accelerometer.
    Wait,
    /// It is shaken.
    Shake,
    /// It has been. The accelerometer is to end.
    End,
    /// Something is made of it.
    Find,
}

/// Where that is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shaky {
    plan: ShakePlan,
    /// Which way of those, at which place, and by which accelerometer it is measured.
    axis: usize,
    place: usize,
    chip: u8,
    step: Step,
    since: u32,
    /// Something was wrong with this one.
    trouble: Option<Trouble>,
    /// What was found out before it was known here that nothing measures any more.
    early: Option<Option<Rang>>,
}

impl<const N: usize> Controller<N> {
    pub(super) fn shake(&mut self, plan: ShakePlan) {
        self.shaking = Some(Shaky {
            plan,
            axis: 0,
            place: 0,
            chip: self.chip_after(&plan, 0, None).unwrap_or(0),
            step: Step::Go,
            since: self.now,
            trouble: None,
            early: None,
        });
        self.state = State::Homing;
    }

    /// See [`Status::shakes`](super::Status::shakes).
    pub(super) fn shaken_at(&self) -> Option<(u8, f32)> {
        if let Some(motor) = self.evens_out() {
            return Some((motor, 0.0));
        }
        let shaking = self.shaking?;
        let hertz = self.engine.shakes().map_or(0.0, |(hertz, _)| hertz);
        let along = shaking.plan.along[shaking.axis].unwrap_or_default();
        let most = |most: usize, i: usize| match fabsf(along[i]) > fabsf(along[most]) {
            true => i,
            false => most,
        };
        Some(((0..3).fold(0, most) as u8, hertz))
    }

    /// The next accelerometer that measures one of these ways.
    fn chip_after(&self, plan: &ShakePlan, axis: usize, chip: Option<u8>) -> Option<u8> {
        let chips = plan.chips(self.profile.more.shakes.as_ref()?, axis);
        let from = chip.map_or(0, |chip| chip + 1);
        (from..8).find(|chip| chips >> chip & 1 != 0)
    }

    /// Where it is to be shaken.
    fn shaken_place(&self, plan: &ShakePlan, which: usize) -> Option<[f32; 3]> {
        match plan.at {
            Some(at) => (which == 0).then_some(at),
            None => self.profile.more.shakes?.places.get(which).copied()?,
        }
    }

    /// What is to be measured now, by an accelerometer on one of the machine's boards. It says in
    /// [`Inputs::shakes`](super::Inputs::shakes) whether it is.
    pub fn shakes(&self) -> Option<Shaking> {
        let Some(now) = self.shaking else {
            return self.listens_to();
        };
        let plan = &now.plan;
        let along = plan.along[now.axis]?;
        let is_last_chip = self.chip_after(plan, now.axis, Some(now.chip)).is_none();
        let first_chip = self.chip_after(plan, now.axis, None);
        matches!(now.step, Step::Wait | Step::Shake).then(|| Shaking {
            axis: now.axis as u8,
            along,
            chip: now.chip,
            finds: plan.finds,
            is_first: now.place == 0 && first_chip == Some(now.chip),
            is_last: is_last_chip && self.shaken_place(plan, now.place + 1).is_none(),
            most: plan.how.hertz[1],
            smooth: plan.how.smooth,
            corner: self.profile.engine.limits.corner_speed,
            at: match plan.at {
                Some(_) => None,
                None => {
                    let several = self.shaken_place(plan, 1).is_some();
                    self.shaken_place(plan, now.place).filter(|_| several)
                }
            },
            is_named: plan.chips != 0 || self.chip_after(plan, now.axis, first_chip).is_some(),
            pass: None,
        })
    }

    /// Which of [`TAPES`](crate::TAPES) are to be recorded, as bits: for `hs_boards::Boards::tape`.
    pub fn tapes(&self) -> u16 {
        let test = self.shaking.filter(|now| now.plan.records);
        let test = test.and_then(|_| self.shakes()).map(|now| 1 << now.chip);
        self.tapes | test.unwrap_or(0)
    }

    fn end_shaking(&mut self, trouble: Trouble) -> bool {
        self.shaking = None;
        self.go_on(true);
        self.fail(trouble);
        true
    }

    pub(super) fn shake_on(&mut self) -> bool {
        let (Some(mut now), Some(shakes)) = (self.shaking, self.profile.more.shakes) else {
            return self.end_shaking(Trouble::CannotDo);
        };
        let is_done = self.engine.is_done();
        let waited = self.now.wrapping_sub(now.since);
        let next = match now.step {
            Step::Go if is_done => {
                let place = self.shaken_place(&now.plan, now.place);
                let Some(place) = place.filter(|place| self.engine.reaches(*place)) else {
                    return self.end_shaking(Trouble::OutOfBounds);
                };
                let up = self.profile.up();
                let mut over = self.engine.end();
                over[up] = over[up].max(place[up]);
                for to in [over, [place[0], place[1], over[2]], place] {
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
            Step::Rest if waited > RESTS => Step::Wait,
            Step::Wait if self.measured => {
                let how = &now.plan.how;
                let sweep = Sweep {
                    along: now.plan.along[now.axis].unwrap_or_default(),
                    is_shaped: now.plan.is_shaped,
                    hertz: how.hertz,
                    faster: how.faster,
                    accel: how.accel,
                    sway: how.sway,
                };
                if !self.engine.shake(sweep) {
                    return self.end_shaking(Trouble::CannotDo);
                }
                Step::Shake
            }
            Step::Wait if waited > BEGINS => return self.end_shaking(Trouble::NoShake),
            Step::Shake if !is_done => {
                if self.engine.shakes().is_some_and(|(_, is_short)| is_short) {
                    now.trouble = Some(Trouble::OutOfBounds);
                } else if !self.measured && now.trouble.is_none() {
                    now.trouble = Some(Trouble::NoShake);
                    self.engine.stop_shaking();
                }
                Step::Shake
            }
            Step::Shake => match now.trouble {
                Some(trouble) => return self.end_shaking(trouble),
                None => Step::End,
            },
            // What it says next is of another place.
            Step::End if !self.measured => {
                match self.chip_after(&now.plan, now.axis, Some(now.chip)) {
                    Some(chip) => now.chip = chip,
                    None => {
                        now.place += 1;
                        now.chip = self.chip_after(&now.plan, now.axis, None).unwrap_or(0);
                    }
                }
                match self.shaken_place(&now.plan, now.place) {
                    Some(_) => Step::Go,
                    None => Step::Find,
                }
            }
            Step::End if waited > BEGINS => return self.end_shaking(Trouble::NoShake),
            Step::Find if now.early.is_some() => {
                let found = now.early.take().flatten();
                self.shaking = Some(now);
                let _ = self.shaped(now.axis as u8, found);
                return true;
            }
            Step::Find if waited > FINDS => return self.end_shaking(Trouble::NoShake),
            step => step,
        };
        let goes_on = next != now.step;
        if goes_on {
            (now.step, now.since) = (next, self.now);
        }
        self.shaking = Some(now);
        goes_on
    }

    /// What there was to be found out about a way has been.
    pub(super) fn shaped(&mut self, axis: u8, found: Option<Rang>) -> Result<(), Refusal> {
        if self.is_evening() {
            return self.evened(found);
        }
        let waits = |now: &Shaky| {
            matches!(now.step, Step::End | Step::Find) && now.axis == usize::from(axis)
        };
        let mut now = self.shaking.filter(waits).ok_or(Refusal::Nothing)?;
        if now.step == Step::End {
            now.early = Some(found);
            self.shaking = Some(now);
            return Ok(());
        }
        let along = now.plan.along[now.axis].unwrap_or_default();
        match found {
            None => {
                self.end_shaking(Trouble::NoShake);
                return Ok(());
            }
            Some(Rang::Suits(shaped)) => {
                // It is the machine's from now on, and not only this job's.
                let which = (0..3).find(|i| along[*i] != 0.0).unwrap_or(0);
                let all = [&mut self.profile.shaping, &mut self.modes.shaping];
                for shaping in all.into_iter().flatten() {
                    let shaping = &mut shaping[which];
                    (shaping.name, shaping.tells, shaping.hertz) =
                        (shaped.name, None, shaped.hertz);
                }
                self.shapes_carriages(true);
                self.shape();
                self.tell(Told::Shaped(which as u8, shaped));
            }
            Some(Rang::Rings(rings)) => self.tell(Told::Rings(along, rings)),
            Some(Rang::Passed(_)) => {}
        }
        if now.axis == 0 && now.plan.along[1].is_some() {
            now.chip = self.chip_after(&now.plan, 1, None).unwrap_or(0);
            (now.axis, now.place, now.step, now.since) = (1, 0, Step::Go, self.now);
            self.shaking = Some(now);
        } else {
            self.shaking = None;
            self.go_on(true);
        }
        Ok(())
    }
}
