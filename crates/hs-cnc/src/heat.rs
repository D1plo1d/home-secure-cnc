// SPDX-License-Identifier: GPL-3.0-or-later

//! Heaters: keeping a temperature, and noticing when something is wrong.
//!
//! A heater that is on when it should not be is how a printer burns a house
//! down. So this trusts nothing: a sensor that is unplugged, shorted, or has
//! come away from what it measures turns everything off. It is no substitute for
//! a cutoff that does not depend on the chip.

/// Seconds between two looks at a heater.
pub const HEAT_STEP: f32 = 0.1;

/// How a heater behaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaterConfig {
    /// Hottest it may ever be asked to be, °C.
    pub max: f32,
    /// Power for each degree short.
    pub p: f32,
    /// Power for each degree short, for each second.
    pub i: f32,
    /// Power taken off for each degree a second of rise.
    pub d: f32,
    /// While heating up it has to gain 2 °C in this many seconds.
    pub patience: f32,
}

/// What can be wrong with a heater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeatFault {
    /// The sensor reads nothing, or nonsense: unplugged or shorted.
    Sensor,
    /// Hotter than it may ever be.
    TooHot,
    /// On, and not getting hotter: the heater or the sensor has come loose.
    NotHeating,
    /// It was hot and is losing it.
    LosingHeat,
}

/// Close enough to the target to get on with it, °C.
const CLOSE: f32 = 2.0;
/// Further below the target than this counts against a heater that was there.
const SAG: f32 = 5.0;
/// How much of that it may collect, in °C times seconds.
const SAG_LIMIT: f32 = 120.0;
/// How far past its limit a heater may overshoot.
const OVER: f32 = 15.0;

/// Keeps one heater at its target.
#[derive(Clone, Copy, Debug)]
pub struct Heater {
    config: HeaterConfig,
    target: f32,
    now: f32,
    slope: f32,
    sum: f32,
    arrived: bool,
    goal: f32,
    left: f32,
    sagged: f32,
    seen: bool,
}

impl Heater {
    /// A heater that is off.
    pub fn new(config: HeaterConfig) -> Self {
        Self {
            config,
            target: 0.0,
            now: 0.0,
            slope: 0.0,
            sum: 0.0,
            arrived: false,
            goal: 0.0,
            left: config.patience,
            sagged: 0.0,
            seen: false,
        }
    }

    /// Asks for a temperature, or zero for off. Refused above the limit.
    pub fn set(&mut self, target: f32) -> bool {
        if !self.can_be(target) {
            return false;
        }
        self.target = target;
        self.arrived = false;
        self.goal = self.now + CLOSE;
        self.left = self.config.patience;
        self.sagged = 0.0;
        if target == 0.0 {
            self.sum = 0.0;
        }
        true
    }

    /// Whether it may be asked for that.
    pub fn can_be(&self, target: f32) -> bool {
        (0.0..=self.config.max).contains(&target)
    }

    /// What it was asked for, °C. Zero is off.
    pub fn target(&self) -> f32 {
        self.target
    }

    /// What it is, °C.
    pub fn now(&self) -> f32 {
        self.now
    }

    /// Whether it is as hot as it was asked to be, or off.
    pub fn is_ready(&self) -> bool {
        self.target == 0.0 || self.now >= self.target - CLOSE
    }

    /// Takes a reading, every [`HEAT_STEP`]. Answers with how much power to
    /// give, from 0 to 1.
    pub fn step(&mut self, reading: Option<f32>) -> Result<f32, HeatFault> {
        let now = reading
            .filter(|t| (-20.0..=600.0).contains(t))
            .ok_or(HeatFault::Sensor)?;
        if now > self.config.max + OVER {
            return Err(HeatFault::TooHot);
        }
        if !self.seen {
            self.seen = true;
            self.now = now;
            self.goal = now + CLOSE;
        }
        let slope = (now - self.now) / HEAT_STEP;
        self.slope += 0.1 * (slope - self.slope);
        self.now = now;
        if self.target == 0.0 {
            return Ok(0.0);
        }
        self.watch()?;

        let short = self.target - now;
        let wanted = self.config.p * short + self.sum - self.config.d * self.slope;
        // The sum only grows while there is power to spare, so that heating up
        // from cold does not wind it up.
        if (0.0..1.0).contains(&wanted) || (wanted >= 1.0) == (short < 0.0) {
            self.sum = (self.sum + self.config.i * short * HEAT_STEP).clamp(0.0, 1.0);
        }
        Ok(wanted.clamp(0.0, 1.0))
    }

    fn watch(&mut self) -> Result<(), HeatFault> {
        if self.is_ready() {
            self.arrived = true;
        }
        if self.arrived {
            let sag = self.target - SAG - self.now;
            self.sagged = (self.sagged + sag * HEAT_STEP).max(0.0);
            if self.sagged > SAG_LIMIT {
                return Err(HeatFault::LosingHeat);
            }
        } else if self.now >= self.goal {
            self.goal = self.now + CLOSE;
            self.left = self.config.patience;
        } else {
            self.left -= HEAT_STEP;
            if self.left <= 0.0 {
                return Err(HeatFault::NotHeating);
            }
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

    const NOZZLE: HeaterConfig = HeaterConfig {
        max: 290.0,
        p: 0.05,
        i: 0.003,
        d: 0.12,
        patience: 20.0,
    };

    #[test]
    fn gets_there_and_stays() {
        let mut heater = Heater::new(NOZZLE);
        let mut block = Block::new(5.0, 0.012);
        assert!(heater.set(215.0));
        let mut power = 0.0;
        let mut hottest = 0.0f32;
        let mut ready_at = None;
        for step in 0..6000 {
            power = heater.step(Some(block.step(power, HEAT_STEP))).unwrap();
            hottest = hottest.max(block.now);
            if heater.is_ready() && ready_at.is_none() {
                ready_at = Some(step);
            }
            if step > 3000 {
                assert!((block.now - 215.0).abs() < 1.0, "{}", block.now);
            }
        }
        assert!(ready_at.unwrap() < 900, "{ready_at:?}");
        assert!(hottest < 220.0, "{hottest}");
    }

    #[test]
    fn notices_what_is_wrong() {
        let run = |mut read: Box<dyn FnMut(f32, usize) -> Option<f32>>| {
            let mut heater = Heater::new(NOZZLE);
            let mut block = Block::new(5.0, 0.012);
            heater.set(215.0);
            let mut power = 0.0;
            for step in 0..20_000 {
                let real = block.step(power, HEAT_STEP);
                match heater.step(read(real, step)) {
                    Ok(next) => power = next,
                    Err(fault) => return Some((fault, step, block.now)),
                }
            }
            None
        };
        assert_eq!(run(Box::new(|t, _| Some(t))), None);
        // Unplugged half way.
        let (fault, ..) = run(Box::new(|t, s| (s < 500).then_some(t))).unwrap();
        assert_eq!(fault, HeatFault::Sensor);
        // Never in the block at all: it reads the room.
        let (fault, step, hot) = run(Box::new(|_, _| Some(22.0))).unwrap();
        assert_eq!(fault, HeatFault::NotHeating);
        assert!(step < 210 && hot < 130.0, "{step} {hot}");
        // Fell out while printing.
        let mut last = 0.0;
        let (fault, step, hot) = run(Box::new(move |t, s| {
            last = if s < 3000 {
                t
            } else {
                last - 0.1 * (last - 22.0) * HEAT_STEP
            };
            Some(last)
        }))
        .unwrap();
        assert_eq!(fault, HeatFault::LosingHeat);
        assert!(step < 3200 && hot < 290.0, "{step} {hot}");
    }

    #[test]
    fn refuses_to_be_too_hot() {
        let mut heater = Heater::new(NOZZLE);
        assert!(!heater.set(300.0) && !heater.set(-1.0) && !heater.set(f32::NAN));
        assert_eq!(heater.step(Some(310.0)), Err(HeatFault::TooHot));
        assert_eq!(heater.step(Some(f32::NAN)), Err(HeatFault::Sensor));
    }
}
