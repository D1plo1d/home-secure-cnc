// SPDX-License-Identifier: AGPL-3.0-or-later

//! Motion for 3D printers and other machines.
//!
//! Moves go in one end and step pulses come out of the other, as words for a
//! DMA channel to put on the pins at one word a microsecond:
//!
//! 1. [`Planner`] looks ahead over the queued moves and decides how fast to
//!    take each corner. Whatever it hands out next, the moves still queued are
//!    enough to stop in, so a program that falls behind makes the machine slow
//!    down along its path, never halt dead.
//! 2. [`Renderer`] turns the plan into pulses, 100 µs at a time: position,
//!    input shaping, pressure advance, kinematics, steps. Its work for each
//!    100 µs does not grow with speed, step rate or how finely curves are cut,
//!    which is what makes it fit for hard real time.
//! 3. [`Engine`] joins the two for use on one core.
//!
//! There is no `unsafe`, no I/O, and no allocation with the feature `lent`: see [`Rooms`]. `docs/motion.md` explains
//! the design and what it takes from Klipper.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(not(feature = "lent"))]
extern crate alloc;

mod beam;
mod delta;
mod engine;
mod filter;
mod glide;
mod kinds;
mod mesh;
mod out;
mod own;
mod plan;
mod render;
mod room;
mod segment;
mod shaper;
mod stepper;
mod sweep;

pub use beam::BeamConfig;
pub use delta::{Delta, Narrows, Round};
pub use engine::{Engine, EngineConfig};
pub use glide::Glide;
pub use kinds::{Elbows, Pair, Share, Swing};
pub use mesh::{Bed, Crooked, Curve, FOLLOWED, MEASURED, Mesh, WIDEST};
pub use out::{Made, Out, Pulses, Sparse};
pub use own::{Along, AxisLimits, Motors, Owns, Plans};
pub use plan::{Beam, FASTEST, Limits, Move, Pace, Planner, Refused};
pub use render::{
    Faults, Fine, Goes, Kinematics, LINES, Line, MachineConfig, Renderer, moves_everywhere,
};
#[cfg(feature = "lent")]
pub use room::Space;
pub use room::{Filters, Room, Rooms};
pub use segment::Segment;
pub use shaper::Shaper;
pub use stepper::{NONE as NO_MOTOR, StepperConfig};
pub use sweep::Sweep;

/// Axes of a machine: X, Y, Z and the extruder.
pub const AXES: usize = 4;
/// Index of the extruder among the axes.
pub const E: usize = 3;
/// How many times a second the renderer looks at the plan.
pub const SAMPLE_HZ: u32 = 10_000;
/// Output words in one sample.
pub const SLOTS_PER_SAMPLE: usize = 100;
/// Output words a second.
pub const SLOT_HZ: u32 = SAMPLE_HZ * SLOTS_PER_SAMPLE as u32;

/// Time inside the plan is counted in ticks, so that adding up samples for
/// hours loses nothing.
pub(crate) const TICKS_PER_SAMPLE: u32 = 4096;
pub(crate) const TICK_HZ: u32 = SAMPLE_HZ * TICKS_PER_SAMPLE;

/// Positions are whole numbers of 2^-20 mm, a little under a nanometre.
pub(crate) const UNITS_PER_MM: f32 = 1_048_576.0;

/// A position in millimetres, from units.
pub fn millimetres(units: i64) -> f32 {
    units as f32 / UNITS_PER_MM
}

/// A position in units, from millimetres.
pub fn units(mm: f32) -> i64 {
    // Whole and fractional millimetres apart: together they need more than the
    // 24 bits a float holds only when they already did in `mm`.
    libm::roundf(mm * UNITS_PER_MM) as i64
}
