// SPDX-License-Identifier: AGPL-3.0-or-later

//! The key that slicers have to be signed with: the same as for the firmware's own
//! releases (`home-safe/firmware/build.rs`).

use std::{env, fs, path::Path};

fn main() {
    let development = "../../home-safe/firmware/development-release-key.hex";
    println!("cargo:rerun-if-env-changed=HS_RELEASE_KEY");
    println!("cargo:rerun-if-changed={development}");
    let hex = env::var("HS_RELEASE_KEY")
        .unwrap_or_else(|_| fs::read_to_string(development).expect("the development key"));
    let hex = hex.trim();
    assert!(hex.len() == 2 * 1312, "HS_RELEASE_KEY: 1312 bytes of hex");
    let key: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("HS_RELEASE_KEY: hex"))
        .collect();
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("release-key.bin"), key).expect("room");
}
