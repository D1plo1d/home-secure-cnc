// SPDX-License-Identifier: AGPL-3.0-or-later

//! The whole machine, on a frame that is not there.

use hs_cnc::{
    BED, Command, Ended, Fault, FilamentSensor, HeatFault, NOZZLE, Outputs, Reason, Refusal, State,
    Trouble,
};
use motion_sim::machine::{Machine, mill_profile, printer_profile};

const ALL: Command = Command::Home([true; 3]);

/// Two layers of a square with a retraction in between, as a slicer writes it.
const SQUARE: &str = "\
; layer_height = 0.2
M140 S60
M104 S210
G28 ; home
G90
M83
M190 S60
M109 S210
G92 E0
;LAYER_CHANGE
G1 Z0.2 F600
G1 X100 Y100 F9000
G1 X140 E1.5 F3600
G1 Y140 E1.5
G1 X100 E1.5
G1 Y100 E1.5
G1 E-0.8 F2400
;LAYER_CHANGE
M106 S255
G1 Z0.4 F600
G1 E0.8 F2400
G1 X140 E1.5 F3600
G1 Y140 E1.5
G1 X100 E1.5
G1 Y100 E1.5
G1 E-0.8 F2400
M107
M104 S0
M140 S0
G1 Z20 F600
G1 X0 Y200 F9000";

fn near(machine: &Machine, wanted: [f64; 3], by: f64) {
    let at = machine.position();
    for i in 0..3 {
        assert!((at[i] - wanted[i]).abs() < by, "{at:?}, not {wanted:?}");
    }
}

fn sound(machine: &Machine) {
    assert_eq!(machine.motors.bad_pulses, 0);
    assert_eq!(machine.controller.steps(), machine.motors.steps());
}

#[test]
fn homes_to_the_same_place_wherever_it_was() {
    for start in [[80.0, 30.0, 12.0], [-2.5, 249.0, 0.3], [249.0, -3.5, 90.0]] {
        let mut machine = Machine::new(printer_profile(), start);
        assert_eq!(
            machine
                .controller
                .command(Command::Jog([1.0, 0.0, 0.0], 10.0)),
            Err(Refusal::NotHomed)
        );
        machine.controller.command(ALL).unwrap();
        assert!(machine.finish(120));
        let status = machine.controller.status();
        assert_eq!(status.homed, [true; 3], "{status:?}");
        // What it believes is what is so, to a few hundredths.
        near(&machine, status.position.map(f64::from), 0.04);
        machine
            .controller
            .command(Command::Jog([-20.0, 10.0, 5.0], 100.0))
            .unwrap();
        assert!(machine.finish(20));
        near(&machine, [105.0, 135.0, 5.0], 0.04);
        assert_eq!(
            machine
                .controller
                .command(Command::Jog([200.0, 0.0, 0.0], 10.0)),
            Err(Refusal::OutOfBounds)
        );
        sound(&machine);
    }
}

#[test]
fn a_switch_that_never_closes_stops_everything() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.switches = false;
    machine.controller.command(ALL).unwrap();
    assert!(machine.until(60, |m| m.controller.status().state
        == State::Stopped(Fault::Switch(0))));
    assert_eq!(machine.controller.command(ALL), Err(Refusal::Busy));
    machine.controller.command(Command::Clear).unwrap();
    assert_eq!(machine.controller.status().homed, [false; 3]);
}

#[test]
fn prints_a_sliced_file() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    // It waits for the heat before it lays anything down.
    assert!(machine.until(200, |m| m.controller.status().used > 0.1));
    assert!(machine.blocks[NOZZLE].now > 206.0 && machine.blocks[BED].now > 57.0);
    assert!(machine.until(60, |m| m.outputs.fan == 1.0));
    // The fan comes on with the second layer, not when its line is read.
    assert!(machine.position()[2] > 0.15, "{:?}", machine.position());
    assert_eq!(machine.controller.status().layer, 2);
    assert!(machine.finish(60));
    let status = machine.controller.status();
    assert_eq!(status.ended, Some(Ended::Done));
    assert_eq!(status.heat_target, [0.0; 2]);
    assert!((status.used - 11.2).abs() < 0.01, "{}", status.used);
    near(&machine, [0.0, 200.0, 20.0], 0.04);
    sound(&machine);
}

/// Where the head is each time a new layer has begun, for the pictures of a time lapse.
fn at_each_layer(job: &str) -> Vec<[f64; 4]> {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(job);
    let mut places = Vec::new();
    for n in 1.. {
        let new = |m: &Machine| m.controller.status().laying >= n;
        machine.until(300, |m| {
            new(m)
                || m.controller.status().ended.is_some()
                    && m.controller.status().state == State::Idle
        });
        if !new(&machine) {
            break;
        }
        assert_eq!(machine.controller.status().laying, n);
        places.push(machine.position());
    }
    places
}

/// Twelve layers of a square that begins in a corner and ends anywhere. `new`: how the job
/// goes from one to the next.
fn tower(new: impl Fn(u32, f32) -> String) -> String {
    let mut job =
        String::from("M104 S210\nG28\nG90\nM83\nM109 S210\nG1 Z0.2 F600\nG1 X100 Y100 F9000\n");
    for layer in 0..12 {
        job += &new(layer, 0.2 * (layer + 1) as f32);
        job += "G1 X110 E0.4 F3600\nG1 Y110 E0.4\nG1 X100 E0.4\nG1 Y100 E0.4\n";
        let end = 101 + (layer * 5) % 9;
        job += &format!(
            "G0 X{end} Y{end}\nG1 X{} Y105 E0.2 F3600\n",
            111 - layer % 3 * 4
        );
    }
    job + "G1 E-1 F2400\nM104 S0\nG1 Z30 F600\n"
}

#[test]
fn a_layer_has_begun_once_z_is_up_and_the_head_is_where_it_starts() {
    // Cura goes there first, and says so before Z goes up. PrusaSlicer says so first, goes
    // up, and then there. Others say nothing.
    let cura = tower(|n, z| format!("G0 X100 Y100 F9000\n;LAYER:{n}\nG0 Z{z:.2} F600\n"));
    let prusa = tower(|_, z| {
        format!(
            "G1 E-0.8 F2400\n;LAYER_CHANGE\nG1 Z{z:.2} F600\nG1 X100 Y100 F9000\nG1 E0.8 F2400\n"
        )
    });
    let hops = tower(|_, z| {
        format!(
            "G1 E-0.8 F2400\nG1 Z{:.2} F600\nG1 X100 Y100 F9000\nG1 Z{z:.2} F600\nG1 E0.8 F2400\n",
            z + 0.4
        )
    });
    for (name, job) in [("cura", cura), ("prusa", prusa), ("hops", hops)] {
        let places = at_each_layer(&job);
        assert_eq!(places.len(), 12, "{name}");
        for (n, [x, y, z, _]) in places.iter().enumerate() {
            let up = 0.2 * (n + 1) as f64;
            // The motors are some 20 ms behind what is planned: the end of the way up. On the
            // way to the first layer they are quick.
            let near = if n == 0 { 4.0 } else { 1.0 };
            assert!(
                (x - 100.0).abs() < near && (y - 100.0).abs() < near && (z - up).abs() < 0.21,
                "{name}, layer {n}: {x} {y} {z}"
            );
        }
    }
}

#[test]
fn pauses_out_of_the_way_and_comes_back() {
    let mut whole = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    whole.start(SQUARE);
    assert!(whole.finish(300));

    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    assert!(machine.until(300, |m| m.controller.status().used > 2.0));
    machine.controller.command(Command::Pause).unwrap();
    assert!(machine.until(5, |m| {
        m.controller.status().state == State::Waiting(Reason::Asked)
    }));
    let at = machine.position();
    assert!(at[2] > 10.0, "lifted: {at:?}");
    machine.run(2_000);
    assert_eq!(machine.position(), at, "stays put");
    // Pushing filament through while it waits leaves the print as it was.
    machine
        .controller
        .command(Command::Extrude(5.0, 5.0))
        .unwrap();
    machine.run(3_000);
    machine.watch();
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.until(20, |m| m.controller.status().state == State::Running));
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    let (a, b) = (machine.position(), whole.position());
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < 0.03);
    }
    assert!((a[3] - b[3] - 5.0).abs() < 0.02, "{} {}", a[3], b[3]);
    sound(&machine);
}

#[test]
fn a_long_pause_lets_the_nozzle_cool_and_heats_it_again() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    assert!(machine.until(300, |m| m.controller.status().used > 2.0));
    machine.no_filament = true;
    assert!(machine.until(5, |m| {
        m.controller.status().state == State::Waiting(Reason::RanOut)
    }));
    machine.no_filament = false;
    machine.run(15 * 60_000);
    assert!(machine.blocks[NOZZLE].now < 60.0);
    assert_eq!(machine.controller.status().heat_target, [0.0; 2]);
    machine.controller.command(Command::Resume).unwrap();
    machine.run(10_000);
    assert!(machine.controller.status().heating);
    assert!(machine.finish(300));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    sound(&machine);
}

/// How much filament comes out while the head is close to the square and its job waits.
fn dripped(path: &[[f64; 4]]) -> f64 {
    path.windows(2)
        .filter(|two| {
            let at = two[1];
            (90.0..150.0).contains(&at[0]) && (90.0..150.0).contains(&at[1]) && at[2] < 5.0
        })
        .map(|two| (two[1][3] - two[0][3]).max(0.0))
        .sum()
}

#[test]
fn a_new_roll_leaves_no_mark_on_the_print() {
    let mut whole = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    whole.start(SQUARE);
    assert!(whole.finish(300));

    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    // In the middle of a line.
    assert!(machine.until(300, |m| m.controller.status().used > 2.2));
    assert_eq!(machine.controller.status().filament, Some(true));
    machine.no_filament = true;
    machine.watch();
    assert!(machine.until(10, |m| {
        m.controller.status().state == State::Waiting(Reason::RanOut)
    }));
    assert_eq!(machine.controller.status().filament, Some(false));
    // It went on to the end of the layer, where the job pulls the filament back anyway,
    // and waits in the corner at the front that is furthest from the print.
    let used = machine.controller.status().used;
    assert!((used - 5.2).abs() < 0.01, "{used}");
    near(&machine, [249.0, 1.0, 10.4], 0.2);
    // The old one comes out, and the new one comes through until it is clean.
    for (by, speed) in [(8.0, 3.0), (-100.0, 40.0), (150.0, 25.0)] {
        machine
            .controller
            .command(Command::Extrude(by, speed))
            .unwrap();
    }
    machine.controller.command(Command::PullBack).unwrap();
    machine.no_filament = false;
    machine.run(20_000);
    let laid = dripped(machine.path.as_ref().unwrap());
    assert!((laid - 3.8).abs() < 0.05, "the rest of the layer: {laid}");
    machine.watch();
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.until(20, |m| m.controller.status().state == State::Running));
    let laid = dripped(machine.path.as_ref().unwrap());
    assert!(laid < 0.01, "nothing until the job goes on: {laid}");
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    let more = machine.position()[3] - whole.position()[3];
    assert!((more - 58.0).abs() < 0.02, "{more}");
    sound(&machine);
}

#[test]
fn a_wheel_notices_filament_that_does_not_move() {
    let mut profile = printer_profile();
    profile.sensor = FilamentSensor::Wheel(7.0);
    // Back and forth, with the filament pulled back in between as slicers do.
    let mut job = String::from("M109 S210\nG28\nM83\nG1 Z0.3 F600\nG1 X20 Y100 F9000\n");
    for i in 0..10 {
        job += &format!(
            "G1 X{} E8 F3000\nG1 E-2 F2400\nG1 Y{} F9000\nG1 E2 F2400\n",
            if i % 2 == 0 { 200 } else { 20 },
            100 + i
        );
    }
    let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
    machine.start(&job);
    assert!(machine.until(300, |m| m.controller.status().used > 30.0));
    let status = machine.controller.status();
    assert_eq!(status.state, State::Running);
    assert_eq!(status.filament, None);
    assert!(status.wheel.unwrap() > 9, "{status:?}");
    // It hangs on its roll.
    machine.no_filament = true;
    let before = status.used;
    assert!(machine.until(20, |m| {
        m.controller.status().state == State::Waiting(Reason::Stuck)
    }));
    let used = machine.controller.status().used - before;
    assert!(used < 7.5, "{used}");
    // It is let go again, and is watched as before.
    machine.no_filament = false;
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.until(300, |m| m.controller.status().used > 60.0));
    machine.no_filament = true;
    assert!(machine.until(20, |m| {
        m.controller.status().state == State::Waiting(Reason::Stuck)
    }));
    // The wheel is broken.
    machine.controller.command(Command::NotWatched).unwrap();
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(120));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    sound(&machine);
}

#[test]
fn stops_in_the_middle_of_a_line_if_there_is_no_better_place() {
    let line = "M109 S210\nG28\nM83\nG1 Z0.3 F600\nG1 X20 Y100 F9000\nG1 X200 E60 F1200\n\
        G1 E-3 F2400\nG1 X20 Y20 F9000\n";
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(line);
    assert!(machine.until(300, |m| m.controller.status().used > 5.0));
    machine.no_filament = true;
    assert!(machine.until(20, |m| {
        m.controller.status().state == State::Waiting(Reason::RanOut)
    }));
    // The switch has seen the end, so what is behind it is all there is.
    let status = machine.controller.status();
    assert!((12.0..20.0).contains(&status.used), "{}", status.used);
    // A switch that is broken does not have to hold up the print.
    machine.controller.command(Command::NotWatched).unwrap();
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    let status = machine.controller.status();
    assert!((status.used - 57.0).abs() < 0.05, "{}", status.used);
    sound(&machine);
}

#[test]
fn goes_across_nothing_that_is_higher() {
    // One thing after the other: the first is 30 mm high.
    let two = "M109 S210\nG28\nM83\nG1 Z30 F600\nG1 X20 Y20 F9000\nG1 X40 E1 F1200\n\
        G1 X200 Y200 F9000\nG1 Z0.3 F600\nG1 X100 E40 F600\n";
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(two);
    assert!(machine.until(300, |m| m.controller.status().used > 5.0));
    machine.controller.command(Command::Pause).unwrap();
    assert!(machine.until(10, |m| {
        m.controller.status().state == State::Waiting(Reason::Asked)
    }));
    let at = machine.position();
    assert!(at[0] > 150.0 && at[1] > 199.0 && at[2] > 10.0, "{at:?}");
}

#[test]
fn heats_with_klippers_commands() {
    let run = |job: &str| {
        let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
        machine.start(job);
        assert!(machine.finish(600));
        machine
    };
    // The job is over only once it has waited for both.
    let machine = run("SET_HEATER_TEMPERATURE HEATER=extruder TARGET=200\n\
         SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET=60 ; the bed\n\
         TEMPERATURE_WAIT SENSOR=heater_bed MINIMUM=58\n\
         TEMPERATURE_WAIT SENSOR=\"extruder\" MINIMUM=195 MAXIMUM=205\n");
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    assert!(machine.blocks[NOZZLE].now > 190.0 && machine.blocks[BED].now > 55.0);
    let machine = run("M104 S200\nG4 S5\nTURN_OFF_HEATERS\nG4 S60\n");
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    assert!(machine.blocks[NOZZLE].now < 45.0);
    for (job, trouble) in [
        (
            "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=400",
            Trouble::TooHot,
        ),
        (
            "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=40",
            Trouble::CannotDo,
        ),
        (
            "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=hot",
            Trouble::Unreadable,
        ),
        ("TEMPERATURE_WAIT SENSOR=extruder", Trouble::Unreadable),
    ] {
        let ended = run(job).controller.status().ended;
        assert_eq!(ended, Some(Ended::Failed(trouble, 1)), "{job}");
    }
}

#[test]
fn idle_heaters_go_off_after_ten_minutes() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine
        .controller
        .command(Command::Heat(NOZZLE, 200.0))
        .unwrap();
    machine.run(599_000);
    assert_eq!(machine.controller.status().heat_target[NOZZLE], 200.0);
    machine.run(2_000);
    assert_eq!(machine.controller.status().heat_target[NOZZLE], 0.0);
    assert_eq!(machine.outputs.heat, [0.0; 2]);
}

#[test]
fn cancelling_leaves_everything_off() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    assert!(machine.until(300, |m| m.controller.status().used > 2.0));
    machine.controller.command(Command::Cancel).unwrap();
    assert!(machine.finish(20));
    let status = machine.controller.status();
    assert_eq!(status.ended, Some(Ended::Cancelled));
    assert!(machine.position()[2] > 10.0);
    machine.run(200);
    // The nozzle's own fan goes on until it has cooled down.
    let off = Outputs {
        nozzle_fan: 1.0,
        ..Outputs::default()
    };
    assert_eq!(machine.outputs, off);
    // And it is ready for another.
    machine.start(SQUARE);
    assert!(machine.finish(300));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    sound(&machine);
}

#[test]
fn a_loose_sensor_turns_everything_off() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start(SQUARE);
    assert!(machine.until(300, |m| m.controller.status().used > 2.0));
    machine.sensor = false;
    // One bad reading is noise, four are a fault.
    machine.run(400);
    assert_eq!(machine.controller.status().state, State::Running);
    machine.run(1_100);
    let status = machine.controller.status();
    assert_eq!(
        status.state,
        State::Stopped(Fault::Heat(NOZZLE, HeatFault::Sensor))
    );
    assert_eq!(status.ended, Some(Ended::Cancelled));
    assert_eq!(machine.outputs.heat, [0.0; 2]);
    let at = machine.position();
    machine.run(1_000);
    assert_eq!(machine.position(), at);
}

#[test]
fn a_bad_job_says_what_is_wrong_and_where() {
    let warm = "G28\nM109 S200\nM83\n";
    for (job, trouble, line) in [
        ("G1 X10 F3000".into(), Trouble::NotHomed, 1),
        ("G28\nG1 X10 E1 F3000".into(), Trouble::Cold, 2),
        (format!("{warm}G1 X400 E1"), Trouble::OutOfBounds, 4),
        ("M104 S900".into(), Trouble::TooHot, 1),
        ("G28\nG1 X1.2.3".into(), Trouble::Unreadable, 2),
        ("M3 S1000".into(), Trouble::CannotDo, 1),
        ("G28\nG2 X10 Y10 I500 J3".into(), Trouble::CannotDo, 2),
    ] {
        let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
        machine.start(&job);
        assert!(machine.finish(200), "{job}");
        assert_eq!(
            machine.controller.status().ended,
            Some(Ended::Failed(trouble, line)),
            "{job}"
        );
        assert_eq!(machine.controller.status().heat_target, [0.0; 2]);
    }
    // Other firmwares' commands and odd comments are no reason to stop.
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    let long = "x".repeat(5_000);
    machine.start(&format!(
        "SET_PRESSURE_ADVANCE ADVANCE=0.04\nM486 S1\nM117 50% done!\n; {long}\n\nG28 X\n"
    ));
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
}

#[test]
fn mills_a_pocket_with_two_tools() {
    let mut machine = Machine::new(mill_profile(), [120.0, 60.0, -20.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(120));
    near(&machine, [2.0, 1.0, -3.0], 0.04);

    // Over the work; its top is 50 mm down, with a 10 mm plate on it.
    machine
        .controller
        .command(Command::Jog([98.0, 49.0, -20.0], 50.0))
        .unwrap();
    assert!(machine.finish(20));
    machine
        .controller
        .command(Command::Zero([true, true, false]))
        .unwrap();
    machine.plate = -40.0;
    machine.controller.command(Command::TouchOff(10.0)).unwrap();
    assert!(machine.until(60, |m| m.controller.status().zero[2] != 0.0));
    machine.run(2_000);
    let zero = machine.controller.status().zero;
    assert!((zero[2] + 50.0).abs() < 0.03, "{zero:?}");

    let job = "G21 G90\nT1 M6\nM3 S18000\nG0 Z5\nG0 X10 Y0\nG1 Z-1 F300\n\
               G2 X10 Y0 I-10 J0 F1200\nG3 X-10 Y0 R10\nG0 Z5\nM5\nT2 M6\nM3 S9000\nG0 X0 Y0\n\
               G1 Z-2 F100\nG0 Z5\nM30\n";
    machine.start(job);
    let waiting =
        |tool| move |m: &Machine| m.controller.status().state == State::Waiting(Reason::Tool(tool));
    assert!(machine.until(60, waiting(1)));
    machine.controller.command(Command::Resume).unwrap();
    machine.watch();
    assert!(machine.until(60, waiting(2)));
    assert_eq!(machine.controller.status().spindle, 0.0);
    // The circle is round and at the right place.
    let cut: Vec<_> = machine
        .path
        .as_ref()
        .unwrap()
        .iter()
        .filter(|p| p[2] < -50.9)
        .collect();
    assert!(cut.len() > 3_000);
    for p in &cut {
        let radius = (p[0] - 100.0).hypot(p[1] - 50.0);
        assert!((radius - 10.0).abs() < 0.05, "{radius}");
    }
    // Between tools the machine can be moved by hand.
    machine
        .controller
        .command(Command::Jog([0.0, 0.0, 10.0], 10.0))
        .unwrap();
    machine.run(2_000);
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    near(&machine, [100.0, 50.0, -45.0], 0.05);
    sound(&machine);
}

/// Where the nozzle is after a job, and how much filament it took.
fn after(machine: &mut Machine, job: &str) -> [f64; 4] {
    machine.start(job);
    assert!(machine.finish(300));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    sound(machine);
    machine.position()
}

#[test]
fn what_is_from_here_and_what_is_not_is_as_with_klipper() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    after(&mut machine, "G28\nG1 Z10 X50 Y50 F6000\nM109 S210\n");
    let before = machine.position()[3];
    // `G90` says nothing about filament, and after `G91` all of it is from here.
    let at = after(
        &mut machine,
        "M83\nG1 X60 E1 F3000\nG91\nG1 Z2 F600\nG1 X5 E1\nG90\nG1 X70 E1\nM82\nG92 E5\nG1 X80 E6\n\
         M221 S50\nG1 X90 E8\nG91\nG1 X1 E2\n",
    );
    let wanted = [91.0, 50.0, 12.0, before + 3.0 + 1.0 + 1.0 + 1.0];
    for i in 0..4 {
        assert!((at[i] - wanted[i]).abs() < 0.02, "{at:?}, not {wanted:?}");
    }
}

#[test]
fn a_job_says_how_hard_the_moves_after_it_accelerate() {
    let took = |said: &str| {
        let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
        after(&mut machine, "G28\nG1 Z10 X50 Y50 F6000\n");
        let before = machine.ms;
        after(&mut machine, &format!("{said}\nG1 X100 F12000\n"));
        let limited = machine.ms - before;
        // It was for that job alone.
        after(&mut machine, "G1 X50 F12000\n");
        (limited, machine.ms - before - limited)
    };
    let (usual, _) = took("");
    for said in [
        "M204 S1000",
        "M204 P1000 T4000",
        "SET_VELOCITY_LIMIT ACCEL=1000 VELOCITY=500",
    ] {
        let (slow, next) = took(said);
        // It gets to 200 mm/s at 10,000 mm/s². At 1000 only to 158, so that half of the way
        // is left to go at an even speed: 270 and 474 ms.
        assert!(
            (195..215).contains(&(slow - usual)),
            "{said}: {slow} {usual}"
        );
        assert!(next.abs_diff(usual) < 5, "{said}: {next} {usual}");
    }
    // More than the machine can do is not to be had.
    assert!(took("M204 S50000").0.abs_diff(usual) < 5);
}

#[test]
fn motors_keep_their_place_from_one_job_to_the_next() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    after(&mut machine, "G28\nG1 Z10.0011 X50.0051 Y50.0049 F6000\n");
    let (stood, steps) = (machine.controller.stands(), machine.controller.steps());
    for _ in 0..50 {
        after(&mut machine, "G1 Z10.0011 X50.0051 Y50.0049 F6000\n");
    }
    assert_eq!(machine.controller.steps(), steps);
    for (now, stood) in machine.controller.stands().into_iter().zip(stood) {
        assert!((now - stood).abs() < 1e-4, "{now} {stood}");
    }
}

/// Where a job on a machine that is warm and has homed leaves the head.
fn klippers(job: &str) -> (Machine, [f64; 4]) {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    after(
        &mut machine,
        "G28\nG1 Z10 X50 Y50 F6000\nM109 S210\nM83\nG1 E10 F300",
    );
    let before = machine.position()[3];
    let mut at = after(&mut machine, job);
    at[3] -= before;
    (machine, at)
}

#[test]
fn a_job_can_go_back_to_how_things_were() {
    let states = "\
M83
G1 X60 E1 F3000
SAVE_GCODE_STATE NAME=\"before that\"
G91
G92 X0 E7
M220 S50
SET_GCODE_OFFSET Z=0.2 MOVE=1 MOVE_SPEED=5
G1 X5 Y5 E1
save_gcode_state name=x
RESTORE_GCODE_STATE NAME=\"before that\" MOVE=1
G1 Y60 E1
";
    // After it X is as before, and so is Z, as places are from zero again.
    for (job, wanted) in [
        (states, [60.0, 60.0, 10.0, 3.0]),
        // By name, and to what was said there.
        (
            &format!("{states}RESTORE_GCODE_STATE NAME=x\nG1 X5"),
            [65.0, 60.0, 10.0, 3.0],
        ),
    ] {
        let (_, at) = klippers(job);
        for i in 0..4 {
            assert!((at[i] - wanted[i]).abs() < 0.02, "{at:?}, not {wanted:?}");
        }
    }
    // One that nobody has saved.
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start("G28\nSAVE_GCODE_STATE NAME=x\nRESTORE_GCODE_STATE NAME=X");
    assert!(machine.finish(100));
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Failed(Trouble::CannotDo, 3)));
}

#[test]
fn an_offset_outlasts_homing_but_not_the_job() {
    let (mut machine, at) = klippers(
        "SET_GCODE_OFFSET Z=0.5 X=3\nG92 X0\nSET_GCODE_OFFSET Z_ADJUST=-0.2\nG28\nG1 X20 Y50 Z10 F6000",
    );
    for (at, wanted) in at.into_iter().zip([23.0, 50.0, 10.3]) {
        assert!((at - wanted).abs() < 0.02, "{at}, not {wanted}");
    }
    assert_eq!(machine.controller.status().zero, [0.0; 3]);
    let at = after(&mut machine, "G1 X20 Y50 Z10 F6000");
    assert!((at[0] - 20.0).abs() < 0.02 && (at[2] - 10.0).abs() < 0.02);
    // Nor does what `G92` says.
    after(&mut machine, "G92 X0 Z100\nG92");
    assert_eq!(machine.controller.status().zero, [0.0; 3]);
}

#[test]
fn the_machine_pulls_filament_back_by_itself() {
    let mut profile = printer_profile();
    let pulled = |profile| {
        let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
        after(&mut machine, "G28\nM109 S210\nM83\nG1 E10 F300");
        let before = machine.position()[3];
        let mut on = |job| after(&mut machine, job)[3] - before;
        // Once is enough, and a job does not know what the last one did.
        [
            on("G10\nG10"),
            on("G11"),
            on("G10\nG11\nG11\nG92 E5\nM82\nG1 E6"),
        ]
    };
    // As with Klipper, only if it is set up to.
    assert!(pulled(profile)[0].abs() < 0.01);
    profile.retraction = Some(hs_cnc::Retraction {
        length: 1.5,
        speed: 30.0,
        extra: 0.25,
        back_speed: 20.0,
    });
    let all = pulled(profile);
    for (is, wanted) in all.into_iter().zip([-1.5, -1.5, -0.25]) {
        assert!((is - wanted).abs() < 0.01, "{all:?}");
    }
}

#[test]
fn a_job_can_say_how_far_filament_goes_in_a_turn() {
    let mut profile = printer_profile();
    let steps = profile.engine.machine.steppers[3].steps_per_mm;
    profile.filament_turn = 30.0 * steps;
    let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
    after(&mut machine, "G28\nM109 S210\nM83\nG1 E10 F300");
    let mut took = |job: &str| {
        // Of the motor itself, which may turn the other way round than usual.
        let before = machine.motors.steps()[3];
        machine.start(job);
        assert!(machine.finish(60));
        assert_eq!(machine.motors.bad_pulses, 0);
        (machine.motors.steps()[3] - before) as f32 / steps
    };
    let set = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE";
    let twice = took(&format!("{set}=15\nM83\nG1 E10 F300"));
    assert!((twice - 20.0).abs() < 0.02, "{twice}");
    let back = took(&format!("{set}=-60\nM83\nG1 E10 F300\n{set}=30\nG1 E1"));
    assert!((back + 4.0).abs() < 0.02, "{back}");
    // For one job.
    let usual = took("M83\nG1 E10 F300");
    assert!((usual - 10.0).abs() < 0.02, "{usual}");
}

#[test]
fn a_job_can_shape_in_another_way() {
    let mut profile = printer_profile();
    let took = |profile, said: &str| {
        let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
        after(&mut machine, "G28\nG1 X50 Y50 Z10 F6000");
        let before = machine.ms;
        after(&mut machine, &format!("{said}\nG1 X60 F6000"));
        let here = machine.ms - before;
        after(&mut machine, "G1 X50 F6000");
        (here, machine.ms - before - here)
    };
    // The longer a shaper takes, the later everything is at rest.
    let slow = "SET_INPUT_SHAPER SHAPER_FREQ_X=20 SHAPER_TYPE=ZVD";
    let (usual, _) = took(profile, "");
    // Not on a machine that has none.
    assert_eq!(took(profile, slow).0, usual);
    profile.shaping = Some([hs_cnc::Shaping::NONE; 3]);
    let (none, _) = took(profile, "");
    let (longer, next) = took(profile, slow);
    assert!(longer > none + 40, "{longer} {none}");
    assert!(next < none + 10, "{next} {none}");
    for wrong in [
        "SHAPER_TYPE=none",
        "SHAPER_FREQ_Y=3",
        "SHAPER_FREQ_X=x",
        "SHAPER_FREQ_X=50 SHAPER_TYPE_X=ei DAMPING_RATIO_X=0.45",
    ] {
        let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
        machine.start(&format!("SET_INPUT_SHAPER {wrong}"));
        assert!(machine.finish(10));
        let ended = machine.controller.status().ended;
        assert!(matches!(ended, Some(Ended::Failed(..))), "{wrong}");
    }
}

#[test]
fn a_file_can_end_the_job_or_stop_everything() {
    let run = |job: &str| {
        let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
        machine.start(job);
        assert!(machine.until(60, |m| !m.controller.status().job));
        machine.controller.status()
    };
    let status = run("G28\nG1 X50 F6000\nCANCEL_PRINT\nG1 X100");
    assert_eq!(status.ended, Some(Ended::Cancelled));
    let status = run("G28\nM112");
    assert_eq!(status.state, State::Stopped(Fault::Pressed));
    // What Klipper does not know it passes over, whatever is behind it.
    let status = run(
        "M486 AStart of part 1\nEXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[[0,0],[1,1]]\n\
         M118 half/way: 50%\nM1002 gcode_claim_action : 0\nT0\nPRINT_START BED=60 TOOL=\"PLA",
    );
    assert_eq!(status.ended, Some(Ended::Done));
    // But what it does know has to make sense.
    let status = run("SET_VELOCITY_LIMIT ACCEL=\"1000");
    assert_eq!(status.ended, Some(Ended::Failed(Trouble::Unreadable, 1)));
}

#[test]
fn a_job_can_let_go_of_the_motors() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.start("G28\nG1 X100 Y100 F6000\nM84\nG4 P3000\n");
    assert!(machine.until(100, |m| m.controller.status().homed == [true; 3]));
    assert!(machine.until(100, |m| !m.controller.status().holds));
    let status = machine.controller.status();
    assert!(status.job && status.homed == [false; 3], "{status:?}");
    assert!(machine.finish(100));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));

    // Nobody knows where the head is then.
    machine.start("G28\nM18\nG1 X50\n");
    assert!(machine.finish(100));
    let failed = Some(Ended::Failed(Trouble::NotHomed, 3));
    assert_eq!(machine.controller.status().ended, failed);
    machine.start("G28\nM84\nG28\nG1 X50 F6000\n");
    assert!(machine.finish(200));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    assert!(machine.controller.status().holds);
    sound(&machine);
}

#[test]
fn the_motors_do_not_hold_for_ever() {
    let mut profile = printer_profile();
    profile.idle = 30.0;
    let mut machine = Machine::new(profile, [80.0, 30.0, 12.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(120));
    machine.run(28_000);
    assert!(machine.controller.status().holds);
    machine.run(4_000);
    let status = machine.controller.status();
    assert!(!status.holds && status.homed == [false; 3], "{status:?}");
    // A job goes on however long it takes, and one that waits holds the head where it is.
    machine.start("G28\nG4 P60000\nM0\n");
    assert!(machine.until(100, |m| m.controller.status().state
        == State::Waiting(Reason::Program)));
    machine.run(60_000);
    let status = machine.controller.status();
    assert!(status.holds && status.homed == [true; 3], "{status:?}");
}

#[test]
fn the_fan_starts_with_a_kick_and_when_the_head_is_there() {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    // Many more changes than there is room for, each a millimetre after the last.
    let mut job = "G28\nG1 X10 Y10 F6000\nG1 F600\n".to_string();
    for i in 0..60 {
        job += &format!("M106 S{}\nG1 X{}\n", 60 + i, 11 + i);
    }
    machine.start(&job);
    assert!(machine.until(100, |m| m.outputs.fan > 0.0));
    assert_eq!(machine.outputs.fan, 1.0);
    machine.run(200);
    let mut seen = 0;
    while machine.controller.status().job {
        machine.run(20);
        let fan = f64::from(machine.outputs.fan);
        if fan > 0.0 {
            let meant = machine.position()[0] - 10.0 + 60.0;
            assert!((fan * 255.0 - meant).abs() < 3.0, "{fan} at {meant}");
            seen += 1;
        }
    }
    assert!(seen > 250, "{seen}");
}
