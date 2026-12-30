// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2025  Kevin O'Connor <kevin@koconnor.net>
//
// What these do is Klipper's, from klippy/extras/output_pin.py, fan_generic.py, heater_fan.py,
// controller_fan.py, temperature_fan.py, led.py and servo.py (https://www.klipper3d.org),
// rewritten in Rust.

//! What a machine has besides what every machine has: more fans, pins, lights, servos, heaters
//! and sensors, each a section of its own in `printer.cfg` with a name that people give it.
//!
//! A pin is one of the board's spare ones ([`SPARE_PINS`]) by its number: `gpio56`.

use crate::heat::HEAT_STEP;
use crate::{Fan, FanConfig, Trouble, Words};

/// The board's pins that a `printer.cfg` may give something to do, by their numbers:
/// `firmware/src/board.rs` has them too. The first [`LASER_PINS`] are a laser's if there is one,
/// and the last are [`BLTOUCH_PIN`], [`PROBE_PIN`] and [`FILAMENT_PIN`].
pub const SPARE_PINS: [u8; 9] = [55, 54, 56, 57, 1, 49, BLTOUCH_PIN, PROBE_PIN, FILAMENT_PIN];
/// See [`SPARE_PINS`]: the air at its lens, what draws the fumes off, its lid, its cooling,
/// whether it may light, and how much it does.
pub const LASER_PINS: usize = 6;
/// The control wire of a `[bltouch]`, if there is one.
pub const BLTOUCH_PIN: u8 = 9;
/// What feels the bed, if there is anything.
pub const PROBE_PIN: u8 = 8;
/// The filament's switch or wheel, if there is one.
pub const FILAMENT_PIN: u8 = 7;
/// Those of [`SPARE_PINS`] that can tell a voltage: for thermistors, with a resistor to their
/// supply.
pub const SENSE_PINS: [u8; 2] = [54, 55];
/// The one for lights in a chain, whose colours are told to them one after the other. The
/// board's own light is on it too, and is as the first of them.
pub const CHAIN_PIN: u8 = 42;

/// The most of these that a machine has.
pub const EXTRAS: usize = 24;
/// The most pins that they have: some are several pins that do the same.
pub const SLOTS: usize = 24;
/// The nozzle, the bed, and one for each of [`SENSE_PINS`], whose sensor is there. From
/// [`BOARD_SENSORS`] on it is on a board of the machine's own.
pub const HEATERS: usize = BOARD_SENSORS + 8;
/// See [`HEATERS`].
pub const BOARD_SENSORS: usize = 2 + SENSE_PINS.len();
/// All of those have a sensor, and the chip has one for itself, the last.
pub const SENSORS: usize = HEATERS + 1;
// They are told apart by bits of a `u16`, and all fans by those of a `u32`.
const _: () = assert!(SENSORS <= 16 && EXTRAS + 2 <= 32);
/// The chip's own.
pub const CHIP: usize = HEATERS;

/// One or several pins that do the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// Their numbers, as bits.
    pub pins: u64,
    /// Those of them that are low for on.
    pub inverted: u64,
    /// How long one round takes in which it is on for a share of the time, in microseconds.
    pub cycle: u32,
    /// Whether it tells a servo where to go: how long it is on has to be exact.
    pub servo: bool,
}

/// What a pin is to do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    /// The share of the time that it is on, from 0 to 1.
    pub share: f32,
    /// How long one round takes, in microseconds.
    pub cycle: u32,
}

/// What has a fan go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    /// `[fan_generic]`: whoever says so.
    Asked,
    /// `[heater_fan]`: these heaters, as bits, are on or hotter than that, °C.
    Heaters(u16, f32),
    /// `[controller_fan]`: the motors hold or these heaters are on, or did or were at most so
    /// many seconds ago. Then it goes this fast.
    Motors(u16, f32, u32),
    /// `[temperature_fan]`: it cools.
    Cools(Cooling),
}

/// `[temperature_fan]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cooling {
    /// The sensor.
    pub sensor: u8,
    /// How warm it may be, °C.
    pub target: f32,
    /// How cold and how hot it can be, °C. Anything else is wrong.
    pub range: [f32; 2],
    /// How fast the fan goes at least when it does, and at most.
    pub speed: [f32; 2],
    /// `pid_kp`, `pid_ki`, `pid_kd` and `pid_deriv_time`, or how far it goes past the target
    /// before the fan is switched.
    pub control: Control,
}

/// See [`Cooling::control`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum Control {
    Pid([f32; 4]),
    Watermark(f32),
}

/// What it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// A fan on this slot, how fast it goes when it does, and when.
    Fan(u8, FanConfig, f32, Rule),
    /// `[output_pin]`: a slot, what of it is all, whether it can be on for a share of the time,
    /// and what it is at first and once the machine has stopped.
    Pin(u8, f32, bool, [f32; 2]),
    /// `[led]`: red, green, blue and white, if they are there, and what they are at first.
    Light([Option<u8>; 4], [f32; 4]),
    /// `[neopixel]`: how many there are, in which order each wants its colours, and what they
    /// are at first.
    /// Whether they are on this chip's own pin for that comes last.
    Chain(u16, Order, [f32; 4], bool),
    /// `[servo]`: a slot, its shortest and longest pulse, how far that takes it, and its first
    /// pulse, in seconds.
    Servo(u8, [f32; 2], f32, f32),
    /// `[heater_generic]`: one of [`HEATERS`], and the slot that heats it.
    Heater(u8, u8),
    /// `[temperature_sensor]`: one of [`SENSORS`], and what it can say.
    Sensor(u8, [f32; 2]),
}

/// In which order a light takes its colours: numbers of red, green, blue and white.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order(pub [u8; 4], pub u8);

/// A section and what it says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extra {
    /// Of its name.
    pub mark: u64,
    /// What it is.
    pub what: What,
}

/// All that a machine has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extras {
    /// In the order of `printer.cfg`: [`is_extra`].
    pub all: [Option<Extra>; EXTRAS],
    /// The pins.
    pub slots: [Option<Slot>; SLOTS],
}

impl Extras {
    /// Nothing.
    pub const NONE: Self = Self {
        all: [None; EXTRAS],
        slots: [None; SLOTS],
    };

    /// The lights in a chain on this chip's pin, if there are any: how many, and in which order they want their
    /// colours.
    pub fn chain(&self) -> Option<(u16, Order)> {
        self.all
            .iter()
            .flatten()
            .find_map(|extra| match extra.what {
                What::Chain(count, order, _, true) => Some((count, order)),
                _ => None,
            })
    }
}

/// The sections that are counted for the place of something in [`Extras::all`], by what comes
/// before their names.
pub const KINDS: [&str; 17] = [
    "fan_generic",
    "heater_fan",
    "controller_fan",
    "temperature_fan",
    "output_pin",
    "pwm_tool",
    "pwm_cycle_time",
    "led",
    "neopixel",
    "dotstar",
    "pca9533",
    "pca9632",
    "servo",
    "heater_generic",
    "temperature_sensor",
    // What says how warm a coil is that feels the bed.
    "temperature_probe",
    // The heater of another print head: `[extruder1]`.
    "extruder",
];

/// Whether a section is one of these, and if so of which kind and name. The nozzle's own fan is
/// known already, and is one as well.
pub fn is_extra(section: &str) -> Option<(&'static str, &str)> {
    if section
        .strip_prefix("extruder")
        .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    {
        return Some(("extruder", section));
    }
    // There is one, and it needs no name.
    if section == "z_thermal_adjust" {
        return Some(("temperature_sensor", section));
    }
    let (kind, name) = section.split_once(char::is_whitespace)?;
    let kind = KINDS.into_iter().find(|known| *known == kind)?;
    Some((kind, name.trim()))
}

/// The sections of a `printer.cfg` that are one of these, whole, in the order of
/// [`Extras::all`].
pub fn extra_sections(text: &str) -> impl Iterator<Item = &str> {
    let sections = move || {
        let heads = text.lines().filter_map(|line| line.strip_prefix('['));
        heads.filter_map(|head| Some(head.split_once(']')?.0.trim()))
    };
    // One that is there twice is one.
    let first = move |name: &str| sections().position(|other| other == name);
    let all = sections().enumerate();
    let all = all.filter(move |(i, name)| is_extra(name).is_some() && first(name) == Some(*i));
    all.map(|(_, name)| name)
}

/// What `SET_PIN` and the like say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    /// How fast, how much, or how far, and the colours of a light. A pin's round takes so many
    /// microseconds from now on, if that is not zero.
    To([f32; 4], u32),
    /// How warm something may be, and how fast its fan goes at least and at most.
    Cool(f32, Option<f32>, Option<f32>),
    /// The colour of one light of a chain, or of all if that is zero, and whether they are to
    /// see to it now.
    Colour(u16, [u8; 4], bool),
}

/// See [`Set::Colour`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colour {
    /// Which of [`Extras::all`] the chain is that it is in.
    pub thing: u8,
    /// Which light, from one on, or zero for all.
    pub light: u16,
    /// Red, green, blue and white.
    pub colour: [u8; 4],
    /// Whether they are to show it now, with all that they were told before.
    pub shows: bool,
}

impl Colour {
    /// Dark, and nobody is to see to it.
    pub const NONE: Self = Self {
        thing: 0,
        light: 0,
        colour: [0; 4],
        shows: false,
    };
}

/// What each of them is doing.
#[derive(Clone, Copy, Debug)]
struct Now {
    /// What it was told: see [`Set::To`].
    to: [f32; 4],
    cycle: u32,
    fan: Fan,
    /// How fast one goes, whoever says so, and what it gets for that.
    goes: [f32; 2],
    cooler: Cooler,
    /// Seconds since a `[controller_fan]` had a reason to go.
    rests: f32,
}

/// Klipper's `ControlPID` of `temperature_fan.py`, and its `ControlBangBang`.
#[derive(Clone, Copy, Debug)]
struct Cooler {
    target: f32,
    speed: [f32; 2],
    warm: bool,
    before: f32,
    slope: f32,
    sum: f32,
    since: f32,
    /// What the fan was told last, and how long that is good for.
    told: f32,
    good_for: f32,
}

/// How warm it is where nobody has looked yet, °C.
const AMBIENT_TEMP: f32 = 25.0;
const PID_PARAM_BASE: f32 = 255.0;

impl Cooler {
    fn step(&mut self, cooling: &Cooling, temp: f32) -> f32 {
        let [least, most] = self.speed;
        let mut speed = match cooling.control {
            Control::Watermark(delta) => {
                if self.warm && temp >= self.target + delta {
                    self.warm = false;
                } else if !self.warm && temp <= self.target - delta {
                    self.warm = true;
                }
                if self.warm { 0.0 } else { most }
            }
            Control::Pid([kp, ki, kd, over]) => {
                let [kp, ki, kd] = [kp, ki, kd].map(|k| k / PID_PARAM_BASE);
                let change = temp - self.before;
                let slope = match self.since >= over {
                    true => change / self.since,
                    false => (self.slope * (over - self.since) + change) / over,
                };
                let error = self.target - temp;
                let most_sum = if ki > 0.0 { cooling.speed[1] / ki } else { 0.0 };
                let sum = (self.sum + error * self.since).clamp(0.0, most_sum);
                let wanted = kp * error + ki * sum - kd * slope;
                let bounded = wanted.clamp(0.0, most);
                (self.before, self.slope, self.since) = (temp, slope, HEAT_STEP);
                if wanted == bounded {
                    self.sum = sum;
                }
                least.max(most - bounded)
            }
        };
        if speed <= 0.0 || self.target <= 0.0 {
            speed = 0.0;
        } else if speed < least {
            speed = least;
        }
        self.good_for -= HEAT_STEP;
        // A small change is not worth it, but every now and then.
        let small = (speed - self.told).abs() < 0.05;
        if !((self.good_for > 0.0 || self.told == 0.0) && small) {
            (self.told, self.good_for) = (speed, HEAT_STEP + 3.75);
        }
        self.told
    }
}

/// How the rest of the machine is, for what goes by that.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Around {
    /// How hot each heater is meant to be, and what each sensor says, °C.
    pub(crate) targets: [f32; HEATERS],
    pub(crate) temps: [f32; SENSORS],
    pub(crate) holds: bool,
    /// Whether everything is off as something is wrong.
    pub(crate) stopped: bool,
    /// Whether there are new temperatures.
    pub(crate) looked: bool,
}

/// Lights that were told a colour and have not heard yet.
const COLOURS: usize = 16;

/// Everything of [`Extras`], at work.
#[derive(Clone, Debug)]
pub(crate) struct Works {
    now: [Now; EXTRAS],
    colours: [Colour; COLOURS],
    waiting: usize,
}

impl Works {
    pub(crate) fn new(config: &Extras) -> Self {
        let now = config.all.map(|extra| {
            let what = extra.map(|extra| extra.what);
            let to = match what {
                Some(What::Pin(_, _, _, [start, _])) => [start, 0.0, 0.0, 0.0],
                Some(What::Light(_, start) | What::Chain(_, _, start, _)) => start,
                Some(What::Servo(.., start)) => [start / SERVO, 0.0, 0.0, 0.0],
                _ => [0.0; 4],
            };
            let (fan, rule) = match what {
                Some(What::Fan(_, fan, _, rule)) => (fan, rule),
                _ => (FanConfig::USUAL, Rule::Asked),
            };
            let cooling = match rule {
                Rule::Cools(cooling) => Some(cooling),
                _ => None,
            };
            Now {
                to,
                cycle: 0,
                fan: Fan::new(fan),
                goes: [0.0; 2],
                cooler: Cooler {
                    target: cooling.map_or(0.0, |c| c.target),
                    speed: cooling.map_or([0.0; 2], |c| c.speed),
                    warm: false,
                    before: AMBIENT_TEMP,
                    slope: 0.0,
                    sum: 0.0,
                    // Klipper takes the time since its board started, as if it had been as warm
                    // or cold for all of it.
                    since: HEAT_STEP,
                    told: 0.0,
                    good_for: 0.0,
                },
                // As Klipper has it: it goes on for that long only once something was on.
                rests: match rule {
                    Rule::Motors(_, _, rests) => rests as f32,
                    _ => 0.0,
                },
            }
        });
        let mut new = Self {
            now,
            colours: [Colour::default(); COLOURS],
            waiting: 0,
        };
        for (thing, extra) in config.all.iter().enumerate() {
            if let Some(Extra {
                what: What::Chain(_, _, start, _),
                ..
            }) = extra
            {
                new.say(Colour {
                    thing: thing as u8,
                    light: 0,
                    colour: start.map(byte),
                    shows: true,
                });
            }
        }
        new
    }

    fn find(
        &self,
        config: &Extras,
        words: &Words<'_>,
        key: &str,
        is: impl Fn(&What) -> bool,
    ) -> Found {
        let mut any = false;
        let mark = words.value(key).map(|name| name.mark());
        for (i, extra) in config.all.iter().enumerate() {
            let Some(extra) = extra.as_ref().filter(|extra| is(&extra.what)) else {
                continue;
            };
            any = true;
            if Some(extra.mark) == mark {
                return Ok(Some((i as u8, extra.what)));
            }
        }
        // Klipper knows the command only if there is something that it is for.
        match any {
            true => Err(Trouble::CannotDo),
            false => Ok(None),
        }
    }

    /// One of the heaters or sensors, as `HEATER=` and `SENSOR=` have it.
    pub(crate) fn sensor(&self, config: &Extras, name: &str, only_heaters: bool) -> Option<usize> {
        let is = |what: &What| match *what {
            What::Heater(at, _) => Some(("heater_generic", at)),
            What::Sensor(at, _) if !only_heaters => {
                let kind = match name.split_once(' ') {
                    Some(("temperature_probe", _)) => "temperature_probe",
                    _ => "temperature_sensor",
                };
                Some((kind, at))
            }
            What::Fan(.., Rule::Cools(cooling)) if !only_heaters => {
                Some(("temperature_fan", cooling.sensor))
            }
            _ => None,
        };
        config.all.iter().flatten().find_map(|extra| {
            let (kind, at) = is(&extra.what)?;
            let bare = match name.split_once(' ') {
                Some((of, name)) if of == kind => name.trim(),
                Some(_) => return None,
                None if only_heaters || kind == "heater_generic" => name,
                None => return None,
            };
            (Words::mark(bare.as_bytes()) == extra.mark).then_some(at as usize)
        })
    }

    /// What a command has one of them do, if it is one of these.
    pub(crate) fn read(
        &self,
        config: &Extras,
        words: &Words<'_>,
    ) -> Result<Option<(u8, Set)>, Trouble> {
        let sound = || words.check().map_err(|_| Trouble::Unreadable);
        let number = |key: &str| match words.number(key) {
            Ok(number) => Ok(number.map(|number| number as f32)),
            Err(_) => Err(Trouble::Unreadable),
        };
        let within = |key: &str, most: f32| match number(key)? {
            Some(number) if !(0.0..=most).contains(&number) => Err(Trouble::CannotDo),
            number => Ok(number),
        };
        let alone = |value: f32, cycle: u32| Set::To([value, 0.0, 0.0, 0.0], cycle);
        Ok(if words.is("SET_FAN_SPEED") {
            let is = |what: &What| matches!(what, What::Fan(.., Rule::Asked));
            let Some((at, _)) = self.find(config, words, "FAN", is)? else {
                return Ok(None);
            };
            sound()?;
            let speed = number("SPEED")?.ok_or(Trouble::Unreadable)?;
            if speed < 0.0 {
                return Err(Trouble::CannotDo);
            }
            Some((at, alone(speed, 0)))
        } else if words.is("SET_PIN") {
            let found = self.find(config, words, "PIN", |what| matches!(what, What::Pin(..)))?;
            let Some((at, What::Pin(_, scale, shares, _))) = found else {
                return Ok(None);
            };
            sound()?;
            let value = within("VALUE", scale)?.ok_or(Trouble::Unreadable)? / scale;
            if !shares && value != 0.0 && value != 1.0 {
                return Err(Trouble::CannotDo);
            }
            let cycle = within("CYCLE_TIME", 10.0)?.map_or(0, |s| (s * 1e6) as u32);
            Some((at, alone(value, cycle)))
        } else if words.is("SET_SERVO") {
            let found = self.find(config, words, "SERVO", |what| {
                matches!(what, What::Servo(..))
            })?;
            let Some((at, What::Servo(_, [least, most], angle, _))) = found else {
                return Ok(None);
            };
            sound()?;
            let pulse = match number("WIDTH")? {
                Some(0.0) => 0.0,
                Some(width) => width.clamp(least, most),
                None => {
                    let to = number("ANGLE")?.ok_or(Trouble::Unreadable)?;
                    least + to.clamp(0.0, angle) * (most - least) / angle
                }
            };
            Some((at, alone(pulse / SERVO, 0)))
        } else if words.is("SET_LED") {
            let is = |what: &What| matches!(what, What::Light(..) | What::Chain(..));
            let Some((at, what)) = self.find(config, words, "LED", is)? else {
                return Ok(None);
            };
            sound()?;
            let mut colour = [0.0; 4];
            for (to, key) in colour.iter_mut().zip(["RED", "GREEN", "BLUE", "WHITE"]) {
                *to = within(key, 1.0)?.unwrap_or(0.0);
            }
            let light = number("INDEX")?;
            let count = match what {
                What::Chain(count, ..) => count,
                _ => 1,
            };
            if light.is_some_and(|i| !(1.0..=f32::from(count)).contains(&i) || i % 1.0 != 0.0) {
                return Err(Trouble::CannotDo);
            }
            let shows = number("TRANSMIT")?.is_none_or(|shows| shows != 0.0);
            let set = match what {
                What::Chain(..) => {
                    Set::Colour(light.map_or(0, |i| i as u16), colour.map(byte), shows)
                }
                _ => Set::To(colour, 0),
            };
            Some((at, set))
        } else if words.is("SET_TEMPERATURE_FAN_TARGET") {
            let is = |what: &What| matches!(what, What::Fan(.., Rule::Cools(_)));
            let found = self.find(config, words, "TEMPERATURE_FAN", is)?;
            let Some((at, What::Fan(.., Rule::Cools(cooling)))) = found else {
                return Ok(None);
            };
            sound()?;
            let target = number("TARGET")?.unwrap_or(cooling.target);
            let [cold, hot] = cooling.range;
            let speeds = (within("MIN_SPEED", 1.0)?, within("MAX_SPEED", 1.0)?);
            let now = self.now[at as usize].cooler.speed;
            let least = speeds.0.unwrap_or(now[0]);
            let most = speeds.1.unwrap_or(now[1]);
            if (target != 0.0 && !(cold..=hot).contains(&target)) || least > most {
                return Err(Trouble::CannotDo);
            }
            Some((at, Set::Cool(target, speeds.0, speeds.1)))
        } else {
            None
        })
    }

    /// What a person tells something, in its own numbers, unless it cannot be told that. Heaters
    /// are not its business.
    pub(crate) fn told(what: &What, to: [f32; 4]) -> Option<Set> {
        let whole = |most: f32| (0.0..=most).contains(&to[0]);
        let shares = to.iter().all(|v| (0.0..=1.0).contains(v));
        let alone = |value: f32| Set::To([value, 0.0, 0.0, 0.0], 0);
        Some(match *what {
            What::Fan(.., Rule::Asked) if whole(1.0) => alone(to[0]),
            What::Fan(.., Rule::Cools(cooling)) => {
                let [cold, hot] = cooling.range;
                let can = to[0] == 0.0 || (cold..=hot).contains(&to[0]);
                can.then_some(Set::Cool(to[0], None, None))?
            }
            What::Pin(_, scale, shares, _) if whole(scale) => {
                let to = to[0] / scale;
                (shares || to == 0.0 || to == 1.0).then_some(alone(to))?
            }
            What::Servo(_, [least, most], angle, _) if whole(angle) => {
                alone((least + to[0] * (most - least) / angle) / SERVO)
            }
            What::Light(..) if shares => Set::To(to, 0),
            What::Chain(..) if shares => Set::Colour(0, to.map(byte), true),
            _ => return None,
        })
    }

    /// Has one of them do that.
    pub(crate) fn set(&mut self, at: usize, set: Set) {
        let Some(now) = self.now.get_mut(at) else {
            return;
        };
        match set {
            Set::To(to, cycle) => {
                now.to = to;
                if cycle > 0 {
                    now.cycle = cycle;
                }
            }
            Set::Cool(target, least, most) => {
                now.cooler.target = target;
                let [was_least, was_most] = now.cooler.speed;
                now.cooler.speed = [least.unwrap_or(was_least), most.unwrap_or(was_most)];
            }
            Set::Colour(light, colour, shows) => self.say(Colour {
                thing: at as u8,
                light,
                colour,
                shows,
            }),
        }
    }

    fn say(&mut self, colour: Colour) {
        // Nobody has listened for a while if there is no room.
        if let Some(free) = self.colours.get_mut(self.waiting) {
            *free = colour;
            self.waiting += 1;
        }
    }

    /// What a light is told next: one of those on this chip's pin, or of the others.
    pub(crate) fn colour(&mut self, config: &Extras, here: bool) -> Option<Colour> {
        let is_it = |colour: &Colour| {
            let extra = config.all.get(usize::from(colour.thing));
            let extra = extra.and_then(Option::as_ref);
            extra.is_some_and(|extra| matches!(extra.what, What::Chain(.., is) if is == here))
        };
        let at = self.colours[..self.waiting].iter().position(is_it)?;
        let first = self.colours[at];
        self.colours[at..].rotate_left(1);
        self.waiting -= 1;
        Some(first)
    }

    /// What each pin does from now on. To be called every `ms` milliseconds, and `power` is
    /// what the heaters get. `sees_to` is how fast a fan goes that sees to that itself.
    pub(crate) fn tick(
        &mut self,
        config: &Extras,
        ms: u32,
        around: &Around,
        power: &[f32; HEATERS],
        sees_to: impl Fn(usize) -> Option<f32>,
    ) -> [Level; SLOTS] {
        let mut levels = [Level::default(); SLOTS];
        let slots = config.slots;
        let mut put = |slot: u8, share: f32, cycle: u32| {
            if let Some((level, Some(slot))) = levels
                .get_mut(slot as usize)
                .zip(slots.get(slot as usize).copied())
            {
                let cycle = if cycle > 0 { cycle } else { slot.cycle };
                *level = Level { share, cycle };
            }
        };
        for (i, (extra, now)) in config.all.iter().zip(&mut self.now).enumerate() {
            let Some(extra) = extra else { continue };
            match extra.what {
                What::Fan(slot, fan, speed, rule) => {
                    let itself = sees_to(i).filter(|goes| !around.stopped || *goes >= 1.0);
                    let goes = match rule {
                        Rule::Asked if itself.is_some() => itself.unwrap_or(0.0),
                        _ if around.stopped && fan.stopped.is_some() => fan.stopped.unwrap_or(0.0),
                        Rule::Asked if around.stopped => 0.0,
                        Rule::Asked => now.to[0],
                        // Those that keep something cool go on.
                        _ if around.stopped => 1.0,
                        Rule::Heaters(which, above) => {
                            let warm = (0..HEATERS).any(|i| {
                                which & (1 << i) != 0
                                    && (around.targets[i] > 0.0 || around.temps[i] > above)
                            });
                            if warm { speed } else { 0.0 }
                        }
                        Rule::Motors(which, idle, rests) => {
                            let on = |i: usize| which & (1 << i) != 0 && around.targets[i] > 0.0;
                            if around.holds || (0..HEATERS).any(on) {
                                now.rests = 0.0;
                                speed
                            } else if now.rests < rests as f32 {
                                now.rests += ms as f32 / 1000.0;
                                idle
                            } else {
                                0.0
                            }
                        }
                        Rule::Cools(cooling) => match around.looked {
                            true => now
                                .cooler
                                .step(&cooling, around.temps[cooling.sensor as usize]),
                            false => now.cooler.told,
                        },
                    };
                    now.to[0] = match rule {
                        Rule::Asked => now.to[0],
                        _ => goes,
                    };
                    now.goes = [goes, now.fan.step(goes, ms)];
                    put(slot, now.goes[1], 0);
                }
                What::Pin(slot, _, _, [_, stopped]) => {
                    if around.stopped {
                        now.to[0] = stopped;
                    }
                    put(slot, now.to[0], now.cycle);
                }
                What::Light(slots, _) => {
                    if around.stopped {
                        now.to = [0.0; 4];
                    }
                    for (slot, to) in slots.into_iter().zip(now.to) {
                        if let Some(slot) = slot {
                            put(slot, to, 0);
                        }
                    }
                }
                What::Servo(slot, ..) => {
                    if around.stopped {
                        now.to[0] = 0.0;
                    }
                    put(slot, now.to[0], 0);
                }
                What::Heater(heater, slot) => put(slot, power[heater as usize], 0),
                What::Chain(..) | What::Sensor(..) => {}
            }
        }
        levels
    }

    /// What each of them is at, for people and macros: how fast, how much, how hot, or its
    /// colour; what it is meant to be, or how white; and how fast or hard it goes for that.
    pub(crate) fn says(
        &self,
        config: &Extras,
        around: &Around,
        power: &[f32; HEATERS],
    ) -> [[f32; 3]; EXTRAS] {
        let mut out = [[0.0; 3]; EXTRAS];
        for ((out, extra), now) in out.iter_mut().zip(&config.all).zip(&self.now) {
            let Some(extra) = extra else { continue };
            *out = match extra.what {
                What::Fan(.., Rule::Cools(cooling)) => {
                    let temp = around.temps[cooling.sensor as usize];
                    [temp, now.cooler.target, now.to[0]]
                }
                What::Fan(..) => [now.goes[0], 0.0, 0.0],
                What::Servo(..) => [now.to[0], 0.0, 0.0],
                What::Pin(_, scale, ..) => [now.to[0] * scale, 0.0, 0.0],
                What::Light(..) => {
                    let [red, green, blue, _] = now.to.map(|v| f32::from(byte(v)));
                    [red * 65_536.0 + green * 256.0 + blue, now.to[3], 0.0]
                }
                What::Chain(..) => [0.0; 3],
                What::Heater(at, _) => {
                    let at = at as usize;
                    [around.temps[at], around.targets[at], power[at]]
                }
                What::Sensor(at, _) => [around.temps[at as usize], 0.0, 0.0],
            };
        }
        out
    }

    /// What a fan gets.
    pub(crate) fn gets(&self, i: usize) -> f32 {
        self.now[i].goes[1]
    }

    /// What each sensor that is nobody's heater can say, °C.
    pub(crate) fn ranges(&self, config: &Extras) -> [Option<[f32; 2]>; SENSORS] {
        let mut out = [None; SENSORS];
        for extra in config.all.iter().flatten() {
            let (at, range) = match extra.what {
                What::Sensor(at, range) => (at, range),
                What::Fan(.., Rule::Cools(cooling)) => (cooling.sensor, cooling.range),
                _ => continue,
            };
            out[at as usize] = Some(range);
        }
        out
    }
}

type Found = Result<Option<(u8, What)>, Trouble>;

/// How often a servo is told where to go, in seconds.
pub(crate) const SERVO: f32 = 0.02;

fn byte(share: f32) -> u8 {
    (share * 255.0 + 0.5) as u8
}
