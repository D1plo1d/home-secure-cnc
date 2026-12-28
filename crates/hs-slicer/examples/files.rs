// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes the app and the slicer's files, as a device serves them, into a
//! directory: for `web/slicer/test.mjs`.

use std::{env, fs, path::Path};

fn main() {
    let dir = env::args().nth(1).expect("a directory");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).expect("a directory");
    fs::write(dir.join("app.html"), hs_shop_app::APP).expect("room");
    for name in ["setup.js", "scan.js", "film.js", "klipper.json"] {
        fs::write(dir.join(name), hs_slicer::part(name).expect("it is there")).expect("room");
    }
    // What is released is length[2] ‖ record and signature ‖ the pack.
    for (name, at) in [("slicer.pack", 0), ("lists.pack", 4)] {
        let file = hs_slicer::FILES[at];
        let len = usize::from(u16::from_be_bytes([file[0], file[1]]));
        fs::write(dir.join(name), &file[2 + len..]).expect("room");
    }
}
