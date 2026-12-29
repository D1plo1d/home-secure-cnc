// SPDX-License-Identifier: AGPL-3.0-or-later

//! What feels filament, if there is more than one of it, and what measures how thick it is.

use hs_cnc::{Ended, FilamentSensor, Reason, Settings, State};
use motion_sim::machine::Machine;

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");

const MANY: &str = "
[filament_switch_sensor spool]
switch_pin: ^gpio7
[filament_motion_sensor wheel]
switch_pin: ^gpio56
detection_length: 7
extruder: extruder
runout_gcode:
  RESPOND MSG=\"stuck\"
[filament_switch_sensor low]
switch_pin: !gpio57
pause_on_runout: False
event_delay: 5
runout_gcode:
  RESPOND MSG=\"soon\"
insert_gcode:
  RESPOND MSG=\"there\"
[gcode_macro ASK]
gcode:
  RESPOND MSG=\"{printer['filament_switch_sensor low'].filament_detected} {printer['filament_motion_sensor wheel'].filament_detected} {printer['filament_switch_sensor low'].enabled}\"
";

const THICK: &str = "
[hall_filament_width_sensor]
adc1: gpio54
adc2: gpio55
Cal_dia1: 1.50
Cal_dia2: 2.00
Raw_dia1: 9500
Raw_dia2: 10500
default_nominal_filament_diameter: 1.75
max_difference: 0.2
measurement_delay: 15
enable: true
min_diameter: 1.0
runout_gcode:
  RESPOND MSG=\"none\"
";

fn machine(more: &str) -> Machine {
    let text = format!("{PLAIN}{more}");
    let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut machine = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
    machine.set_macros(&text).unwrap();
    machine
}

fn said(machine: &Machine) -> Vec<String> {
    let says = machine.macros.says();
    says.lines.iter().map(ToString::to_string).collect()
}

/// Lays so many lines, each with 5 mm of filament.
fn lines(count: usize) -> String {
    let mut job = String::from("M109 S200\nG28\nM83\nG1 X20 Y20 Z1 F6000\n");
    for i in 0..count {
        job += &format!("G1 X{} E5 F1200\n", if i % 2 == 0 { 100 } else { 20 });
    }
    job
}

#[test]
fn each_of_them_counts() {
    let mut m = machine(MANY);
    let profile = Settings::read(&format!("{PLAIN}{MANY}")).unwrap().profile;
    assert_eq!(profile.sensor, FilamentSensor::Switch);
    assert_eq!(profile.feelers.iter().flatten().count(), 2);
    let (first, all) = (lines(14), lines(40));
    m.start(&(first.clone() + "ASK\n" + &all[first.len()..]));
    assert!(m.until(300, |m| m.controller.status().used > 12.0));
    // One that is to say so only.
    m.feels[1] = false;
    assert!(m.until(10, |m| !said(m).is_empty()));
    assert_eq!(said(&m), ["soon"]);
    assert_eq!(m.controller.status().state, State::Running);
    // It bounces, and nobody hears of that.
    m.feels[1] = true;
    m.run(500);
    m.feels[1] = false;
    m.run(500);
    assert_eq!(said(&m).len(), 1);
    assert!(m.until(60, |m| said(m).len() > 1));
    assert_eq!(said(&m)[1], "False True True");
    // What it is wound up by does not turn.
    m.feels[0] = false;
    assert!(m.until(60, |m| {
        m.controller.status().state == State::Waiting(Reason::Stuck)
    }));
    assert!(m.until(10, |m| said(m).len() > 2));
    assert_eq!(said(&m)[2], "stuck");
    m.run(6000);
    m.feels[1] = true;
    assert!(m.until(10, |m| said(m).len() > 3));
    assert_eq!(said(&m)[3], "there");
}

#[test]
fn one_of_them_is_switched_off() {
    let mut m = machine(MANY);
    let off = "SET_FILAMENT_SENSOR SENSOR=wheel ENABLE=0\nQUERY_FILAMENT_SENSOR SENSOR=wheel\n";
    m.start(&(off.to_string() + &lines(12)));
    m.feels[0] = false;
    assert!(m.finish(600));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert_eq!(said(&m), ["Filament Sensor wheel: filament detected"]);
    // The first is still looked at.
    m.start(&(off.to_string() + &lines(12)));
    assert!(m.until(300, |m| m.controller.status().used > 10.0));
    m.no_filament = true;
    assert!(m.until(60, |m| {
        m.controller.status().state == State::Waiting(Reason::RanOut)
    }));
}

#[test]
fn thinner_filament_is_pushed_further() {
    let mut m = machine(THICK);
    // 1.75 mm.
    m.thick = [0.5, 0.5];
    m.start(&(lines(20) + "QUERY_FILAMENT_WIDTH\nQUERY_RAW_FILAMENT_WIDTH\n"));
    assert!(m.until(300, |m| m.controller.status().used > 10.0));
    let flow = |m: &Machine| m.controller.status().thick.flow;
    assert!((flow(&m) - 1.0).abs() < 1e-6, "{}", flow(&m));
    // 1.70 mm, some way before the nozzle.
    m.thick = [0.49, 0.5];
    m.run(5000);
    assert!((flow(&m) - 1.0).abs() < 0.011, "{}", flow(&m));
    assert!(m.until(300, |m| m.controller.status().used > 60.0));
    assert!((flow(&m) - 1.06).abs() < 1e-6, "{}", flow(&m));
    assert!(m.finish(600));
    let all = said(&m);
    assert_eq!(
        all[0],
        "Filament diameter: 1.700 mm\nFilament state: present\nWidth sensor: ON\n\
         Flow compensation: ON"
    );
    assert_eq!(all[1], "ADC1=4900 ADC2=5000 RAW=9900");
    // There is none.
    m.start(&lines(40));
    assert!(m.until(300, |m| m.controller.status().used > 10.0));
    m.thick = [0.3, 0.3];
    assert!(m.until(60, |m| {
        m.controller.status().state == State::Waiting(Reason::RanOut)
    }));
    assert!(m.until(10, |m| said(m).len() > 2));
    assert_eq!(said(&m)[2], "none");
}

#[test]
fn how_thick_it_is_can_be_ignored() {
    let mut m = machine(THICK);
    m.thick = [0.49, 0.5];
    m.start(
        &("ENABLE_FILAMENT_WIDTH_SENSOR FLOW_COMPENSATION=0\nENABLE_FILAMENT_WIDTH_LOG\n"
            .to_string()
            + &lines(20)),
    );
    assert!(m.until(300, |m| m.controller.status().used > 60.0));
    assert_eq!(m.controller.status().thick.flow, 1.0);
    let all = said(&m);
    assert!(
        all.iter().any(|line| line == "Filament width:1.700"),
        "{all:?}"
    );
    m.controller.command(hs_cnc::Command::Cancel).unwrap();
    m.run(60_000);
    let mut m = machine(THICK);
    m.thick = [0.1, 0.1];
    m.start(&("DISABLE_FILAMENT_WIDTH_SENSOR\n".to_string() + &lines(12)));
    assert!(m.finish(600));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    assert_eq!(m.controller.status().thick.flow, 1.0);
}
