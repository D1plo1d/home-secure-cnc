// SPDX-License-Identifier: AGPL-3.0-or-later

//! Circuit boards, on machines that people have at home.
//!
//! - [`Layer`] reads Gerber files, as every program for circuit boards writes them, and
//!   [`holes`] reads drill files (Excellon).
//! - [`mill`] works out how a mill makes the board: it cuts round the copper that is to stay,
//!   drills, and cuts the board out. It works on a field of how far each place is from the copper
//!   ([`hs_mill::Grid`]), so a tool never comes nearer to it than it is wide, whatever the
//!   drawing looks like. Afterwards it looks whether any two pieces of copper are still joined.
//! - [`put`] works out how a needle on a vacuum takes parts from their tapes and puts them on
//!   the board. That is what PopCAM did for the RetroPopulator in 2014
//!   (<https://github.com/retropopulator/PopCAM>), whose idea of a jig with tapes and boards on the
//!   bed of a 3D printer this has.
//! - [`Engine`] is all of that behind a few calls. `web/board` has it as WebAssembly.
//!
//! No I/O, no `unsafe`. `docs/board.md`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod copper;
mod drill;
mod engine;
mod gerber;
mod macros;
mod mill;
mod put;
mod write;

pub use copper::field;
pub use drill::{Hole, holes};
pub use engine::Engine;
pub use gerber::{Layer, Side, Thing, What};
pub use mill::{
    Board, Bridges, Copper, Cutter, Drill, How, Made, Move, Picture, Pins, Way, Work, mill,
};
pub use put::{Base, Done, Jig, Left, Part, Sort, Tape, Why, put};

/// A place on the board, in millimetres.
pub type Point = [f64; 2];
/// A place on it or above it.
pub type Place = [f64; 3];

pub(crate) fn far(a: Point, b: Point) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}

#[cfg(test)]
mod tests;
