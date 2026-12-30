// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021-2022  Kevin O'Connor <kevin@koconnor.net>
//
// How a motor is turned to find out what a sensor says at each of its steps, what comes of that, and what these commands
// say are as Klipper's klippy/extras/angle.py has them (https://www.klipper3d.org), rewritten in Rust.

//! `ANGLE_CALIBRATE`, `ANGLE_CHIP_CALIBRATE`, `ANGLE_DEBUG_READ` and `ANGLE_DEBUG_WRITE`: what says how far a motor has
//! turned.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{ANGLE_TAPE, Angles, Config, Got, Want};

use crate::ask::Asks;
use crate::look::whole;
use crate::{Error, Macros, fail, told};

/// How long a motor takes for a whole step, how long it rests then before anybody looks, and for how long they do, in
/// seconds. What is told to a board gets there up to a quarter of a second later.
const STEP: f64 = 0.010;
const RESTS: f64 = 0.250;
const LOOKS: f32 = 0.050;
/// The registers of an MT6826S that say how fast it is to be turned as it finds out how its magnet sits, and how that
/// goes; the one that has it begin; and the first of its angle.
const FAST: u16 = 0x00e;
const GOES: u16 = 0x113;
const BEGINS: u16 = 0x155;
const ANGLE: u16 = 0x003;

#[derive(Clone, Debug)]
pub(crate) struct Sensor {
    pub section: String,
    /// Which of [`hs_cnc::ANGLES`] it is.
    kind: &'static str,
    motor: Option<String>,
    pub warm: Option<f32>,
}

/// Its motor, as the settings have that.
#[derive(Clone, Debug)]
struct Motor {
    name: String,
    /// Whole steps in a turn, how many it makes of one, and how far a turn is, in millimetres.
    steps: usize,
    parts: f64,
    turn: f64,
}

/// `ANGLE_CALIBRATE`, one step after the other: there, and back again.
#[derive(Clone, Debug)]
pub(crate) struct Turning {
    which: usize,
    motor: Motor,
    /// How far it is from where it stood to a whole step.
    align: f64,
    seen: Vec<Seen>,
}

/// What it was at one of them: how often it was asked, and see [`Angles`].
#[derive(Clone, Copy, Debug)]
struct Seen {
    count: f64,
    average: f64,
    strays: f64,
}

/// Of what somebody waits for.
#[derive(Clone, Debug)]
pub(crate) enum Angling {
    Turns(Box<Turning>),
    Reads(usize, u16),
    /// It is told how to measure, before it is recorded.
    Begins(usize),
    /// How fast an MT6826S wants to be turned, and how it goes.
    Fast(usize),
    Goes(usize, f64),
}

pub(crate) fn sensors(config: &Config<'_>) -> Vec<Sensor> {
    let all = hs_cnc::angles(config);
    let one = |(section, kind): (&str, u8)| Sensor {
        section: section.into(),
        kind: hs_cnc::ANGLES[usize::from(kind)],
        motor: config.get(section, "stepper").map(|it| it.trim().into()),
        warm: None,
    };
    all.map(one).collect()
}

/// Two of the same step together.
fn both(a: Seen, b: Seen) -> Seen {
    let count = a.count + b.count;
    let average = (a.count * a.average + b.count * b.average) / count;
    let strays = [a, b].map(|it| {
        let off = it.average - average;
        it.count * (it.strays + off * off)
    });
    Seen {
        count,
        average,
        strays: (strays[0] + strays[1]) / count,
    }
}

/// How much all of them stray from what each is on average.
fn stray(all: &[Seen]) -> f64 {
    let count: f64 = all.iter().map(|it| it.count).sum();
    let strays: f64 = all.iter().map(|it| it.count * it.strays).sum();
    libm::sqrt(strays / count.max(1.0))
}

/// The angles as the settings have them, from the lowest on, and what is said of them. `seen`: each step forwards, and
/// then each backwards.
pub fn settle(seen: &[[f64; 3]]) -> Result<(String, String), Error> {
    let seen = seen.iter().map(|[count, average, strays]| Seen {
        count: *count,
        average: *average,
        strays: *strays,
    });
    let mut there: Vec<Seen> = seen.collect();
    let mut back = there.split_off(there.len() / 2);
    back.reverse();
    let differ = |all: &[Seen]| {
        let mut all: Vec<f64> = all.iter().map(|it| it.average).collect();
        all.sort_by(f64::total_cmp);
        all.windows(2).all(|pair| pair[0] != pair[1])
    };
    if !differ(&there) || !differ(&back) || there.len() < 4 {
        return fail("Failed calibration - sensor not updating for each step");
    }
    let all: Vec<Seen> = there.iter().zip(&back).map(|(a, b)| both(*a, *b)).collect();
    let count: f64 = all.iter().map(|it| it.count).sum();
    let said = format!(
        "angle: stddev={:.3} ({:.3} forward / {:.3} reverse) in {count} queries",
        stray(&all),
        stray(&there),
        stray(&back),
    );
    let around = |it: f64| {
        let is = libm::fmod(it, 65_535.0);
        if is < 0.0 { is + 65_535.0 } else { is }
    };
    let mut angles: Vec<f64> = all.iter().map(|it| around(it.average)).collect();
    let falls = all[0].average > all[1].average;
    let first = angles.iter().enumerate().min_by(|(_, a), (_, b)| {
        let order = a.total_cmp(b);
        if falls { order.reverse() } else { order }
    });
    let first = first.map_or(0, |(i, _)| i & !3);
    angles.rotate_left(first);
    let angles: Vec<String> = angles.iter().map(|it| format!("{it:.1}")).collect();
    Ok((said, angles.join(",")))
}

/// The check that an MT6826S sends.
fn crc(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc: u8, _| {
            crc << 1 ^ if crc & 0x80 != 0 { 7 } else { 0 }
        })
    })
}

impl Macros {
    /// Whether that is one of these commands. If so, it is seen to.
    pub(crate) fn angles(&mut self, name: &str, line: &str) -> Result<bool, Error> {
        if !name.starts_with("ANGLE_") || self.known.angles.is_empty() {
            return Ok(false);
        }
        let chip = told(line, "CHIP")?;
        let mut all = self.known.angles.iter();
        let which = all.position(|it| {
            let is_its = it.section.split_whitespace().last() == Some(&*chip);
            is_its
                && match name {
                    "ANGLE_MEASURE" => true,
                    "ANGLE_CALIBRATE" => it.motor.is_some(),
                    "ANGLE_CHIP_CALIBRATE" => it.kind == "mt6826s",
                    "ANGLE_DEBUG_READ" => !["a1333", "as5047d"].contains(&it.kind),
                    "ANGLE_DEBUG_WRITE" => it.kind == "tle5012b",
                    _ => false,
                }
        });
        let Some(which) = which else {
            return fail(format!("The value '{chip}' is not valid for CHIP"));
        };
        let kind = self.known.angles[which].kind;
        let no = which as u8;
        let most = if kind == "tle5012b" { 0x30 } else { 0x155 };
        match name {
            "ANGLE_DEBUG_READ" => {
                let at = match kind {
                    "mt6816" => 0x83,
                    _ => whole(line, "REG", most)? as u16,
                };
                self.asks(
                    Want::Angler(no, at, None),
                    Asks::Angle(Angling::Reads(which, at)),
                );
            }
            "ANGLE_DEBUG_WRITE" => {
                let at = whole(line, "REG", most)? as u16;
                let to = whole(line, "VAL", 0xffff)? as u16;
                let then = Asks::Tells("Unable to write to tle5012b chip");
                self.asks(Want::Angler(no, at, Some(to)), then);
            }
            "ANGLE_MEASURE" => {
                let (tape, section) = (ANGLE_TAPE + no, self.known.angles[which].section.clone());
                match self.is_taped(tape) {
                    true => self.records(tape, &section, line)?,
                    // It has to be told first how it is to measure.
                    false => {
                        let then = Asks::Angle(Angling::Begins(which));
                        self.asks(Want::Angle(no, LOOKS), then);
                    }
                }
            }
            "ANGLE_CHIP_CALIBRATE" => {
                if self.known.angles[which].motor.is_none() {
                    self.says.say("stepper not defined");
                    return Ok(true);
                }
                self.says.say(
                    "MT6826S Run calibration sequence\n\
                     Motor will do 18+ rotations - ensure pulley is disconnected",
                );
                let then = Asks::Angle(Angling::Fast(which));
                self.asks(Want::Angler(no, FAST, None), then);
            }
            _ => {
                let motor = self.motor_of(which)?;
                let turning = Turning {
                    which,
                    align: 0.0,
                    seen: Vec::with_capacity(2 * motor.steps),
                    motor,
                };
                let motor = turning.motor.name.clone();
                let then = Asks::Angle(Angling::Turns(turning.into()));
                self.asks_of(Want::Turned(0), then, &motor);
            }
        }
        Ok(true)
    }

    fn motor_of(&self, which: usize) -> Result<Motor, Error> {
        let name = self.known.angles[which].motor.clone().unwrap_or_default();
        let number = |key| self.number(&name, key);
        let steps = number("full_steps_per_rotation").unwrap_or(200.0);
        let gears = self.gears(&name);
        let turn = number("rotation_distance").map(|far| far / gears);
        match (turn, number("microsteps")) {
            (Some(turn), Some(parts)) if (4.0..=400.0).contains(&steps) => Ok(Motor {
                name,
                steps: steps as usize,
                parts,
                turn,
            }),
            _ => fail(format!("Nobody knows how far a turn of {name} is")),
        }
    }

    /// Lines, and what a board is asked after them.
    fn asks_behind(&mut self, lines: &str, want: Want, then: Angling) {
        let [kind, a, b, c] = want.numbers();
        self.asks = Some(Asks::Angle(then));
        self.then(format!(
            "{lines}ASK_BOARD KIND={kind} A={a} B={b} C={c}\nASKED"
        ));
    }

    pub(crate) fn has_angled(&mut self, asked: Angling, got: Got) -> Result<(), Error> {
        match (asked, got) {
            (Angling::Turns(turning), got) => self.turns_on(*turning, got),
            (Angling::Reads(which, at), Got::Word(is)) => {
                self.says_angle(which, at, is);
                Ok(())
            }
            (Angling::Begins(which), Got::Angles(angles)) if angles.count > 0 => {
                let section = self.known.angles[which].section.clone();
                self.records(ANGLE_TAPE + which as u8, &section, "")
            }
            (Angling::Fast(which), Got::Word(is)) => {
                let rpm = (3200 >> (is >> 4 & 7)) + 1;
                let speed = f64::from(rpm) / 60.0;
                let motor = self.motor_of(which)?;
                // It is to turn evenly already when the chip is told.
                let after = 2.0 / speed + RESTS;
                let want = Want::Angler(which as u8, BEGINS, Some(0x5e));
                let [kind, a, b, c] = want.numbers();
                let lines = format!(
                    "ASK_BOARD KIND={kind} A={a} B={b} C={c} AFTER={after:.3}\n{}",
                    motor.turns((22.0 + speed) * motor.turn, speed * motor.turn),
                );
                let want = Want::Angler(which as u8, GOES, None);
                self.asks_behind(&lines, want, Angling::Goes(which, speed));
                Ok(())
            }
            (Angling::Goes(which, speed), Got::Word(is)) => {
                let is = is >> 6 & 3;
                self.says.say(&format!("Status: {}", goes(is)));
                match is {
                    1 => {
                        let motor = self.motor_of(which)?;
                        let lines = motor.turns(5.0 * motor.turn, speed * motor.turn);
                        let want = Want::Angler(which as u8, GOES, None);
                        self.asks_behind(&lines, want, Angling::Goes(which, speed));
                    }
                    2 => self.says.say("Calibration failed"),
                    3 => self.says.say("Calibration success, please poweroff sensor"),
                    _ => {}
                }
                Ok(())
            }
            (
                Angling::Begins(which)
                | Angling::Reads(which, _)
                | Angling::Fast(which)
                | Angling::Goes(which, _),
                _,
            ) => fail(format!(
                "Unable to query {} chip",
                self.known.angles[which].kind
            )),
        }
    }

    /// Goes on with `ANGLE_CALIBRATE`.
    fn turns_on(&mut self, mut now: Turning, got: Got) -> Result<(), Error> {
        let motor = &now.motor;
        let step = motor.turn / motor.steps as f64;
        let speed = step / STEP;
        let mut lines = String::new();
        match got {
            Got::Turned(at, _) => {
                now.align = f64::from(at) * step / motor.parts;
                // Several turns first, for a sensor that finds out itself how its magnet sits.
                for far in [
                    -(motor.turn + now.align),
                    2.0 * motor.turn,
                    -2.0 * motor.turn,
                    0.5 * motor.turn - step,
                ] {
                    lines += &motor.turns(far, speed);
                }
            }
            Got::Angles(Angles {
                count,
                average,
                strays,
                warm,
            }) if count > 0 => {
                self.known.angles[now.which].warm = warm;
                let mut average = f64::from(average);
                if let Some(last) = now.seen.last() {
                    // It goes on from there, and may go through zero.
                    let turns = libm::round((average - last.average) / 65_536.0);
                    average -= turns * 65_536.0;
                }
                now.seen.push(Seen {
                    count: count.into(),
                    average,
                    strays: strays.into(),
                });
                if now.seen.len() == motor.steps {
                    // From the other side.
                    lines += &motor.turns(0.5 * motor.turn, speed);
                    lines += &motor.turns(-0.5 * motor.turn + step, speed);
                }
            }
            Got::Angles(_) => return fail("Failed calibration - incomplete sensor data"),
            _ if now.seen.is_empty() => {
                return fail(format!("Driver phase not known for {}", motor.name));
            }
            _ => return fail("Failed calibration - incomplete sensor data"),
        }
        let count = now.seen.len();
        if count == 2 * motor.steps {
            lines += &motor.turns(0.5 * motor.turn + now.align, speed);
            self.then(lines);
            let seen: Vec<[f64; 3]> = now
                .seen
                .iter()
                .map(|it| [it.count, it.average, it.strays])
                .collect();
            let (said, angles) = settle(&seen)?;
            self.says.say(&said);
            let section = self.known.angles[now.which].section.to_string();
            self.finds(&section, "calibrate", angles);
            return Ok(());
        }
        let by = if count < motor.steps { step } else { -step };
        lines += &motor.turns(by, speed);
        lines += &format!("G4 P{}\n", RESTS * 1000.0);
        let want = Want::Angle(now.which as u8, LOOKS);
        self.asks_behind(&lines, want, Angling::Turns(now.into()));
        Ok(())
    }

    /// `ANGLE_DEBUG_READ`.
    fn says_angle(&mut self, which: usize, at: u16, is: u32) {
        let kind = self.known.angles[which].kind;
        let yes = |is: bool| u8::from(is);
        let said = match (kind, at) {
            ("tle5012b", _) => format!("ANGLE REG[{at:#04x}] = {is:#06x}"),
            ("mt6816", _) => {
                let angle = is >> 2;
                let turned = f64::from(angle * 360) / 16_384.0;
                format!(
                    "ANGLE REG[{at:#04x}] = {is:#06x}\nAngle {angle} ~ {turned:.2}\nNo Mag: {}\nParity: {} == {}",
                    is >> 1 & 1,
                    (is >> 1).count_ones() % 2,
                    is & 1
                )
            }
            (_, ANGLE) => {
                let all @ [high, low, state, check] = is.to_be_bytes();
                let angle = u32::from(high) << 7 | u32::from(low) >> 1;
                let turned = f64::from(angle * 360) / 32_768.0;
                format!(
                    "ANGLE REG[0x003] = {:#04x}\nANGLE REG[0x004] = {:#04x}\nAngle {angle} ~ {turned:.2}\n\
                     Weak Mag: {}\nUnder Voltage: {}\nCRC: {check:#04x} == {:#04x}",
                    angle >> 7,
                    angle << 1 & 0xff,
                    yes(state & 2 != 0),
                    yes(state & 4 != 0),
                    crc(&all[..3]),
                )
            }
            (_, FAST) => format!("GPIO_DS = {}\nAUTOCAL_FREQ = {}", is >> 7, is >> 4 & 7),
            (_, GOES) => format!("Status: {}", goes(is >> 6 & 3)),
            _ => format!("REG[{at:#06x}] = {is:#04x}"),
        };
        self.says.say(&said);
    }
}

fn goes(is: u32) -> &'static str {
    [
        "No Calibration",
        "Running Calibration",
        "Calibration Failed",
        "Calibration Successful",
    ][is as usize & 3]
}

impl Motor {
    fn turns(&self, by: f64, speed: f64) -> String {
        format!(
            "TURN_MOTOR STEPPER=\"{}\" DISTANCE={by:.6} VELOCITY={speed:.6}\n",
            self.name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn begins_with_the_lowest_and_counts_in_rounds_of_four() {
        // Eight steps, of which the third is the first after zero.
        let there = [
            49_152, 57_344, 65_536, 73_728, 81_920, 90_112, 98_304, 106_496,
        ];
        let mut seen: Vec<[f64; 3]> = there.map(|is| [10.0, f64::from(is), 4.0]).to_vec();
        seen.extend(
            there
                .iter()
                .rev()
                .map(|is| [10.0, f64::from(*is) + 2.0, 4.0]),
        );
        let (said, angles) = settle(&seen).unwrap();
        assert_eq!(
            said,
            "angle: stddev=2.236 (2.000 forward / 2.000 reverse) in 160 queries"
        );
        assert_eq!(
            angles,
            "49153.0,57345.0,2.0,8194.0,16386.0,24578.0,32770.0,40962.0"
        );
        seen[3] = seen[2];
        assert!(settle(&seen).is_err());
    }
}
