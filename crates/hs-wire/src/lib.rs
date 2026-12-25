// SPDX-License-Identifier: AGPL-3.0-or-later

//! What printers, their app and a group of them say to each other, and what a device keeps:
//! `proto/shop.proto`, as Rust. `docs/wire.md` has the rules for changing it.
//!
//! The types are made by `cargo run -p hs-wire --example make`. What reads and writes them is
//! Home Secure's `hs-proto`, as for its own messages.

#![no_std]

extern crate alloc;

// What the schema says about its fields is for people, and has brackets of its own.
#[allow(rustdoc::broken_intra_doc_links)]
#[rustfmt::skip]
mod shop;

pub use hs_proto::{Message, unknown};
pub use shop::*;
