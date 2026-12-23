// SPDX-License-Identifier: AGPL-3.0-or-later

//! A machine of which nobody knows how far its motors move it is measured, one motor at
//! a time, and does nothing else until then.

use hs_cnc::{Command, Refusal, Settings, State};
use motion_sim::machine::Machine;

/// How far one turn really goes: a belt, a screw and an extruder.
const TRUE: [f32; 4] = [40.0, 32.0, 8.0, 23.6];

fn settings(moves: &str, unmeasured: &str) -> Settings {
    let axis = "microsteps: 16\nendstop_pin: ^!\nposition_max: 220\nhoming_positive_dir: false\n";
    let heat = "sensor_type: Generic 3950\nmax_temp: 260\ncontrol: watermark\n";
    let text = format!(
        "[printer]\nkinematics: {moves}\nmax_velocity: 200\nmax_accel: 1000\nmax_z_velocity: 5\n\
         max_z_accel: 100\n[stepper_x]\n{axis}[stepper_y]\n{axis}[stepper_z]\n{axis}position_endstop: 0\n\
         [extruder]\nmicrosteps: 16\nnozzle_diameter: 0.4\n{heat}[heater_bed]\n{heat}\
         [home_secure]\nunmeasured: {unmeasured}\n"
    );
    Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}\n{text}"))
}

fn machine(moves: &str, start: [f64; 3]) -> Machine {
    let all = settings(moves, "turn-x turn-y turn-z turn-e end-x end-y path");
    let mut machine = Machine::new(all.profile, start);
    // Two hundred steps of 16 parts a turn.
    machine.really(TRUE.map(|turn| 3200.0 / turn));
    machine
}

fn rest(machine: &mut Machine) {
    machine.step();
    assert!(machine.until(120, |m| !m.controller.status().moving));
    // What is on its way to the pins.
    (0..20).for_each(|_| machine.step());
}

#[test]
fn each_motor_turns_as_far_as_it_is_asked_to() {
    let mut machine = machine("cartesian", [110.0, 110.0, 60.0]);
    for (axis, turns) in [
        (0, 1.25),
        (0, -1.25),
        (1, 0.125),
        (2, 2.5),
        (2, -2.5),
        (3, 2.0),
    ] {
        let from = machine.position();
        let ask = Command::Turn(axis, turns, 0.25);
        machine.controller.command(ask).unwrap();
        machine.step();
        assert_eq!(machine.controller.command(ask), Err(Refusal::Busy));
        rest(&mut machine);
        let (to, turned) = (machine.position(), machine.controller.status().turned);
        assert!(
            (turned - turns).abs() < 0.001,
            "{axis}: {turned} and not {turns}"
        );
        for i in 0..4 {
            let far = if i == axis {
                f64::from(turns * TRUE[i])
            } else {
                0.0
            };
            assert!(
                (to[i] - from[i] - far).abs() < 0.02,
                "{axis}: {from:?} {to:?}"
            );
        }
    }
    assert_eq!(machine.motors.bad_pulses, 0);
}

#[test]
fn a_corexy_goes_straight() {
    let mut machine = machine("corexy", [110.0, 110.0, 60.0]);
    machine.really([40.0, 40.0, 8.0, 23.6].map(|turn| 3200.0 / turn));
    machine
        .controller
        .command(Command::Turn(0, 1.0, 0.25))
        .unwrap();
    rest(&mut machine);
    let [x, y, ..] = machine.position();
    assert!(
        (x - 150.0).abs() < 0.02 && (y - 110.0).abs() < 0.02,
        "{x} {y}"
    );
}

#[test]
fn nothing_else_moves_before_that() {
    let mut machine = machine("cartesian", [110.0, 110.0, 60.0]);
    for command in [
        Command::Home([true; 3]),
        Command::Jog([1.0; 3], 5.0),
        Command::Nudge(0, 10.0),
        Command::Nudge(3, 10.0),
        Command::Extrude(5.0, 5.0),
        Command::Trim(-0.1),
        Command::TouchOff(0.0),
        Command::Level,
        Command::Start(10),
    ] {
        let said = machine.controller.command(command);
        // What needs a warm nozzle or a place says one or the other.
        assert_eq!(said, Err(Refusal::Unmeasured), "{command:?}");
    }
    for never in [
        Command::Turn(4, 1.0, 0.2),
        Command::Turn(0, 21.0, 0.2),
        Command::Turn(0, f32::NAN, 0.2),
        Command::Turn(0, 1.0, 0.0),
        Command::Turn(0, 1.0, f32::NAN),
    ] {
        assert_eq!(machine.controller.command(never), Err(Refusal::CannotDo));
    }
    // What is known is not turned like that: it can go home first.
    let mut known = Machine::new(motion_sim::machine::printer_profile(), [50.0; 3]);
    let turn = Command::Turn(0, 1.0, 0.2);
    assert_eq!(known.controller.command(turn), Err(Refusal::CannotDo));
}

#[test]
fn it_stops_at_a_switch_and_when_told_to() {
    // Much nearer to the end than whoever asks for it thinks.
    let mut machine = machine("cartesian", [6.0, 110.0, 60.0]);
    machine
        .controller
        .command(Command::Turn(0, -1.0, 0.25))
        .unwrap();
    rest(&mut machine);
    let x = machine.position()[0];
    assert!(
        (-3.0..=0.0).contains(&x),
        "it rests just past the switch: {x}"
    );
    let turned = f64::from(machine.controller.status().turned);
    assert!((turned * 40.0 - (x - 6.0)).abs() < 0.1, "{turned} turns");
    assert_eq!(machine.controller.status().state, State::Idle);
    // Off it again, although it is still pressed.
    machine
        .controller
        .command(Command::Turn(0, 1.0, 0.25))
        .unwrap();
    rest(&mut machine);
    assert!((machine.position()[0] - x - 40.0).abs() < 0.02);
    // By nothing: at once, or as good as.
    machine
        .controller
        .command(Command::Turn(0, 2.0, 0.25))
        .unwrap();
    (0..1000).for_each(|_| machine.step());
    machine
        .controller
        .command(Command::Turn(0, 0.0, 0.0))
        .unwrap();
    let from = machine.position()[0];
    rest(&mut machine);
    let on = machine.position()[0] - from;
    assert!((0.0..3.0).contains(&on), "it goes on for {on} mm");
    assert_eq!(machine.motors.bad_pulses, 0);
}

#[test]
fn a_heater_is_tuned_while_nobody_waits_for_it() {
    let mut machine = machine("cartesian", [110.0, 110.0, 60.0]);
    for (which, to) in [(0, 210.0), (1, 60.0)] {
        machine
            .controller
            .command(Command::Tune(which, to))
            .unwrap();
        machine.step();
        assert!(machine.controller.status().tuning[which]);
        assert!(machine.until(3600, |m| !m.controller.status().tuning[which]));
        let tuned = machine.controller.status().tuned[which].expect("it has found them");
        assert!(tuned.iter().all(|k| *k > 0.0), "{tuned:?}");
        assert_eq!(machine.controller.status().heat_target[which], 0.0);
    }
    assert_eq!(
        machine.controller.command(Command::Tune(0, 255.0)),
        Err(Refusal::TooHot)
    );
    // Somebody changes their mind.
    machine.controller.command(Command::Tune(0, 200.0)).unwrap();
    machine.controller.command(Command::Heat(0, 0.0)).unwrap();
    assert_eq!(machine.controller.status().tuning, [false; 2]);
}
