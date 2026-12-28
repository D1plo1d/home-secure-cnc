// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lines that are of no job: what somebody has typed, `[delayed_gcode]`, `[homing_override]`; while
//! nothing is made, in a print, and in a pause.

use hs_cnc::{Command, Ended, Reason, State, Told, Trouble};
use motion_sim::machine::{Machine, printer_profile};

const MACROS: &str = "
[printer]
max_accel: 3000
[exclude_object]
[gcode_macro PREHEAT]
gcode:
    M104 S{params.T|default(150)|int}
    M118 on {printer.toolhead.homed_axes}
[gcode_macro COUNT]
variable_n: 0
gcode:
    SET_GCODE_VARIABLE MACRO=COUNT VARIABLE=n VALUE={n + 1}
    { action_respond_info('%d' % (n + 1)) }
[gcode_macro WIPE]
gcode:
    G91
    G1 X-5 F3000
    G1 X5
    G90
";

fn machine(more: &str) -> Machine {
    let mut m = Machine::new(printer_profile(), [80.0, 30.0, 12.0]);
    m.set_macros(&format!("{MACROS}{more}")).unwrap();
    m
}

fn homed(more: &str) -> Machine {
    let mut m = machine(more);
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.until(200, |m| {
        let status = m.controller.status();
        status.state == State::Idle && !status.moving
    }));
    m
}

fn said(m: &Machine) -> Vec<String> {
    m.macros.says().lines.iter().cloned().collect()
}

#[test]
fn a_macro_is_run_by_hand() {
    let mut m = homed("");
    assert!(m.errand("PREHEAT T=120"));
    let status = m.controller.status();
    // It stays warm: nothing was made that is over.
    assert_eq!((status.heat_target[0], status.state), (120.0, State::Idle));
    assert_eq!(said(&m), ["on xyz"]);
    // Macros remember what they did.
    assert!(m.errand("COUNT\nCOUNT") && m.errand("count"));
    assert_eq!(said(&m)[1..], ["1", "2", "3"]);
    let before = m.position();
    assert!(m.errand("G91\nG1 X12.5 Z1 F1200\n"));
    let after = m.position();
    assert!(
        (after[0] - before[0] - 12.5).abs() < 0.02 && (after[2] - before[2] - 1.0).abs() < 0.02
    );
    // The next is said from zero again.
    assert!(m.errand("G1 X20 F3000"));
    assert!((m.position()[0] - 20.0).abs() < 0.02);
    // What is wrong with one is said, and nothing else happens.
    assert!(m.errand("G1 X1000 E5 F3000\nM104 S200"));
    let status = m.controller.status();
    assert_eq!(status.told, Told::Failed(Trouble::Cold));
    assert_eq!(status.heat_target[0], 120.0);
    assert!(m.errand("PREHEAT T=50"));
    // What makes no sense without a job does nothing.
    assert!(m.errand("PAUSE\nM600\nCANCEL_PRINT\nM2\n"));
    assert_eq!(m.controller.status().state, State::Idle);
    m.start("G28\nG90\nG1 X50 F6000\n");
    assert!(m.finish(200));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

fn lines(count: usize) -> String {
    let mut job = String::from("G90\nM83\nM104 S210\nM109 S210\nG1 Z10 F600\nG1 X20 Y20 F6000\n");
    for i in 0..count {
        let x = if i % 2 == 0 { 120 } else { 20 };
        job += &format!("G1 X{x} Y{} E4 F3000\n", 20.0 + i as f64);
    }
    job
}

#[test]
fn in_a_print_it_goes_between_two_lines() {
    let mut m = homed(
        "[delayed_gcode often]\ngcode:\n  COUNT\n  UPDATE_DELAYED_GCODE ID=often DURATION=2\n",
    );
    let mut plain = homed("");
    for m in [&mut m, &mut plain] {
        m.start(&lines(30));
    }
    assert!(m.until(400, |m| m.position()[3] > 10.0));
    m.macros
        .tell("M106 S255\nNO_SUCH A=1\nUPDATE_DELAYED_GCODE ID=often DURATION=1");
    assert!(m.until(60, |m| m.controller.status().fan == 1.0));
    // One that is wrong is no reason to give the print up.
    m.macros.tell("G1 X400 E1");
    assert!(m.finish(300) && plain.finish(300));
    let status = m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done));
    assert_eq!(status.told, Told::Failed(Trouble::OutOfBounds));
    let (a, b) = (m.position(), plain.position());
    assert!((0..4).all(|i| (a[i] - b[i]).abs() < 0.02), "{a:?} {b:?}");
    assert!(m.macros.says().count >= 8, "{}", m.macros.says().count);
}

#[test]
fn in_a_pause_the_print_goes_on_as_if_nothing_had_been() {
    let (mut m, mut plain) = (homed(""), homed(""));
    for m in [&mut m, &mut plain] {
        m.start(&lines(30));
        assert!(m.until(400, |m| m.position()[3] > 40.0));
        m.controller.command(Command::Pause).unwrap();
        let waits = State::Waiting(Reason::Asked);
        assert!(m.until(60, |m| m.controller.status().state == waits
            && !m.controller.status().moving));
    }
    let from = m.position();
    assert!(
        m.errand("G91\nM83\nG1 E10 F300\nWIPE\nM106 S0\nG92 E0 X0\nM204 S500\nG1 E5 X-10 F300")
    );
    let to = m.position();
    assert!(
        (to[0] - from[0] + 10.0).abs() < 0.02 && (to[3] - from[3] - 15.0).abs() < 0.05,
        "{from:?} {to:?}"
    );
    // It would not find its way back.
    assert!(m.errand("G28"));
    assert_eq!(m.controller.status().told, Told::Failed(Trouble::CannotDo));
    for m in [&mut m, &mut plain] {
        m.watch();
        m.controller.command(Command::Resume).unwrap();
        assert!(m.finish(300));
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        assert_eq!(m.motors.bad_pulses, 0);
    }
    let (a, b) = (m.position(), plain.position());
    assert!((0..3).all(|i| (a[i] - b[i]).abs() < 0.02), "{a:?} {b:?}");
    let fast = |m: &Machine| {
        let path = m.path.as_ref().unwrap();
        path.windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0, f64::max)
    };
    assert!(
        (fast(&m) - fast(&plain)).abs() < 0.001,
        "it is as quick as before"
    );
}

#[test]
fn homing_has_a_way_of_its_own() {
    let more = "[homing_override]\naxes: z\nset_position_z: 0\ngcode:\n  G90\n  G1 Z7 F600\n  M118 {printer.toolhead.homed_axes}\n  G28 X Y\n  G1 X100 Y90 F6000\n  G28 Z\n  G1 Z20\n";
    let mut m = machine(more);
    m.controller.command(Command::Clear).ok();
    // It takes a machine that may be told where it is.
    let mut profile = printer_profile();
    profile.more.places = true;
    profile.home_z_over = None;
    let mut other = Machine::new(profile, [80.0, 30.0, 12.0]);
    other.set_macros(&format!("{MACROS}{more}")).unwrap();
    m = other;
    assert!(m.errand("G28"));
    let [x, y, z, _] = m.position();
    assert!(
        (x - 100.0).abs() < 0.02 && (y - 90.0).abs() < 0.02 && (z - 20.0).abs() < 0.02,
        "{x} {y} {z}"
    );
    assert_eq!(said(&m), ["z"]);
    // Only X is none of its business.
    assert!(m.errand("G28 X"));
    assert!(said(&m).len() == 1);
}
