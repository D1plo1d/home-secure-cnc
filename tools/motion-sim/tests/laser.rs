// SPDX-License-Identifier: AGPL-3.0-or-later

//! A laser cutter that is not there: what its pins make of a job, and that they make nothing
//! where there should be nothing.

use hs_cnc::{Command, Ended, Kind, Reason, Refusal, Settings, Source, State, Tools, Trouble, Why};
use motion_sim::machine::{Burn, LASER, Machine, laser_profile, mill_profile};

const ALL: Command = Command::Home([true; 3]);

/// One that has homed, and has its zero 50 mm from the corner.
fn laser() -> Machine {
    let mut machine = Machine::new(laser_profile(), [120.0, 60.0, 0.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(60));
    let [x, y, ..] = machine.position();
    let by = [50.0 - x as f32, 50.0 - y as f32, 0.0];
    machine.controller.command(Command::Jog(by, 100.0)).unwrap();
    assert!(machine.finish(20));
    let zero = Command::Zero([true, true, false]);
    machine.controller.command(zero).unwrap();
    machine.watch();
    machine
}

fn cut(job: &str) -> Machine {
    let mut machine = laser();
    machine.start(job);
    assert!(machine.finish(120), "{job}");
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Done), "{job}");
    sound(&machine);
    machine
}

/// Its motors did what they were told, and none of its light was held back.
fn sound(machine: &Machine) {
    assert_eq!(machine.motors.bad_pulses, 0);
    assert_eq!(machine.kept_in, 0);
    assert!(!machine.controller.may_light());
}

fn burns(machine: &Machine) -> &[Burn] {
    machine.burns.as_deref().unwrap()
}

/// How much light each of `count` equal pieces of a line along X got, from `from` to `to` in
/// the job, in seconds at full power for a millimetre.
fn along(machine: &Machine, from: f64, to: f64, count: usize) -> Vec<f64> {
    let piece = (to - from) / count as f64;
    let mut got = vec![0.0; count];
    for burn in burns(machine) {
        let place = (burn.at[0] - 50.0 - from) / piece;
        if place >= 0.0 && place < count as f64 {
            got[place as usize] += burn.light * 1e-4 / piece;
        }
    }
    got
}

fn near(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by * b.abs()
}

#[test]
fn every_millimetre_gets_the_same() {
    // 60% at 50 mm/s. The head takes half a millimetre to get there, and does at both ends.
    let machine = cut("G21 G90\nM4 S600\nG0 X10 Y0\nG1 X60 F3000\nM5\nG0 X100\nM2\n");
    let got = along(&machine, 10.0, 60.0, 50);
    for (i, got) in got.iter().enumerate() {
        assert!(near(*got, 0.6 / 50.0, 0.04), "at {i}: {got}");
    }
    // Nothing on the way there or back, but for what input shaping rounds off.
    let all: f64 = burns(&machine).iter().map(|b| b.light * 1e-4).sum();
    assert!(near(all, 0.6 / 50.0 * 50.0, 0.01), "{all}");
    for burn in burns(&machine).iter().filter(|burn| burn.light > 0.0) {
        let [x, y] = burn.at;
        assert!((59.9..=110.1).contains(&x) && near(y, 50.0, 0.001));
    }
}

#[test]
fn the_same_power_with_m3() {
    let machine = cut("M3 S500\nG0 X10 Y0\nG1 X60 F3000\nM5\nM2\n");
    let lit: Vec<f64> = burns(&machine)
        .iter()
        .map(|b| b.light)
        .filter(|light| *light > 0.0)
        .collect();
    // But for the first and the last sample, which may be only part of one.
    for light in &lit[1..lit.len() - 1] {
        assert!((light - 0.5).abs() < 0.011, "{light}");
    }
    // So the end, where the head is slower, gets more.
    let got = along(&machine, 10.0, 60.0, 100);
    assert!(got[99] > 1.5 * got[50], "{got:?}");
}

#[test]
fn there_is_none_without_a_word_for_it() {
    for job in [
        "G1 X50 F3000\n",
        "S1000\nG1 X50 F3000\n",
        "M4\nG1 X50 F3000\n",
        "M4 S1000\nG0 X50\n",
        "M4 S1000\nM5\nG1 X50 F3000\n",
        "M4 S1000\nG1 X50 F3000 S0\n",
        "M4 S1000\nG4 P2\n",
        // A fan's number is not the laser's.
        "M4\nM106 S255\nG1 X50 F3000\n",
    ] {
        let machine = cut(job);
        assert!(burns(&machine).iter().all(|b| b.light == 0.0), "{job}");
    }
}

#[test]
fn there_is_never_more_than_the_most() {
    let machine = cut("M3 S5000\nG1 X50 F1200\nM2\n");
    let most = burns(&machine).iter().map(|b| b.light).fold(0.0, f64::max);
    assert!((most - 0.8).abs() < 0.011, "{most}");
}

#[test]
fn a_picture_is_where_it_should_be() {
    // Every other 0.2 mm, to and fro at 200 mm/s, as an engraved picture has it.
    let mut job = String::from("G91\nM4\nG0 X20\nF12000\n");
    for line in 0..4 {
        let way = if line % 2 == 0 { "" } else { "-" };
        job += &format!("G1 X{way}10 S0\n");
        for _ in 0..50 {
            job += &format!("G1 X{way}0.2 S800\nG1 X{way}0.2 S0\n");
        }
        job += &format!("G1 X{way}10 S0\nG1 Y0.1 S0\n");
    }
    let machine = cut(&job);
    let mut lines = [[0.0; 4]; 4];
    for burn in burns(&machine).iter().filter(|b| b.light > 0.0) {
        let line = ((burn.at[1] - 50.0) / 0.1).round() as usize;
        // Where in a pair of 0.4 mm. On the way back the lit half is the other one.
        let along = (burn.at[0] - 80.0) / 0.4 + if line.is_multiple_of(2) { 0.0 } else { 0.5 };
        lines[line][((along.rem_euclid(1.0)) * 4.0) as usize] += burn.light;
    }
    for line in lines {
        let lit = line[0] + line[1];
        let dark = line[2] + line[3];
        assert!(lit > 0.0 && dark < 0.06 * lit, "{line:?}");
        assert!(near(line[0], line[1], 0.15), "{line:?}");
    }
}

#[test]
fn opening_the_lid_puts_it_out_at_once() {
    let mut machine = laser();
    machine.start("M4 S800 M8\nG1 X200 F6000\nG1 X0\nM5\nM2\n");
    assert!(machine.until(20, |m| m.position()[0] > 100.0));
    machine.run(200);
    assert!(machine.lit && machine.outputs.air == 1.0 && machine.outputs.exhaust);
    machine.open = true;
    machine.step();
    assert!(!machine.lit && !machine.controller.may_light());
    let at = machine.position()[0];
    assert!(machine.until(5, |m| {
        m.controller.status().state == State::Waiting(Reason::Lid)
    }));
    // The head took a little longer to stop than the light.
    assert!(machine.position()[0] - at < 4.0);
    // Shutting it does nothing by itself.
    machine.open = false;
    machine.run(3_000);
    assert!(!machine.lit && !machine.controller.may_light());
    assert_eq!(machine.outputs.fan, 0.0);
    machine.open = true;
    machine.run(10);
    let resume = |m: &mut Machine| m.controller.command(Command::Resume);
    assert_eq!(resume(&mut machine), Err(Refusal::Open));
    machine.open = false;
    machine.run(10);
    resume(&mut machine).unwrap();
    machine.kept_in = 0;
    assert!(machine.finish(60));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    sound(&machine);
}

#[test]
fn a_lid_that_opens_for_a_moment_counts() {
    // Between two pulses' worth of buffer, and while the head comes to rest for a pause.
    for pause in [false, true] {
        let mut machine = laser();
        machine.start("M4 S800\nG1 X200 F6000\nM2\n");
        assert!(machine.until(20, |m| m.position()[0] > 100.0));
        if pause {
            machine.controller.command(Command::Pause).unwrap();
        }
        machine.open = true;
        machine.step();
        machine.open = false;
        for _ in 0..2_000 {
            machine.step();
            assert!(!machine.lit);
        }
        let state = machine.controller.status().state;
        assert_eq!(state, State::Waiting(Reason::Lid));
    }
}

#[test]
fn opened_while_it_homes_it_waits_after() {
    let mut machine = laser();
    machine.start("G28\nM4 S800\nG1 X100 F6000\nM2\n");
    assert!(machine.until(5, |m| m.controller.status().state == State::Homing));
    machine.open = true;
    machine.step();
    machine.open = false;
    assert!(machine.until(60, |m| {
        m.controller.status().state == State::Waiting(Reason::Lid)
    }));
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(60));
    assert!(burns(&machine).iter().any(|b| b.light > 0.0));
    sound(&machine);
}

#[test]
fn it_waits_for_its_cooling() {
    let mut machine = laser();
    machine.uncooled = true;
    machine.step();
    let start = |m: &mut Machine| m.controller.command(Command::Start(10));
    assert_eq!(start(&mut machine), Err(Refusal::Uncooled));
    machine.uncooled = false;
    machine.step();
    machine.start("M4 S800\nG1 X200 F6000\nM2\n");
    assert!(machine.until(20, |m| m.lit));
    machine.uncooled = true;
    machine.step();
    assert!(!machine.lit);
    machine.run(1_000);
    let state = machine.controller.status().state;
    assert_eq!(state, State::Waiting(Reason::Cooling));
}

#[test]
fn it_does_not_begin_with_the_lid_open() {
    let mut machine = laser();
    machine.open = true;
    machine.step();
    let start = machine.controller.command(Command::Start(10));
    assert_eq!(start, Err(Refusal::Open));
    // It may be moved, to see where the sheet is.
    let jog = Command::Jog([5.0, 5.0, 0.0], 50.0);
    machine.controller.command(jog).unwrap();
    assert!(machine.finish(5));
}

#[test]
fn a_pause_leaves_no_gap_and_no_mark() {
    let mut machine = laser();
    machine.start("M4 S600\nG0 X10 Y0\nG1 X110 F3000\nM5\nM2\n");
    assert!(machine.until(20, |m| m.position()[0] > 100.0));
    machine.controller.command(Command::Pause).unwrap();
    machine.run(60_000);
    let status = machine.controller.status();
    assert_eq!(status.state, State::Waiting(Reason::Asked));
    assert!(!status.may_light);
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(60));
    for (i, got) in along(&machine, 10.0, 110.0, 100).iter().enumerate() {
        assert!(near(*got, 0.6 / 50.0, 0.05), "at {i}: {got}");
    }
    sound(&machine);
}

#[test]
fn stopping_and_giving_up_put_it_out() {
    for command in [Command::Stop, Command::Cancel] {
        let mut machine = laser();
        machine.start("M3 S800\nG1 X200 F3000\nM2\n");
        assert!(machine.until(20, |m| m.position()[0] > 100.0));
        assert!(machine.lit);
        machine.controller.command(command).unwrap();
        for _ in 0..2_000 {
            machine.step();
            assert!(!machine.lit, "{command:?}");
        }
        let status = machine.controller.status();
        assert_eq!(status.ended, Some(Ended::Cancelled));
        assert!(!status.may_light);
        // Up and down it always knows.
        let knows = command == Command::Cancel;
        assert_eq!(status.homed, [knows, knows, true]);
    }
}

#[test]
fn it_goes_dark_when_the_job_comes_too_late() {
    let mut machine = laser();
    machine.fed = true;
    let job = b"M3 S800\nG1 X50 F3000\nG1 X100\nG1 X150\n";
    let start = Command::Start(job.len() as u32);
    machine.controller.command(start).unwrap();
    machine.controller.feed(0, &job[..30]);
    // It comes to rest at the end of what it has, in the dark.
    machine.run(4_000);
    let at = machine.position()[0];
    assert!((99.9..150.1).contains(&at), "{at}");
    assert_eq!(machine.controller.status().state, State::Running);
    for _ in 0..1_000 {
        machine.step();
        assert!(!machine.lit);
    }
    machine.controller.feed(30, &job[30..]);
    assert!(machine.finish(20));
}

#[test]
fn it_burns_through_before_a_cut() {
    let machine = cut("M3 S500\nG0 X10\nG1 F1200\nG4 P0.5\nG1 X20\nM2\n");
    let there = |b: &&Burn| (b.at[0] - 60.0).abs() < 0.01;
    let all: f64 = burns(&machine)
        .iter()
        .filter(there)
        .map(|b| b.light * 1e-4)
        .sum();
    assert!(near(all, 0.25, 0.02), "{all}");
    // Nobody burns one place for longer than it takes to get through.
    let mut machine = laser();
    machine.start("M3 S500\nG1 X10 F1200\nG4 P60\n");
    assert!(machine.finish(60));
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Failed(Trouble::CannotDo, 3)));
}

#[test]
fn a_person_changes_its_power_as_it_goes() {
    let mut machine = laser();
    machine.start("M4 S400\nG0 X10 Y0\nG1 X110 F1200\nM2\n");
    assert!(machine.until(20, |m| m.position()[0] > 110.0));
    machine.controller.command(Command::Power(1.5)).unwrap();
    assert!(machine.finish(60));
    let got = along(&machine, 10.0, 110.0, 100);
    assert!(near(got[20], 0.4 / 20.0, 0.03) && near(got[80], 0.6 / 20.0, 0.03));
    // The next job is as it says itself.
    machine.start("G0 X0\n");
    assert_eq!(machine.controller.status().power, 1.0);
}

#[test]
fn it_cuts_a_circle_as_lightburn_writes_it() {
    let machine = cut(
        "; LightBurn 1.7.03\n; GRBL device profile, absolute coords\nG00 G17 G40 G21 G54\nG90\n\
         M4\n; Cut @ 1200 mm/min, 70% power\nM8\nG0 X30Y20\nG91\nG1X0S0\nG3X-20I-10S700F1200\n\
         G3X20I10\nG1S0\nM9\nG1S0\nM5\nG90\n; return to user-defined finish pos\nG0 X0Y0\nM2\n",
    );
    let lit = burns(&machine).iter().filter(|b| b.light > 0.0);
    let mut around = [0.0; 36];
    for burn in lit {
        let [x, y] = [burn.at[0] - 70.0, burn.at[1] - 70.0];
        assert!((x.hypot(y) - 10.0).abs() < 0.05, "{x} {y}");
        let place = (y.atan2(x) / std::f64::consts::TAU).rem_euclid(1.0) * 36.0;
        around[place as usize % 36] += burn.light * 1e-4;
    }
    let one = 0.7 / 20.0 * std::f64::consts::TAU * 10.0 / 36.0;
    assert!(around.iter().all(|got| near(*got, one, 0.08)), "{around:?}");
}

#[test]
fn it_goes_round_the_edge_in_the_dark() {
    let mut machine = laser();
    let before = machine.position();
    let frame = Command::Frame([5.0, 5.0], [100.0, 60.0]);
    machine.controller.command(frame).unwrap();
    assert!(machine.finish(60));
    let burns = burns(&machine);
    assert!(burns.iter().all(|b| b.light == 0.0));
    let reach = |i: usize| burns.iter().map(|b| b.at[i]).fold(0.0, f64::max);
    assert!((reach(0) - 150.0).abs() < 0.05 && (reach(1) - 110.0).abs() < 0.05);
    let after = machine.position();
    assert!((0..2).all(|i| (after[i] - before[i]).abs() < 0.03));
    let frame = Command::Frame([5.0, 5.0], [100.0, 600.0]);
    let refused = machine.controller.command(frame);
    assert_eq!(refused, Err(Refusal::OutOfBounds));
}

#[test]
fn the_fumes_are_drawn_off_for_a_while() {
    let mut machine = cut("M4 S500\nG1 X20 F3000\nM2\n");
    machine.run(30_000);
    assert!(machine.outputs.exhaust);
    machine.run(40_000);
    assert!(!machine.outputs.exhaust);
}

#[test]
fn a_mill_has_no_light() {
    let mut machine = Machine::new(mill_profile(), [120.0, 60.0, -20.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(120));
    machine.start("M3 S1000\nG1 X50 F1200\n");
    machine.run(5_000);
    assert!(!machine.controller.may_light());
    let power = machine.controller.command(Command::Power(1.0));
    assert_eq!(power, Err(Refusal::CannotDo));
}

#[test]
fn its_settings_have_to_say_what_keeps_it_in() {
    let read = |from: &str, to: &str| Settings::read(&LASER.replace(from, to));
    let settings = read("", "").unwrap();
    let profile = settings.profile;
    assert_eq!(profile.tools, Tools::only(Kind::Laser));
    assert!(profile.is_flat());
    let laser = profile.laser.unwrap();
    assert_eq!((laser.source, laser.scale), (Source::Co2, 1000.0));
    assert_eq!(profile.engine.machine.beam.unwrap().cycle, 100);
    for (from, to, key, why) in [
        ("lid_pin: ^!PA2\n", "", "lid_pin", Why::Missing),
        ("cooling_pin: ^!PA3\n", "", "cooling_pin", Why::Missing),
        // Open if its wire has come off.
        ("^!PA2", "^PA2", "lid_pin", Why::Unsupported),
        // On while the chip starts.
        (
            "max_power",
            "pwm_pin: !PA4\nmax_power",
            "pwm_pin",
            Why::Unsupported,
        ),
        ("max_power: 0.8\n", "", "max_power", Why::Missing),
        ("max_power: 0.8", "max_power: 80", "max_power", Why::Number),
        ("cycle_time: 0.0001\n", "", "cycle_time", Why::Missing),
        ("type: co2\n", "", "type", Why::Missing),
        ("type: co2", "type: yag", "type", Why::Unsupported),
        // A tube without water cracks.
        ("^!PA3", "none", "cooling_pin", Why::Missing),
        (
            "max_power: 0.8",
            "max_power: 0.1\nmin_power: 0.1",
            "min_power",
            Why::Clash,
        ),
    ] {
        let wrong = read(from, to).unwrap_err();
        assert_eq!((wrong.section, wrong.key, wrong.why), ("laser", key, why));
    }
    let open = read("^!PA2", "none").unwrap().profile.laser.unwrap();
    assert!(!open.lid && open.cooling);
    // A diode has a fan of its own.
    let diode = LASER.replace("type: co2", "type: Diode");
    let diode = Settings::read(&diode.replace("^!PA3", "none")).unwrap();
    let laser = diode.profile.laser.unwrap();
    assert_eq!((laser.source, laser.cooling), (Source::Diode, false));
    let belt = read("[home_secure]", "[home_secure]\nbelt_clear: 50").unwrap_err();
    assert_eq!((belt.key, belt.why), ("belt_clear", Why::Unsupported));
}

#[test]
fn one_whose_bed_goes_up_and_down_homes_it_too() {
    let z = "[stepper_z]\nrotation_distance: 4\nmicrosteps: 16\nendstop_pin: ^!PA5\n\
             position_endstop: 0\nposition_max: 50\nhoming_speed: 8\n[home_secure]";
    let settings = Settings::read(&LASER.replace("[home_secure]", z)).unwrap();
    let mut machine = Machine::new(settings.profile, [120.0, 60.0, 10.0]);
    machine.step();
    assert_eq!(machine.controller.status().homed, [false; 3]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(60));
    machine.start("G0 Z5\nM4 S500\nG1 X30 Y30 F3000\nM2\n");
    assert!(machine.finish(60));
    assert!((machine.position()[2] - 5.0).abs() < 0.02);
    sound(&machine);
}
