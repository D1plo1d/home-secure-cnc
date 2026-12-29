// SPDX-License-Identifier: AGPL-3.0-or-later

//! From models and drawings to the G-code of a mill with three axes.
//!
//! What is cut is seen from above, on a grid of places a fraction of a tool's radius apart:
//!
//! - [`Solid`] is what shall be left: triangles, or a sheet with walls that go straight down. It
//!   says how high it is at each place, and exactly how far each place is from what is higher
//!   than some level.
//! - [`plan`] works out where the tools go. An end mill clears level by level, along lines of the
//!   same distance from what stays, and a ball follows the surface. It cuts along in its mind:
//!   what is left of the stock is known all the time, so nothing is cut twice, a smaller tool
//!   only goes where a larger one did not get to, and at the end there is a picture of what comes
//!   out.
//! - [`gcode`] writes it down.
//! - [`Engine`] is all of that behind calls like those of the other slicers. `web/mill` has it as
//!   WebAssembly.
//!
//! The grid only decides where a tool goes at all. How far it stays from a wall is worked out from
//! the model itself, so sizes do not depend on how fine the grid is.
//!
//! No I/O, no `unsafe`. `docs/mill.md`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod drop;
mod engine;
mod field;
mod plan;
mod solid;
mod write;

pub use engine::{Engine, Ops};
pub use field::{Grid, Ring, distances, patches, rings};
pub use plan::{Bridges, Job, Kind, Move, Plan, Stock, Tool, Way, plan};
pub use solid::{Area, Mark, Solid, Wall};
pub use write::{Made, gcode};

/// A place on the stock, in millimetres.
pub type Point = [f64; 2];
/// A place in it, or above it.
pub type Place = [f64; 3];

#[cfg(test)]
mod tests;
