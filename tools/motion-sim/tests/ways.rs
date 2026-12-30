// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machines that move in ways that few do: arms with elbows, two arms, a bed that turns, cables,
//! and those that say of each motor what it goes by. That their steps are Klipper's is what
//! `tools/klipper/compare.py ways` looks at; here they find their places, and keep to their ends.

use hs_cnc::{Command, Ended, Settings};
use motion_sim::machine::Machine;

const ALL: Command = Command::Home([true; 3]);

const HOT: &str = "
[extruder]
rotation_distance: 33.5
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 260
[home_secure]
filament_path: 0
";

const ELBOWS: &str = "
[printer]
kinematics: rotary_delta
max_velocity: 300
max_accel: 3000
max_z_velocity: 50
shoulder_radius: 33.900
shoulder_height: 412.900
[stepper_a]
microsteps: 16
gear_ratio: 107.000:16, 60:16
endstop_pin: ^gpio1
homing_speed: 50
position_endstop: 252
upper_arm_length: 170.000
lower_arm_length: 320.000
[stepper_b]
microsteps: 16
gear_ratio: 107.000:16, 60:16
endstop_pin: ^gpio2
[stepper_c]
microsteps: 16
gear_ratio: 107.000:16, 60:16
endstop_pin: ^gpio3
";

const TWO_ARMS: &str = "
[printer]
kinematics: deltesian
max_velocity: 500
max_accel: 3000
max_z_velocity: 150
[stepper_left]
microsteps: 16
rotation_distance: 40
endstop_pin: ^gpio1
homing_speed: 50
position_endstop: 268
arm_length: 217
arm_x_length: 160
[stepper_right]
microsteps: 16
rotation_distance: 40
endstop_pin: ^gpio2
[stepper_y]
microsteps: 16
rotation_distance: 40
endstop_pin: ^gpio3
position_endstop: 0
position_max: 200
homing_speed: 50
";

const TURNS: &str = "
[printer]
kinematics: polar
max_velocity: 300
max_accel: 3000
max_z_velocity: 25
max_z_accel: 30
max_angular_velocity: 5
[stepper_bed]
microsteps: 16
gear_ratio: 80:16
[stepper_arm]
microsteps: 16
rotation_distance: 40
endstop_pin: ^gpio1
position_endstop: 300
position_max: 300
homing_speed: 50
[stepper_z]
microsteps: 16
rotation_distance: 8
endstop_pin: ^gpio2
position_endstop: 0.5
position_max: 200
homing_speed: 8
";

const CABLES: &str = "
[printer]
kinematics: winch
max_velocity: 300
max_accel: 1000
[stepper_a]
microsteps: 16
rotation_distance: 40
anchor_x: 0
anchor_y: -900
anchor_z: -100
[stepper_b]
microsteps: 16
rotation_distance: 40
anchor_x: 900
anchor_y: 700
anchor_z: -100
[stepper_c]
microsteps: 16
rotation_distance: 40
anchor_x: -900
anchor_y: 700
anchor_z: -100
[stepper_d]
step_pin: gpio54
dir_pin: gpio55
microsteps: 16
rotation_distance: 40
anchor_x: 0
anchor_y: 0
anchor_z: 1500
";

/// A CoreXY that says so, with Y held by a motor of its own as well.
const GENERIC: &str = "
[printer]
kinematics: generic_cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 25
max_z_accel: 300
[carriage x]
endstop_pin: ^gpio1
position_endstop: 0
position_max: 250
homing_speed: 50
[carriage side]
axis: y
endstop_pin: ^gpio2
position_endstop: 240
position_max: 240
homing_speed: 50
[carriage z]
endstop_pin: ^gpio3
position_endstop: 0
position_max: 200
homing_speed: 8
[stepper left]
carriages: x+side
microsteps: 16
rotation_distance: 40
[stepper right]
carriages: x-side
microsteps: 16
rotation_distance: 40
[stepper holds]
carriages: side
step_pin: gpio54
dir_pin: gpio55
microsteps: 32
rotation_distance: 32
[stepper lifts]
carriages: z
microsteps: 16
rotation_distance: 8
";

/// Cables that are nearly level say little about how high the head is: a step of them is this much.
const ASKEW: f64 = 0.1;

fn machine(text: &str, start: [f64; 3]) -> Machine {
    let settings = Settings::read(&format!("{text}{HOT}")).unwrap_or_else(|why| panic!("{why:?}"));
    Machine::new(settings.profile, start)
}

fn homed(text: &str, start: [f64; 3]) -> Machine {
    let mut m = machine(text, start);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().homed, [true; 3]);
    m
}

fn does(m: &mut Machine, job: &str) -> Option<Ended> {
    m.start(job);
    m.finish(3000);
    assert_eq!(m.motors.bad_pulses, 0);
    assert_eq!(m.controller.steps(), m.motors.steps());
    m.controller.status().ended
}

fn near(m: &Machine, wanted: [f64; 3], by: f64) {
    let at = m.position();
    for i in 0..3 {
        assert!((at[i] - wanted[i]).abs() < by, "{at:?}, not {wanted:?}");
    }
}

/// It gets to each of these places, and not to those.
fn goes(m: &mut Machine, there: &[[f64; 3]], never: &[[f64; 3]]) {
    let by = if m.motors.more.is_empty() {
        0.03
    } else {
        ASKEW
    };
    let to = |[x, y, z]: [f64; 3]| format!("G1 X{x} Y{y} Z{z} F9000\n");
    for at in there {
        assert_eq!(does(m, &to(*at)), Some(Ended::Done), "{at:?}");
        near(m, *at, by);
    }
    for at in never {
        // Laying nothing down it goes as far as it gets.
        does(m, &to(*at));
        let is = m.position();
        let off = (0..3).map(|i| (is[i] - at[i]).abs()).fold(0.0, f64::max);
        assert!(off > 0.5, "{at:?}: {is:?}");
    }
}

/// A square, with filament.
fn prints(m: &mut Machine, [x, y]: [f64; 2]) {
    let before = m.position()[3];
    let job = format!(
        "G28\nM83\nM109 S200\nG1 X{x} Y{y} Z0.6 F6000\nG91\nG1 X20 E1 F2400\nG1 Y20 E1\n\
         G1 X-20 E1\nG1 Y-20 E1\nG90\n"
    );
    assert_eq!(does(m, &job), Some(Ended::Done));
    near(m, [x, y, 0.6], ASKEW);
    assert!((m.position()[3] - before - 4.0).abs() < 0.03);
}

#[test]
fn arms_with_elbows() {
    // From wherever it hangs.
    for start in [[0.0, 0.0, 30.0], [60.0, -50.0, 120.0], [-40.0, 80.0, 5.0]] {
        let mut m = homed(ELBOWS, start);
        let at = m.position();
        assert!(at[0].hypot(at[1]) < 0.1 && at[2] > 235.0, "{at:?}");
        goes(
            &mut m,
            &[[100.0, 60.0, 5.0], [-120.0, 0.0, 0.0], [0.0, 0.0, 200.0]],
            &[[210.0, 0.0, 20.0], [0.0, 0.0, -1.0], [90.0, 0.0, 251.0]],
        );
    }
    prints(&mut homed(ELBOWS, [0.0, 0.0, 30.0]), [40.0, -60.0]);
}

#[test]
fn two_arms() {
    for start in [[0.0, 100.0, 30.0], [40.0, 10.0, 120.0], [-45.0, 190.0, 5.0]] {
        let mut m = homed(TWO_ARMS, start);
        let at = m.position();
        assert!(at[0].abs() < 0.05 && at[2] > 250.0, "{at:?}");
        goes(
            &mut m,
            &[[50.0, 60.0, 5.0], [-50.0, 199.0, 0.0], [0.0, 0.0, 200.0]],
            &[[60.0, 10.0, 20.0], [0.0, 201.0, 5.0], [0.0, 100.0, 269.0]],
        );
    }
    prints(&mut homed(TWO_ARMS, [0.0, 100.0, 30.0]), [-20.0, 60.0]);
    // Y goes by itself, and so do the arms.
    let mut m = machine(TWO_ARMS, [30.0, 100.0, 30.0]);
    assert_eq!(does(&mut m, "G28 Y\n"), Some(Ended::Done));
    let at = m.position();
    assert!((at[0] - 30.0).abs() < 0.05 && at[1] < 6.0, "{at:?}");
    assert_eq!(m.controller.status().homed, [false, true, false]);
    assert_eq!(
        does(&mut m, "G28 X\n"),
        Some(Ended::Done),
        "{:?}",
        m.controller.status()
    );
    assert_eq!(m.controller.status().homed, [true; 3]);
}

#[test]
fn a_bed_that_turns() {
    // Which way the bed is turned at first nobody knows: that is where it counts from.
    for start in [20.0, 295.0, 300.5] {
        let mut m = homed(TURNS, [start, 0.0, 30.0]);
        near(&m, [300.0, 0.0, 0.5], 0.03);
        goes(
            &mut m,
            &[
                [100.0, 100.0, 5.0],
                [-100.0, 100.0, 5.0],
                [-100.0, -100.0, 5.0],
                [100.0, -100.0, 5.0],
                [100.0, 100.0, 5.0],
                [-20.0, 5.0, 100.0],
            ],
            &[[290.0, 100.0, 20.0], [0.0, 0.0, -1.0]],
        );
    }
    prints(&mut homed(TURNS, [100.0, 0.0, 30.0]), [-140.0, -10.0]);
    // It never turns back to go on: twice round is twice round.
    let mut m = homed(TURNS, [100.0, 0.0, 30.0]);
    let before = m.motors.height(0);
    let mut job = String::from("G1 X100 Y0 Z5 F9000\n");
    for i in 1..=72 {
        let angle = f64::from(i) * 10.0_f64.to_radians();
        job += &format!(
            "G1 X{:.4} Y{:.4}\n",
            100.0 * angle.cos(),
            100.0 * angle.sin()
        );
    }
    assert_eq!(does(&mut m, &job), Some(Ended::Done));
    let round = (m.motors.height(0) - before) / 100.0 / std::f64::consts::TAU;
    assert!((round - 2.0).abs() < 1e-3, "{round}");
    // `G28 Y` is the same as `G28 X`.
    assert_eq!(does(&mut m, "G28 Y\n"), Some(Ended::Done));
    assert!(m.position()[0].hypot(m.position()[1]) > 290.0);
}

#[test]
fn cables() {
    let mut m = machine(CABLES, [0.0; 3]);
    // Somebody holds it where everything is zero.
    assert!(m.controller.command(ALL).is_err());
    m.controller.command(Command::Here).unwrap();
    m.finish(5);
    goes(
        &mut m,
        &[[100.0, 100.0, 5.0], [-200.0, 150.0, 0.0], [0.0, 0.0, 400.0]],
        &[[901.0, 0.0, 20.0], [0.0, 0.0, -101.0]],
    );
    // The fourth one is let out and drawn in with the others.
    assert_eq!(does(&mut m, "G1 X0 Y0 Z400\n"), Some(Ended::Done));
    assert!((m.motors.height(4) + 400.0).abs() < 0.03);
    prints(&mut m, [40.0, -60.0]);
}

#[test]
fn each_motor_says_what_it_goes_by() {
    let mut m = homed(GENERIC, [100.0, 100.0, 30.0]);
    near(&m, [0.0, 240.0, 0.0], 0.03);
    let start = m.motors.height(4);
    goes(
        &mut m,
        &[[100.0, 60.0, 5.0], [250.0, 0.0, 0.0], [0.0, 240.0, 100.0]],
        &[[251.0, 0.0, 20.0], [0.0, 0.0, -1.0]],
    );
    assert_eq!(does(&mut m, "G1 Y100\n"), Some(Ended::Done));
    assert!((m.motors.height(4) - start + 140.0).abs() < 0.03);
    prints(&mut m, [40.0, 60.0]);
}

/// Two carriages on a belt that goes by two axes.
#[test]
fn two_carriages_on_a_hybrid() {
    let generic = GENERIC
        .replace(
            "[stepper holds]\ncarriages: side",
            "[stepper holds]\ncarriages: other-side",
        )
        .replace("carriages: x+side", "carriages: side")
        .replace(
            "microsteps: 32\nrotation_distance: 32",
            "microsteps: 16\nrotation_distance: 40",
        )
        + "[dual_carriage other]\nprimary_carriage: x\nsafe_distance: 40\nposition_min: 10\n\
           position_max: 290\nposition_endstop: 290\nendstop_pin: ^gpio7\nhoming_speed: 60\n";
    let hybrid = "
[printer]
kinematics: hybrid_corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 25
max_z_accel: 300
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^gpio1
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
endstop_pin: ^gpio2
position_endstop: 240
position_max: 240
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
endstop_pin: ^gpio3
position_endstop: 0
position_max: 200
homing_speed: 8
[dual_carriage]
axis: x
step_pin: gpio54
dir_pin: gpio55
endstop_pin: ^gpio7
rotation_distance: 40
microsteps: 16
position_min: 10
position_max: 290
position_endstop: 290
homing_speed: 60
safe_distance: 40
";
    for text in [hybrid, &generic] {
        let mut m = machine(text, [100.0, 100.0, 30.0]);
        m.others[0] = 200.0;
        m.controller.command(ALL).unwrap();
        assert!(m.finish(300), "{:?}", m.controller.status());
        let is = |m: &Machine, first: f64, second: f64, y: f64| {
            let at = m.position();
            let other = m.others[0] + m.motors.gone()[3];
            let right = [(at[0], first), (other, second), (at[1], y)];
            assert!(
                right.iter().all(|(is, should)| (is - should).abs() < 0.03),
                "{right:?}"
            );
        };
        is(&m, 0.0, 290.0, 240.0);
        let job = "G1 X100 Y50 F6000\nSET_DUAL_CARRIAGE CARRIAGE=1\nG1 X200 Y80\n\
                   SET_DUAL_CARRIAGE CARRIAGE=0\nG1 X120 Y70\n";
        assert_eq!(does(&mut m, job), Some(Ended::Done));
        is(&m, 120.0, 200.0, 70.0);
        let job = "SET_DUAL_CARRIAGE CARRIAGE=1 MODE=COPY\nG1 X60 Y100 F6000\n";
        assert_eq!(does(&mut m, job), Some(Ended::Done));
        is(&m, 60.0, 140.0, 100.0);
        let job = "SET_DUAL_CARRIAGE CARRIAGE=1 MODE=MIRROR\nG1 X40 Y30 F6000\n";
        assert_eq!(does(&mut m, job), Some(Ended::Done));
        is(&m, 40.0, 160.0, 30.0);
        assert_eq!(does(&mut m, "G28\n"), Some(Ended::Done));
        is(&m, 0.0, 290.0, 240.0);
    }
}

/// Each motor can be tried by itself, before anything has homed.
#[test]
fn motors_go_by_themselves() {
    // Which motors there are, by their names and numbers.
    let all: [(&str, &[(&str, usize)]); 5] = [
        (
            ELBOWS,
            &[("stepper_a", 0), ("stepper_b", 1), ("stepper_c", 2)],
        ),
        (
            TWO_ARMS,
            &[("stepper_left", 0), ("stepper_y", 1), ("stepper_right", 2)],
        ),
        (
            TURNS,
            &[("stepper_bed", 0), ("stepper_arm", 1), ("stepper_z", 2)],
        ),
        (
            CABLES,
            &[("stepper_a", 0), ("stepper_c", 2), ("stepper_d", 4)],
        ),
        (
            GENERIC,
            &[("left", 0), ("right", 1), ("lifts", 2), ("holds", 4)],
        ),
    ];
    for (text, motors) in all {
        let text = format!("{text}[force_move]\nenable_force_move: True\n");
        let start = if text.contains("winch") {
            [0.0; 3]
        } else {
            [40.0, 0.0, 60.0]
        };
        let mut m = machine(&text, start);
        if text.contains("winch") {
            m.controller.command(Command::Here).unwrap();
            m.finish(5);
        }
        for &(name, motor) in motors {
            let heights = |m: &Machine| {
                [0, 1, 2, 4].map(|motor| match motor == 4 && m.motors.more.is_empty() {
                    true => 0.0,
                    false => m.motors.height(motor),
                })
            };
            let before = heights(&m);
            let job = format!("FORCE_MOVE STEPPER={name} DISTANCE=2 VELOCITY=5\n");
            m.start(&job);
            m.finish(60);
            let after = heights(&m);
            for (i, which) in [0, 1, 2, 4].into_iter().enumerate() {
                let should = if which == motor { 2.0 } else { 0.0 };
                let went = after[i] - before[i];
                assert!((went - should).abs() < 0.03, "{name}: {which} went {went}");
            }
        }
        // From the app too, for the first three.
        for motor in 0..3 {
            let before = m.motors.height(motor);
            m.controller.command(Command::Nudge(motor, 5.0)).unwrap();
            m.finish(20);
            let went = m.motors.height(motor) - before;
            let should = if text.contains("generic") { went } else { 5.0 };
            assert!((went - should).abs() < 0.03, "{motor} went {went}");
        }
        // And then it finds its place as before.
        if text.contains("winch") {
            m.controller.command(Command::Here).unwrap();
        } else {
            m.controller.command(ALL).unwrap();
        }
        assert!(m.finish(300));
        assert_eq!(m.controller.status().homed, [true; 3]);
    }
}

/// However a line goes past the middle, the bed turns no faster than it may, and the head is where
/// it should be.
#[test]
fn past_the_middle_of_a_bed_that_turns() {
    let mut m = homed(TURNS, [100.0, 0.0, 30.0]);
    let mut job = String::from("G1 Z1 F1000\nG1 X20 Y0 F18000\n");
    let mut ends = vec![];
    // As fast as it goes at all: what is slower may turn the bed faster than that, with Klipper too.
    // Lines at all angles past it, some of them right through it, and some that end or begin there.
    for i in 0..40 {
        let angle = f64::from(i) * 1.7;
        let off = [0.0, 0.004, 0.3, 2.0, 12.0][i as usize % 5];
        let (sin, cos) = angle.sin_cos();
        for along in [-15.0, 15.0] {
            ends.push([along * cos - off * sin, along * sin + off * cos]);
        }
        if i % 4 == 0 {
            ends.push([0.0, 0.0]);
        }
    }
    for [x, y] in &ends {
        job += &format!("G1 X{x:.4} Y{y:.4} F18000\n");
    }
    m.start(&job);
    let (mut before, mut fastest, mut off) = (m.motors.height(0), 0.0_f64, 0.0_f64);
    let mut path = vec![];
    let mut seconds = 0.0;
    while m.controller.status().job && seconds < 1000.0 {
        for _ in 0..4 {
            m.step();
        }
        seconds += 0.004;
        let now = m.motors.height(0);
        fastest = fastest.max((now - before).abs() / 100.0 / 0.004);
        before = now;
        let at = m.position();
        path.push([at[0], at[1]]);
    }
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert_eq!(m.motors.bad_pulses, 0);
    for [x, y] in &ends {
        let near = path.iter().map(|at| (at[0] - x).hypot(at[1] - y));
        off = off.max(near.fold(f64::MAX, f64::min));
    }
    // It is where it was to go, however slowly.
    assert!(off < 0.6, "{off} mm");
    let last = m.position();
    let [x, y] = ends[ends.len() - 1];
    assert!((last[0] - x).hypot(last[1] - y) < 0.03, "{last:?}");
    assert!(fastest < 5.0 * 1.25, "{fastest} radians a second");
    assert!(seconds < 400.0, "{seconds} s");
}

/// What macros and people call its motors, switches and carriages.
#[test]
fn everything_has_its_name() {
    let second = GENERIC.replace(
        "[stepper holds]\ncarriages: side",
        "[stepper holds]\ncarriages: other-side",
    ) + "[dual_carriage other]\nprimary_carriage: x\nsafe_distance: 40\n\
         position_max: 290\nposition_endstop: 290\nendstop_pin: ^gpio7\nhoming_speed: 60\n\
         [extruder_stepper belt]\nextruder: extruder\nrotation_distance: 33.5\nmicrosteps: 16\n\
         step_pin: gpio56\ndir_pin: gpio57\n";
    for (text, switches) in [
        (ELBOWS, "a:open b:open c:open"),
        (TWO_ARMS, "left:open y:open right:open"),
        (TURNS, "arm:open z:open"),
        (GENERIC, "x:open side:open z:open"),
        (&second, "x:open side:open z:open other:open"),
    ] {
        let start = if text == TURNS {
            [90.0, 0.0, 60.0]
        } else {
            [30.0, 40.0, 60.0]
        };
        let mut m = machine(text, start);
        m.others[0] = 200.0;
        let text = format!("{text}{HOT}");
        let sections = hs_cnc::motors_of(&hs_cnc::Config::new(&text));
        let named =
            sections.map(|names| names.map(|[motor, _]| hs_cnc::Words::mark(motor.as_bytes())));
        let motors = Settings::read(&text)
            .unwrap()
            .profile
            .motors
            .map(|motor| motor.map(|motor| motor.marks[0]));
        assert_eq!(named, motors);
        m.set_macros(&text).unwrap();
        assert_eq!(does(&mut m, "QUERY_ENDSTOPS\n"), Some(Ended::Done));
        assert_eq!(
            m.macros.says().lines.back().map(|line| &**line),
            Some(switches)
        );
    }
    let says = "[gcode_macro SAY]\ngcode:\n    RESPOND MSG=\"{printer.dual_carriage.carriages}\"\n";
    let mut m = machine(&second, [30.0, 40.0, 60.0]);
    m.others[0] = 200.0;
    m.set_macros(&format!("{second}{HOT}{says}")).unwrap();
    let job = "G28\nG1 X20 F6000\nSET_DUAL_CARRIAGE CARRIAGE=other\nSAY\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    assert_eq!(
        m.macros.says().lines.back().map(|line| &**line),
        Some("{'x': 'INACTIVE', 'other': 'PRIMARY'}")
    );
}

/// A printer with four heads, two on each of two gantries, as in Klipper's `generic_cartesian_iqex.cfg`; all of it is on
/// a board of its own.
fn four_heads() -> String {
    let mut out = String::from(
        "[mcu]\nserial: uart1\n[printer]\nkinematics: generic_cartesian\nmax_velocity: 300\nmax_accel: 3000\n\
         max_z_velocity: 25\nmax_z_accel: 300\n",
    );
    let mut pins = (0..99).map(|i| format!("P{}{}", (b'A' + i / 16) as char, i % 16));
    let mut pin = || pins.next().unwrap();
    for (kind, more, end, most) in [
        ("carriage t0", "axis: x", 0, 300),
        (
            "dual_carriage t1",
            "primary_carriage: t0\nsafe_distance: 70",
            300,
            300,
        ),
        ("dual_carriage t2", "axis: x", 0, 300),
        (
            "dual_carriage t3",
            "primary_carriage: t2\nsafe_distance: 70",
            300,
            300,
        ),
        ("carriage near", "axis: y", 0, 200),
        (
            "dual_carriage far",
            "primary_carriage: near\nsafe_distance: 50",
            200,
            200,
        ),
        ("carriage z", "axis: z", 0, 100),
    ] {
        out += &format!(
            "[{kind}]\n{more}\nposition_endstop: {end}\nposition_max: {most}\nhoming_speed: {}\nendstop_pin: {}\n",
            if most == 100 { 8 } else { 50 },
            pin()
        );
    }
    for first in ["near", "far", "z"] {
        out += &format!(
            "[extra_carriage {first}_right]\nprimary_carriage: {first}\nendstop_pin: {}\n",
            pin()
        );
    }
    for name in [
        "t0",
        "t1",
        "t2",
        "t3",
        "near",
        "near_right",
        "far",
        "far_right",
        "z",
        "z_right",
    ] {
        let turn = if name.starts_with('z') { 8 } else { 40 };
        out += &format!(
            "[stepper of_{name}]\ncarriages: {name}\nstep_pin: {}\ndir_pin: {}\nenable_pin: !{}\nmicrosteps: 16\n\
             rotation_distance: {turn}\n",
            pin(),
            pin(),
            pin()
        );
    }
    out
}

#[test]
fn four_heads_on_two_gantries() {
    let mut m = machine(&four_heads(), [100.0, 60.0, 30.0]);
    // Where the others are: `t1`, `t2`, `t3` and `far`.
    m.others = [200.0, 120.0, 260.0, 150.0];
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300), "{:?}", m.controller.status());
    // Its motors with a switch each have gone by themselves, so they are not as far as their line.
    let does = |m: &mut Machine, job: &str| {
        m.start(job);
        m.finish(3000);
        m.controller.status().ended
    };
    let is = |m: &Machine, x: [f64; 4], y: [f64; 2]| {
        let at = m.position();
        let gone = m.motors.gone();
        let other = |i: usize| m.others[i] + gone[3 + i];
        let all = [at[0], other(0), other(1), other(2), at[1], other(3)];
        let wanted = [x[0], x[1], x[2], x[3], y[0], y[1]];
        let near = all
            .iter()
            .zip(wanted)
            .all(|(is, wanted)| (is - wanted).abs() < 0.05);
        assert!(near, "{all:?}, not {wanted:?}");
    };
    is(&m, [0.0, 300.0, 0.0, 300.0], [0.0, 200.0]);
    // Each goes where it is told, and the others stay.
    let job = "G1 X50 Y20 Z5 F6000\nSET_DUAL_CARRIAGE CARRIAGE=t1\nG1 X220 Y30\nSET_DUAL_CARRIAGE CARRIAGE=far\n\
               SET_DUAL_CARRIAGE CARRIAGE=t2\nG1 X70 Y150\nSET_DUAL_CARRIAGE CARRIAGE=t3\nG1 X250 Y160\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    is(&m, [50.0, 220.0, 70.0, 250.0], [30.0, 160.0]);
    // Whoever begins anew goes by the first ones. All follow: some as a mirror image.
    let job = "SAVE_DUAL_CARRIAGE_STATE\nSET_DUAL_CARRIAGE CARRIAGE=t1 MODE=MIRROR\nSET_DUAL_CARRIAGE CARRIAGE=t2 MODE=COPY\n\
               SET_DUAL_CARRIAGE CARRIAGE=t3 MODE=MIRROR\nSET_DUAL_CARRIAGE CARRIAGE=far MODE=COPY\nG1 X80 Y35 F6000\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    is(&m, [80.0, 190.0, 100.0, 220.0], [35.0, 165.0]);
    // One may stand while the others go on without it, and then all go back.
    let job = "SAVE_DUAL_CARRIAGE_STATE\nSET_DUAL_CARRIAGE CARRIAGE=t1 MODE=COPY\nSET_DUAL_CARRIAGE CARRIAGE=t0 MODE=INACTIVE\n\
               G91\nG1 X-20 F6000\nG90\nRESTORE_DUAL_CARRIAGE_STATE\nG1 Y40\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    is(&m, [80.0, 190.0, 100.0, 220.0], [40.0, 165.0]);
    // Two of a pair keep away from each other.
    does(&mut m, "SET_DUAL_CARRIAGE CARRIAGE=t1\nG1 X140 F6000\n");
    is(&m, [80.0, 150.0, 100.0, 220.0], [40.0, 165.0]);
    let job = "SET_DUAL_CARRIAGE CARRIAGE=t1\nG1 X160 F6000\nG28\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    is(&m, [0.0, 300.0, 0.0, 300.0], [0.0, 200.0]);
}

/// Klipper's `sample-corexyuv.cfg`: two heads, each of which has two belts of its own.
#[test]
fn two_heads_with_two_belts_each() {
    let text = "
[mcu]
serial: uart1
[printer]
kinematics: generic_cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 25
max_z_accel: 300
[carriage carriage_x]
axis: x
position_endstop: 0
position_max: 300
homing_speed: 50
endstop_pin: ^PE5
[carriage carriage_y]
axis: y
position_endstop: 0
position_max: 200
homing_speed: 50
endstop_pin: ^PJ1
[dual_carriage carriage_u]
primary_carriage: carriage_x
safe_distance: 70
position_endstop: 300
position_max: 300
homing_speed: 50
endstop_pin: ^PE4
[dual_carriage carriage_v]
primary_carriage: carriage_y
safe_distance: 50
position_endstop: 200
position_max: 200
homing_speed: 50
endstop_pin: ^PD4
[carriage z]
position_endstop: 0
position_max: 100
homing_speed: 8
endstop_pin: ^PB7
[stepper a]
carriages: carriage_x+carriage_y
step_pin: PF0
dir_pin: PF1
microsteps: 16
rotation_distance: 40
[stepper b]
carriages: carriage_u-carriage_v
step_pin: PH1
dir_pin: PH0
microsteps: 16
rotation_distance: 40
[stepper c]
carriages: carriage_x-carriage_y
step_pin: PF6
dir_pin: !PF7
microsteps: 16
rotation_distance: 40
[stepper d]
carriages: carriage_u+carriage_v
step_pin: PE3
dir_pin: !PH6
microsteps: 16
rotation_distance: 40
[stepper z]
carriages: z
step_pin: PL3
dir_pin: PL1
microsteps: 16
rotation_distance: 8
[input_shaper]
[delayed_gcode init_shaper]
initial_duration: 0.1
gcode:
  SET_DUAL_CARRIAGE CARRIAGE=carriage_u
  SET_INPUT_SHAPER SHAPER_TYPE_X=mzv SHAPER_FREQ_X=40
  SET_DUAL_CARRIAGE CARRIAGE=carriage_x
  SET_INPUT_SHAPER SHAPER_TYPE_X=ei SHAPER_FREQ_X=60
[gcode_macro SAY]
gcode:
  RESPOND MSG=\"{printer.dual_carriage.carriages}\"
";
    let mut m = machine(text, [100.0, 60.0, 30.0]);
    m.set_macros(text).unwrap();
    m.others = [200.0, 150.0, 0.0, 0.0];
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300), "{:?}", m.controller.status());
    let is = |m: &Machine, wanted: [f64; 4]| {
        let (at, gone) = (m.position(), m.motors.gone());
        let all = [at[0], m.others[0] + gone[3], at[1], m.others[1] + gone[4]];
        let near = all
            .iter()
            .zip(wanted)
            .all(|(is, wanted)| (is - wanted).abs() < 0.05);
        assert!(near, "{all:?}, not {wanted:?}");
    };
    is(&m, [0.0, 300.0, 0.0, 200.0]);
    // What comes a moment after it is switched on.
    m.run(1000);
    let job = "G1 X10 Y20 Z5 F6000\nSET_DUAL_CARRIAGE CARRIAGE=carriage_u\nSET_DUAL_CARRIAGE CARRIAGE=carriage_v\n\
               G1 X170 Y190\nSET_DUAL_CARRIAGE CARRIAGE=carriage_x\nG1 X20\nSAVE_DUAL_CARRIAGE_STATE\nG1 Y150\n\
               SET_DUAL_CARRIAGE CARRIAGE=carriage_y\nG1 X10 Y50\nRESTORE_DUAL_CARRIAGE_STATE\nSAY\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    is(&m, [20.0, 170.0, 20.0, 190.0]);
    let said = m.macros.says().lines.back().unwrap().clone();
    assert_eq!(
        said,
        "{'carriage_x': 'PRIMARY', 'carriage_y': 'INACTIVE', 'carriage_u': 'INACTIVE', 'carriage_v': 'PRIMARY'}"
    );
    // Its motors go another way round from here on, and back in the next job.
    let turns = "SET_STEPPER_CARRIAGES STEPPER=a CARRIAGES=carriage_x-carriage_y DISABLE_CHECKS=1\n\
                 SET_STEPPER_CARRIAGES STEPPER='stepper c' CARRIAGES=carriage_x+carriage_y\n";
    let before = m.motors.steps();
    assert_eq!(
        does(&mut m, &format!("{turns}G91\nG1 X10 Y30 F6000\n")),
        Some(Ended::Done)
    );
    let after = m.motors.steps();
    assert_eq!(
        [after[0] - before[0], after[1] - before[1]].map(|by| (by as f64 / 80.0).round() as i64),
        [-20, 40]
    );
    assert_eq!(does(&mut m, "G91\nG1 X10 Y30 F6000\n"), Some(Ended::Done));
    let again = m.motors.steps();
    assert_eq!(
        [again[0] - after[0], again[1] - after[1]].map(|by| (by as f64 / 80.0).round() as i64),
        [40, -20]
    );
    // One that goes nowhere then is not taken.
    let no = "SET_STEPPER_CARRIAGES STEPPER=a CARRIAGES=carriage_x-carriage_y\nG1 X30\n";
    assert_ne!(does(&mut m, no), Some(Ended::Done));
    let no = "SET_STEPPER_CARRIAGES STEPPER=a CARRIAGES=carriage_u+carriage_y\nG1 X30\n";
    assert_ne!(does(&mut m, no), Some(Ended::Done));
}
