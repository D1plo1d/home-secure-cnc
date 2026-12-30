// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mains go while a Prusa CORE One prints, and its board says so a moment before it is gone itself.

use hs_boards::Wiring;
use hs_cnc::{Boards, CUT, Command, Ended, Place, Reason, State};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const SAYS: &str = include_str!("../../printers/prusa/gcode.cfg");

fn bed(x: f64, y: f64) -> f64 {
    0.1 * (x / 40.0).sin() + 0.05 * (y / 30.0).cos()
}

fn printer(start: [f64; 3]) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let text = format!("{ONE}\n{SAYS}");
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, start).with_boards(boards);
    machine.set_macros(&text).expect("they make sense");
    machine.bed = bed;
    assert!(machine.until(40, |m| m.controller.status().boards == Boards::Ready));
    Some(machine)
}

fn job() -> String {
    let mut out = String::from(
        "M555 X100 Y96 W40 H44\nM140 S60\nM104 S215\nG28\nG29 P1\nM109 S215\nM190 S60\nG90\nM83\nM106 S100\n",
    );
    for layer in 1..=5 {
        out += &format!("G1 X100 Y100 Z{:.2} F9000\n", 0.2 * f64::from(layer));
        for [x, y] in [[140, 100], [140, 140], [100, 140], [100, 100]] {
            out += &format!("G1 X{x} Y{y} E1.4 F3000\n");
        }
    }
    out + "G1 Z10 F720\nM104 S0\nM140 S0\n"
}

/// How far the nozzle is above the bed.
fn above(m: &Machine) -> f64 {
    let [x, y, z, _] = m.position();
    z - bed(x, y)
}

fn prints(m: &Machine, layer: f64) -> bool {
    let [x, y, _, e] = m.position();
    (110.0..=130.0).contains(&x) && y < 100.2 && e > 1.0 && (above(m) - 0.2 * layer).abs() < 0.05
}

/// Prints until the mains go at that layer, and so many milliseconds later. What is known of it when its board is gone,
/// and where the head stays, if it is.
fn cut_short(layer: f64, later: u32) -> Option<(Place, [f64; 3], Vec<f32>)> {
    let mut m = printer([80.0, 60.0, 20.0])?;
    m.start(&job());
    assert!(
        m.until(900, |m| prints(m, layer)),
        "{:?}",
        m.controller.status().state
    );
    println!("layer {layer} is at {:.4}", above(&m));
    m.run(later);
    m.buttons[CUT] = true;
    m.run(60);
    assert_eq!(m.outputs.heat, [0.0; 2]);
    assert_eq!((m.outputs.fan, m.outputs.nozzle_fan), (0.0, 0.0));
    let before = m.controller.status().heat_target;
    let mut took = 60;
    while m.controller.status().state != State::Waiting(Reason::Power) {
        m.run(1);
        took += 1;
        assert!(took < 1000);
    }
    println!("off the print after {took} ms");
    assert!(took < 450, "{took}");
    assert!(above(&m) > 0.2 * layer + 0.6, "{}", above(&m));
    assert_eq!(m.controller.status().heat_target, before);
    let place = m.controller.place().expect("it can go on");
    let stands = place.stands.expect("it is known how high it is");
    // As soon as its motors are switched on again that is where the one that lifts it goes.
    let boards = m.boards.as_ref().unwrap();
    let round = f64::from(boards.rounds(0)[2]);
    let mut is = m.position();
    // Its pin is not inverted, or the other way round: whichever, a round is 0.16 mm.
    let up = if ONE.contains("dir_pin: !PD2") {
        round
    } else {
        1024.0 - round
    };
    is[2] -= if up > 512.0 { up - 1024.0 } else { up } / 1024.0 * 0.16;
    // Its own zero is where it has found the bed, within some micrometres.
    assert!(
        (is[2] - f64::from(stands)).abs() < 0.06,
        "{} and {stands}",
        is[2]
    );
    Some((place, [is[0] + 0.3, is[1] - 0.2, is[2]], m.measured()))
}

#[test]
fn it_goes_on_by_itself_once_the_power_is_back() {
    for (layer, later) in [(1.0, 0), (3.0, 137), (4.0, 611)] {
        let Some((place, at, heights)) = cut_short(layer, later) else {
            return;
        };
        let mut m = printer(at).unwrap();
        m.heights = heights;
        let text = job();
        m.return_to(&text, &place);
        let next = |m: &Machine| prints(m, layer + 1.0);
        let done = m.until(900, next);
        assert!(
            done,
            "{:?}, {:?}",
            m.controller.status().ended,
            m.position()
        );
        println!("layer {} is at {:.4}", layer + 1.0, above(&m));
        assert!(
            (above(&m) - 0.2 * (layer + 1.0)).abs() < 0.04,
            "{}",
            above(&m)
        );
        assert!(m.finish(200));
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
    }
}

#[test]
fn it_goes_on_if_the_power_stays() {
    let Some(mut m) = printer([80.0, 60.0, 20.0]) else {
        return;
    };
    m.start(&job());
    assert!(m.until(900, |m| prints(m, 2.0)));
    let was = above(&m);
    m.buttons[CUT] = true;
    m.run(700);
    m.buttons[CUT] = false;
    m.run(1000);
    assert_eq!(m.controller.status().state, State::Waiting(Reason::Power));
    // It gets as hot as it was, and lays down the rest.
    assert!(
        m.until(60, |m| prints(m, 2.0)),
        "{:?}",
        m.controller.status()
    );
    m.run(2000);
    assert!(
        m.until(60, |m| prints(m, 3.0)),
        "{:?}",
        m.controller.status()
    );
    assert!(
        (above(&m) - was - 0.2).abs() < 0.03,
        "{} after {was}",
        above(&m)
    );
    assert!(m.finish(200));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn somebody_can_give_up_meanwhile() {
    let Some(mut m) = printer([80.0, 60.0, 20.0]) else {
        return;
    };
    m.start(&job());
    assert!(m.until(900, |m| prints(m, 1.0)));
    m.buttons[CUT] = true;
    m.run(700);
    m.controller.command(Command::Cancel).unwrap();
    m.buttons[CUT] = false;
    // The nozzle is emptied before it is over.
    let over = |m: &motion_sim::machine::Machine| m.controller.status().state == State::Idle;
    assert!(m.until(120, over));
    assert_eq!(m.controller.status().ended, Some(Ended::Cancelled));
}
