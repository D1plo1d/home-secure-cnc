// SPDX-License-Identifier: AGPL-3.0-or-later

//! `SHAPER_CALIBRATE` with an ADXL345 on a board of the printer's own, which Klipper's own code
//! for boards asks: `tests/boards.rs` has more of those.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, Settings, Shaped, State, Told, Trouble};
use motion_sim::board::{Sim, UUID, built};
use motion_sim::machine::Machine;
use motion_sim::rings::Rings;

const PLACES: &str = "125, 125, 20";

/// A printer whose head has a board with the extruder's motor and an accelerometer.
fn machine(wire: &str, places: &str, more: &str) -> Option<Machine> {
    with(
        "adxl345 head",
        wire,
        places,
        &format!("cs_pin: EBB:PB12\n{more}"),
    )
}

/// The same with an accelerometer of a kind.
fn with(chip: &str, wire: &str, places: &str, more: &str) -> Option<Machine> {
    let path = built()?;
    let text = format!(
        "[mcu]
serial: /dev/serial0
[mcu EBB]
{wire}
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 5000
max_z_velocity: 15
max_z_accel: 300
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA2
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA1
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
endstop_pin: ^!PA3
position_endstop: 0
position_max: 200
homing_speed: 8
[extruder]
step_pin: EBB:PD0
dir_pin: EBB:PD1
enable_pin: !EBB:PD2
microsteps: 16
rotation_distance: 22.6789511
nozzle_diameter: 0.4
sensor_type: ATC Semitec 104GT-2
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: 0
max_temp: 290
[home_secure]
filament_path: 60
[input_shaper]
shaper_freq_x: 80
shaper_freq_y: 80
[{chip}]
{more}
[resonance_tester]
accel_chip: {chip}
probe_points: {places}
min_freq: 15
max_freq: 80
hz_per_sec: 2
"
    );
    let mut out = None;
    let (settings, wiring): (&mut Settings, _) = Wiring::read(&text, &mut out).unwrap();
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.rings = Some(Rings::new([52.0, 37.0]));
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(machine.until(20, ready));
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.finish(60));
    Some(machine)
}

/// Runs a job, and says what it came to for X and for Y.
fn runs(machine: &mut Machine, job: &str) -> [Option<Shaped>; 2] {
    let mut out = [None; 2];
    machine.start(job);
    for _ in 0..400_000 {
        machine.step();
        let status = machine.controller.status();
        if let Told::Shaped(axis, shaped) = status.told {
            out[usize::from(axis)] = Some(shaped);
        }
        if status.state == State::Idle {
            break;
        }
    }
    out
}

fn suits(shaped: Option<Shaped>, rings: f32) {
    let shaped = shaped.expect("something was found");
    println!("{rings} Hz: {shaped:?}");
    // The frequency of a shaper is not quite that of what it is for.
    assert!((shaped.hertz / rings - 1.0).abs() < 0.15 && shaped.left < 0.05);
}

#[test]
fn finds_out_how_the_head_rings() {
    for wire in [format!("canbus_uuid: {UUID}"), "serial: usb".into()] {
        let Some(mut machine) = machine(&wire, PLACES, "") else {
            return;
        };
        let found = runs(&mut machine, "SHAPER_CALIBRATE\nG1 X20 Y30 F9000\n");
        let status = machine.controller.status();
        assert_eq!(status.ended, Some(Ended::Done));
        suits(found[0], 52.0);
        suits(found[1], 37.0);
        // It still knows where it is, and is.
        let at = machine.position();
        assert!(
            (at[0] - 20.0).abs() < 0.02 && (at[1] - 30.0).abs() < 0.02,
            "{at:?}"
        );
        assert_eq!(machine.motors.bad_pulses, 0);
    }
}

/// All kinds of them, by four wires or by two, come to the same.
#[test]
fn whatever_measures_it() {
    let by_two = "i2c_mcu: EBB";
    for (chip, more, hertz) in [
        ("lis2dw", "cs_pin: EBB:PB12", 1631.0),
        ("lis2dw", "i2c_mcu: EBB\ni2c_bus: i2c1", 1580.0),
        ("lis3dh", "cs_pin: EBB:PB12", 1344.0),
        ("lis3dh", "i2c_mcu: EBB\ni2c_address: 24", 1360.0),
        ("bmi160 head", "cs_pin: EBB:PB12", 1600.0),
        ("bmi160", by_two, 1590.0),
        ("mpu9250", by_two, 4010.0),
        ("icm20948", by_two, 4490.0),
    ] {
        // Older Klippers do not know all of them.
        let Some(path) = built() else { return };
        let knows = std::fs::read_to_string(path.join("klipper-can/out/klipper.dict")).unwrap();
        let needs = match chip.split(' ').next().unwrap() {
            "lis3dh" => "lis_chip_type",
            // That of 2024 only reads one in four of its samples. A newer one knows this one, too.
            "lis2dw" => "config_bmi160",
            kind => &format!("config_{kind}"),
        };
        if !knows.contains(needs) || !knows.contains("sensor_bulk_data") {
            continue;
        }
        let wire = format!("canbus_uuid: {UUID}");
        let Some(mut machine) = with(chip, &wire, PLACES, more) else {
            return;
        };
        machine.rings.as_mut().unwrap().samples_a_second = hertz;
        let found = runs(&mut machine, "SHAPER_CALIBRATE AXIS=Y\n");
        println!("{chip} {more:?}");
        assert_eq!(machine.controller.status().ended, Some(Ended::Done));
        suits(found[1], 37.0);
        // And once more.
        suits(runs(&mut machine, "SHAPER_CALIBRATE AXIS=X\n")[0], 52.0);
        // Nobody answers.
        machine.boards.as_mut().unwrap().has_accelerometer = false;
        runs(&mut machine, "SHAPER_CALIBRATE\n");
        let ended = machine.controller.status().ended;
        // A board of 2024 stops by itself if nobody answers on two wires.
        let stops = more.starts_with("i2c") && !knows.contains("i2c_transfer");
        let wanted = match stops {
            true => Ended::Cancelled,
            false => Ended::Failed(Trouble::NoShake, 1),
        };
        assert_eq!(ended, Some(wanted), "{chip}");
    }
}

#[test]
fn only_one_axis_at_several_places() {
    let places = "100, 125, 20\n  150, 100, 10";
    let wire = format!("canbus_uuid: {UUID}");
    let more = "spi_bus: spi2\naxes_map: -x, z, y";
    let Some(mut machine) = machine(&wire, places, more) else {
        return;
    };
    let found = runs(&mut machine, "SHAPER_CALIBRATE AXIS=y FREQ_END=70\n");
    assert_eq!(found[0], None);
    suits(found[1], 37.0);
}

#[test]
fn what_goes_wrong_is_said() {
    let wire = format!("canbus_uuid: {UUID}");
    // Too near to its end to go to and fro.
    let Some(mut near) = machine(&wire, "3, 125, 20", "") else {
        return;
    };
    let why = |machine: &mut Machine| match machine.controller.status().ended {
        Some(Ended::Failed(why, _)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(runs(&mut near, "SHAPER_CALIBRATE\n"), [None; 2]);
    assert_eq!(why(&mut near), Trouble::OutOfBounds);
    assert!(near.position()[0] >= -0.01);

    // Another chip is on those wires, or none.
    let mut none = machine(&wire, PLACES, "").unwrap();
    none.boards.as_mut().unwrap().has_accelerometer = false;
    assert_eq!(runs(&mut none, "SHAPER_CALIBRATE\n"), [None; 2]);
    assert_eq!(why(&mut none), Trouble::NoShake);

    // It gives up while it is asked, or a person does.
    for by_hand in [false, true] {
        let mut stops = machine(&wire, PLACES, "").unwrap();
        stops.start("SHAPER_CALIBRATE\n");
        assert!(stops.until(30, |m| {
            m.controller
                .status()
                .shakes
                .is_some_and(|(_, at)| at > 30.0)
        }));
        match by_hand {
            true => stops.controller.command(Command::Cancel).unwrap(),
            false => stops.boards.as_mut().unwrap().has_accelerometer = false,
        }
        assert!(
            stops.finish(20),
            "{by_hand} {:?}",
            stops.controller.status()
        );
        let status = stops.controller.status();
        assert_eq!(status.shakes, None);
        assert_eq!(
            status.ended,
            Some(match by_hand {
                true => Ended::Cancelled,
                false => Ended::Failed(Trouble::NoShake, 1),
            })
        );
        // And it goes on as if nothing had been.
        stops.start("G28\nG1 X20 Y30 F9000\n");
        assert!(stops.finish(60));
        let at = stops.position();
        assert!(
            (at[0] - 20.0).abs() < 0.02 && (at[1] - 30.0).abs() < 0.02,
            "{at:?}"
        );
    }
}

/// What accelerometers say as nothing moves, and what is in their registers.
#[test]
fn an_accelerometer_can_be_asked() {
    for (chip, wires, hertz) in [
        ("adxl345", "cs_pin: EBB:PB12", 3200.0),
        ("lis2dw", "i2c_mcu: EBB\ni2c_bus: i2c1", 1580.0),
    ] {
        let more = format!("{wires}\naxes_map: -y, x, z");
        let Some(mut machine) = with(chip, "serial: usb", PLACES, &more) else {
            return;
        };
        machine.rings.as_mut().unwrap().samples_a_second = hertz;
        let text = format!(
            "[{chip}]\n{}\n[mcu EBB]\nserial: usb\n[resonance_tester]\naccel_chip: {chip}\n",
            more
        );
        machine.set_macros(&text).unwrap();
        machine.start(
            "ACCELEROMETER_QUERY\nMEASURE_AXES_NOISE MEAS_TIME=1\n\
             ACCELEROMETER_DEBUG_WRITE REG=0x1f VAL=0x35\nACCELEROMETER_DEBUG_READ REG=0x1F\n\
             ACCELEROMETER_DEBUG_READ REG=0\nG1 X30 F6000\n",
        );
        assert!(machine.finish(60));
        let says = &machine.macros.says().lines;
        assert_eq!(
            machine.controller.status().ended,
            Some(Ended::Done),
            "{says:?}"
        );
        println!("{says:?}");
        assert!(says[0].starts_with("accelerometer values (x, y, z): "));
        assert!(says[1].starts_with("Axes noise for xy-axis accelerometer: "));
        assert_eq!(says[2], "Accelerometer REG[0x1f] = 0x35");
        assert_eq!(says.len(), 4);
        // It still finds out how the head shakes.
        let found = runs(&mut machine, "SHAPER_CALIBRATE AXIS=X\n");
        suits(found[0], 52.0);
    }
}
