// SPDX-License-Identifier: AGPL-3.0-or-later

//! An MMU3 on a CORE One without INDX: `tools/printers/prusa/mmu.cfg`, on a board with Klipper's own code. The MMU itself,
//! and the way that filament takes, is made up: `motion_sim::mmu`.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, State, Told};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;
use motion_sim::mmu::Mmu;

const PARTS: [&str; 4] = [
    include_str!("../../printers/prusa/coreone.cfg"),
    include_str!("../../printers/prusa/gcode.cfg"),
    include_str!("../../printers/prusa/service.cfg"),
    include_str!("../../printers/prusa/mmu.cfg"),
];
const KNOWS: &str = "[hx71x_filament_sensor extruder]\nfs_ref_nins: 10000\nfs_ref_ins: 60000\n";

fn printer(set_up: impl FnOnce(&mut Mmu)) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let text = format!("{}\n{KNOWS}", PARTS.join("\n"));
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    let mut mmu = Mmu::default();
    set_up(&mut mmu);
    boards.prusa().expect("it is a Prusa").mmu = Some(mmu);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.set_macros(&text).expect("the macros make sense");
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.controller.status()
    );
    machine.run(4000);
    Some(machine)
}

fn mmu(m: &mut Machine) -> &mut Mmu {
    let prusa = m.boards.as_mut().and_then(Sim::prusa);
    prusa.and_then(|it| it.mmu.as_mut()).expect("it is there")
}

fn over(m: &Machine) -> bool {
    m.controller.status().state == State::Idle && !m.macros.wants()
}

fn types(m: &mut Machine, line: &str) -> bool {
    assert!(m.macros.tell(line));
    m.controller.command(Command::Errand).expect("it is free");
    m.step();
    assert!(m.until(900, over), "{line}: {:?}", m.controller.status());
    let told = m.controller.status().told;
    println!("{line}: {told:?} {:?}", m.said);
    !matches!(told, Told::Failed(_))
}

/// As PrusaSlicer has it, with the pull that forms its tip before each change.
fn job(tools: [u8; 3]) -> String {
    let mut out = String::from(
        "G90\nM83\nM708 A0x0b X5\nM708 A0x14 X50\nM104 S170\nM1704 P0\nM1704 P3\nM109 S215\nG28\n",
    );
    for (i, tool) in tools.into_iter().enumerate() {
        if i > 0 {
            out += "G1 E-15 F6000\nG1 E-30 F5400\nG1 E-10 F2700\n";
        }
        out += &format!(
            "T{tool}\n{}G1 X{} Y50 Z{:.1} F9000\nG1 X{} E2 F1800\nM400\nG4 P200\n",
            if i == 0 { "TC\n" } else { "G1 E50 F1200\n" },
            50 + 10 * i,
            0.3 + 0.2 * i as f64,
            90 + 10 * i,
        );
    }
    out + "M104 S0\n"
}

#[test]
fn filaments_are_changed() {
    let Some(mut m) = printer(|_| {}) else { return };
    assert_eq!(mmu(&mut m).registers[11], 5);
    m.start(&job([0, 3, 0]));
    for (i, slot) in [0, 3, 0].into_iter().enumerate() {
        let lays = |m: &Machine| {
            (m.position()[0] - 88.0 - 10.0 * i as f64).abs() < 0.5 && m.position()[2] < 1.0
        };
        let ends = |m: &Machine| {
            let state = m.controller.status().state;
            lays(m) || matches!(state, State::Waiting(_) | State::Idle | State::Stopped(_))
        };
        if !m.until(400, ends) {
            println!("{:?} {:?}", m.controller.status(), m.position());
            println!("{:?} {:?}", m.macros.says(), m.said);
            panic!("{:?}", mmu(&mut m));
        }

        if !lays(&m) {
            let status = m.controller.status();
            println!(
                "{:?} at {} {:?} unwatched {:b} feels {:b}",
                status.state,
                status.at,
                m.position(),
                status.unwatched,
                status.feels
            );
            println!("{:?}", mmu(&mut m));
            panic!("{:?} {:?}", m.macros.says().lines, m.said);
        }
        let is = mmu(&mut m);
        println!("{i}: {:?} {} {:?}", is.out, is.end, is.done);
        assert_eq!(is.out, Some(slot));
        // It is down in the nozzle.
        assert!((70.0..81.0).contains(&is.end), "{}", is.end);
        m.run(500);
    }
    assert!(m.until(900, over), "{:?}", m.said);
    assert_eq!(
        m.controller.status().ended,
        Some(Ended::Done),
        "{:?}",
        m.said
    );
    m.run(100);
    // After that nothing stays in the print head.
    let is = mmu(&mut m);
    assert_eq!((is.out, is.registers[20]), (None, 50));
    let done: String = is
        .done
        .iter()
        .map(|(what, slot)| format!("{what}{slot} "))
        .collect();
    assert_eq!(done, "T0 U0 T3 U0 T0 T3 T0 U0 ");
    assert!(m.macros.kept().contains("'mmu_slot': -1"));
}

fn asks(m: &Machine) -> Option<String> {
    let asks = m.macros.says().asks.as_ref().filter(|asks| asks.is_shown)?;
    Some(format!("{} {}", asks.title, asks.texts.join(" ")))
}

fn waits(m: &Machine) -> bool {
    matches!(m.controller.status().state, State::Waiting(_)) && m.boards.is_some()
}

#[test]
fn somebody_is_asked_if_it_sticks() {
    let Some(mut m) = printer(|mmu| mmu.sticks = 2) else {
        return;
    };
    m.start(
        "G90\nM83\nG28\nM109 S215\nT2\nTC\nG1 X60 Y50 Z0.3 F9000\nG1 X90 E2 F1800\nM400\nG4 P500\n",
    );
    for left in [2, 1] {
        assert!(m.until(300, waits), "{:?}", m.controller.status().state);
        m.run(3000);
        let says = asks(&m).unwrap();
        assert!(says.contains("has not got to the print head"), "{says}");
        assert_eq!(mmu(&mut m).sticks, left);
        // It is out of the way meanwhile, and there is no hurry.
        m.run(60_000);
        m.controller.command(Command::Resume).unwrap();
        assert!(m.until(60, |m| !waits(m)));
    }
    let lays = |m: &Machine| (m.position()[0] - 89.0).abs() < 0.5 && m.position()[2] < 0.5;
    assert!(m.until(300, lays), "{:?}", m.said);
    assert_eq!(asks(&m), None);
    assert_eq!((mmu(&mut m).out, mmu(&mut m).pressed), (Some(2), 2));
    // Given up, and it goes back all the same.
    m.controller.command(Command::Cancel).unwrap();
    if !m.until(300, over) {
        println!("{:?} {:?}", m.controller.status(), m.position());
        println!("{:?} {:?}", m.macros.says(), m.said);
        panic!("{:?}", mmu(&mut m));
    }
    m.run(100);
    assert_eq!(m.controller.status().ended, Some(Ended::Cancelled));
    assert_eq!(mmu(&mut m).out, None);
    assert!(m.macros.kept().contains("'mmu_slot': -1"));
}

#[test]
fn it_is_noticed_if_it_is_not_there() {
    let Some(mut m) = printer(|mmu| mmu.there = false) else {
        return;
    };
    // Everything else goes on.
    assert_eq!(m.controller.status().boards, Boards::Ready);
    assert!(!types(&mut m, "T1"));
    assert!(
        asks(&m).unwrap().contains("does not answer"),
        "{:?}",
        asks(&m)
    );
    // Somebody plugs it in.
    mmu(&mut m).there = true;
    m.run(4000);
    m.blocks[0].set(210.0);
    assert!(types(&mut m, "T1"));
    assert_eq!(mmu(&mut m).out, Some(1));
    // Another one is wanted, and this one goes back first.
    assert!(types(&mut m, "T4"), "{:?}", m.said);
    assert_eq!(mmu(&mut m).out, Some(4));
    let done: String = mmu(&mut m).done.iter().map(|(what, _)| *what).collect();
    assert_eq!(done, "TUT");
    // It has begun anew in the middle, and does it once more.
    m.start("G90\nM83\nG28\nM109 S215\nT2\nG4 P100\n");
    assert!(m.until(300, |m| m.controller.status().heat[0] > 213.0));
    let from = m.position()[3];
    assert!(m.until(300, |m| m.position()[3] < from - 40.0));
    mmu(&mut m).starts_anew();
    let has = |m: &Machine| m.macros.kept().contains("'mmu_slot': 2");
    assert!(
        m.until(300, has),
        "{:?} {:?}",
        m.controller.status().state,
        m.said
    );
    let done: Vec<_> = mmu(&mut m).done.split_off(3);
    assert_eq!(done, [('U', 0), ('T', 2)]);
}

#[test]
fn one_with_a_firmware_that_is_too_old_is_not_used() {
    let Some(mut m) = printer(|mmu| mmu.version = [3, 0, 2]) else {
        return;
    };
    assert!(!types(&mut m, "T1"));
    assert_eq!(mmu(&mut m).done, []);
    assert!(asks(&m).unwrap().contains("3.0.4"), "{:?}", asks(&m));
}
