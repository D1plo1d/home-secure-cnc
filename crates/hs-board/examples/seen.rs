// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is copper in a Gerber file, for `tools/board/gerber.py` to compare: for each place of a
//! grid how far it is from it, in micrometres, below zero in it; or the holes of a drill file.
//!
//!     cargo run --release -p hs-board --example seen -- <file> <x> <y> <step> <nx> <ny>

use std::io::Write;

fn main() {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&all[0]).expect("the file");
    let text = String::from_utf8_lossy(&bytes);
    if !hs_board::Layer::is(&text) {
        for h in hs_board::holes(&text).expect("a drill file").0 {
            println!(
                "{} {} {} {} {}",
                h.from[0], h.from[1], h.to[0], h.to[1], h.wide
            );
        }
        return;
    }
    let layer = match hs_board::Layer::read(&text) {
        Ok(layer) => layer,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let of = |i: usize| -> f64 { all[i].parse().expect("a number") };
    let grid = hs_mill::Grid {
        from: [of(1), of(2)],
        step: of(3),
        nx: of(4) as usize,
        ny: of(5) as usize,
    };
    let field = hs_board::field(&grid, &layer.things, 0.5);
    let out: Vec<u8> = field
        .iter()
        .flat_map(|d| ((d * 1000.0).round() as i16).to_le_bytes())
        .collect();
    std::io::stdout().write_all(&out).expect("a pipe");
}
