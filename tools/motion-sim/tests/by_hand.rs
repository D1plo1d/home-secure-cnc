// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machines without switches on some of their axes, or on any: a person pushes them to their
//! ends, and says so.

use hs_cnc::{Command, Ended, Kind, Refusal, Settings, State, Why};
use motion_sim::machine::{LASER, MIXED, Machine};

const ALL: Command = Command::Home([true; 3]);

/// A small router as they are sold for a desk: three screws, and no switch at all.
const ROUTER: &str = "\
[printer]
kinematics: cartesian
max_velocity: 30
max_accel: 200
max_z_velocity: 10
max_z_accel: 50
[stepper_x]
rotation_distance: 4
microsteps: 16
endstop_pin: none
position_endstop: 0
position_max: 300
[stepper_y]
rotation_distance: 4
microsteps: 16
endstop_pin: none
position_endstop: 0
position_max: 180
[stepper_z]
rotation_distance: 4
microsteps: 16
endstop_pin: NONE
position_endstop: 0
position_min: -45
position_max: 0
[spindle]
max_speed: 10000
[home_secure]
";

fn machine(settings: &str, start: [f64; 3]) -> Machine {
    let mut machine = Machine::new(Settings::read(settings).unwrap().profile, start);
    machine.step();
    machine
}

fn without(settings: &str, pin: &str) -> String {
    assert!(settings.contains(pin));
    settings.replace(pin, "none")
}

#[test]
fn a_router_without_switches_goes_where_it_should() {
    let mut m = machine(ROUTER, [120.0, 60.0, -20.0]);
    let status = m.controller.status();
    assert!(status.lost && !status.holds, "{status:?}");
    // Nothing that would have it go somewhere, until somebody says where it is.
    for command in [ALL, Command::Start(10)] {
        assert_eq!(m.controller.command(command), Err(Refusal::ByHand));
    }
    let jog = Command::Jog([10.0, 0.0, 0.0], 10.0);
    assert_eq!(m.controller.command(jog), Err(Refusal::NotHomed));

    assert!(m.push([0.0; 3]));
    m.controller.command(Command::Here).unwrap();
    assert!(m.finish(5));
    let status = m.controller.status();
    assert!(status.homed == [true; 3] && !status.lost && status.holds);
    // It holds now, and does not turn a motor for that.
    assert!(!m.push([5.0; 3]) && m.controller.steps() == [0; 4]);
    // To home is nothing to do, and does no harm.
    m.controller.command(ALL).unwrap();
    assert!(m.finish(5));
    assert_eq!(m.controller.steps(), [0; 4]);

    m.start("G21 G90\nG28\nG0 X50 Y40\nM3 S8000\nG1 Z-10 F300\nG1 X80 F600\nG0 Z0\nM5\n");
    m.watch();
    assert!(m.finish(120));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    let far = m.path.as_ref().unwrap().iter().map(|at| at[0]);
    assert!((far.fold(0.0, f64::max) - 80.0).abs() < 0.02);
    assert_eq!(m.motors.bad_pulses, 0);

    // It is kept inside as any other.
    let out = Command::Jog([-90.0, 0.0, 0.0], 10.0);
    assert_eq!(m.controller.command(out), Err(Refusal::OutOfBounds));
}

#[test]
fn after_a_stop_or_when_let_go_it_has_to_be_pushed_again() {
    let mut m = machine(ROUTER, [120.0, 60.0, -20.0]);
    assert_eq!(m.controller.command(Command::LetGo), Ok(()));
    for command in [Command::Stop, Command::LetGo] {
        assert!(m.push([0.0; 3]));
        m.controller.command(Command::Here).unwrap();
        assert!(m.finish(5));
        m.controller.command(command).unwrap();
        let _ = m.controller.command(Command::Clear);
        let status = m.controller.status();
        assert!(status.lost && !status.holds, "{command:?}");
        assert_eq!(m.controller.command(ALL), Err(Refusal::ByHand));
    }
    // Not in the middle of something.
    m.push([0.0; 3]);
    m.controller.command(Command::Here).unwrap();
    assert!(m.finish(5));
    m.start("G1 X20 F600\n");
    m.run(500);
    for command in [Command::Here, Command::LetGo] {
        assert_eq!(m.controller.command(command), Err(Refusal::Busy));
    }
    assert!(m.finish(20));
    // It still knows where it is after that.
    assert!(!m.controller.status().lost);
}

#[test]
fn one_with_a_switch_on_x_alone_homes_that() {
    let settings = without(LASER, "^!PA1");
    let mut m = machine(&settings, [120.0, 60.0, 0.0]);
    let status = m.controller.status();
    assert!(status.lost && !status.holds, "a flat one does not hold");
    assert!(m.push([120.0, 0.0, 0.0]));
    m.controller.command(Command::Here).unwrap();
    m.run(200);
    assert_eq!(m.controller.status().state, State::Homing);
    assert!(m.finish(60));
    assert_eq!(m.controller.status().homed, [true; 3]);
    let ([x, y, ..], [says, ..]) = (m.position(), m.controller.status().position);
    assert!((x - f64::from(says)).abs() < 0.02 && x < 6.0, "{x} {says}");
    assert!(y.abs() < 0.01, "{y}");
    // Home again: X looks for its switch, and Y stays.
    m.controller.command(ALL).unwrap();
    assert!(m.finish(60));
    assert!(m.position()[1].abs() < 0.01);
}

#[test]
fn a_print_head_on_one_is_pushed_too() {
    let settings = without(&without(MIXED, "^!PA0"), "^!PA1");
    let mut m = machine(&settings, [120.0, 60.0, 30.0]);
    assert!(m.push([0.0, 0.0, 30.0]));
    m.controller.command(Command::Here).unwrap();
    // Z has a switch, and finds the bed by itself.
    assert!(m.finish(60));
    assert_eq!(m.controller.status().homed, [true; 3]);
    m.start("G28\nG90\nM83\nM109 S200\nG1 Z0.2 F600\nG0 X100 Y100 F6000\nG1 X120 E2 F1200\n");
    m.watch();
    assert!(m.finish(600));
    let status = m.controller.status();
    assert_eq!(
        (status.ended, status.tool),
        (Some(Ended::Done), Kind::Printer)
    );
    let [x, y, z, _] = m.position();
    let off = [x - 120.0, y - 100.0, z - 0.2].map(f64::abs);
    assert!(off.iter().all(|off| *off < 0.03), "{off:?}");
}

#[test]
fn it_is_pushed_to_the_end_that_was_said() {
    let settings = ROUTER.replacen("position_endstop: 0", "position_endstop: 300", 1);
    let mut m = machine(&settings, [120.0, 60.0, -20.0]);
    m.push([300.0, 0.0, 0.0]);
    m.controller.command(Command::Here).unwrap();
    assert!(m.finish(5));
    assert_eq!(m.controller.status().position, [300.0, 0.0, 0.0]);

    let wrong = |text: String| {
        let wrong = Settings::read(&text).unwrap_err();
        (wrong.section, wrong.key, wrong.why)
    };
    let middle = ROUTER.replacen("position_endstop: 0", "position_endstop: 150", 1);
    let clash = ("stepper_x", "position_endstop", Why::Clash);
    assert_eq!(wrong(middle), clash);
    // Nobody can say well enough by hand how high a nozzle is.
    let z = ("stepper_z", "endstop_pin", Why::NoSwitch);
    assert_eq!(wrong(without(MIXED, "^!PA5")), z);
}
