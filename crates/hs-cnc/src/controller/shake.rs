// SPDX-License-Identifier: AGPL-3.0-or-later

//! `SHAPER_CALIBRATE`: the head goes to where it is to be shaken, and is, while something
//! measures that. Then it waits for what the other core makes of it: [`Command::Shaped`].

use super::{Beam, Controller, Refusal, Shake, Shaking, Shaped, State, TICK_MS, Told, Trouble};
use hs_motion::Sweep;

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
    how: Shake,
    axes: [bool; 2],
    axis: usize,
    place: usize,
    step: Step,
    since: u32,
    /// Something was wrong with this one.
    trouble: Option<Trouble>,
}

impl<const N: usize> Controller<N> {
    pub(super) fn shake(&mut self, axes: [bool; 2], how: Shake) {
        self.shaking = Some(Shaky {
            how,
            axes,
            axis: usize::from(!axes[0]),
            place: 0,
            step: Step::Go,
            since: self.now,
            trouble: None,
        });
        self.state = State::Homing;
    }

    /// See [`Status::shakes`](super::Status::shakes).
    pub(super) fn shaken_at(&self) -> Option<(u8, f32)> {
        let shaking = self.shaking?;
        let hertz = self.engine.shakes().map_or(0.0, |(hertz, _)| hertz);
        Some((shaking.axis as u8, hertz))
    }

    /// What is to be measured now, by an accelerometer on one of the machine's boards. It says in
    /// [`Inputs::shakes`](super::Inputs::shakes) whether it is.
    pub fn shakes(&self) -> Option<Shaking> {
        let now = self.shaking?;
        let places = self.profile.more.shakes?.places;
        matches!(now.step, Step::Wait | Step::Shake).then(|| Shaking {
            axis: now.axis as u8,
            is_first: now.place == 0,
            is_last: places.get(now.place + 1).is_none_or(Option::is_none),
            most: now.how.hertz[1],
            smooth: now.how.smooth,
            corner: self.profile.engine.limits.corner_speed,
        })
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
        let waited = self.now.wrapping_sub(now.since) * TICK_MS;
        let next = match now.step {
            Step::Go if is_done => {
                let place = shakes.places.get(now.place).copied().flatten();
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
                let how = &now.how;
                let sweep = Sweep {
                    axis: now.axis,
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
                now.place += 1;
                match shakes.places.get(now.place) {
                    Some(Some(_)) => Step::Go,
                    _ => Step::Find,
                }
            }
            Step::End if waited > BEGINS => return self.end_shaking(Trouble::NoShake),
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

    /// What suits an axis has been found out.
    pub(super) fn shaped(&mut self, axis: u8, shaped: Option<Shaped>) -> Result<(), Refusal> {
        let waits = |now: &Shaky| now.step == Step::Find && now.axis == usize::from(axis);
        let mut now = self.shaking.filter(waits).ok_or(Refusal::Nothing)?;
        let Some(shaped) = shaped else {
            self.end_shaking(Trouble::NoShake);
            return Ok(());
        };
        // It is the machine's from now on, and not only this job's.
        let all = [&mut self.profile.shaping, &mut self.modes.shaping];
        for shaping in all.into_iter().flatten() {
            let shaping = &mut shaping[now.axis];
            (shaping.name, shaping.hertz) = (shaped.name, shaped.hertz);
        }
        self.shape();
        self.tell(Told::Shaped(axis, shaped));
        if now.axis == 0 && now.axes[1] {
            (now.axis, now.place, now.step, now.since) = (1, 0, Step::Go, self.now);
            self.shaking = Some(now);
        } else {
            self.shaking = None;
            self.go_on(true);
        }
        Ok(())
    }
}
