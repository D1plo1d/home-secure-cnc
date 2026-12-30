// SPDX-License-Identifier: AGPL-3.0-or-later

//! `GO_UNTIL`: a motor by itself, or the head along X and Y, goes so far, or until something is felt: that a motor is
//! held up, or that the nozzle is pushed. Unlike with `FORCE_MOVE` it is known afterwards where the head is.
//!
//! What finds out where something is goes by this: the ends of X and Y to a step, and what stands beside the bed.
//! It is to go well past where that is expected: where the head was is made out from how fast it goes as it is heard of.
//! It heeds neither how far the axes reach nor whether they have homed, as that is what somebody wants to know.

use super::{Controller, Feels, Hold, Pace, Seek, Then, Trouble, crash};
use crate::gcode::Words;
use hs_motion::{Beam, Move, Shaper};

/// How long the boards may take to be ready for that, in milliseconds.
const WAITS: u32 = 3000;

/// What ends it before it is as far as it was to go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ends {
    /// The motor of X or Y is held up.
    Held(u8),
    /// The nozzle is pushed, so hard: in grams.
    Pushed(f32),
}

/// See [`self`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Until {
    /// One of the first two motors, or else both.
    pub motor: Option<u8>,
    /// How far X and Y go, in millimetres, how fast, and how fast they get there.
    pub by: [f32; 2],
    pub speed: f32,
    pub accel: f32,
    pub ends: Option<Ends>,
    /// It is wrong if nothing is felt.
    pub must: bool,
    /// How far that has got.
    pub step: Goes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Goes {
    /// The boards are to know what to stop for, since then.
    Begins(Option<u32>),
    /// It moves, from there. The acceleration before that.
    Moves([f32; 3], f32),
    /// The boards are to know that it is over.
    Rests,
}

impl<const N: usize> Controller<N> {
    /// How hard the nozzle may be pushed until it stops, in grams, if it feels for something beside it.
    pub(super) fn pushes(&self) -> Option<f32> {
        match self.until?.ends? {
            Ends::Pushed(grams) => Some(grams),
            Ends::Held(_) => None,
        }
    }

    /// `GO_UNTIL [STEPPER=stepper_x DISTANCE=10] [X=10 Y=0] SPEED=50 [ACCEL=500] [HELD=x] [PUSHED=80] [MUST=1]`.
    pub(super) fn reads_until(&self, words: &Words<'_>) -> Result<Until, Trouble> {
        let number = |key| {
            let value = words.number(key).map_err(|_| Trouble::Unreadable)?;
            Ok(value.map(|value| value as f32))
        };
        words.check().map_err(|_| Trouble::Unreadable)?;
        let plain = !self.is_curved() && self.profile.carriages.is_none() && !self.turns_bed();
        if !plain || self.apart {
            return Err(Trouble::CannotDo);
        }
        let above = |value: Option<f32>| value.filter(|v| *v > 0.0).ok_or(Trouble::CannotDo);
        let mut speed = above(number("SPEED")?)?;
        let accel = match number("ACCEL")? {
            None => self.engine.pace().accel,
            accel => above(accel)?,
        };
        let (mut motor, mut by) = (None, [0.0; 2]);
        if let Some(name) = words.value("STEPPER") {
            let which = self.motor_named(name).filter(|motor| *motor < 2);
            let which = which.ok_or(Trouble::CannotDo)?;
            let far = number("DISTANCE")?.ok_or(Trouble::CannotDo)?;
            // One by itself may move the head along both.
            let [x, y, _] = self.profile.engine.machine.kinematics.alone(which);
            speed *= libm::hypotf(x, y);
            (motor, by) = (Some(which as u8), [x * far, y * far]);
        } else {
            for (by, key) in by.iter_mut().zip(["X", "Y"]) {
                *by = number(key)?.unwrap_or(0.0);
            }
        }
        let is_far = by.iter().all(|by| by.abs() < 1e4) && by != [0.0; 2];
        let held = words.value("HELD").map(|axis| {
            let mut axes = axis.bytes().map(|b| b.to_ascii_lowercase());
            let axis = axes.next().and_then(|axis| axis.checked_sub(b'x'));
            axis.filter(|axis| *axis < 2).ok_or(Trouble::CannotDo)
        });
        let ends = match (held.transpose()?, number("PUSHED")?) {
            (None, None) => None,
            (Some(axis), None) => Some(Ends::Held(axis)),
            (None, grams) => Some(Ends::Pushed(above(grams)?)),
            _ => return Err(Trouble::CannotDo),
        };
        if !is_far || ends.is_some_and(|ends| !self.can_end(ends)) {
            return Err(Trouble::CannotDo);
        }
        Ok(Until {
            motor,
            by,
            speed,
            accel,
            ends,
            must: number("MUST")?.is_some_and(|must| must != 0.0),
            step: Goes::Begins(None),
        })
    }

    /// Goes on with that. The machine rests. Whether there is more to do at once.
    pub(super) fn until_on(&mut self) -> bool {
        let Some(mut now) = self.until else {
            return true;
        };
        if now.ends.is_some() && (!self.engine.is_done() || self.ahead > 0) {
            // What was made before has to be over, or nobody knows when it was felt.
            return false;
        }
        match now.step {
            Goes::Begins(since) => {
                self.arms = now.ends.map(|ends| match ends {
                    Ends::Held(axis) => axis,
                    Ends::Pushed(_) => crash::SIDES,
                });
                let since = since.unwrap_or(self.now);
                if self.stops_itself() && self.armed != Some(self.arms) {
                    now.step = Goes::Begins(Some(since));
                    self.until = Some(now);
                    if self.now.wrapping_sub(since) > WAITS {
                        // Nothing here feels that.
                        self.fail(Trouble::CannotDo);
                    }
                    return false;
                }
                self.unfollow();
                // With X and Y shaped in two ways a motor would go to and fro that is to hold. If the board stops both
                // just then, it is somewhere else for good.
                if self.modes.shaping.is_some() {
                    self.engine.set_shapers(&[Shaper::NONE; 3]);
                }
                let from = self.engine.end();
                if let Some(motor) = now.motor {
                    let motor = usize::from(motor);
                    self.drive_only(motor, 1 << motor);
                }
                // The first of the two that moves says how far it has got.
                let axis = usize::from(now.by[0] == 0.0);
                if let Some(ends) = now.ends {
                    let far = libm::hypotf(now.by[0], now.by[1]);
                    self.seek = Some(Seek {
                        axis,
                        feels: match ends {
                            Ends::Held(axis) => Feels::Held(axis),
                            Ends::Pushed(_) => Feels::Side,
                        },
                        speed: now.speed * now.by[axis] / far,
                        from: from[axis],
                        hit: None,
                    });
                }
                let pace = self.engine.pace();
                now.step = Goes::Moves(from, pace.accel);
                self.until = Some(now);
                self.engine.set_pace(Pace {
                    accel: now.accel,
                    ..pace
                });
                let [x, y, z] = from;
                let pushed = self.engine.push_anywhere(Move {
                    to: [x + now.by[0], y + now.by[1], z],
                    extrude: 0.0,
                    speed: now.speed,
                    beam: Beam::Off,
                    mark: self.engine.mark(),
                });
                self.loose = false;
                self.hold = Some(Hold::Moves(Then::Nothing));
                if pushed.is_err() {
                    self.fail(Trouble::CannotDo);
                }
                self.engine.go();
            }
            Goes::Moves(from, accel) => {
                let hit = self
                    .seek
                    .take()
                    .and_then(|seek| Some((seek.axis, seek.hit?)));
                self.stopped = Some(hit.is_some());
                let mut at = self.engine.end();
                let stood = core::mem::take(&mut self.halted);
                if let Some((axis, hit)) = hit {
                    // A board stops its motors at once. Others take a moment to slow down.
                    let to = if stood {
                        hit
                    } else {
                        self.engine.position()[axis]
                    };
                    let share = (to - from[axis]) / now.by[axis];
                    for i in 0..2 {
                        at[i] = from[i] + share * now.by[i];
                    }
                }
                self.arms = None;
                self.engine.set_position(at);
                self.driven = self.all_together();
                self.shape();
                let pace = self.engine.pace();
                self.engine.set_pace(Pace { accel, ..pace });
                self.bend.moved();
                if hit.is_none() && now.ends.is_some() && now.must {
                    self.until = None;
                    self.fail(Trouble::NoTouch);
                    return true;
                }
                now.step = Goes::Rests;
                self.until = Some(now);
            }
            Goes::Rests => {
                if self.stops_itself() && self.armed != Some(None) {
                    return false;
                }
                self.until = None;
                if now.ends.is_some() {
                    self.follow_as_before();
                }
            }
        }
        true
    }

    /// It has been given up on its way: nobody knows where the head is.
    pub(super) fn forgets_until(&mut self) {
        if let Some(Until {
            step: Goes::Moves(..),
            ..
        }) = self.until.take()
        {
            self.driven = self.all_together();
            (self.homed[0], self.homed[1]) = (false, false);
        }
    }

    /// Whether what stops it is there at all.
    pub(super) fn can_end(&self, ends: Ends) -> bool {
        match ends {
            Ends::Held(axis) => self.profile.home[usize::from(axis)].stalls,
            Ends::Pushed(_) => self.profile.probe.is_some_and(|probe| probe.weighs),
        }
    }

    /// What the last of them came to: whether something was felt.
    pub fn has_stopped(&self) -> Option<bool> {
        self.stopped
    }
}
