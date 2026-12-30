// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2024  Kevin O'Connor <kevin@koconnor.net>
//
// How a fan starts is Klipper's, from klippy/extras/fan.py (https://www.klipper3d.org),
// rewritten in Rust.

//! Fans, and whatever else is switched on for a share of the time.

/// How a fan behaves: Klipper's `[fan]`, or what is the same of a `[heater_fan]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FanConfig {
    /// The most that it ever gets, which is what a job calls all of it, from 0 to 1.
    pub max_power: f32,
    /// How long it gets that much to start turning, in seconds, or to go much faster.
    pub kick_start_time: f32,
    /// It does not turn if it is asked for less than this, from 0 to 1, and is left off.
    pub off_below: f32,
    /// How fast it goes if everything is stopped because something is wrong, if that is said:
    /// `shutdown_speed`.
    pub stopped: Option<f32>,
}

impl FanConfig {
    /// One that nobody has said anything of.
    pub const USUAL: Self = Self {
        max_power: 1.0,
        kick_start_time: 0.1,
        off_below: 0.0,
        stopped: None,
    };
}

/// The nozzle's own fan: Klipper's `[heater_fan]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NozzleFan {
    /// The fan itself.
    pub fan: FanConfig,
    /// It runs while the nozzle is on, or hotter than this, °C.
    pub above: f32,
    /// How fast, from 0 to 1.
    pub speed: f32,
}

impl NozzleFan {
    /// One that nobody has said anything of.
    pub const USUAL: Self = Self {
        fan: FanConfig::USUAL,
        above: 50.0,
        speed: 1.0,
    };
}

/// A fan that starts with a kick, as one that is asked to turn slowly may not start at all.
#[derive(Clone, Copy, Debug)]
pub struct Fan {
    config: FanConfig,
    /// What it is at.
    now: f32,
    /// Milliseconds that are left of its kick.
    kick: u32,
}

impl Fan {
    /// One that stands still.
    pub const fn new(config: FanConfig) -> Self {
        Self {
            config,
            now: 0.0,
            kick: 0,
        }
    }

    /// To be called every `ms` milliseconds with how fast it is to turn, from 0 to 1. Answers
    /// with how much of the time it is on until the next.
    pub fn step(&mut self, wanted: f32, ms: u32) -> f32 {
        if self.kick > 0 {
            self.kick = self.kick.saturating_sub(ms);
            if self.kick > 0 {
                return self.now;
            }
            self.kick = 0;
        }
        let wanted = match wanted >= self.config.off_below {
            true => (wanted * self.config.max_power).clamp(0.0, self.config.max_power),
            false => 0.0,
        };
        let kicks = self.config.kick_start_time > 0.0
            && (self.now == 0.0 || wanted - self.now > 0.5)
            && wanted > 0.0
            && wanted != self.now;
        self.now = wanted;
        if kicks {
            self.now = self.config.max_power;
            self.kick = (self.config.kick_start_time * 1000.0) as u32;
        }
        self.now
    }
}

/// Switches a pin on for a share of the time, by looking at it every now and then, however
/// uneven that is: what one cycle got too much the next ones get less.
#[derive(Clone, Copy, Debug)]
pub struct Share {
    /// How long a cycle is, in microseconds.
    cycle: u32,
    /// How long the one that goes on has taken, and for how long it has been on and is to be.
    gone: u32,
    got: f32,
    due: f32,
    /// What earlier ones got too little.
    owed: f32,
    on: bool,
}

impl Share {
    /// How often it is looked at, in microseconds, more or less.
    const LOOK: f32 = 1000.0;

    /// One that is off, with cycles of so many microseconds.
    pub const fn new(cycle: u32) -> Self {
        Self {
            cycle,
            gone: cycle,
            got: 0.0,
            due: 0.0,
            owed: 0.0,
            on: false,
        }
    }

    /// Whether the pin is to be on until the next look, `passed` microseconds after the last
    /// one, if it is to be on for this share of the time, from 0 to 1.
    pub fn look(&mut self, passed: u32, share: f32) -> bool {
        self.gone = self.gone.saturating_add(passed);
        if self.on {
            self.got += passed as f32;
        }
        if share <= 0.0 || share >= 1.0 {
            // At once, and nothing is owed.
            (self.owed, self.got, self.due) = (0.0, 0.0, 0.0);
            self.gone = self.cycle;
            self.on = share > 0.0;
            return self.on;
        }
        if self.gone >= self.cycle {
            // A cycle takes as long as it takes.
            let most = self.cycle as f32;
            let due = self.due * (self.gone as f32 / most);
            self.owed = (self.owed + due - self.got).clamp(-most, most);
            (self.gone, self.got) = (0, 0.0);
            self.due = share * most;
        }
        self.on = self.due + self.owed - self.got >= Self::LOOK / 2.0;
        self.on
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fan_starts_with_a_kick() {
        let mut fan = Fan::new(FanConfig::USUAL);
        let mut step = |to| fan.step(to, 100);
        assert_eq!([step(0.0), step(0.2), step(0.2)], [0.0, 1.0, 0.2]);
        // Not to go a little faster or slower, but to go much faster.
        assert_eq!(
            [step(0.6), step(0.3), step(0.9), step(0.9)],
            [0.6, 0.3, 1.0, 0.9]
        );
        assert_eq!([step(0.0), step(1.0), step(1.0)], [0.0, 1.0, 1.0]);

        let mut fan = Fan::new(FanConfig {
            max_power: 0.5,
            kick_start_time: 0.25,
            off_below: 0.3,
            stopped: None,
        });
        let mut step = |to| fan.step(to, 100);
        assert_eq!([step(0.29), step(0.4), step(0.8)], [0.0, 0.5, 0.5]);
        // It takes its time, also if it is to be off meanwhile.
        assert_eq!([step(0.0), step(0.0)], [0.5, 0.0]);
        assert_eq!([step(1.0), step(1.0)], [0.5, 0.5]);
        let mut fan = Fan::new(FanConfig {
            kick_start_time: 0.0,
            ..FanConfig::USUAL
        });
        assert_eq!(fan.step(0.1, 100), 0.1);
    }

    /// The share of the time that a pin is on, looked at after `every` in turn, and how long
    /// it is on or off at most.
    fn played(cycle: u32, share: f32, every: &[u32]) -> (f64, u32) {
        let mut pin = Share::new(cycle);
        let (mut on, mut all, mut longest, mut since) = (0u64, 0u64, 0, 0);
        let mut was = pin.look(0, share);
        for i in 0..200_000 {
            let passed = every[i % every.len()];
            on += if was { u64::from(passed) } else { 0 };
            all += u64::from(passed);
            since += passed;
            let is = pin.look(passed, share);
            if is != was {
                longest = longest.max(since);
                since = 0;
            }
            was = is;
        }
        (on as f64 / all as f64, longest)
    }

    #[test]
    fn a_share_of_the_time_is_that_share() {
        for cycle in [10_000, 100_000] {
            for share in [0.01, 0.034, 0.1, 0.25, 0.333, 0.5, 0.77, 0.98] {
                for every in [&[1000][..], &[1000, 1040, 990, 1700], &[400, 2300, 1000]] {
                    let (got, longest) = played(cycle, share, every);
                    assert!((got - f64::from(share)).abs() < 0.004, "{share}: {got}");
                    // It is never left alone for longer than it has to be.
                    let least = 1500.0 / share.min(1.0 - share);
                    let most = (cycle as f32 * 2.1).max(least * 2.2);
                    assert!(longest as f32 <= most, "{cycle} {share}: {longest}");
                }
            }
        }
        assert_eq!(played(10_000, 0.0, &[1000]).0, 0.0);
        assert_eq!(played(10_000, 1.0, &[1000]).0, 1.0);
    }
}
