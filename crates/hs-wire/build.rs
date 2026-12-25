// SPDX-License-Identifier: AGPL-3.0-or-later

//! Turns `proto/shop.proto` into Rust.

use std::fmt::Write;
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=../../proto");
    let set = protox::compile(["shop.proto"], ["../../proto"]).expect("the schema");
    // The highest number that a field of a record has: see `unknown`.
    let mut known = String::new();
    for message in &set.file[0].message_type {
        let name = message.name();
        if ["Sheet", "Tally"].contains(&name) {
            let highest = message.field.iter().map(|field| field.number()).max();
            let (upper, highest) = (name.to_uppercase(), highest.unwrap_or(0));
            writeln!(
                known,
                "/// The highest number of a field of a [`{name}`].\npub const {upper}: u32 = {highest};"
            )
            .expect("room");
        }
    }
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("known.rs"), known).expect("room");
    prost_build::compile_fds(set).expect("it can be Rust");
}
