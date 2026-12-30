// SPDX-License-Identifier: AGPL-3.0-or-later

//! The head of Prusa's INDX, which hangs behind the board of a CORE One and keeps Prusa's firmware. It is made up
//! (`src/indx.rs`). What asks it is code of the board's own, which only the Klipper of hyiger's
//! coreone-indx-klipper has: with any other board there is nothing to see here.

use hs_boards::Wiring;
use hs_cnc::{BoardFault, Boards, Ended, Fault, HEAD_BLIND, HEAD_FAULT, HEAD_LOST, State};
use motion_sim::board::{Sim, built};
use motion_sim::indx::Indx;
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../printers/prusa/coreone-indx.cfg");
const L: &str = include_str!("../../printers/prusa/coreonel-indx.cfg");

/// One that has just been switched on, and what is made of it before that.
fn off(text: &str, how: impl FnOnce(&mut Sim)) -> Option<Machine> {
    let path = built().filter(|path| path.join("klipper-serial/src/indx_head.c").exists())?;
    let (before, rest) = text.split_once("[bed_mesh]").expect("it has one");
    let (_, after) = rest.split_once("\n[").expect("and more");
    let text = &format!("{before}[{after}");
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    boards.per_gram = 78.125;
    how(&mut boards);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    // By what hyiger saw on a real one: 170 g if it goes at 2 mm/s, 360 g at 8.
    machine.stiff = 3000.0;
    machine.set_macros(text).expect("there are none");
    Some(machine)
}

fn is_ready(machine: &Machine) -> bool {
    machine.controller.status().boards == Boards::Ready
}

fn head(machine: &mut Machine) -> &mut Indx {
    let boards = machine.boards.as_mut().expect("they are there");
    let prusa = boards.prusa().expect("it is there");
    prusa.head.as_mut().expect("it has one")
}

#[test]
fn it_is_started_and_heats() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(12, is_ready), "{:?}", m.controller.status());
    println!("ready after {} ms", m.ms);
    m.start("M104 S215\nM106 S255\nM109 S215\nG4 P3000\nM106 S128\nG4 P1000\nM104 S0\nM106 S0\nG4 P1500\n");
    let mut hottest = 0.0f64;
    while m.controller.status().job {
        m.step();
        hottest = hottest.max(head(&mut m).temp);
        assert!(m.ms < 90_000, "{:?}", m.controller.status());
    }
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert!((212.0..220.0).contains(&hottest), "{hottest}");
    let it = head(&mut m);
    assert_eq!(
        (it.starts, it.config[0], it.config[1], it.faults),
        (1, 0, 0, 0)
    );
}

#[test]
fn it_is_noticed_if_it_is_gone() {
    let gone = |boards: &mut Sim| {
        boards.prusa().unwrap().head.as_mut().unwrap().there = false;
    };
    let Some(mut m) = off(ONE, gone) else { return };
    let stopped = |m: &Machine| matches!(m.controller.status().state, State::Stopped(_));
    assert!(m.until(40, stopped));
    let lost = State::Stopped(Fault::Board(0, BoardFault::Behind(HEAD_LOST)));
    assert_eq!(m.controller.status().state, lost);
    // While it heats, and it has switched itself off.
    let mut m = off(L, |_| {}).unwrap();
    assert!(m.until(12, is_ready), "{:?}", m.controller.status());
    m.start("M104 S215\nG4 P600000\n");
    m.run(3000);
    assert!(head(&mut m).heats());
    head(&mut m).starts_anew(1 << 3);
    assert!(m.until(3, stopped));
    let why = |what| State::Stopped(Fault::Board(0, BoardFault::Behind(what)));
    assert_eq!(m.controller.status().state, why(HEAD_LOST));
    // It says why itself once it is there again, also if this chip was off meanwhile. And then that is forgotten.
    let latched = |boards: &mut Sim| {
        boards.prusa().unwrap().head.as_mut().unwrap().faults |= 1 << 3;
    };
    let mut m = off(ONE, latched).unwrap();
    assert!(m.until(12, stopped));
    assert_eq!(m.controller.status().state, why(HEAD_FAULT + 3));
    assert!(m.until(12, is_ready));
    m.run(500);
    assert_eq!(head(&mut m).faults, 0);
    // It does not see how hot its nozzle gets.
    let mut m = off(ONE, |_| {}).unwrap();
    assert!(m.until(12, is_ready));
    head(&mut m).shows = 0.6;
    m.start("M104 S290\nG4 P600000\n");
    assert!(m.until(60, stopped));
    println!("noticed at {} C", head(&mut m).temp);
    assert_eq!(m.controller.status().state, why(HEAD_BLIND));
    assert!(head(&mut m).temp < 420.0);
}

#[test]
fn it_is_cold_if_nobody_is_there_any_more() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(12, is_ready));
    m.start("M104 S215\nG4 P600000\n");
    m.run(3000);
    assert!(head(&mut m).heats());
    m.boards.as_mut().unwrap().plugged = false;
    let from = m.ms;
    assert!(m.until(6, |m| {
        let boards = m.boards.as_ref().unwrap();
        !boards.behind().unwrap().head.as_ref().unwrap().heats()
    }));
    println!("off after {} ms", m.ms - from);
}

#[test]
fn its_nozzle_finds_the_bed() {
    let Some(mut m) = off(ONE, |_| {}) else {
        return;
    };
    assert!(m.until(12, is_ready));
    m.bed = |x, y| 0.3 + 0.001 * x - 0.0004 * y;
    m.start("G28\nG1 Z1 F600\n");
    assert!(m.finish(120), "{:?}", m.controller.status());
    // Without macros it homes over the middle, and looks for the sheet elsewhere after that.
    let off = m.position()[2] - 1.0 - (m.bed)(130.5, 86.0);
    println!("homed {off} off, pushed {} g", m.pushed);
    assert!(off.abs() < 0.02, "{off}");
    assert_eq!(head(&mut m).lost, 0);
}
