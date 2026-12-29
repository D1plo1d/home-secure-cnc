// SPDX-License-Identifier: AGPL-3.0-or-later

//! One machine with several tools: a laser cutter that prints as well. One of them works at a
//! time, and nothing of it reaches the other.

use hs_cnc::{
    BED, Command, Ended, Kind, NOZZLE, Reason, Refusal, Settings, State, Tools, Trouble, Why,
};
use motion_sim::machine::{MIXED, Machine, mixed_profile};

const ALL: Command = Command::Home([true; 3]);

/// A square of 20 mm, 0.2 mm high.
const PRINT: &str = "M140 S60\nM104 S210\nM109 S210\nM190 S60\nG90\nM83\n\
    G1 Z0.2 F600\nG0 X100 Y100 F9000\nG1 E3 F1200\nG1 X120 E1 F1800\nG1 Y120 E1\nG1 X100 E1\n\
    G1 Y100 E1\nM104 S0\nM140 S0\n";
/// Its outline, burnt.
const CUT: &str =
    "G21 G90\nM4 S600\nG0 X100 Y100\nG1 X120 F3000\nG1 Y120\nG1 X100\nG1 Y100\nM5\nM2\n";

fn homed() -> Machine {
    let mut machine = Machine::new(mixed_profile(), [120.0, 60.0, 30.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(60));
    let up = Command::Jog([0.0, 0.0, 5.0], 10.0);
    machine.controller.command(up).unwrap();
    assert!(machine.finish(5));
    machine
}

fn take(machine: &mut Machine, tool: Kind) {
    machine.controller.command(Command::Take(tool)).unwrap();
    assert_eq!(machine.controller.status().tool, tool);
}

fn done(machine: &mut Machine, job: &str) {
    machine.start(job);
    assert!(machine.finish(900));
    let status = machine.controller.status();
    assert_eq!(
        (status.state, status.ended),
        (State::Idle, Some(Ended::Done))
    );
    assert_eq!(machine.motors.bad_pulses, 0);
    assert_eq!((machine.kept_in, machine.let_out), (0, 0));
}

/// The lowest and highest X and Y that light fell on, as the beam is, and how much in all.
fn burnt(machine: &Machine) -> ([f64; 2], [f64; 2], f64) {
    let mut all = ([f64::MAX; 2], [f64::MIN; 2], 0.0);
    let [dx, dy] = [32.0, -8.0];
    for burn in machine.burns.iter().flatten().filter(|b| b.light > 0.0) {
        for (i, at) in [burn.at[0] + dx, burn.at[1] + dy].into_iter().enumerate() {
            all.0[i] = all.0[i].min(at);
            all.1[i] = all.1[i].max(at);
        }
        all.2 += burn.light * 1e-4;
    }
    all
}

#[test]
fn it_engraves_what_it_has_printed() {
    let mut machine = homed();
    assert_eq!(machine.controller.status().tool, Kind::Printer);
    machine.watch();
    done(&mut machine, PRINT);
    assert!((machine.position()[3] - 7.0).abs() < 0.05);
    // Not one slot of light in all of a print, with the pulses of an extruder.
    assert_eq!(machine.burns.as_ref().unwrap().len(), 0);

    take(&mut machine, Kind::Laser);
    let fed = machine.position()[3];
    machine.watch();
    done(&mut machine, CUT);
    // On the lines of the print: the beam is next to the nozzle, and the head goes there.
    let (low, high, light) = burnt(&machine);
    for i in 0..2 {
        assert!((low[i] - 100.0).abs() < 0.15, "{low:?}");
        assert!((high[i] - 120.0).abs() < 0.15, "{high:?}");
    }
    assert!((light - 0.6 * 80.0 / 50.0).abs() < 0.02, "{light}");
    // Two millimetres of filament went back, so as not to drip, and none in or out since.
    let back = fed - machine.position()[3];
    assert!((back - 2.0).abs() < 0.05, "{back}");

    // And it prints again, where it did.
    take(&mut machine, Kind::Printer);
    machine.watch();
    done(&mut machine, PRINT);
    let path = machine.path.as_ref().unwrap();
    let furthest = path.iter().map(|at| at[0]).fold(f64::MIN, f64::max);
    assert!((furthest - 120.0).abs() < 0.2, "{furthest}");
}

#[test]
fn a_hot_nozzle_cools_next_to_the_work_first() {
    let mut machine = homed();
    let hot = Command::Heat(NOZZLE, 210.0);
    machine.controller.command(hot).unwrap();
    machine.run(90_000);
    assert!(machine.blocks[NOZZLE].now > 200.0);
    take(&mut machine, Kind::Laser);
    // Off, whether or not there is a job.
    assert_eq!(machine.controller.status().heat_target, [0.0; 2]);
    let from = Command::Jog([150.0, 150.0, 0.0], 100.0);
    machine.controller.command(from).unwrap();
    assert!(machine.finish(20));
    let [x, y, z, e] = machine.position();
    machine.watch();
    machine.start("M4 S600\nG91\nG1 X20 F3000\nM5\nM2\n");
    machine.run(5_000);
    let status = machine.controller.status();
    assert!(status.cools && !status.may_light);
    // Up, and in a corner. Its filament is back.
    let at = machine.position();
    assert!(at[0] > 380.0 && at[1] < 20.0 && at[2] > z + 9.0, "{at:?}");
    assert!((e - at[3] - 2.0).abs() < 0.05);
    assert!(machine.until(900, |m| !m.controller.status().cools));
    assert!(machine.blocks[NOZZLE].now <= 100.5);
    assert!(burnt(&machine).2 == 0.0);
    assert!(machine.finish(60));
    // It goes on from where a person had put it.
    let (low, high, _) = burnt(&machine);
    assert!((low[0] - 32.0 - x).abs() < 0.1 && (high[0] - 52.0 - x).abs() < 0.1);
    assert!((low[1] + 8.0 - y).abs() < 0.05);
    let end = machine.position();
    assert!((end[2] - z).abs() < 0.02 && (end[3] - at[3]).abs() < 0.01);
    assert_eq!((machine.kept_in, machine.let_out), (0, 0));
}

#[test]
fn given_up_while_it_cools_it_prints_again() {
    let mut machine = homed();
    machine
        .controller
        .command(Command::Heat(NOZZLE, 210.0))
        .unwrap();
    machine.run(90_000);
    take(&mut machine, Kind::Laser);
    machine.start(CUT);
    machine.run(3_000);
    machine.controller.command(Command::Cancel).unwrap();
    assert!(machine.finish(20));
    assert!(!machine.controller.status().cools);
    take(&mut machine, Kind::Printer);
    done(&mut machine, PRINT);
}

#[test]
fn an_open_lid_matters_to_the_laser_alone() {
    let mut machine = homed();
    machine.open = true;
    done(&mut machine, PRINT);
    take(&mut machine, Kind::Laser);
    machine.run(20);
    let start = machine.controller.command(Command::Start(10));
    assert_eq!(start, Err(Refusal::Open));
    machine.open = false;
    machine.run(20);
    machine.start(CUT);
    assert!(machine.until(600, |m| m.lit));
    machine.open = true;
    machine.run(500);
    let state = machine.controller.status().state;
    assert_eq!(state, State::Waiting(Reason::Lid));
}

#[test]
fn it_only_changes_its_tool_at_rest() {
    let mut machine = homed();
    let laser = Command::Take(Kind::Laser);
    machine.start(PRINT);
    machine.run(100);
    assert_eq!(machine.controller.command(laser), Err(Refusal::Busy));
    machine.controller.command(Command::Cancel).unwrap();
    assert!(machine.finish(60));
    machine
        .controller
        .command(Command::Jog([50.0, 0.0, 0.0], 20.0))
        .unwrap();
    machine.run(100);
    assert_eq!(machine.controller.command(laser), Err(Refusal::Busy));
    assert!(machine.finish(60));
    assert_eq!(
        machine.controller.command(Command::Take(Kind::Mill)),
        Err(Refusal::CannotDo)
    );
    take(&mut machine, Kind::Laser);
    // During a cut nothing gets hot, whoever asks for it.
    machine.start(CUT);
    machine.run(1000);
    for command in [Command::Heat(BED, 60.0), Command::Extrude(5.0, 5.0)] {
        assert_eq!(machine.controller.command(command), Err(Refusal::Busy));
    }
    assert!(machine.finish(60));
    machine.start("M104 S200\nG1 X10 F600\n");
    assert!(machine.finish(20));
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Failed(Trouble::CannotDo, 1)));
    // What takes the print head takes it.
    machine
        .controller
        .command(Command::Heat(BED, 60.0))
        .unwrap();
    assert_eq!(machine.controller.status().tool, Kind::Printer);
}

#[test]
fn each_tool_has_a_zero_of_its_own() {
    let mut machine = homed();
    let zero = |machine: &Machine| machine.controller.status().zero;
    assert_eq!(zero(&machine), [0.0; 3]);
    take(&mut machine, Kind::Laser);
    assert_eq!(zero(&machine), [-32.0, 8.0, 0.0]);
    machine
        .controller
        .command(Command::Zero([true; 3]))
        .unwrap();
    let set = zero(&machine);
    take(&mut machine, Kind::Printer);
    assert_eq!(zero(&machine), [0.0; 3]);
    take(&mut machine, Kind::Laser);
    assert_eq!(zero(&machine), set);
}

#[test]
fn any_of_them_go_together() {
    let spindle = "[spindle]\nmax_speed: 12000\nx_offset: 0\ny_offset: 45\n[laser]";
    let all = Settings::read(&MIXED.replace("[laser]", spindle)).unwrap();
    let tools = Tools::only(Kind::Printer)
        .with(Kind::Mill)
        .with(Kind::Laser);
    assert_eq!(all.profile.tools, tools);
    assert_eq!(
        all.profile.offset,
        [[0.0; 2], [0.0, 45.0], [32.0, -8.0], [0.0; 2]]
    );
    assert_eq!(all.profile.spindle, 12_000.0);
    let mut machine = Machine::new(all.profile, [50.0, 60.0, 30.0]);
    machine.controller.command(ALL).unwrap();
    assert!(machine.finish(60));
    let job = "G91\nG1 Z5 F300\nM3 S9000\nG1 X20 F600\nM5\n";
    // A print does not turn a spindle.
    machine.start(job);
    assert!(machine.finish(60));
    let ended = machine.controller.status().ended;
    assert_eq!(ended, Some(Ended::Failed(Trouble::CannotDo, 3)));
    take(&mut machine, Kind::Mill);
    machine.start(job);
    let turns = machine.until(30, |m| m.outputs.spindle == 9000.0);
    assert!(turns, "{:?}", machine.controller.status());
    assert!(machine.finish(60));
    assert_eq!((machine.kept_in, machine.let_out), (0, 0));

    let wrong = Settings::read(&MIXED.replace("x_offset: 32\n", "")).unwrap_err();
    assert_eq!((wrong.key, wrong.why), ("x_offset", Why::Missing));
}
