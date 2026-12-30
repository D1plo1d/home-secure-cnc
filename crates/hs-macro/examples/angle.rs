// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `ANGLE_CALIBRATE` makes of what a sensor has said at each step of a motor, for `tools/klipper/angles.py`: a line
//! has how often it was asked at each, what it said on average and by how much that strayed, squared.

use std::io::{BufRead, stdin};

fn main() {
    for line in stdin().lock().lines() {
        let line = line.expect("text");
        let all: Vec<f64> = line.split(' ').map(|is| is.parse().unwrap()).collect();
        match hs_macro::settle(all.as_chunks().0) {
            Ok((said, angles)) => println!("{said}\n{angles}"),
            Err(why) => println!("{}\n", why.0),
        }
    }
}
