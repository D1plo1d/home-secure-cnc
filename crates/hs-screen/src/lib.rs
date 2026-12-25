// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small touch screen on a machine: how it stands, what it needs of a person now, and
//! the few buttons for that. `docs/screen.md`.
//!
//! [`Panel`] makes a [`Scene`] of the shop's state and takes fingers. A scene draws itself a
//! few rows at a time ([`Scene::band`]), so nobody needs room for a whole picture, and says
//! which rows are other than before ([`Scene::marks`]), so little has to be sent. What sends
//! them is not here: the firmware does, and the simulator.

#![no_std]

extern crate alloc;

mod code;
mod font;
mod panel;
mod scene;
mod words;

pub use panel::{Panel, Setup};
pub use scene::{BAND, BAND_BYTES, BANDS, Button, HIGH, Marks, Scene, WIDE};

#[cfg(test)]
mod tests;
