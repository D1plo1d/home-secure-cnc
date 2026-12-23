// SPDX-License-Identifier: AGPL-3.0-or-later

//! The web app of a workshop, from `web/shop-app`.

#![no_std]
#![forbid(unsafe_code)]

/// The whole app: one HTML document.
pub static APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.html"));
