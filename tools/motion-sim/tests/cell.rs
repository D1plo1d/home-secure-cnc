// SPDX-License-Identifier: AGPL-3.0-or-later

//! A nozzle that feels the bed with a load cell on the printer's own board, which has Klipper's
//! own code for boards: `tests/boards.rs` has more of those.

use hs_boards::Wiring;
use hs_cnc::{BoardFault, Boards, Command, Fault, Settings, State, Wrong};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

/// As a CORE One+ is, with all of it on one board.
fn text(more: &str) -> String {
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
            "rotation_distance: 8\nendstop_pin: probe:z_virtual_endstop\nposition_min: -3\nposition_max: 200\nhoming_speed: 6",
        ),
        motor(
            "extruder",
            "PD6",
            "PD7",
            "rotation_distance: 22\nnozzle_diameter: 0.4\nsensor_type: ATC Semitec 104GT-2\ncontrol: pid\npid_kp: 21.5\npid_ki: 1.06\npid_kd: 109\nmin_temp: 0\nmax_temp: 290",
        ),
    ];
    format!(
        "[mcu]
serial: usb
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 5000
max_z_velocity: 12
max_z_accel: 200
{x}{y}{z}{e}[load_cell_probe]
sensor_type: hx717
sclk_pin: PG1
dout_pin: PE7
z_offset: 0
speed: 3
lift_speed: 10
sample_retract_dist: 2
counts_per_gram: 52.083
reference_tare_counts: 473299
sensor_orientation: inverted
{more}
[bed_mesh]
speed: 150
horizontal_move_z: 2
mesh_min: 20, 20
mesh_max: 230, 200
probe_count: 5, 5
[home_secure]
filament_path: 60
"
    )
}

fn read(text: &str) -> Result<(Settings, Wiring), Wrong> {
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out)?;
    Ok((*settings, wiring))
}

fn machine(more: &str) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let (settings, wiring) = read(&text(more)).expect("the settings make sense");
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

#[test]
fn the_nozzle_finds_the_bed_and_how_uneven_it_is() {
    let Some(mut machine) = machine("") else {
        return;
    };
    machine.bed = |x, y| 0.3 + 0.001 * x - 0.0004 * y;
    assert!(homes(&mut machine), "{:?}", machine.controller.status());
    machine.start("G1 Z1 F600\n");
    assert!(machine.finish(60));
    let at = machine.position();
    let off = at[2] - 1.0 - (machine.bed)(at[0], at[1]);
    println!("homed {off} off, pushed {} g", machine.pushed);
    assert!(off.abs() < 0.02, "{off}");
    // It is stopped soon enough to do no harm, going as fast as it homes too.
    assert!(
        (75.0..900.0).contains(&machine.pushed),
        "{}",
        machine.pushed
    );
    // Long after it was used last, when it has been switched off.
    machine.run(15_000);
    machine.start("BED_MESH_CALIBRATE\nG1 X20 Y20 Z1 F6000\n");
    assert!(machine.finish(200), "{:?}", machine.controller.status());
    let near = machine.position();
    machine.start("G1 X230 Y200 Z1 F6000\n");
    assert!(machine.finish(60));
    let far = machine.position();
    let over = |at: [f64; 4]| at[2] - (machine.bed)(at[0], at[1]);
    println!("{near:?} {far:?}: {} {}", over(near), over(far));
    assert!((over(near) - 1.0).abs() < 0.02 && (over(far) - 1.0).abs() < 0.02);
    assert!((over(near) - over(far)).abs() < 0.012);
}

#[test]
fn a_cell_that_says_nothing_or_too_much_stops_it() {
    let Some(mut machine) = machine("") else {
        return;
    };
    machine.boards.as_mut().unwrap().has_accelerometer = false;
    assert!(!homes(&mut machine));
    let why = machine.controller.status().state;
    assert_eq!(why, State::Stopped(Fault::Board(0, BoardFault::Cell)));
    // Something pushes on it already, or it was never told how it rests.
    let Some(mut machine) = self::machine("force_safety_limit: 100\nreference_tare_counts: 500000")
    else {
        return;
    };
    assert!(!homes(&mut machine));
    let why = machine.controller.status().state;
    assert_eq!(why, State::Stopped(Fault::Board(0, BoardFault::Cell)));
}

#[test]
fn what_cannot_stop_in_time_is_refused() {
    let wrong = |text: String| read(&text).map(|_| ()).unwrap_err();
    let is = text("");
    for (from, to, key) in [
        ("counts_per_gram: 52.083\n", "", "counts_per_gram"),
        (
            "reference_tare_counts: 473299\n",
            "",
            "reference_tare_counts",
        ),
        ("hx717", "cs1237", "sensor_type"),
        ("sclk_pin: PG1\n", "", "sclk_pin"),
        (
            "speed: 3\n",
            "speed: 3\nbuzz_filter_cutoff_frequency: 81\n",
            "buzz_filter_cutoff_frequency",
        ),
    ] {
        assert!(is.contains(from));
        assert_eq!(wrong(is.replace(from, to)).key, key);
    }
}
