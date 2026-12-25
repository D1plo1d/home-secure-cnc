// SPDX-License-Identifier: AGPL-3.0-or-later

//! The types are what the schema says, and other makers of protocol buffers read and write
//! the same. What reads and writes them has its own tests, in `home-safe/tools/proto-gen`.

use hs_proto_gen::Schema;
use hs_proto_gen::anything::{Dice, random};
use hs_wire::*;
use prost_reflect::prost::Message as _;
use std::path::Path;

#[path = "../examples/make.rs"]
mod make;

#[test]
fn the_types_are_of_what_is_in_the_schema() {
    hs_proto_gen::check(make::made());
}

#[test]
fn others_read_and_write_the_same() {
    let proto = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proto");
    let schema = Schema::read(&proto, "shop.proto");
    let mut dice = Dice(7);
    // Those that travel or are kept on their own. All others are in one of them.
    macro_rules! same {
        ($($type:ident)*) => {$({
            let mut all = schema.file.messages();
            let of = all.find(|of| of.name() == stringify!($type)).expect("there");
            for _ in 0..3_000 {
                let bytes = random(&of, &mut dice).encode_to_vec();
                let read = <$type>::decode(&bytes).expect("a message");
                assert!(read.to_bytes() == bytes, "{read:?}");
            }
        })*};
    }
    same!(Request Answer Packet Question Sheet Tally List Release State);
}
