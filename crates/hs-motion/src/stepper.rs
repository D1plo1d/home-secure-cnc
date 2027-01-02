// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::SLOTS_PER_SAMPLE;
use crate::out::Pulses;

/// How a stepper motor is wired and geared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepperConfig {
    /// Steps (microsteps) for each millimetre. [`NONE`] if there is no motor.
    pub steps_per_mm: f32,
    /// Which bit of an output word is its step pin.
    pub step_bit: u8,
    /// Which bit of an output word is its direction pin.
    pub dir_bit: u8,
    /// Whether the direction pin is low, not high, going forwards.
    pub reversed: bool,
}

/// Steps for a millimetre where there is no motor: whatever is asked for, it is exactly there, and nothing turns.
pub const NONE: f32 = f32::INFINITY;

/// Errors are counted in steps, 2^-24 of one at a time.
const STEP: i32 = 1 << 24;
/// Take a step when half a step behind.
const AHEAD: i32 = STEP / 2;
/// Turn round only when three quarters of a step the other side: a step is
/// taken half a step early, so with less than that the slightest tremble at the
/// wrong place would have the motor stepping to and fro.
const TURN: i32 = STEP / 2 + STEP / 4;
/// Slots between two steps, at the least: 1 µs high, 1 µs low.
const GAP: u32 = 1;
/// Slots from setting the direction to the first step.
const SETTLE: u32 = 2;

/// The most steps for a millimetre. A place is known to 2^-20 mm, which is a small part of one still.
const FINEST: f32 = 40_000.0;

fn scale(steps_per_mm: f32) -> i64 {
    libm::roundf(steps_per_mm * (1 << 20) as f32) as i64
}

/// Follows a position with whole steps.
#[derive(Clone, Debug)]
pub(crate) struct Stepper {
    /// Steps for a unit, 2^-20 of one at a time; so a position in units times
    /// this is in steps, 2^-40 of one at a time. That wraps round, for the
    /// extruder every few hundred metres of filament, but only differences
    /// matter, and those are exact.
    scale: i64,
    step: u16,
    dir: u16,
    reversed: bool,
    /// Whether that is the other way round than it was set up.
    turned: bool,
    /// The position the steps so far stand for.
    reached: i64,
    /// Steps so far, forwards less backwards.
    count: i64,
    /// How far behind the steps are at the start of the sample.
    error: i32,
    forwards: bool,
    /// Slots before the next step may come.
    wait: u32,
}

impl Stepper {
    pub(crate) fn new(config: &StepperConfig) -> Option<Self> {
        let steps = config.steps_per_mm;
        let fits = steps == NONE || steps > 0.01 && steps <= FINEST;
        if !fits || config.step_bit > 15 || config.dir_bit > 15 {
            return None;
        }
        Some(Self {
            scale: if steps == NONE { 0 } else { scale(steps) },
            step: 1 << config.step_bit,
            dir: 1 << config.dir_bit,
            reversed: config.reversed,
            turned: false,
            reached: 0,
            count: 0,
            error: 0,
            forwards: true,
            wait: 0,
        })
    }

    /// Has the motor take so many steps for a millimetre from now on, and `turned` the other
    /// way round than it was wired, at rest at `position`. It does not move for that.
    /// `false` if it cannot be.
    pub(crate) fn set_scale(&mut self, steps_per_mm: f32, turned: bool, position: i64) -> bool {
        if !(steps_per_mm > 0.01 && steps_per_mm <= FINEST) {
            return false;
        }
        self.scale = scale(steps_per_mm);
        if turned != self.turned {
            self.turned = turned;
            self.reversed = !self.reversed;
        }
        self.reset(position);
        true
    }

    pub(crate) fn pins(&self) -> [u16; 2] {
        [self.step, self.dir]
    }

    fn forwards_is_high(&self, forwards: bool) -> bool {
        forwards != self.reversed
    }

    /// The direction pin as it stands, for when nothing is to happen.
    pub(crate) fn level(&self) -> u16 {
        match self.forwards_is_high(self.forwards) {
            true => self.dir,
            false => 0,
        }
    }

    /// Whether the motor is where it was last asked to be.
    pub(crate) fn is_there(&self) -> bool {
        self.error.abs() <= STEP
    }

    pub(crate) fn count(&self) -> i64 {
        self.count
    }

    /// Where the motor was last asked to be, in steps, 2^-24 of one at a time.
    pub(crate) fn fine(&self) -> i64 {
        (self.count << STEP.trailing_zeros()) + i64::from(self.error)
    }

    /// How many steps the motor still has to go to where it was last asked to be: less
    /// than one, unless it has been left behind.
    pub(crate) fn owes(&self) -> f32 {
        self.error as f32 / STEP as f32
    }

    /// Calls the place that it was last asked to be at `position`, without moving. It stands
    /// at a whole step next to that, and still does: forgetting by how much would put the
    /// machine off by a part of a step each time.
    pub(crate) fn reset(&mut self, position: i64) {
        if !self.is_there() {
            // It was stopped on the way, and has lost its place.
            self.error = 0;
        }
        self.reached = position
            .wrapping_mul(self.scale)
            .wrapping_sub(i64::from(self.error) << 16);
    }

    /// Goes on to `position` over one sample, adding its pins to `out`.
    /// Returns whether the motor has been left behind by more than two steps:
    /// it was asked for more than a step every two slots. It catches up when it
    /// can; no step is lost.
    pub(crate) fn follow(&mut self, position: i64, out: &mut impl Pulses) -> bool {
        // The start is where the last sample ended; the way there is straight.
        let error = |reached: i64| -> i32 {
            let steps = position.wrapping_mul(self.scale).wrapping_sub(reached) >> 16;
            steps.clamp(-100 * i64::from(STEP), 100 * i64::from(STEP)) as i32
        };
        let change = (error(self.reached) - self.error) / SLOTS_PER_SAMPLE as i32;

        out.rests(self.dir, self.forwards_is_high(self.forwards));
        // From one thing that happens to the next, and not slot by slot: in most there is nothing.
        // `behind` is as it was at the end of the slot before `at`.
        let mut behind = self.error;
        let mut forwards = self.forwards;
        let mut wait = self.wait;
        let mut steps = 0i32;
        let mut at = 0;
        loop {
            // Measured the way the motor is turning.
            let sign = if forwards { 1 } else { -1 };
            let (ahead, gains) = (sign * behind, sign * change);
            // So many slots on is the first in which something may happen, and then the one in
            // which it does.
            let first = wait + 1;
            let then = ahead + gains * first.min(SLOTS_PER_SAMPLE as u32) as i32;
            let on = if then >= AHEAD || then <= -TURN {
                first
            } else if gains > 0 {
                ((AHEAD - ahead + gains - 1) / gains) as u32
            } else if gains < 0 {
                ((ahead + TURN - gains - 1) / -gains) as u32
            } else {
                u32::MAX
            };
            let left = (SLOTS_PER_SAMPLE - at) as u32;
            if on > left {
                wait = wait.saturating_sub(left);
                break;
            }
            at += on as usize;
            behind += change * on as i32;
            if sign * behind >= AHEAD {
                out.step(at - 1, self.step, self.forwards_is_high(forwards));
                steps += sign;
                behind -= sign * STEP;
                wait = GAP;
            } else {
                out.turn(at - 1, self.dir, self.forwards_is_high(!forwards));
                forwards = !forwards;
                wait = SETTLE;
            }
        }
        self.forwards = forwards;
        self.wait = wait;
        self.count += i64::from(steps);
        self.reached = self.reached.wrapping_add(i64::from(steps) << 40);
        self.error = error(self.reached);
        self.error.abs() > 2 * STEP
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same, looking at every slot: what this has to come to.
    fn slot_by_slot(this: &mut Stepper, position: i64, out: &mut [u16; SLOTS_PER_SAMPLE]) -> bool {
        // The start is where the last sample ended; the way there is straight.
        let error = |reached: i64| -> i32 {
            let steps = position.wrapping_mul(this.scale).wrapping_sub(reached) >> 16;
            steps.clamp(-100 * i64::from(STEP), 100 * i64::from(STEP)) as i32
        };
        let change = (error(this.reached) - this.error) / SLOTS_PER_SAMPLE as i32;

        let mut behind = this.error;
        let mut forwards = this.forwards;
        let mut wait = this.wait;
        let mut steps = 0i32;
        let mut level = this.level();
        for word in out {
            behind += change;
            let mut pins = 0;
            // Measured the way the motor is turning.
            let ahead = if forwards { behind } else { -behind };
            if wait > 0 {
                wait -= 1;
            } else if ahead >= AHEAD {
                pins = this.step;
                let one = if forwards { 1 } else { -1 };
                steps += one;
                behind -= one * STEP;
                wait = GAP;
            } else if ahead <= -TURN {
                forwards = !forwards;
                level ^= this.dir;
                wait = SETTLE;
            }
            *word |= pins | level;
        }
        this.forwards = forwards;
        this.wait = wait;
        this.count += i64::from(steps);
        this.reached = this.reached.wrapping_add(i64::from(steps) << 40);
        this.error = error(this.reached);
        this.error.abs() > 2 * STEP
    }

    #[test]
    fn from_step_to_step_is_the_same_as_slot_by_slot() {
        let mut seed = 3u32;
        let mut random = |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        let mut steps = 0;
        for round in 0..400 {
            let config = StepperConfig {
                steps_per_mm: [0.02, 80.0, 100.0, 160.0, 415.3, 3200.0, 39_000.0, NONE][round % 8],
                step_bit: 4,
                dir_bit: 5,
                reversed: round % 3 == 0,
            };
            let mut one = Stepper::new(&config).unwrap();
            let mut two = one.clone();
            let (mut at, mut speed) = (0i64, 0i64);
            // From next to nothing to more than it can do.
            let most = 1u32 << (4 + random(22));
            for k in 0..3000 {
                if random(20) == 0 {
                    speed = i64::from(random(2 * most)) - i64::from(most);
                }
                if random(50) == 0 {
                    speed = 0;
                }
                at += speed + i64::from(random(3)) - 1;
                let (mut a, mut b) = ([0u16; SLOTS_PER_SAMPLE], [0u16; SLOTS_PER_SAMPLE]);
                let behind = slot_by_slot(&mut one, at, &mut a);
                let mut out = &mut b;
                assert_eq!(behind, two.follow(at, &mut out));
                assert_eq!(a, b, "round {round}, sample {k}");
                assert_eq!(
                    (one.error, one.wait, one.forwards, one.count, one.reached),
                    (two.error, two.wait, two.forwards, two.count, two.reached)
                );
                if k == 1500 {
                    one.reset(at);
                    two.reset(at);
                }
            }
            steps += two.count.abs();
        }
        assert!(steps > 100_000, "{steps}");
    }
}
