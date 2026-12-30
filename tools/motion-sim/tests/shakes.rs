// SPDX-License-Identifier: AGPL-3.0-or-later

//! `SHAPER_CALIBRATE` with an ADXL345 on a board of the printer's own, which Klipper's own code
//! for boards asks: `tests/boards.rs` has more of those.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, Settings, Shaped, State, Taped, Told, Trouble};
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
accel_chip_z: {chip}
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
    machine.set_macros(&text).unwrap();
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

/// `TEST_RESONANCES`: the head is shaken any way, and it is said where it rings.
#[test]
fn says_where_it_rings() {
    let wire = format!("canbus_uuid: {UUID}");
    let Some(mut machine) = machine(&wire, PLACES, "") else {
        return;
    };
    let mut rings = |job: &str| {
        let before = machine.macros.says().count;
        assert_eq!(runs(&mut machine, job), [None; 2]);
        let status = machine.controller.status();
        let says = machine.macros.says();
        let new = (says.count - before) as usize;
        let said: Vec<String> = says.lines.iter().rev().take(new).rev().cloned().collect();
        println!("{job}: {said:?}");
        let found = match status.told {
            Told::Rings(_, rings) => rings.map(|[hertz, _]| hertz),
            _ => [0.0; 5],
        };
        (status.ended, said, found)
    };
    let near = |is: f32, wanted: f32| assert!((is / wanted - 1.0).abs() < 0.07, "{is} {wanted}");
    let (ended, said, found) = rings("TEST_RESONANCES AXIS=X\n");
    assert_eq!(ended, Some(Ended::Done));
    assert_eq!(said[0], "Shaken along X it rings most at");
    assert!(said[1].ends_with(" Hz (100%)"), "{said:?}");
    near(found[0], 52.0);
    let job = "TEST_RESONANCES AXIS=1,-1 CHIPS=\"adxl345 head\" POINT=100,100,30 HZ_PER_SEC=1\n";
    let (ended, said, mut found) = rings(job);
    assert_eq!(ended, Some(Ended::Done));
    assert_eq!(said[0], "Shaken along 0.707,-0.707,0.000 it rings most at");
    found[..2].sort_by(f32::total_cmp);
    near(found[0], 37.0);
    near(found[1], 52.0);
    // Z cannot be shaken as hard as that.
    let (ended, ..) = rings("TEST_RESONANCES AXIS=Z\n");
    assert_eq!(ended, Some(Ended::Failed(Trouble::TooFast, 1)));
    let soft = "ACCEL_PER_HZ=3 SWEEPING_ACCEL=20 FREQ_START=45 FREQ_END=80";
    let (ended, _, found) = rings(&format!("TEST_RESONANCES AXIS=Z {soft}\n"));
    assert_eq!(ended, Some(Ended::Done));
    near(found[0], 61.0);
    for wrong in [
        "TEST_RESONANCES",
        "TEST_RESONANCES AXIS=1",
        "TEST_RESONANCES AXIS=0,0",
        "TEST_RESONANCES AXIS=X CHIPS=adxl345",
        "TEST_RESONANCES AXIS=X POINT=1,2",
        "TEST_RESONANCES AXIS=X OUTPUT=samples",
        "TEST_RESONANCES AXIS=X NAME=a/b",
        "SHAPER_CALIBRATE AXIS=1,1",
    ] {
        let (ended, ..) = rings(wrong);
        assert_eq!(ended, Some(Ended::Failed(Trouble::Macro, 1)), "{wrong}");
    }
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
        // Older Klippers do not know the second.
        let Some(path) = built() else { return };
        let knows = std::fs::read_to_string(path.join("klipper-can/out/klipper.dict")).unwrap();
        if chip == "lis2dw" && !knows.contains("config_bmi160") {
            continue;
        }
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

/// `ACCELEROMETER_MEASURE` records every sample while the head goes wherever a job has it go, and the test records its
/// own while it finds out where the head rings.
#[test]
fn what_it_measures_is_recorded() {
    let wire = format!("canbus_uuid: {UUID}");
    let Some(mut machine) = machine(&wire, PLACES, "") else {
        return;
    };
    // Nothing rings, so that it measures how the head itself speeds up.
    let mut stiff = Rings::new([150.0, 150.0]);
    stiff.damping = [0.7; 3];
    machine.rings = Some(stiff);
    let job = "G1 X100 Y100 F6000\nM400\nACCELEROMETER_MEASURE CHIP=head\nG4 P500\nSET_VELOCITY_LIMIT ACCEL=2000\n\
        G1 X200 F12000\nG1 X100\nG4 P200\nACCELEROMETER_MEASURE CHIP=head NAME=there-and_back\n";
    let began = machine.ms;
    machine.start(job);
    assert!(machine.finish(60));
    machine.run(500);
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    let says: Vec<String> = machine.macros.says().lines.iter().cloned().collect();
    let says = says.join("\n");
    assert!(
        says.contains("accelerometer measurements started"),
        "{says}"
    );
    assert!(
        says.contains("Writing raw accelerometer data to adxl345-head-there-and_back.csv"),
        "{says}"
    );
    assert_eq!(
        machine.macros.taped(0).as_deref(),
        Some("adxl345-head-there-and_back")
    );
    let taped: Vec<Taped> = machine
        .taped
        .drain(..)
        .map(|(which, taped)| {
            assert_eq!(which, 0);
            taped
        })
        .collect();
    let (Some(Taped::Begins), Some(Taped::Ends(hertz, from))) = (taped.first(), taped.last())
    else {
        panic!("{:?} {:?}", taped.first(), taped.last());
    };
    assert!((hertz / 3154.0 - 1.0).abs() < 0.01, "{hertz}");
    assert!(*from > u64::from(began) * 1000);
    // The Klipper of 2023 has no room for all that has waited in the chip when it begins, and says so.
    let is_old = std::env::var("OWN_BOARD").is_ok_and(|at| at.contains("v0.12"));
    let samples: Vec<[f32; 3]> = taped[1..taped.len() - 1]
        .iter()
        .enumerate()
        .filter_map(|(i, taped)| match taped {
            Taped::Sample(sample) => Some(sample.map(|part| f32::from(part) * 0.003774 * 9806.65)),
            Taped::Skips(lost) if is_old && i < 32 && *lost <= 20 => None,
            other => panic!("nothing got lost: {other:?}"),
        })
        .collect();
    // There and back takes 1.2 s: 0.1 s to get to 200 mm/s, and as long to stop, for each 100 mm. And it rests.
    let seconds = samples.len() as f32 / hertz;
    assert!((1.6..2.3).contains(&seconds), "{seconds}");
    // How fast that makes it: there at 200 mm/s, and back as fast.
    let mut speed = 0.0;
    let (mut most, mut least) = (0.0f32, 0.0f32);
    for sample in &samples {
        speed += sample[0] / hertz;
        (most, least) = (most.max(speed), least.min(speed));
    }
    println!("{most} {least} {speed}");
    assert!((most - 200.0).abs() < 10.0 && (least + 200.0).abs() < 10.0);
    assert!(speed.abs() < 10.0);

    // A test does so by itself, on both axes, and finds the same as before.
    machine.rings = Some(Rings::new([52.0, 37.0]));
    let found = runs(&mut machine, "SHAPER_CALIBRATE NAME=it\n");
    machine.run(500);
    suits(found[0], 52.0);
    suits(found[1], 37.0);
    let ends = machine
        .taped
        .iter()
        .filter(|(_, taped)| matches!(taped, Taped::Ends(..)));
    assert_eq!(ends.count(), 2);
    // From 15 to 80 Hz, by 2 Hz every second.
    let samples = machine
        .taped
        .iter()
        .filter(|(_, taped)| matches!(taped, Taped::Sample(_)));
    let seconds = samples.count() as f32 / 3154.0;
    assert!((60.0..80.0).contains(&seconds), "{seconds}");
}
