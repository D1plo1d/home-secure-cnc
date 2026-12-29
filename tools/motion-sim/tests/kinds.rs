// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machines that move or find their place in another way: a probe, an uneven bed, a
//! delta and a belt, each from the settings a person gives.

use hs_cnc::{Command, Ended, Fault, Refusal, Settings, State, Trouble};
use motion_sim::machine::Machine;

const ALL: Command = Command::Home([true; 3]);

const HOT: &str = "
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
[home_secure]
filament_path: 100
";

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
";

const DELTA: &str = "
[printer]
kinematics: delta
max_velocity: 300
max_accel: 3000
max_z_velocity: 200
delta_radius: 130
print_radius: 115
[stepper_a]
rotation_distance: 32
microsteps: 16
endstop_pin: ^PA15
homing_speed: 60
position_endstop: 370
arm_length: 280.0
[stepper_b]
rotation_distance: 32
microsteps: 16
position_endstop: 370.8
[stepper_c]
rotation_distance: 32
microsteps: 16
position_endstop: 369.5
arm_length: 280.4
";

fn machine(text: &str, start: [f64; 3]) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    Machine::new(settings.profile, start)
}

fn near(machine: &Machine, wanted: [f64; 3], by: f64) {
    let at = machine.position();
    for i in 0..3 {
        assert!((at[i] - wanted[i]).abs() < by, "{at:?}, not {wanted:?}");
    }
}

fn sound(machine: &Machine) {
    assert_eq!(machine.motors.bad_pulses, 0);
    assert_eq!(machine.controller.steps(), machine.motors.steps());
    assert_eq!(machine.dragged, 0, "the pin was out while it went across");
}

/// A square of one layer, `size` from the middle each way, around `at`.
fn square(at: f64, size: f64, z: f64) -> String {
    let (low, high) = (at - size, at + size);
    format!(
        "G28\nG90\nM83\nM109 S200\nG1 Z{z} F1200\nG1 X{low} Y{low} F9000\n\
         G1 X{high} E2 F3000\nG1 Y{high} E2\nG1 X{low} E2\nG1 Y{low} E2\nG1 Z20\n"
    )
}

/// Where the head was, once it laid something down.
fn laid(machine: &Machine) -> Vec<[f64; 4]> {
    let path = machine.path.as_ref().unwrap();
    path.windows(2)
        .filter(|w| w[1][3] > w[0][3] && (w[1][0], w[1][1]) != (w[0][0], w[0][1]))
        .map(|w| w[1])
        .collect()
}

/// A bed with a dent and a slope, half a millimetre in all.
fn warped(x: f64, y: f64) -> f64 {
    let (u, v) = (x / 235.0, y / 235.0);
    0.3 * u - 0.15 * v + 0.2 * (u * (1.0 - u) + v * (1.0 - v)) - 0.1
}

#[test]
fn z_is_found_with_a_probe() {
    for probe in [
        "[probe]\npin: ^PC2\nx_offset: -40\ny_offset: -10\nz_offset: 1.2\nspeed: 4\n",
        "[bltouch]\nsensor_pin: ^PC2\ncontrol_pin: PC3\nx_offset: -40\ny_offset: -10\nz_offset: 1.2\n",
    ] {
        for start in [[80.0, 30.0, 12.0], [200.0, 5.0, 60.0], [3.0, 3.0, 1.5]] {
            let mut m = machine(&format!("{SLINGER}{probe}{HOT}"), start);
            // The bed is lower than it was thought to be.
            m.bed = |_, _| -0.4;
            m.controller.command(ALL).unwrap();
            assert!(m.finish(120), "{:?}", m.controller.status().state);
            sound(&m);
            assert_eq!(m.controller.status().homed, [true; 3]);
            // Over the middle of the bed with the probe, and Z's zero at the bed.
            let at = m.controller.status().position;
            assert!(
                (at[0] - 157.5).abs() < 0.01 && (at[1] - 127.5).abs() < 0.01,
                "{at:?}"
            );
            near(&m, [157.5, 127.5, f64::from(at[2]) - 0.4], 0.05);
        }
    }
    // A probe that feels nothing stops everything.
    let text = format!("{SLINGER}[bltouch]\nz_offset: 1\n{HOT}");
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.bed = |_, _| -500.0;
    m.controller.command(ALL).unwrap();
    m.until(120, |m| {
        matches!(m.controller.status().state, State::Stopped(_))
    });
    assert_eq!(
        m.controller.status().state,
        State::Stopped(Fault::Switch(2))
    );
}

#[test]
fn the_nozzle_follows_an_uneven_bed() {
    for probe in ["[probe]\n", "[bltouch]\n"] {
        let text = format!(
            "{SLINGER}{probe}x_offset: -30\ny_offset: 5\nz_offset: 0.8\n\
             [bed_mesh]\nmesh_min: 10, 10\nmesh_max: 200, 225\nprobe_count: 7,6\nfade_end: 10\n{HOT}"
        );
        let mut m = machine(&text, [80.0, 30.0, 12.0]);
        m.bed = warped;
        m.watch();
        m.start(&square(110.0, 80.0, 0.2));
        // It measures by itself, before the first layer.
        assert!(m.finish(900), "{:?}", m.controller.status().state);
        sound(&m);
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        let [low, high] = m.controller.status().bed.unwrap();
        assert!((0.2..0.7).contains(&(high - low)), "{low} {high}");
        // Where it homed the bed is at zero, whatever it is elsewhere.
        let zero = warped(147.5 - 30.0, 112.5 + 5.0);
        let line = laid(&m);
        assert!(line.len() > 500, "{}", line.len());
        assert!((line[0][0] - 30.0).abs() < 1.0 && (line[0][1] - 30.0).abs() < 1.0);
        for [x, y, z, _] in line {
            let gap = z - warped(x, y);
            assert!(
                (gap - 0.2).abs() < 0.03,
                "{gap} above the bed at {x} {y}; {zero}"
            );
        }
        // The next one goes without, and just as well.
        let ms = m.ms;
        m.watch();
        m.start(&square(110.0, 60.0, 0.2));
        assert!(m.finish(900));
        assert!(m.ms - ms < 120_000);
        assert!(
            laid(&m)
                .iter()
                .all(|[x, y, z, _]| (z - warped(*x, *y) - 0.2).abs() < 0.03)
        );
        // A job can do without for itself.
        m.watch();
        let without = square(110.0, 60.0, 0.4).replace("G28\n", "G28\nBED_MESH_CLEAR\n");
        m.start(&without);
        assert!(m.finish(900));
        let line = laid(&m);
        assert!(line.iter().all(|p| (p[2] - line[0][2]).abs() < 0.01));
        let again = without.replace("CLEAR\n", "CLEAR\nBED_MESH_PROFILE LOAD=default\n");
        for job in [square(110.0, 60.0, 0.2).replace("G28\n", ""), again] {
            m.watch();
            m.start(&job);
            assert!(m.finish(900));
            let line = laid(&m);
            let gap = line[0][2] - warped(line[0][0], line[0][1]);
            assert!(
                line.iter()
                    .all(|[x, y, z, _]| (z - warped(*x, *y) - gap).abs() < 0.03),
                "{gap}"
            );
        }
        // Higher up, layers are flat.
        m.watch();
        m.start(&square(110.0, 80.0, 12.0).replace("G28\n", ""));
        assert!(m.finish(900));
        let line = laid(&m);
        let (low, high) = line
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p[2]), h.max(p[2])));
        assert!(high - low < 0.01, "{low} {high}");
        sound(&m);
    }
}

#[test]
fn the_nozzles_height_is_set_with_a_sheet_of_paper() {
    let text = format!("{SLINGER}[probe]\nz_offset: 1.0\n{HOT}");
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    // It really feels the bed 1.35 mm above it.
    m.bed = |_, _| 0.35;
    m.controller.command(ALL).unwrap();
    assert!(m.finish(120));
    let trim = |by| Command::Trim(by);
    assert_eq!(m.controller.command(trim(3.0)), Err(Refusal::CannotDo));
    // Down until the nozzle touches.
    while m.position()[2] > 0.001 {
        let by = -(m.position()[2] as f32).clamp(0.005, 1.0);
        m.controller.command(trim(by)).unwrap();
        assert!(m.finish(10));
    }
    let off = m.controller.status().position[2];
    assert!((off + 0.35).abs() < 0.03, "{off}");
    // The app takes that off the setting: 1.0 - -0.35.
    // It does not go on for ever.
    let mut last = Ok(());
    for _ in 0..10 {
        last = m.controller.command(trim(-1.0));
        m.finish(10);
    }
    assert_eq!(last, Err(Refusal::OutOfBounds));
}

#[test]
fn a_delta_homes_and_draws_straight_lines() {
    for start in [[0.0, 0.0, 200.0], [60.0, -50.0, 3.0], [-90.0, 20.0, 150.0]] {
        let mut m = machine(&format!("{DELTA}{HOT}"), start);
        assert_eq!(
            m.controller.command(Command::Jog([1.0, 0.0, 0.0], 10.0)),
            Err(Refusal::NotHomed)
        );
        m.controller.command(ALL).unwrap();
        assert!(m.finish(120), "{:?}", m.controller.status().state);
        sound(&m);
        let status = m.controller.status();
        assert_eq!(status.homed, [true; 3]);
        near(&m, status.position.map(f64::from), 0.05);

        m.watch();
        m.start(&square(0.0, 70.0, 0.2));
        assert!(m.finish(600), "{:?}", m.controller.status().state);
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        sound(&m);
        let line = laid(&m);
        assert!(line.len() > 500, "{}", line.len());
        for [x, y, z, _] in line {
            // On the square, and level.
            let off = (x.abs().max(y.abs()) - 70.0).abs();
            assert!(off < 0.05 && (z - 0.2).abs() < 0.04, "{x} {y} {z}");
        }
    }
}

#[test]
fn a_delta_stays_where_its_arms_reach() {
    let mut m = machine(&format!("{DELTA}{HOT}"), [0.0, 0.0, 200.0]);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(120));
    let jog = |by| Command::Jog(by, 100.0);
    // The ends are not level, so it hangs a little off the middle.
    let [x, y, z] = m.controller.status().position;
    assert!(x != 0.0);
    m.controller.command(jog([-x, -y, 5.0 - z])).unwrap();
    assert!(m.finish(60));
    // The corners of the square around the bed are off it.
    assert_eq!(
        m.controller.command(jog([100.0, 100.0, 0.0])),
        Err(Refusal::OutOfBounds)
    );
    m.controller.command(jog([112.0, 0.0, 0.0])).unwrap();
    assert!(m.finish(60));
    near(&m, [112.0, 0.0, 5.0], 0.05);
    // Up at the edge it is not let as high as in the middle.
    assert_eq!(
        m.controller.command(jog([0.0, 0.0, 355.0])),
        Err(Refusal::OutOfBounds)
    );
    sound(&m);

    // A pause near the top of the edge lifts as far as there is room.
    let mut m = machine(&format!("{DELTA}{HOT}"), [0.0, 0.0, 200.0]);
    m.start(
        "G28\nM83\nM109 S200\nG1 Z20 F6000\nG1 X100 Y0 Z20 F6000\nG1 Z300\nG1 Y20 E9 F300\nM30\n",
    );
    assert!(m.until(400, |m| {
        m.controller.status().state == State::Running && m.position()[1] > 2.0
    }));
    m.controller.command(Command::Pause).unwrap();
    assert!(m.until(60, |m| matches!(
        m.controller.status().state,
        State::Waiting(_)
    )));
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(600));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    sound(&m);

    // Where there is room it waits at the front edge.
    let mut m = machine(&format!("{DELTA}{HOT}"), [0.0, 0.0, 200.0]);
    m.start(&square(0.0, 30.0, 0.3));
    assert!(m.until(400, |m| m.controller.status().used > 1.0));
    m.controller.command(Command::Pause).unwrap();
    assert!(m.until(60, |m| matches!(
        m.controller.status().state,
        State::Waiting(_)
    )));
    near(&m, [0.0, -109.25, 10.3], 0.1);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(600));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    sound(&m);

    // One carriage alone, to see which way it goes; after that it homes again.
    m.controller.command(Command::Nudge(1, 10.0)).unwrap();
    let before = m.motors.carriages();
    assert!(m.finish(20));
    let after = m.motors.carriages();
    assert!((after[1] - before[1] - 10.0).abs() < 0.05 && after[0] == before[0]);
    assert_eq!(m.controller.status().homed, [false; 3]);
}

#[test]
fn a_deltas_bed_is_measured_as_far_as_it_reaches() {
    let text = format!(
        "{DELTA}[probe]\nz_offset: 7\ny_offset: 12\n[bed_mesh]\nmesh_radius: 100\nround_probe_count: 7\n{HOT}"
    );
    let mut m = machine(&text, [10.0, 0.0, 200.0]);
    fn bowl(x: f64, y: f64) -> f64 {
        0.3 * (x * x + y * y) / 1e4 - 0.1
    }
    m.bed = bowl;
    m.watch();
    m.start(&square(0.0, 60.0, 0.2));
    assert!(m.finish(900), "{:?}", m.controller.status().state);
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    sound(&m);
    for [x, y, z, _] in laid(&m) {
        // The switches at the top say where zero is, at the middle.
        let gap = z - (bowl(x, y) - bowl(0.0, 0.0));
        assert!((gap - 0.2).abs() < 0.05, "{gap} at {x} {y}");
    }
}

const BELT: &str = "
[printer]
kinematics: corexy
max_velocity: 200
max_accel: 1500
[stepper_x]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 220
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 240
homing_speed: 50
[stepper_z]
rotation_distance: 2.75
microsteps: 16
position_endstop: 0
position_max: 20000000
[home_secure]
belt_clear: 250
";

#[test]
fn a_belt_goes_on_and_on() {
    let mut m = machine(&format!("{BELT}{HOT}"), [50.0, 40.0, 0.0]);
    // Its motor can be tried before anything has homed.
    m.controller.command(Command::Nudge(2, 10.0)).unwrap();
    assert!(m.finish(20));
    assert!((m.position()[2] - 10.0).abs() < 0.05);
    // As the slicer writes it: Y up the gantry, Z along the belt.
    let mut job = String::from("G21\nG90\nG28 X Y\nG92 Z0\nM83\nM109 S200\n");
    for layer in 1..=30 {
        let z = f64::from(layer) * 0.283;
        job +=
            &format!("G1 Z{z:.3} F600\nG1 X60 Y0.2 F6000\nG1 X90 E1 F2400\nG1 Y20 E1\nG1 X60 E1\n");
    }
    job += "G1 Z1500 F3000\nG91\nG1 Y20 F3000\nG90\nM84 X Y E\n";
    let mut before = 10.0;
    for _ in 0..3 {
        m.start(&job);
        assert!(m.finish(900), "{:?}", m.controller.status().state);
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        // Each begins where the last one stopped.
        let now = m.position()[2];
        assert!((now - before - 1500.0).abs() < 0.1, "{now} after {before}");
        m.controller.command(Command::Advance(250.0)).unwrap();
        assert!(m.finish(60));
        before = m.position()[2];
        assert!((before - now - 250.0).abs() < 0.1);
    }
    sound(&m);

    // A pause gets off the part along the belt, and comes back.
    m.start(&job);
    assert!(m.until(200, |m| m.position()[2] > before + 3.0));
    m.controller.command(Command::Pause).unwrap();
    assert!(m.until(60, |m| matches!(
        m.controller.status().state,
        State::Waiting(_)
    )));
    let at = m.controller.status().position;
    assert!(at[0] > 200.0 || at[0] < 2.0, "next to the part: {at:?}");
    m.run(100);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(900), "paused at {at:?}");
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert!((m.position()[2] - before - 1500.0).abs() < 0.1);
    sound(&m);
    assert_eq!(
        machine(&format!("{SLINGER}[probe]\nz_offset: 1\n{HOT}"), [9.0; 3])
            .controller
            .command(Command::Advance(9.0)),
        Err(Refusal::CannotDo)
    );
}

/// IdeaFormer's IR3 V2: the nozzle feels the belt, along Y, and measures one row across it.
#[test]
fn a_nozzle_feels_the_belt() {
    let text = BELT.replace(
        "[stepper_z]",
        "endstop_pin: probe:y_virtual_endstop\nposition_min: -5\nhoming_speed: 10\n\
         second_homing_speed: 3\n[stepper_z]",
    );
    let text = text.replace(
        "position_endstop: 0\nposition_max: 240\nhoming_speed: 50\n",
        "position_endstop: 0\nposition_max: 240\n",
    );
    let text = format!(
        "{text}[smart_effector]\npin: ^PC2\nspeed: 1\nz_offset: 0\nsamples: 2\n\
         sample_retract_dist: 3\nlift_speed: 20\nsamples_tolerance_retries: 2\n\
         [bed_mesh]\nspeed: 20\nhorizontal_move_y: 3\nmesh_min: 0,3\nmesh_max: 220,3\n\
         probe_count: 6,1\nalgorithm: lagrange\n\
         [safe_z_home]\nhome_xy_position: 0,5\nspeed: 20\nz_hop: 3\nz_hop_speed: 3\n\
         [gcode_macro CALIBRATE]\ngcode:\n BED_MESH_CALIBRATE\n{HOT}"
    );
    let belt = |x: f64, _: f64| 0.4 * (x / 220.0) - 0.1;
    let mut m = machine(&text, [70.0, 1.0, 0.0]);
    m.bed = belt;
    m.watch();
    m.controller.command(ALL).unwrap();
    assert!(m.finish(120), "{:?}", m.controller.status().state);
    // It goes away from the belt before it goes across it, and stays off it at the end.
    let path = m.path.as_ref().unwrap();
    let across = path.iter().find(|at| (at[0] - 70.0).abs() > 0.1).unwrap();
    assert!(across[1] > 3.9, "{across:?}");
    let at = m.controller.status().position;
    assert!(at[0].abs() < 0.01 && (at[1] - 5.0).abs() < 0.01, "{at:?}");

    let mut job = String::from("G28\nG90\nM83\nM109 S200\n");
    for layer in 0..8 {
        let z = f64::from(layer) * 0.283;
        job += &format!("G1 Z{z:.3} F600\nG1 X190 Y0.2 F9000\nG1 X30 E8 F6000\n");
        job += "G1 Y20 F9000\nG1 X190 E8 F6000\n";
    }
    for calibrates in [false, true] {
        m.watch();
        let own = job.replace("M83\n", "M83\nCALIBRATE\n");
        m.start(if calibrates { &own } else { &job });
        assert!(m.finish(900), "{:?}", m.controller.status().state);
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        let [low, high] = m.controller.status().bed.unwrap();
        assert!((high - low - 0.4).abs() < 0.01, "{low} {high}");
        // Where it homes the belt is at zero.
        let zero = belt(5.0, 0.0);
        let line = laid(&m);
        assert!(line.len() > 5000, "{}", line.len());
        for [x, y, _, _] in &line {
            let gap = y - belt(*x, 0.0);
            let off = (gap - 0.2).abs().min((gap - 20.0).abs());
            assert!(off < 0.02, "{gap} from the belt at {x}; {zero}");
        }
        // The first line begins where it should, though the belt was measured just before.
        assert!((line[0][0] - 190.0).abs() < 1.0, "{:?}", line[0]);
        sound(&m);
    }
    // It is felt a little late, and somebody has found out how much with a sheet of paper.
    let late = text.replace("z_offset: 0\n", "z_offset: -0.08\n");
    let mut m = machine(&late, [70.0, 9.0, 0.0]);
    m.bed = belt;
    m.watch();
    m.start(&job);
    assert!(m.finish(900), "{:?}", m.controller.status().state);
    for [x, y, _, _] in laid(&m) {
        let gap = y - belt(x, 0.0);
        let off = (gap - 0.2).abs().min((gap - 20.0).abs());
        assert!(off < 0.02, "{gap} from the belt at {x}");
    }
    // A bed on a belt has one row.
    let wrong = Settings::read(&text.replace("6,1", "6,4")).unwrap_err();
    assert_eq!((wrong.section, wrong.key), ("bed_mesh", "probe_count"));
}

/// Klipper's `z_hop`.
#[test]
fn it_goes_up_before_it_homes() {
    let text = format!(
        "{SLINGER}[bltouch]\nx_offset: -40\nz_offset: 1.2\n\
         [safe_z_home]\nhome_xy_position: 120, 100\nz_hop: 9\nz_hop_speed: 7\n{HOT}"
    );
    let mut m = machine(&text, [80.0, 30.0, 2.0]);
    for higher in [9.0, 0.0] {
        m.watch();
        let before = m.position()[2];
        m.controller.command(ALL).unwrap();
        assert!(m.finish(120), "{:?}", m.controller.status().state);
        let path = m.path.as_ref().unwrap();
        let from = path[0];
        let went = path
            .iter()
            .find(|at| (at[0] - from[0]).abs() > 0.1)
            .unwrap();
        assert!(
            (went[2] - before - higher).abs() < 0.05,
            "{went:?} from {before}"
        );
        near(&m, [120.0, 100.0, 9.0], 0.05);
    }
    sound(&m);
}

#[test]
fn settings_that_make_no_sense_are_said_to() {
    let wrong = |text: String| {
        let wrong = Settings::read(&text).unwrap_err();
        (wrong.section, wrong.key)
    };
    assert_eq!(wrong(format!("{SLINGER}{HOT}")), ("probe", "z_offset"));
    assert_eq!(
        wrong(format!("{SLINGER}[probe]\npin: PA1\n{HOT}")),
        ("probe", "z_offset")
    );
    let probe = "[probe]\nz_offset: 1\nx_offset: 40\n";
    assert_eq!(
        wrong(format!(
            "{SLINGER}{probe}[bed_mesh]\nmesh_min: 1\nmesh_max: 9,9\n{HOT}"
        )),
        ("bed_mesh", "mesh_min")
    );
    assert_eq!(
        wrong(format!("{DELTA}{HOT}").replace("arm_length: 280.0", "arm_length: 120")),
        ("stepper_a", "arm_length")
    );
    assert_eq!(
        wrong(format!("{DELTA}{HOT}").replace("delta_radius: 130\n", "")),
        ("printer", "delta_radius")
    );
}

#[test]
fn what_lays_nothing_goes_no_further_than_it_can() {
    for (text, end) in [
        (
            format!("{SLINGER}[probe]\nz_offset: 1\n{HOT}"),
            [3.0, 235.0],
        ),
        // On the way there from the middle, to the edge.
        (format!("{DELTA}{HOT}"), [0.0, 115.0]),
    ] {
        let mut m = machine(&text, [9.0, 9.0, 40.0]);
        let x = end[0];
        m.start(&format!(
            "G28\nM83\nM109 S200\nG1 X{x} Y9 Z20 F6000\nG91\nG1 E-2 Y240\nG1 Y240\nG90\n"
        ));
        assert!(m.finish(600), "{:?}", m.controller.status());
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        near(&m, [x, end[1], 20.0], 0.1);
        // But what is to be laid out there is not.
        m.start("M83\nM109 S200\nG1 Y20 F6000\nG1 Y500 E9\n");
        assert!(m.finish(600));
        assert_eq!(
            m.controller.status().ended,
            Some(Ended::Failed(Trouble::OutOfBounds, 4))
        );
        sound(&m);
    }
}

#[test]
fn only_the_part_of_the_bed_that_is_used_is_measured() {
    let text = format!(
        "{SLINGER}[probe]\nx_offset: -30\ny_offset: 5\nz_offset: 0.8\n[exclude_object]\n\
         [bed_mesh]\nmesh_min: 10, 10\nmesh_max: 200, 225\nprobe_count: 7,6\nfade_end: 10\n{HOT}"
    );
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.set_macros(&text).unwrap();
    m.bed = warped;
    m.watch();
    let outline = "EXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[[60,60],[110,60],[110,110],[60,110]]\n";
    let job = square(85.0, 25.0, 0.2).replace("G28\n", "G28\nBED_MESH_CALIBRATE ADAPTIVE=1\n");
    m.start(&format!("{outline}{job}"));
    assert!(m.finish(900), "{:?}", m.controller.status().state);
    sound(&m);
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    // It felt nine places and not 42, all of them there.
    let path = m.path.take().unwrap();
    let low = path.windows(2).filter(|w| w[0][2] > 1.5 && w[1][2] <= 1.5);
    let mut felt: Vec<_> = low.map(|w| [w[1][0] - 30.0, w[1][1] + 5.0]).collect();
    // From where it felt last it goes down once more, to print.
    felt.dedup_by(|a, b| (0..2).all(|i| (a[i] - b[i]).abs() < 0.1));
    let there = |at: &[f64; 2]| at.iter().all(|v| (59.0..111.0).contains(v));
    assert_eq!(felt.iter().filter(|at| there(at)).count(), 9, "{felt:?}");
    m.path = Some(path);
    let line = laid(&m);
    assert!(line.len() > 100);
    for [x, y, z, _] in line {
        let gap = z - warped(x, y);
        assert!((gap - 0.2).abs() < 0.03, "{gap} above the bed at {x} {y}");
    }
    // The next print is somewhere else.
    assert!(m.controller.status().bed.is_some());
    m.start("G90\nG1 X50 F6000\n");
    assert!(m.finish(60));
    assert!(m.controller.status().bed.is_none());
}

/// Belts that go by two axes at once: CoreXZ, and the hybrids that Klipper has.
#[test]
fn belts_go_by_two_axes() {
    for (kinematics, first_alone) in [
        ("corexz", [2.0, 0.0, 2.0]),
        ("hybrid_corexy", [4.0, 0.0, 0.0]),
        ("hybrid_corexz", [4.0, 0.0, 0.0]),
    ] {
        let text = format!("{SLINGER}{HOT}[force_move]\nenable_force_move: True\n")
            .replace("cartesian", kinematics)
            .replace("rotation_distance: 8\n", "rotation_distance: 40\n")
            .replace("probe:z_virtual_endstop", "^PA1\nposition_endstop: 0");
        let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{kinematics}: {why:?}"));
        let mut m = Machine::new(settings.profile, [80.0, 60.0, 12.0]);
        m.controller.command(ALL).unwrap();
        assert!(m.finish(300), "{kinematics}: {:?}", m.controller.status());
        m.start("G1 X100 Y50 Z20 F6000\nG1 X120 Y90 Z30\nG1 Z25\nG1 X110\nG1 Y70\n");
        assert!(m.finish(300));
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        let at = m.position();
        for (is, wanted) in at.into_iter().zip([110.0, 70.0, 25.0]) {
            assert!((is - wanted).abs() < 0.05, "{kinematics}: {at:?}");
        }
        // One motor by itself, wherever that takes the head.
        m.start("FORCE_MOVE STEPPER=stepper_x DISTANCE=4 VELOCITY=20\n");
        assert!(m.finish(300));
        let now = m.position();
        for i in 0..3 {
            let went = now[i] - at[i];
            assert!((went - first_alone[i]).abs() < 0.03, "{kinematics}: {went}");
        }
        assert_eq!(m.motors.bad_pulses, 0);
    }
}

#[test]
fn a_mesh_is_looked_up_for_another_nozzle() {
    let text = format!(
        "{SLINGER}[probe]\nx_offset: -30\ny_offset: 5\nz_offset: 0.8\n\
         [bed_mesh]\nmesh_min: 10, 10\nmesh_max: 200, 225\nprobe_count: 7,6\n{HOT}"
    );
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.bed = warped;
    m.start("G28\nBED_MESH_CALIBRATE\n");
    assert!(m.finish(900), "{:?}", m.controller.status().state);
    let plain = square(90.0, 60.0, 0.4).replace("G28\n", "");
    let gaps = |m: &mut Machine, job: &str, by: [f64; 2]| {
        m.watch();
        m.start(job);
        assert!(m.finish(900));
        let line = laid(m);
        let gap = line[0][2] - warped(line[0][0] + by[0], line[0][1] + by[1]);
        line.iter()
            .map(|[x, y, z, _]| (z - warped(*x + by[0], *y + by[1]) - gap).abs())
            .fold(0.0, f64::max)
    };
    let offset = plain.replacen("G90\n", "G90\nBED_MESH_OFFSET X=45 Y=-40\n", 1);
    assert!(gaps(&mut m, &offset, [45.0, -40.0]) < 0.03);
    assert!(gaps(&mut m, &offset, [0.0; 2]) > 0.04);
    // The next job goes without it.
    assert!(gaps(&mut m, &plain, [0.0; 2]) < 0.03);
    sound(&m);
}

#[test]
fn a_twisted_gantry_is_reckoned_with() {
    let text = format!(
        "{SLINGER}[probe]\nz_offset: 1.0\n\
         [bed_mesh]\nmesh_min: 10, 10\nmesh_max: 220, 225\nprobe_count: 7,7\n\
         [axis_twist_compensation]\nz_compensations: 0.3, 0.0, -0.3\n\
         compensation_start_x: 10\ncompensation_end_x: 220\n\
         zy_compensations: 0.0, 0.1\ncompensation_start_y: 0\ncompensation_end_y: 200\n{HOT}"
    );
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.watch();
    m.start(&square(110.0, 80.0, 0.5));
    assert!(m.finish(900), "{:?}", m.controller.status().state);
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    let line = laid(&m);
    let twist = |[x, y, ..]: [f64; 4]| 0.3 - 0.6 * (x - 10.0) / 210.0 + 0.1 * y / 200.0;
    let gap = line[0][2] - twist(line[0]);
    for at in line {
        assert!((at[2] - twist(at) - gap).abs() < 0.03, "{at:?}, {gap}");
    }
    let clash = |all: &str| {
        let text = format!("{SLINGER}{HOT}[axis_twist_compensation]\n{all}\n");
        Settings::read(&text).unwrap_err()
    };
    clash("z_compensations: 0.3, 0.0");
    clash("z_compensations: 0.3\ncompensation_start_x: 10\ncompensation_end_x: 220");
    clash("z_compensations: 0.3, 0\ncompensation_start_x: 10\ncompensation_end_x: 10");
}

#[test]
fn a_frame_gets_longer_as_it_gets_warm() {
    let text = format!(
        "{SLINGER}[probe]\nz_offset: 1.0\n{HOT}\
         [z_thermal_adjust]\nsensor_type: EPCOS 100K B57560G104F\nsensor_pin: gpio54\n\
         temp_coeff: 0.01\nz_adjust_off_above: 50\nmax_z_adjustment: 0.25\n\
         [gcode_macro SAY]\ngcode:\n  RESPOND MSG=\"{{printer.z_thermal_adjust.current_z_adjust\
         |round(2)}} {{printer.z_thermal_adjust.enabled}}\"\n"
    );
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.set_macros(&text).unwrap();
    // Its sensor is the first after the nozzle's and the bed's.
    m.blocks[2] = hs_cnc::Block::new(0.0, 0.0);
    let warm = |m: &mut Machine, temp| m.blocks[2].set(temp);
    warm(&mut m, 25.0);
    m.run(30_000);
    let go = |m: &mut Machine, job: &str| {
        m.start(job);
        assert!(m.finish(900), "{:?}", m.controller.status().state);
        m.position()[2]
    };
    let at = go(&mut m, "G28\nG90\nG1 Z5 F600\nG1 X50 F3000\n");
    assert!((at - 5.0).abs() < 0.005, "{at}");
    warm(&mut m, 35.0);
    m.run(60_000);
    // Not for a move that goes only up.
    let at = go(&mut m, "G90\nG1 Z6 F600\n");
    assert!((at - 6.0).abs() < 0.005, "{at}");
    let at = go(&mut m, "G90\nG1 X60 F3000\nSAY\n");
    assert!((at - 5.9).abs() < 0.005, "{at}");
    assert!(
        m.macros
            .says()
            .lines
            .iter()
            .any(|line| line.contains("-0.1 True"))
    );
    // It lasts from job to job, but not above so high, and never by more than so much.
    let at = go(&mut m, "G90\nG1 Z6.5 F600\nG1 X70 F3000\n");
    assert!((at - 6.4).abs() < 0.005, "{at}");
    warm(&mut m, 95.0);
    m.run(60_000);
    let at = go(&mut m, "G90\nG1 Z60 F600\nG1 X50 F3000\n");
    assert!((at - 59.9).abs() < 0.005, "{at}");
    let at = go(&mut m, "G90\nG1 Z6 F600\nG1 X70 F3000\n");
    assert!((at - 5.75).abs() < 0.005, "{at}");
    let off = "G90\nSET_Z_THERMAL_ADJUST ENABLE=0\nG1 X50 F3000\n";
    assert!((go(&mut m, off) - 5.75).abs() < 0.005);
    let on = "G90\nSET_Z_THERMAL_ADJUST ENABLE=1 REF_TEMP=90\nG1 X60 F3000\n";
    let at = go(&mut m, on);
    assert!((at - 5.95).abs() < 0.005, "{at}");
    // Homing begins anew.
    let at = go(&mut m, "G28\nG90\nG1 Z5 F600\nG1 X50 F3000\n");
    assert!((at - 5.0).abs() < 0.005, "{at}");
    sound(&m);
}

#[test]
fn a_switch_is_touched_once_if_there_is_nowhere_to_go_back_to() {
    let once = "homing_speed: 50\nhoming_retract_dist: 0";
    let text = format!("{SLINGER}[probe]\nz_offset: 1.0\n{HOT}").replace("homing_speed: 50", once);
    for start in [[80.0, 30.0, 12.0], [0.0, 0.0, 2.0]] {
        let mut m = machine(&text, start);
        m.controller.command(ALL).unwrap();
        let mut turns = 0;
        let mut last = [m.position()[1], 0.0];
        while !m.finish(0) && m.controller.status().state != State::Idle {
            m.run(10);
            let by = m.position()[1] - last[0];
            turns += u32::from(by * last[1] < 0.0);
            last = [last[0] + by, if by == 0.0 { last[1] } else { by }];
        }
        assert!(m.finish(120), "{:?}", m.controller.status().state);
        sound(&m);
        let at = m.controller.status().position;
        let is = m.position();
        for i in 0..2 {
            assert!((f64::from(at[i]) - is[i]).abs() < 0.05, "{at:?} {is:?}");
        }
        assert!(turns <= 2, "{turns}");
    }
}

/// As Modix' printers have it: a fine screw, a gear and the finest steps.
#[test]
fn a_motor_makes_very_many_steps_for_a_millimetre() {
    let z = "rotation_distance: 8\nmicrosteps: 16\nendstop_pin: probe";
    let fine = "rotation_distance: 1.6\nmicrosteps: 256\nendstop_pin: probe";
    let text = format!("{SLINGER}[probe]\nz_offset: 1.0\n{HOT}").replace(z, fine);
    assert!(text.contains(fine));
    let mut m = machine(&text, [80.0, 30.0, 12.0]);
    m.start("G28\nG90\nG1 X20 Y20 Z240 F6000\nG1 Z0.3 F600\nG1 X200 Y200 Z0.7 F6000\nG4 P100\nG1 Z0.65\n");
    let mut at = [0.0; 2];
    while !m.finish(0) && m.controller.status().state != State::Idle {
        at = [at[1], m.position()[2]];
        m.run(50);
    }
    sound(&m);
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    let is = f64::from(m.controller.status().position[2]);
    assert!(
        (m.position()[2] - is).abs() < 0.03,
        "{:?} {is}",
        m.position()
    );
}
