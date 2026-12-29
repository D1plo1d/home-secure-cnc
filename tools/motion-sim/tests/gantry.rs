// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machines with several motors for one axis: putting a gantry straight, and motors with a
//! switch each.

use hs_cnc::{Command, Ended, Settings, Trouble};
use motion_sim::machine::Machine;

const ALL: Command = Command::Home([true; 3]);

const COMMON: &str = "
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 15
max_z_accel: 350
[stepper_x]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 300
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 300
homing_speed: 50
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
[home_secure]
filament_path: 0
";

const PROBE: &str = "
endstop_pin: probe:z_virtual_endstop
position_max: 250
position_min: -5
[probe]
x_offset: 0
y_offset: 25
z_offset: 1.2
[safe_z_home]
home_xy_position: 150, 125
";

fn lifts(names: &[(&str, &str)]) -> String {
    let mut all = String::new();
    for (i, (name, more)) in names.iter().enumerate() {
        let pins = [(54, 55), (56, 57), (1, 49)][i.saturating_sub(1)];
        let pins = match i {
            0 => String::new(),
            _ => format!("step_pin: gpio{}\ndir_pin: !gpio{}\n", pins.0, pins.1),
        };
        all += &format!(
            "[{name}]\nrotation_distance: 8\nmicrosteps: 16\nhoming_speed: 8\n{pins}{more}\n"
        );
    }
    all
}

fn machine(text: &str, lifts: &[([f64; 2], f64)]) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut m = Machine::new(settings.profile, [40.0, 60.0, 20.0]);
    m.lifts = lifts.to_vec();
    m
}

/// By how much the nozzle's height over the bed differs between places all over it.
fn off(m: &Machine) -> f64 {
    let at = |i: u32| 20.0 + 65.0 * f64::from(i);
    let high: Vec<f64> = (0..25).map(|i| m.askew([at(i % 5), at(i / 5)])).collect();
    high.iter().fold(f64::MIN, |a, b| a.max(*b)) - high.iter().fold(f64::MAX, |a, b| a.min(*b))
}

fn does(m: &mut Machine, job: &str) -> Option<Ended> {
    m.start(job);
    m.finish(3000);
    assert_eq!(m.motors.bad_pulses, 0);
    m.controller.status().ended
}

const THREE: [([f64; 2], f64); 3] = [
    ([-10.0, 150.0], 0.0),
    ([310.0, 20.0], 1.1),
    ([310.0, 280.0], -0.7),
];

#[test]
fn three_motors_put_a_bed_straight() {
    let z = lifts(&[("stepper_z", PROBE), ("stepper_z1", ""), ("stepper_z2", "")]);
    let tilt = "[z_tilt]\nz_positions: -10, 150\n  310, 20\n  310, 280\npoints: 50, 125\n  250, 20\n  250, 230\nspeed: 200\nhorizontal_move_z: 10\nretries: 4\nretry_tolerance: 0.02\n";
    let macros = "[gcode_macro SAY]\ngcode:\n  RESPOND MSG=\"{printer.z_tilt.applied}\"\n";
    let text = format!("{COMMON}{z}{tilt}{macros}");
    let mut m = machine(&text, &THREE);
    m.set_macros(&text).unwrap();
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300));
    assert!(off(&m) > 1.0);
    let ended = does(
        &mut m,
        "SAY\nZ_TILT_ADJUST\nSAY\nG28 Z\nG1 X150 Y150 Z0.2 F6000\nSAY\n",
    );
    let said = &m.macros.says().lines;
    assert!(said.iter().eq(["False", "True", "True"]), "{said:?}");
    assert_eq!(ended, Some(Ended::Done));
    assert!(off(&m) < 0.01, "{}", off(&m));
    // And it knows how high it is.
    let at = m.position()[2];
    assert!((at - 0.2).abs() < 0.01, "{at}");
}

#[test]
fn a_gantry_that_twists_is_put_straight() {
    let four = [
        ("stepper_z", PROBE),
        ("stepper_z1", ""),
        ("stepper_z2", ""),
        ("stepper_z3", ""),
    ];
    let level = "[quad_gantry_level]\ngantry_corners: -60, -10\n  360, 370\npoints: 50, 25\n  50, 225\n  250, 225\n  250, 25\nspeed: 100\nhorizontal_move_z: 10\nretries: 5\nretry_tolerance: 0.0075\nmax_adjust: 10\n";
    let text = format!("{COMMON}{}{level}", lifts(&four));
    let corners = [
        ([-60.0, -10.0], 0.0),
        ([-60.0, 370.0], 2.0),
        ([360.0, 370.0], -1.5),
        ([360.0, -10.0], 0.8),
    ];
    let mut m = machine(&text, &corners);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300));
    assert_eq!(does(&mut m, "QUAD_GANTRY_LEVEL\n"), Some(Ended::Done));
    assert!(off(&m) < 0.01, "{}", off(&m));

    // Too much for once.
    let mut m = machine(&text.replace("max_adjust: 10", "max_adjust: 1"), &corners);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300));
    let ended = does(&mut m, "QUAD_GANTRY_LEVEL\n");
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::Askew, _))),
        "{ended:?}"
    );
    assert!(off(&m) > 1.0);

    // Two of them have changed places: it gets worse every time.
    let mut swapped = corners;
    swapped.swap(1, 2);
    let mut m = machine(&text, &swapped);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300));
    let ended = does(&mut m, "QUAD_GANTRY_LEVEL\n");
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::Askew, _))),
        "{ended:?}"
    );
}

#[test]
fn motors_with_a_switch_each_end_up_as_far_from_them() {
    let first = "endstop_pin: ^!PA1\nposition_endstop: 0\nposition_max: 200";
    let z = lifts(&[
        ("stepper_z", first),
        ("stepper_z1", "endstop_pin: ^!gpio7"),
        ("stepper_z2", "endstop_pin: ^!gpio8"),
    ]);
    for off_by in [[1.1, -0.7], [-2.0, -3.0], [6.0, 3.0]] {
        let at = [THREE[0], (THREE[1].0, off_by[0]), (THREE[2].0, off_by[1])];
        let mut m = machine(&format!("{COMMON}{z}"), &at);
        for _ in 0..2 {
            m.controller.command(ALL).unwrap();
            assert!(m.finish(300), "{:?}", m.controller.status());
            assert!(off(&m) < 0.006, "{}", off(&m));
        }
        does(&mut m, "G1 Z10 F600\n");
        assert!((m.position()[2] - 10.0).abs() < 0.01, "{:?}", m.position());
    }
    // One that is broken does not get far.
    let mut m = machine(
        &format!("{COMMON}{z}"),
        &[THREE[0], (THREE[1].0, 60.0), THREE[2]],
    );
    m.controller.command(ALL).unwrap();
    assert!(!m.finish(300));
    assert!(off(&m) < 80.0);
}

#[test]
fn one_of_them_goes_by_itself() {
    let z = lifts(&[("stepper_z", PROBE), ("stepper_z1", ""), ("stepper_z2", "")]);
    let mut m = machine(&format!("{COMMON}{z}"), &THREE);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300));
    let before = [2, 4, 5].map(|motor| m.motors.height(motor));
    let ended = does(
        &mut m,
        "FORCE_MOVE STEPPER=stepper_z1 DISTANCE=1.5 VELOCITY=5\n",
    );
    assert_eq!(ended, Some(Ended::Done));
    let after = [2, 4, 5].map(|motor| m.motors.height(motor));
    let went = [0, 1, 2].map(|i| after[i] - before[i]);
    assert!(
        went[0].abs() < 1e-9 && (went[1] - 1.5).abs() < 0.003 && went[2].abs() < 1e-9,
        "{went:?}"
    );
    does(&mut m, "G1 Z20\n");
    let end = [2, 4, 5].map(|motor| m.motors.height(motor));
    let went = [0, 1, 2].map(|i| end[i] - after[i]);
    assert!(
        went.iter().all(|by| (by - went[0]).abs() < 0.003),
        "{went:?}"
    );
}
