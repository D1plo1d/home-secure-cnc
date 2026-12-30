// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings of Klipper's that change one small thing each.

use hs_cnc::{Command, Ended, Fault, Settings, State, Trouble};
use motion_sim::machine::Machine;

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");

/// A printer that has these instead of what is there, and these sections as well.
fn machine(instead: &[(&str, &str)], more: &str) -> Machine {
    let mut text = PLAIN.to_owned();
    for (old, new) in instead {
        assert!(text.contains(old), "{old}");
        text = text.replacen(old, new, 1);
    }
    text += more;
    let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut machine = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
    machine.set_macros(&text).unwrap();
    machine
}

fn homed(instead: &[(&str, &str)], more: &str) -> Machine {
    let mut m = machine(instead, more);
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.until(200, |m| m.controller.status().homed == [true; 3]));
    assert!(m.until(20, |m| m.controller.status().state == State::Idle));
    m
}

/// How this job ends, and between which places the head was meanwhile.
fn ends(m: &mut Machine, job: &str) -> (Option<Ended>, [[f64; 3]; 2]) {
    m.watch();
    m.start(job);
    m.finish(300);
    let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
    for at in m.path.take().unwrap() {
        for i in 0..3 {
            low[i] = low[i].min(at[i]);
            high[i] = high[i].max(at[i]);
        }
    }
    (m.controller.status().ended, [low, high])
}

fn said(m: &mut Machine, lines: &str) -> Vec<String> {
    let before = m.macros.says().count;
    assert!(m.errand(lines), "{lines}");
    let says = m.macros.says();
    let new = (says.count - before) as usize;
    says.lines.iter().rev().take(new).rev().cloned().collect()
}

#[test]
fn arcs_go_round_in_any_plane() {
    let mut m = homed(&[], "");
    let near = |is: f64, wanted: f64| assert!((is - wanted).abs() < 0.06, "{is} for {wanted}");
    let to = "G90\nG1 X100 Y100 Z40 F6000\n";
    let go = |m: &mut Machine, arc: &str| {
        ends(m, to);
        let (ended, [low, high]) = ends(m, arc);
        assert_eq!(ended, Some(Ended::Done), "{arc}");
        [low, high]
    };
    // Which way round these go is Klipper's.
    let [low, high] = go(&mut m, "G18\nG2 X120 Z40 I10 K0 F600\n");
    near(high[2], 50.0);
    near(low[2], 40.0);
    near(high[1] - low[1], 0.0);
    let [low, high] = go(&mut m, "G18\nG3 X120 Z40 Y106 I10 F600\n");
    near(high[2], 40.0);
    near(low[2], 30.0);
    near(high[1] - low[1], 6.0);
    let [low, high] = go(&mut m, "G19\nG2 Y120 Z40 J10 F600\n");
    near(high[2], 50.0);
    near(low[2], 40.0);
    near(high[0] - low[0], 0.0);
    // It is in no other plane with the next job.
    let [low, high] = go(&mut m, "G2 X120 Y100 I10 F600\n");
    near(high[1], 110.0);
    near(high[2] - low[2], 0.0);
    // What goes nowhere in its plane is no arc.
    for arc in ["G18\nG2 X120 Z40 J10\n", "G19\nG2 Y120 Z40 I10\n"] {
        ends(&mut m, to);
        let ended = ends(&mut m, arc).0;
        let refused = matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _)));
        assert!(refused, "{ended:?}");
    }
}

#[test]
fn no_more_is_pushed_than_the_settings_allow() {
    let too_much = |m: &mut Machine, line: &str| {
        let job = format!("SET_KINEMATIC_POSITION X=100 Y=100 Z=20\nM83\nG1 F600\n{line}\n");
        match ends(m, &job).0 {
            Some(Ended::Done) => false,
            Some(Ended::Failed(Trouble::TooMuch, _)) => true,
            ended => panic!("{line}: {ended:?}"),
        }
    };
    let cold = ("[extruder]\n", "[extruder]\nmin_extrude_temp: 0\n");
    let force = "\n[force_move]\nenable_force_move: True\n";
    let mut m = machine(&[("max_extrude_only_distance: 100.0", ""), cold], force);
    for line in ["G1 E180", "G1 X101 E2", "G1 E-80"] {
        assert!(!too_much(&mut m, line), "{line}");
    }
    // 0.64 mm² are 0.266 mm of filament for each millimetre.
    let limits = "[extruder]\nmin_extrude_temp: 0\nmax_extrude_cross_section: 0.64\n\
                  max_extrude_only_distance: 50\n";
    let other = ("max_extrude_only_distance: 100.0", "");
    let mut m = machine(&[other, ("[extruder]\n", limits)], force);
    for line in [
        "G1 E50",
        "G1 E-50",
        "G1 X110 E2.6",
        "G1 X100.1 E0.1",
        "G1 X110 E-20",
        "G2 X110 Y100 I5 E4.1",
        "G1 Z21 E40",
    ] {
        assert!(!too_much(&mut m, line), "{line}");
    }
    for line in [
        "G1 E50.1",
        "G1 E-50.1",
        "G1 X110 E2.7",
        "G1 X110 E-51",
        "G2 X110 Y100 I5 E4.3",
        "G1 Z21 E51",
    ] {
        assert!(too_much(&mut m, line), "{line}");
    }
}

#[test]
fn what_it_says_begins_as_is_wanted() {
    let text = "RESPOND MSG=a\nRESPOND PREFIX=ha MSG=b\nRESPOND TYPE=error MSG=c\nM118 d\n\
                RESPOND TYPE=echo MSG=e";
    let mut m = machine(&[], "");
    assert_eq!(said(&mut m, text), ["a", "ha b", "!! c", "d", "e"]);
    let mut m = machine(&[], "\n[respond]\ndefault_prefix: It says:\n");
    let all = said(&mut m, text);
    assert_eq!(all, ["It says: a", "ha b", "!! c", "It says: d", "e"]);
    let mut m = machine(&[], "\n[respond]\ndefault_type: error\n");
    assert_eq!(said(&mut m, "RESPOND MSG=a"), ["!! a"]);

    let mut m = machine(
        &[],
        "\n[temperature_sensor room]\nsensor_type: temperature_host\ngcode_id: C\n",
    );
    m.run(3000);
    let all = said(&mut m, "M105\nM115");
    assert!(
        all[0].contains("T0:") && all[0].contains(" C:45.0 /0.0"),
        "{all:?}"
    );
    assert!(all[1].contains("FIRMWARE_NAME:PrintSpool"), "{all:?}");
}

#[test]
fn a_button_has_to_be_held_for_as_long_as_it_says() {
    let button = "\n[gcode_button go]\npin: ^!gpio49\ndebounce_delay: 0.5\npress_gcode:\n RESPOND MSG=in\n\
                  release_gcode:\n RESPOND MSG=out\n";
    let mut m = machine(&[], button);
    m.run(1000);
    let presses = |m: &mut Machine, now: bool, ms: u32| {
        m.buttons[0] = now;
        m.run(ms);
        m.macros.says().lines.iter().cloned().collect::<Vec<_>>()
    };
    assert!(presses(&mut m, true, 300).is_empty());
    assert!(presses(&mut m, false, 700).is_empty());
    assert_eq!(presses(&mut m, true, 700), ["in"]);
    assert_eq!(presses(&mut m, false, 700), ["in", "out"]);
}

#[test]
fn the_head_goes_back_once_z_is_homed() {
    let probe = ("endstop_pin: ^PA7", "endstop_pin: probe:z_virtual_endstop");
    let none = (
        "position_endstop: 0.0\nposition_max: 250",
        "position_max: 250",
    );
    let at_end = |goes_back: &str| {
        let more = format!(
            "\n[probe]\npin: ^gpio8\nz_offset: 1.5\n[safe_z_home]\nhome_xy_position: 110, 110\n\
             z_hop: 10\nz_hop_speed: 15\nspeed: 150\n{goes_back}\n"
        );
        let mut m = machine(&[probe, none], &more);
        assert_eq!(
            ends(&mut m, "G28\nG90\nG1 X30 Y40 F6000\nG28 Z\nG4 P100\n").0,
            Some(Ended::Done)
        );
        let at = m.position();
        [at[0].round(), at[1].round()]
    };
    assert_eq!(at_end(""), [110.0, 110.0]);
    assert_eq!(at_end("move_to_previous: True"), [30.0, 40.0]);
}

#[test]
fn it_backs_off_as_fast_as_it_is_told() {
    let takes = |more: &str| {
        let mut m = machine(
            &[("homing_speed: 50", &format!("homing_speed: 50\n{more}"))],
            "",
        );
        let before = m.ms;
        assert_eq!(ends(&mut m, "G28 X\n").0, Some(Ended::Done));
        f64::from(m.ms - before) / 1000.0
    };
    // 5 mm at 2 mm/s instead of 50, and as far as it went past the switch.
    let more = takes("homing_retract_speed: 2") - takes("");
    assert!((2.4..3.8).contains(&more), "{more}");
}

#[test]
fn fans_do_what_is_said_when_all_is_stopped() {
    let fans = "\n[fan_generic a]\npin: gpio55\n[fan_generic b]\npin: gpio54\nshutdown_speed: 0.6\n\
                [controller_fan c]\npin: gpio56\nshutdown_speed: 0\n";
    let mut m = machine(&[], fans);
    assert!(m.errand("SET_FAN_SPEED FAN=a SPEED=1\nSET_FAN_SPEED FAN=b SPEED=0.2\n"));
    m.run(1000);
    let _ = m.controller.command(Command::Stop);
    m.run(1000);
    assert!(matches!(
        m.controller.status().state,
        State::Stopped(Fault::Pressed)
    ));
    println!("{:?}", m.outputs.slots);
    let on = |i: usize| format!("{:?}", m.outputs.slots[i]);
    assert!(on(1).contains("0.6"), "{}", on(1));
}
