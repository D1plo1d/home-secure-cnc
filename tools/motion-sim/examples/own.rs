// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs somebody's printer, with its own `printer.cfg` as the app keeps it, beside boards that run
//! Klipper's own code (`tools/own-board/build.sh`), and has it do a job:
//!
//!     cargo run --release -p motion-sim --example own -- printer.cfg job.gcode
//!
//! Says what each line of the job came to that ends with `;?`, and where the head is at the end.

use hs_boards::Wiring;
use hs_cnc::{Boards, State};
use motion_sim::board::{MAIN_UUID, Sim, UUID, built};
use motion_sim::machine::Machine;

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
    let ready = machine.until(40, |machine| {
        machine.controller.status().boards == Boards::Ready
    });
    let boards = machine.boards.as_ref().expect("they are there");
    println!(
        "ready: {ready} after {} ms, lacks {:?}",
        machine.ms, boards.lacks
    );
    machine.start(&job);
    let mut before = None;
    while machine.controller.status().job {
        machine.step();
        let status = machine.controller.status();
        let is = (status.state, status.homed, status.heat_target, status.tells);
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
        if matches!(status.state, State::Stopped(_) | State::Waiting(_)) || machine.ms > 3_600_000 {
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
    println!(
        "the bus is busy {:.0}% at most, a serial wire {:.1} ms behind",
        100.0 * boards.busiest,
        boards.backlog
    );
}
