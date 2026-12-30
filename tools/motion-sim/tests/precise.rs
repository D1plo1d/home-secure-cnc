// SPDX-License-Identifier: AGPL-3.0-or-later

//! X and Y of a CoreXY are found to a step of their motors, although these feel the ends of the axes at another place
//! each time, and slip by whole rounds of their magnets as they run against them. The board has Klipper's own code
//! for boards.

use hs_boards::Wiring;
use hs_cnc::{Boards, Ended};
use motion_sim::board::{Sim, built};
use motion_sim::machine::{Machine, Rough};

const ONE: [&str; 2] = [
    include_str!("../../printers/prusa/coreone.cfg"),
    include_str!("../../printers/prusa/gcode.cfg"),
];
const L: [&str; 2] = [include_str!("../../printers/prusa/coreonel.cfg"), ONE[1]];

/// How far the belt goes for a round of a motor's magnets, in millimetres: four of 400 whole steps, and of 200.
const ROUNDS: [f64; 2] = [31.5 / 100.0, 31.5 / 50.0];

fn printer(texts: [&str; 2], round: f64) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let text = texts.join("\n");
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.set_macros(&text).expect("the macros make sense");
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.boards.unwrap().lacks
    );
    // A driver looks for that once in each whole step.
    machine.rough = Rough::new(round / 4.0 / 2.0, [0.4, -0.3], round);
    Some(machine)
}

fn runs(machine: &mut Machine, line: &str) {
    let began = machine.ms;
    machine.start(&format!("{line}\n"));
    assert!(
        machine.until(1500, |m| !m.controller.status().job),
        "it goes on for ever"
    );
    let status = machine.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{:?}", machine.said);
    println!(
        "{line}: {} s: {:?}",
        (machine.ms - began) / 1000,
        machine.said
    );
}

/// How far the head really is from where it is thought to be.
fn off(machine: &Machine) -> [f64; 2] {
    let is = machine.position();
    let said = machine.controller.status().position;
    [0, 1].map(|i| is[i] - f64::from(said[i]))
}

fn homes_to_a_step(texts: [&str; 2], round: f64) {
    let Some(mut machine) = printer(texts, round) else {
        return;
    };
    runs(&mut machine, "COREXY_HOME_CALIBRATE");
    let first = off(&machine);
    let mut rough: f64 = 0.0;
    for k in 0..6 {
        runs(&mut machine, "COREXY_HOME REFINE=0");
        let is = off(&machine);
        rough = rough.max((is[0] - first[0]).hypot(is[1] - first[1]));
        runs(&mut machine, "COREXY_HOME");
        let is = off(&machine);
        let by = (is[0] - first[0]).hypot(is[1] - first[1]);
        // A step of the L is 0.0098 mm of its belt.
        assert!(by < round / 50.0, "{k}: {first:?} {is:?}");
    }
    // Without all this it would not have been.
    assert!(rough > 0.05, "{rough}");
    assert!(first[0].hypot(first[1]) < 0.8, "{first:?}");
}

#[test]
fn a_core_one_homes_to_a_step() {
    homes_to_a_step(ONE, ROUNDS[0]);
}

#[test]
fn a_core_one_l_homes_to_a_step() {
    homes_to_a_step(L, ROUNDS[1]);
}
