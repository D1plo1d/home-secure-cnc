// SPDX-License-Identifier: AGPL-3.0-or-later

//! G-code that asks something of the machine, or has it do what no print does: feeling the bed,
//! turning one motor, going round and round, tuning a heater, and leaving out an object that went
//! wrong.

use hs_cnc::{Command, Ended, Settings, State, Told, Trouble, object};
use motion_sim::machine::Machine;

const ALL: Command = Command::Home([true; 3]);

const SLINGER: &str = "
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 10
max_z_accel: 200
[stepper_x]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 235
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 235
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
endstop_pin: probe:z_virtual_endstop
position_max: 250
position_min: -3
homing_speed: 8
[probe]
x_offset: -30
y_offset: 5
z_offset: 0.8
[extruder]
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 260
min_extrude_temp: 0
[force_move]
enable_force_move: True
[sdcard_loop]
[exclude_object]
[screws_tilt_adjust]
screw1: 60, 30
screw1_name: front left
screw2: 200, 30
screw3: 200, 200
screw4: 60, 200
speed: 100
screw_thread: CW-M4
[bed_tilt]
points:
    50, 20
    220, 20
    220, 200
    50, 200
speed: 100
[home_secure]
filament_path: 100
";

/// A bed that leans, and is flat.
fn leans(x: f64, y: f64) -> f64 {
    0.002 * (x - 117.0) - 0.001 * (y - 117.0)
}

fn machine() -> Machine {
    let read = Settings::read(SLINGER).unwrap();
    let mut m = Machine::new(read.profile, [80.0, 30.0, 12.0]);
    m.bed = leans;
    m.controller.command(ALL).unwrap();
    assert!(m.until(200, |m| {
        let status = m.controller.status();
        status.state == State::Idle && !status.moving
    }));
    m
}

/// Runs this after homing, and says what came of it.
fn told(m: &mut Machine, job: &str) -> Told {
    m.start(job);
    assert!(m.finish(900), "{job}: {:?}", m.controller.status().state);
    let status = m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{job}");
    status.told
}

fn close(a: f32, b: f64, by: f64) {
    assert!((f64::from(a) - b).abs() < by, "{a} is not {b}");
}

#[test]
fn it_says_how_high_the_bed_is() {
    let mut m = machine();
    // Z is zero where it homed, whatever is under the probe there.
    let [x, y, ..] = m.position();
    let zero = leans(x - 30.0, y + 5.0);
    let Told::Probe([x, y, z]) = told(&mut m, "G90\nG1 X150 Y80 Z8 F6000\nPROBE\n") else {
        panic!("it says something else");
    };
    close(x, 120.0, 0.01);
    close(y, 85.0, 0.01);
    close(z, leans(120.0, 85.0) - zero, 0.02);
    let before = m.controller.status().tells;
    let accuracy = "G1 X100 Y100 Z8 F6000\nPROBE_ACCURACY SAMPLES=6 SAMPLE_RETRACT_DIST=1.5\n";
    let Told::Accuracy([most, least, mean, middle, sigma]) = told(&mut m, accuracy) else {
        panic!("it says something else");
    };
    let at = leans(70.0, 105.0) - zero;
    for height in [most, least, mean, middle] {
        close(height, at, 0.02);
    }
    assert!((0.0..0.005).contains(&sigma) && most >= least);
    assert_eq!(m.controller.status().tells, before + 1);
}

#[test]
fn it_says_how_far_to_turn_each_screw() {
    let mut m = machine();
    let Told::Screws(heights, base) = told(&mut m, "SCREWS_TILT_CALCULATE\n") else {
        panic!("it says something else");
    };
    let places = [[60.0, 30.0], [200.0, 30.0], [200.0, 200.0], [60.0, 200.0]];
    for (height, [x, y]) in heights.iter().zip(places) {
        let more = leans(x - 30.0, y + 5.0) - leans(30.0, 35.0);
        close(height.unwrap() - base, more, 0.02);
        assert!(height.is_some_and(|height| height.is_finite()));
    }
    assert!(heights[4..].iter().all(Option::is_none));
    // The highest is what the others go up to, if all are to be turned one way.
    let Told::Screws(heights, base) = told(&mut m, "SCREWS_TILT_CALCULATE DIRECTION=CW\n") else {
        panic!("it says something else");
    };
    let all = heights.iter().flatten().copied();
    assert_eq!(base, all.fold(f32::MIN, f32::max));
    m.start("SCREWS_TILT_CALCULATE MAX_DEVIATION=0.1\n");
    assert!(m.finish(900));
    let ended = m.controller.status().ended;
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::Uneven, _))),
        "{ended:?}"
    );
}

#[test]
fn a_bed_that_leans_is_made_up_for() {
    let mut m = machine();
    let Told::Tilt([x, y, _]) = told(&mut m, "BED_TILT_CALIBRATE\n") else {
        panic!("it says something else");
    };
    close(x, 0.002, 1e-4);
    close(y, -0.001, 1e-4);
    // From then on the nozzle goes along the bed.
    m.watch();
    told(
        &mut m,
        "G90\nM83\nG1 X60 Y60 Z0.3 F6000\nG1 X200 E5 F3000\nG1 Y200 E5\n",
    );
    let path = m.path.take().unwrap();
    let laid = path.windows(2).filter(|w| w[1][3] - w[0][3] > 1e-4);
    let gaps: Vec<f64> = laid.map(|w| w[1][2] - leans(w[1][0], w[1][1])).collect();
    assert!(gaps.len() > 1000);
    let (low, high) = gaps
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), g| (l.min(*g), h.max(*g)));
    assert!(high - low < 0.03, "{low} {high}");
}

#[test]
fn one_motor_turns_alone() {
    let mut m = machine();
    let before = m.position();
    m.watch();
    told(&mut m, "STEPPER_BUZZ STEPPER=stepper_x\n");
    let path = m.path.take().unwrap();
    let away = |p: &[f64; 4]| p[0] - before[0];
    let most = path.iter().map(away).fold(f64::MIN, f64::max);
    assert!((most - 1.0).abs() < 0.03, "{most}");
    // There and back, ten times.
    let ups = path
        .windows(2)
        .filter(|w| away(&w[0]) < 0.5 && away(&w[1]) >= 0.5);
    assert_eq!(ups.count(), 10);
    assert!((m.position()[0] - before[0]).abs() < 0.02);
    let job = "FORCE_MOVE STEPPER=stepper_y DISTANCE=-12.5 VELOCITY=20 ACCEL=100\n";
    told(&mut m, job);
    assert!((m.position()[1] - before[1] + 12.5).abs() < 0.02);
    // As with Klipper it does not know that anything moved, and goes on from there.
    let y = m.position()[1];
    told(&mut m, "G90\nG1 X100 F3000\n");
    assert!((m.position()[1] - y).abs() < 0.02);
    let job = "SET_KINEMATIC_POSITION X=100 Y=100 Z=10\nG90\nG1 X110 F3000\n";
    let from = m.position();
    told(&mut m, job);
    assert!((m.position()[0] - from[0] - 10.0).abs() < 0.02);
}

#[test]
fn part_of_a_job_goes_round() {
    let mut m = machine();
    m.watch();
    let job = "G90\nM83\nG1 X20 Y20 Z5 F6000\nSDCARD_LOOP_BEGIN COUNT=3\nG91\nG1 X10\n\
               SDCARD_LOOP_BEGIN COUNT=2\nG1 Y5\nSDCARD_LOOP_END\nG90\nSDCARD_LOOP_END\n";
    told(&mut m, job);
    let [x, y, ..] = m.position();
    assert!(
        (x - 50.0).abs() < 0.02 && (y - 50.0).abs() < 0.02,
        "{x} {y}"
    );
    // It goes on for ever, until it is told not to.
    m.start("G90\nSDCARD_LOOP_BEGIN COUNT=0\nG1 X60\nG1 X70\nSDCARD_LOOP_END\nG1 X120\n");
    m.run(20_000);
    assert_eq!(m.controller.status().state, State::Running);
    m.controller.command(Command::Cancel).unwrap();
    assert!(m.finish(60));
}

#[test]
fn a_heater_is_tuned() {
    let mut m = machine();
    told(&mut m, "PID_CALIBRATE HEATER=extruder TARGET=200\n");
    let tuned = m.controller.status().tuned;
    assert!(tuned[0].is_some(), "it says what came of it");
}

#[test]
fn an_object_is_left_out() {
    let square = |name: &str, x: f64| {
        let far = x + 20.0;
        format!(
            "EXCLUDE_OBJECT_START NAME={name}\nG1 X{x} Y50 F9000\nG1 E1 F1800\nG1 X{far} E1 F3000\n\
             G1 Y70 E1\nG1 X{x} E1\nG1 Y50 E1\nG1 E-1 F1800\nEXCLUDE_OBJECT_END NAME={name}\n"
        )
    };
    let mut job = String::from("G90\nM83\nG1 E-1 F1800\n");
    for layer in 1..=12 {
        job += &format!("G1 Z{:.1} F600\n", 0.4 * f64::from(layer) + 1.0);
        job += &square("left", 50.0);
        job += &square("right", 120.0);
    }
    let mut m = machine();
    m.watch();
    m.start(&job);
    // Somebody sees that one has come off.
    assert!(m.until(60, |m| m.position()[3] > 45.0));
    let z = m.position()[2];
    let command = Command::LeaveOut(object(b"left"), true);
    m.controller.command(command).unwrap();
    assert!(m.finish(200));
    let status = m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done));
    let path = m.path.take().unwrap();
    let laid = |low: f64, high: f64| {
        let lays = path.windows(2).filter(|w| w[1][3] - w[0][3] > 1e-4);
        lays.filter(|w| (low..high).contains(&w[1][0]) && w[1][0] != w[0][0])
            .map(|w| w[1][2])
            .fold(f64::MIN, f64::max)
    };
    let (left, right) = (laid(49.0, 71.0), laid(119.0, 141.0));
    assert!((right - 5.8).abs() < 0.01, "{right}");
    // What had been read already is still made: ten seconds of it, which is not three layers.
    assert!((0.0..1.3).contains(&(left - z)), "{left} {z}");
}
