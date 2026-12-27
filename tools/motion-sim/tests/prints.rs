// SPDX-License-Identifier: AGPL-3.0-or-later

//! Prints things on the printer that is not there, and looks at the result.

use hs_motion::{Beam, Engine, EngineConfig, Kinematics, Move, SLOTS_PER_SAMPLE, Shaper};
use motion_sim::physics::{ooze, springy};
use motion_sim::{Outcome, Printer, QUEUE, printer_config, run};

fn to(x: f32, y: f32, extrude: f32, speed: f32) -> Move {
    Move {
        to: [x, y, 0.0],
        extrude,
        speed,
        beam: Beam::Off,
        mark: 0,
    }
}

/// A square, a circle in fine pieces, zigzag infill, and some retractions.
fn part() -> Vec<Move> {
    let mut moves = vec![
        to(50.0, 50.0, 0.0, 300.0),
        to(90.0, 50.0, 1.6, 120.0),
        to(90.0, 90.0, 1.6, 120.0),
        to(50.0, 90.0, 1.6, 120.0),
        to(50.0, 50.0, 1.6, 120.0),
        to(50.0, 50.0, -0.8, 40.0),
        to(80.0, 70.0, 0.0, 300.0),
        to(80.0, 70.0, 0.8, 40.0),
    ];
    for i in 1..=628 {
        let angle = f64::from(i) * 0.01;
        moves.push(to(
            (70.0 + 10.0 * angle.cos()) as f32,
            (70.0 + 10.0 * angle.sin()) as f32,
            0.004,
            100.0,
        ));
    }
    for i in 0..80 {
        let x = 52.0 + 0.4 * i as f32;
        let (near, far) = if i % 2 == 0 {
            (52.0, 56.0)
        } else {
            (56.0, 52.0)
        };
        moves.push(to(x, near, 0.016, 200.0));
        moves.push(to(x, far, 0.16, 200.0));
    }
    moves
}

fn sound(outcome: &Outcome) {
    assert_eq!(outcome.printer.bad_pulses, 0);
    assert_eq!(outcome.faults, Default::default());
    assert_eq!(outcome.counted, outcome.printer.steps());
}

fn distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let along = [b[0] - a[0], b[1] - a[1]];
    let length2 = along[0].powi(2) + along[1].powi(2);
    let t = if length2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * along[0] + (p[1] - a[1]) * along[1]) / length2).clamp(0.0, 1.0)
    };
    (p[0] - a[0] - t * along[0]).hypot(p[1] - a[1] - t * along[1])
}

#[test]
fn the_head_keeps_to_the_line() {
    for kinematics in [Kinematics::Cartesian, Kinematics::CoreXy] {
        let mut config = printer_config();
        config.machine.kinematics = kinematics;
        let moves = part();
        let outcome = run(&config, [0.0; 3], &moves);
        sound(&outcome);
        let mut corners = vec![[0.0, 0.0]];
        corners.extend(
            moves
                .iter()
                .map(|m| m.to.map(f64::from))
                .map(|p| [p[0], p[1]]),
        );
        let worst = outcome
            .path
            .iter()
            .map(|p| {
                corners
                    .windows(2)
                    .map(|w| distance([p[0], p[1]], w[0], w[1]))
                    .fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max);
        // A step is 0.0125 mm; each motor may be 3/4 of one off.
        assert!(worst < 0.0143, "{kinematics:?}: {worst} mm off the line");

        let end = outcome.printer.position();
        let extruded: f64 = moves.iter().map(|m| f64::from(m.extrude)).sum();
        let last = moves.last().unwrap().to;
        assert!((end[0] - f64::from(last[0])).abs() < 0.0143);
        assert!((end[1] - f64::from(last[1])).abs() < 0.0143);
        assert!((end[3] - extruded).abs() < 0.0025, "{} {extruded}", end[3]);
    }
}

/// Across a bed at 2 m/s, which takes one motor of a CoreXY more than 450,000 steps a second.
#[test]
fn two_metres_a_second() {
    for (kinematics, steps, speed) in [
        (Kinematics::Cartesian, 160.0, 2000.0),
        (Kinematics::CoreXy, 160.0, 2000.0),
        (Kinematics::CoreXy, 320.0, 1016.0),
    ] {
        let mut config = printer_config();
        config.machine.kinematics = kinematics;
        for stepper in &mut config.machine.steppers[..2] {
            stepper.steps_per_mm = steps;
        }
        config.machine.shapers = [Shaper::mzv(58.0, 0.1), Shaper::ei(45.0, 0.1), Shaper::NONE];
        config.limits.speed = speed;
        config.limits.axis_speed[..2].fill(speed);
        config.limits.accel = 50_000.0;
        config.limits.axis_accel[..2].fill(50_000.0);
        let moves = [
            to(240.0, 240.0, 0.0, speed),
            to(10.0, 10.0, 0.0, speed),
            to(10.0, 240.0, 0.0, speed),
            to(240.0, 10.0, 0.0, speed),
            to(240.0, 240.0, 0.0, speed),
        ];
        let outcome = run(&config, [0.0; 3], &moves);
        sound(&outcome);
        // It did get there: some steps are as close as they can be.
        assert!(outcome.printer.closest <= 3 || kinematics == Kinematics::Cartesian);
        let end = outcome.printer.position();
        assert!((end[0] - 240.0).abs() < 0.0072 && (end[1] - 240.0).abs() < 0.0072);
    }
}

#[test]
fn a_program_that_falls_behind_slows_the_machine_to_a_stop() {
    let config = printer_config();
    let moves = part();
    let mut engine = Engine::<QUEUE>::new(&config, [0.0; 3]).unwrap();
    let mut printer = Printer::new(config.machine);
    let mut words = [0; SLOTS_PER_SAMPLE];
    let mut speeds = Vec::new();
    let mut before = [0.0; 4];
    let mut queued = 0;
    for tick in 0..120_000 {
        // Nothing for 300 ms, then a burst, over and over.
        if tick % 3_000 == 0 {
            for _ in 0..40 {
                if queued < moves.len() && engine.push(moves[queued]).is_ok() {
                    queued += 1;
                }
            }
        }
        engine.render(&mut words);
        printer.feed(&words);
        if tick % 20 == 0 {
            let now = printer.position();
            speeds.push([(now[0] - before[0]) / 0.002, (now[1] - before[1]) / 0.002]);
            before = now;
        }
    }
    assert!(engine.is_done() && queued == moves.len());
    assert_eq!(printer.bad_pulses, 0);
    assert_eq!(engine.faults(), Default::default());
    // Over 2 ms the speed may change by 20 mm/s of acceleration, a corner, and
    // a step more or less at either end.
    let hardest = speeds
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .fold(0.0, f64::max);
    assert!(hardest < 45.0, "changed by {hardest} mm/s in 2 ms");
}

/// How much the head still swings after a quick 20 mm move, in millimetres.
fn swing(shaper: Shaper, hertz: f64) -> f64 {
    let mut config = printer_config();
    config.machine.shapers = [shaper, shaper, Shaper::NONE];
    let outcome = run(&config, [0.0; 3], &[to(20.0, 0.0, 0.0, 200.0)]);
    sound(&outcome);
    let mut motor: Vec<f64> = outcome.path.iter().map(|p| p[0]).collect();
    let stopped = motor.iter().position(|&x| x >= 19.99).unwrap();
    let rest = *motor.last().unwrap();
    motor.extend([rest; 2_000]);
    springy(&motor, hertz, 0.05)[stopped + 10..]
        .iter()
        .map(|x| (x - rest).abs())
        .fold(0.0, f64::max)
}

#[test]
fn shaping_takes_the_ringing_out() {
    let plain = swing(Shaper::NONE, 45.0);
    assert!(plain > 0.05, "nothing to take out: {plain}");
    for (name, shaper) in [
        ("zv", Shaper::zv(45.0, 0.05)),
        ("mzv", Shaper::mzv(45.0, 0.05)),
        ("ei", Shaper::ei(45.0, 0.05)),
    ] {
        let left = swing(shaper, 45.0);
        // A step is 0.0125 mm, which itself rings a little.
        assert!(left < 0.1 * plain, "{name}: {left} of {plain}");
    }
    // Ten per cent wrong about the frequency: EI forgives, ZV less so.
    let zv = swing(Shaper::zv(45.0, 0.05), 49.5);
    let ei = swing(Shaper::ei(45.0, 0.05), 49.5);
    assert!(ei < 0.12 * plain && ei < zv, "zv {zv}, ei {ei} of {plain}");
}

#[test]
fn pressure_advance_lays_an_even_line() {
    let line = [
        to(5.0, 0.0, 0.2, 20.0),
        to(65.0, 0.0, 2.4, 150.0),
        to(70.0, 0.0, 0.2, 20.0),
    ];
    let unevenness = |advance: f32| {
        let mut config = printer_config();
        config.machine.pressure_advance = advance;
        config.machine.pressure_smooth = 0.04;
        let outcome = run(&config, [0.0; 3], &line);
        sound(&outcome);
        let filament: Vec<f64> = outcome.path.iter().map(|p| p[3]).collect();
        let plastic = ooze(&filament, 0.05);
        // How far what has come out is from what the line needs by there.
        outcome
            .path
            .iter()
            .zip(plastic)
            .map(|(p, plastic)| (plastic - 0.04 * p[0]).abs())
            .fold(0.0, f64::max)
    };
    let (without, with) = (unevenness(0.0), unevenness(0.05));
    assert!(without > 0.2, "{without}");
    assert!(with < 0.15 * without, "{with} of {without}");
}

#[test]
fn nothing_drifts() {
    // Six hundred trips between places that are no whole number of steps.
    let mut config = printer_config();
    config.machine.shapers = [Shaper::mzv(45.0, 0.1), Shaper::ei(38.0, 0.1), Shaper::NONE];
    config.machine.pressure_advance = 0.04;
    config.machine.pressure_smooth = 0.04;
    let mut moves = Vec::new();
    for i in 0..600 {
        moves.push(to(
            33.337 + (i % 7) as f32 * 0.111,
            71.113,
            1.234_567,
            450.0,
        ));
        moves.push(to(3.001, 1.717, -0.234_567, 450.0));
    }
    moves.push(to(0.0, 0.0, 0.0, 450.0));
    let outcome = run(&config, [0.0; 3], &moves);
    sound(&outcome);
    let [x, y, _, e] = outcome.printer.steps();
    assert_eq!([x, y], [0, 0]);
    assert!(
        (e as f64 / 415.3 - 600.0).abs() < 0.004,
        "{}",
        e as f64 / 415.3
    );
}

#[test]
fn absurd_step_rates_are_late_but_not_lost() {
    // 4000 steps/mm at 500 mm/s would be two million steps a second.
    let mut config = printer_config();
    config.machine.steppers[0].steps_per_mm = 4000.0;
    let outcome = run(&config, [0.0; 3], &[to(100.0, 0.0, 0.0, 500.0)]);
    assert!(outcome.faults.overrun > 0);
    assert_eq!(outcome.printer.bad_pulses, 0);
    assert!((outcome.printer.position()[0] - 100.0).abs() < 0.001);
}

#[test]
fn odd_lengths_of_output_do_no_harm() {
    let config = printer_config();
    let mut engine = Engine::<QUEUE>::new(&config, [0.0; 3]).unwrap();
    let mut printer = Printer::new(config.machine);
    for i in 0..20 {
        let there = if i % 2 == 0 { 3.0 } else { 0.0 };
        engine.push(to(there, there, 0.1, 100.0)).unwrap();
    }
    engine.go();
    let mut words = [0; SLOTS_PER_SAMPLE + 7];
    while !engine.is_done() {
        engine.render(&mut words);
        printer.feed(&words);
    }
    assert_eq!(printer.bad_pulses, 0);
    assert_eq!(printer.steps()[..2], [0, 0]);
}

#[test]
fn settings_that_make_no_sense_are_refused() {
    let refused = |change: fn(&mut EngineConfig)| {
        let mut config = printer_config();
        change(&mut config);
        Engine::<QUEUE>::new(&config, [0.0; 3]).is_none()
    };
    assert!(!refused(|_| ()));
    assert!(refused(|c| c.machine.steppers[1].step_bit = 0));
    assert!(refused(|c| c.machine.steppers[1].step_bit = 16));
    assert!(refused(|c| c.machine.steppers[1].steps_per_mm = f32::NAN));
    assert!(refused(|c| c.machine.pressure_advance = f32::NAN));
    assert!(refused(|c| c.machine.pressure_smooth = 1.0));
    assert!(refused(|c| c.limits.corner_speed = f32::NAN));
    assert!(refused(|c| c.limits.speed = 1e9));
}
