// SPDX-License-Identifier: AGPL-3.0-or-later

//! Prints a G-code file on the printer that is not there, and says how it went.

use motion_sim::{gcode, printer_config, run};
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(file) = std::env::args().nth(1) else {
        eprintln!("usage: motion-sim <file.gcode>");
        return ExitCode::FAILURE;
    };
    let moves = std::fs::read_to_string(&file)
        .map_err(|e| e.to_string())
        .and_then(|text| gcode::moves(&text));
    let moves = match moves {
        Ok(moves) => moves,
        Err(why) => {
            eprintln!("{file}: {why}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = run(&printer_config(), [0.0; 3], &moves);
    let [x, y, z, e] = outcome.printer.position();
    println!("{} moves in {:.1} s", moves.len(), outcome.seconds());
    println!("ended at X{x:.3} Y{y:.3} Z{z:.3}, {e:.2} mm of filament used");
    println!(
        "steps {:?}, closest {} µs apart",
        outcome.printer.steps(),
        outcome.printer.closest
    );
    println!(
        "bad pulses {}, starved {}, overrun {}",
        outcome.printer.bad_pulses, outcome.faults.starved, outcome.faults.overrun
    );
    ExitCode::SUCCESS
}
