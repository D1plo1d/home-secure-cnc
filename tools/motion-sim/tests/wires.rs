// SPDX-License-Identifier: AGPL-3.0-or-later

//! DS18B20s: sensors that say how warm it is over one wire.

use hs_cnc::{Ended, Fault, HeatFault, Settings, State, Why};
use motion_sim::machine::Machine;

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");
const TWO: &str = "
[temperature_sensor room]
sensor_type: DS18B20
serial_no: 28-0316a2794f1b
sensor_mcu: rpi
sensor_pin: gpio56
min_temp: 0
max_temp: 60
[heater_generic chamber]
heater_pin: gpio57
sensor_type: DS18B20
serial_no: 28-000005e2fdc3
sensor_pin: gpio56
control: watermark
min_temp: 0
max_temp: 70
[verify_heater chamber]
check_gain_time: 120
";

fn machine(more: &str) -> Machine {
    let settings =
        Settings::read(&format!("{PLAIN}{more}")).unwrap_or_else(|why| panic!("{why:?}"));
    let mut m = Machine::new(settings.profile, [40.0, 60.0, 20.0]);
    m.wire(settings.wires);
    m
}

fn warm(m: &Machine, which: usize) -> f32 {
    m.controller.status().extras[which][0]
}

#[test]
fn two_on_one_wire_say_how_warm_it_is() {
    let mut m = machine(TWO);
    m.blocks[4].now = 31.3;
    // Nobody knows it at first, and that is no fault.
    m.run(700);
    assert_eq!(warm(&m, 0), 0.0);
    m.run(1500);
    let seen = m.wired[0].1.warm;
    assert!(
        (warm(&m, 0) - seen).abs() < 0.3,
        "{} and {seen}",
        warm(&m, 0)
    );
    assert!((warm(&m, 1) - 22.0).abs() < 0.3, "{}", warm(&m, 1));
    assert_eq!(m.controller.status().state, State::Idle);
}

#[test]
fn one_heats_a_chamber() {
    let mut m = machine(TWO);
    m.run(3000);
    m.start("SET_HEATER_TEMPERATURE HEATER=chamber TARGET=45\nTEMPERATURE_WAIT SENSOR=\"heater_generic chamber\" MINIMUM=43\n");
    assert!(m.finish(3000));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert!(m.blocks[5].now > 42.0, "{}", m.blocks[5].now);
}

#[test]
fn a_few_bad_readings_are_no_fault_and_more_are() {
    let mut m = machine(TWO);
    m.run(4000);
    m.wired[0].1.noise = true;
    m.run(4000);
    assert!(!m.wired[0].1.noise, "it was asked");
    assert_eq!(m.controller.status().state, State::Idle);
    // Four in a row may be, and its plug is put back.
    m.wired[0].1.there = false;
    m.run(9000);
    m.wired[0].1.there = true;
    m.run(6000);
    assert_eq!(m.controller.status().state, State::Idle);
    m.wired[0].1.there = false;
    m.run(20_000);
    let which = 4;
    assert_eq!(
        m.controller.status().state,
        State::Stopped(Fault::Heat(which, HeatFault::Sensor))
    );
}

#[test]
fn too_warm_is_a_fault() {
    let mut m = machine(TWO);
    m.run(4000);
    m.blocks[4].now = 150.0;
    m.run(6000);
    let state = m.controller.status().state;
    assert_eq!(state, State::Stopped(Fault::Heat(4, HeatFault::TooHot)));
}

/// What was switched on while it measured says 85 °C, as it does before it has measured anything.
#[test]
fn what_has_not_measured_is_not_believed() {
    let mut m = machine(TWO);
    for sensor in &mut m.wired {
        sensor.1.there = false;
    }
    m.run(500);
    for sensor in &mut m.wired {
        sensor.1.there = true;
    }
    m.run(2000);
    assert_eq!(warm(&m, 0), 0.0);
    m.run(3000);
    assert!((warm(&m, 0) - 22.0).abs() < 0.3);
}

#[test]
fn one_alone_needs_no_number() {
    let bed = PLAIN.find("[heater_bed]").unwrap();
    let end = bed + 1 + PLAIN[bed + 1..].find("\n[").unwrap();
    let text = format!(
        "{}[heater_bed]\nsensor_type: DS18B20\nserial_no: any\nsensor_pin: gpio49\nds18_report_time: 1\ncontrol: pid\npid_kp: 54\npid_ki: 0.77\npid_kd: 948\nmin_temp: 0\nmax_temp: 100\n{}",
        &PLAIN[..bed],
        &PLAIN[end..]
    );
    let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut m = Machine::new(settings.profile, [40.0, 60.0, 20.0]);
    m.wire(settings.wires);
    m.run(3000);
    m.start("M140 S60\nG4 S1500\n");
    let hottest = (0..1500).fold(0.0f32, |hottest, _| {
        m.run(1000);
        hottest.max(m.blocks[1].now)
    });
    assert!((m.blocks[1].now - 60.0).abs() < 2.0, "{}", m.blocks[1].now);
    assert!(hottest < 65.0, "{hottest}");
}

#[test]
fn what_makes_no_sense_is_refused() {
    let read = |from: &str, to: &str| {
        let text = format!("{PLAIN}{TWO}").replacen(from, to, 1);
        Settings::read(&text)
            .map(|_| ())
            .map_err(|wrong| (wrong.key, wrong.why))
    };
    for (from, to, wrong) in [
        (
            "serial_no: 28-0316a2794f1b\n",
            "",
            ("serial_no", Why::Missing),
        ),
        ("28-0316a2794f1b", "12345678", ("serial_no", Why::Number)),
        (
            "28-0316a2794f1b",
            "28-000005e2fdc3",
            ("serial_no", Why::Clash),
        ),
        ("28-0316a2794f1b", "any", ("serial_no", Why::Clash)),
        (
            "sensor_mcu: rpi\nsensor_pin: gpio56\n",
            "",
            ("sensor_pin", Why::Missing),
        ),
        (
            "sensor_pin: gpio56",
            "sensor_pin: gpio57",
            ("heater_pin", Why::Clash),
        ),
        (
            "sensor_pin: gpio56",
            "sensor_pin: gpio55",
            ("sensor_pin", Why::Unsupported),
        ),
        (
            "sensor_mcu: rpi",
            "ds18_report_time: 0.5",
            ("ds18_report_time", Why::Number),
        ),
    ] {
        assert_eq!(read(from, to), Err(wrong), "{from} {to}");
    }
    assert_eq!(read("sensor_pin: gpio56", "sensor_pin: gpio49"), Ok(()));
}
