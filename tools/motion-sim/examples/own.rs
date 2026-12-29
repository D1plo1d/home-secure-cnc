// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs somebody's printer, with its own `printer.cfg` as the app keeps it, beside boards that run
//! Klipper's own code (`tools/own-board/build.sh`), and has it do a job:
//!
//!     cargo run --release -p motion-sim --example own -- printer.cfg job.gcode
//!
//! Nothing about that printer is as it should be: the bed is not flat, a gantry with four motors hangs
//! crooked, and the nozzle is higher than its probe thinks. Says what goes on, and at the end how far
//! the layers of a print were from where they belong above that bed. They have to be multiples of
//! 0.2 mm high.

use std::sync::OnceLock;

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, State};
use motion_sim::board::{MAIN_UUID, Sim, UUID, built};
use motion_sim::machine::Machine;
use motion_sim::rings::Rings;

/// Where a nozzle that is to find out how high it is presses on something.
static PAD: OnceLock<[f64; 2]> = OnceLock::new();

/// How high the bed is there.
fn bed(x: f64, y: f64) -> f64 {
    // The probe feels metal, which is a little below the pad's top.
    let is_near = |pad: &[f64; 2]| (x - pad[0]).abs() < 8.0 && (y - pad[1]).abs() < 8.0;
    if PAD.get().is_some_and(is_near) {
        return PAD_TOP - 0.75;
    }
    0.15 * (x / 90.0).sin() + 0.1 * (y / 120.0).cos()
}

const PAD_TOP: f64 = 1.2;

/// Whether what it prints on is a belt, which Y goes away from.
fn profile_is_belt(config: &str) -> bool {
    numbers(config, "stepper_z", "position_max").is_some_and(|most| most[0] >= 10_000.0)
}

/// The numbers behind a key.
fn numbers(config: &str, section: &str, key: &str) -> Option<Vec<f64>> {
    let (_, rest) = config.split_once(&format!("\n[{section}]\n"))?;
    let line = rest
        .lines()
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?;
    line.split(',').map(|n| n.trim().parse().ok()).collect()
}

fn main() {
    let mut names = std::env::args().skip(1);
    let mut read = || {
        let name = names.next().expect("printer.cfg and job.gcode");
        std::fs::read_to_string(&name).expect("it is there")
    };
    let (mut config, job) = (read(), read());
    // The simulated boards have numbers of their own.
    let mut ours = [MAIN_UUID, UUID].into_iter();
    config = config
        .lines()
        .map(|line| match line.strip_prefix("canbus_uuid:") {
            Some(_) => format!("canbus_uuid: {}\n", ours.next().expect("two at most")),
            None => format!("{line}\n"),
        })
        .collect();
    let mut out = None;
    let (settings, wiring) = Wiring::read(&config, &mut out).unwrap_or_else(|why| {
        println!("wrong: {why:?}");
        std::process::exit(1);
    });
    let profile = settings.profile;
    let limits = &profile.engine.limits;
    let start = [0, 1, 2].map(|i| f64::from(limits.min[i] + (limits.max[i] - limits.min[i]) * 0.3));
    let start = [start[0], start[1], start[2].min(60.0)];
    let boards = Sim::new(&built().expect("the boards"), settings, wiring, 0);
    let mut machine = Machine::new(profile, start).with_boards(boards);
    machine.set_macros(&config).expect("the macros make sense");
    machine.bed = bed;
    if let Some(at) = numbers(&config, "z_offset_calibration", "endstop_xy_position") {
        let at = [at[0], at[1]];
        PAD.set(at).expect("once");
        (machine.pad, machine.probe_off) = (Some((at, PAD_TOP)), 0.13);
    }
    if let Some(at) = numbers(&config, "quad_gantry_level", "gantry_corners") {
        let [a, b, c, d] = [at[0], at[1], at[2], at[3]];
        // As much higher as each corner hangs than it should.
        machine.lifts = vec![([a, b], 0.0), ([a, d], 2.1), ([c, d], -1.4), ([c, b], 0.9)];
    }
    // And its head rings, if something on it can tell.
    machine.rings = profile.more.shakes.map(|_| Rings::new([52.0, 37.0]));
    let belt = profile_is_belt(&config);
    let up_is = if belt { 1 } else { 2 };
    let ready = machine.until(40, |machine| {
        machine.controller.status().boards == Boards::Ready
    });
    let boards = machine.boards.as_ref().expect("they are there");
    println!(
        "ready: {ready} after {} ms, lacks {:?}",
        machine.ms, boards.lacks
    );
    // It has had a lot to say of itself.
    if let Some(boards) = &mut machine.boards {
        (boards.busiest, boards.busy) = (0.0, (0.0, 0.0));
    }
    machine.start(&job);
    let mut before = None;
    let mut last = machine.position();
    let (mut off, mut laid) = ([f64::INFINITY, f64::NEG_INFINITY], 0);
    let mut heard = 0;
    let mut goes_on = 0;
    while machine.controller.status().job {
        machine.step();
        if std::env::var("AT").is_ok_and(|at| at.parse::<u32>().unwrap() / 200 == machine.ms / 200)
        {
            eprintln!(
                "DBG {} {:?} {:?}",
                machine.ms,
                machine.position(),
                machine.controller.status().position
            );
        }
        let says = machine.macros.says();
        if says.count != heard {
            heard = says.count;
            println!(
                "{:7.1} s: says {:?}",
                f64::from(machine.ms) / 1000.0,
                says.lines.back()
            );
        }
        let at = machine.position();
        let across = (at[0] - last[0]).hypot(at[1] - last[1]);
        if at[3] > last[3]
            && at[3] > 0.5
            && across > 0.06
            && (at[up_is] - last[up_is]).abs() < 0.0005
        {
            let up = match belt {
                true => at[1],
                false => at[2],
            };
            let up = up - bed(at[0], at[1]);
            let by = up - (up / 0.2).round() * 0.2;
            (off, laid) = ([off[0].min(by), off[1].max(by)], laid + 1);
        }
        last = at;
        let status = machine.controller.status();
        let shakes = status.shakes.map(|(axis, _)| axis);
        let told = (status.tells, shakes);
        let is = (status.state, status.homed, status.heat_target, told);
        if before.replace(is) != Some(is) {
            println!(
                "{:7.1} s: {:?}, homed {:?}, heats {:?}, at {:.3?}, {:?}",
                f64::from(machine.ms) / 1000.0,
                status.state,
                status.homed,
                status.heat_target,
                machine.position(),
                status.told
            );
        }
        // Somebody who has seen to it says so.
        if matches!(status.state, State::Waiting(_)) && machine.ms > goes_on {
            goes_on = machine.ms + 60_000;
            machine.run(3000);
            let said = machine.controller.command(Command::Resume);
            println!("goes on: {said:?}");
        }
        if matches!(status.state, State::Stopped(_)) || machine.ms > 3_600_000 {
            break;
        }
    }
    let status = machine.controller.status();
    let boards = machine.boards.as_ref().expect("they are there");
    println!(
        "ended {:?}, {:?}, {:?}",
        status.ended, status.state, machine.said
    );
    println!(
        "at {:.3?}, as it knows {:.3?}",
        machine.position(),
        status.position
    );
    if laid > 0 {
        println!(
            "layers from {:.3} to {:.3} mm off, over {laid} ms",
            off[0], off[1]
        );
    }
    // For whoever has this checked.
    let is_done = status.ended == Some(Ended::Done);
    let is_flat = laid == 0 || off.iter().all(|by| by.abs() < 0.05);
    println!(
        "the bus is busy {:.0}% on average, {:.0}% at most, a serial wire {:.1} ms behind",
        100.0 * boards.busy.0 / boards.busy.1,
        100.0 * boards.busiest,
        boards.backlog
    );
    std::process::exit(i32::from(!(ready && is_done && is_flat)));
}
