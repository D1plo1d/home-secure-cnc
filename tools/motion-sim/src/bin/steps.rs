// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs a job on the machine that a `printer.cfg` describes, and writes down when every
//! motor took every step: for `tools/klipper/compare.py`, which has Klipper do the same.
//!
//! `steps <printer.cfg> <job.gcode> <steps> [X Y Z]`: it homes, goes to that place and rests
//! before the job. With `LOOK_AHEAD=far` it keeps many more moves than there is room for on
//! the chip, so that only how it plans is compared, and not how far ahead it looks. Each step is 8 bytes, the lowest first: whether it is forwards in bit 0,
//! the motor in bits 1 and 2, and the microsecond in the rest. How it went is a line of
//! JSON on standard output; `stands` is where the motors stood before the job, as a head
//! that stands between two steps would take them at other moments.

use hs_cnc::{Ended, Settings};
use hs_motion::Kinematics;
use motion_sim::machine::Machine;
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let ahead = std::env::var("LOOK_AHEAD").unwrap_or_default();
    // So many moves do not fit on the main thread's stack.
    let thread = std::thread::Builder::new().stack_size(64 << 20);
    let thread = thread.spawn(move || match ahead.as_str() {
        "far" => run::<4096>(),
        "512" => run::<512>(),
        "256" => run::<256>(),
        _ => run::<128>(),
    });
    let done = thread
        .map(|thread| thread.join())
        .expect("there is room for it");
    match done.expect("it does not panic") {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run<const N: usize>() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config, job, out, place @ ..] = args.as_slice() else {
        return Err("usage: steps <printer.cfg> <job.gcode> <steps> [X Y Z]".into());
    };
    let read = |name: &String| std::fs::read_to_string(name).map_err(|e| format!("{name}: {e}"));
    let config_text = read(config)?;
    let profile = Settings::read(&config_text)
        .map_err(|why| format!("{config}: {why:?}"))?
        .profile;
    let job = read(job)?;
    let limits = &profile.engine.limits;
    let round = matches!(profile.engine.machine.kinematics, Kinematics::Delta(_));
    let middle = |i: usize| match round {
        true => 0.0,
        false => (limits.min[i] + limits.max[i]) / 2.0,
    };
    let mut at = [middle(0), middle(1), limits.min[2].max(0.0) + 10.0];
    for (at, given) in at.iter_mut().zip(place) {
        *at = given.parse().map_err(|_| format!("not a place: {given}"))?;
    }
    let [x, y, z] = at;
    let mut machine = Machine::<N>::with_room(profile, [x - 5.0, y + 5.0, z + 10.0].map(f64::from));
    machine.start(&format!("G28\nG90\nG1 X{x} Y{y} Z{z} F3000\nG4 P100\n"));
    if !machine.finish(1000) || machine.controller.status().ended != Some(Ended::Done) {
        return Err(format!(
            "it did not home: {:?}",
            machine.controller.status()
        ));
    }
    let stands = machine.controller.stands();
    let before = machine.controller.steps();
    machine.set_macros(&config_text)?;
    machine.motors.taken = Some(Vec::new());
    machine.start(&job);
    let done = machine.finish(20_000);
    let status = machine.controller.status();
    if let Some(said) = &machine.said {
        return Err(format!("a macro: {said}"));
    }
    let taken = machine.motors.taken.take().unwrap_or_default();
    let mut bytes = Vec::with_capacity(8 * taken.len());
    for (slot, motor, forwards) in taken {
        let word = slot << 3 | u64::from(motor) << 1 | u64::from(forwards);
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    std::fs::File::create(out)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("{out}: {e}"))?;
    let after = machine.controller.steps();
    let steps = [0, 1, 2, 3].map(|i| after[i] - before[i]);
    println!(
        "{{\"done\":{},\"ended\":\"{:?}\",\"stands\":{stands:?},\"at\":{at:?},\"steps\":{steps:?},\
         \"bad\":{},\"closest\":{}}}",
        done && status.ended == Some(Ended::Done),
        status.ended,
        machine.motors.bad_pulses,
        machine.motors.closest
    );
    Ok(())
}
