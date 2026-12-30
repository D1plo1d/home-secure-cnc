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
    // Where X and Y end on the other side, the second too early: something is in its way.
    m.far_ends = [Some(-3.5), Some(214.0)];
    types(&mut m, "SELF_TEST");
    let says = asks(&m).unwrap();
    assert!(!says.contains("X:"), "{says}");
    assert!(
        says.contains("Y: it stops after 2") && says.contains("239 to 245 mm"),
        "{says}"
    );
    // The bed that is made up here gets warm much faster than a real one.
    assert!(says.contains("the bed: 94 °C, and not 50 to 75"), "{says}");
    assert!(!says.contains("the nozzle"), "{says}");
    // And its fans turn slower.
    assert!(says.contains("chamber fans: 3000 turns"), "{says}");
    assert!(says.contains("heatbreak fan: "), "{says}");
    m.boards.as_mut().unwrap().prusa().unwrap().fans = [8500, 8500, 3400];
    m.far_ends = [None, Some(222.5)];
    types(&mut m, "SELF_TEST");
    let says = asks(&m).unwrap();
    assert!(
        !says.contains("chamber") && !says.contains("filtration"),
        "{says}"
    );
    // This time nothing stops it on the left.
    assert!(
        says.contains("X: it does not stop") && !says.contains("Y:"),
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

/// Prints a line and a bit, and is over.
fn job(more: &str) -> String {
    format!(
        "G90\nM83\nM109 S215\nG28\nG1 E-2 F2400\nG1 Z0.3 F600\nG1 X50 Y50 F9000\nG1 E2 F2400\nG1 X90 E2 F1800\n{more}\
         G1 E-0.8 F2400\nG1 Z30 F720\nM104 S0\nG1 X200 F9000\nM84 X Y E\n"
    )
}

/// How far the filament goes back and in again: where it turns round, from where it was at first.
fn turns(m: &mut Machine, from: f64, seconds: u32, done: impl Fn(&Machine) -> bool) -> Vec<f64> {
    let (mut out, mut last, mut up) = (Vec::new(), m.position()[3], None);
    for _ in 0..seconds * 1000 {
        if done(m) {
            break;
        }
        m.step();
        let now = m.position()[3];
        if (now - last).abs() > 0.02 {
            if up.is_some_and(|up| up != (now > last)) {
                out.push(((last - from) * 10.0).round() / 10.0);
            }
            (up, last) = (Some(now > last), now);
        }
    }
    out
}

#[test]
fn a_nozzle_is_empty_between_two_prints() {
    let over = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
    for (text, by) in [(ONE, 47.0), (L, 47.0)] {
        let Some(mut m) = printer(text) else { return };
        m.start(&job(""));
        let went = turns(&mut m, 0.0, 900, over);
        m.run(10);
        println!("{went:?}");
        assert_eq!(m.controller.status().ended, Some(hs_cnc::Ended::Done));
        // What was back in the end is pushed in, and then it goes to and fro as Prusa's does.
        assert_eq!(went[3..], [10.0, -44.9, -25.1, -45.0, 10.0, -45.0, -25.0]);
        let e = m.position()[3];
        assert!((e - (2.0 - by)).abs() < 0.1, "{e}");
        assert!(
            m.macros
                .kept()
                .contains(&format!("'filament_pulled': [{by:.1}, ")),
            "{}",
            m.macros.kept()
        );
        assert_eq!(m.controller.status().pulled.by[0], by as f32);

        // The power is off meanwhile.
        let kept = m.macros.kept();
        let mut m = printer(text).unwrap();
        m.macros.restore(&kept);
        m.run(3000);
        assert_eq!(m.controller.status().pulled.by[0], by as f32);
        // It is not pulled back any further before it is pushed in, and nothing is missing where it prints.
        m.start(&job("M400\nG4 P100\n"));
        let is_there = |m: &Machine| {
            let [x, y, z, _] = m.position();
            (x - 89.0).abs() < 0.5 && (y - 50.0).abs() < 0.1 && z < 0.5
        };
        let went = turns(&mut m, 0.0, 900, is_there);
        println!("{went:?}");
        assert!(went.is_empty(), "{went:?}");
        let e = m.position()[3];
        assert!((e - (by + 4.0)).abs() < 0.2, "{e}");
        assert_eq!(m.controller.status().pulled.by[0], 0.0);

        // Given up in the middle.
        m.controller.command(Command::Cancel).unwrap();
        assert!(m.until(900, over));
        m.run(10);
        assert_eq!(m.controller.status().ended, Some(hs_cnc::Ended::Cancelled));
        assert_eq!(m.controller.status().pulled.by[0], by as f32);
        let e = m.position()[3];
        assert!((3.0..5.0).contains(&e), "{e}");

        // Somebody pushes some through.
        m.blocks[0].set(210.0);
        m.run(3000);
        m.controller.command(Command::Extrude(5.0, 5.0)).unwrap();
        m.run(15_000);
        let after = m.position()[3];
        assert!((after - e - by - 5.0).abs() < 0.1, "{e} {after}");
        assert_eq!(m.controller.status().pulled.by[0], 0.0);
    }
}

#[test]
fn what_is_still_in_the_nozzle_is_pulled_back_before_it_is_cleaned() {
    let clean = "G90\nM83\nM109 S170\nG28\nG29 P9 X208 Y-2.5 W32 H4\n";
    for (kind, by) in [("PLA", 20.0), ("TPU 95A", 0.0)] {
        let Some(mut m) = printer(ONE) else { return };
        m.macros.loads([(kind, 215.0)].into_iter());
        m.run(1500);
        m.controller
            .command(Command::Pulled([
                0.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0,
            ]))
            .unwrap();
        m.start(clean);
        // It feels the bed at the front of it before that, for the sheet.
        let over = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
        assert!(m.until(900, over), "{:?}", m.said);
        let [.., e] = m.position();
        assert!((e + by).abs() < 0.1, "{kind}: {e}");
        assert!(m.blocks[0].now < 176.0, "{}", m.blocks[0].now);
    }
}

#[test]
fn it_is_slower_and_quieter_if_somebody_wants_that() {
    let Some(mut m) = printer(ONE) else { return };
    let fastest = |m: &mut Machine| {
        m.start("G28\nG90\nM204 S5000\nG1 X10 Y10 Z20 F21000\nG4 P500\nG1 X240 F21000\n");
        let rests = |m: &Machine| {
            (m.position()[0] - 10.0).abs() < 1.0 && (m.position()[2] - 20.0).abs() < 0.2
        };
        assert!(m.until(300, rests), "{:?}", m.controller.status());
        let (mut last, mut most) = (m.position(), [0.0_f64; 3]);
        while m.controller.status().state != State::Idle {
            m.run(10);
            let now = m.position();
            most = std::array::from_fn(|i| most[i].max((now[i] - last[i]).abs() * 100.0));
            last = now;
        }
        assert_eq!(m.controller.status().ended, Some(hs_cnc::Ended::Done));
        most
    };
    let before = fastest(&mut m);
    types(&mut m, "M9150");
    assert!(m.macros.kept().contains("'stealth': 1"));
    let quiet = fastest(&mut m);
    types(&mut m, "M9140");
    let after = fastest(&mut m);
    println!("{before:?} {quiet:?} {after:?}");
    assert!(before[0] > 200.0 && (after[0] - before[0]).abs() < 10.0);
    assert!((150.0..161.0).contains(&quiet[0]));
}

const HOTEND: &str = include_str!("../../printers/prusa/hotend.cfg");

/// One that has just been switched on, and has this sensor in its nozzle, which is so hot.
fn with_hotend(text: &str, real: &str, temp: f32) -> Option<Machine> {
    let path = built()?;
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    let real =
        format!("[mcu]\n[extruder]\nsensor_type: {real}\npullup_resistor: 1000\nsensor_pin: PC0\n");
    boards.other_sensor = hs_cnc::thermistor_of(&hs_cnc::Config::new(&real), "extruder");
    assert!(boards.other_sensor.is_some());
    let mut m = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    m.set_macros(text).unwrap();
    m.blocks[0].set(temp);
    Some(m)
}

const NTC: &str = "ATC Semitec 104NT-4-R025H42G";

#[test]
fn a_hotend_for_400_degrees_is_found_out() {
    for text in [ONE, L] {
        let text = format!("{text}\n{}\n{}\n{HOTEND}", MORE[0], MORE[1]);
        let Some(mut m) = with_hotend(&text, "PT1000", 24.0) else {
            return;
        };
        let mut found = None;
        for _ in 0..40 {
            m.run(1000);
            found = m.macros.take_findings(&[]);
            if found.is_some() {
                break;
            }
        }
        // It did not heat for that, and what it takes for some 150 °C is not told to be a hot nozzle.
        assert!(m.blocks[0].now < 25.0);
        let text = hs_macro::edited(&text, &found.expect("it is found out"));
        assert!(text.contains("\nsensor_type: PT1000\n") && text.contains("\nmax_temp: 415\n"));
        assert!(!text.contains(&format!("sensor_type: {NTC}")));
        let kept = m.macros.kept();
        // From then on it goes by that, and asks once whether it is right.
        let mut m = with_hotend(&text, "PT1000", 24.0).unwrap();
        m.macros.restore(&kept);
        m.run(3000);
        if asks(&m).is_some() {
            presses(&mut m, "They are out");
        }
        assert!(m.until(20, |m| asks(m).is_some_and(|it| it.contains("400 °C"))));
        presses(&mut m, "Yes");
        assert_eq!(asks(&m), None);
        assert!(m.macros.kept().contains("'hotend_found': 0"));
        m.start("M106 S255\nM104 S390\nG4 P600000\n");
        m.run(3000);
        assert_eq!(m.controller.status().fan, 1.0);
        let is_hot = |m: &Machine| m.controller.status().heat[0] > 388.0;
        assert!(m.until(500, is_hot), "{:?}", m.controller.status());
        assert!((m.blocks[0].now - 390.0).abs() < 5.0);
        // And if somebody says that it is not, nothing heats.
        let mut m = with_hotend(&text, "PT1000", 24.0).unwrap();
        m.macros
            .restore(&format!("{kept}, 'screws_are_out': 1").replace("}, ", ", "));
        m.macros.tell("SAVE_VARIABLE VARIABLE=hotend_found VALUE=1");
        assert!(m.until(20, |m| m.controller.status().boards == Boards::Ready));
        assert!(m.macros.tell("_HOTEND_IS_WRONG"));
        let _ = m.controller.command(Command::Errand);
        assert!(m.until(20, |m| matches!(
            m.controller.status().state,
            State::Stopped(_)
        )));
    }
}

#[test]
fn a_usual_hotend_stays_what_it_is() {
    // Cold, and still hot from before: as hot as the other one's sensor would have it look.
    for temp in [24.0, 150.0, 165.0] {
        let text = format!("{ONE}\n{}\n{}\n{HOTEND}", MORE[0], MORE[1]);
        let Some(mut m) = with_hotend(&text, NTC, temp) else {
            return;
        };
        for _ in 0..40 {
            m.run(1000);
            assert!(m.macros.take_findings(&[]).is_none(), "{temp}");
        }
        assert_eq!(m.controller.status().state, State::Idle);
        let is_looked_at = m
            .macros
            .says()
            .lines
            .iter()
            .any(|l| l.contains("it was hot"));
        assert_eq!(
            is_looked_at,
            temp > 100.0,
            "{temp} {:?}",
            m.macros.says().lines
        );
    }
}

#[test]
fn the_usual_hotend_is_found_again() {
    let text = format!("{ONE}\n{}\n{}\n{HOTEND}", MORE[0], MORE[1])
        .replace(NTC, "PT1000")
        .replace("\nusual: PT1000", &format!("\nusual: {NTC}"))
        .replace("\nmax_temp: 305", "\nmax_temp: 415");
    let config = hs_cnc::Config::new(&text);
    for (real, is_in, temp, is) in [
        (NTC, true, 22.0, Some("usual")),
        (NTC, true, 5.0, Some("usual")),
        ("PT1000", true, 22.0, None),
        // Nothing is plugged in: that is no hotend.
        (NTC, false, 22.0, None),
    ] {
        let Some(mut m) = with_hotend(&text, real, temp) else {
            return;
        };
        m.boards.as_mut().unwrap().sensor_in = is_in;
        m.run(15_000);
        let status = m.controller.status();
        println!("{real} {is_in} {temp}: {:?} {:?}", status.state, status.odd);
        let stops = matches!(status.state, State::Stopped(_));
        assert_eq!(stops, is.is_some() || !is_in);
        let found = status
            .odd
            .and_then(|odd| hs_cnc::other_hotend(&config, odd));
        assert_eq!(found, is);
    }
}

#[test]
fn the_nozzle_is_rubbed_over_the_cleaner() {
    for (text, [x, y], off) in [(ONE, [206.5, -15.0], -1.5), (L, [299.5, -7.5], 0.0)] {
        let Some(mut m) = printer(text) else { return };
        types(&mut m, "CLEANER_INSTALLED ON=1");
        m.start("G90\nM109 S170\nG28\nG29 P9 X208 Y-2.5 W32 H4\n");
        let (mut rubs, mut area, mut turns, mut last) = (0, [[f64::MAX; 2], [f64::MIN; 2]], 0, 0.0);
        let (mut low, mut way) = (f64::MAX, 0.0);
        while m.controller.status().state != State::Idle {
            m.step();
            let at = m.position();
            if at[2] < -0.2 && at[1] < y + 4.0 {
                rubs += 1;
                low = low.min(at[2]);
                for i in 0..2 {
                    area[0][i] = f64::min(area[0][i], at[i]);
                    area[1][i] = f64::max(area[1][i], at[i]);
                }
                let by = at[0] - last;
                if by.abs() > 0.001 {
                    turns += u32::from(by.signum() != way);
                    way = by.signum();
                }
            }
            last = at[0];
        }
        println!("{rubs} ms, {area:?}, {turns} turns, {low} mm, {:?}", m.said);
        assert_eq!(
            m.controller.status().ended,
            Some(hs_cnc::Ended::Done),
            "{:?}",
            m.said
        );
        assert_eq!(turns, 14);
        assert!((area[0][0] - (x - 40.0)).abs() < 0.3 && (area[1][0] - (x - 10.0)).abs() < 0.3);
        assert!(area[0][1] > y + off - 0.1 && area[1][1] < y + off + 3.1);
        assert!(area[1][1] - area[0][1] > 2.5);
        // It stays colder for what comes next.
        assert_eq!(m.controller.status().heat_target[0], 0.0);
    }
}
