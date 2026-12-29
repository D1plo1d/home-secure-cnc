// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{AXES, E, TICK_HZ, UNITS_PER_MM};

/// A piece of the plan: constant acceleration along a straight line.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    /// How long it lasts.
    pub(crate) ticks: u32,
    /// Where it starts, in units.
    pub(crate) start: [i64; AXES],
    /// How far each axis goes for each millimetre along the line.
    pub(crate) direction: [f32; AXES],
    /// Speed at the start, mm/s.
    pub(crate) speed: f32,
    /// Half the acceleration, mm/s².
    pub(crate) half_accel: f32,
    /// How much filament to be ahead by, in millimetres for each mm/s that it moves. Zero
    /// where none is laid down.
    pub(crate) advance: f32,
    /// A laser's power, from 0 to 1: that at rest, and what every mm/s adds.
    pub(crate) beam: [f32; 2],
    /// Whether the machine is meant to be moving when it ends.
    pub(crate) ends_moving: bool,
    /// The mark of the move it is part of.
    pub(crate) mark: u32,
}

const SECONDS_PER_TICK: f32 = 1.0 / TICK_HZ as f32;

impl Segment {
    /// How long the segment lasts, in seconds.
    pub fn seconds(&self) -> f32 {
        self.ticks as f32 * SECONDS_PER_TICK
    }

    /// Where the axes are, in units, and how fast the extruder turns, mm/s.
    pub(crate) fn at(&self, ticks: u32) -> ([i64; AXES], f32) {
        let t = ticks as f32 * SECONDS_PER_TICK;
        let along = (self.speed + self.half_accel * t) * t * UNITS_PER_MM;
        let mut position = self.start;
        for (position, direction) in position.iter_mut().zip(self.direction) {
            // A segment covers well under 2^31 units (see `plan::PIECE`).
            *position += i64::from((along * direction) as i32);
        }
        (position, self.speed_at(ticks) * self.direction[E])
    }

    /// How far along the line it is, in millimetres.
    pub(crate) fn travel(&self, ticks: u32) -> f32 {
        let t = ticks as f32 * SECONDS_PER_TICK;
        (self.speed + self.half_accel * t) * t
    }

    /// How much light there is from one tick to another: the power, times the ticks.
    pub(crate) fn light(&self, from: u32, to: u32) -> f32 {
        // The speed changes evenly, so that in the middle is the average.
        let middle = from + (to - from) / 2;
        let power = self.beam[0] + self.beam[1] * self.speed_at(middle).max(0.0);
        power * (to - from) as f32
    }

    /// Speed along the line, mm/s.
    pub(crate) fn speed_at(&self, ticks: u32) -> f32 {
        self.speed + 2.0 * self.half_accel * ticks as f32 * SECONDS_PER_TICK
    }
}
