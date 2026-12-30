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
    machine_of(&text(more))
}

fn machine_of(text: &str) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let (settings, wiring) = read(text).expect("the settings make sense");
    let boards = Sim::new(&path, &settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    if !machine.until(20, ready) {
        // Prusa's has a Klipper of its own, which knows only one kind of chip.
        let lacks = machine.boards.and_then(|boards| boards.lacks);
        assert!(path.ends_with("prusa"), "{lacks:?}");
        return None;
    }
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
    assert!((over(near) - over(far)).abs() < 0.015);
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
        ("hx717", "hx712", "sensor_type"),
        ("hx717", "ads1220", "data_ready_pin"),
        ("sclk_pin: PG1\n", "", "sclk_pin"),
        (
            "speed: 3\n",
            "speed: 3\nbuzz_filter_cutoff_frequency: 79\n",
            "buzz_filter_cutoff_frequency",
        ),
    ] {
        assert!(is.contains(from));
        assert_eq!(wrong(is.replace(from, to)).key, key);
    }
}

/// Every chip that Klipper knows, and the filters that it has for what they say.
#[test]
fn any_chip_will_do() {
    let four = "cs_pin: PF1\nspi_software_sclk_pin: PF2\nspi_software_mosi_pin: PF3\n\
                spi_software_miso_pin: PF4\ndata_ready_pin: PE7";
    let buzz = "buzz_filter_cutoff_frequency: 150\nnotch_filter_frequencies: 50, 60";
    for (chip, wires) in [
        ("hx711", "sclk_pin: PG1\ndout_pin: PE7".to_string()),
        (
            "hx717",
            format!("sclk_pin: PG1\ndout_pin: PE7\n{buzz}\ndrift_filter_cutoff_frequency: 0.8"),
        ),
        ("cs1237", "sclk_pin: PG1\ndout_pin: PE7".into()),
        ("ads1220", "cs_pin: PF1\ndata_ready_pin: PE7".into()),
        (
            "ads131m02",
            "cs_pin: PF1\ndata_ready_pin: PE7\nclock_freq: 8192000\nadc_channel: 1".into(),
        ),
        (
            "ads131m04",
            "cs_pin: PF1\ndata_ready_pin: PE7\nclock_freq: 8192000\nsample_rate: 1000".into(),
        ),
        ("ads1220", format!("{four}\nsample_rate: 350\ngain: 64")),
    ] {
        let text = text("").replace("sclk_pin: PG1\ndout_pin: PE7", &wires);
        let text = text.replace("hx717", chip);
        if chip == "ads1220" && wires.contains("software") {
            // The board that is not there only has its own four for this.
            read(&text).unwrap();
            continue;
        }
        let Some(mut machine) = machine_of(&text) else {
            continue;
        };
        machine.bed = |x, y| 0.3 + 0.001 * x - 0.0004 * y;
        assert!(
            homes(&mut machine),
            "{chip}: {:?}",
            machine.controller.status()
        );
        machine.start("G1 Z1 F600\n");
        assert!(machine.finish(60));
        let at = machine.position();
        let off = at[2] - 1.0 - (machine.bed)(at[0], at[1]);
        println!("{chip}: {off} off, pushed {} g", machine.pushed);
        assert!(off.abs() < 0.025, "{chip}: {off}");
    }
}

/// What is said since then.
fn says(machine: &mut Machine, line: &str) -> Vec<String> {
    let before = machine.macros.says().count;
    machine.start(line);
    assert!(machine.finish(120), "{line}: {:?}", machine.said);
    machine.run(20);
    let says = machine.macros.says();
    let count = (says.count - before) as usize;
    assert!(
        count > 0,
        "{line}: {:?} {:?}",
        machine.said,
        machine.controller.status().told
    );
    let skipped = says.lines.len().saturating_sub(count);
    says.lines.iter().skip(skipped).cloned().collect()
}

/// Scales that nothing is felt with, and what a person does with them, as with Klipper.
#[test]
fn scales_weigh() {
    let more = "[load_cell spool]\nsensor_type: cs1237\nsclk_pin: PG2\ndout_pin: PG3\n\
                [load_cell bin]\nsensor_type: ads1220\ncs_pin: PF1\ndata_ready_pin: PG4\n\
                counts_per_gram: 52.083\nreference_tare_counts: 473299\n[gcode_macro SAY]\n\
                gcode:\n {% set s = printer['load_cell ' ~ params.OF] %}\n RESPOND \
                MSG=\"{s.force_g} {s.is_calibrated} {s.tare_counts}\"\n";
    let text = text("") + more;
    let Some(mut machine) = machine_of(&text) else {
        return;
    };
    machine.set_macros(&text).unwrap();
    machine.run(1500);
    let on = |machine: &mut Machine, which: usize, grams: f64| {
        machine.boards.as_mut().unwrap().on[which] = grams;
        machine.run(600);
    };
    let near = |text: &str, wanted: f64| {
        let number = text.split(['g', ' ', '%']).find_map(|n| n.parse().ok());
        let is: f64 = number.unwrap_or(f64::NAN);
        assert!((is - wanted).abs() < 0.6, "{text} for {wanted}");
    };
    on(&mut machine, 2, 500.0);
    near(
        &says(&mut machine, "LOAD_CELL_READ LOAD_CELL=bin\n")[0],
        500.0,
    );
    near(&says(&mut machine, "SAY OF=bin\n")[0], 500.0);
    says(&mut machine, "LOAD_CELL_TARE LOAD_CELL=bin\n");
    on(&mut machine, 2, 380.0);
    near(
        &says(&mut machine, "LOAD_CELL_READ LOAD_CELL=bin\n")[0],
        -120.0,
    );

    // Nobody knows yet what this one counts for a gram.
    let said = says(&mut machine, "LOAD_CELL_READ LOAD_CELL=spool\n");
    assert!(said[0].starts_with("---.-g (5.64"), "{said:?}");
    let said = says(&mut machine, "LOAD_CELL_CALIBRATE LOAD_CELL=spool\n");
    assert!(said[0].contains("Starting load cell"), "{said:?}");
    let said = says(&mut machine, "CALIBRATE GRAMS=100\n");
    assert_eq!(said, ["You must use TARE first."]);
    let said = says(&mut machine, "TARE\n");
    assert!(said[0].contains("tare value: 5.64%"), "{said:?}");
    on(&mut machine, 1, 5000.0);
    let said = says(&mut machine, "CALIBRATE GRAMS=5000\n");
    assert!(said[0].contains("Counts/gram: 52.0"), "{said:?}");
    let said = says(&mut machine, "ACCEPT\n");
    assert!(said[0].contains("settings"), "{said:?}");
    near(
        &says(&mut machine, "LOAD_CELL_READ LOAD_CELL=spool\n")[0],
        5000.0,
    );

    let said = says(&mut machine, "LOAD_CELL_DIAGNOSTIC LOAD_CELL=spool\n");
    assert!(said.iter().any(|line| line == "Sensor reported no errors"));
    let taken = said.iter().find(|line| line.starts_with("Measured"));
    let taken = taken.expect("it says how often");
    assert!(taken.contains("second: 648"), "{taken}");

    // The nozzle's own, and somebody who taps it.
    near(&says(&mut machine, "LOAD_CELL_READ\n")[0], 0.0);
    machine.start("LOAD_CELL_TEST_TAP TAPS=2\n");
    for _ in 0..2 {
        machine.run(700);
        machine.boards.as_mut().unwrap().taps = 200.0;
        machine.run(100);
        machine.boards.as_mut().unwrap().taps = 0.0;
    }
    assert!(machine.finish(20));
    let last = machine.macros.says().lines.back().cloned();
    assert_eq!(last.as_deref(), Some("Test complete, 2 taps detected"));
    assert!(homes(&mut machine));
}

/// Until somebody has found out what it counts nothing is felt with it, and that can be done here.
#[test]
fn one_that_is_not_calibrated_does_not_feel() {
    let text = text("").replace(
        "counts_per_gram: 52.083\nreference_tare_counts: 473299\n",
        "",
    );
    let Some(mut machine) = machine_of(&text) else {
        return;
    };
    let homes = machine.controller.command(Command::Home([true; 3]));
    assert!(homes.is_err());
    machine.set_macros(&text).unwrap();
    machine.run(1500);
    says(&mut machine, "LOAD_CELL_CALIBRATE\n");
    says(&mut machine, "TARE\n");
    machine.boards.as_mut().unwrap().taps = 3000.0;
    machine.run(500);
    let said = says(&mut machine, "CALIBRATE GRAMS=3000\n");
    assert!(said[0].contains("Counts/gram: 52.0"), "{said:?}");
}
