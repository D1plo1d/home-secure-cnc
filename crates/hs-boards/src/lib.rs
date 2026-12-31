// SPDX-License-Identifier: AGPL-3.0-or-later

//! The boards that a printer has of its own: over a CAN bus, a serial wire, or USB.
//!
//! Such a board has a Klipper on it already, and keeps it: this says to it what Klipper on a
//! computer would. [`Boards`] is all of it, for the core with the motors. [`Wiring`], what is
//! wired to them, and [`Program`], what each is told, are made by the other core.
//! `docs/boards.md` explains the design.
//!
//! No I/O, no `unsafe`: whoever has the wires gives [`Boards`] what comes and takes what is to go.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod angle;
mod behind;
#[cfg(feature = "bench")]
pub mod bench;
mod board;
mod boards;
mod bosch;
mod cell;
mod chips;
mod chore;
mod clock;
mod driver;
mod dump;
mod eddy;
mod expander;
mod fans;
mod front;
mod head;
mod lights;
mod line;
mod mmu;
mod nozzle;
mod phase;
mod program;
mod scale;
mod shakes;
mod steps;
pub mod sweep;
mod tag;
mod talk;
mod tmc;
mod voc;
mod wire;
mod wiring;
mod words;

pub use behind::{Behinds, Print, Salt, Set};
pub use board::{Board, Felt, Moves};
pub use boards::{Boards, Frame, RATES};
pub use bosch::Bosch;
pub use cell::Is;
pub use dump::{Shows, shows};
pub use eddy::{Drift, Eddy};
pub use front::{FRONT, Front, Fronts, Stroke};
pub use lights::Shines;
pub use program::Program;
pub use scale::{Chip, Filter, Step};
pub use tag::Tag;
pub use talk::{How, Measures};
pub use tmc::{KINDS, Registers, read as driver_registers, section as driver_section};
pub use wiring::Board as Wired;
pub use wiring::{
    Accelerometer, At, BOARDS, Cell, Converter, Driver, Expands, Glow, Job, Motor, Pair, Pin, Pot,
    Takes, Wires, Wiring,
};
pub use words::Words;
