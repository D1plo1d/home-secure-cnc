// SPDX-License-Identifier: AGPL-3.0-or-later

//! A tenth of a millimetre deep into copper that is not flat: the tool feels it first, as the
//! G-code for a circuit board asks for.

use hs_cnc::{Command, Ended, Kind, Reason, Settings, State, Trouble};
use motion_sim::machine::Machine;

const ROUTER: &str = "
[printer]
kinematics: cartesian
max_velocity: 50
max_accel: 500
max_z_velocity: 15
max_z_accel: 100
[stepper_x]
rotation_distance: 4
microsteps: 16
position_max: 200
position_endstop: 0
endstop_pin: ^!
[stepper_y]
rotation_distance: 4
microsteps: 16
position_max: 150
position_endstop: 0
endstop_pin: ^!
[stepper_z]
rotation_distance: 4
microsteps: 16
position_min: -45
position_max: 0
position_endstop: 0
homing_positive_dir: true
endstop_pin: ^!
[spindle]
max_speed: 24000
";
/// Where the corner of the stock is.
const ZERO: [f64; 2] = [40.0, 30.0];

/// It bulges in the middle, and one side is higher.
fn front(x: f64, y: f64) -> f64 {
    let [x, y] = [x - ZERO[0], y - ZERO[1]];
    -30.0 + 0.25 * (x / 60.0) + 0.3 * (1.0 - ((x - 30.0).powi(2) + (y - 20.0).powi(2)) / 1300.0)
}

/// Turned over, and pushed down unevenly.
fn back(x: f64, y: f64) -> f64 {
    front(2.0 * ZERO[0] + 60.0 - x, y) - 0.35 + 0.2 * ((y - ZERO[1]) / 40.0)
}

/// To and fro over 60 by 40 mm, a tenth of a millimetre deep.
fn lines() -> String {
    let rows = (0..8).map(|k| {
        let (y, [a, b]) = (3 + 5 * k, if k % 2 == 0 { [3, 57] } else { [57, 3] });
        format!("G0 X{a} Y{y}\nG0 Z0.5\nG1 Z-0.1 F200\nG1 X{b} F1500\nG0 Z4\n")
    });
    rows.collect()
}

const FEEL: &str = "BED_MESH_CALIBRATE MESH_MIN=3,3 MESH_MAX=57,37 PROBE_COUNT=7,7\n";

/// Brings the tool to so high above the corner, up first.
fn go(machine: &mut Machine, z: f64) {
    for k in 0..3 {
        let at = machine.position();
        let by = [
            [0.0, 0.0, -10.0 - at[2]],
            [ZERO[0] - at[0], ZERO[1] - at[1], 0.0],
            [0.0, 0.0, z - at[2]],
        ];
        let by = by[k].map(|v| v as f32);
        machine.controller.command(Command::Jog(by, 40.0)).unwrap();
        machine.run(100);
        assert!(machine.until(60, |m| !m.controller.status().moving));
    }
}

/// A machine whose tool is over the corner of the stock, and touched off a plate of 10 mm there,
/// or almost.
fn router(off: f64) -> Machine {
    let profile = Settings::read(ROUTER).unwrap().profile;
    let mut machine = Machine::new(profile, [100.0, 60.0, -10.0]);
    machine.stock = Some(front);
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.finish(60));
    go(&mut machine, front(ZERO[0], ZERO[1]) + off);
    machine
        .controller
        .command(Command::Zero([true; 3]))
        .unwrap();
    machine
}

/// Goes on for as long as `goes`, and returns how deep the tool was in the copper, wherever it was in it.
fn cut(machine: &mut Machine, goes: impl Fn(&State) -> bool) -> Vec<f64> {
    let mut out = Vec::new();
    while goes(&machine.controller.status().state) {
        machine.step();
        let [x, y, z, _] = machine.position();
        let status = machine.controller.status();
        let depth = machine.stock.unwrap()(x, y) - z;
        if status.spindle == 0.0 {
            // It turns only once it has felt all of it, and touches it no harder than that takes.
            assert!(depth < 0.04, "{depth} at {x}, {y}");
        } else if depth > 0.0 && (x - ZERO[0] - 30.0).abs() < 26.0 {
            out.push(depth);
        }
        assert!(machine.ms < 900_000);
    }
    out
}

fn is_a_tenth(depths: &[f64]) {
    // Going down and up is not counted: that is at the ends.
    let [low, high] = [f64::min, f64::max].map(|f| depths.iter().copied().reduce(f).unwrap());
    assert!(
        depths.len() > 10_000 && low > 0.07 && high < 0.13,
        "{low} to {high}"
    );
}

#[test]
fn copper_that_is_uneven_is_cut_as_deep_everywhere() {
    let mut machine = router(0.0);
    assert_eq!(machine.controller.status().tool, Kind::Mill);
    machine.start(&format!(
        "G21\nG90\nG0 Z4\n{FEEL}M3 S20000\n{0}M5\nM6 T2\nG0 Z4\n{FEEL}M3 S20000\n{0}M5\nM30\n",
        lines()
    ));
    is_a_tenth(&cut(&mut machine, |s| {
        *s != State::Waiting(Reason::Tool(2))
    }));
    // The stock is turned over, and whoever touches it off is a little wrong.
    machine.stock = Some(back);
    go(&mut machine, back(ZERO[0], ZERO[1]) + 0.15);
    machine
        .controller
        .command(Command::Zero([false, false, true]))
        .unwrap();
    machine.controller.command(Command::Resume).unwrap();
    is_a_tenth(&cut(&mut machine, |s| *s != State::Idle));
    let status = machine.controller.status();
    assert_eq!((status.ended, status.bed), (Some(Ended::Done), None));
    assert_eq!(machine.motors.bad_pulses, 0);
}

#[test]
fn without_its_clip_the_tool_stops_soon() {
    let mut machine = router(0.0);
    machine.stock = None;
    machine.start(&format!("G0 Z4\n{FEEL}M3 S20000\n{}M30\n", lines()));
    let mut low = f64::MAX;
    while machine.controller.status().state != State::Idle {
        machine.step();
        assert_eq!(machine.controller.status().spindle, 0.0);
        low = low.min(machine.position()[2] - front(ZERO[0], ZERO[1]));
        assert!(machine.ms < 200_000);
    }
    assert!(low > -1.05, "{low}");
    let ended = machine.controller.status().ended;
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::NoTouch, _))),
        "{ended:?}"
    );
}

#[test]
fn it_says_how_large_the_stock_is() {
    let mut machine = router(0.0);
    machine.start("G0 Z4\nBED_MESH_CALIBRATE\nM30\n");
    assert!(machine.finish(60));
    let ended = machine.controller.status().ended;
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _))),
        "{ended:?}"
    );
}
