// SPDX-License-Identifier: AGPL-3.0-or-later

//! What somebody is led through on one of Prusa's: `tools/printers/prusa/service.cfg`. Here the first answer that says so
//! is given to all that it asks.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, State, Told};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const L: &str = include_str!("../../printers/prusa/coreonel.cfg");
const MORE: [&str; 2] = [
    include_str!("../../printers/prusa/gcode.cfg"),
    include_str!("../../printers/prusa/service.cfg"),
];

fn printer(text: &str) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let text = format!("{text}\n{}\n{}", MORE[0], MORE[1]);
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.set_macros(&text).expect("the macros make sense");
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.controller.status()
    );
    Some(machine)
}

fn types(m: &mut Machine, line: &str) {
    assert!(m.macros.tell(line));
    m.controller.command(Command::Errand).expect("it is free");
    m.step();
    let is_over = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
    assert!(m.until(900, is_over), "{line}: {:?}", m.controller.status());
    let told = m.controller.status().told;
    let said = m.macros.says().lines.iter().rev().take(3).cloned();
    let said: Vec<String> = said.collect();
    println!("{line}: {told:?} {said:?} {:?}", m.said);
    assert!(!matches!(told, Told::Failed(_)), "{line}: {:?}", m.said);
}

fn asks(m: &Machine) -> Option<String> {
    let asks = m.macros.says().asks.as_ref().filter(|asks| asks.is_shown)?;
    Some(format!("{} {}", asks.title, asks.texts.join(" ")))
}

/// Somebody presses what is called so.
fn presses(m: &mut Machine, label: &str) {
    let asks = m.macros.says().asks.clone().expect("it asks something");
    let button = asks.buttons.iter().find(|button| button.label == label);
    let does = button.unwrap_or_else(|| panic!("{label} is not among {asks:?}"));
    types(m, &does.does.clone());
}

#[test]
fn somebody_is_asked_about_the_screws_of_the_bed_once() {
    let Some(mut m) = printer(L) else { return };
    m.run(5000);
    assert!(asks(&m).unwrap().contains("sticker"));
    presses(&mut m, "They are out");
    assert_eq!(asks(&m), None);
    assert!(m.macros.kept().contains("screws_are_out"));
}

#[test]
fn its_fans_and_heaters_are_looked_at() {
    let Some(mut m) = printer(ONE) else { return };
    types(&mut m, "SELF_TEST");
    let says = asks(&m).unwrap();
    // The bed that is made up here gets warm much faster than a real one.
    assert!(says.contains("the bed: 94 °C, and not 50 to 75"), "{says}");
    assert!(!says.contains("the nozzle"), "{says}");
    // And its fans turn slower.
    assert!(says.contains("chamber fans: 3000 turns"), "{says}");
    assert!(says.contains("heatbreak fan: 30"), "{says}");
    m.boards.as_mut().unwrap().prusa().unwrap().fans = [8500, 8500, 3400];
    types(&mut m, "SELF_TEST");
    let says = asks(&m).unwrap();
    assert!(
        !says.contains("chamber") && !says.contains("filtration"),
        "{says}"
    );
}

#[test]
fn a_clogged_nozzle_is_led_through() {
    let Some(mut m) = printer(ONE) else { return };
    m.blocks[0].set(210.0);
    types(&mut m, "COLD_PULL");
    presses(&mut m, "PLA is in it");
    assert!(asks(&m).unwrap().contains("by hand"));
    let now = m.blocks[0].now;
    assert!((88.0..99.0).contains(&now), "{now}");
    let fed = m.position()[3];
    assert!((fed + 300.0).abs() < 0.5, "{fed}");
    presses(&mut m, "It is out");
    assert_eq!(asks(&m), None);
    types(&mut m, "ALIGN_GEARBOX");
    presses(&mut m, "They are loose");
    presses(&mut m, "They are tight");
}

#[test]
fn belts_are_shaken_at_their_pitch() {
    let Some(mut m) = printer(ONE) else { return };
    types(&mut m, "TUNE_BELTS");
    presses(&mut m, "Go there");
    assert!(asks(&m).unwrap().contains("95.5 Hz"));
    let from = m.position();
    // How often it turns round in the middle of that, and how far it goes.
    let does = "_BELT_SHAKES BY=3";
    assert!(m.macros.tell(does));
    m.controller.command(Command::Errand).unwrap();
    m.run(2000);
    let flashes = m.boards.as_mut().unwrap().prusa().unwrap().config[11];
    let (mut turns, mut up, mut last, mut most) = (0, false, m.position()[1], 0.0_f64);
    for _ in 0..2000 {
        m.step();
        let y = m.position()[1];
        most = most.max((y - from[1]).abs());
        if y != last {
            turns += u32::from((y > last) != up);
            up = y > last;
        }
        last = y;
    }
    println!("{turns} turns in 2 s, {most} mm, flashes {flashes}");
    let is_over = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
    assert!(m.until(60, is_over));
    assert_eq!(flashes, 102);
    assert!((turns as f64 / 4.0 - 98.5).abs() < 2.0, "{turns}");
    presses(&mut m, "It swings the widest now");
    presses(&mut m, "+ 3");
    presses(&mut m, "+ 3");
    presses(&mut m, "It swings the widest now");
    assert!(asks(&m).unwrap().contains("The belts"), "{:?}", asks(&m));
}
