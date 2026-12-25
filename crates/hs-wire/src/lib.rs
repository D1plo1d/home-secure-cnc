// SPDX-License-Identifier: AGPL-3.0-or-later

//! What printers, their app and a group of them say to each other, and what a device keeps:
//! `proto/shop.proto`, as Rust. `docs/wire.md` has the rules for changing it.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
pub use prost::Message;
use prost::encoding::{DecodeContext, decode_key, skip_field};

#[allow(missing_docs, clippy::all)]
mod schema {
    include!(concat!(env!("OUT_DIR"), "/home_secure_cnc.rs"));
}
pub use schema::*;

include!(concat!(env!("OUT_DIR"), "/known.rs"));

/// The fields of a message with a higher number than any that is `known` here, as they
/// were written: whoever writes the message again puts them behind it, so that nothing is
/// lost of what a newer device has said.
pub fn unknown(message: &[u8], known: u32) -> Vec<u8> {
    let (mut rest, mut out) = (message, Vec::new());
    while !rest.is_empty() {
        let field = rest;
        let Ok((number, how)) = decode_key(&mut rest) else {
            break;
        };
        if skip_field(how, number, &mut rest, DecodeContext::default()).is_err() {
            break;
        }
        if number > known {
            out.extend_from_slice(&field[..field.len() - rest.len()]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_newer_device_has_said_is_not_lost() {
        let sheet = Sheet {
            rank: -3,
            copies: 2,
            held: true,
            list: alloc::vec![7; 68],
        };
        let mut newer = sheet.encode_to_vec();
        assert!(unknown(&newer, SHEET).is_empty());
        // A number, a text and four bytes, by numbers that are not used yet.
        let more = [
            0x48, 0x96, 0x01, 0x52, 2, b'h', b'i', 0xfd, 0x01, 1, 2, 3, 4,
        ];
        newer.splice(0..0, more[..3].iter().copied());
        newer.extend_from_slice(&more[3..]);
        assert_eq!(Sheet::decode(&newer[..]).unwrap(), sheet);
        assert_eq!(unknown(&newer, SHEET), more);
        // What makes no sense is not passed on.
        assert_eq!(unknown(&newer[..newer.len() - 1], SHEET), more[..7]);
        assert!(unknown(&[0x0b, 0xff, 0xff], SHEET).is_empty());
    }
}
