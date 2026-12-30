// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `[endstop_phase stepper_z]` makes of where a motor is, for `tools/klipper/phases.py`: it reads a line of a
//! `printer.cfg` with `|` between its lines, and one of steps of a round, and writes by how much Z is further than its
//! switch says at each of them, and which of them is in the middle of all.

use std::io::{BufRead, stdin};

fn main() {
    let mut lines = stdin().lock().lines().map(|line| line.expect("text"));
    while let Some(text) = lines.next() {
        let text = text.replace('|', "\n");
        let seen = lines.next().expect("a line");
        let seen = seen.split_whitespace().map(|at| at.parse::<u16>().unwrap());
        let settings = match hs_cnc::Settings::read(&text) {
            Ok(settings) => settings.profile,
            Err(why) => {
                println!("refused\n{why:?}");
                continue;
            }
        };
        let turn = settings.more.turns.expect("it says so")[2].expect("it says so");
        let own = turn.own.expect("it says so");
        let by = 1.0 / settings.engine.machine.steppers[2].steps_per_mm;
        let mut known = own.at;
        let mut all = vec![0; turn.of.into()];
        for at in seen {
            all[usize::from(at)] += 1;
            let off = match known {
                Some(known) => own.off(known, [at, turn.of], by, settings.home[2].at),
                None => {
                    known = Some(at);
                    Some(0.0)
                }
            };
            match off {
                Some(off) => print!("{off} "),
                None => print!("no "),
            }
        }
        let [best, low, high] = hs_macro::middle(&all).expect("it was somewhere");
        println!("\n{best} {} {low} {high}", turn.of);
    }
}
