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
