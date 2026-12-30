// SPDX-License-Identifier: AGPL-3.0-or-later

//! A coil that measures how near the bed is, on the printer's own board, which has Klipper's own
//! code for boards: `tests/boards.rs` has more of those.

use hs_boards::Wiring;
use hs_cnc::{BoardFault, Boards, Command, Ended, Fault, Settings, State, Told, Trouble, Wrong};
use motion_sim::board::{Sim, built, swings};
use motion_sim::machine::Machine;

/// A CoreXY printer with a BTT Eddy on its only board.
fn text(more: &str, end: &str) -> String {
    let motor = |name: &str, step: &str, dir: &str, rest: &str| {
        format!("[{name}]\nstep_pin: {step}\ndir_pin: {dir}\nmicrosteps: 16\n{rest}\n")
    };
    let [x, y, z, e] = [
        motor(
            "stepper_x",
            "PD0",
            "PD1",
            "rotation_distance: 32\nendstop_pin: ^!PB0\nposition_endstop: 0\nposition_max: 250\nhoming_speed: 50",
        ),
        motor(
            "stepper_y",
            "PD2",
            "PD3",
            "rotation_distance: 32\nendstop_pin: ^!PB1\nposition_endstop: 0\nposition_max: 220\nhoming_speed: 50",
        ),
        motor(
            "stepper_z",
            "PD4",
            "PD5",
            &format!(
                "rotation_distance: 8\n{end}\nposition_min: -3\nposition_max: 200\nhoming_speed: 6"
            ),
        ),
        motor(
            "extruder",
            "PD6",
            "PD7",
            "rotation_distance: 22\nnozzle_diameter: 0.4\nsensor_type: ATC Semitec 104GT-2\ncontrol: pid\npid_kp: 21.5\npid_ki: 1.06\npid_kd: 109\nmin_temp: 0\nmax_temp: 290",
        ),
    ];
    // What PROBE_EDDY_CURRENT_CALIBRATE writes down.
    let mut curve = String::new();
    for i in 0..=100 {
        let z = f64::from(i) * 0.04;
        let line = if i % 3 == 0 { "\n  " } else { "" };
        curve += &format!("{line}{z:.6}:{:.3},", swings(z));
    }
    format!(
        "[mcu]
serial: usb
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 5000
max_z_velocity: 12
max_z_accel: 200
{x}{y}{z}{e}[probe_eddy_current btt_eddy]
sensor_type: ldc1612
i2c_bus: i2c1
descend_z: 0.5
x_offset: 0
y_offset: 21
speed: 5
tap_threshold: 20000
{more}
calibrate:{}
[bed_mesh]
speed: 150
horizontal_move_z: 2
mesh_min: 20, 30
mesh_max: 230, 200
probe_count: 5, 5
[home_secure]
filament_path: 60
",
        curve.trim_end_matches(',')
    )
}

const PROBE: &str = "endstop_pin: probe:z_virtual_endstop";

fn read(text: &str) -> Result<(Settings, Wiring), Wrong> {
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out)?;
    Ok((*settings, wiring))
}

fn machine(more: &str, end: &str) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let (settings, wiring) = read(&text(more, end)).expect("the settings make sense");
    let boards = Sim::new(&path, &settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.boards.unwrap().lacks
    );
    Some(machine)
}

fn homes(machine: &mut Machine) -> bool {
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    machine.finish(60)
}

/// How much too high or low the nozzle is, if it is told to be so high.
fn off(machine: &Machine, told: f64) -> f64 {
    let at = machine.position();
    at[2] - told - (machine.bed)(at[0], at[1])
}

fn told(machine: &Machine) -> Told {
    machine.controller.status().told
}

fn runs(machine: &mut Machine, job: &str) {
    machine.start(job);
    assert!(
        machine.finish(200),
        "{job}: {:?}",
        machine.controller.status()
    );
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Done), "{job}");
}

#[test]
fn a_coil_finds_the_bed_without_touching_it() {
    let Some(mut machine) = machine("intb_pin: PB5", PROBE) else {
        return;
    };
    machine.bed = |x, y| 0.3 + 0.001 * x - 0.0004 * y;
    assert!(homes(&mut machine), "{:?}", machine.controller.status());
    runs(&mut machine, "G1 Z1 F600\n");
    let at = machine.position();
    let over = at[2] - 1.0 - (machine.bed)(at[0], at[1] + 21.0);
    println!("homed {over} off");
    assert!(over.abs() < 0.025, "{over}");
    assert!(machine.pushed <= 0.0, "{}", machine.pushed);
    // Then it listens as it stands still, which says it much better.
    runs(&mut machine, "PROBE\n");
    let Told::Probe([x, y, z]) = told(&machine) else {
        panic!("{:?}", told(&machine));
    };
    let is = (machine.bed)(f64::from(x), f64::from(y));
    let homed = over;
    println!("felt {z} of {is}, homed {homed} off");
    assert!((f64::from(z) - (is + homed)).abs() < 0.003 || (f64::from(z) + homed).abs() < 0.03);
    for job in [
        "BED_MESH_CALIBRATE\nG1 X20 Y30 Z1 F6000\n",
        "BED_MESH_CALIBRATE METHOD=scan\nG1 X20 Y30 Z1 F6000\n",
        "BED_MESH_CALIBRATE METHOD=rapid_scan\nG1 X20 Y30 Z1 F6000\n",
        "BED_MESH_CALIBRATE METHOD=tap\nG1 X20 Y30 Z1 F6000\n",
    ] {
        let from = machine.ms;
        runs(&mut machine, job);
        let near = off(&machine, 1.0);
        let took = machine.ms - from;
        runs(&mut machine, "G1 X230 Y200 Z1 F6000\n");
        let far = off(&machine, 1.0);
        println!("{job:?}: {near} and {far} off, {took} ms");
        assert!((near - far).abs() < 0.009, "{job}: {near}, {far}");
        assert!(near.abs() < 0.03, "{job}: {near}");
    }
}

#[test]
fn the_nozzle_touches_the_bed_and_that_shows() {
    let Some(mut machine) = machine("tap_z_offset: 0.02", PROBE) else {
        return;
    };
    machine.bed = |_, _| 0.1;
    assert!(homes(&mut machine), "{:?}", machine.controller.status());
    // Where the nozzle is, and not where the coil is.
    runs(
        &mut machine,
        "G1 X100 Y100 Z3 F6000\nPROBE METHOD=tap SAMPLES=3\n",
    );
    let Told::Probe([x, y, z]) = told(&machine) else {
        panic!("{:?}", told(&machine));
    };
    assert_eq!([x, y], [100.0, 100.0]);
    let at = machine.position();
    println!("tapped {z}, pushed {} g, {at:?}", machine.pushed);
    assert!(
        (50.0..600.0).contains(&machine.pushed),
        "{}",
        machine.pushed
    );
    runs(&mut machine, "TELL_TAP\n");
    let Told::Tapped(tapped) = told(&machine) else {
        panic!("{:?}", told(&machine));
    };
    println!("{tapped:?}");
    assert!(tapped.is_right && (tapped.at - z - 0.02).abs() < 0.01);
    // If it is to swing that much slower it is never felt, and that is no harm to the machine.
    let job = "G1 Z3\nPROBE METHOD=tap TAP_THRESHOLD=1000000\n";
    machine.start(job);
    machine.finish(60);
    let status = machine.controller.status();
    println!("{status:?}");
    assert!(!matches!(status.ended, Some(Ended::Done)));
}

#[test]
fn a_switch_of_its_own_says_where_z_is_and_the_coil_how_uneven_the_bed_is() {
    let end = "endstop_pin: ^!PB2\nposition_endstop: 0";
    let Some(mut machine) = machine("", end) else {
        return;
    };
    machine.bed = |x, y| 0.001 * x - 0.0004 * y;
    assert!(homes(&mut machine), "{:?}", machine.controller.status());
    for how in ["", " METHOD=rapid_scan"] {
        let job = format!("BED_MESH_CALIBRATE{how}\nG1 X20 Y30 Z1 F6000\n");
        runs(&mut machine, &job);
        let near = off(&machine, 1.0);
        runs(&mut machine, "G1 X230 Y200 Z1 F6000\n");
        let far = off(&machine, 1.0);
        println!("{how}: {near} {far}");
        assert!((near - far).abs() < 0.009, "{near} {far}");
    }
}

#[test]
fn a_chip_that_does_not_answer_stops_it() {
    let Some(mut machine) = machine("", PROBE) else {
        return;
    };
    machine.boards.as_mut().unwrap().has_accelerometer = false;
    assert!(!homes(&mut machine));
    let why = machine.controller.status().state;
    assert_eq!(why, State::Stopped(Fault::Board(0, BoardFault::Cell)));
}

#[test]
fn what_it_cannot_be_is_refused() {
    let wrong = |text: String| read(&text).map(|_| ()).unwrap_err();
    let is = text("", PROBE);
    for (from, to, key) in [
        ("descend_z: 0.5\n", "", "descend_z"),
        ("ldc1612", "ldc1101", "sensor_type"),
        ("i2c_bus: i2c1", "i2c_mcu: eddy", "i2c_mcu"),
        ("0.000000:", "0.000000=", "calibrate"),
    ] {
        assert!(is.contains(from));
        assert_eq!(wrong(is.replace(from, to)).key, key);
    }
}

fn said(m: &Machine) -> String {
    let lines: Vec<String> = m.macros.says().lines.iter().cloned().collect();
    lines.join("\n")
}

/// Whether it does what these lines say.
fn does(m: &mut Machine, lines: &str) -> bool {
    m.said = None;
    assert!(m.errand(lines));
    // The board is still to do the last of it.
    m.run(200);
    m.said.is_none()
}

/// The same machine with what `SAVE_CONFIG` writes down.
fn saved(m: &mut Machine, text: &str) -> String {
    assert!(does(m, "SAVE_CONFIG"));
    let found = m.macros.take_findings(&[]).expect("something was found");
    hs_macro::edited(text, &found)
}

/// Somebody has it come down until a sheet of paper is held.
fn down(m: &mut Machine) {
    while m.position()[2] > 0.4 {
        assert!(does(m, "TESTZ Z=-.25"), "{}", said(m));
    }
    for _ in 0..12 {
        let way = if m.position()[2] > 0.0 { '-' } else { '+' };
        assert!(does(m, &format!("TESTZ Z={way}")), "{}", said(m));
    }
    assert!(m.position()[2].abs() < 0.004, "{}", said(m));
}

#[test]
fn how_fast_it_swings_where_is_found_out() {
    let text = text("", PROBE);
    let Some(mut m) = machine("", PROBE) else {
        return;
    };
    m.set_macros(&text).unwrap();
    // It is mounted higher than it was said to be, so the nozzle is too low.
    m.coil_high = 0.2;
    assert!(does(&mut m, "G28"));
    assert!(does(&mut m, "G1 X100 Y100 Z3 F6000"));
    let is = m.position()[2];
    assert!((is - 2.8).abs() < 0.03, "{is}");
    assert!(!does(&mut m, "PROBE_CALIBRATE"));
    assert!(!does(&mut m, "PROBE_EDDY_CURRENT_CALIBRATE CHIP=other"));
    assert!(does(
        &mut m,
        "PROBE_EDDY_CURRENT_CALIBRATE CHIP=btt_eddy PROBE_SPEED=8"
    ));
    down(&mut m);
    assert!(does(&mut m, "ACCEPT"), "{}", said(&m));
    println!("{}", said(&m));
    let by_hand = saved(&mut m, &text);
    // The nozzle can say that as well.
    assert!(does(&mut m, "G1 X100 Y100 Z3 F6000"));
    assert!(does(
        &mut m,
        "PROBE_EDDY_CURRENT_CALIBRATE MANUAL_METHOD=tap"
    ));
    let by_itself = saved(&mut m, &text);
    for new in [by_hand, by_itself] {
        let (settings, wiring) = read(&new).expect("the settings make sense");
        let boards = Sim::new(&built().unwrap(), &settings, wiring, 0);
        let mut m = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
        m.set_macros(&new).unwrap();
        m.coil_high = 0.2;
        assert!(m.until(20, |m| m.controller.status().boards == Boards::Ready));
        assert!(does(&mut m, "G28\nPROBE"));
        assert!(does(&mut m, "G1 X100 Y100 Z3 F6000\nPROBE"));
        let Told::Probe([.., felt]) = told(&m) else {
            panic!("{:?}", told(&m));
        };
        // Zero is where that is, and the nozzle is where it is said to be.
        assert!(does(&mut m, "G1 Z3"));
        let is = m.position()[2] - 3.0 + f64::from(felt);
        println!("felt {felt}, {is} off");
        assert!(is.abs() < 0.012, "{is}");
        // By how much somebody has it go lower belongs to it from then on.
        assert!(does(
            &mut m,
            "SET_GCODE_OFFSET Z=-0.05\nZ_OFFSET_APPLY_PROBE"
        ));
        let lower = saved(&mut m, &new);
        let first = |text: &str| -> f64 {
            let (_, rest) = text.split_once("calibrate:").unwrap();
            rest.trim_start()
                .split(':')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        assert!((first(&lower) - first(&new) - 0.05).abs() < 1e-5);
    }
}

#[test]
fn one_that_nobody_knows_anything_of_is_found_out_without_z() {
    let whole = text("", PROBE);
    let (before, rest) = whole.split_once("calibrate:").unwrap();
    let after = &rest[rest.find("[bed_mesh]").unwrap()..];
    let text = format!("{before}{after}");
    let Some(path) = built() else { return };
    let (settings, wiring) = read(&text).expect("the settings make sense");
    let boards = Sim::new(&path, &settings, wiring, 0);
    let mut m = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    m.set_macros(&text).unwrap();
    assert!(m.until(20, |m| m.controller.status().boards == Boards::Ready));
    // It would stop anywhere, or nowhere.
    does(&mut m, "G28");
    assert_eq!(told(&m), Told::Failed(Trouble::CannotDo));
    assert!(!m.controller.status().homed[2]);
    assert!(does(&mut m, "G28 X Y\nG1 X100 Y100 F6000"));
    let name = "PROBE_EDDY_CURRENT_CALIBRATE";
    assert!(does(&mut m, name), "{}", said(&m));
    assert!(does(&mut m, "ABORT"));
    assert!(!m.controller.status().homed[2]);
    assert!(does(&mut m, name), "{}", said(&m));
    down(&mut m);
    assert!(does(&mut m, "ACCEPT"), "{}", said(&m));
    assert!(!m.controller.status().homed[2]);
    let new = saved(&mut m, &text);
    let (_, wiring) = read(&new).expect("the settings make sense");
    let Some(hs_boards::Is::Coil(coil)) = &wiring.boards[0].cell else {
        panic!("{:?}", wiring.boards[0].cell);
    };
    for (hertz, z) in &coil.curve {
        assert!((hertz - swings(*z)).abs() < 400.0, "{hertz} at {z}");
    }
}

#[test]
fn by_how_much_it_slows_down_as_the_nozzle_touches_is_found_out() {
    let text = text("", PROBE);
    let Some(mut m) = machine("", PROBE) else {
        return;
    };
    m.set_macros(&text).unwrap();
    assert!(does(&mut m, "G28\nG1 X100 Y100 Z3 F6000"));
    let name = "PROBE_EDDY_CURRENT_TAP_CALIBRATE";
    assert!(!does(&mut m, &format!("{name} TAP=refine")));
    assert!(!does(&mut m, &format!("{name} TAP=verify")));
    for step in ["guess", "refine", "verify"] {
        assert!(does(&mut m, &format!("{name} TAP={step}")), "{}", said(&m));
        println!("{}\n", said(&m));
    }
    assert!(does(&mut m, name));
    assert!(said(&m).contains("Last tap: z="), "{}", said(&m));
    let new = saved(&mut m, &text);
    let most = new.split_once("tap_threshold: ").unwrap().1;
    let most: f64 = most.lines().next().unwrap().parse().unwrap();
    assert!((10_000.0..14_000.0).contains(&most), "{most}");
}

#[test]
fn what_it_does_as_it_gets_warm_is_found_out_and_allowed_for() {
    let more = "\
[temperature_probe btt_eddy]
sensor_type: EPCOS 100K B57560G104F
sensor_pin: PA3
horizontal_move_z: 2
";
    let text = text("", PROBE).replace("[bed_mesh]", &format!("{more}[bed_mesh]"));
    let start = |text: &str| {
        let path = built()?;
        let (settings, wiring) = read(text).expect("the settings make sense");
        let boards = Sim::new(&path, &settings, wiring, 0);
        let mut m = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
        m.set_macros(text).unwrap();
        assert!(m.until(20, |m| m.controller.status().boards == Boards::Ready));
        Some(m)
    };
    let Some(mut m) = start(&text) else {
        return;
    };
    let warm = |m: &mut Machine, is: f32| {
        // It stays like that.
        for block in &mut m.blocks[2..] {
            block.loss = 0.0;
            block.set(is);
        }
        m.boards.as_mut().unwrap().warmer = -150.0 * f64::from(is - 22.0);
        m.run(1500);
    };
    warm(&mut m, 25.0);
    assert!(does(&mut m, "G28\nG1 X100 Y100 Z3 F6000"));
    // First how fast it swings, which says how warm it was.
    assert!(does(
        &mut m,
        "PROBE_EDDY_CURRENT_CALIBRATE MANUAL_METHOD=tap"
    ));
    println!("{}", said(&m));
    assert!(does(&mut m, "G1 X100 Y100 Z3 F6000"));
    let calls = "TEMPERATURE_PROBE_CALIBRATE PROBE=btt_eddy";
    assert!(!does(&mut m, &format!("{calls} TARGET=26")));
    assert!(does(
        &mut m,
        &format!("{calls} TARGET=45 STEP=5 MANUAL_METHOD=tap")
    ));
    assert!(!does(&mut m, &format!("{calls} TARGET=45")));
    for is in [30.5, 36.0, 41.5, 47.0] {
        warm(&mut m, is);
        assert!(m.finish(60));
        println!("{}", said(&m));
    }
    let new = saved(&mut m, &text);
    assert!(new.contains("drift_calibration:"), "{new}");
    assert!(new.contains("calibration_temp: 25."), "{new}");
    // Then it does not matter how warm it is.
    let mut m = start(&new).unwrap();
    for (is, allows) in [(25.0, true), (45.0, true), (45.0, false)] {
        warm(&mut m, is);
        let enable = u8::from(allows);
        assert!(does(
            &mut m,
            &format!("TEMPERATURE_PROBE_ENABLE ENABLE={enable}")
        ));
        assert!(does(&mut m, "G28\nPROBE"));
        let Told::Probe([.., felt]) = told(&m) else {
            panic!("{:?}", told(&m));
        };
        assert!(does(&mut m, "G1 Z3"));
        let off = m.position()[2] - 3.0 + f64::from(felt);
        println!("at {is} °C {off} off");
        assert!((off.abs() < 0.012) == allows, "{off}");
    }
}

/// How hard its coil is best driven, and that it measures as before once that is known.
#[test]
fn how_hard_its_coil_is_driven_is_found_out() {
    let Some(mut machine) = machine("reg_drive_current: 15", PROBE) else {
        return;
    };
    machine
        .set_macros(&text("reg_drive_current: 15", PROBE))
        .unwrap();
    machine.start("LDC_CALIBRATE_DRIVE_CURRENT CHIP=btt_eddy\nSAVE_CONFIG\nM400\n");
    assert!(machine.finish(60));
    let says = &machine.macros.says().lines;
    assert_eq!(
        machine.controller.status().ended,
        Some(Ended::Done),
        "{says:?}"
    );
    assert!(says[0].contains("reg_drive_current: 17"), "{says:?}");
    let found = machine.macros.take_findings(&[]).unwrap();
    assert_eq!(found[0].1, "reg_drive_current");
    assert!(homes(&mut machine));
}
