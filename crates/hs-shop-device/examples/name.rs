// SPDX-License-Identifier: AGPL-3.0-or-later

//! What devices call the slicer (`web/slicer/cura/slicer.pack`), for
//! `web/slicer/update.sh`: the reference of a file in Home Secure's DHT.
//!
//! ```sh
//! cargo run --example name -- web/slicer/cura/slicer.pack
//! ```

use std::{env, fs};

fn main() {
    let path = env::args().nth(1).expect("a file");
    let bytes = fs::read(path).expect("the file can be read");
    for byte in hs_shop_device::name_of_pack(&bytes) {
        print!("{byte:02x}");
    }
    println!();
}
