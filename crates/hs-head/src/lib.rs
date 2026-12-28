// SPDX-License-Identifier: AGPL-3.0-or-later

//! The board on a print head, over a CAN bus.
//!
//! Such a board has a Klipper on it already, and keeps it: this says to it what Klipper on a
//! computer would. [`Head`] is all of it, on the core with the motors, with no memory but its
//! own. [`Words`] is for the other core. `docs/head.md` explains the design.
//!
//! No I/O, no `unsafe`: whoever has the bus gives [`Head`] the frames that come and takes the
//! ones that are to go.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(feature = "bench")]
pub mod bench;
mod clock;
mod driver;
mod head;
mod line;
mod steps;
mod wire;
mod words;

pub use driver::registers;
pub use head::{Frame, Head, Power, RATES, Switch};
pub use words::Words;
