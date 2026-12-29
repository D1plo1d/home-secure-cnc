// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads a `printer.cfg` as this printer keeps it, and says what is wired to which board.

use std::io::Read;

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut out = None;
    match hs_boards::Wiring::read(&text, &mut out) {
        Err(why) => println!("wrong: {why:?}"),
        Ok((_, wiring)) => {
            for board in wiring.boards {
                println!("{}: {:?}, stalls {:?}", board.name, board.at, board.stalls);
                for motor in board.motors {
                    println!(
                        "  motor {}.{} on {}, {:?}",
                        motor.axis,
                        motor.number,
                        motor.step.name,
                        motor.driver.map(|driver| driver.wires)
                    );
                }
                for one in board.shakes {
                    println!("  accelerometer for {:?}: {:?}", one.axes, one.wires);
                }
                for job in board.jobs {
                    println!("  {:?} on {}", job.does, job.pin.name);
                }
            }
        }
    }
}
