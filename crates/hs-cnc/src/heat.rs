// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2025  Kevin O'Connor <kevin@koconnor.net>
//
// The control and the checks are Klipper's, from klippy/extras/heaters.py,
// verify_heater.py, adc_temperature.py and pid_calibrate.py (https://www.klipper3d.org), rewritten
// in Rust.

//! Heaters, controlled and checked as Klipper does.
//!
//! The settings have Klipper's names, units and defaults, so that they can be
//! copied from the `[extruder]`, `[heater_bed]` and `[verify_heater]` sections
//! of a `printer.cfg`.

/// Seconds between two looks at a heater.
pub const HEAT_STEP: f32 = 0.3;
/// Readings out of range, one after another, that are a fault.
const RANGE_CHECK_COUNT: u8 = 4;
/// What the PID settings are parts of.
const PID_PARAM_BASE: f32 = 255.0;
/// Seconds over which readings are smoothed, if nothing else is said.
pub const SMOOTH_TIME: f32 = 1.0;
/// This near the target, °C, and changing no faster than the next, °C a second,
/// a heater has settled.
const PID_SETTLE_DELTA: f32 = 1.0;
const PID_SETTLE_SLOPE: f32 = 0.1;

/// How a heater behaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaterConfig {
    /// A sensor that reads less, °C, is broken.
    pub min_temp: f32,
    /// Hottest it may be, and be asked to be, °C.
    pub max_temp: f32,
    /// The most power to give it, from 0 to 1.
    pub max_power: f32,
    /// Power for each degree short, in 255ths.
    pub pid_kp: f32,
    /// Power for each degree short, for each second, in 255ths.
    pub pid_ki: f32,
    /// Power taken off for each degree a second of rise, in 255ths.
    pub pid_kd: f32,
    /// Instead of all that, all of the power until it is this much above its target,
    /// °C, and none until it is as much below: Klipper's `control: watermark`.
    pub max_delta: Option<f32>,
    /// Instead of all that, something else sees to it that it gets as hot as it is told to:
    /// [`Outputs::bed`](crate::Outputs::bed). Here it is only watched.
    pub is_told: bool,
    /// How often its sensor says something, in seconds, if that is less often than [`HEAT_STEP`].
    pub every: f32,
    /// Over how long its readings are smoothed, in seconds: [`SMOOTH_TIME`].
    pub smooth_time: f32,
    /// How it is watched.
    pub verify: Verify,
}

/// How to notice that a heater does not do what it should.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Verify {
    /// How much it may collect of being further than `hysteresis` below its
    /// target, in °C times seconds.
    pub max_error: f32,
    /// While heating up it has to gain `heating_gain` in this many seconds.
    pub check_gain_time: f32,
    /// This near its target it is as good as there, °C.
    pub hysteresis: f32,
    /// See `check_gain_time`, °C.
    pub heating_gain: f32,
}

impl Verify {
    /// For a nozzle.
    pub const NOZZLE: Self = Self {
        max_error: 120.0,
        check_gain_time: 20.0,
        hysteresis: 5.0,
        heating_gain: 2.0,
    };
    /// For a bed, which is slower.
    pub const BED: Self = Self {
        check_gain_time: 60.0,
        ..Self::NOZZLE
    };
}

/// What can be wrong with a heater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeatFault {
    /// The sensor reads nothing, or less than it ever should: unplugged.
    Sensor,
    /// Hotter than it may ever be, or its sensor is shorted.
    TooHot,
    /// On, and not getting hotter: the heater or the sensor has come loose.
    NotHeating,
    /// It was hot and is losing it.
    LosingHeat,
}

/// How far a heater goes below its target and back while its settings are worked out,
/// °C: Klipper's `TUNE_PID_DELTA`.
const TUNE_PID_DELTA: f32 = 2.5;
/// How often it goes past where it is switched until that is known well enough.
const PEAKS: usize = 12;
/// The coolest that they are worked out for, °C, and how far that has to be below the
/// hottest allowed.
const TUNE_LOWEST: f32 = 40.0;
const TUNE_ABOVE: f32 = 10.0;
/// Longer than that, in seconds, it does not go on: something is odd.
const TUNE_LONGEST: f32 = 5400.0;

/// Finds out how a heater behaves, by switching it on and off around its target and
/// looking how far past it goes: `ControlAutoTune` of Klipper's `pid_calibrate.py`.
#[derive(Clone, Copy, Debug)]
struct Tuner {
    target: f32,
    time: f32,
    heating: bool,
    peak: (f32, f32),
    /// When it was hottest or coldest, in seconds, and how hot, °C. It may take one
    /// more than [`PEAKS`], as it ends with the heater off.
    peaks: [(f32, f32); PEAKS + 1],
    count: usize,
}

impl Tuner {
    fn new(target: f32) -> Self {
        Self {
            target,
            time: 0.0,
            heating: false,
            peak: (0.0, 0.0),
            peaks: [(0.0, 0.0); PEAKS + 1],
            count: 0,
        }
    }

    /// Takes a reading. Answers with what the heater is asked to be from now on, °C.
    fn step(&mut self, temp: f32, target: f32, passed: f32) -> f32 {
        self.time += passed;
        let mut now = target;
        if self.heating && temp >= target {
            self.turn(false);
            now = self.target - TUNE_PID_DELTA;
        } else if !self.heating && temp <= target {
            self.turn(true);
            now = self.target;
        }
        let further = if self.heating {
            temp < self.peak.1
        } else {
            temp > self.peak.1
        };
        if further {
            self.peak = (self.time, temp);
        }
        now
    }

    fn turn(&mut self, on: bool) {
        self.heating = on;
        if let Some(peak) = self.peaks.get_mut(self.count) {
            *peak = self.peak;
            self.count += 1;
        }
        self.peak.1 = if on { f32::MAX } else { f32::MIN };
    }

    fn is_done(&self) -> bool {
        !self.heating && self.count >= PEAKS
    }

    /// `pid_kp`, `pid_ki` and `pid_kd`.
    fn result(&self, max_power: f32) -> [f32; 3] {
        let cycle = |at: usize| self.peaks[at].0 - self.peaks[at - 2].0;
        let mut order = [0; PEAKS + 1];
        let mut count = 0;
        for at in 4..self.count {
            order[count] = at;
            count += 1;
        }
        // Of two that are as long, the first is first.
        order[..count]
            .sort_unstable_by_key(|at| (libm::roundf(cycle(*at) / HEAT_STEP) as i32, *at));
        let at = order[count / 2];
        // Åström and Hägglund's way to find how much power makes it swing by itself
        // and how fast, and Ziegler and Nichols's to make settings of that.
        let amplitude = 0.5 * (self.peaks[at].1 - self.peaks[at - 1].1).abs();
        let ku = 4.0 * 0.5 * max_power / (core::f32::consts::PI * amplitude);
        let tu = cycle(at);
        let kp = 0.6 * ku * PID_PARAM_BASE;
        [kp, kp / (0.5 * tu), kp * 0.125 * tu]
    }
}

/// Keeps one heater at its target.
#[derive(Clone, Copy, Debug)]
pub struct Heater {
    config: HeaterConfig,
    target: f32,
    tuner: Option<Tuner>,
    tuned: Option<[f32; 3]>,
    smoothed: f32,
    /// Whether there has been a good reading.
    seen: bool,
    /// What was read before that, if that cannot be, °C.
    odd: Option<f32>,
    out_of_range: u8,
    /// How often it was so for a moment only.
    glitches: u16,

    prev_temp: f32,
    prev_deriv: f32,
    prev_integ: f32,
    /// How long ago it was worked out how much power it gets, and what that was.
    since: f32,
    power: f32,
    /// What its sensor read last.
    last: f32,
    /// Whether it is on, if it is only switched on and off.
    heating: bool,

    /// Seconds until the next check.
    check_in: f32,
    last_target: f32,
    approaching: bool,
    starting: bool,
    /// Whether it has been at its target.
    arrived: bool,
    error: f32,
    goal: f32,
    goal_in: f32,
}

impl Heater {
    /// A heater that is off.
    pub fn new(config: HeaterConfig) -> Self {
        Self {
            config,
            target: 0.0,
            tuner: None,
            tuned: None,
            smoothed: 0.0,
            seen: false,
            odd: None,
            out_of_range: 0,
            glitches: 0,
            prev_temp: 0.0,
            prev_deriv: 0.0,
            prev_integ: 0.0,
            since: f32::MAX,
            power: 0.0,
            last: 0.0,
            heating: false,
            check_in: 0.0,
            last_target: 0.0,
            approaching: false,
            starting: false,
            arrived: false,
            error: 0.0,
            goal: 0.0,
            goal_in: 0.0,
        }
    }

    /// How often its sensor has read what cannot be, and then again what can: a wire that is
    /// loose does that, before it comes off.
    pub fn glitches(&self) -> u16 {
        self.glitches
    }

    /// What its sensor has read since it is known, °C, if that never made sense: it may be another one.
    pub fn odd(&self) -> Option<f32> {
        self.odd
    }

    /// Counts those from zero again.
    pub fn forget_glitches(&mut self) {
        self.glitches = 0;
    }

    /// Asks for a temperature, or zero for off. Refused out of range.
    pub fn set(&mut self, target: f32) -> bool {
        let can = self.can_be(target);
        if can {
            self.target = target;
            self.tuner = None;
        }
        can
    }

    /// Finds out its PID settings at a temperature: Klipper's `PID_CALIBRATE`. It has
    /// to be somewhat below the hottest allowed, as it is gone past. Refused if not.
    pub fn tune(&mut self, target: f32) -> bool {
        let can = target >= TUNE_LOWEST && !self.config.is_told && self.can_be(target + TUNE_ABOVE);
        if can {
            self.target = target;
            self.tuner = Some(Tuner::new(target));
            self.tuned = None;
        }
        can
    }

    /// Whether it is finding out its settings.
    pub fn is_tuning(&self) -> bool {
        self.tuner.is_some()
    }

    /// What it has found out: `pid_kp`, `pid_ki` and `pid_kd`.
    pub fn tuned(&self) -> Option<[f32; 3]> {
        self.tuned
    }

    /// Whether it may be asked for that.
    pub fn can_be(&self, target: f32) -> bool {
        target == 0.0
            || (target > 0.0 && (self.config.min_temp..=self.config.max_temp).contains(&target))
    }

    /// What it was asked for, °C. Zero is off.
    pub fn target(&self) -> f32 {
        self.target
    }

    /// What it is, °C.
    pub fn now(&self) -> f32 {
        self.smoothed
    }

    /// Whether it has settled where it was asked to be, or is off.
    pub fn is_ready(&self) -> bool {
        if let Some(delta) = self.config.max_delta {
            return self.target == 0.0 || self.smoothed >= self.target - delta;
        }
        self.target == 0.0
            || ((self.target - self.smoothed).abs() <= PID_SETTLE_DELTA
                && self.prev_deriv.abs() <= PID_SETTLE_SLOPE)
    }

    /// Takes a reading as [`Self::step`] does while it is to be off for a moment, whatever it was
    /// asked for.
    pub fn step_off(&mut self, reading: Option<f32>) -> Result<f32, HeatFault> {
        let target = core::mem::take(&mut self.target);
        let power = self.step(reading).map(|_| 0.0);
        self.target = target;
        power
    }

    /// Takes a reading, every [`HEAT_STEP`]. Answers with how much power to
    /// give, from 0 to 1.
    pub fn step(&mut self, reading: Option<f32>) -> Result<f32, HeatFault> {
        let range = self.config.min_temp..=self.config.max_temp;
        let Some(temp) = reading.filter(|t| range.contains(t)) else {
            if !self.seen {
                self.odd = reading.or(self.odd);
            }
            // One bad reading is noise, and only means no power until the next.
            self.out_of_range = self.out_of_range.saturating_add(1);
            if self.out_of_range < RANGE_CHECK_COUNT {
                return Ok(0.0);
            }
            return Err(match reading {
                Some(t) if t > self.config.max_temp => HeatFault::TooHot,
                _ => HeatFault::Sensor,
            });
        };
        if core::mem::take(&mut self.out_of_range) > 0 && self.seen {
            self.glitches = self.glitches.saturating_add(1);
        }
        if !self.seen {
            self.seen = true;
            self.odd = None;
            self.smoothed = temp;
            self.prev_temp = temp;
        }
        // A slow sensor says the same until there is something new, and what comes of that stays as well.
        self.since += HEAT_STEP;
        let is_new = self.since > self.config.every - 0.5 * HEAT_STEP || temp != self.last;
        let every = self.config.every;
        let passed = match every > HEAT_STEP {
            true if self.since < 2.0 * every => self.since,
            true => every,
            false => HEAT_STEP,
        };
        let power = match (&mut self.tuner, self.config.max_delta) {
            _ if !is_new => match self.target > 0.0 {
                true => self.power,
                false => 0.0,
            },
            _ if self.config.is_told => f32::from(u8::from(self.target > 0.0)),
            (Some(tuner), _) => {
                self.target = tuner.step(temp, self.target, passed);
                let power = if tuner.heating {
                    self.config.max_power
                } else {
                    0.0
                };
                let done = tuner.is_done();
                if done {
                    self.tuned = Some(tuner.result(self.config.max_power));
                }
                if done || tuner.time > TUNE_LONGEST {
                    self.set(0.0);
                }
                power
            }
            (None, Some(delta)) => self.switch(temp, delta),
            (None, None) => self.pid(temp, passed),
        };
        (self.power, self.last) = (power, temp);
        if is_new {
            self.smoothed += (temp - self.smoothed) * (passed / self.config.smooth_time).min(1.0);
            self.since = 0.0;
        }
        self.check_in -= HEAT_STEP;
        if self.check_in <= 0.0 {
            self.check_in += 1.0;
            self.verify()?;
        }
        Ok(power)
    }

    fn switch(&mut self, temp: f32, delta: f32) -> f32 {
        if self.heating && temp >= self.target + delta {
            self.heating = false;
        } else if !self.heating && temp <= self.target - delta {
            self.heating = true;
        }
        if self.target <= 0.0 {
            self.heating = false;
        }
        if self.heating {
            self.config.max_power
        } else {
            0.0
        }
    }

    fn pid(&mut self, temp: f32, passed: f32) -> f32 {
        let config = &self.config;
        let [kp, ki, kd] =
            [config.pid_kp, config.pid_ki, config.pid_kd].map(|k| k / PID_PARAM_BASE);
        let (smooth, change) = (config.smooth_time, temp - self.prev_temp);
        let deriv = match passed >= smooth {
            true => change / passed,
            false => (self.prev_deriv * (smooth - passed) + change) / smooth,
        };
        let error = self.target - temp;
        let most = if ki > 0.0 { config.max_power / ki } else { 0.0 };
        let integ = (self.prev_integ + error * passed).clamp(0.0, most);
        let wanted = kp * error + ki * integ - kd * deriv;
        let power = wanted.clamp(0.0, config.max_power);
        self.prev_temp = temp;
        self.prev_deriv = deriv;
        // What it has collected only counts while it makes a difference.
        if wanted == power {
            self.prev_integ = integ;
        }
        if self.target > 0.0 { power } else { 0.0 }
    }

    /// Once a second.
    fn verify(&mut self) -> Result<(), HeatFault> {
        let Verify {
            max_error,
            check_gain_time,
            hysteresis,
            heating_gain,
        } = self.config.verify;
        let (temp, target) = (self.smoothed, self.target);
        let changed = target != self.last_target;
        self.last_target = target;
        if temp >= target - hysteresis || target <= 0.0 {
            self.approaching = false;
            self.starting = false;
            self.arrived = target > 0.0;
            if temp <= target + hysteresis {
                self.error = 0.0;
            }
            return Ok(());
        }
        self.error += target - hysteresis - temp;
        self.goal_in -= 1.0;
        if !self.approaching {
            if changed {
                self.approaching = true;
                self.starting = true;
                self.arrived = false;
                self.goal = temp + heating_gain;
                self.goal_in = check_gain_time;
            } else if self.error >= max_error {
                return Err(match self.arrived {
                    true => HeatFault::LosingHeat,
                    false => HeatFault::NotHeating,
                });
            }
        } else if temp >= self.goal {
            self.starting = false;
            self.error = 0.0;
            self.goal = temp + heating_gain;
            self.goal_in = check_gain_time;
        } else if self.goal_in <= 0.0 {
            self.approaching = false;
        } else if self.starting {
            // It may still be cooling down from before.
            self.goal = self.goal.min(temp + heating_gain);
        }
        Ok(())
    }
}

/// A block of metal with a heater in it, for tests and the simulator.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    /// How hot it is, °C.
    pub now: f32,
    /// °C a second at full power, less what is lost.
    pub gain: f32,
    /// Share of the difference to the room lost each second.
    pub loss: f32,
    seen: f32,
}

impl Block {
    /// A block at room temperature.
    pub fn new(gain: f32, loss: f32) -> Self {
        Self {
            now: 22.0,
            gain,
            loss,
            seen: 22.0,
        }
    }

    /// It has been this hot for a while, and its sensor as well.
    pub fn set(&mut self, now: f32) {
        (self.now, self.seen) = (now, now);
    }

    /// Goes on by `seconds` at `power`, and says what its sensor, which is a
    /// little behind, reads.
    pub fn step(&mut self, power: f32, seconds: f32) -> f32 {
        self.now += (self.gain * power - self.loss * (self.now - 22.0)) * seconds;
        self.seen += (self.now - self.seen) * (seconds / 1.0).min(1.0);
        self.seen
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::boxed::Box;

    /// Klipper's own settings for an Ender 3 V2.
    const NOZZLE: HeaterConfig = HeaterConfig {
        min_temp: 0.0,
        max_temp: 250.0,
        max_power: 1.0,
        pid_kp: 21.527,
        pid_ki: 1.063,
        pid_kd: 108.982,
        max_delta: None,
        is_told: false,
        every: 0.0,
        smooth_time: SMOOTH_TIME,
        verify: Verify::NOZZLE,
    };

    /// What Klipper's `ControlPID` makes of a reading every three seconds.
    #[test]
    fn a_slow_sensor_is_as_with_klipper() {
        let mut heater = Heater::new(HeaterConfig {
            pid_kp: 54.0,
            pid_ki: 0.77,
            pid_kd: 948.0,
            every: 3.0,
            ..NOZZLE
        });
        assert!(heater.set(60.0));
        for (temp, wanted) in [
            (22.0, 1.0),
            (22.4, 1.0),
            (25.1, 1.0),
            (30.0, 0.55255),
            (36.6, 0.0),
            (43.2, 0.0),
            (49.0, 0.0),
            (53.7, 0.0),
            (56.9, 0.0),
            (58.8, 0.0),
            (59.9, 0.0),
            (60.4, 0.0),
            (60.6, 0.0),
            (60.6, 0.13927),
            (60.4, 0.42584),
            (60.1, 0.61239),
            (59.8, 0.67773),
            (59.7, 0.45378),
        ] {
            for i in 0..10 {
                let power = heater.step(Some(temp)).unwrap();
                assert!(
                    (power - wanted).abs() < 2e-4,
                    "{temp}, {i}: {power}, not {wanted}"
                );
            }
            assert_eq!(heater.now(), temp);
        }
        assert!(heater.set(0.0));
        assert_eq!(heater.step(Some(59.7)), Ok(0.0));
    }

    #[test]
    fn may_only_be_switched_on_and_off() {
        let mut heater = Heater::new(HeaterConfig {
            max_delta: Some(2.0),
            ..NOZZLE
        });
        let mut block = Block::new(5.0, 0.012);
        assert_eq!(heater.step(Some(20.0)), Ok(0.0));
        assert!(heater.set(200.0));
        let (mut power, mut turned) = (0.0, 0);
        let (mut low, mut high) = (f32::MAX, 0.0f32);
        for step in 0..2000 {
            let before = power;
            let now = block.step(power, HEAT_STEP);
            power = heater.step(Some(now)).unwrap();
            assert!(power == 0.0 || power == 1.0);
            turned += u32::from(before != power);
            if step > 1000 {
                (low, high) = (low.min(now), high.max(now));
                assert!(heater.is_ready() || now < 199.0);
            }
        }
        // It goes up and down around where it should be.
        assert!(turned > 10 && low > 190.0 && high < 215.0, "{low} {high}");
        assert!(heater.set(0.0));
        assert_eq!(heater.step(Some(150.0)), Ok(0.0));
    }

    /// Has a block's settings worked out, at a temperature. Also how hot it got, and
    /// in how many seconds.
    fn tune(config: HeaterConfig, block: &mut Block, to: f32) -> ([f32; 3], f32, f32) {
        let mut heater = Heater::new(config);
        assert!(heater.tune(to) && heater.is_tuning() && heater.tuned().is_none());
        let (mut power, mut hottest) = (0.0, 0.0f32);
        for step in 0..12_000 {
            power = heater.step(Some(block.step(power, HEAT_STEP))).unwrap();
            hottest = hottest.max(block.now);
            if let Some(tuned) = heater.tuned() {
                // It is off then.
                assert!(!heater.is_tuning() && heater.target() == 0.0 && power == 0.0);
                return (tuned, hottest, step as f32 * HEAT_STEP);
            }
        }
        panic!("it never ends");
    }

    #[test]
    fn finds_out_its_own_settings() {
        let bed = HeaterConfig {
            max_temp: 110.0,
            verify: Verify::BED,
            ..NOZZLE
        };
        for (config, (gain, loss), to) in [
            (NOZZLE, (5.0, 0.012), 215.0),
            (NOZZLE, (3.0, 0.009), 240.0),
            (bed, (1.2, 0.006), 60.0),
            (bed, (0.6, 0.004), 90.0),
        ] {
            // What it had before is not looked at.
            let before = HeaterConfig {
                max_delta: Some(2.0),
                ..config
            };
            let mut block = Block::new(gain, loss);
            let ([kp, ki, kd], hottest, seconds) = tune(before, &mut block, to);
            assert!(kp > 1.0 && ki > 0.01 && kd > 1.0, "{kp} {ki} {kd}");
            assert!(
                hottest < to + 10.0 && seconds < 900.0,
                "{hottest} {seconds}"
            );
            // With them it gets there and stays.
            let mut heater = Heater::new(HeaterConfig {
                pid_kp: kp,
                pid_ki: ki,
                pid_kd: kd,
                ..config
            });
            let (mut block, mut power) = (Block::new(gain, loss), 0.0);
            assert!(heater.set(to));
            for step in 0..3000 {
                power = heater.step(Some(block.step(power, HEAT_STEP))).unwrap();
                assert!(block.now < to + 10.0, "{to}: {}", block.now);
                assert!(
                    step < 1500 || (block.now - to).abs() < 1.0,
                    "{to}: {}",
                    block.now
                );
            }
        }
    }

    #[test]
    fn tuning_can_be_refused_given_up_and_go_wrong() {
        let mut heater = Heater::new(NOZZLE);
        // It goes past what it is asked for, and must not get too hot by that.
        for never in [245.0, 20.0, 0.0, f32::NAN] {
            assert!(!heater.tune(never) && !heater.is_tuning());
        }
        assert!(heater.tune(200.0) && heater.set(0.0) && !heater.is_tuning());
        assert_eq!(heater.step(Some(20.0)), Ok(0.0));
        // The checks go on: a heater that does not heat is noticed.
        assert!(heater.tune(200.0));
        let fault = (0..1000).find_map(|_| heater.step(Some(20.0)).err());
        assert_eq!(fault, Some(HeatFault::NotHeating));
    }

    #[test]
    fn gets_there_and_stays() {
        let mut heater = Heater::new(NOZZLE);
        let mut block = Block::new(5.0, 0.012);
        assert!(heater.set(215.0));
        let mut power = 0.0;
        let mut hottest = 0.0f32;
        let mut ready_at = None;
        for step in 0..2000 {
            power = heater.step(Some(block.step(power, HEAT_STEP))).unwrap();
            hottest = hottest.max(block.now);
            if heater.is_ready() && ready_at.is_none() {
                ready_at = Some(step);
            }
            if step > 1000 {
                assert!((block.now - 215.0).abs() < 1.0, "{}", block.now);
            }
        }
        assert!(ready_at.unwrap() < 600, "{ready_at:?}");
        assert!(hottest < 225.0, "{hottest}");
        // Off is off at once.
        heater.set(0.0);
        assert_eq!(heater.step(Some(block.now)), Ok(0.0));
    }

    /// Runs a nozzle whose sensor reads `read(what it should, seconds)` for an
    /// hour. Returns the fault, when, and how hot the nozzle got.
    fn run(mut read: Box<dyn FnMut(f32, f32) -> Option<f32>>) -> Option<(HeatFault, f32, f32)> {
        let mut heater = Heater::new(NOZZLE);
        let mut block = Block::new(5.0, 0.012);
        let mut power = 0.0;
        let mut hottest = 0.0f32;
        for step in 0..12_000 {
            // Asked for once the first readings are in.
            if step == 5 {
                heater.set(215.0);
            }
            let seconds = step as f32 * HEAT_STEP;
            hottest = hottest.max(block.now);
            match heater.step(read(block.step(power, HEAT_STEP), seconds)) {
                Ok(next) => power = next,
                Err(fault) => return Some((fault, seconds, hottest)),
            }
        }
        None
    }

    #[test]
    fn notices_what_is_wrong() {
        assert_eq!(run(Box::new(|t, _| Some(t))), None);
        // Unplugged half way: four readings later.
        let (fault, at, _) = run(Box::new(|t, s| Some(if s < 50.0 { t } else { -60.0 }))).unwrap();
        assert!(fault == HeatFault::Sensor && at < 51.3, "{fault:?} {at}");
        let (fault, ..) = run(Box::new(|t, s| (s < 50.0).then_some(t))).unwrap();
        assert_eq!(fault, HeatFault::Sensor);
        // Shorted.
        let (fault, ..) = run(Box::new(|t, s| Some(if s < 50.0 { t } else { 900.0 }))).unwrap();
        assert_eq!(fault, HeatFault::TooHot);
        // Never in the block at all: it reads the room.
        let (fault, at, hot) = run(Box::new(|_, _| Some(22.0))).unwrap();
        assert_eq!(fault, HeatFault::NotHeating);
        assert!(at < 25.0 && hot < 130.0, "{at} {hot}");
        // Fell out while printing.
        let mut last = 0.0;
        let (fault, at, _) = run(Box::new(move |t, s| {
            last = if s < 300.0 {
                t
            } else {
                last - 0.1 * (last - 22.0) * HEAT_STEP
            };
            Some(last)
        }))
        .unwrap();
        assert_eq!(fault, HeatFault::LosingHeat);
        assert!(at < 312.0, "{at}");
    }

    #[test]
    fn a_reading_or_three_of_noise_is_no_fault() {
        let noise = |t, s: f32| Some(if (50.0..50.8).contains(&s) { 900.0 } else { t });
        assert_eq!(run(Box::new(noise)), None);
    }

    #[test]
    fn refuses_to_be_too_hot() {
        let mut heater = Heater::new(NOZZLE);
        assert!(!heater.set(251.0) && !heater.set(-1.0) && !heater.set(f32::NAN));
        assert!(heater.set(250.0) && heater.set(0.0));
        let last = |heater: &mut Heater, t| (0..4).map(|_| heater.step(Some(t))).last().unwrap();
        assert_eq!(last(&mut heater, 251.0), Err(HeatFault::TooHot));
        assert_eq!(last(&mut heater, f32::NAN), Err(HeatFault::Sensor));
    }
}
