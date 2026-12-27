// SPDX-License-Identifier: AGPL-3.0-or-later

//! Macros on a whole machine. That they come to what Klipper's do is for `tools/klipper`.

use hs_cnc::{Command, Ended, Fault, Reason, State, Trouble};
use motion_sim::machine::{Machine, printer_profile};

const MACROS: &str = "
[gcode_macro START]
variable_ran: 0
gcode:
    {% set BED = params.BED|default(0)|int %}
    G28
    M83
    {% if BED %}M140 S{BED}{% endif %}
    M109 S{params.HOTEND|float}
    G1 X{ 10 + 5 * ran } Y10 Z5 F6000
    SET_GCODE_VARIABLE MACRO=START VARIABLE=ran VALUE={ran + 1}
    G92 E0
[gcode_macro PAUSE]
rename_existing: BASE_PAUSE
gcode:
    SAVE_GCODE_STATE NAME=mine
    BASE_PAUSE
    G91
    G1 E-1.5 F2100
    G1 Z10 F900
    G90
    G1 X5 Y200 F6000
    RESTORE_GCODE_STATE NAME=mine
[gcode_macro RESUME]
rename_existing: BASE_RESUME
gcode:
    { action_respond_info('goes on') }
    M83
    G1 E1.5 F2100
    BASE_RESUME VELOCITY=100
[gcode_macro CHECK]
gcode:
    {% if printer.extruder.target < 100 %}
        { action_raise_error('the nozzle is cold') }
    {% endif %}
[gcode_macro ROUND]
gcode:
    AND_ROUND
[gcode_macro AND_ROUND]
gcode:
    round
[gcode_macro ENOUGH]
gcode:
    G1 X100
    {% if printer.toolhead.homed_axes == 'xyz' %}
    { action_emergency_stop('enough') }
    {% endif %}
[gcode_macro END]
gcode:
    CANCEL_PRINT
    G1 X33 F6000
";

fn machine() -> Machine {
    let mut machine = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    machine.set_macros(MACROS).unwrap();
    machine
}

fn run(machine: &mut Machine, job: &str) -> Option<Ended> {
    machine.start(job);
    assert!(machine.finish(600), "{:?}", machine.controller.status());
    assert_eq!(machine.motors.bad_pulses, 0);
    machine.controller.status().ended
}

fn near(machine: &Machine, wanted: [f64; 3]) {
    let at = machine.position();
    let far = (0..3).any(|i| (at[i] - wanted[i]).abs() > 0.02);
    assert!(!far, "{at:?}, not {wanted:?}");
}

#[test]
fn a_job_starts_with_a_macro() {
    let mut machine = machine();
    let job = "start HOTEND=205 BED=\"50\" ; as the slicer has it\nSTART HOTEND=205\nG1 Y60 E1\n";
    assert_eq!(run(&mut machine, job), Some(Ended::Done));
    // What it remembers it does until the end of the job.
    near(&machine, [15.0, 60.0, 5.0]);
    assert!(machine.blocks[1].now > 40.0 && machine.blocks[0].now > 195.0);
    assert_eq!(run(&mut machine, "START HOTEND=205"), Some(Ended::Done));
    near(&machine, [10.0, 10.0, 5.0]);
}

#[test]
fn a_pause_of_ones_own_and_back() {
    let mut machine = machine();
    machine.start("START HOTEND=200\nG1 X100 Y50 E2 F3000\nPAUSE\nG1 X120 E1\n");
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Program);
    assert!(machine.until(600, waits));
    // Its lines behind the pause have been done.
    let at = machine.position();
    assert!(
        (at[0] - 5.0).abs() < 0.1 && at[1] > 199.0 && at[2] > 14.9,
        "{at:?}"
    );
    machine.run(5000);
    machine.watch();
    machine.controller.command(Command::Resume).unwrap();
    assert!(machine.finish(100));
    assert_eq!(machine.controller.status().ended, Some(Ended::Done));
    near(&machine, [120.0, 50.0, 5.0]);
    // It came back before it went on, with all of its filament.
    let path = machine.path.as_ref().unwrap();
    let back = path
        .iter()
        .position(|p| (p[0] - 100.0).hypot(p[1] - 50.0) < 0.2 && p[2] < 5.03);
    let (back, end) = (path[back.unwrap()], path.last().unwrap());
    assert!((end[3] - back[3] - 1.0).abs() < 0.05, "{back:?} {end:?}");
    // Without macros for it all the same.
    let mut plain = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    plain.start("G28\nM109 S200\nG1 X100 Y50 Z5 F3000\nPAUSE\nG1 X120\n");
    assert!(plain.until(600, waits));
    plain.controller.command(Command::Resume).unwrap();
    assert!(plain.finish(100));
    near(&plain, [120.0, 50.0, 5.0]);
}

#[test]
fn what_is_wrong_with_a_macro_ends_the_job() {
    for (job, line, said) in [
        ("G28\nCHECK", 2, "CHECK: line 3: the nozzle is cold"),
        ("ROUND", 1, "ROUND: it calls itself"),
        (
            "G28\nSTART BED=60",
            2,
            "START: line 6: 'dict object' has no attribute 'HOTEND'",
        ),
        (
            "START BED=60 HOTEND",
            1,
            "START: Malformed command 'AA BED=60 HOTEND'",
        ),
        (
            "SET_GCODE_VARIABLE MACRO=START VARIABLE=no VALUE=1",
            1,
            "START has no variable 'no'",
        ),
    ] {
        let mut machine = machine();
        let ended = run(&mut machine, job);
        assert_eq!(ended, Some(Ended::Failed(Trouble::Macro, line)), "{job}");
        assert_eq!(machine.said.as_deref(), Some(said), "{job}");
    }
    let wrong = |text: &str| {
        let mut machine = machine();
        machine.set_macros(text).unwrap_err()
    };
    assert_eq!(
        wrong("[gcode_macro A]\ngcode:\n  G28\n  {% if x %}\n"),
        "[gcode_macro A]: line 3: there is no endif"
    );
    assert_eq!(
        wrong("[gcode_macro A]\n"),
        "[gcode_macro A]: it has no gcode"
    );
    let wrong = wrong("[gcode_macro A]\nvariable_x: abc\ngcode:\n");
    assert!(
        wrong.starts_with("[gcode_macro A]: variable_x is no value"),
        "{wrong}"
    );
}

#[test]
fn a_macro_can_end_the_job_or_stop_everything() {
    let mut one = machine();
    assert_eq!(run(&mut one, "G28\nEND\nG1 X100"), Some(Ended::Cancelled));
    // After its other lines.
    assert!((one.position()[0] - 33.0).abs() < 0.02 || one.position()[0] < 34.0);
    let mut one = machine();
    one.start("G28\nENOUGH");
    assert!(one.until(60, |m| m.controller.status().state
        == State::Stopped(Fault::Pressed)));
    assert!((one.position()[0] - 100.0).abs() > 1.0);
    // A person can give up a job that is in a macro.
    let mut one = machine();
    one.start("START HOTEND=250");
    one.run(8000);
    one.controller.command(Command::Cancel).unwrap();
    assert!(one.finish(60));
    assert_eq!(run(&mut one, "G28\nG1 X20 F6000"), Some(Ended::Done));
    near(&one, [20.0, one.position()[1], one.position()[2]]);
}
