// SPDX-License-Identifier: AGPL-3.0-or-later

//! A workshop of 3D printers and CNC machines.
//!
//! - [`Scanner`] reads a G-code file as it arrives and finds out what it
//!   [`Needs`] of a machine.
//! - [`Queue`] holds packages, each a set of parts in some number, and knows
//!   what is still to be made.
//! - [`fit`] says whether a machine can make a part now, could after a change
//!   of material, or never, and why.
//! - [`Shop`] puts these together with the machines: it gives each free machine
//!   the first job it can do, keeps track of what is loaded, and walks people
//!   through changing it.
//!
//! No I/O, no `unsafe`. `docs/shop.md` explains the design.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod access;
mod agree;
mod api;
mod farm;
mod group;
mod guide;
mod json;
mod keep;
mod lapse;
mod lend;
mod line;
mod needs;
mod queue;
mod reach;
mod rolls;
mod scan;
mod share;
mod shop;
mod sight;
mod sizes;
mod slicer;
mod spots;
mod stock;
mod sure;
mod talk;
mod tape;
mod trail;
mod wire;

pub use access::{AGAIN, Caller, EVENTS, NEEDS, PERMISSIONS, Permission};
pub use agree::{Change, Decision, Origin, Version, merge};
pub use group::Names;
pub use guide::{Guide, Step};
pub use lapse::{Camera, Sees, Through};
pub use lend::Far;
pub use needs::{Can, Fit, Material, Needs, Never, Shape, Wish, fit};
pub use queue::{
    File, HERE, Job, Key, Member, Naming, Package, Part, Piece, Queue, Share, Shared, Which,
};
pub use reach::{Beyond, Reach, Speaks, Way};
pub use rolls::{END, NewRoll, Roll, RollId, Size, roll_id, roll_name};
pub use scan::Scanner;
pub use shop::{
    AS_PRINTED, Drive, Files, Keeps, LONGEST, LONGEST_SETTINGS, Memory, NameFile, NotSetUp,
    NotTaken, PARKS, Random, Shop, Station, StationConfig, Store, Work, corner,
};
pub use sight::{By, Eye, Learned, Seeks, Sight};
pub use slicer::{BESIDE, Interface, Release, Role, Slicer, runs};
pub use spots::{Holds, Lack, On, Ons, Place as SpotPlace, Spot, Strand, Want};
