// SPDX-License-Identifier: AGPL-3.0-or-later

fn main() {
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg=-T{here}/second_core.x");
    println!("cargo:rerun-if-changed=second_core.x");
    // The chip's memory layout and startup code come from esp-hal.
    println!("cargo:rustc-link-arg=-Tlinkall.x");
}
