// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019  Kevin O'Connor <kevin@koconnor.net>
//
// How a gantry is put straight is Klipper's, from klippy/extras/z_tilt.py
// (https://www.klipper3d.org), rewritten in Rust.

//! What a machine does that has more than one motor for something: [`crate::Driven`].

use super::{Controller, E, Feels, Hold, Pace, Purpose, Seek, Then, Trouble};
use crate::gcode::Line;
use crate::motor::{LIFTS, Tries, straighten};
use crate::{
    ByCarriage, CARRIAGES, Carriages, Driven, EXTRUDERS, Gantry, MORE_MOTORS, Profile, Role, Rows,
    Value, Words,
};
use hs_motion::{AXES, AxisLimits, Beam, Move};
use libm::fabsf;

/// The first extruder's motor and all of [`Profile::motors`], for what goes by the line of the
/// filament.
const PUSHERS: usize = 1 + MORE_MOTORS;
/// It goes by nobody's filament.
const NOBODY: u8 = u8::MAX;

/// How a motor pushes filament, which a job may change.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pusher {
    /// Steps for each millimetre, less than nothing if it turns the other way for that.
    pub(super) steps: f32,
    /// Pressure advance, and the window to smooth it over.
    pub(super) press: [f32; 2],
    /// The extruder whose filament it goes by.
    follows: u8,
    /// Where a `[manual_stepper]` is, in millimetres.
    at: f32,
}

/// What Klipper calls that: [`Rides`].
pub const RIDES: [&str; 4] = ["INACTIVE", "PRIMARY", "COPY", "MIRROR"];

/// What a carriage of several on an axis does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rides {
    /// It stands.
    Not,
    /// It is the one that the job says where to go.
    First,
    /// It does the same as that.
    Copies,
    /// It does the same the other way round.
    Mirrors,
}

/// Where a carriage is: so far for each millimetre that the axis is, and from there.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rider {
    pub(super) rides: Rides,
    offset: f32,
}

impl Rider {
    const FIRST: Self = Self {
        rides: Rides::First,
        offset: 0.0,
    };

    /// How far it goes for each millimetre of its axis.
    fn goes(&self) -> f32 {
        match self.rides {
            Rides::Not => 0.0,
            Rides::First | Rides::Copies => 1.0,
            Rides::Mirrors => -1.0,
        }
    }

    fn at(&self, axis: f32) -> f32 {
        self.offset + self.goes() * axis
    }
}

/// A motor is to go by other shares of its carriages: which, and so much of each. Whether it does not matter if the head
/// does not get everywhere then.
#[derive(Clone, Copy, Debug)]
pub(super) struct Regear {
    pub(super) motor: u8,
    pub(super) by: ByCarriage<f32>,
    pub(super) unchecked: bool,
}

/// How all are, if an axis has several.
pub(super) type Riders = Option<SavedRiders>;

/// How all were, for `RESTORE_DUAL_CARRIAGE_STATE`: those of [`Carriages::all`].
#[derive(Clone, Copy, Debug)]
pub(super) struct SavedRiders {
    mark: u64,
    rides: ByCarriage<Rides>,
    at: ByCarriage<f32>,
    /// Where X and Y were.
    end: [f32; 2],
}

/// Carriages that are being taken back to where they were, one after the other: these.
#[derive(Clone, Copy, Debug)]
struct Restores {
    to: SavedRiders,
    order: ByCarriage<Option<u8>>,
}

/// All of that, and what a job has changed of it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Train {
    pub(super) pushers: [Pusher; PUSHERS],
    /// The extruder in use.
    pub(super) extruder: u8,
    pub(super) riders: ByCarriage<Rider>,
    saved: [Option<SavedRiders>; 2],
    /// Carriages that are being taken back to where they were.
    restores: Option<Restores>,
    /// A `[manual_stepper]` that moves by the filament's line.
    manual: Option<Manual>,
    /// Those that are axes of G-code, by the lines after the first four.
    axes: [Option<GcodeAxis>; hs_motion::LINES],
}

/// `MANUAL_STEPPER`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Manual {
    motor: u8,
    to: f32,
    speed: f32,
    accel: f32,
    /// Whether it goes until its switch closes, or opens (`false`), and whether it is no matter
    /// if that does not.
    until: Option<(bool, bool)>,
    /// How much filament had gone in when it began, and how the head was to be moved.
    fed: i64,
    accel_before: f32,
    moves: bool,
    /// What one with a line of its own is to do besides: whether it goes at all, whether the rest
    /// waits until it is there, and where it is before that.
    goes: bool,
    waits: bool,
    set: Option<f32>,
    /// Its switch has done what it was to do.
    hit: bool,
}

/// A `[manual_stepper]` that is an axis of G-code: `GCODE_AXIS=A`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GcodeAxis {
    /// Its letter.
    letter: u8,
    motor: u8,
    /// Where the last line said that it goes, and where the last move takes it.
    to: f64,
    sent: f64,
    reach: [f32; 2],
    pub(super) limits: AxisLimits,
}

impl Train {
    /// Pressure advance of every print head, and the window to smooth it over.
    pub(super) fn presses(&self) -> [[f32; 2]; EXTRUDERS] {
        core::array::from_fn(|i| self.pushers[i].press)
    }

    /// What all carriages do, in Klipper's order: a place in [`RIDES`](crate::RIDES) of each.
    pub(super) fn rides(&self, shared: &Carriages) -> ByCarriage<Option<u8>> {
        shared
            .order
            .map(|at| Some(self.riders.get(usize::from(at?))?.rides as u8))
    }

    /// As the settings have it.
    pub(super) fn new(profile: &Profile) -> Self {
        let machine = &profile.engine.machine;
        let press = |at: u8| {
            let feeder = profile.feeders.get(usize::from(at)).copied().flatten();
            let first = [machine.pressure_advance, machine.pressure_smooth];
            feeder.map_or(first, |feeder| feeder.press)
        };
        let mut pushers = [Pusher {
            steps: machine.steppers[E].steps_per_mm,
            press: press(0),
            follows: NOBODY,
            at: 0.0,
        }; PUSHERS];
        pushers[0].follows = 0;
        for (to, motor) in pushers[1..].iter_mut().zip(&profile.motors) {
            let Some(motor) = motor else { continue };
            let follows = match motor.role {
                Role::Extruder(which) => which,
                Role::Helps(Some(which)) => which,
                _ => NOBODY,
            };
            *to = Pusher {
                steps: motor.steps,
                press: press(if follows == NOBODY { 0 } else { follows }),
                follows,
                at: 0.0,
            };
        }
        Self {
            pushers,
            extruder: 0,
            riders: core::array::from_fn(|i| {
                let own = profile.carriages.and_then(|shared| shared.all[i]);
                match own.filter(|_| i > 2) {
                    None => Rider::FIRST,
                    Some(own) => Rider {
                        rides: Rides::Not,
                        offset: own.home.at,
                    },
                }
            }),
            saved: [None; 2],
            restores: None,
            manual: None,
            axes: [None; hs_motion::LINES],
        }
    }
}

/// Putting a gantry straight: one motor after the other joins in, the one with the furthest to
/// go first, until all are where the last one stands.
#[derive(Clone, Copy, Debug)]
pub(super) struct Adjust {
    /// Which motors, and how much less than nothing each has to go up, from the least on.
    order: [(f32, u8); LIFTS],
    count: u8,
    /// How many have joined in.
    joined: u8,
    speed: f32,
    /// How high the head was, as far as anybody knew.
    from: f32,
    /// Whether to feel again how straight it is, and whether a job goes on after it.
    again: Result<Option<Tries>, Trouble>,
    job: bool,
}

impl<const N: usize> Controller<N> {
    /// Which motors go by the pulses from the next [`Self::render`] on. It only changes while
    /// everything rests and every pulse made is out, or has to be waited for: whoever plays the
    /// pulses lets them run out first.
    pub fn driven(&self) -> Driven {
        self.driven
    }

    /// The motors of an axis or the extruder: the first of its line, and the others.
    pub(super) fn motors_of(&self, line: usize) -> impl Iterator<Item = usize> + '_ {
        let more = self.profile.motors.iter().enumerate();
        let more = more
            .filter(move |(_, motor)| motor.is_some_and(|motor| usize::from(motor.line) == line));
        let first = Some(line).filter(|line| *line < AXES);
        first.into_iter().chain(more.map(|(i, _)| i + AXES))
    }

    /// All that go together now, unless some of them are let go of for a moment.
    pub(super) fn all_together(&self) -> Driven {
        let mut all = Driven {
            on: 0,
            turned: self.driven.turned,
        };
        // Where each goes by its share of both, all go.
        let shared = self
            .profile
            .carriages
            .filter(|_| self.profile.rows.is_none());
        for motor in self.profile.motors.iter().enumerate() {
            if let (i, Some(motor)) = motor
                && usize::from(motor.line) > E
            {
                all.on |= 1 << (i + AXES);
            }
        }
        for line in 0..E {
            for motor in self.motors_of(line) {
                let goes = match shared.filter(|c| c.on(line).next().is_some()) {
                    None => true,
                    Some(c) => {
                        let own = c
                            .on(line)
                            .find(|(_, one)| one.motor.map(usize::from) == Some(motor));
                        let rider = self.train.riders[own.map_or(line, |(at, _)| at)];
                        let turned = u16::from(rider.rides == Rides::Mirrors) << motor;
                        all.turned = all.turned & !(1 << motor) | turned;
                        rider.rides != Rides::Not
                    }
                };
                all.on |= u16::from(goes) << motor;
            }
        }
        for (i, pusher) in self.train.pushers.iter().enumerate() {
            if pusher.follows == self.train.extruder {
                all.on |= 1 << (i + E);
            }
        }
        all
    }

    /// The motors of a line, as bits.
    pub(super) fn line_mask(&self, line: usize) -> u16 {
        self.motors_of(line).fold(0, |all, motor| all | 1 << motor)
    }

    /// Has only some of the motors of an axis go.
    pub(super) fn drive_only(&mut self, line: usize, only: u16) {
        self.driven.on = self.driven.on & !self.line_mask(line) | only;
    }

    /// Has all of them go together again. Where an axis is nobody knows if some of its motors
    /// have just been somewhere without the others.
    pub(super) fn join(&mut self) {
        let all = self.all_together();
        // What pushes filament has no place.
        let axes = ((1 << E) - 1) | self.line_mask(0) | self.line_mask(1) | self.line_mask(2);
        if (self.driven.on ^ all.on) & axes == 0 {
            return;
        }
        for line in 0..E {
            if (self.driven.on ^ all.on) & self.line_mask(line) != 0 {
                self.homed[line] = self.profile.known()[line];
            }
        }
        self.driven.on = self.driven.on & !axes | all.on & axes;
        self.adjust = None;
        self.straight = false;
    }

    /// The line that moves an axis, or, if another one of several carriages has it go, that of this one's motor.
    pub(super) fn line_on(&self, axis: usize) -> usize {
        let motor = self.rides_other(axis);
        let motor = motor.and_then(|motor| self.profile.motors[motor]);
        match motor {
            Some(motor) if usize::from(motor.line) > E => motor.line.into(),
            _ => axis,
        }
    }

    /// The motors of an axis that have a switch together, as bits, and which switch that is:
    /// the axis's own (0), or that of one of [`Profile::motors`](crate::Profile). Those that
    /// have none go by the axis's own. Nothing after the last.
    pub(super) fn switched(&self, axis: usize, group: usize) -> Option<(u16, Feels)> {
        // One of several carriages has the axis's own, or one of these.
        let is_whole = |motor: usize| {
            let mut all = self.profile.carriages.iter().flat_map(|all| all.in_order());
            all.any(|(_, one)| one.motor.map(usize::from) == Some(motor))
        };
        let own = |motor: usize| {
            let own = self.profile.motors.get(motor.checked_sub(AXES)?);
            own.copied().flatten()?.switch.filter(|_| !is_whole(motor))
        };
        let line = self.line_on(axis);
        match group {
            0 => {
                let without = self.motors_of(line).filter(|motor| own(*motor).is_none());
                Some((
                    without.fold(0, |all, motor| all | 1 << motor),
                    Feels::Switch,
                ))
            }
            _ => {
                let mut with = self.motors_of(line).filter(|motor| own(*motor).is_some());
                let motor = with.nth(group - 1)?;
                Some((1 << motor, Feels::Own((motor - AXES) as u8)))
            }
        }
    }

    /// Whether some switch of an axis is pressed, or the one of its motor.
    pub(super) fn is_pressed(&self, axis: usize, feels: Feels) -> bool {
        match feels {
            Feels::Own(motor) => self.pressed_too >> motor & 1 != 0,
            Feels::Line => {
                let mut groups = (0..MORE_MOTORS).map_while(|group| self.switched(axis, group));
                groups.any(|(_, feels)| self.is_pressed(axis, feels))
            }
            Feels::Not(motor) => self.pressed_too >> motor & 1 == 0,
            _ => match self.rides_other(axis) {
                Some(motor) => self.pressed_too >> motor & 1 != 0,
                None => self.pressed.get(axis).is_some_and(|pressed| *pressed),
            },
        }
    }

    /// The gantry has been felt everywhere. Puts it straight, whether there is more to do at
    /// once. `off` are the places by the probe.
    pub(super) fn adjust(
        &mut self,
        gantry: &Gantry,
        places: &[[f32; 3]],
        mut tries: Tries,
        job: bool,
    ) -> Result<(), Trouble> {
        let up = straighten(gantry, places)?;
        let mut order = [(0.0, 0); LIFTS];
        let mut count = 0;
        for ((to, motor), up) in order.iter_mut().zip(self.motors_of(2)).zip(up) {
            *to = (-up as f32, motor as u8);
            count += 1;
        }
        order[..count].sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let high = |pick: fn(f32, f32) -> f32, from| places.iter().map(|p| p[2]).fold(from, pick);
        let off = high(f32::max, f32::MIN) - high(f32::min, f32::MAX);
        // Klipper puts it straight first, and complains then.
        let again = tries.again(off);
        let probe = self
            .profile
            .probe
            .map_or(5.0, |probe| probe.samples.lift[1]);
        self.adjust = Some(Adjust {
            order,
            count: count as u8,
            joined: 0,
            speed: probe,
            from: self.engine.end()[2],
            again: again.map(|again| again.then_some(tries)),
            job,
        });
        self.driven.on &= !self.line_mask(2);
        Ok(())
    }

    /// Goes on with that. The machine rests.
    pub(super) fn adjust_on(&mut self) -> bool {
        let Some(mut now) = self.adjust else {
            return false;
        };
        if !self.engine.is_done() {
            return false;
        }
        let joined = usize::from(now.joined);
        let order = &now.order[..usize::from(now.count)];
        let (offset, motor) = order[joined];
        self.driven.on |= 1 << motor;
        now.joined += 1;
        match order.get(joined + 1) {
            Some((next, _)) => {
                let to = self.engine.end()[2] + (next - offset);
                self.move_up(to, now.speed);
                self.adjust = Some(now);
                true
            }
            None => {
                // The last stands where it did.
                let mut at = self.engine.end();
                at[2] = now.from + offset;
                self.engine.set_position(at);
                self.bend.moved();
                self.adjust = None;
                self.adjusted(now);
                true
            }
        }
    }

    /// The motor that has this name.
    pub(super) fn motor_named(&self, name: Value<'_>) -> Option<usize> {
        let mut firsts = self.profile.firsts.iter();
        let first = firsts.position(|marks| marks.contains(&name.mark()));
        first.or_else(|| {
            let more = self.profile.motors.iter().flatten();
            let at = more
                .map(|motor| motor.marks)
                .position(|marks| marks.contains(&name.mark()));
            at.map(|at| at + AXES)
        })
    }

    /// Which line a motor goes by.
    pub(super) fn line_of(&self, motor: usize) -> usize {
        let more = motor.checked_sub(AXES);
        let more = more.and_then(|more| self.profile.motors.get(more).copied().flatten());
        more.map_or(motor.min(E), |motor| motor.line.into())
    }

    /// See [`Self::adjust_on`].
    fn adjusted(&mut self, now: Adjust) {
        self.straight = now.again == Ok(None);
        if let Ok(Some(tries)) = now.again {
            let how = self.how_felt;
            self.feel(Purpose::Gantry(tries), how, now.job);
            return;
        }
        self.follow_as_before();
        self.go_on(now.job);
        if let Err(trouble) = now.again {
            self.fail(trouble);
        }
    }

    // ---- Print heads ----

    /// The heater of the print head in use.
    pub(super) fn nozzle(&self) -> usize {
        let feeder = self.profile.feeders[usize::from(self.train.extruder)];
        feeder.map_or(super::NOZZLE, |feeder| feeder.heater.into())
    }

    /// The heater of a print head by its number.
    pub(super) fn nozzle_of(&self, extruder: usize) -> Option<usize> {
        self.head(extruder).map(|(heater, _)| heater)
    }

    /// The same, and how cold it may be at most to push filament, °C.
    pub(super) fn head(&self, extruder: usize) -> Option<(usize, f32)> {
        match self.profile.feeders.get(extruder)? {
            Some(feeder) => Some((feeder.heater.into(), feeder.coldest)),
            // The first is always there.
            None => (extruder == 0).then_some((super::NOZZLE, self.profile.coldest)),
        }
    }

    /// Which extruder goes by this name.
    pub(super) fn extruder_named(name: Value<'_>) -> Option<u8> {
        const NAMES: [&str; EXTRUDERS] = ["extruder", "extruder1", "extruder2", "extruder3"];
        NAMES
            .iter()
            .position(|known| name.is(known))
            .map(|i| i as u8)
    }

    /// Which motor that pushes filament goes by this name: the one in use without one.
    pub(super) fn pusher_named(&self, name: Option<Value<'_>>) -> Result<usize, Trouble> {
        let Some(name) = name else {
            let feeder = self.profile.feeders[usize::from(self.train.extruder)];
            // The first is always there.
            let first = (self.train.extruder == 0).then_some(E as u8);
            let motor = feeder.map_or(first, |feeder| feeder.motor);
            return motor.map(|m| usize::from(m) - E).ok_or(Trouble::CannotDo);
        };
        if name.is("extruder") {
            return Ok(0);
        }
        let mut more = self.profile.motors.iter();
        let at = more.position(|motor| {
            motor.is_some_and(|motor| {
                matches!(motor.role, Role::Extruder(_) | Role::Helps(_))
                    && motor.marks[1] == name.mark()
            })
        });
        at.map(|at| at + 1).ok_or(Trouble::CannotDo)
    }

    /// Has the line of the filament be as the motors that go by it need, which has to be the
    /// same for all of them. The machine rests.
    pub(super) fn gear(&mut self) -> Result<(), Trouble> {
        let mut steps = None;
        for pusher in &self.train.pushers {
            if pusher.follows != self.train.extruder {
                continue;
            }
            match steps {
                None => steps = Some(fabsf(pusher.steps)),
                Some(steps) if fabsf(fabsf(pusher.steps) / steps - 1.0) > 1e-5 => {
                    return Err(Trouble::CannotDo);
                }
                Some(_) => {}
            }
        }
        self.driven = self.all_together();
        let goes = self.driven.on >> E;
        let mut turned = 0;
        for (i, pusher) in self.train.pushers.iter().enumerate() {
            turned |= u16::from(pusher.steps < 0.0) << i;
        }
        // One by itself is told to turn the other way round.
        let alone = goes.is_power_of_two();
        self.driven.turned &= (1 << E) - 1;
        if !alone {
            self.driven.turned |= turned << E;
        }
        if let Some(steps) = steps {
            self.engine.set_filament(steps, alone && turned & goes != 0);
        }
        Ok(())
    }

    /// `ACTIVATE_EXTRUDER`: filament is that of this print head from now on. The machine rests.
    pub(super) fn activate(&mut self, extruder: u8) -> Result<(), Trouble> {
        if extruder == self.train.extruder {
            return Ok(());
        }
        let feeder = self.profile.feeders.get(usize::from(extruder));
        let feeder = feeder.copied().flatten().ok_or(Trouble::CannotDo)?;
        let before = core::mem::replace(&mut self.train.extruder, extruder);
        if let Err(trouble) = self.gear() {
            self.train.extruder = before;
            let _ = self.gear();
            return Err(trouble);
        }
        let limits = &mut self.profile.engine.limits;
        limits.axis_speed[E] = feeder.speed;
        limits.axis_accel[E] = feeder.accel;
        limits.feed = feeder.feed;
        limits.extruder_jump = feeder.jump;
        self.profile.coldest = feeder.coldest;
        self.engine.set_limits(&self.profile.engine.limits);
        self.press_again();
        // As far as the job goes, none of it has gone in yet.
        (self.modes.flow, self.modes.e) = (1.0, 0.0);
        Ok(())
    }

    /// Has pressure advance be that of the motor in use.
    pub(super) fn press_again(&mut self) {
        let pushers = &self.train.pushers;
        let own = self.pusher_named(None).ok();
        let own = own.filter(|at| pushers[*at].follows == self.train.extruder);
        let any = || {
            pushers
                .iter()
                .position(|p| p.follows == self.train.extruder)
        };
        if let Some(at) = own.or_else(any) {
            let [advance, smooth] = pushers[at].press;
            self.modes.smooth = smooth;
            self.press(advance, smooth);
        }
    }

    /// `SYNC_EXTRUDER_MOTION`: a motor goes by the filament of another print head, or of none.
    pub(super) fn sync(&mut self, pusher: usize, follows: Option<u8>) -> Result<(), Trouble> {
        let before = self.train.pushers[pusher].follows;
        self.train.pushers[pusher].follows = follows.unwrap_or(NOBODY);
        if let Err(trouble) = self.gear() {
            self.train.pushers[pusher].follows = before;
            let _ = self.gear();
            return Err(trouble);
        }
        self.press_again();
        Ok(())
    }

    /// Everything is as the settings have it: what a job has changed was for that job. The
    /// machine rests.
    pub(super) fn first_again(&mut self) {
        self.drop_axes();
        let riders = self.train.riders;
        let places = self.train.pushers.map(|pusher| pusher.at);
        let _ = self.activate(0);
        self.train = Train {
            riders,
            ..Train::new(&self.profile)
        };
        for (pusher, at) in self.train.pushers.iter_mut().zip(places) {
            pusher.at = at;
        }
        if let Some((rows, turned)) = self.geared.take() {
            self.profile.rows = Some(rows);
            self.driven.turned = turned;
        }
        self.ride_first();
        let _ = self.gear();
        self.press_again();
    }

    // ---- Several carriages on an axis ----

    /// The switch of an axis, if that is of another carriage than its first.
    pub(super) fn rides_other(&self, axis: usize) -> Option<usize> {
        let shared = self.profile.carriages.as_ref()?;
        let mut all = shared.on(axis);
        let (_, first) = all.find(|(at, _)| self.train.riders[*at].rides == Rides::First)?;
        first.motor.map(|motor| usize::from(motor) - AXES)
    }

    /// Whether the second of two is always further along than the first.
    fn is_beyond(shared: &Carriages, [first, second]: [usize; 2]) -> bool {
        let [Some(first), Some(second)] = [first, second].map(|at| shared.all[at]) else {
            return true;
        };
        let (first, second) = (first.home, second.home);
        match first.at_max == second.at_max {
            true => second.at >= first.at,
            // They home away from each other.
            false => second.at_max,
        }
    }

    /// Which carriage of an axis homes as this one of them, from nought on.
    pub(super) fn homes_as(&self, axis: usize, nth: u8) -> Option<usize> {
        let shared = self.profile.carriages.as_ref()?;
        let mut left = usize::from(nth);
        for (at, one) in shared.on(axis) {
            let place = |of: usize| shared.order.iter().position(|at| *at == Some(of as u8));
            let pair = match one.beside {
                None => [Some(at), None],
                // It has been with the other one.
                Some((other, _)) if place(other.into()) < place(at) => continue,
                Some((other, _)) => {
                    let other = usize::from(other);
                    // If both go the same way, the one that is nearer to that end is in the way of the other.
                    match Self::is_beyond(shared, [at, other]) == one.home.at_max {
                        true => [Some(other), Some(at)],
                        false => [Some(at), Some(other)],
                    }
                }
            };
            for at in pair.into_iter().flatten() {
                match left {
                    0 => return Some(at),
                    _ => left -= 1,
                }
            }
        }
        None
    }

    /// The axes with several carriages go by the first of each again.
    pub(super) fn ride_first(&mut self) {
        let Some(shared) = self.profile.carriages else {
            return;
        };
        for axis in 0..2 {
            if shared.all[axis].is_some() {
                let _ = self.ride(axis, Rides::First);
            }
        }
    }

    /// Has a carriage do something else: one of [`Carriages::all`]. Where it is stays, and so the axis is another
    /// place if it is another one that says where. The machine rests.
    pub(super) fn ride(&mut self, which: usize, rides: Rides) -> Result<(), Trouble> {
        let Some(shared) = self.profile.carriages else {
            return Ok(());
        };
        let own = shared.all.get(which).copied().flatten();
        let own = own.ok_or(Trouble::CannotDo)?;
        let axis = usize::from(own.axis);
        let mut end = self.end();
        let at = end[axis];
        let stands = |rider: &Rider| Rider {
            rides: Rides::Not,
            offset: rider.at(at),
        };
        let mut others = shared.on(axis).filter(|(at, _)| *at != which);
        match rides {
            Rides::First => {
                for (other, _) in others {
                    self.train.riders[other] = stands(&self.train.riders[other]);
                }
                let place = self.train.riders[which].at(at);
                self.train.riders[which] = Rider::FIRST;
                end[axis] = place;
                self.axes_are_at(end);
            }
            Rides::Not => {
                let is_alone = others.all(|(at, _)| self.train.riders[at].rides == Rides::Not);
                if is_alone && self.train.riders[which].rides != Rides::Not {
                    return Err(Trouble::CannotDo);
                }
                self.train.riders[which] = stands(&self.train.riders[which]);
            }
            Rides::Copies | Rides::Mirrors => {
                let known = self.homed[axis] || self.is_reading();
                let has_first = others.any(|(at, _)| self.train.riders[at].rides == Rides::First);
                if !has_first || !known {
                    return Err(Trouble::CannotDo);
                }
                self.follow_as(which, rides, at);
            }
        }
        self.rides_so(&shared, axis, end[axis])
    }

    /// The axis is at `end` then, by what a carriage of it has as its place.
    fn axes_are_at(&mut self, end: [f32; 3]) {
        match &mut self.returning {
            // Nothing has moved: that is where it was.
            Some(returning) if returning.step == super::Back::Read => returning.end = end,
            _ => self.engine.set_position(end),
        }
    }

    /// A carriage does the same as its axis does from there on, or the same the other way round.
    fn follow_as(&mut self, which: usize, rides: Rides, at: f32) {
        let place = self.train.riders[which].at(at);
        let new = Rider { rides, offset: 0.0 };
        self.train.riders[which] = Rider {
            offset: place - new.goes() * at,
            ..new
        };
    }

    /// Goes by that from now on, with this axis there.
    fn rides_so(&mut self, shared: &Carriages, axis: usize, at: f32) -> Result<(), Trouble> {
        let mut all = shared.on(axis);
        if let Some((which, first)) =
            all.find(|(at, _)| self.train.riders[*at].rides == Rides::First)
        {
            self.profile.home[axis] = first.home;
            self.shape_as(axis, which);
        }
        let [low, high] = self.reach(shared, axis, at);
        self.profile.engine.limits.min[axis] = low;
        self.profile.engine.limits.max[axis] = high;
        self.engine.set_limits(&self.profile.engine.limits);
        self.driven = self.all_together();
        // While a job is only read nothing goes anywhere.
        if !self.is_reading() && !self.gear_carriages(false) {
            return Err(Trouble::CannotDo);
        }
        self.bend.moved();
        Ok(())
    }

    /// Has the motors go by the carriages as those go now, if they go by more than one. Whether the head gets
    /// everywhere so, or may do without.
    fn gear_carriages(&mut self, anyhow: bool) -> bool {
        let Some(rows) = &self.profile.rows else {
            return true;
        };
        let (first, more) = self.shares(rows, &self.train.riders);
        self.engine.set_shares(first, more, anyhow)
    }

    fn shares(
        &self,
        rows: &Rows,
        riders: &ByCarriage<Rider>,
    ) -> (
        [hs_motion::Share; 3],
        [Option<hs_motion::Share>; hs_motion::LINES],
    ) {
        let goes = riders.map(|rider| rider.goes());
        let share = |by: &ByCarriage<f32>| rows.share(by, &goes);
        let more = rows.more.each_ref().map(|by| by.as_ref().map(share));
        (rows.first.each_ref().map(share), more)
    }

    /// `SET_STEPPER_CARRIAGES`: a motor goes by that much of each carriage from now on, or for this job if there is
    /// one. The machine rests.
    pub(super) fn regear(&mut self, new: Regear) -> Result<(), Trouble> {
        let no = Trouble::CannotDo;
        let was = (self.profile.rows.ok_or(no)?, self.driven.turned);
        let line = self.line_of(new.motor.into());
        let mut rows = was.0;
        let by = match line {
            0..3 => &mut rows.first[line],
            E => return Err(no),
            _ => rows.more[line - AXES].as_mut().ok_or(no)?,
        };
        let is_as = |sign: f32| by.iter().zip(new.by).all(|(by, new)| *by * sign == new);
        let bit = 1 << new.motor;
        let mut turned = was.1;
        if is_as(1.0) {
            turned &= !bit;
        } else if self.motors_of(line).nth(1).is_none() {
            (*by, turned) = (new.by, turned & !bit);
        } else if is_as(-1.0) {
            // It goes by the pulses of others, and now the other way round.
            turned |= bit;
        } else {
            return Err(no);
        }
        if !new.unchecked && !self.moves_everywhere(&rows) {
            return Err(no);
        }
        // What is said while nothing is made counts until it is restarted.
        self.geared = match self.job {
            true => self.geared.or(Some(was)),
            false => None,
        };
        self.profile.rows = Some(rows);
        self.driven.turned = turned;
        if !self.is_reading() {
            self.gear_carriages(true);
        }
        Ok(())
    }

    /// Whether the head gets everywhere whichever carriages go.
    fn moves_everywhere(&self, rows: &Rows) -> bool {
        let shared = self.profile.carriages.as_ref();
        let on = |axis: usize| {
            let own = shared.into_iter().flat_map(move |shared| shared.on(axis));
            let there = own.map(|(at, _)| at);
            let alone = shared.is_none_or(|shared| shared.all[axis].is_none());
            there.chain(alone.then_some(axis))
        };
        on(0).all(|x| {
            on(1).all(|y| {
                let mut riders = [Rider {
                    rides: Rides::Not,
                    offset: 0.0,
                }; CARRIAGES];
                for at in [x, y, 2] {
                    riders[at] = Rider::FIRST;
                }
                let (first, more) = self.shares(rows, &riders);
                hs_motion::moves_everywhere(&first, &more)
            })
        })
    }

    /// How far the axis goes now that it is at `at`, without two getting too close:
    /// Klipper's `get_kin_range`.
    fn reach(&self, shared: &Carriages, axis: usize, at: f32) -> [f32; 2] {
        let riders = &self.train.riders;
        let (mut low, mut high) = (f32::MIN, f32::MAX);
        for (i, one) in shared.on(axis) {
            let ([least, most], place) = (one.reach, riders[i].at(at));
            let (down, up) = match riders[i].rides {
                Rides::Not => continue,
                Rides::First | Rides::Copies => (at + least - place, at + most - place),
                Rides::Mirrors => (at + place - most, at + place - least),
            };
            (low, high) = (low.max(down), high.min(up));
            let Some((other, apart)) = one.beside else {
                continue;
            };
            let other = usize::from(other);
            let mirrors = |i: usize| riders[i].rides == Rides::Mirrors;
            let stands = riders[other].rides == Rides::Not;
            if apart == 0.0 || !stands && mirrors(i) == mirrors(other) {
                continue;
            }
            // Whether this one is the further along of the two.
            let further = !Self::is_beyond(shared, [i, other]);
            let between = riders[other].at(at) - place;
            let mut room = match further {
                true => between + apart,
                false => between - apart,
            };
            if !stands {
                room *= 0.5;
            }
            match (mirrors(i), further) {
                (false, true) => low = low.max(at + room),
                (false, false) => high = high.min(at + room),
                (true, true) => high = high.min(at - room),
                (true, false) => low = low.max(at - room),
            }
        }
        if low > high { [low, low] } else { [low, high] }
    }

    /// `SAVE_DUAL_CARRIAGE_STATE`.
    pub(super) fn save_riders(&mut self, mark: u64) -> Result<(), Trouble> {
        let now = self.riders_at(mark, self.end());
        let saved = &mut self.train.saved;
        let there = saved.iter().position(|s| s.is_some_and(|s| s.mark == mark));
        let free = there.or(saved.iter().position(Option::is_none));
        saved[free.ok_or(Trouble::CannotDo)?] = Some(now);
        Ok(())
    }

    fn riders_at(&self, mark: u64, [x, y, _]: [f32; 3]) -> SavedRiders {
        let axes = self.profile.carriages.map(|shared| shared.all);
        let axes = axes.unwrap_or([None; CARRIAGES]);
        SavedRiders {
            mark,
            rides: self.train.riders.map(|rider| rider.rides),
            at: core::array::from_fn(|i| {
                let axis = axes[i].map_or(0, |one| one.axis);
                self.train.riders[i].at(if axis == 0 { x } else { y })
            }),
            end: [x, y],
        }
    }

    // ---- The same after the power was gone ----

    /// What all do, and where they are.
    pub(super) fn riders(&self) -> Riders {
        self.profile.carriages.as_ref()?;
        Some(self.riders_at(0, self.engine.end()))
    }

    /// While a job is only read: all of these axes were at their ends then, and the first of each in use.
    pub(super) fn has_ridden_home(&mut self, axes: [bool; 3]) {
        let Some(shared) = self.profile.carriages else {
            return;
        };
        for axis in (0..2).filter(|axis| axes[*axis]) {
            let Some(returning) = &mut self.returning else {
                return;
            };
            for (at, one) in shared.on(axis) {
                let away = one.home.back_off;
                let end = one.home.at + if one.home.at_max { -away } else { away };
                self.train.riders[at] = match at {
                    0..3 => {
                        returning.end[axis] = end;
                        Rider::FIRST
                    }
                    _ => Rider {
                        rides: Rides::Not,
                        offset: end,
                    },
                };
            }
            if shared.all[axis].is_some() {
                let _ = self.ride(axis, Rides::First);
            }
        }
    }

    /// The job has been read: from here on they are where they are, which was `now`. Returns what
    /// they did, and where.
    pub(super) fn stand_as_they_are(&mut self, now: Riders) -> Riders {
        let (Some(shared), Some(now)) = (self.profile.carriages, now) else {
            return None;
        };
        let were = self.riders_at(0, self.end());
        if let Some(returning) = &mut self.returning {
            returning.step = super::Back::Bed;
        }
        for (at, _) in shared.in_order() {
            self.train.riders[at] = match at {
                0..3 => Rider::FIRST,
                _ => Rider {
                    rides: Rides::Not,
                    offset: now.at[at],
                },
            };
        }
        for axis in (0..2).filter(|axis| shared.all[*axis].is_some()) {
            let _ = self.ride(axis, Rides::First);
        }
        Some(were)
    }

    /// Takes them back to that. The machine rests, and they have homed.
    pub(super) fn ride_back(&mut self, were: &Riders) -> Result<(), Trouble> {
        match were {
            Some(were) => self.go_as(*were, Some(100.0)),
            None => Ok(()),
        }
    }

    /// While a job is only read: that is where the motor was after that.
    pub(super) fn was_moved(&mut self, manual: Manual) {
        let at = &mut self.train.pushers[usize::from(manual.motor) + 1].at;
        *at = manual.set.unwrap_or(*at);
        if manual.goes {
            *at = manual.to;
        }
    }

    /// `RESTORE_DUAL_CARRIAGE_STATE`: takes all to where they were first, one after the other,
    /// unless it is to leave them where they are.
    pub(super) fn restore_riders(&mut self, mark: u64, moves: Option<f32>) -> Result<(), Trouble> {
        if self.profile.carriages.is_none() {
            return Ok(());
        }
        let mut saved = self.train.saved.iter().flatten();
        let saved = *saved.find(|s| s.mark == mark).ok_or(Trouble::CannotDo)?;
        self.go_as(saved, moves)
    }

    fn go_as(&mut self, to: SavedRiders, moves: Option<f32>) -> Result<(), Trouble> {
        let Some(shared) = self.profile.carriages else {
            return Ok(());
        };
        let now = self.riders_at(0, self.engine.end());
        let mut order = [None; CARRIAGES];
        let mut free = order.iter_mut();
        for (at, one) in shared.in_order() {
            let pair = match one.beside.map(|(other, _)| usize::from(other)) {
                None => [Some(at), None],
                Some(other) if other < at => continue,
                // Away from the other one first.
                Some(other) => {
                    let up = to.at[at] - now.at[at] > 0.0;
                    match up != Self::is_beyond(&shared, [at, other]) {
                        true => [Some(at), Some(other)],
                        false => [Some(other), Some(at)],
                    }
                }
            };
            for at in pair.into_iter().flatten() {
                if let Some(free) = free.next() {
                    *free = Some(at as u8);
                }
            }
        }
        self.train.restores = Some(Restores { to, order });
        let speed = match moves {
            None => return self.restored(),
            Some(speed) if speed > 0.0 => speed,
            Some(_) => {
                let all = shared.in_order().map(|(_, one)| one.home.fast);
                all.fold(f32::MAX, f32::min)
            }
        };
        self.restore_on(0, speed)
    }

    /// Goes on with that: this one of them goes to its place, or all are there.
    pub(super) fn restore_on(&mut self, nth: u8, speed: f32) -> Result<(), Trouble> {
        let (Some(restores), Some(shared)) = (self.train.restores, self.profile.carriages) else {
            return Ok(());
        };
        let which = restores.order.get(usize::from(nth)).copied().flatten();
        let own = which.and_then(|which| Some((which, shared.all[usize::from(which)]?)));
        let Some((which, own)) = own else {
            return self.restored();
        };
        self.ride(which.into(), Rides::First)?;
        self.rides_to(own.axis.into(), restores.to.at[usize::from(which)], speed);
        self.hold = Some(Hold::Moves(Then::Rides(nth + 1, speed)));
        Ok(())
    }

    fn rides_to(&mut self, axis: usize, at: f32, speed: f32) {
        let mut to = self.engine.end();
        to[axis] = at;
        let _ = self.engine.push_anywhere(Move {
            to,
            extrude: 0.0,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        self.engine.go();
    }

    fn restored(&mut self) -> Result<(), Trouble> {
        let (Some(restores), Some(shared)) = (self.train.restores.take(), self.profile.carriages)
        else {
            return Ok(());
        };
        let to = restores.to;
        for axis in (0..2).filter(|axis| shared.on(*axis).next().is_some()) {
            let first = shared
                .on(axis)
                .find(|(at, _)| to.rides[*at] == Rides::First);
            if let Some((first, _)) = first {
                self.ride(first, Rides::First)?;
            } else {
                // None of them says where the axis is. That is where it was.
                let mut end = self.end();
                for (at, _) in shared.on(axis) {
                    let place = self.train.riders[at].at(end[axis]);
                    self.train.riders[at] = Rider {
                        rides: Rides::Not,
                        offset: place,
                    };
                }
                end[axis] = to.end[axis];
                self.axes_are_at(end);
            }
            let at = self.end()[axis];
            for (which, _) in shared.on(axis) {
                if matches!(to.rides[which], Rides::Copies | Rides::Mirrors) {
                    self.follow_as(which, to.rides[which], at);
                }
            }
            self.rides_so(&shared, axis, at)?;
        }
        Ok(())
    }

    // ---- Motors that a line says where to go ----

    /// `MANUAL_STEPPER`.
    pub(super) fn manual(&mut self, words: &Words<'_>) -> Result<(), Trouble> {
        let name = words.value("STEPPER").ok_or(Trouble::CannotDo)?;
        let mut all = self.profile.motors.iter().enumerate();
        let found = all.find_map(|(i, motor)| {
            let motor = (*motor)?;
            match motor.role {
                Role::Manual(usual, reach) if motor.marks[1] == name.mark() => {
                    Some((i, motor, usual, reach))
                }
                _ => None,
            }
        });
        let (i, motor, usual, reach) = found.ok_or(Trouble::CannotDo)?;
        let number = |key: &str| match words.number(key) {
            Ok(number) => Ok(number.map(|number| number as f32)),
            Err(_) => Err(Trouble::Unreadable),
        };
        let line = usize::from(motor.line).checked_sub(AXES);
        let is_axis = line.is_some_and(|line| self.train.axes[line].is_some());
        if let Some(letter) = words.value("GCODE_AXIS") {
            let line = line.ok_or(Trouble::CannotDo)?;
            let mut room = [0; 4];
            let letter = letter.text(&mut room).map_err(|_| Trouble::CannotDo)?;
            let axis = match (letter.as_bytes(), is_axis) {
                ([], _) => None,
                (_, true) => return Err(Trouble::CannotDo),
                ([letter], false) => {
                    let letter = letter.to_ascii_uppercase();
                    let mut others = self.train.axes.iter().flatten();
                    let taken = others.any(|axis| axis.letter == letter);
                    if !letter.is_ascii_uppercase() || b"XYZEFN".contains(&letter) || taken {
                        return Err(Trouble::CannotDo);
                    }
                    let limit = |key: &str| match number(key)? {
                        // As Klipper has it.
                        None => Ok(999_999.9),
                        Some(limit) if limit > 0.0 => Ok(limit),
                        Some(_) => Err(Trouble::CannotDo),
                    };
                    let most = super::STEPS / fabsf(motor.steps);
                    Some(GcodeAxis {
                        letter,
                        motor: i as u8,
                        to: 0.0,
                        sent: 0.0,
                        reach,
                        limits: AxisLimits {
                            speed: limit("LIMIT_VELOCITY")?.min(most),
                            accel: limit("LIMIT_ACCEL")?,
                            alone: usual[1],
                            jump: number("INSTANTANEOUS_CORNER_VELOCITY")?
                                .unwrap_or(1.0)
                                .max(0.0),
                        },
                    })
                }
                _ => return Err(Trouble::CannotDo),
            };
            self.after(Then::Axis(line as u8, axis));
            return Ok(());
        }
        if is_axis {
            return Err(Trouble::CannotDo);
        }
        let speed = number("SPEED")?.unwrap_or(usual[0]);
        let accel = number("ACCEL")?.unwrap_or(usual[1]);
        if !(speed > 0.0 && accel >= 0.0) {
            return Err(Trouble::CannotDo);
        }
        let set = number("SET_POSITION")?;
        let to = number("MOVE")?;
        let until = match words.value("STOP_ON_ENDSTOP") {
            None => None,
            Some(_) if motor.switch.is_none() => return Err(Trouble::CannotDo),
            Some(how) => {
                let known = [
                    ("home", "1", (true, false)),
                    ("try_home", "2", (true, true)),
                    ("inverted_home", "-1", (false, false)),
                    ("try_inverted_home", "-2", (false, true)),
                    ("probe", "probe", (true, false)),
                    ("try_probe", "try_probe", (true, true)),
                    ("inverted_probe", "inverted_probe", (false, false)),
                    ("try_inverted_probe", "try_inverted_probe", (false, true)),
                ];
                let is = known.iter().find(|(a, b, _)| how.is(a) || how.is(b));
                Some(is.ok_or(Trouble::CannotDo)?.2)
            }
        };
        if to.is_some_and(|to| !(reach[0]..=reach[1]).contains(&to)) {
            return Err(Trouble::OutOfBounds);
        }
        if until.is_some() && to.is_none() {
            return Err(Trouble::CannotDo);
        }
        if let Some(line) = line {
            let waits = number("SYNC")?;
            let now = Manual {
                motor: i as u8,
                to: to.unwrap_or(0.0),
                speed: speed.min(super::STEPS / fabsf(motor.steps)),
                accel,
                until,
                fed: 0,
                accel_before: 0.0,
                moves: false,
                goes: to.is_some(),
                waits: waits.unwrap_or(1.0) != 0.0,
                set,
                hit: false,
            };
            if let Some(on) = number("ENABLE")? {
                let bit = 1 << (i + AXES);
                self.limp = self.limp & !bit | if on == 0.0 { bit } else { 0 };
            }
            let rests = now.goes && now.waits || until.is_some() || set.is_some();
            let syncs = waits.is_some_and(|waits| waits != 0.0);
            if self.is_reading() {
                self.was_moved(now);
            } else if rests || (now.goes || syncs) && !self.engine.is_there(line) {
                self.after(Then::Manual(now));
            } else if now.goes {
                // It sets off when the next move does, and nothing waits for it.
                self.sets_off(line, &now)?;
            }
            return Ok(());
        }
        if let Some(at) = set {
            self.train.pushers[i + 1].at = at;
        }
        if let Some(to) = to {
            self.after(Then::Manual(Manual {
                motor: i as u8,
                to,
                speed,
                accel,
                until,
                fed: 0,
                accel_before: 0.0,
                moves: false,
                goes: true,
                waits: true,
                set: None,
                hit: false,
            }));
        }
        Ok(())
    }

    /// One with a line of its own goes by itself.
    fn sets_off(&mut self, line: usize, now: &Manual) -> Result<(), Trouble> {
        let at = &mut self.train.pushers[usize::from(now.motor) + 1].at;
        let by = now.to - *at;
        *at = now.to;
        match self.engine.go_alone(line, by, now.speed, now.accel) {
            true => Ok(()),
            false => Err(Trouble::CannotDo),
        }
    }

    /// The line of its own that a `[manual_stepper]` has, after the first four, if this is one:
    /// a bit of [`Driven`].
    pub(super) fn own_line(&self, motor: usize) -> Option<usize> {
        let motor = self
            .profile
            .motors
            .get(motor.checked_sub(AXES)?)?
            .as_ref()?;
        let line = usize::from(motor.line).checked_sub(AXES);
        line.filter(|_| matches!(motor.role, Role::Manual(..)))
    }

    /// All that have one, as bits.
    pub(super) fn own_mask(&self) -> u16 {
        let all = AXES..AXES + self.profile.motors.len();
        all.filter(|motor| self.own_line(*motor).is_some())
            .fold(0, |all, motor| all | 1 << motor)
    }

    /// Whether every motor that goes by itself is there.
    pub(super) fn all_there(&self) -> bool {
        (0..hs_motion::LINES).all(|line| self.engine.is_there(line))
    }

    /// Whether the motor that goes by itself is there that this is about, or all of them.
    pub(super) fn has_come(&self, then: Then) -> bool {
        let line = match then {
            Then::Manual(now) => self.own_line(usize::from(now.motor) + AXES),
            Then::Axis(line, _) => Some(line.into()),
            Then::Force(now) => self.own_line(now.motor),
            _ => return self.all_there(),
        };
        line.is_none_or(|line| self.engine.is_there(line))
    }

    /// If one goes until its switch does something, and it has, it is told to stop.
    pub(super) fn stop_at_switch(&mut self) {
        let Some(Hold::Alone(Then::Manual(mut now))) = self.hold else {
            return;
        };
        let line = self.own_line(usize::from(now.motor) + AXES);
        if let (Some((closes, _)), false, true) = (now.until, now.hit, now.moves) {
            let feels = match closes {
                true => Feels::Own(now.motor),
                false => Feels::Not(now.motor),
            };
            if self.is_pressed(E, feels)
                && let Some(line) = line
            {
                now.hit = true;
                self.engine.brake_alone(line, now.accel);
                self.hold = Some(Hold::Alone(Then::Manual(now)));
            }
        }
    }

    /// Goes on with one that has a line of its own, and is there. All rests.
    fn own_on(&mut self, line: usize, mut now: Manual) -> Result<(), Trouble> {
        if !self.engine.is_there(line) {
            self.hold = Some(Hold::Alone(Then::Manual(now)));
            return Ok(());
        }
        let at = usize::from(now.motor) + 1;
        if now.moves {
            if let Some((_, tries)) = now.until {
                self.train.pushers[at].at = self.engine.alone()[line];
                if !now.hit && !tries {
                    return Err(Trouble::NoTouch);
                }
            }
            return Ok(());
        }
        if let Some(set) = now.set {
            self.engine.set_alone(line, set);
            self.train.pushers[at].at = set;
        }
        if now.goes {
            self.sets_off(line, &now)?;
            if now.waits || now.until.is_some() {
                self.engine.set_off();
                now.moves = true;
                self.hold = Some(Hold::Alone(Then::Manual(now)));
            }
        }
        Ok(())
    }

    /// `GCODE_AXIS`: a motor is another axis of the moves from now on, or no longer. All rests.
    pub(super) fn axis_on(&mut self, line: usize, axis: Option<GcodeAxis>) {
        let before = self.train.axes[line].take();
        if let Some(before) = before {
            self.train.pushers[usize::from(before.motor) + 1].at = before.to as f32;
        }
        let limits = axis.map(|axis| axis.limits);
        self.engine.set_axis(line, limits);
        self.train.axes[line] = axis.map(|axis| {
            let at = self.train.pushers[usize::from(axis.motor) + 1].at.into();
            GcodeAxis {
                to: at,
                sent: at,
                ..axis
            }
        });
    }

    /// None of them is an axis any more: that was for one job.
    pub(super) fn drop_axes(&mut self) {
        for line in 0..hs_motion::LINES {
            if self.train.axes[line].is_some() {
                self.axis_on(line, None);
            }
        }
    }

    /// For macros: see [`Stands::axes`](crate::Stands).
    pub(super) fn gcode_axes(&self) -> [Option<(u8, u64, f64)>; hs_motion::LINES] {
        self.train.axes.map(|axis| {
            let axis = axis?;
            let motor = self.profile.motors[usize::from(axis.motor)]?;
            Some((axis.letter, motor.marks[0], axis.to))
        })
    }

    /// Whether a line says anything of these axes.
    pub(super) fn has_axes(&self, line: &Line) -> bool {
        let mut axes = self.train.axes.iter().flatten();
        self.modes.motion < 2 && axes.any(|axis| line.has(axis.letter))
    }

    /// Takes what a line says of these axes.
    pub(super) fn axes_go(&mut self, line: &Line, scale: f64) -> Result<(), Trouble> {
        for axis in self.train.axes.iter_mut().flatten() {
            let Some(value) = line.number(axis.letter) else {
                continue;
            };
            let value = value * scale;
            axis.to = match self.modes.relative {
                true => axis.to + value,
                false => value,
            };
            if !(axis.reach[0]..=axis.reach[1]).contains(&(axis.to as f32)) {
                return Err(Trouble::OutOfBounds);
            }
        }
        Ok(())
    }

    /// Has them go with the move that is queued next.
    pub(super) fn carry_axes(&mut self) {
        if self.train.axes.iter().all(Option::is_none) {
            return;
        }
        let by = self.train.axes.each_mut().map(|axis| {
            axis.as_mut().map_or(0.0, |axis| {
                let by = axis.to - axis.sent;
                axis.sent = axis.to;
                by as f32
            })
        });
        self.engine.carry(by);
    }

    /// Those with a line of their own are where they were said to be: they have not been moved
    /// since the power was gone.
    pub(super) fn own_stand(&mut self) {
        for i in 0..self.profile.motors.len() {
            if let Some(line) = self.own_line(i + AXES) {
                let axis = self.train.axes[line];
                let at = axis.map_or(self.train.pushers[i + 1].at, |axis| axis.sent as f32);
                self.engine.set_alone(line, at);
                self.engine.set_axis(line, axis.map(|axis| axis.limits));
            }
        }
    }

    /// Goes on with that. The machine rests. It gets the line of the filament for as long as it
    /// takes, if it has none of its own.
    pub(super) fn manual_on(&mut self, mut now: Manual) -> Result<(), Trouble> {
        if let Some(line) = self.own_line(usize::from(now.motor) + AXES) {
            return self.own_on(line, now);
        }
        let at = usize::from(now.motor) + 1;
        let pusher = self.train.pushers[at];
        if now.moves {
            // Until its switch closed it may not have gone all the way.
            let gone = hs_motion::millimetres(self.engine.place()[E] - now.fed);
            self.train.pushers[at].at = match now.until {
                None => now.to,
                Some(_) => pusher.at + gone,
            };
            let hit = self.seek.take().map(|seek| seek.hit.is_some());
            self.give_back();
            return match now.until {
                Some((_, false)) if hit == Some(false) => Err(Trouble::NoTouch),
                _ => Ok(()),
            };
        }
        now.fed = self.engine.place()[E];
        let pace = self.engine.pace();
        now.accel_before = pace.accel;
        // Without one it goes at once.
        let accel = if now.accel > 0.0 {
            now.accel
        } else {
            200_000.0
        };
        let limits = &mut { self.profile.engine.limits };
        let most = super::STEPS / fabsf(pusher.steps);
        limits.axis_speed[E] = now.speed.min(most).min(hs_motion::FASTEST);
        limits.axis_accel[E] = accel.min(200_000.0);
        limits.accel = limits.axis_accel[E];
        self.engine.set_limits(limits);
        self.engine.set_pace(Pace {
            accel: limits.accel,
            ..pace
        });
        self.driven = self.all_together();
        self.driven.turned &= (1 << E) - 1;
        self.engine.set_filament(fabsf(pusher.steps), false);
        self.driven.on = self.driven.on & !self.line_mask(E) | 1 << (at + E);
        let by = now.to - pusher.at;
        if let Some((closes, _)) = now.until {
            self.seek = Some(Seek {
                axis: E,
                feels: match closes {
                    true => Feels::Own(now.motor),
                    false => Feels::Not(now.motor),
                },
                speed: if by < 0.0 { -now.speed } else { now.speed },
                from: self.engine.position()[E],
                hit: None,
            });
        }
        now.moves = true;
        let _ = self.engine.push_anywhere(Move {
            to: self.engine.end(),
            extrude: by,
            speed: now.speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        self.engine.go();
        self.train.manual = Some(now);
        self.hold = Some(Hold::Moves(Then::Manual(now)));
        Ok(())
    }

    /// A `[manual_stepper]` no longer needs the line of the filament. The machine rests.
    pub(super) fn give_back(&mut self) {
        let Some(manual) = self.train.manual.take() else {
            return;
        };
        self.engine.set_fed(manual.fed);
        self.engine.set_limits(&self.profile.engine.limits);
        let pace = self.engine.pace();
        self.engine.set_pace(Pace {
            accel: manual.accel_before,
            ..pace
        });
        let _ = self.gear();
    }
}
