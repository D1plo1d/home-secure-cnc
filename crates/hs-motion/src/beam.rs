// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::out::Pulses;
use crate::{SAMPLE_HZ, SLOTS_PER_SAMPLE};

/// How a laser's power is told to it: by a pin that is high for a share of the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamConfig {
    /// Which bit of an output word is its pin.
    pub bit: u8,
    /// How long one cycle of it takes, in slots: from 20 to 2000.
    pub cycle: u16,
    /// The most power there is ever to be, from 0 to 1.
    pub most: f32,
    /// The least there is where there is any: a CO₂ tube does not light with less.
    pub least: f32,
}

/// One, as light is counted here.
const ONE: f32 = (1 << 24) as f32;

/// Makes light into pulses, in the same words as the motors' steps. So the beam cannot be
/// before or after the head by more than a slot, and there is none in a word that nobody
/// has rendered.
#[derive(Clone, Debug)]
pub(crate) struct Laser {
    pin: u16,
    cycle: u32,
    most: f32,
    least: f32,
    /// What a person has made of the power.
    pub(crate) share: f32,
    /// No light whatever, until somebody says otherwise.
    pub(crate) dark: bool,
    /// Slots into the cycle, how many of it are high, and what is still owed of them, in
    /// 2^-24 of one.
    at: u32,
    on: u32,
    owed: u64,
    /// Samples since the last light.
    since: u32,
    /// Light with the head at rest, for so many samples.
    burn: (f32, u32),
}

impl Laser {
    pub(crate) fn new(config: &BeamConfig) -> Option<Self> {
        let fits = config.bit < 16
            && (20..=2000).contains(&config.cycle)
            && config.most > 0.0
            && config.most <= 1.0
            && (0.0..=config.most).contains(&config.least);
        fits.then(|| Self {
            pin: 1 << config.bit,
            cycle: config.cycle.into(),
            most: config.most,
            least: config.least,
            share: 1.0,
            dark: true,
            at: 0,
            on: 0,
            owed: 0,
            since: u32::MAX,
            burn: (0.0, 0),
        })
    }

    pub(crate) fn pin(&self) -> u16 {
        self.pin
    }

    /// No light until there is some again.
    pub(crate) fn reset(&mut self) {
        (self.at, self.on, self.owed) = (0, 0, 0);
        self.burn = (0.0, 0);
    }

    /// The machine does something else from now on, or lights again: with no light in either
    /// case until somebody says so.
    pub(crate) fn put_away(&mut self) {
        self.reset();
        (self.dark, self.since) = (true, u32::MAX);
    }

    /// Lights one place for so many seconds.
    pub(crate) fn burn(&mut self, power: f32, seconds: f32) {
        self.burn = (power.clamp(0.0, 1.0), (seconds * SAMPLE_HZ as f32) as u32);
    }

    /// Whether it lights the place that the head rests at.
    pub(crate) fn is_burning(&self) -> bool {
        self.burn.1 > 0
    }

    /// The light of the next sample: what the plan has for it, or with the head at rest what
    /// a burn has.
    pub(crate) fn next(&mut self, plan: f32) -> i64 {
        let mut light = plan;
        if self.burn.1 > 0 {
            self.burn.1 -= 1;
            light = self.burn.0;
        }
        (light.clamp(0.0, 1.0) * ONE) as i64
    }

    /// How long there has been no light, in seconds.
    pub(crate) fn out_for(&self) -> f32 {
        self.since as f32 / SAMPLE_HZ as f32
    }

    /// Adds the pin to a sample's words. `light`: from 0 to 2^24.
    pub(crate) fn play(&mut self, light: i64, out: &mut impl Pulses) {
        let light = (light as f32 * self.share).min(self.most * ONE);
        if self.dark || light < 1.0 {
            (self.at, self.on, self.owed) = (0, 0, 0);
            self.since = self.since.saturating_add(1);
            return;
        }
        self.since = 0;
        let light = light.max(self.least * ONE);
        let whole = light as u64 * u64::from(self.cycle);
        if self.cycle > SLOTS_PER_SAMPLE as u32 {
            // Not only when the next cycle begins: that may be many samples away.
            self.on = ((whole + self.owed) >> 24) as u32;
        }
        for slot in 0..SLOTS_PER_SAMPLE {
            if self.at == 0 {
                // What does not come to a whole slot goes on to the next cycle.
                let all = whole + self.owed;
                self.on = (all >> 24) as u32;
                self.owed = all & ((1 << 24) - 1);
            }
            if self.at < self.on {
                out.light(slot, self.pin);
            }
            self.at += 1;
            if self.at == self.cycle {
                self.at = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many slots are high in so many samples.
    fn high(config: BeamConfig, light: f32, samples: usize) -> usize {
        let mut laser = Laser::new(&config).unwrap();
        laser.dark = false;
        let mut count = 0;
        for _ in 0..samples {
            let mut out = [0; SLOTS_PER_SAMPLE];
            let next = laser.next(light);
            laser.play(next, &mut (&mut out));
            assert!(out.iter().all(|word| word & !(1 << config.bit) == 0));
            count += out.iter().filter(|word| **word != 0).count();
        }
        count
    }

    #[test]
    fn makes_any_power_with_any_cycle() {
        for cycle in [20, 50, 100, 200, 1000, 2000] {
            for light in [0.002, 0.013, 0.1, 0.257, 0.5, 0.999, 1.0] {
                let config = BeamConfig {
                    bit: 6,
                    cycle,
                    most: 1.0,
                    least: 0.0,
                };
                let share = high(config, light, 2000) as f32 / 200_000.0;
                assert!((share - light).abs() < 1e-3, "{cycle} {light}: {share}");
            }
        }
    }

    #[test]
    fn has_no_more_than_the_most() {
        let config = BeamConfig {
            bit: 6,
            cycle: 100,
            most: 0.8,
            least: 0.1,
        };
        assert_eq!(high(config, 1.0, 100), 8000);
        assert_eq!(high(config, 0.0, 100), 0);
        // Nor less than what lights it at all.
        assert!((999..=1000).contains(&high(config, 0.001, 100)));
        assert_eq!(high(config, f32::NAN, 100), 0);
    }

    #[test]
    fn does_not_take_what_makes_no_sense() {
        let sound = BeamConfig {
            bit: 6,
            cycle: 100,
            most: 1.0,
            least: 0.0,
        };
        assert!(Laser::new(&sound).is_some());
        for wrong in [
            BeamConfig { bit: 16, ..sound },
            BeamConfig { cycle: 0, ..sound },
            BeamConfig { most: 0.0, ..sound },
            BeamConfig {
                least: 1.1,
                ..sound
            },
            BeamConfig {
                most: f32::NAN,
                ..sound
            },
        ] {
            assert!(Laser::new(&wrong).is_none());
        }
    }
}
