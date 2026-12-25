// SPDX-License-Identifier: AGPL-3.0-or-later

//! Makes the types of `proto/shop.proto` for Rust and for the app:
//! `cargo run -p hs-wire --example make`.

use hs_proto_gen::{Schema, Shape, javascript, rust};
use std::path::{Path, PathBuf};

/// The files, and what is in them.
pub fn made() -> Vec<(PathBuf, String)> {
    let by = "cargo run -p hs-wire --example make";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let shop = Schema::read(&root.join("proto"), "shop.proto");
    // What the app says and hears.
    let app = ["Request", "Answer", "Release"];
    let files = [
        ("crates/hs-wire/src/shop.rs", rust(&shop, Shape::Owned, by)),
        ("web/shop-app/messages.js", javascript(&shop, &app, by)),
    ];
    let licence = "// SPDX-License-Identifier: AGPL-3.0-or-later\n\n";
    files
        .map(|(path, content)| (root.join(path), format!("{licence}{content}")))
        .into()
}

#[allow(dead_code)]
fn main() {
    hs_proto_gen::write(made());
}
