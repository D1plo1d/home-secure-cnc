// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) Prusa Research a.s.
//
// How X and Y of a CoreXY are found to a step is Prusa's, from Prusa-Firmware-Buddy 9.2.0,
// lib/Marlin/Marlin/src/module/prusa/homing_corexy.cpp (https://github.com/prusa3d/Prusa-Firmware-Buddy). That the
// first axis had better home once more after the second, and that one motor finds the ends elsewhere than two do, is
// what github.com/hyiger/coreone-indx-klipper has seen on a real one, and what the settings are called.

//! `COREXY_HOME`, `COREXY_HOME_CALIBRATE` and `COREXY_HOME_MEASURE`: where X and Y are, to a step of their motors.
//!
//! A motor that runs the head against its frame is felt to be held up at a slightly different place each time. But one
//! that stands at a certain place of the round of its magnets can only be at places a whole round apart, and it takes
//! no more than a rough home to tell which one it is. So both are put there, close to the corner where the head homes.
//! Then one of them goes by itself, which takes the head aslant into one end, and back into the other. Half of the sum
//! of both ways and half of their difference are, in rounds, a whole number for each motor, and a part of one that is
//! always the same, as a frame does not move: `calibrated_origin`. Without that part it is known at which of those
//! places both are.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Got, Stands, Want};
use libm::{atan2, ceil, cos, fabs, floor, round, sin, sqrt};

use crate::ask::Asks;
use crate::value::{Error, Value, fail};
use crate::{Macros, parse, told};

const SECTION: &str = "corexy_home_refine";

/// Where it is found out what stays the same, in rounds of the motor that holds and of the one that goes; and where a
/// home is made sure of: Prusa's.
const PLACES: [[i64; 2]; 5] = [[1, -3], [-3, -1], [3, 1], [-1, 3], [0, 0]];
const SURE: [i64; 2] = [-1, 3];
/// All that until each of them is known so well, in rounds, with 19 of 20 for it, and not more often than that.
const KNOWN: f64 = 0.5;
const PASSES: usize = 10;
/// This near to the middle between two places it may be either.
const UNSURE: f64 = 0.125;
/// Both ways have to be as long as the last time, but for so many rounds.
const AGREES: f64 = 0.5;
/// How far off an end may be if it is known where the motors stand: a way itself, in rounds.
const OFF: f64 = 1.5;
/// How much later than it is so it may be known that a motor is held up, in seconds.
const LATE: f64 = 0.05;

/// What the settings say of it.
#[derive(Clone, Debug)]
struct Set {
    names: [String; 2],
    /// Millimetres of belt for a step, and how many of those a round has.
    step: f64,
    round: i64,
    /// Where the ends are, and which way.
    ends: [f64; 2],
    out: [f64; 2],
    /// Which motor goes: the one that finds one end this way, and the other end that way.
    goes: usize,
    /// How fast it goes, how fast the head goes besides, and how fast both get there.
    speed: f64,
    over: f64,
    accel: f64,
    /// How far from both ends all this is done, and how far the head goes away from one before it homes again.
    near: f64,
    away: f64,
    /// How far off a rough home may be, and the ends for one motor, in millimetres.
    rough: f64,
    alone: f64,
    /// How many rough homes there may be until it gives up, and how many it takes to know where they are on average.
    homes: u8,
    counts: usize,
    /// How long it rests before it homes, in milliseconds.
    rests: f64,
    first: usize,
    again: bool,
    before: String,
    after: String,
}

/// What it is for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum For {
    Home,
    /// With where the head is as far as anybody knows, without a rough home.
    Here,
    Known,
    Looks(u8),
}

/// How far it has got.
#[derive(Clone, Debug)]
pub(crate) struct Precise {
    set: Set,
    what: For,
    /// The places of a round at which the motors are not what it takes yet: which of them is asked.
    aligns: Option<usize>,
    /// Where both are, in steps from the first place, and where they were said to be, in millimetres of belt.
    at: [i64; 2],
    said: [f64; 2],
    /// Which place this is, and the ways that were gone there: to one end, and to the other.
    place: [i64; 2],
    ways: Vec<[i64; 2]>,
    way: Option<i64>,
    fails: u8,
    /// What is known by now, in the order in which it was found out: rounds.
    seen: Vec<[f64; 2]>,
    /// How far the ends are expected to be from the first place, in steps, and how far off that may be.
    expects: [f64; 2],
    may: f64,
    /// What stays the same, once that is known, and where the rough homes were.
    origin: Option<[f64; 2]>,
    lands: Vec<[f64; 2]>,
    unsure: bool,
    left: u8,
    steady: u8,
}

/// What is known of it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Homed {
    /// See [`Precise::origin`].
    pub origin: Option<[f64; 2]>,
    pub refined: bool,
    unsure: bool,
    /// By how much the head was somewhere else than anybody knew before, in millimetres.
    moved: [f64; 2],
    homes: u32,
    fails: u32,
}

/// The part of a round that all of these have in common.
fn part(all: impl Iterator<Item = f64> + Clone) -> f64 {
    const TURN: f64 = 2.0 * core::f64::consts::PI;
    let sum = |of: fn(f64) -> f64| all.clone().map(|v| of(v * TURN)).sum::<f64>();
    let is = atan2(sum(sin), sum(cos)) / TURN;
    is - floor(is)
}

/// How wide it is what a mean of these may be, with 19 of 20 for it: Student's t.
fn width(all: &[f64]) -> f64 {
    const T: [f64; 9] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262,
    ];
    let count = all.len() as f64;
    let mean = all.iter().sum::<f64>() / count;
    let square = all.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>();
    let strays = sqrt(square / (count - 1.0));
    2.0 * T[(all.len() - 2).min(T.len() - 1)] * strays / sqrt(count)
}

fn middle(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
}

impl Set {
    fn motor(&self, stands: &Stands) -> [f64; 2] {
        let [x, y] = [stands.bare[0], stands.bare[1]].map(f64::from);
        [x + y, x - y]
    }

    /// Where the head is with the motors there.
    fn stands_at(&self, motors: [f64; 2]) -> String {
        let [a, b] = motors;
        format!(
            "SET_KINEMATIC_POSITION X={:.6} Y={:.6} SET_HOMED=none\n",
            (a + b) / 2.0,
            (a - b) / 2.0
        )
    }

    fn turns(&self, motor: usize, by: f64, feels: bool) -> String {
        if by == 0.0 {
            return String::new();
        }
        let speed = if feels { self.speed } else { self.over };
        let held = match feels {
            true => format!(" HELD={}", ["X", "Y"][motor]),
            false => String::new(),
        };
        format!(
            "GO_UNTIL STEPPER=\"{}\" DISTANCE={by:.6} SPEED={speed:.3} ACCEL={:.1}{held}\n",
            self.names[motor], self.accel
        )
    }

    /// One axis goes away from its end.
    fn leaves(&self, axis: usize, by: f64) -> String {
        format!(
            "GO_UNTIL {}={:.6} SPEED={:.3} ACCEL={:.1}\n",
            ["X", "Y"][axis],
            -self.out[axis] * by,
            self.over,
            self.accel
        )
    }

    /// Both axes home as those do that nobody wants to know so exactly.
    fn roughly(&self) -> String {
        let (one, other) = (self.first, 1 - self.first);
        let both = [self.away, self.near];
        let all: &[(usize, &[f64])] = match self.again {
            true => &[(one, &both[1..]), (other, &both), (one, &both)],
            false => &[(one, &both), (other, &both)],
        };
        let mut out = String::new();
        for (axis, ways) in all {
            for by in *ways {
                let name = ["X", "Y"][*axis];
                // The first may have to lift the head before.
                out += &match out.is_empty() {
                    true => format!("HOME_RAW {name}0\n"),
                    false => format!("G4 P{:.0}\nHOME_ENDS AXIS={name}\n", self.rests),
                };
                out += &self.leaves(*axis, *by);
            }
        }
        out
    }

    /// Half of the way from one step to the next: a sum that is a little off makes none too many or too few there.
    fn between(&self, at: f64) -> f64 {
        (floor(at / self.step) + 0.5) * self.step
    }

    /// How far a motor goes until it is fast enough to be felt, in steps.
    fn gets_there(&self) -> f64 {
        // The head goes aslant, and so not as fast as the belt.
        let head = self.speed / sqrt(2.0);
        head * head / (2.0 * self.accel) * sqrt(2.0) / self.step
    }

    fn rounds(&self, ways: [f64; 2]) -> [f64; 2] {
        let round = 2.0 * self.round as f64;
        [(ways[0] + ways[1]) / round, (ways[0] - ways[1]) / round]
    }

    fn ways(&self, rounds: [f64; 2]) -> [f64; 2] {
        let round = self.round as f64;
        [
            (rounds[0] + rounds[1]) * round,
            (rounds[0] - rounds[1]) * round,
        ]
    }

    /// Where the motors are at this place, in steps. Each round that a place is further takes the ends as much
    /// further away.
    fn place(&self, [holds, goes]: [i64; 2]) -> [i64; 2] {
        let mut at = [0; 2];
        let by = if self.up() == 1 { 1 } else { -1 };
        at[1 - self.goes] = by * holds * self.round;
        at[self.goes] = -goes * self.round;
        at
    }

    /// The axis whose end it finds as it goes up.
    fn up(&self) -> usize {
        // X goes up with both motors.
        usize::from(self.out[0] < 0.0)
    }
}

impl Macros {
    fn precise_set(&self) -> Result<Set, Error> {
        let of = |key: &str, usual: f64| self.number(SECTION, key).unwrap_or(usual);
        let names = ["stepper_x", "stepper_y"];
        let step = |name: &str| {
            let parts = self.number(name, "microsteps")?;
            let steps = self
                .number(name, "full_steps_per_rotation")
                .unwrap_or(200.0);
            let turn = self.number(name, "rotation_distance")?;
            Some((turn / self.gears(name) / steps / parts, parts))
        };
        let at = |name: &str| {
            let end = self.number(name, "position_endstop")?;
            let least = self.number(name, "position_min").unwrap_or(0.0);
            let most = self.number(name, "position_max")?;
            let at_max = self.sections.iter().find(|s| s.name == name)?;
            let at_max = at_max.get("homing_positive_dir").map(str::trim);
            Some((
                end,
                match at_max {
                    Some(said) => said.eq_ignore_ascii_case("true") || said == "1",
                    None => end > (least + most) / 2.0,
                },
            ))
        };
        let (Some((step, parts)), Some(other), Some(x), Some(y)) =
            (step(names[0]), step(names[1]), at(names[0]), at(names[1]))
        else {
            return fail("[corexy_home_refine] needs [stepper_x] and [stepper_y]");
        };
        if (step, parts) != other {
            return fail("[corexy_home_refine] needs the same steps of X and Y");
        }
        let out = [x.1, y.1].map(|at_max| if at_max { 1.0 } else { -1.0 });
        let goes = usize::from(out[0] == out[1]);
        let first = usize::from(self.said_yes("home_y_first", true));
        let gcode = |key: &str| {
            let section = self.sections.iter().find(|s| s.name == SECTION);
            let gcode = section.and_then(|section| section.get(key)).unwrap_or("");
            String::from(gcode)
        };
        Ok(Set {
            names: names.map(String::from),
            step,
            round: 4 * parts as i64,
            ends: [x.0, y.0],
            out,
            goes,
            speed: of(
                "measure_speed",
                self.number(names[goes], "homing_speed").unwrap_or(50.0),
            ),
            over: of("speed", 50.0),
            accel: of("accel", 1250.0),
            near: of("origin_offset", 5.0),
            away: of("retract_dist", 30.0),
            rough: of("max_error", 1.5),
            alone: of("max_stop_offset", 3.0),
            homes: of("retries", 6.0) as u8,
            counts: of("calibration_homes", 5.0) as usize,
            rests: 1000.0 * of("settle_time", 1.0),
            first,
            again: self.said_yes("home_first_again", true),
            before: gcode("measure_start_gcode"),
            after: gcode("measure_end_gcode"),
        })
    }

    fn said_yes(&self, key: &str, usual: bool) -> bool {
        let section = self.sections.iter().find(|s| s.name == SECTION);
        let said = section.and_then(|section| section.get(key));
        said.map_or(usual, |said| {
            let said = said.trim();
            said.eq_ignore_ascii_case("true") || said == "1"
        })
    }

    /// What the settings have found out before.
    pub(crate) fn reads_precise(&mut self) {
        let origin = self.numbers(SECTION, "calibrated_origin");
        self.homed.origin = origin.and_then(|both| <[f64; 2]>::try_from(both).ok());
    }

    /// Whether that is one of these commands. If so, it is seen to.
    pub(crate) fn homes_precisely(&mut self, name: &str, line: &str) -> Result<bool, Error> {
        let number = |key: &str, usual: f64| match told(line, key) {
            Err(_) => Ok(usual),
            Ok(said) => match said.trim().parse::<f64>() {
                Ok(is) => Ok(is),
                _ => fail(format!("Error on '{line}': unable to parse {said}")),
            },
        };
        let mut what = match name {
            "COREXY_HOME" => For::Home,
            "COREXY_HOME_CALIBRATE" => For::Known,
            "COREXY_HOME_MEASURE" => For::Looks(number("SAMPLES", 5.0)?.clamp(1.0, 100.0) as u8),
            _ => return Ok(false),
        };
        let set = self.precise_set()?;
        let coarse = number("COARSE", 1.0)? != 0.0;
        self.homed.refined = false;
        let origin = self.homed.origin;
        // A job that is only read again does not look for anything.
        let reads = self.seen.is_some_and(|stands| stands.reads);
        if reads || what == For::Home && (origin.is_none() || number("REFINE", 1.0)? == 0.0) {
            if !coarse && !reads {
                return fail("Precise homing isn't calibrated. Run COREXY_HOME_CALIBRATE first");
            }
            let lines = set.roughly();
            self.then(lines);
            return Ok(true);
        }
        let mut lines = String::new();
        if coarse {
            lines += &set.roughly();
        } else {
            if what == For::Home {
                what = For::Here;
            }
            let [x, y] = [0, 1].map(|i| set.ends[i] - set.out[i] * set.near);
            lines += &format!("GO_BY_HAND X={x:.6} Y={y:.6} SPEED={:.3}\n", set.over);
        }
        let new = Precise {
            left: if coarse { set.homes } else { 1 },
            steady: 2,
            what,
            aligns: None,
            at: [0; 2],
            said: [0.0; 2],
            place: [0; 2],
            ways: Vec::new(),
            way: None,
            fails: 0,
            seen: Vec::new(),
            expects: [0.0; 2],
            may: 0.0,
            origin,
            lands: Vec::new(),
            unsure: false,
            set,
        };
        self.precise_from(lines, new).map(|()| true)
    }

    fn rendered(&mut self, gcode: &str, stands: &Stands) -> Result<String, Error> {
        let nodes = parse::template(gcode)?;
        let names = Vec::from([
            ("params".into(), Value::dict(Vec::new())),
            ("rawparams".into(), Value::text("")),
            ("printer".into(), Value::Printer),
        ]);
        Ok(self.render(&nodes, names, stands)?.0 + "\n")
    }

    /// Goes there and finds out first where both motors stand.
    fn precise_from(&mut self, mut lines: String, mut now: Precise) -> Result<(), Error> {
        if let Some(stands) = self.seen {
            let gcode = now.set.before.clone();
            lines += &self.rendered(&gcode, &stands)?;
        }
        now.aligns = Some(0);
        (now.at, now.place, now.way) = ([0; 2], [0; 2], None);
        now.ways.clear();
        now.seen.clear();
        (now.fails, now.unsure) = (0, false);
        self.precise_asks(lines, 0, now);
        Ok(())
    }

    /// These lines, and then where in a round this motor stands.
    fn precise_asks(&mut self, lines: String, motor: usize, now: Precise) {
        let [kind, ..] = Want::Turned(0).numbers();
        let name = now.set.names[motor].clone();
        self.asks = Some(Asks::Homes(Box::new(now)));
        self.then(format!(
            "{lines}ASK_BOARD KIND={kind} STEPPER=\"{name}\"\nASKED"
        ));
    }

    /// The next way at this place.
    fn precise_goes(&mut self, mut lines: String, now: Precise) {
        let set = &now.set;
        let goes = set.goes;
        let there = set.place(now.place);
        for motor in [1 - goes, goes] {
            let by = (there[motor] - now.at[motor]) as f64 * set.step;
            lines += &set.turns(motor, by, false);
        }
        let i = usize::from(now.way.is_some());
        // It is still to go as fast when it is known here that it is held up, or nobody could tell where that was.
        let known = set.gets_there() + LATE * set.speed / set.step;
        let far = ceil(now.expected()[i] + now.may + known) * set.step;
        lines += &set.turns(goes, if i == 0 { far } else { -far }, true);
        let mut now = now;
        now.at = there;
        self.precise_asks(lines, goes, now);
    }

    /// Goes on with that.
    pub(crate) fn precise_on(
        &mut self,
        mut now: Box<Precise>,
        got: Got,
        stands: &Stands,
    ) -> Result<(), Error> {
        let Got::Turned(at, of) = got else {
            return self.precise_ends(&now, "nobody knows how its motors stand", stands);
        };
        let set = &now.set;
        if i64::from(of) != set.round {
            return self.precise_ends(&now, "its motors make other steps", stands);
        }
        // Between two whole steps, where both halves of a motor hold as well as each other.
        let past = i64::from(at) - set.round / 8;
        let is = set.motor(stands);
        if let Some(motor) = now.aligns {
            // Whichever such place is nearer.
            let past = (past + set.round / 2).rem_euclid(set.round) - set.round / 2;
            now.at[motor] = past;
            if motor == 0 {
                now.aligns = Some(1);
                self.precise_asks(String::new(), 1, *now);
                return Ok(());
            }
            now.aligns = None;
            now.said = is.map(|is| set.between(is));
            let lines = set.stands_at(now.said);
            now.said = [0, 1].map(|i| now.said[i] - now.at[i] as f64 * set.step);
            now.begins();
            self.precise_goes(lines, *now);
            return Ok(());
        }
        let goes = set.goes;
        let seems = (is[goes] - now.said[goes]) / set.step;
        let off = (past as f64 - seems) / set.round as f64;
        let there = past - round(off) as i64 * set.round;
        let from = now.at[goes];
        now.at[goes] = there;
        let real = [0, 1].map(|i| now.said[i] + now.at[i] as f64 * set.step);
        let lines = set.stands_at(real);
        let i = usize::from(now.way.is_some());
        let went = (there - from).abs();
        if stands.stopped != Some(true) {
            return self.precise_fails(now, lines, "the head did not get to an end", stands);
        }
        let expected = now.expected()[i];
        if went as f64 > expected + now.may {
            return self.precise_fails(now, lines, "an end is further than expected", stands);
        }
        let least = (expected - now.may).max(set.gets_there());
        if (went as f64) < least {
            now.fails += 1;
            if now.fails > 10 {
                let why = "a motor is held up before it gets to an end";
                return self.precise_fails(now, lines, why, stands);
            }
            self.precise_goes(lines, *now);
            return Ok(());
        }
        let Some(one) = now.way.take() else {
            now.way = Some(went);
            self.precise_goes(lines, *now);
            return Ok(());
        };
        now.ways.push([one, went]);
        // The first at a place does not count.
        let last = match now.ways[..] {
            [_, .., before, last] => {
                let off = (0..2).map(|i| (before[i] - last[i]).abs()).max();
                (off.unwrap_or(0) as f64 <= AGREES * now.set.round as f64 + 1.0)
                    .then(|| [0, 1].map(|i| (before[i] + last[i]) as f64 / 2.0))
            }
            _ => None,
        };
        let Some(ways) = last else {
            if now.ways.len() > 12 {
                return self.precise_fails(now, lines, "no two ways are as long", stands);
            }
            self.precise_goes(lines, *now);
            return Ok(());
        };
        now.ways.clear();
        now.fails = 0;
        let mut rounds = now.set.rounds(ways);
        for (is, by) in rounds.iter_mut().zip(now.place) {
            *is -= by as f64;
        }
        now.seen.push(rounds);
        self.precise_knows(now, lines, stands)
    }

    /// Something more is known. What next?
    fn precise_knows(
        &mut self,
        mut now: Box<Precise>,
        lines: String,
        stands: &Stands,
    ) -> Result<(), Error> {
        let count = now.seen.len();
        if let For::Looks(times) = now.what {
            let [a, b] = now.seen[count - 1];
            let ways = now.set.ways([a, b]);
            let mm = ways.map(|way| way * now.set.step / 2.0);
            let [up, down] = [now.set.up(), 1 - now.set.up()].map(|i| ["X", "Y"][i]);
            self.says.say(&format!(
                "{count}: {up} after {:.0} steps ({:.3} mm), {down} after {:.0} ({:.3} mm): {a:.3}, {b:.3} rounds",
                ways[0], mm[0], ways[1], mm[1]
            ));
            if count < times.into() {
                self.precise_goes(lines, *now);
                return Ok(());
            }
            return self.precise_rests(&now, lines, stands);
        }
        // The first look at how far the ends are is only that.
        if now.what == For::Known && now.origin.is_none() {
            if count == 1 {
                now.expects = now.set.ways(now.seen[0]);
                now.may = OFF * now.set.round as f64;
            }
            let done = count - 1;
            let (pass, at) = (done / PLACES.len(), done % PLACES.len());
            if at == 0 && pass >= 2 {
                match now.settles(pass) {
                    Err(why) => return self.precise_fails(now, lines, why, stands),
                    Ok(None) if pass >= PASSES => {
                        let why = "it is somewhere else each time";
                        return self.precise_fails(now, lines, why, stands);
                    }
                    Ok(None) => {}
                    Ok(Some(origin)) => {
                        now.origin = Some(origin);
                        now.seen.clear();
                        now.place = [0; 2];
                        self.precise_goes(lines, *now);
                        return Ok(());
                    }
                }
            }
            now.place = PLACES[at];
            self.precise_goes(lines, *now);
            return Ok(());
        }
        let origin = now.origin.unwrap_or_default();
        let last = now.seen[count - 1];
        let near = [0, 1].map(|i| round(last[i] - origin[i]));
        let unsure = (0..2).any(|i| fabs(last[i] - origin[i] - near[i]) > 0.5 - UNSURE);
        if count == 1 {
            now.unsure = unsure;
            now.expects = now.set.ways(last);
            now.may = OFF * now.set.round as f64;
            now.place = SURE;
            self.precise_goes(lines, *now);
            return Ok(());
        }
        now.unsure &= unsure;
        let first = [0, 1].map(|i| round(now.seen[0][i] - origin[i]));
        if first != near {
            return self.precise_fails(now, lines, "two places do not agree", stands);
        }
        // Now that it is known: that is where the head is.
        let ways = now.set.ways([0, 1].map(|i| near[i] + origin[i]));
        let set = &now.set;
        let mut head = [0.0; 2];
        let up = set.up();
        for (axis, way) in [(up, ways[0]), (1 - up, ways[1])] {
            head[axis] = set.ends[axis] - set.out[axis] * way * set.step / 2.0;
        }
        let motors = [head[0] + head[1], head[0] - head[1]];
        let real = [0, 1].map(|i| set.between(motors[i]) + now.at[i] as f64 * set.step);
        let by = [0, 1].map(|i| set.between(motors[i]) - now.said[i]);
        self.homed.moved = [(by[0] + by[1]) / 2.0, (by[0] - by[1]) / 2.0];
        let mut lines = lines + &set.stands_at(real);
        for motor in 0..2 {
            lines += &set.turns(motor, -now.at[motor] as f64 * set.step, false);
        }
        now.at = [0; 2];
        now.lands.push(near);
        if now.what == For::Known && now.lands.len() < now.set.counts {
            // Another one: they do not all end at the same place.
            let set = &now.set;
            let gcode = set.after.clone();
            let rough = set.roughly();
            lines += &self.rendered(&gcode, stands)?;
            return self.precise_from(lines + &rough, *now);
        }
        if now.what == For::Home && now.unsure && now.steady > 0 {
            now.steady -= 1;
            let gcode = now.set.after.clone();
            let rough = now.set.roughly();
            lines += &self.rendered(&gcode, stands)?;
            now.lands.clear();
            return self.precise_from(lines + &rough, *now);
        }
        if now.what == For::Known {
            let centre = [0, 1].map(|i| middle(now.lands.iter().map(|at| at[i]).collect()));
            let strays = now.lands.iter().map(|at| {
                let [a, b] = [0, 1].map(|i| at[i] - centre[i]);
                fabs(a + b).max(fabs(a - b)) * now.set.round as f64 * now.set.step / 2.0
            });
            let strays = strays.fold(0.0, f64::max);
            let origin = [0, 1].map(|i| origin[i] + centre[i]);
            now.origin = Some(origin);
            self.homed.origin = Some(origin);
            let text = format!("{:.4}, {:.4}", origin[0], origin[1]);
            self.finds(SECTION, "calibrated_origin", text);
            let ways = now.set.ways(origin).map(|way| way * now.set.step / 2.0);
            let [up, down] = [up, 1 - up].map(|i| ["X", "Y"][i]);
            self.says.say(&format!(
                "Precise homing is calibrated: {:.3}, {:.3} rounds. One motor finds the end of {up} {:.2} mm away \
                 and that of {down} {:.2} mm, and both {:.2} mm",
                origin[0], origin[1], ways[0], ways[1], now.set.near,
            ));
            self.says.say(&format!(
                "{} rough homes ended within {strays:.2} mm of where most do. {:.2} mm would do",
                now.lands.len(),
                now.set.rough,
            ));
            self.says.say("SAVE_CONFIG writes it down");
        }
        self.homed.refined = true;
        self.homed.unsure = now.unsure;
        self.homed.homes += 1;
        self.precise_rests(&now, lines, stands)
    }

    /// It is over: both motors go on as always.
    fn precise_rests(
        &mut self,
        now: &Precise,
        mut lines: String,
        stands: &Stands,
    ) -> Result<(), Error> {
        let gcode = now.set.after.clone();
        lines += &self.rendered(&gcode, stands)?;
        lines += "SET_KINEMATIC_POSITION SET_HOMED=xy";
        self.then(lines);
        Ok(())
    }

    /// That did not work out. It homes again, unless that was often enough.
    fn precise_fails(
        &mut self,
        mut now: Box<Precise>,
        mut lines: String,
        why: &str,
        stands: &Stands,
    ) -> Result<(), Error> {
        self.homed.fails += 1;
        now.left = now.left.saturating_sub(1);
        if now.left == 0 {
            return self.precise_ends(&now, why, stands);
        }
        let gcode = now.set.after.clone();
        lines += &self.rendered(&gcode, stands)?;
        let rough = now.set.roughly();
        if now.what == For::Known && now.lands.is_empty() {
            now.origin = None;
        }
        self.precise_from(lines + &rough, *now)
    }

    fn precise_ends(&mut self, now: &Precise, why: &str, stands: &Stands) -> Result<(), Error> {
        let gcode = now.set.after.clone();
        let lines = self.rendered(&gcode, stands)?;
        self.then(format!(
            "{lines}SET_KINEMATIC_POSITION CLEAR_HOMED=xy\nHOME_FAILS MSG=\"{why}\""
        ));
        Ok(())
    }

    /// `printer.corexy_home_refine`.
    pub(crate) fn precise_shown(&self) -> Value {
        let known = &self.homed;
        let origin = known.origin.map_or(Value::None, |both| {
            Value::list(both.map(Value::Float).to_vec())
        });
        Value::named([
            ("calibrated", Value::Bool(known.origin.is_some())),
            ("origin", origin),
            ("refined", Value::Bool(known.refined)),
            ("unstable", Value::Bool(known.unsure)),
            ("moved", Value::list(known.moved.map(Value::Float).to_vec())),
            ("homes", Value::Int(known.homes.into())),
            ("failures", Value::Int(known.fails.into())),
        ])
    }
}

impl Precise {
    /// How far the ends are from this place, in steps: the one that it finds going up first.
    fn expected(&self) -> [f64; 2] {
        let [a, b] = self.place.map(|by| by as f64 * self.set.round as f64);
        [self.expects[0] + a + b, self.expects[1] + a - b]
    }

    /// Both motors stand where they are to. What is known of the ends from here?
    fn begins(&mut self) {
        let set = &self.set;
        let step = 2.0 / set.step;
        let off = OFF * set.round as f64;
        let nominal = [set.near * step; 2];
        (self.expects, self.may) = match (self.what, self.origin) {
            (For::Home, Some(origin)) => (set.ways(origin), set.rough * step + off),
            // It may be anywhere near: that is what is to be found out.
            _ => (nominal, set.alone * step + off),
        };
    }

    /// What stays the same, once all of these places have been gone to often enough to know.
    fn settles(&self, passes: usize) -> Result<Option<[f64; 2]>, &'static str> {
        let seen = &self.seen[1..];
        for place in 0..PLACES.len() {
            for i in 0..2 {
                let all = (0..passes).map(|pass| seen[pass * PLACES.len() + place][i]);
                let all: Vec<f64> = all.collect();
                let most = all.iter().copied().fold(f64::MIN, f64::max);
                let least = all.iter().copied().fold(f64::MAX, f64::min);
                if most - least >= 1.0 {
                    return Err("a motor has lost steps");
                }
                if width(&all) >= KNOWN {
                    return Ok(None);
                }
            }
        }
        let mut origin = [0.0; 2];
        for (i, origin) in origin.iter_mut().enumerate() {
            let all = seen.iter().map(|both| both[i]);
            let part = part(all.clone());
            *origin = round(seen[0][i] - part) + part;
            if all.clone().any(|is| fabs(is - *origin) >= 0.5) {
                return Err("its places are not as far apart as they should be");
            }
        }
        Ok(Some(origin))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_they_have_in_common() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
        assert!(
            near(part([3.9, 7.1, -2.0].into_iter()), 0.0)
                || near(part([3.9, 7.1, -2.0].into_iter()), 1.0)
        );
        assert!(near(part([3.3, 7.4, -2.65].into_iter()), 0.35));
        assert!(near(width(&[1.0, 2.0]), 12.706));
        assert_eq!(middle(Vec::from([3.0, -1.0, 0.0])), 0.0);
    }
}
