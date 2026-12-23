// SPDX-License-Identifier: AGPL-3.0-or-later

fn main() {
    // The chip's memory layout and startup code come from esp-hal.
    println!("cargo:rustc-link-arg=-Tlinkall.x");
}
