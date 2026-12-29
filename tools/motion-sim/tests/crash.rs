// SPDX-License-Identifier: AGPL-3.0-or-later

//! The head of a CORE One+ runs into something in the middle of a print. The board, which has Klipper's own
//! code for boards, stops X and Y, and the print goes on from there: what is on the bed in the end has to be
//! what would have been without that.

use std::fmt::Write;

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, Fault, Reason, State};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

const SETTINGS: &str = include_str!("../../printers/prusa/coreone.cfg");

fn machine() -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    // Without measuring the bed first, which takes two minutes.
    let (before, rest) = SETTINGS.split_once("[bed_mesh]").expect("it has one");
    let (_, after) = rest.split_once("\n[").expect("and more");
    let text = format!("{before}[{after}");
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.boards.unwrap().lacks
    );
    // Nobody wants to wait for it to get warm.
    machine.blocks[0].set(210.0);
    machine.blocks[1].set(60.0);
    Some(machine)
}

/// Squares on top of each other, in many short lines, with the filament pulled back in between.
fn job(layers: usize) -> String {
    let mut job = String::from("M104 S210\nM140 S60\nG28\nM109 S210\nM83\nG92 E0\n");
    for layer in 1..=layers {
        writeln!(
            job,
            "G0 X100 Y100 Z{:.2} F9000\nG1 E0.8 F1800",
            0.2 * layer as f64
        )
        .unwrap();
        let corners = [[140, 100], [140, 140], [100, 140], [100, 100]];
        let mut from = [100, 100];
        for to in corners {
            for k in 1..=40 {
                let [x, y] = [0, 1]
                    .map(|i| f64::from(from[i]) + f64::from(to[i] - from[i]) * f64::from(k) / 40.0);
                writeln!(job, "G1 X{x:.3} Y{y:.3} E0.04 F6000").unwrap();
            }
            from = to;
        }
        writeln!(job, "G1 E-0.8 F1800").unwrap();
    }
    job + "G1 Z30 F600\n"
}

/// Where it laid something down: X, Y and Z.
fn laid(path: &[[f64; 4]]) -> Vec<[f64; 3]> {
    path.windows(6)
        .filter(|w| w[5][3] > w[4][3] && (w[5][0] - w[0][0]).hypot(w[5][1] - w[0][1]) > 0.08)
        .map(|w| [w[5][0], w[5][1], w[5][2]])
        .collect()
}

/// Whether everything of the one is near something of the other.
fn covers(wanted: &[[f64; 3]], there: &[[f64; 3]], how: &str) {
    for p in wanted.iter().step_by(7) {
        let near = there
            .iter()
            .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.35 && (p[2] - q[2]).abs() < 0.03);
        assert!(near, "{how} at {p:?}");
    }
}

#[test]
fn a_print_goes_on_after_the_head_was_held_up() {
    let Some(mut whole) = machine() else { return };
    whole.start(&job(4));
    assert!(whole.until(60, |m| m.controller.status().laying == 1));
    whole.watch();
    assert!(whole.finish(120));
    let wanted = laid(whole.path.as_ref().unwrap());

    let mut m = machine().unwrap();
    m.start(&job(4));
    assert!(m.until(60, |m| m.controller.status().laying == 1));
    m.watch();
    let mut there = Vec::new();
    for (crash, after) in [(1, 700), (2, 1100)] {
        m.run(after);
        assert_eq!(m.controller.status().state, State::Running);
        m.held_up = 12;
        let before = m.position();
        assert!(
            m.until(1, |m| m.controller.status().state == State::Returning),
            "{crash}"
        );
        // What was laid down after that went nowhere near its place.
        let path = m.path.take().unwrap();
        there.extend(laid(&path[..path.len() - 60]));
        let is_back = |m: &Machine| m.controller.status().state == State::Running;
        let at = m.ms;
        assert!(m.until(60, is_back), "{:?}", m.controller.status());
        let status = m.controller.status();
        println!("held up at {before:.2?}, back after {} ms", m.ms - at);
        assert_eq!((status.crashes, status.job), (crash, true));
        assert_eq!(m.controller.status().ended, None);
        m.watch();
    }
    assert!(m.finish(120), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    there.extend(laid(m.path.as_ref().unwrap()));
    covers(&wanted, &there, "nothing is laid down");
    covers(&there, &wanted, "something is laid down");
}

#[test]
fn it_gives_up_if_that_goes_on_and_on() {
    let Some(mut m) = machine() else { return };
    m.start(&job(9));
    assert!(m.until(60, |m| m.controller.status().laying == 2));
    for _ in 0..2 {
        m.held_up = 12;
        assert!(m.until(1, |m| m.controller.status().state == State::Returning));
        assert!(m.until(60, |m| m.controller.status().state == State::Running));
        m.run(300);
    }
    m.held_up = 12;
    assert!(m.until(60, |m| m.controller.status().state
        == State::Waiting(Reason::Crashed)));
    m.run(2000);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(120), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn before_anything_is_made_it_stops() {
    let Some(mut m) = machine() else { return };
    m.start("G28\nG1 X20 Y20 Z5 F6000\nG1 X200 Y200\nG1 X20 Y20\n");
    assert!(m.until(60, |m| m.controller.status().homed == [true; 3]
        && m.controller.status().state == State::Running));
    m.run(1500);
    m.held_up = 12;
    assert!(m.until(1, |m| m.controller.status().state
        == State::Stopped(Fault::Crashed)));
}
