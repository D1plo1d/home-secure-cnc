// SPDX-License-Identifier: GPL-3.0-only

//! Finds what suits a machine, from what `tools/klipper/shapers.py` has made up of it: a line with
//! how often it was measured in a second, the highest frequency, how fast it goes round corners
//! and by how much it may round them, and then one for each sample.

use hs_cnc::{Rang, Shaken, Shaking};
use hs_shake::Finder;
use std::io::{BufRead, stdin};

fn main() {
    let mut finder = Finder::new();
    let mut lines = stdin().lock().lines().map(|line| line.expect("text"));
    while let Some(first) = lines.next() {
        let first: Vec<f32> = first
            .split_whitespace()
            .map(|n| n.parse().expect("a number"))
            .collect();
        let [hertz, most, corner, smooth, count, is_first, is_last] = first[..] else {
            panic!("seven numbers")
        };
        finder.hear(&Shaken::Begins(Shaking {
            at: None,
            is_named: false,
            pass: None,
            axis: 0,
            along: [1.0, 0.0, 0.0],
            chip: 0,
            finds: true,
            is_first: is_first != 0.0,
            is_last: is_last != 0.0,
            most,
            smooth,
            corner,
        }));
        for line in lines.by_ref().take(count as usize) {
            let mut numbers = line
                .split_whitespace()
                .map(|n| n.parse().expect("a number"));
            let sample = [0; 3].map(|_| numbers.next().expect("three"));
            finder.hear(&Shaken::Sample(sample));
        }
        finder.hear(&Shaken::Ends(hertz));
        while finder.is_busy() {
            match finder.work() {
                None => {}
                Some((_, None)) => println!("nothing"),
                Some((_, Some(Rang::Rings(_) | Rang::Passed(_)))) => {}
                Some((_, Some(Rang::Suits(found)))) => println!(
                    "{} {:.1} {:.4} {:.4} {:.0}",
                    found.name, found.hertz, found.left, found.smooth, found.accel
                ),
            }
        }
    }
}
