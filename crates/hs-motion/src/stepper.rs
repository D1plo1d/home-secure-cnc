// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::SLOTS_PER_SAMPLE;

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

    /// The direction pin as it stands, for when nothing is to happen.
    pub(crate) fn level(&self) -> u16 {
        if self.forwards != self.reversed {
            self.dir
        } else {
            0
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
    pub(crate) fn follow(&mut self, position: i64, out: &mut [u16; SLOTS_PER_SAMPLE]) -> bool {
        // The start is where the last sample ended; the way there is straight.
        let error = |reached: i64| -> i32 {
            let steps = position.wrapping_mul(self.scale).wrapping_sub(reached) >> 16;
            steps.clamp(-100 * i64::from(STEP), 100 * i64::from(STEP)) as i32
        };
        let change = (error(self.reached) - self.error) / SLOTS_PER_SAMPLE as i32;

        let mut behind = self.error;
        let mut forwards = self.forwards;
        let mut wait = self.wait;
        let mut steps = 0i32;
        let mut level = self.level();
        for word in out {
            behind += change;
            let mut pins = 0;
            // Measured the way the motor is turning.
            let ahead = if forwards { behind } else { -behind };
            if wait > 0 {
                wait -= 1;
            } else if ahead >= AHEAD {
                pins = self.step;
                let one = if forwards { 1 } else { -1 };
                steps += one;
                behind -= one * STEP;
                wait = GAP;
            } else if ahead <= -TURN {
                forwards = !forwards;
                level ^= self.dir;
                wait = SETTLE;
            }
            *word |= pins | level;
        }
        self.forwards = forwards;
        self.wait = wait;
        self.count += i64::from(steps);
        self.reached = self.reached.wrapping_add(i64::from(steps) << 40);
        self.error = error(self.reached);
        self.error.abs() > 2 * STEP
    }
}
