// SPDX-License-Identifier: AGPL-3.0-or-later

//! A BLTouch whose pin does what it is told, or does not.

use hs_cnc::{Command, Ended, Fault, PinSays, Settings, State, Trouble};
use motion_sim::machine::Machine;

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");

fn machine(more: &str) -> Machine {
    let mut text = PLAIN.replace("endstop_pin: ^PA7", "endstop_pin: probe:z_virtual_endstop");
    text = text.replace(
        "position_endstop: 0.0\nposition_max: 250",
        "position_max: 250",
    );
    text += &format!(
        "\n[bltouch]\nsensor_pin: ^gpio8\ncontrol_pin: gpio9\nz_offset: 1.5\nx_offset: -30\n\
         y_offset: -10\nspeed: 5\n{more}\n[safe_z_home]\nhome_xy_position: 110, 110\nz_hop: 10\n"
    );
    let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut machine = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
    machine.set_macros(&text).unwrap();
    machine
}

/// How often it was told each, one after the other.
fn told(machine: &mut Machine, job: &str) -> Vec<PinSays> {
    let mut all = Vec::new();
    machine.start(job);
    while machine.controller.status().job {
        machine.step();
        let says = machine.outputs.pin_says;
        if let Some(says) = says.filter(|says| all.last() != Some(says)) {
            all.push(says);
        }
        assert!(machine.ms < 600_000, "{:?}", machine.controller.status());
    }
    all
}

#[test]
fn it_is_told_what_klipper_tells_it() {
    use PinSays::{Drain, In, Out, Reset, Store, Touch};
    let mut m = machine("");
    let all = told(&mut m, "G28\nPROBE\n");
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    // It is looked at once whether it is well. Z touches twice, and the probe once more.
    assert_eq!(all, [In, Touch, Out, In, Out, In, Out, In]);
    let all = told(
        &mut m,
        "BLTOUCH_DEBUG COMMAND=reset\nBLTOUCH_DEBUG COMMAND=touch_mode\nBLTOUCH_DEBUG\n",
    );
    assert_eq!(all, [In, Reset, Touch]);
    let says = &m.macros.says().lines;
    assert_eq!(says[0], "Sending BLTOUCH_DEBUG COMMAND=reset");
    assert!(says[2].starts_with("BLTouch commands: output_mode_store, pin_down, pin_up, reset"));
    let all = told(&mut m, "BLTOUCH_STORE MODE=OD\n");
    assert_eq!(all, [Out, Drain, Store, Drain, In]);
    // Its pin stays out between two times.
    let mut m = machine("stow_on_each_sample: False\nset_output_mode: OD\nsamples: 3\n");
    m.run(20);
    assert_eq!(m.outputs.pin_says, Some(Drain));
    m.run(3000);
    m.start("G28\n");
    assert!(m.finish(60));
    m.pin_stays = true;
    let all = told(&mut m, "PROBE\n");
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert_eq!(all, [In, Out, In]);
}

#[test]
fn a_pin_that_does_not_move_is_noticed() {
    let mut m = machine("");
    m.pin_hangs = true;
    m.controller.command(Command::Home([true; 3])).unwrap();
    m.run(60_000);
    assert_eq!(m.controller.status().state, State::Stopped(Fault::Pin));
    // Its wire is off: it never says that it is pressed.
    let mut m = machine("");
    m.pin_is_off = true;
    m.controller.command(Command::Home([true; 3])).unwrap();
    m.run(60_000);
    assert_eq!(m.controller.status().state, State::Stopped(Fault::Pin));
    // In the middle of a job it is the job that ends.
    let mut m = machine("");
    m.start("G28\nPROBE\nG4 P20000\nPROBE\n");
    assert!(m.until(300, |m| m.controller.status().tells > 0));
    m.run(5000);
    m.pin_hangs = true;
    assert!(m.until(60, |m| !m.controller.status().job));
    let ended = m.controller.status().ended;
    let state = m.controller.status().state;
    let is_it = matches!(ended, Some(Ended::Failed(Trouble::Pressed, _)));
    assert!(is_it, "{ended:?} {state:?}");
}
