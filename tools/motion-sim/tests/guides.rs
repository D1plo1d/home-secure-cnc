// SPDX-License-Identifier: AGPL-3.0-or-later

//! What takes somebody's hand, step by step, as with Klipper: how high the bed is under a sheet
//! of paper, the screws of the bed, and a gantry that is twisted.

use hs_cnc::{Command, Ended, Settings, State, Told, Trouble};
use motion_sim::machine::Machine;

const COMMON: &str = "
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
position_max: 250
position_min: -2
homing_speed: 8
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
const PROBE: &str = "
[probe]
x_offset: -30
y_offset: 5
z_offset: 1.0
lift_speed: 10
";

fn machine(more: &str) -> Machine {
    let z = "microsteps: 16\nposition_max: 250";
    let z_pin = match more.contains("[probe]") {
        true => "endstop_pin: probe:z_virtual_endstop",
        false => "position_endstop: 0.5",
    };
    let common = COMMON.replace(z, &format!("{z}\n{z_pin}"));
    let text = format!("{common}{more}");
    let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut m = Machine::new(settings.profile, [80.0, 30.0, 12.0]);
    m.set_macros(&text).unwrap();
    m
}

fn said(m: &Machine) -> String {
    let lines: Vec<String> = m.macros.says().lines.iter().cloned().collect();
    lines.join("\n")
}

fn last(m: &Machine) -> &str {
    m.macros.says().lines.back().unwrap()
}

/// Whether it does what these lines say.
fn does(m: &mut Machine, lines: &str) -> bool {
    m.said = None;
    assert!(m.errand(lines));
    m.said.is_none()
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
    let at = m.position()[2];
    assert!(at.abs() < 0.004, "{at}: {}", said(m));
}

fn found(m: &mut Machine) -> Vec<(String, String, String)> {
    assert!(does(m, "SAVE_CONFIG"));
    m.macros.take_findings(&[]).unwrap_or_default()
}

#[test]
fn how_high_the_probe_is_is_found_with_a_sheet_of_paper() {
    for mesh in [false, true] {
        let bed = "[bed_mesh]\nmesh_min: 10, 10\nmesh_max: 200, 225\nprobe_count: 5,5\n";
        let mut m = machine(&format!("{PROBE}{}", if mesh { bed } else { "" }));
        // It really feels the bed 1.35 mm above it.
        m.probe_off = 0.35;
        if mesh {
            // Flat where it is looked at.
            m.bed = |x, y| ((x - 117.5).abs() + (y - 122.5).abs() - 20.0).max(0.0) * 0.004;
            assert!(does(&mut m, "G28\nBED_MESH_CALIBRATE"));
            assert!(m.controller.status().state == State::Idle);
        } else {
            assert!(does(&mut m, "G28"));
        }
        assert!(does(&mut m, "G1 X147.5 Y117.5 Z5 F6000"));
        assert!(does(&mut m, "PROBE_CALIBRATE SAMPLES=2"), "{}", said(&m));
        assert!(said(&m).contains("Starting manual Z probe"), "{}", said(&m));
        // The nozzle is where the probe was.
        let at = m.position();
        assert!((at[0] - 117.5).abs() < 0.02 && (at[1] - 122.5).abs() < 0.02);
        assert!((5.9..6.36).contains(&at[2]), "{at:?}");
        assert!(!does(&mut m, "PROBE_CALIBRATE"));
        assert!(!does(&mut m, "ADJUSTED"));
        assert!(!does(&mut m, "TESTZ Z=up"));
        down(&mut m);
        assert!(does(&mut m, "ACCEPT"));
        assert!(last(&m).starts_with("probe: z_offset: 1.3"), "{}", said(&m));
        let all = found(&mut m);
        assert_eq!((&*all[0].0, &*all[0].1), ("probe", "z_offset"));
        let off: f64 = all[0].2.parse().unwrap();
        assert!((off - 1.35).abs() < 0.006, "{off}");
        // It goes by the bed as before.
        assert_eq!(m.controller.status().bed.is_some(), mesh);
        assert!(does(&mut m, "G1 Z5 F600\nG1 X200 Y117.5 F6000"));
        let wanted = 5.35 + (m.bed)(200.0, 117.5);
        let at = m.position()[2];
        assert!((at - wanted).abs() < 0.05, "{at}, not {wanted}");
        // Nobody is asked any more.
        assert!(!does(&mut m, "TESTZ Z=-1") && !does(&mut m, "ACCEPT") && !does(&mut m, "ABORT"));
    }
}

#[test]
fn how_high_the_switch_of_z_is_is_found_so_too() {
    let say = "[gcode_macro SAY]\ngcode:\n  {% set p = printer.manual_probe %}\n  RESPOND \
               MSG=\"{p.is_active} {p.z_position|round(1)} {p.z_position_lower} \
               {p.z_position_upper|round(1)}\"\n[gcode_macro ASLEEP]\ngcode:\n  RESPOND \
               MSG=\"{printer.manual_probe}\"\n";
    let mut m = machine(say);
    // It knows where it is before anybody is asked.
    assert!(does(&mut m, "Z_ENDSTOP_CALIBRATE\nTESTZ Z=-1"));
    let homes = m.controller.status().told;
    assert_eq!(homes, Told::Failed(Trouble::NotHomed));
    assert!(does(&mut m, "ABORT"));
    assert!(does(&mut m, "G28\nG1 X100 Y100 Z3 F6000"));
    // The bed is a little higher than it was thought to be.
    let up = m.position()[2] - 3.0;
    assert!(does(
        &mut m,
        "Z_ENDSTOP_CALIBRATE SPEED=8\nTESTZ Z=-0.5\nTESTZ Z=-0.5\nSAY"
    ));
    assert_eq!(last(&m), "True 2.0 None 2.5", "{}", said(&m));
    // Not without having been lower.
    assert!(does(&mut m, "TESTZ Z=1\nACCEPT\nASLEEP"));
    assert!(said(&m).contains("Manual probe failed!"));
    assert!(last(&m).contains("'is_active': False"), "{}", last(&m));
    assert!(does(&mut m, "MANUAL_PROBE\nTESTZ Z=-1\nACCEPT"));
    assert!(last(&m).starts_with("Z position is 2.0"), "{}", said(&m));
    assert!(found(&mut m).is_empty());
    assert!(does(&mut m, "Z_ENDSTOP_CALIBRATE"));
    down(&mut m);
    assert!(does(&mut m, "ACCEPT"));
    let all = found(&mut m);
    assert_eq!((&*all[0].0, &*all[0].1), ("stepper_z", "position_endstop"));
    let end: f64 = all[0].2.parse().unwrap();
    assert!((end - (0.5 + up)).abs() < 0.006, "{end} {up}");
}

#[test]
fn how_twisted_a_gantry_is_is_found_so_too() {
    let twist = "[axis_twist_compensation]\ncalibrate_start_x: 20\ncalibrate_end_x: 200\n\
                 calibrate_y: 110\n";
    let mut m = machine(&format!("{PROBE}{twist}"));
    assert!(does(&mut m, "G28"));
    assert!(!does(&mut m, "AXIS_TWIST_COMPENSATION_CALIBRATE AXIS=Y"));
    assert!(!does(
        &mut m,
        "AXIS_TWIST_COMPENSATION_CALIBRATE SAMPLE_COUNT=1"
    ));
    let off = [0.1, 0.0, -0.04];
    m.probe_off = off[0];
    assert!(
        does(&mut m, "AXIS_TWIST_COMPENSATION_CALIBRATE"),
        "{}",
        said(&m)
    );
    for (i, x) in [20.0, 110.0, 200.0].into_iter().enumerate() {
        let at = m.position();
        assert!(
            (at[0] - x).abs() < 0.02 && (at[1] - 110.0).abs() < 0.02,
            "{at:?}"
        );
        down(&mut m);
        m.probe_off = off.get(i + 1).copied().unwrap_or(0.0);
        assert!(does(&mut m, "ACCEPT"), "{}", said(&m));
    }
    let all = found(&mut m);
    let keys = [
        "z_compensations",
        "compensation_start_x",
        "compensation_end_x",
    ];
    assert_eq!(
        all.iter().map(|(_, key, _)| &**key).collect::<Vec<_>>(),
        keys
    );
    let by: Vec<f64> = all[0].2.split(", ").map(|by| by.parse().unwrap()).collect();
    for (by, wanted) in by.iter().zip([-0.08, 0.02, 0.06]) {
        assert!((by - wanted).abs() < 0.008, "{by:?}, not {wanted}");
    }
    assert_eq!([&*all[1].2, &*all[2].2], ["20", "200"]);
    // The probe goes by it from now on, wherever it is.
    assert!(does(&mut m, "G1 Z5 F600\nG1 X230 Y105 F6000\nPROBE"));
    let Told::Probe([x, _, z]) = m.controller.status().told else {
        panic!("{}", said(&m));
    };
    assert!((x - 200.0).abs() < 0.01 && (z - 0.06).abs() < 0.01, "{z}");
    let before = z;
    assert!(does(&mut m, "G1 Z5 F600\nG1 X50 F6000\nPROBE"));
    let Told::Probe([x, _, z]) = m.controller.status().told else {
        panic!("{}", said(&m));
    };
    assert!(
        (x - 20.0).abs() < 0.01 && (before - z - 0.14).abs() < 0.012,
        "{before} {z}"
    );
    // Giving up says so.
    assert!(does(&mut m, "AXIS_TWIST_COMPENSATION_CALIBRATE") && does(&mut m, "ABORT"));
    assert!(last(&m).contains("calibration aborted"));
}

#[test]
fn the_screws_of_the_bed_are_gone_round() {
    let text = "[bed_screws]\nscrew1: 30, 30\nscrew1_name: front left\nscrew2: 200, 30\n\
                screw3: 200, 200\nscrew3_fine_adjust: 210, 210\nprobe_height: 0.1\n\
                [gcode_macro SAY]\ngcode:\n  {% set s = printer.bed_screws %}\n  RESPOND \
                MSG=\"{s.state} {s.current_screw} {s.accepted_screws}\"\n";
    let mut m = machine(text);
    assert!(does(&mut m, "G28\nBED_SCREWS_ADJUST"), "{}", said(&m));
    let at = |m: &Machine, place: [f64; 3]| {
        let is = m.controller.status().position;
        for i in 0..3 {
            let is = f64::from(is[i]);
            assert!((is - place[i]).abs() < 0.01, "{is}, not {place:?}");
        }
    };
    at(&m, [30.0, 30.0, 0.1]);
    assert!(last(&m).starts_with("Adjust front left. Then run ACCEPT"));
    assert!(!does(&mut m, "BED_SCREWS_ADJUST"));
    assert!(does(&mut m, "ACCEPT"));
    at(&m, [200.0, 30.0, 0.1]);
    assert!(last(&m).starts_with("Adjust screw at 200.000,30.000."));
    // One was turned: they go round until none of them is.
    assert!(does(&mut m, "ADJUSTED\nSAY"));
    assert_eq!(last(&m), "adjust 2 0");
    assert!(does(&mut m, "ACCEPT\nSAY"));
    at(&m, [30.0, 30.0, 0.1]);
    assert_eq!(last(&m), "adjust 0 1");
    assert!(does(&mut m, "ACCEPT\nACCEPT\nSAY"));
    // All right, and now the fine place.
    at(&m, [210.0, 210.0, 0.1]);
    assert_eq!(last(&m), "fine 0 0");
    assert!(does(&mut m, "ACCEPT"));
    // There is one, which is fewer than there are screws: Klipper goes round again.
    at(&m, [30.0, 30.0, 0.1]);
    assert!(does(&mut m, "ABORT\nSAY"));
    assert_eq!(last(&m), "None 0 0");
}

#[test]
fn a_probe_has_lines_of_its_own() {
    // One that has to be told that nothing presses on it now, as those of some of Anycubic's.
    let own = "activate_gcode:\n  RESET\n  RESPOND MSG=\"out {printer.toolhead.homed_axes}\"\n\
               deactivate_gcode: RESPOND MSG=in\n[output_pin reset]\npin: gpio7\nvalue: 1\n\
               [gcode_macro RESET]\ngcode:\n  SET_PIN PIN=reset VALUE=0\n  G4 P300\n\
               \x20 SET_PIN PIN=reset VALUE=1\n[gcode_macro START]\ngcode:\n  G28\n  G90\n\
               \x20 G1 Z5\n  PROBE SAMPLES=2\n  RESPOND MSG=done\n  G1 Z5 F600\n  RESPOND MSG=up\n";
    for (each, wanted) in [
        ("", "out xy\nin\nout xyz\nin\nout xyz\nin\ndone\nup"),
        (
            "deactivate_on_each_sample: False\n",
            "out xy\nin\nout xyz\nin\ndone\nup",
        ),
    ] {
        // The last eight of what was said.
        let mut m = machine(&format!("{PROBE}{each}{own}"));
        let status = |m: &Machine| m.controller.status();
        assert!(does(&mut m, "START"));
        assert_eq!(said(&m), wanted, "{:?}", status(&m).told);
        assert!(matches!(status(&m).told, Told::Probe([.., z]) if z.abs() < 0.01));
        assert!((m.position()[2] - 5.0).abs() < 0.01);
        // From the app, and in a job.
        m.controller.command(Command::Home([true; 3])).unwrap();
        assert!(m.finish(100) && status(&m).homed == [true; 3]);
        assert!(said(&m).ends_with("out xy\nin"), "{}", said(&m));
        m.start("G28 Z\nSTART\nG1 X20 F6000\n");
        assert!(m.finish(200));
        assert_eq!(status(&m).ended, Some(Ended::Done));
        assert!(said(&m).ends_with("in\ndone\nup"), "{}", said(&m));
    }
    // One that goes elsewhere is wrong.
    let away = own.replace("RESPOND MSG=in", "G91\n  G1 X5 F600");
    let mut m = machine(&format!("{PROBE}{away}"));
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.finish(100));
    let status = m.controller.status();
    assert_eq!(
        (status.state, status.told),
        (State::Idle, Told::Failed(Trouble::CannotDo))
    );
    assert!(does(&mut m, "RESPOND MSG=still"));
    assert_eq!(last(&m), "still");
}

const DELTA: &str = "
[printer]
kinematics: delta
max_velocity: 300
max_accel: 3000
max_z_velocity: 200
delta_radius: 130
print_radius: 115
minimum_z_position: -5
[stepper_a]
rotation_distance: 32
microsteps: 16
homing_speed: 60
position_endstop: 370
arm_length: 280.0
[stepper_b]
rotation_distance: 32
microsteps: 16
[stepper_c]
rotation_distance: 32
microsteps: 16
[delta_calibrate]
radius: 100
[extruder]
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: watermark
max_temp: 260
[home_secure]
filament_path: 100
";

#[test]
fn a_deltas_settings_are_found() {
    // What looks like a bowl to it is a radius that is not right.
    fn bowl(x: f64, y: f64) -> f64 {
        0.3 * (x * x + y * y) / 1e4 - 0.1
    }
    let mut radii = Vec::new();
    for probe in ["[probe]\nz_offset: 2\nlift_speed: 50\n", ""] {
        let text = format!("{DELTA}{probe}");
        let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
        let mut m = Machine::new(settings.profile, [0.0, 0.0, 100.0]);
        m.set_macros(&text).unwrap();
        m.bed = bowl;
        assert!(does(&mut m, "G28\nDELTA_CALIBRATE"), "{}", said(&m));
        if probe.is_empty() {
            for _ in 0..7 {
                let over = |m: &Machine| {
                    let [x, y, z, _] = m.position();
                    z - bowl(x, y)
                };
                while over(&m) > 0.01 {
                    let by = -over(&m).max(0.005);
                    assert!(does(&mut m, &format!("TESTZ Z={by:.4}")), "{}", said(&m));
                }
                assert!(does(&mut m, "ACCEPT"), "{}", said(&m));
            }
        }
        m.run(3000);
        let all = found(&mut m);
        let radius = all
            .iter()
            .find(|(_, key, _)| key == "delta_radius")
            .unwrap();
        radii.push(radius.2.parse::<f64>().unwrap());
        assert_eq!(
            all.iter().filter(|(s, ..)| s == "delta_calibrate").count(),
            14
        );
        let height = all.iter().find(|(_, key, _)| key == "height3").unwrap();
        assert_eq!(height.2, if probe.is_empty() { "0" } else { "2" });
    }
    assert!(
        (radii[0] - 130.0).abs() > 0.1 && (radii[0] - radii[1]).abs() < 0.05,
        "{radii:?}"
    );
}

#[test]
fn a_bed_is_measured_without_a_probe() {
    let bed = "[bed_mesh]\nmesh_min: 20, 20\nmesh_max: 210, 200\nprobe_count: 3,3\n";
    fn warped(x: f64, y: f64) -> f64 {
        0.002 * x - 0.001 * y
    }
    let mut m = machine(bed);
    m.bed = warped;
    assert!(does(&mut m, "G28\nBED_MESH_CALIBRATE"), "{}", said(&m));
    for place in 0..9 {
        let over = |m: &Machine| {
            let [x, y, z, _] = m.position();
            z - warped(x, y)
        };
        assert!(over(&m) > 1.0, "{place}");
        while over(&m) > 0.01 {
            let by = -over(&m).max(0.005);
            assert!(does(&mut m, &format!("TESTZ Z={by:.4}")), "{}", said(&m));
        }
        assert!(does(&mut m, "ACCEPT"), "{}", said(&m));
    }
    let status = m.controller.status();
    assert!(status.bed.is_some(), "{:?}", status.told);
    assert!(does(&mut m, "G1 Z2 F600\nG1 X30 Y40 F6000"));
    let low = m.position()[2] - warped(30.0, 40.0);
    assert!(does(&mut m, "G1 X200 Y190"));
    let other = m.position()[2] - warped(200.0, 190.0);
    assert!((low - other).abs() < 0.02, "{low} {other}");
}
