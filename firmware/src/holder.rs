// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the SD card's holder is on the board: for the printer's firmware, and for the small
//! program that fills the card (`firmware/card`). Any plain holder will do, at 3.3 V.

/// The holder's SPI bus and pins: the bus, clock, data to the card, data from it, select.
macro_rules! card_holder {
    ($p:ident) => {
        ($p.SPI2, $p.GPIO4, $p.GPIO5, $p.GPIO6, $p.GPIO7)
    };
}
pub(crate) use card_holder;
