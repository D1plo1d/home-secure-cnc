// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes the app and the slicer's files, as a device serves them, into a
//! directory: for `web/slicer/test.mjs`.

use std::{env, fs, path::Path};

fn main() {
    let dir = env::args().nth(1).expect("a directory");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir.join("printer")).expect("a directory");
    fs::write(dir.join("app.html"), hs_shop_app::APP).expect("room");
    let names = [
        "app.js",
        "worker.js",
        "cura.wasm",
        "base.json",
        "materials.json",
    ]
    .map(String::from);
    let printers = hs_slicer::NAMES
        .iter()
        .map(|name| format!("printer/{name}"));
    for name in names.into_iter().chain(printers) {
        fs::write(
            dir.join(&name),
            hs_slicer::part(&name).expect("it is there"),
        )
        .expect("room");
    }
}
