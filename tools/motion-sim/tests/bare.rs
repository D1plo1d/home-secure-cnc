// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machines without a print head, and those that nothing moves: Klipper's `kinematics: none`.

use hs_cnc::{Command, Ended, Refusal, Settings, State, Trouble};
use motion_sim::machine::Machine;

const AXES: &str = "
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
[stepper_x]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 200
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 200
[stepper_z]
rotation_distance: 8
microsteps: 16
position_endstop: 0
position_max: 200
";

const BED: &str = "
[heater_bed]
heater_pin: gpio7
sensor_type: Generic 3950
sensor_pin: gpio54
control: watermark
max_temp: 120
";

const STILL: &str = "
[printer]
kinematics: none
max_velocity: 300
max_accel: 3000
";

const MANUAL: &str = "
[manual_stepper arm]
step_pin: gpio7
dir_pin: gpio8
endstop_pin: ^gpio9
rotation_distance: 40
microsteps: 16
velocity: 7
accel: 500
[output_pin lamp]
pin: gpio57
pwm: true
[fan]
pin: gpio56
";

fn machine(text: &str) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    Machine::new(settings.profile, [40.0, 60.0, 20.0])
}

fn does(m: &mut Machine, job: &str) -> Option<Ended> {
    m.start(job);
    m.finish(3000);
    assert_eq!(m.motors.bad_pulses, 0);
    let state = m.controller.status().state;
    assert!(!matches!(state, State::Stopped(_)), "{state:?}");
    m.controller.status().ended
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 0.02, "{a} and {b}");
}

fn fails(m: &mut Machine, job: &str, why: Trouble) {
    let ended = does(m, job);
    assert!(
        matches!(ended, Some(Ended::Failed(is, _)) if is == why),
        "{job}: {ended:?}"
    );
}

#[test]
fn one_without_a_head_goes_everywhere() {
    let mut m = machine(&format!("{AXES}{BED}"));
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.finish(300), "{:?}", m.controller.status());
    assert_eq!(
        does(&mut m, "G28\nG1 X50 Y60 Z5 F3000\nM400\n"),
        Some(Ended::Done)
    );
    let at = m.position();
    close(at[0], 50.0);
    close(at[1], 60.0);
    close(at[2], 5.0);
    assert_eq!(
        does(&mut m, "M190 S50\nM104 S0\nM109 S0\nM140 S0\n"),
        Some(Ended::Done)
    );
}

#[test]
fn one_without_a_head_has_nothing_to_push_or_to_heat() {
    let mut m = machine(&format!("{AXES}{BED}"));
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.finish(300));
    fails(&mut m, "G1 X50 E2 F3000\n", Trouble::CannotDo);
    fails(&mut m, "M104 S200\n", Trouble::CannotDo);
    fails(&mut m, "M109 S200\n", Trouble::CannotDo);
    assert_eq!(
        m.controller.command(Command::Heat(0, 200.0)),
        Err(Refusal::CannotDo)
    );
    assert_eq!(m.motors.height(3), 0.0);
}

#[test]
fn one_that_nothing_moves_makes_no_steps() {
    let mut m = machine(&format!("{STILL}{MANUAL}"));
    let before = m.ms;
    // Klipper's own test of it goes to places without homing, and after homing, which does nothing.
    assert_eq!(
        does(
            &mut m,
            "G28\nG1 X20 Y20 Z10 F6000\nG1 X-300 F6000\nM106 S255\nG4 P1000\n"
        ),
        Some(Ended::Done)
    );
    // It takes as long as it would.
    let took = f64::from(m.ms - before) / 1000.0;
    assert!((4.4..5.5).contains(&took), "{took}");
    for line in 0..4 {
        assert_eq!(m.motors.height(line), 0.0, "{line}");
    }
    assert_eq!(m.controller.status().state, State::Idle);
    fails(&mut m, "M83\nG1 X20 E1\n", Trouble::CannotDo);
}

#[test]
fn its_other_motors_go() {
    let mut m = machine(&format!("{STILL}{MANUAL}"));
    let job = "MANUAL_STEPPER STEPPER=arm ENABLE=1\nMANUAL_STEPPER STEPPER=arm SET_POSITION=0\nMANUAL_STEPPER STEPPER=arm MOVE=10 SPEED=10\nMANUAL_STEPPER STEPPER=arm MOVE=5\nMANUAL_STEPPER STEPPER=arm MOVE=12 SPEED=12 ACCEL=9000.2\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(4), 12.0);
    let job = "MANUAL_STEPPER STEPPER=arm GCODE_AXIS=A\nG28\nG1 X20 Y20 Z10\nG1 A10 X22\nGET_POSITION\nM114\nMANUAL_STEPPER STEPPER=arm GCODE_AXIS=\nG1 X15\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(4), 10.0);
    m.start("SET_PIN PIN=lamp VALUE=0.5\nG4 P3000\n");
    m.run(1000);
    assert_eq!(m.controller.status().extras[0][0], 0.5);
}

/// An extruder on a bench, to find out how much it pushes.
#[test]
fn an_extruder_goes_without_axes() {
    let extruder = "[extruder]\nrotation_distance: 23.0\nmicrosteps: 16\nnozzle_diameter: 0.4\nsensor_type: EPCOS 100K B57560G104F\ncontrol: pid\npid_kp: 21.5\npid_ki: 1.06\npid_kd: 109\nmax_temp: 260\n[home_secure]\nfilament_path: 0\n";
    let mut m = machine(&format!("{STILL}{extruder}"));
    assert_eq!(
        does(&mut m, "M109 S200\nM83\nG1 E10 F120\n"),
        Some(Ended::Done)
    );
    close(m.motors.height(3), 10.0);
}
