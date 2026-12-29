// SPDX-License-Identifier: AGPL-3.0-or-later

//! A machine that picks parts up with a needle: what `hs_board::put` writes down is done, and
//! looked at from the pins of its motors and of its vacuum.

use hs_board::{Base, Jig, Part, Sort, Tape, put};
use hs_cnc::{Command, Ended, Kind, Refusal, Settings, State, Tools, Trouble, Why};
use motion_sim::machine::Machine;

/// A small machine for nothing else, whose needle a motor turns.
const OWN: &str = "
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 40
max_z_accel: 800
[stepper_x]
rotation_distance: 40
microsteps: 16
position_max: 300
position_endstop: 0
endstop_pin: ^!
[stepper_y]
rotation_distance: 40
microsteps: 16
position_max: 200
position_endstop: 0
endstop_pin: ^!
[stepper_z]
rotation_distance: 8
microsteps: 16
position_min: -60
position_max: 0
position_endstop: 0
homing_positive_dir: true
endstop_pin: ^!
[needle]
rotation_distance: 360
microsteps: 16
[output_pin vacuum]
pin: gpio56
";

fn settings(text: &str) -> Settings {
    Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"))
}

fn is_on(machine: &Machine) -> bool {
    machine.outputs.slots.iter().any(|slot| slot.share > 0.5)
}

const JIG: Jig = Jig {
    turns: true,
    switched: true,
    safe: 15.0,
    speed: [9000.0, 900.0],
    accel: 1500.0,
    waits: [250.0, 200.0],
    press: 0.1,
    shows: false,
    up: false,
    down: false,
    waste: None,
};

fn job(jig: &Jig) -> hs_board::Done {
    let sorts = [
        Sort {
            thick: 0.5,
            even: true,
        },
        Sort {
            thick: 1.1,
            even: false,
        },
    ];
    let tape = |sort, y, lies| Tape {
        sort,
        at: [150.0, y, 2.0],
        way: 0.0,
        apart: 4.0,
        lies,
        count: 9,
        hole: None,
    };
    let tapes = [tape(0, 10.0, 90.0), tape(1, 20.0, 0.0)];
    let bases = [
        Base {
            at: [10.0, 10.0, 3.0],
            turn: 0.0,
            marks: [None; 4],
        },
        Base {
            at: [90.0, 10.0, 3.0],
            turn: 90.0,
            marks: [None; 4],
        },
    ];
    let part = |sort, x, y, turn| Part {
        sort,
        at: [x, y],
        turn,
    };
    let parts = [
        part(0, 5.0, 6.0, 90.0),
        part(1, 12.0, 8.0, 270.0),
        part(0, 20.0, 9.0, 0.0),
    ];
    let names = ["10k".into(), "LED".into()];
    put("Blinky", &names, &sorts, &tapes, &bases, &parts, jig).unwrap()
}

/// Where the tip was at its lowest before the vacuum went off, and before it went on again: X, Y and
/// Z from zero, and how it was turned.
fn does(machine: &mut Machine, text: &str, zero: [f64; 3]) -> Vec<(bool, [f64; 4])> {
    let (mut out, mut was, mut low) = (Vec::new(), is_on(machine), [0.0, 0.0, f64::MAX, 0.0]);
    machine.start(text);
    while machine.controller.status().state != State::Idle {
        machine.step();
        let at = machine.position();
        let on = is_on(machine);
        if on != was {
            if on {
                // It comes on above the tape, and is then on its way down.
                low[2] = f64::MAX;
            } else {
                out.push((true, low));
                out.push((
                    false,
                    [at[0] - zero[0], at[1] - zero[1], at[2] - zero[2], at[3]],
                ));
            }
            was = on;
        }
        if on && at[2] - zero[2] < low[2] - 1e-6 {
            low = [at[0] - zero[0], at[1] - zero[1], at[2] - zero[2], at[3]];
        }
        // The tape is lower than the boards here, so its lowest place is what it takes.
        assert!(machine.ms < 900_000);
    }
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    assert_eq!(machine.motors.bad_pulses, 0);
    out
}

#[test]
fn it_puts_parts_where_they_belong() {
    let profile = settings(OWN).profile;
    assert_eq!(profile.tools, Tools::only(Kind::Needle));
    let mut machine = Machine::new(profile, [100.0, 60.0, -30.0]);
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.finish(60));
    // The zero is on the jig.
    let zero = [20.0, 15.0, -45.0];
    let at = machine.position();
    let by = [0, 1, 2].map(|i| (zero[i] - at[i]) as f32);
    machine
        .controller
        .command(Command::Jog([by[0], by[1], 0.0], 100.0))
        .unwrap();
    machine
        .controller
        .command(Command::Jog([0.0, 0.0, by[2]], 20.0))
        .unwrap();
    assert!(machine.finish(30));
    machine
        .controller
        .command(Command::Zero([true; 3]))
        .unwrap();
    let done = job(&JIG);
    assert_eq!((done.count, &*done.used), (6, &[4, 2][..]));
    let seen = does(&mut machine, &done.text, zero);
    assert_eq!(seen.len(), 12);
    // From each tape in turn, and to both boards: the second one is turned by a quarter.
    let to = [
        (0, [15.0, 16.0], 0.0),
        (0, [30.0, 19.0], 90.0),
        (0, [84.0, 15.0], 90.0),
        (0, [81.0, 30.0], 0.0),
        (1, [22.0, 18.0], -90.0),
        (1, [82.0, 22.0], 0.0),
    ];
    let mut next = [0.0; 2];
    for ((tape, [x, y], turn), pair) in to.into_iter().zip(seen.chunks(2)) {
        let [(on, from), (off, there)] = [pair[0], pair[1]];
        assert!(on && !off);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.05, "{a} {b}: {pair:?}");
        near(from[0], 150.0 + 4.0 * next[tape]);
        near(from[1], [10.0, 20.0][tape]);
        near(from[2], 2.0);
        near(from[3], 0.0);
        next[tape] += 1.0;
        near(there[0], x);
        near(there[1], y);
        near(there[2], 3.0 + [0.5, 1.1][tape] - 0.1);
        assert!((there[3] - turn).abs() < 0.2, "{there:?}");
    }
    assert!(!is_on(&machine));
}

/// A pause in the middle keeps the vacuum on, and goes on from there.
#[test]
fn a_part_on_the_needle_stays_there_in_a_pause() {
    let mut machine = Machine::new(settings(OWN).profile, [100.0, 60.0, -30.0]);
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.finish(60));
    machine
        .controller
        .command(Command::Jog([0.0, 0.0, -40.0], 20.0))
        .unwrap();
    assert!(machine.finish(30));
    machine
        .controller
        .command(Command::Zero([true; 3]))
        .unwrap();
    machine.start(&job(&JIG).text);
    assert!(machine.until(60, |m| is_on(m) && m.position()[0] < 120.0));
    machine.controller.command(Command::Pause).unwrap();
    assert!(machine.until(20, |m| matches!(
        m.controller.status().state,
        State::Waiting(_)
    )));
    machine.run(3000);
    // All the way up, out of the way of whoever looks.
    assert!(is_on(&machine) && machine.position()[2] > -1.0);
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(300));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
}

/// The RetroPopulator: a printer that has a needle at its side for as long as it takes. Its nozzle
/// stays cold, and as the extruder has the motor the needle does not turn.
#[test]
fn a_printer_can_have_a_needle_at_its_side() {
    let ender = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");
    let text = format!("{ender}\n[needle]\nx_offset: -30\ny_offset: -5\n");
    let profile = settings(&text).profile;
    assert_eq!(profile.tools, Tools::only(Kind::Printer).with(Kind::Needle));
    assert!(!profile.turns);
    let mut machine = Machine::new(profile, [100.0, 100.0, 20.0]);
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.finish(90));
    let done = job(&Jig {
        turns: false,
        switched: false,
        ..JIG
    });
    assert!(done.count > 0 && done.count < 6);
    // As a printer it would only see that nothing is laid down.
    machine
        .controller
        .command(Command::Take(Kind::Needle))
        .unwrap();
    assert_eq!(machine.controller.status().zero, [30.0, 5.0, 0.0]);
    machine.watch();
    let fed = machine.position()[3];
    machine.start(&done.text);
    assert!(machine.finish(600));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    assert_eq!(machine.position()[3], fed);
    assert_eq!(machine.controller.status().heat_target, [0.0; 2]);
    // It has no motor to turn it, and says so.
    machine.start("G1 X50 E20 F600\n");
    machine.finish(60);
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Failed(Trouble::CannotDo, 1)));
    assert_eq!(
        machine.controller.command(Command::Take(Kind::Mill)),
        Err(Refusal::CannotDo)
    );
}

#[test]
fn what_is_wrong_with_a_needle_is_said() {
    // Without a motor it is none the worse.
    let plain = OWN.replace("rotation_distance: 360\nmicrosteps: 16\n", "");
    assert!(!settings(&plain).profile.turns);
    let why = |text: &str| Settings::read(text).unwrap_err();
    let wrong = why(&OWN.replace(
        "rotation_distance: 360\nmicrosteps: 16",
        "rotation_distance: 360",
    ));
    assert_eq!(
        (wrong.section, wrong.key, wrong.why),
        ("needle", "microsteps", Why::Missing)
    );
    // Beside another tool nobody can guess where it is.
    let wrong = why(&format!("{OWN}[spindle]\nmax_speed: 9000\n"));
    assert_eq!(
        (wrong.section, wrong.key, wrong.why),
        ("needle", "x_offset", Why::Missing)
    );
}
