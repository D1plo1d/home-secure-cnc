// SPDX-License-Identifier: AGPL-3.0-or-later

//! What hangs behind the board of a Prusa CORE One, which keeps Prusa's firmware: the chamber's board, and the one
//! that heats the bed of a CORE One L from the mains. Both are made up (`src/prusa.rs`), and the board that
//! they hang on has Klipper's own code for boards.

use hs_boards::Wiring;
use hs_cnc::{
    BEHIND_LOST, BEHIND_UNKNOWN, BoardFault, Boards, Command, DOOR, Ended, Fault, Reason, State,
};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const L: &str = include_str!("../../printers/prusa/coreonel.cfg");
const BED: usize = 1;

/// One that has just been switched on, and what is made of it before that.
fn off(text: &str, how: impl FnOnce(&mut Sim)) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    // Without measuring the bed first, which takes minutes.
    let (before, rest) = text.split_once("[bed_mesh]").expect("it has one");
    let (_, after) = rest.split_once("\n[").expect("and more");
    let text = &format!("{before}[{after}");
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    how(&mut boards);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.set_macros(text).expect("there are none");
    Some(machine)
}

fn is_ready(machine: &Machine) -> bool {
    machine.controller.status().boards == Boards::Ready
}

fn prusa(machine: &mut Machine) -> &mut motion_sim::prusa::Prusa {
    let boards = machine.boards.as_mut().expect("they are there");
    boards.prusa().expect("it is there")
}

#[test]
fn the_chamber_is_seen_to() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(10, is_ready));
    prusa(&mut m).chamber = 41.3;
    m.start(
        "SET_FAN_SPEED FAN=chamber_fans SPEED=0.5\nSET_LED LED=chamber_light WHITE=0.8\n\
         SET_LED LED=status_light RED=1 GREEN=0.2\nG4 P3000\n",
    );
    m.run(2500);
    let there = prusa(&mut m);
    // It is on a wire on its own with nothing else on it, so nobody has touched the others.
    assert_eq!(there.config[..8], [128, 128, 0, 204, 255, 51, 0, 0]);
    let temps: Vec<f32> = (0..hs_cnc::HEATERS).map(|i| m.controller.temp(i)).collect();
    assert!(temps.iter().any(|it| (it - 41.3).abs() < 0.1), "{temps:?}");
    assert!(m.finish(10));
    // It starts anew by itself; and is started.
    let there = prusa(&mut m);
    (there.runs, there.config) = (false, [0; 13]);
    m.run(3500);
    assert_eq!(prusa(&mut m).config[3..6], [204, 255, 51]);
    // It is gone.
    prusa(&mut m).there = false;
    m.run(9000);
    assert!(matches!(m.controller.status().state, State::Stopped(_)));
}

#[test]
fn it_is_not_ready_without_them() {
    let gone = |boards: &mut Sim| boards.prusa().unwrap().there = false;
    let Some(mut m) = off(ONE, gone) else { return };
    let fault = |m: &Machine| matches!(m.controller.status().state, State::Stopped(_));
    assert!(m.until(30, fault));
    let lost = Fault::Board(0, BoardFault::Behind(BEHIND_LOST));
    assert_eq!(m.controller.status().state, State::Stopped(lost));
    // Nobody knows which firmware the bed's has.
    let mut m = off(L, |boards| boards.knows_firmware = false).unwrap();
    // It is never told, as that would have it think that it needs another one.
    m.boards
        .as_mut()
        .unwrap()
        .boards
        .made_out(hs_boards::Salt::bed(0), None);
    assert!(m.until(40, fault));
    let why = m.controller.status().state;
    assert!(
        matches!(
            why,
            State::Stopped(Fault::Board(
                0,
                BoardFault::Behind(BEHIND_LOST | BEHIND_UNKNOWN)
            ))
        ),
        "{why:?}"
    );
}

#[test]
fn a_bed_on_the_mains_gets_as_hot_as_it_is_told() {
    let Some(mut m) = off(L, |_| {}) else { return };
    assert!(m.until(10, is_ready));
    m.start("M140 S60\nG28\nM190 S60\nG4 P5000\nG1 X100 Y100 F9000\nM140 S0\nG4 P1000\n");
    let mut hottest = 0.0f32;
    while m.controller.status().job {
        m.step();
        hottest = hottest.max(prusa(&mut m).bed.now);
        assert!(m.ms < 400_000, "{:?}", m.controller.status());
    }
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert!((59.0..63.0).contains(&hottest), "{hottest}");
    let there = prusa(&mut m);
    assert_eq!((there.bed_config[0], there.heats), (0, false));
}

/// Has the bed heat, and then something happen.
fn heats() -> Option<Machine> {
    let mut m = off(L, |_| {})?;
    assert!(m.until(10, is_ready));
    m.start("M140 S100\nG4 P600000\n");
    m.run(8000);
    assert!(prusa(&mut m).heats && m.controller.status().state == State::Running);
    Some(m)
}

#[test]
fn it_goes_off_if_nobody_is_there_any_more() {
    let Some(mut m) = heats() else { return };
    // The cable to the printer's own board.
    m.boards.as_mut().unwrap().plugged = false;
    let from = m.ms;
    assert!(m.until(6, |m| {
        let boards = m.boards.as_ref().unwrap();
        !boards.behind().unwrap().heats
    }));
    println!("off after {} ms", m.ms - from);
    // And it does not go on again.
    m.boards.as_mut().unwrap().plugged = true;
    m.run(3000);
    assert!(!prusa(&mut m).heats);
}

#[test]
fn what_it_says_is_wrong_stops_everything() {
    let Some(mut m) = heats() else { return };
    prusa(&mut m).faults = 1 << 17;
    assert!(m.until(2, |m| matches!(
        m.controller.status().state,
        State::Stopped(_)
    )));
    let why = m.controller.status().state;
    assert_eq!(why, State::Stopped(Fault::Board(0, BoardFault::Behind(17))));
    // A bed that does not get hotter is noticed here, too.
    let mut m = heats().unwrap();
    prusa(&mut m).bed.gain = 0.0;
    assert!(m.until(400, |m| matches!(
        m.controller.status().state,
        State::Stopped(_)
    )));
    let why = m.controller.status().state;
    assert!(
        matches!(why, State::Stopped(Fault::Heat(BED, _))),
        "{why:?}"
    );
}

/// The fan of the chamber on a CORE One+, and what is behind its filter, among the machine's other things.
fn shares(m: &mut Machine) -> [u16; 3] {
    let config = prusa(m).config;
    [config[0], config[1], config[2]]
}

#[test]
fn a_chamber_that_gets_too_warm_is_cooled() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(10, is_ready));
    prusa(&mut m).chamber = 33.0;
    m.start("M141 S30\nG4 P40000\nM106 P3 S0\nG4 P4000\nM106 P3 R N60 G10\nG4 P9000\nM141 S0\nG4 P3000\n");
    m.run(3000);
    // It does so little by little, and not slower than the fans turn at all.
    assert_eq!(shares(&mut m), [40, 40, 0]);
    m.run(30_000);
    assert_eq!(shares(&mut m), [102, 102, 0]);
    // By hand, by itself as newer files have it, and not at all.
    m.run(10_000);
    assert_eq!(shares(&mut m), [0, 0, 0]);
    m.run(8000);
    assert_eq!(shares(&mut m), [90, 90, 0]);
    assert!(m.finish(20));
    // Far too warm.
    prusa(&mut m).chamber = 61.0;
    m.start("M140 S60\nG4 P60000\n");
    m.run(2500);
    assert_eq!(shares(&mut m), [255; 3]);
    assert_eq!(m.controller.status().hot, hs_cnc::Hot::TooHot);
    assert!(m.controller.status().job);
    prusa(&mut m).chamber = 66.0;
    m.run(4000);
    let status = m.controller.status();
    assert_eq!((status.hot, status.job), (hs_cnc::Hot::FarTooHot, false));
    assert_eq!((status.heat_target[BED], m.outputs.heat[BED]), (0.0, 0.0));
}

#[test]
fn a_fan_that_stands_still_is_noticed() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(10, is_ready));
    m.blocks[0].set(200.0);
    m.start("M104 S200\nG28\nM106 S255\nG4 P30000\nG1 X100 Y100 Z20 F9000\nG4 P30000\n");
    let homed = |m: &Machine| m.controller.status().homed == [true; 3];
    assert!(m.until(120, homed));
    assert!(m.until(60, |m| m.controller.status().state == State::Running));
    m.run(12_000);
    assert_eq!(
        (m.controller.status().stuck, m.controller.status().state),
        (0, State::Running)
    );
    // The nozzle's own: the nozzle goes cold until somebody says that it is right again.
    m.boards.as_mut().unwrap().turns[1] = 0.0;
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Still(1));
    assert!(m.until(60, waits), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().heat_target[0], 0.0);
    assert_eq!(m.controller.status().stuck, 2);
    m.boards.as_mut().unwrap().turns[1] = 8000.0;
    m.run(6000);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.until(60, |m| m.controller.status().state == State::Running));
    assert_eq!(m.controller.status().heat_target[0], 200.0);
    assert_eq!(m.controller.status().stuck, 0);
}

#[test]
fn nothing_moves_while_the_door_is_open() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    m.buttons[DOOR] = true;
    assert!(m.until(10, is_ready));
    m.run(500);
    m.start("G28\nG1 X20 Y20 Z20 F9000\nG1 X200 F600\nG1 X20\n");
    let runs = |m: &Machine| m.controller.status().state == State::Running;
    assert!(m.until(120, runs));
    assert!(m.until(60, |m| m.position()[1] > 19.0 && m.position()[0] < 60.0));
    assert!(m.until(60, |m| m.position()[0] > 100.0));
    m.buttons[DOOR] = false;
    m.run(400);
    let before = m.position();
    m.run(300);
    assert!((m.position()[0] - before[0]).abs() < 0.01 || m.controller.status().moving);
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Door);
    assert!(m.until(20, waits), "{:?}", m.controller.status());
    assert_eq!(
        m.controller.command(Command::Resume),
        Err(hs_cnc::Refusal::Open)
    );
    m.run(3000);
    // It goes on by itself.
    m.buttons[DOOR] = true;
    assert!(m.finish(120), "{:?}", m.controller.status());
    assert!((m.position()[0] - 20.0).abs() < 0.1);
    m.buttons[DOOR] = false;
    m.run(300);
    let refused = m.controller.command(Command::Home([true; 3]));
    assert_eq!(refused, Err(hs_cnc::Refusal::Open));
}
