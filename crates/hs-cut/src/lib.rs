// SPDX-License-Identifier: AGPL-3.0-or-later

//! From drawings to the G-code of a laser cutter.
//!
//! - [`Drawing`]: lines and areas, and what is to be done with each.
//! - [`nest`] lays pieces out on as few sheets as it can.
//! - [`gcode`] puts them into the order in which they are cut, makes room for the width of the
//!   beam, and writes it all down.
//! - [`Engine`] is all of that behind calls like those of the slicer for printers (Cura's, in
//!   `web/slicer`): a machine, things added to it, settings, `slice`, `gcode`. `web/cutter`
//!   has it as WebAssembly.
//!
//! No I/O, no `unsafe`. `docs/laser.md`, "From a drawing".

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod engine;
mod nest;
mod path;
mod write;

pub use engine::{Engine, Ops};
pub use nest::{Put, nest};
pub use path::{in_order, spans, widened};
pub use write::{Burn, Made, Placed, Settings, gcode};

use alloc::vec::Vec;

/// A place, in millimetres.
pub type Point = [f64; 2];

/// One line, of straight pieces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// Where it goes.
    pub points: Vec<Point>,
    /// Whether it goes back to where it began.
    pub closed: bool,
}

/// Lines that belong together, and that are the edge of an area if they are one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// Its lines.
    pub lines: Vec<Line>,
    /// Whether what lies inside of an even number of them is outside, whichever way they go.
    pub evenodd: bool,
}

/// What is done with something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// It is cut through.
    Cut,
    /// It is a line on the sheet.
    Mark,
    /// It is an area that is engraved.
    Area,
}

/// A drawing, with zero at its front left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// What is in it, and what is done with each.
    pub shapes: Vec<(Does, Shape)>,
}

pub(crate) fn far(a: Point, b: Point) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}

/// The lowest and the highest X and Y of some places.
pub(crate) fn bounds<'a>(points: impl IntoIterator<Item = &'a Point>) -> [Point; 2] {
    let none = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    points.into_iter().fold(none, |[low, high], p| {
        [
            [low[0].min(p[0]), low[1].min(p[1])],
            [high[0].max(p[0]), high[1].max(p[1])],
        ]
    })
}

#[cfg(test)]
mod tests;
