// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2022  Fabrice Gallet <tircown@gmail.com>
//
// What the settings of these machines mean, how far they get and where they have to go slower are
// Klipper's, from klippy/kinematics/ (https://www.klipper3d.org), rewritten in Rust.

//! Machines that move in ways that few do: Klipper's `rotary_delta`, `deltesian`, `polar`,
//! `winch` and `generic_cartesian`.

use super::*;
use crate::motor::{ByCarriage, CARRIAGES};
use hs_motion::{Elbows, Narrows, Pair, Swing};
use libm::{ceilf, floorf, sqrtf};

/// How the head moves, before anything else is known.
pub(super) struct Frame<'a> {
    pub kinematics: Kinematics,
    pub steppers: [StepperConfig; 4],
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub round: Option<Round>,
    pub swing: Option<Swing>,
    /// The sections of the first motors of X, Y and Z, and what they are called if one is wrong.
    pub firsts: [(&'a str, &'static str); 3],
    pub generic: Option<Generic<'a>>,
    /// Motors beyond the first three that move the head too.
    pub more: [Option<Line>; LINES],
}

impl Frame<'_> {
    pub fn new(
        kinematics: Kinematics,
        steppers: [StepperConfig; 4],
        [min, max]: [[f32; 3]; 2],
        firsts: [&'static str; 3],
    ) -> Self {
        Self {
            kinematics,
            steppers,
            min,
            max,
            round: None,
            swing: None,
            firsts: firsts.map(|name| (name, name)),
            generic: None,
            more: [None; LINES],
        }
    }
}

/// The most motors of a machine that says of each what it goes by.
const STEPPERS: usize = 12;
/// What Klipper calls them, and what they move besides [`CARRIAGE`]s.
const STEPPER: &str = "stepper";
const SECOND: &str = "dual_carriage";
const EXTRA: &str = "extra_carriage";

/// One of its motors: the section, and how much of each carriage it goes by.
#[derive(Clone, Copy)]
struct Own<'a> {
    section: &'a str,
    by: ByCarriage<f32>,
    line: u8,
    /// The section that has its own switch.
    ends: Option<&'a str>,
}

/// `generic_cartesian`.
pub(super) struct Generic<'a> {
    all: [Option<Own<'a>>; STEPPERS],
    pub rows: Rows,
    /// The sections of the carriages of X, Y and Z.
    pub carriages: [&'a str; 3],
    /// Those of the others, in the order in which they are written.
    pub more: [Option<Beside<'a>>; CARRIAGES - 3],
    /// Which of the first three is written first.
    firsts: [u8; 3],
}

/// Another carriage: its section, its axis, and which it is beside, as places in [`ByCarriage`].
#[derive(Clone, Copy)]
pub(super) struct Beside<'a> {
    pub section: &'a str,
    pub axis: usize,
    beside: Option<usize>,
    /// The motor whose switch it has.
    motor: &'a str,
}

/// The sections of a kind, with their own names.
fn named<'a>(config: &Config<'a>, kind: &'static str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let all = config.sections();
    all.filter_map(move |section| {
        let (is, name) = section.split_once(' ')?;
        (is == kind).then_some((section, name.trim()))
    })
}

/// The section of the carriage that goes along an axis, if the machine has those.
pub(super) fn carriage_of<'a>(config: &Config<'a>, axis: usize) -> Option<&'a str> {
    let is_it = |(section, name): &(&str, &str)| axis_of(config, section, name) == Some(axis);
    named(config, CARRIAGE)
        .find(is_it)
        .map(|(section, _)| section)
}

/// Which axis a carriage is on.
fn axis_of(config: &Config<'_>, section: &str, name: &str) -> Option<usize> {
    let axis = config.get(section, "axis").unwrap_or(name);
    ["x", "y", "z"].iter().position(|is| *is == axis)
}

/// What `carriages` says, as `x+0.5*y-u`: how much of each. And the last extra carriage that it has.
pub(crate) fn shares<'a>(
    config: &Config<'a>,
    text: &str,
) -> Option<(ByCarriage<f32>, Option<&'a str>)> {
    let mut by = [0.0; CARRIAGES];
    let mut extra = None;
    let mut rest = text.trim();
    let mut any = false;
    while !rest.is_empty() {
        let (sign, after) = match rest.as_bytes()[0] {
            b'+' => (1.0, &rest[1..]),
            b'-' => (-1.0, &rest[1..]),
            // It has to begin somewhere.
            _ if any => return None,
            _ => (1.0, rest),
        };
        let end = after.find(['+', '-']).unwrap_or(after.len());
        let (term, next) = after.split_at(end);
        rest = next;
        any = true;
        let (factor, name) = match term.split_once('*') {
            Some((factor, name)) => (factor.trim().parse::<f32>().ok()?, name.trim()),
            None => (1.0, term.trim()),
        };
        let place = |name: &str| -> Option<usize> {
            let first = named(config, CARRIAGE).find(|(_, is)| *is == name);
            if let Some((section, name)) = first {
                return axis_of(config, section, name);
            }
            let at = named(config, SECOND).position(|(_, is)| is == name)?;
            (3 + at < CARRIAGES).then_some(3 + at)
        };
        let at = match place(name) {
            Some(at) => at,
            None => {
                let (section, _) = named(config, EXTRA).find(|(_, is)| *is == name)?;
                extra = Some(section);
                place(config.get(section, "primary_carriage")?.trim())?
            }
        };
        let axis = |at: usize| match at.checked_sub(3) {
            None => Some(at),
            Some(at) => {
                let (section, name) = named(config, SECOND).nth(at)?;
                let first = config.get(section, "primary_carriage");
                match first.map(str::trim) {
                    None => axis_of(config, section, name),
                    Some(first) => place(first).and_then(|at| {
                        let (section, name) = match at.checked_sub(3) {
                            None => return Some(at),
                            Some(at) => named(config, SECOND).nth(at)?,
                        };
                        axis_of(config, section, name)
                    }),
                }
            }
        };
        // Klipper has none go by an axis twice.
        if (0..CARRIAGES).any(|other| by[other] != 0.0 && axis(other) == axis(at)) {
            return None;
        }
        by[at] = sign * factor;
    }
    any.then_some((by, extra))
}

impl<'a> Generic<'a> {
    pub fn read(config: &Config<'a>) -> Result<Self, Wrong> {
        let mut carriages = [None; 3];
        for (section, name) in named(config, CARRIAGE) {
            let axis =
                axis_of(config, section, name).ok_or(wrong(CARRIAGE, "axis", Why::Missing))?;
            if carriages[axis].replace(section).is_some() {
                return Err(wrong(CARRIAGE, "axis", Why::Clash));
            }
        }
        let [Some(x), Some(y), Some(z)] = carriages else {
            return Err(wrong(CARRIAGE, "axis", Why::Missing));
        };
        let mut firsts = [0; 3];
        for (at, (section, name)) in named(config, CARRIAGE).take(3).enumerate() {
            firsts[at] = axis_of(config, section, name).unwrap_or(at) as u8;
        }
        let mut more = [None; CARRIAGES - 3];
        let mut axes = Rows::AXES;
        for (at, (section, name)) in named(config, SECOND).enumerate() {
            let no = wrong(SECOND, "axis", Why::Unsupported);
            let (axis, beside) = match config.get(section, "primary_carriage") {
                Some(first) => {
                    let first = first.trim();
                    let is = named(config, CARRIAGE).find(|(_, name)| *name == first);
                    let is = is.and_then(|(section, name)| axis_of(config, section, name));
                    let is = is.map(|axis| (axis, axis)).or_else(|| {
                        // It may be beside another one of these.
                        let mut others = named(config, SECOND).enumerate();
                        let (other, (section, name)) =
                            others.find(|(_, (_, name))| *name == first)?;
                        let is_first = config.get(section, "primary_carriage").is_none();
                        let axis = axis_of(config, section, name).filter(|_| is_first)?;
                        Some((axis, 3 + other))
                    });
                    let (axis, beside) =
                        is.ok_or(wrong(SECOND, "primary_carriage", Why::Unsupported))?;
                    (Some(axis), Some(beside))
                }
                None => (axis_of(config, section, name), None),
            };
            let axis = axis.filter(|axis| *axis < 2).ok_or(no)?;
            let is_same = |one: &Option<Beside<'_>>| {
                one.is_some_and(|one| beside.is_some() && one.beside == beside)
            };
            if more.iter().any(is_same) {
                return Err(wrong(SECOND, "primary_carriage", Why::Clash));
            }
            *more.get_mut(at).ok_or(no)? = Some(Beside {
                section,
                axis,
                beside,
                motor: "",
            });
            axes[3 + at] = axis as u8;
        }
        let mut all: [Option<Own<'a>>; STEPPERS] = [None; STEPPERS];
        let mut kinds: [Option<ByCarriage<f32>>; STEPPERS] = [None; STEPPERS];
        for (i, (section, _)) in named(config, STEPPER).enumerate() {
            let missing = wrong(STEPPER, "carriages", Why::Missing);
            let text = config.get(section, "carriages").ok_or(missing)?;
            let no = wrong(STEPPER, "carriages", Why::Unsupported);
            let (by, extra) = shares(config, text).ok_or(no)?;
            let line = kinds
                .iter()
                .position(|kind| kind.is_none_or(|kind| kind == by));
            let line = line.ok_or(no)?;
            kinds[line] = Some(by);
            *all.get_mut(i).ok_or(no)? = Some(Own {
                section,
                by,
                line: line as u8,
                // It stops by that alone only if it moves nothing else.
                ends: extra.filter(|_| by.iter().filter(|by| **by != 0.0).count() == 1),
            });
        }
        // The first three that move the head everywhere between them go by the lines of X, Y and Z,
        // each by the one that it is most of.
        let known = || kinds.iter().flatten().enumerate();
        let count = known().count();
        let mut best: Option<([usize; 3], f32)> = None;
        for a in 0..count {
            for b in 0..count {
                for c in 0..count {
                    if a == b || b == c || a == c {
                        continue;
                    }
                    let is = |i: usize| kinds[i].unwrap_or_default();
                    let [p, q, r] = [is(a), is(b), is(c)];
                    // Another carriage's motor is none of them.
                    if [p, q, r].iter().any(is_other) {
                        continue;
                    }
                    let whole = p[0] * (q[1] * r[2] - q[2] * r[1])
                        - p[1] * (q[0] * r[2] - q[2] * r[0])
                        + p[2] * (q[0] * r[1] - q[1] * r[0]);
                    let own = fabsf(p[0]) + fabsf(q[1]) + fabsf(r[2]);
                    let good = if fabsf(whole) > 1e-3 { own } else { continue };
                    if best.is_none_or(|(_, most)| good > most + 1e-6) {
                        best = Some(([a, b, c], good));
                    }
                }
            }
        }
        let no = wrong(STEPPER, "carriages", Why::Clash);
        let (first, _) = best.ok_or(no)?;
        let mut rows = Rows {
            first: first.map(|i| kinds[i].unwrap_or_default()),
            more: [None; LINES],
            axes,
        };
        let mut lines = [0_u8; STEPPERS];
        let mut others = 0;
        for (i, kind) in known() {
            lines[i] = match first.iter().position(|of| *of == i) {
                Some(line) => line as u8,
                None => {
                    let more = rows.more.get_mut(others);
                    *more.ok_or(wrong(STEPPER, "carriages", Why::Unsupported))? = Some(*kind);
                    others += 1;
                    (3 + others) as u8
                }
            };
        }
        for own in all.iter_mut().flatten() {
            own.line = lines[usize::from(own.line)];
        }
        // Each has the switch of a motor that moves it, and those that have the least of those first.
        let moves = |own: &Own<'_>, at: usize| own.by[3 + at] != 0.0;
        let count = |at: usize| all.iter().flatten().filter(|own| moves(own, at)).count();
        let mut order = [0, 1, 2, 3];
        order.sort_unstable_by_key(|at| (count(*at), *at));
        for at in order {
            let Some(mut one) = more[at] else { continue };
            // One that has a switch of its own besides has that.
            let taken = |own: &Own<'_>| more.iter().flatten().any(|one| one.motor == own.section);
            let mut free = all
                .iter()
                .flatten()
                .filter(|own| moves(own, at) && !taken(own) && own.ends.is_none());
            let motor = free.next();
            one.motor = motor
                .ok_or(wrong(SECOND, "primary_carriage", Why::Clash))?
                .section;
            more[at] = Some(one);
        }
        Ok(Self {
            all,
            rows,
            carriages: [x, y, z],
            more,
            firsts,
        })
    }

    /// The carriages of axes with more than one, once all motors are there. Nothing if there are none.
    pub fn shared(
        &self,
        config: &Config<'_>,
        motors: &[Option<Motor>; MORE_MOTORS],
    ) -> Result<Option<Carriages>, Wrong> {
        let more = || {
            self.more
                .iter()
                .enumerate()
                .filter_map(|(i, one)| Some((3 + i, (*one)?)))
        };
        if more().next().is_none() {
            return Ok(None);
        }
        let mut out = Carriages {
            all: [None; CARRIAGES],
            order: [None; CARRIAGES],
        };
        for axis in (0..2).filter(|axis| more().any(|(_, one)| one.axis == *axis)) {
            let section = self.carriages[axis];
            out.all[axis] = Some(super::carriage(config, (section, CARRIAGE), axis, None)?);
        }
        for (at, one) in more() {
            let mark = Words::mark(one.motor.as_bytes());
            let is_its = |motor: &Option<Motor>| motor.is_some_and(|motor| motor.marks[0] == mark);
            let motor = motors.iter().position(is_its);
            let motor = motor.ok_or(wrong(STEPPER, "carriages", Why::Clash))?;
            let motor = Some((motor + 4) as u8);
            let own = super::carriage(config, (one.section, SECOND), one.axis, motor)?;
            out.all[at] = Some(own);
        }
        out.order = self.places().map(|at| at.map(|at| at as u8));
        for (at, one) in more() {
            if let Some(first) = one.beside {
                super::go_beside(config, (one.section, SECOND), &mut out, [first, at])?;
            }
        }
        Ok(Some(out))
    }

    /// The first motor of a line.
    pub(super) fn first(&self, line: usize) -> &'a str {
        let mut all = self.all.iter().flatten();
        all.find(|own| usize::from(own.line) == line)
            .map_or("", |own| own.section)
    }

    /// In which order Klipper has the carriages of axes with several: the first of each pair, and then the second of
    /// each.
    fn places(&self) -> ByCarriage<Option<usize>> {
        let more = || {
            let all = self.more.iter().enumerate();
            all.filter_map(|(i, one)| Some((3 + i, (*one)?)))
        };
        let firsts = || {
            let all = self.firsts.iter().map(|at| usize::from(*at));
            all.filter(move |axis| more().any(|(_, one)| one.axis == *axis))
        };
        let alone = || {
            more()
                .filter(|(_, one)| one.beside.is_none())
                .map(|(at, _)| at)
        };
        let heads = || firsts().chain(alone());
        let seconds = heads().filter_map(|first| {
            let mut all = more();
            all.find(|(_, one)| one.beside == Some(first))
                .map(|(at, _)| at)
        });
        let mut all = heads().chain(seconds);
        core::array::from_fn(|_| all.next())
    }

    /// The sections of those.
    pub fn order(&self) -> ByCarriage<Option<&'a str>> {
        self.places().map(|at| match at? {
            at @ 0..3 => Some(self.carriages[at]),
            at => self.more[at - 3].map(|one| one.section),
        })
    }

    /// All motors but the first of X's, Y's and Z's lines.
    pub fn add(&self, motors: &mut Motors<'_, '_>) -> Result<(), Wrong> {
        for own in self.all.iter().flatten() {
            let line = usize::from(own.line);
            let is_first = self.first(line) == own.section;
            if line < 3 && is_first {
                continue;
            }
            let steps = steps_of(motors.config, own.section, STEPPER)?;
            let main = match line < 3 {
                true => motors.steppers[line].steps_per_mm,
                false => steps_of(motors.config, self.first(line), STEPPER)?,
            };
            // They go by the same pulses.
            if fabsf(steps / main - 1.0) > 1e-5 {
                return Err(wrong(STEPPER, "rotation_distance", Why::Clash));
            }
            let role = match is_other(&own.by) {
                true => Role::Carriage,
                false => Role::Joins,
            };
            let ends = self.ends(own);
            motors.add(own.section, STEPPER, own.line, role, (ends, None))?;
        }
        Ok(())
    }

    /// The sections of all motors but the first of X's, Y's and Z's lines, and those with the
    /// switches that they stop at.
    pub fn others(&self) -> impl Iterator<Item = [&'a str; 2]> + '_ {
        let all = self.all.iter().flatten();
        all.filter(|own| own.line > 2 || self.first(own.line.into()) != own.section)
            .map(|own| [own.section, self.ends(own)])
    }

    /// The section with the switch that a motor stops at, which is its own if there is none.
    fn ends(&self, own: &Own<'a>) -> &'a str {
        let mut others = self.more.iter().flatten();
        let its = others.find(|one| one.motor == own.section);
        its.map_or(own.ends.unwrap_or(own.section), |one| one.section)
    }

    /// The motors of lines of their own.
    pub fn more(&self, config: &Config<'_>) -> Result<[Option<Line>; LINES], Wrong> {
        let mut out = [None; LINES];
        for (i, (to, by)) in out.iter_mut().zip(&self.rows.more).enumerate() {
            if let Some(by) = by {
                let steps = steps_of(config, self.first(4 + i), STEPPER)?;
                *to = Some(Line {
                    stepper: motor(4 + i as u8, steps, false),
                    goes: Goes::By(self.rows.share(by, &Rows::FIRST)),
                });
            }
        }
        Ok(out)
    }
}

/// Whether a motor moves a carriage that is none of the first three.
fn is_other(by: &ByCarriage<f32>) -> bool {
    by[3..].iter().any(|by| *by != 0.0)
}

/// How many steps such a motor makes for a millimetre.
fn steps_of(config: &Config<'_>, section: &str, known: &'static str) -> Result<f32, Wrong> {
    if config.get(section, "rotation_distance").is_none() {
        return Err(wrong(known, "rotation_distance", Why::Missing));
    }
    let turn = config.number_in(section, known, "rotation_distance", 1.0, 0.01..=1000.0)?;
    let steps = steps_in_a_turn_of(config, section, known)? / turn;
    match (0.5..=FINEST).contains(&steps) {
        true => Ok(steps),
        false => Err(wrong(known, "rotation_distance", Why::Number)),
    }
}

/// The same of one that turns something, if a radian of that is so many millimetres.
fn steps_round(config: &Config<'_>, section: &'static str, radian: f32) -> Result<f32, Wrong> {
    // Klipper takes no gears for a mistake, as there is always some.
    if config.get(section, "gear_ratio").is_none() {
        return Err(wrong(section, "gear_ratio", Why::Missing));
    }
    let steps = steps_in_a_turn(config, section)? / (core::f32::consts::TAU * radian);
    match (0.5..=FINEST).contains(&steps) {
        true => Ok(steps),
        false => Err(wrong(section, "gear_ratio", Why::Number)),
    }
}

/// How a motor is wired that makes so many steps for a millimetre.
fn wired_as(config: &Config<'_>, section: &str, axis: u8, steps: f32) -> StepperConfig {
    motor(axis, steps, is_reversed(config.get(section, "dir_pin")))
}

/// How something homes that has its switch at the top, as a delta's carriages.
fn at_the_top(
    config: &Config<'_>,
    section: &'static str,
    speeds: &'static str,
    at: f32,
) -> Result<(HomeConfig, bool), Wrong> {
    let pin = config.get(section, "endstop_pin");
    if pin.is_none_or(|pin| pin.contains("virtual_endstop")) || is_none(pin) {
        return Err(wrong(section, "endstop_pin", Why::NoSwitch));
    }
    let fast = config.number_or(speeds, "homing_speed", 5.0, 0.1..=500.0)?;
    let home = HomeConfig {
        by_hand: false,
        stalls: false,
        at_max: true,
        at,
        fast,
        slow: config.number_or(
            speeds,
            "second_homing_speed",
            (fast / 2.0).min(10.0),
            0.05..=500.0,
        )?,
        back_off: config
            .number_or(speeds, "homing_retract_dist", 5.0, 0.0..=20.0)?
            .max(1.0),
        back_speed: config.number_or(speeds, "homing_retract_speed", fast, 0.1..=500.0)?,
    };
    Ok((home, is_reversed(pin)))
}

const P: &str = "printer";
/// How fast a carriage of two arms goes that is far out: Klipper's `slow_ratio`.
const SLOW: f32 = 3.0;

impl Settings {
    /// A printer whose head hangs from three arms that motors turn: Klipper's
    /// `kinematics/rotary_delta.py`.
    #[inline(never)]
    pub(super) fn rotary<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        let shoulder = [
            config.number(P, "shoulder_radius", 1.0..=FAR)?,
            config.number(P, "shoulder_height", 1.0..=FAR)?,
        ];
        let of = |key: &'static str, range: core::ops::RangeInclusive<f32>| {
            let first = config.number(TOWERS[0], key, range.clone())?;
            let mut all = [first; 3];
            for (to, tower) in all.iter_mut().zip(TOWERS).skip(1) {
                *to = config.number_or(tower, key, first, range.clone())?;
            }
            Ok(all)
        };
        let upper = of("upper_arm_length", 20.0..=2000.0)?;
        let lower = of("lower_arm_length", 20.0..=2000.0)?;
        let ends = of("position_endstop", 10.0..=FAR)?;
        let mut angles = [30.0, 150.0, 270.0];
        for (angle, tower) in angles.iter_mut().zip(TOWERS) {
            *angle = config.number_or(tower, "angle", *angle, -360.0..=720.0)?;
        }
        let elbows = Elbows::new(shoulder, angles, upper, lower);
        let turned = [0, 1, 2].map(|i| elbows.turns([0.0, 0.0, ends[i]])[i]);
        let mut home = [None; 3];
        let mut closes = [false; FIRST_SWITCHES];
        for (i, tower) in TOWERS.into_iter().enumerate() {
            let (is, pressed) = at_the_top(config, tower, TOWERS[0], turned[i])?;
            (home[i], closes[i]) = (Some(is), pressed);
        }
        let least = |all: [f32; 3]| all.into_iter().fold(f32::MAX, f32::min);
        let high = least(ends);
        let low = config.number_or(P, "minimum_z_position", 0.0, -20.0..=high)?;
        let reach = least(upper.map(|arm| shoulder[0] + arm))
            .min(least(lower.map(|arm| arm - shoulder[0])));
        if reach < 5.0 {
            return Err(wrong(TOWERS[0], "lower_arm_length", Why::Clash));
        }
        // Where each elbow is with its switch pressed.
        let elbow = [0, 1, 2].map(|i| elbows.elbows([0.0, 0.0, ends[i]])[i] - lower[i]);
        let round = Round {
            full_to: least(elbow),
            narrows: Narrows::Cone(high),
            ..Round::flat(reach)
        };
        let mut steppers = [motor(3, 100.0, false); 4];
        for (i, tower) in TOWERS.into_iter().enumerate() {
            let steps = steps_round(config, tower, upper[i])?;
            steppers[i] = wired_as(config, tower, i as u8, steps);
        }
        steppers[3] = stepper(config, "extruder", 3)?;
        let limits = [[-reach, -reach, low], [reach, reach, high]];
        let mut frame = Frame::new(Kinematics::Rotary(elbows), steppers, limits, TOWERS);
        frame.round = Some(round);
        let all = Self::others(config, frame, out)?;
        for (to, home) in all.profile.home.iter_mut().zip(home.into_iter().flatten()) {
            *to = home;
        }
        all.hung(config, closes)
    }

    /// A printer whose head hangs from two carriages, and goes along Y by itself: Klipper's
    /// `kinematics/deltesian.py`.
    #[inline(never)]
    pub(super) fn deltesian<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        const NAMES: [&str; 3] = ["stepper_left", "stepper_y", "stepper_right"];
        let [left, y, right] = NAMES;
        let of = |key: &'static str, range: core::ops::RangeInclusive<f32>| {
            let first = config.number(left, key, range.clone())?;
            Ok([first, config.number_or(right, key, first, range)?])
        };
        let towers = of("arm_x_length", 1.0..=FAR)?;
        let arms = of("arm_length", 20.0..=2000.0)?;
        let ends = of("position_endstop", 10.0..=FAR)?;
        if (0..2).any(|i| arms[i] <= towers[i]) {
            return Err(wrong(left, "arm_length", Why::Clash));
        }
        let pair = Pair { arms, towers };
        let rise = pair.rise(0.0);
        let tops = [0, 1].map(|i| ends[i] + rise[i]);
        let angle = config.number_or(P, "min_angle", 5.0, 0.0..=90.0)?;
        let cos = libm::cosf(angle.to_radians());
        let furthest = [
            ceilf(-towers[0].min(cos * arms[1] - towers[1])),
            floorf(towers[1].min(cos * arms[0] - towers[0])),
        ];
        let most = (furthest[1] - furthest[0])
            .min(furthest[1] * 2.0)
            .min(-furthest[0] * 2.0);
        if most < 10.0 {
            return Err(wrong(left, "arm_length", Why::Clash));
        }
        let wide = config.number_or(P, "print_width", 0.0, 0.0..=most)?;
        let across = match wide > 0.0 {
            true => [-wide / 2.0, wide / 2.0],
            false => furthest,
        };
        let top = |x: f32| {
            let rise = pair.rise(x);
            (tops[0] - rise[0]).min(tops[1] - rise[1])
        };
        let high = top(across[0]).min(top(across[1]));
        let low = config.number_or(P, "minimum_z_position", 0.0, -FAR..=high)?;
        // From where on it goes slower.
        let ratio = config.number_or(P, "slow_ratio", SLOW, 0.0..=1000.0)?;
        let from = |times: f32| {
            let at = |i: usize| {
                let square = times * ratio * ratio;
                sqrtf(square * arms[i] * arms[i] / (square + 1.0)) - towers[i]
            };
            at(0).min(at(1))
        };
        let round = Round {
            reach: across[1].max(-across[0]),
            full_to: high,
            narrows: Narrows::Pair(pair, tops),
            slow: match ratio > 0.0 {
                true => [fabsf(from(1.0)), fabsf(from(2.0))],
                false => [f32::MAX; 2],
            },
        };
        let (from_y, to_y) = (
            config.number_or(y, "position_min", 0.0, -FAR..=FAR)?,
            config.number(y, "position_max", -FAR..=FAR)?,
        );
        if to_y - from_y < 10.0 {
            return Err(wrong(y, "position_max", Why::Clash));
        }
        let mut home = [None; 3];
        let mut closes = [false; FIRST_SWITCHES];
        for (i, k, section) in [(0, 0, left), (2, 1, right)] {
            let (is, pressed) = at_the_top(config, section, left, tops[k])?;
            (home[i], closes[i]) = (Some(is), pressed);
        }
        let (is, pressed) = switch(config, y, from_y, to_y)?;
        (home[1], closes[1]) = (Some(is), pressed);
        let steppers = [
            stepper(config, left, 0)?,
            stepper(config, y, 1)?,
            stepper(config, right, 2)?,
            stepper(config, "extruder", 3)?,
        ];
        let limits = [
            [across[0], from_y, low],
            [across[1], to_y, high.max(top(0.0))],
        ];
        let mut frame = Frame::new(Kinematics::Deltesian(pair), steppers, limits, NAMES);
        frame.round = Some(round);
        let all = Self::others(config, frame, out)?;
        for (to, home) in all.profile.home.iter_mut().zip(home.into_iter().flatten()) {
            *to = home;
        }
        all.hung(config, closes)
    }

    /// What is the same for all whose head hangs from carriages: these have their switches at the
    /// top, so a probe is only for the bed.
    fn hung(
        &mut self,
        config: &Config<'_>,
        mut closes: [bool; FIRST_SWITCHES],
    ) -> Result<&mut Self, Wrong> {
        let profile = &mut self.profile;
        profile.home_order = [0, 1, 2];
        if let Some((probe, on)) = probe(config)? {
            closes[3] = on;
            profile.probe = Some(Probe {
                homes: false,
                ..probe
            });
        }
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        let limits = &profile.engine.limits;
        profile.bed = bed(config, offset, limits.min, limits.max, false)?;
        // The filament's is known already.
        closes[4..].copy_from_slice(&self.closes[4..]);
        self.closes = closes;
        Ok(self)
    }

    /// A printer whose bed turns, and whose head goes from the middle of it outwards: Klipper's
    /// `kinematics/polar.py`.
    #[inline(never)]
    pub(super) fn polar<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        const NAMES: [&str; 3] = ["stepper_bed", "stepper_arm", "stepper_z"];
        /// A radian of the bed is so many millimetres for the engine.
        const RADIAN: f32 = 100.0;
        let [bed_turns, arm, z] = NAMES;
        let from = config.number_or(arm, "position_min", 0.0, 0.0..=FAR)?;
        let reach = config.number(arm, "position_max", 10.0..=FAR)?;
        let round = steps_round(config, bed_turns, RADIAN)?;
        let steppers = [
            wired_as(config, bed_turns, 0, round),
            stepper(config, arm, 1)?,
            stepper(config, z, 2)?,
            stepper(config, "extruder", 3)?,
        ];
        let (home_arm, arm_closes) = switch(config, arm, from, reach)?;
        let low = config.number_or(z, "position_min", 0.0, -FAR..=FAR)?;
        let high = config.number(z, "position_max", -FAR..=FAR)?;
        let felt = probe(config)?;
        let mut closes = [false; FIRST_SWITCHES];
        let (home_z, z_closes) = match felt.filter(|(probe, _)| probe.homes) {
            Some((probe, closes)) => (homes_by(config, &probe)?, closes),
            None => switch(config, z, low, high)?,
        };
        (closes[0], closes[2]) = (arm_closes, z_closes);
        let limits = [[-reach, -reach, low], [reach, reach, high]];
        let mut frame = Frame::new(Kinematics::Polar(RADIAN), steppers, limits, NAMES);
        frame.round = Some(Round::flat(reach));
        // Nearer to the middle than the bed can turn it never goes, whatever is said.
        let most = MOST_STEPS / (round * RADIAN);
        let told = config.number_or(P, "max_angular_velocity", 0.0, 0.0..=1e6)?;
        frame.swing = Some(Swing(if told > 0.0 { told.min(most) } else { most }));
        let all = Self::others(config, frame, out)?;
        let profile = &mut all.profile;
        profile.home = [home_arm, home_arm, home_z];
        profile.home_order = if home_z.at_max { [2, 0, 1] } else { [0, 1, 2] };
        profile.home_z_over = home_z_over(config, limits[0], limits[1])?;
        if let Some((probe, on)) = felt {
            if !probe.homes {
                closes[3] = on;
            } else if profile.home_z_over.is_none() {
                let [x, y] = probe.offset;
                profile.home_z_over = Some([-x, -y]);
            }
            profile.probe = Some(probe);
        }
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        profile.bed = bed(config, offset, limits[0], limits[1], false)?;
        closes[4..].copy_from_slice(&all.closes[4..]);
        all.closes = closes;
        Ok(all)
    }

    /// A printer whose head hangs from cables: Klipper's `kinematics/winch.py`. Nothing there
    /// feels where it is, so a person takes it to where all is zero.
    #[inline(never)]
    pub(super) fn winch<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        let anchor = |section: &'static str| {
            let at = |key| config.number(section, key, -10_000.0..=10_000.0);
            Ok([at("anchor_x")?, at("anchor_y")?, at("anchor_z")?])
        };
        let [a, b, c] = TOWERS;
        let anchors = [anchor(a)?, anchor(b)?, anchor(c)?];
        let mut more = [None; LINES];
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut wide = |at: [f32; 3]| {
            for i in 0..3 {
                (low[i], high[i]) = (low[i].min(at[i]), high[i].max(at[i]));
            }
        };
        anchors.iter().for_each(|at| wide(*at));
        for (i, (to, section)) in more.iter_mut().zip(CABLES).enumerate() {
            if !config.has(section) {
                // Klipper counts on until there is none.
                break;
            }
            let at = anchor(section)?;
            wide(at);
            let steps = stepper(config, section, 0)?.steps_per_mm;
            *to = Some(Line {
                stepper: motor(4 + i as u8, steps, false),
                goes: Goes::Cable(at),
            });
        }
        if config.has("stepper_h") {
            return Err(wrong(CABLES[LINES - 1], "anchor_x", Why::Unsupported));
        }
        // As far as anybody has looked.
        for i in 0..3 {
            low[i] = low[i].max(-2.0 * FAR);
            high[i] = high[i].min(2.0 * FAR);
            if !(low[i] <= 0.0 && high[i] >= 0.0 && high[i] - low[i] >= 10.0) {
                return Err(wrong(
                    a,
                    ["anchor_x", "anchor_y", "anchor_z"][i],
                    Why::Clash,
                ));
            }
        }
        let steppers = [
            stepper(config, a, 0)?,
            stepper(config, b, 1)?,
            stepper(config, c, 2)?,
            stepper(config, "extruder", 3)?,
        ];
        let mut frame = Frame::new(Kinematics::Winch(anchors), steppers, [low, high], TOWERS);
        frame.more = more;
        let all = Self::others(config, frame, out)?;
        let profile = &mut all.profile;
        profile.home = [HomeConfig {
            by_hand: true,
            stalls: false,
            at_max: false,
            at: 0.0,
            fast: 5.0,
            slow: 2.0,
            back_off: 4.0,
            back_speed: 20.0,
        }; 3];
        if let Some((probe, on)) = probe(config)? {
            all.closes[3] = on;
            profile.probe = Some(Probe {
                homes: false,
                ..probe
            });
        }
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        profile.bed = bed(config, offset, low, high, false)?;
        Ok(all)
    }

    /// A printer that says of each motor what it goes by: Klipper's
    /// `kinematics/generic_cartesian.py`.
    #[inline(never)]
    pub(super) fn generic<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        let generic = Generic::read(config)?;
        let carriages = generic.carriages;
        let (mut low, mut high) = ([0.0; 3], [0.0; 3]);
        let mut home = [None; 3];
        let mut closes = [false; FIRST_SWITCHES];
        let felt = probe(config)?;
        for (i, section) in carriages.into_iter().enumerate() {
            (low[i], high[i]) = reach_of(config, section, CARRIAGE)?;
            let (is, pressed) = match felt.filter(|(probe, _)| i == 2 && probe.homes) {
                Some((probe, closes)) => (homes_by(config, &probe)?, closes),
                None => switch_of(config, section, CARRIAGE, [low[i], high[i]], i == 2)?,
            };
            (home[i], closes[i]) = (Some(is), pressed);
        }
        let mut steppers = [motor(3, 100.0, false); 4];
        let mut firsts = [("", STEPPER); 3];
        for i in 0..3 {
            let section = generic.first(i);
            let steps = steps_of(config, section, STEPPER)?;
            steppers[i] = wired_as(config, section, i as u8, steps);
            firsts[i].0 = section;
        }
        steppers[3] = stepper(config, "extruder", 3)?;
        let first = generic.rows.first;
        let kinematics = Kinematics::Mix(first.map(|by| generic.rows.share(&by, &Rows::FIRST)));
        let frame = Frame {
            kinematics,
            steppers,
            min: low,
            max: high,
            round: None,
            swing: None,
            firsts,
            more: [None; LINES],
            generic: Some(generic),
        };
        let all = Self::others(config, frame, out)?;
        let profile = &mut all.profile;
        for (to, home) in profile.home.iter_mut().zip(home.into_iter().flatten()) {
            *to = home;
        }
        if profile.home[2].at_max {
            profile.home_order = [2, 0, 1];
        }
        profile.home_z_over = home_z_over(config, low, high)?;
        if let Some((probe, on)) = felt {
            if !probe.homes {
                closes[3] = on;
            } else if profile.home_z_over.is_none() {
                profile.home_z_over = Some([0, 1].map(|i| {
                    let middle = (low[i] + high[i]) / 2.0 - probe.offset[i];
                    middle.clamp(low[i], high[i])
                }));
            }
            profile.probe = Some(probe);
        }
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        profile.bed = bed(config, offset, low, high, false)?;
        closes[4..].copy_from_slice(&all.closes[4..]);
        all.closes = closes;
        Ok(all)
    }
}

/// What holds the cables beyond the first three.
pub(super) const CABLES: [&str; LINES] = ["stepper_d", "stepper_e", "stepper_f", "stepper_g"];

/// How far something goes.
pub(super) fn reach_of(
    config: &Config<'_>,
    section: &str,
    known: &'static str,
) -> Result<(f32, f32), Wrong> {
    let low = config.number_in(section, known, "position_min", 0.0, -FAR..=FAR)?;
    if config.get(section, "position_max").is_none() {
        return Err(wrong(known, "position_max", Why::Missing));
    }
    let high = config.number_in(section, known, "position_max", 0.0, -FAR..=FAR)?;
    match high - low >= 10.0 {
        true => Ok((low, high)),
        false => Err(wrong(known, "position_max", Why::Clash)),
    }
}

/// How Z homes by its probe.
fn homes_by(config: &Config<'_>, probe: &Probe) -> Result<HomeConfig, Wrong> {
    let section = match config.has("stepper_z") {
        true => "stepper_z",
        false => CARRIAGE,
    };
    let from = carriage_of(config, 2).unwrap_or(section);
    let fast = config.number_in(from, section, "homing_speed", 5.0, 0.1..=500.0)?;
    Ok(HomeConfig {
        by_hand: false,
        stalls: probe.weighs,
        at_max: false,
        at: probe.height,
        fast,
        slow: probe.speed.min(fast),
        back_off: 3.0,
        back_speed: 20.0,
    })
}
