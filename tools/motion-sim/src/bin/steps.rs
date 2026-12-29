// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs a job on the machine that a `printer.cfg` describes, and writes down when every
//! motor took every step: for `tools/klipper/compare.py`, which has Klipper do the same.
//!
//! `steps <printer.cfg> <job.gcode> <steps> [X Y Z]`: it homes, goes to that place and rests
//! before the job. With `LOOK_AHEAD=far` it keeps many more moves than there is room for on
//! the chip, so that only how it plans is compared, and not how far ahead it looks. Each step is 8 bytes, the lowest first: whether it is forwards in bit 0,
//! the motor in bits 1 to 4, those of `Profile::motors` after the first four, and the microsecond in the rest. How it went is a line of
//! JSON on standard output; `stands` is where the motors stood before the job, as a head
//! that stands between two steps would take them at other moments.
//!
//! With `OUTPUTS=<file>` it also writes down what everything but the motors is told, whenever
//! that changes, for `tools/klipper/outputs.py`. A row is numbers of 8 bytes each: when, in
//! milliseconds; the part's fan and the nozzle's; the power of the nozzle and the bed, how hot
//! they are and are asked to be; whether the motors hold; and how many bytes of the job are
//! done, or being done; and whether it waits for heat. With `STAYS=<seconds>` it stays on
//! for so long after the job. With `SLOTS=<file>` it writes down what every spare pin is told in
//! the same way: when, and for each the share of the time that it is on; and what the lights in
//! a chain are, in `colours`, and which pins those are, in `slots`. With `HEAT_LATE=4` the heaters do
//! what they are told that many tenths of a second later, as Klipper's do. It gives a job up that takes longer than `LONGEST=<seconds>`.

use hs_cnc::{Block, Command, Ended, Settings, State};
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

/// Runs what it has begun to its end, and goes on for so many seconds. Whether it was done, and
/// when, in milliseconds.
fn watch<const N: usize>(
    machine: &mut Machine<N>,
    stays: u32,
    rows: &mut Vec<f64>,
    slots: &mut Vec<f64>,
) -> (bool, u32) {
    let (mut before, mut stayed) = ([f64::NAN; 10], 0);
    let mut levels = None;
    let (mut done, mut ended) = (false, 0);
    for _ in 0..1_500_000 {
        machine.step();
        let (out, status) = (machine.outputs, machine.controller.status());
        let now = [
            f64::from(out.fan),
            f64::from(out.nozzle_fan),
            f64::from(status.heat_target[0]),
            f64::from(status.heat_target[1]),
            f64::from(u8::from(status.holds)),
            f64::from(out.heat[0]) + 2.0 * f64::from(out.heat[1]),
            f64::from(status.at),
            f64::from(status.heat[0]),
            f64::from(status.heat[1]),
            f64::from(u8::from(status.heating)),
        ];
        if now != before {
            before = now;
            rows.extend([f64::from(machine.ms), now[0], now[1]]);
            rows.extend(out.heat.map(f64::from));
            rows.extend(status.heat.map(f64::from));
            rows.extend([now[2], now[3], now[4], now[6], now[9]]);
        }
        let now = out.slots.map(|slot| f64::from(slot.share));
        if levels != Some(now) {
            levels = Some(now);
            slots.push(f64::from(machine.ms));
            slots.extend(now);
        }
        if !done && !status.job {
            ended = machine.ms;
        }
        done |= status.state == State::Idle && !status.moving && !status.job;
        if done || matches!(status.state, State::Stopped(_)) {
            stayed += 1;
            if stayed > 20 + stays * 1000 {
                break;
            }
        }
    }
    (done, ended)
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
    let middle = |i: usize| match limits.round {
        Some(_) => 0.0,
        None => (limits.min[i] + limits.max[i]) / 2.0,
    };
    let mut at = [middle(0), middle(1), limits.min[2].max(0.0) + 10.0];
    for (at, given) in at.iter_mut().zip(place) {
        *at = given.parse().map_err(|_| format!("not a place: {given}"))?;
    }
    let [x, y, z] = at;
    // Without switches somebody has put it where everything is zero.
    let by_hand = profile.home.map(|home| home.by_hand) == [true; 3];
    let start = match by_hand {
        true => [0.0; 3],
        false => [x - 5.0, y + 5.0, z + 10.0].map(f64::from),
    };
    let mut machine = Machine::<N>::with_room(profile, start);
    if by_hand {
        let here = machine.controller.command(Command::Here);
        here.map_err(|why| format!("it is not there: {why:?}"))?;
        machine.finish(5);
    }
    // How fast the nozzle and the bed get hot, and how much they lose, if not as usual.
    if let Ok(blocks) = std::env::var("BLOCKS") {
        let of: Vec<f32> = blocks.split(',').filter_map(|v| v.parse().ok()).collect();
        for (block, [gain, loss]) in machine.blocks.iter_mut().zip(of.as_chunks().0) {
            *block = Block::new(*gain, *loss);
        }
    }
    machine.start(&format!("G28\nG90\nG1 X{x} Y{y} Z{z} F3000\nG4 P100\n"));
    if !machine.finish(1000) || machine.controller.status().ended != Some(Ended::Done) {
        return Err(format!(
            "it did not home: {:?}",
            machine.controller.status()
        ));
    }
    let stands = machine.controller.stands();
    let others = machine.controller.others_stand();
    let before = machine.controller.steps();
    machine.set_macros(&config_text)?;
    machine.motors.taken = Some(Vec::new());
    machine.start(&job);
    if let Ok(late) = std::env::var("HEAT_LATE") {
        machine.heat_late = late.parse().map_err(|e| format!("HEAT_LATE: {e}"))?;
    }
    let longest = std::env::var("LONGEST").map_or(20_000, |s| s.parse().unwrap_or(20_000));
    let kept = std::env::var("OUTPUTS").ok();
    let mut ended = machine.ms;
    let done = match &kept {
        None => machine.finish(longest),
        Some(name) => {
            let stays = std::env::var("STAYS").map_or(0, |s| s.parse().unwrap_or(0));
            let (mut rows, mut slots) = (Vec::new(), Vec::new());
            let (done, at) = watch(&mut machine, stays, &mut rows, &mut slots);
            let bytes: Vec<u8> = rows.into_iter().flat_map(f64::to_le_bytes).collect();
            std::fs::write(name, bytes).map_err(|e| format!("{name}: {e}"))?;
            if let Ok(name) = std::env::var("SLOTS") {
                let bytes: Vec<u8> = slots.into_iter().flat_map(f64::to_le_bytes).collect();
                std::fs::write(&name, bytes).map_err(|e| format!("{name}: {e}"))?;
            }
            ended = at;
            done
        }
    };
    let status = machine.controller.status();
    if let Some(said) = &machine.said {
        return Err(format!("a macro: {said}"));
    }
    let taken = machine.motors.taken.take().unwrap_or_default();
    let mut bytes = Vec::with_capacity(8 * taken.len());
    for (slot, motor, forwards) in taken {
        let word = slot << 5 | u64::from(motor) << 1 | u64::from(forwards);
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    std::fs::File::create(out)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("{out}: {e}"))?;
    let after = machine.controller.steps();
    let steps = [0, 1, 2, 3].map(|i| after[i] - before[i]);
    // As bits, and zero for one that is nobody's.
    let slots = profile.extras.slots.map(|s| s.map_or(0, |s| s.pins));
    let colours: Vec<String> = machine
        .colours
        .iter()
        .map(|(ms, c)| {
            let [red, green, blue, white] = c.colour;
            format!(
                "[{ms},{},{red},{green},{blue},{white},{}]",
                c.light,
                u8::from(c.shows)
            )
        })
        .collect();
    // What each motor is called in `printer.cfg`, as a number, and which line it goes by.
    let known = |motor: &Option<hs_cnc::Motor>| motor.map_or((0, 0), |m| (m.marks[0], m.line));
    let named = profile.motors.each_ref().map(known);
    let firsts = profile.firsts.iter().enumerate();
    let named: Vec<String> = firsts
        .map(|(line, marks)| (marks[0], line as u8))
        .chain(named)
        .map(|(mark, line)| format!("[{mark},{line}]"))
        .collect();
    let others: Vec<f32> = others.iter().map(|at| at.unwrap_or(0.0)).collect();
    println!(
        "{{\"named\":[{}],\"others\":{others:?},\"done\":{},\"ended\":\"{:?}\",\"ends\":{},\"stands\":{stands:?},\"at\":{at:?},\"steps\":{steps:?},\
         \"bad\":{},\"closest\":{},\"slots\":{slots:?},\"colours\":[{}]}}",
        named.join(","),
        done && status.ended == Some(Ended::Done),
        status.ended,
        ended,
        machine.motors.bad_pulses,
        machine.motors.closest,
        colours.join(",")
    );
    Ok(())
}
