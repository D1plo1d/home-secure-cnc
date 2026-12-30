// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a machine has besides what all have: more fans, pins, lights, servos, a chamber's
//! heater and sensors (`hs_cnc::Extras`).

use hs_cnc::{
    Command, Ended, Extras, Fault, HeatFault, Level, Refusal, Settings, State, Status, Trouble, Why,
};
use motion_sim::machine::{CHIP_TEMP, Machine};

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");

const MORE: &str = "
[fan_generic exhaust]
pin: gpio56
kick_start_time: 0
[output_pin lamp]
pin: !gpio57
pwm: true
scale: 100
value: 20
shutdown_value: 0
[heater_generic chamber]
heater_pin: gpio7
sensor_type: Generic 3950
sensor_pin: gpio54
control: watermark
min_temp: 0
max_temp: 70
[verify_heater chamber]
check_gain_time: 120
[controller_fan board]
pin: gpio9
kick_start_time: 0
idle_timeout: 5
idle_speed: 0.4
[temperature_fan chip]
pin: gpio8
sensor_type: temperature_mcu
control: watermark
min_temp: 0
max_temp: 90
target_temp: 40
[temperature_sensor room]
sensor_type: Generic 3950
sensor_pin: gpio55
[servo flap]
pin: gpio1
initial_angle: 90
[neopixel strip]
pin: gpio42
chain_count: 4
color_order: GRBW
initial_RED: 0.5
[output_pin valve]
pin: gpio49
";

fn settings(more: &str) -> Settings {
    let text = format!("{PLAIN}{more}");
    Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"))
}

fn machine() -> Machine {
    Machine::new(settings(MORE).profile, [100.0, 100.0, 20.0])
}

/// What the pin does that something has.
fn pin(machine: &Machine, extras: &Extras, number: u8) -> Level {
    let slot = extras
        .slots
        .iter()
        .position(|slot| slot.is_some_and(|slot| slot.pins == 1 << number));
    machine.outputs.slots[slot.expect("it is given something to do")]
}

fn says(status: &Status, at: usize) -> f32 {
    status.extras[at][0]
}

fn ended(machine: &mut Machine, job: &str) -> Option<Ended> {
    machine.start(job);
    assert!(machine.finish(3000), "{job}");
    machine.controller.status().ended
}

#[test]
fn a_job_can_have_them_all_do_something() {
    let extras = settings(MORE).profile.extras;
    let mut machine = machine();
    machine.run(500);
    // As they are at first.
    assert_eq!(pin(&machine, &extras, 56).share, 0.0);
    assert_eq!(pin(&machine, &extras, 57).share, 0.2);
    let slot = extras.slots.iter().flatten().find(|s| s.pins == 1 << 57);
    assert_eq!(slot.unwrap().inverted, 1 << 57);
    assert!((pin(&machine, &extras, 1).share * 20.0 - 1.5).abs() < 1e-4);
    assert_eq!(machine.colours.len(), 1);
    assert_eq!(machine.colours[0].1.colour, [128, 0, 0, 0]);

    let job = "G28\nG1 X10 Y10 F6000\nG1 X100 F600\nSET_FAN_SPEED FAN=exhaust SPEED=0.7\n\
               SET_PIN PIN=lamp VALUE=55\nSET_SERVO SERVO=flap ANGLE=0\nSET_PIN PIN=valve VALUE=1\n\
               SET_LED LED=strip INDEX=2 GREEN=1 TRANSMIT=0\nSET_LED LED=strip BLUE=0.2\nG1 X110\n";
    machine.start(job);
    assert!(machine.until(200, |m| pin(m, &extras, 56).share > 0.0));
    // When the head is there, and no sooner.
    let x = machine.position()[0];
    assert!((99.7..103.0).contains(&x), "{x}");
    assert_eq!(pin(&machine, &extras, 56).share, 0.7);
    assert_eq!(pin(&machine, &extras, 57).share, 0.55);
    assert!((pin(&machine, &extras, 1).share * 20.0 - 1.0).abs() < 1e-4);
    assert_eq!(pin(&machine, &extras, 49).share, 1.0);
    let told: Vec<_> = machine.colours[1..].iter().map(|(_, told)| told).collect();
    assert_eq!(
        [told[0].light, told[1].light],
        [2, 0],
        "{told:?} are the two"
    );
    assert_eq!([told[0].shows, told[1].shows], [false, true]);
    assert_eq!(told[1].colour, [0, 0, 51, 0]);
    assert!(machine.finish(100));
    // They stay as they are after it, as with Klipper.
    let status = machine.controller.status();
    assert_eq!(says(&status, 0), 0.7);
    assert!((says(&status, 1) - 55.0).abs() < 1e-3);
}

#[test]
fn what_makes_no_sense_ends_the_job() {
    let mut machine = machine();
    for (line, trouble) in [
        ("SET_PIN PIN=lamp VALUE=101", Trouble::CannotDo),
        ("SET_PIN PIN=lamp", Trouble::Unreadable),
        ("SET_PIN PIN=valve VALUE=0.5", Trouble::CannotDo),
        ("SET_PIN PIN=nothing VALUE=1", Trouble::CannotDo),
        ("SET_FAN_SPEED FAN=board SPEED=1", Trouble::CannotDo),
        ("SET_SERVO SERVO=flap", Trouble::Unreadable),
        ("SET_LED LED=strip INDEX=5 RED=1", Trouble::CannotDo),
        ("SET_LED LED=strip RED=2", Trouble::CannotDo),
        (
            "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chip TARGET=95",
            Trouble::CannotDo,
        ),
        (
            "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=80",
            Trouble::TooHot,
        ),
        (
            "SET_HEATER_TEMPERATURE HEATER=room TARGET=30",
            Trouble::CannotDo,
        ),
        ("TEMPERATURE_WAIT SENSOR=room MINIMUM=30", Trouble::CannotDo),
    ] {
        let failed = Some(Ended::Failed(trouble, 1));
        assert_eq!(ended(&mut machine, &format!("{line}\n")), failed, "{line}");
    }
    // Without any servo or light nobody knows the command, as with Klipper.
    let mut bare = Machine::new(settings("").profile, [100.0, 100.0, 20.0]);
    let done = Some(Ended::Done);
    for line in ["SET_SERVO SERVO=flap ANGLE=1", "SET_LED LED=strip RED=1"] {
        assert_eq!(ended(&mut bare, &format!("{line}\n")), done, "{line}");
    }
}

#[test]
fn a_chamber_gets_warm() {
    let extras = settings(MORE).profile.extras;
    let mut machine = machine();
    let job = "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=45\n\
               TEMPERATURE_WAIT SENSOR=\"heater_generic chamber\" MINIMUM=44\nG4 P100\n\
               TEMPERATURE_WAIT SENSOR=\"temperature_sensor room\" MAXIMUM=30\n";
    machine.start(job);
    machine.run(5000);
    assert_eq!(pin(&machine, &extras, 7).share, 1.0);
    assert_eq!(machine.controller.status().extras[2][1], 45.0);
    assert!(machine.finish(3000));
    assert!(machine.blocks[2].now > 43.0, "{}", machine.blocks[2].now);
    // Off with the job, as the others are.
    machine.run(300);
    assert_eq!(pin(&machine, &extras, 7).share, 0.0);

    machine
        .controller
        .command(Command::Set(2, [50.0, 0.0, 0.0, 0.0]))
        .unwrap();
    machine.run(500);
    assert_eq!(pin(&machine, &extras, 7).share, 1.0);
    let hot = machine
        .controller
        .command(Command::Set(2, [71.0, 0.0, 0.0, 0.0]));
    assert_eq!(hot, Err(Refusal::TooHot));
    // Its heater comes loose.
    machine.blocks[2] = hs_cnc::Block::new(0.0, 0.01);
    assert!(machine.until(400, |m| m.controller.status().state != State::Idle));
    let fault = Fault::Heat(2, HeatFault::NotHeating);
    assert_eq!(machine.controller.status().state, State::Stopped(fault));
    machine.run(200);
    // Everything goes to what it is to be then: fans that cool go on, the rest is off.
    for (number, share) in [
        (56, 0.0),
        (57, 0.0),
        (7, 0.0),
        (1, 0.0),
        (49, 0.0),
        (9, 1.0),
    ] {
        assert_eq!(pin(&machine, &extras, number).share, share, "{number}");
    }
}

#[test]
fn fans_that_go_by_themselves() {
    let extras = settings(MORE).profile.extras;
    let mut machine = machine();
    machine.run(1000);
    // The chip is at 45 °C, and is to be at 40 °C.
    assert_eq!(pin(&machine, &extras, 8).share, 1.0);
    assert_eq!(CHIP_TEMP, 45.0);
    assert_eq!(pin(&machine, &extras, 9).share, 0.0);
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    machine.run(500);
    assert_eq!(pin(&machine, &extras, 9).share, 1.0);
    assert!(machine.finish(100));
    // The motors hold.
    machine.run(10_000);
    assert_eq!(pin(&machine, &extras, 9).share, 1.0);
    machine.start("M84\nG4 P20000\n");
    machine.run(2_000);
    assert_eq!(pin(&machine, &extras, 9).share, 0.4);
    machine.run(5_000);
    assert_eq!(pin(&machine, &extras, 9).share, 0.0);
    assert!(machine.finish(100));

    machine
        .controller
        .command(Command::Set(4, [60.0, 0.0, 0.0, 0.0]))
        .unwrap();
    machine.run(500);
    assert_eq!(pin(&machine, &extras, 8).share, 0.0);
}

#[test]
fn a_sensor_that_cuts_out_now_and_then_is_counted() {
    let mut machine = machine();
    machine.start("M104 S200\nG4 P30000\n");
    machine.run(3000);
    for times in 1..=5 {
        machine.sensor = false;
        machine.run(600);
        machine.sensor = true;
        machine.run(900);
        assert_eq!(machine.controller.status().glitches[0], times);
    }
    assert!(machine.finish(100));
    let status = machine.controller.status();
    assert_eq!(status.ended, Some(Ended::Done));
    assert_eq!(status.glitches[0], 5);
    assert!(status.glitches[1..].iter().all(|count| *count == 0));
    // The next job begins from nothing.
    machine.start("G4 P100\n");
    assert!(machine.finish(100));
    assert_eq!(machine.controller.status().glitches[0], 0);
    // One that is gone for good is a fault, as ever.
    machine.sensor = false;
    machine.run(2000);
    let fault = Fault::Heat(0, HeatFault::Sensor);
    assert_eq!(machine.controller.status().state, State::Stopped(fault));
}

#[test]
fn settings_that_do_not_go_together_are_refused() {
    let wrong = |more: &str| Settings::read(&format!("{PLAIN}{more}")).unwrap_err();
    for (more, key, why) in [
        ("[output_pin a]\npin: PA5\n", "pin", Why::Unsupported),
        ("[output_pin a]\n", "pin", Why::Missing),
        (
            "[output_pin a]\npin: gpio56\n[fan_generic b]\npin: gpio56\n",
            "pin",
            Why::Clash,
        ),
        ("[output_pin a]\npin: gpio12\n", "pin", Why::Unsupported),
        // What feels the bed has it already, and there a thermistor is.
        (
            "[probe]\npin: ^x\nz_offset: 1\n[output_pin a]\npin: gpio8\n",
            "pin",
            Why::Clash,
        ),
        (
            "[temperature_sensor b]\nsensor_type: Generic 3950\nsensor_pin: gpio54\n\
             [output_pin a]\npin: gpio54\n",
            "pin",
            Why::Clash,
        ),
        (
            "[temperature_sensor a]\nsensor_type: Generic 3950\nsensor_pin: gpio56\n",
            "sensor_pin",
            Why::Unsupported,
        ),
        (
            "[neopixel a]\npin: gpio42\ncolor_order: GGB\n",
            "color_order",
            Why::Unsupported,
        ),
        (
            "[fan_generic b]\npin: gpio56\nmax_power: 2\n",
            "max_power",
            Why::Number,
        ),
    ] {
        let wrong = wrong(more);
        assert_eq!((wrong.key, wrong.why), (key, why), "{more}");
    }
    // Several pins that do the same, and one that is always on.
    let more = "[multi_pin both]\npins: gpio56, !gpio57\n[fan_generic a]\npin: multi_pin:both\n\
                [static_digital_output on]\npins: gpio7, !gpio9\n[heater_fan bed]\n\
                pin: gpio8\nheater: heater_bed\nheater_temp: 40\n";
    let profile = settings(more).profile;
    let [fan, always, bed, ..] = profile
        .extras
        .slots
        .map(|slot| slot.map(|s| (s.pins, s.inverted)));
    assert_eq!(fan, Some((1 << 56 | 1 << 57, 1 << 57)));
    assert!([always, bed].contains(&Some((1 << 7 | 1 << 9, 1 << 9))));
    let mut machine = Machine::new(profile, [100.0, 100.0, 20.0]);
    machine.run(300);
    assert_eq!(pin(&machine, &profile.extras, 8).share, 0.0);
    machine.controller.command(Command::Heat(1, 60.0)).unwrap();
    machine.run(300);
    assert_eq!(pin(&machine, &profile.extras, 8).share, 1.0);
}

/// What asks how something stands, and what somebody presses.
#[test]
fn it_says_what_is_pressed() {
    let more = "
[gcode_button lamp]
pin: ^!gpio49
press_gcode:
  SET_PIN PIN=lamp VALUE=1
  RESPOND MSG=\"on {printer['gcode_button lamp'].state}\"
release_gcode: SET_PIN PIN=lamp VALUE=0
[output_pin lamp]
pin: gpio57
[gcode_macro ASK]
gcode:
  G1 X50 F3000
  QUERY_ENDSTOPS
  G1 X0
  QUERY_ENDSTOPS
  AFTER
[gcode_macro AFTER]
gcode:
  RESPOND MSG=\"{printer.query_endstops.last_query.x}\"
  QUERY_BUTTON BUTTON=lamp
";
    let settings = settings(more);
    let extras = settings.profile.extras;
    let mut m = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
    m.set_macros(&format!("{PLAIN}{more}")).unwrap();
    assert_eq!(ended(&mut m, "G28\nASK\n"), Some(Ended::Done));
    let said: Vec<&str> = m.macros.says().lines.iter().map(|line| &**line).collect();
    // Its switches are where zero is.
    let wanted = [
        "x:open y:TRIGGERED z:TRIGGERED",
        "x:TRIGGERED y:TRIGGERED z:TRIGGERED",
        "1",
        "lamp: RELEASED",
    ];
    assert_eq!(said, wanted);
    m.buttons[0] = true;
    m.run(500);
    assert_eq!(pin(&m, &extras, 57).share, 1.0);
    assert_eq!(m.macros.says().lines.back().unwrap(), "on PRESSED");
    m.buttons[0] = false;
    m.run(500);
    assert_eq!(pin(&m, &extras, 57).share, 0.0);
    // There are pins that only measure.
    let wrong = format!("{PLAIN}{more}").replace("gpio49", "gpio54");
    let why = Settings::read(&wrong).unwrap_err();
    assert_eq!((why.section, why.key), ("gcode_button", "pin"));
}

/// What macros ask of filament sensors, and switch off while they take filament out.
#[test]
fn a_filament_sensor_is_switched_off() {
    let more = "
[firmware_retraction]
[filament_switch_sensor end]
switch_pin: gpio4
[gcode_macro ASK]
gcode:
  RESPOND MSG=\"{printer['filament_switch_sensor end'].enabled}\"
  RESPOND MSG=\"{printer.print_stats.info.current_layer}\"
";
    let run = |enable: &str| {
        let settings = settings(more);
        let mut m = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
        m.set_macros(&format!("{PLAIN}{more}")).unwrap();
        let lay = "G1 X50 E10 F600\nG1 X10 E20\nG0 Z20\nG1 X50 E30\nG1 X10 E40\nG0 Z30\n";
        let job = format!(
            "G28\nSET_PRINT_STATS_INFO TOTAL_LAYER=5\nSET_PRINT_STATS_INFO CURRENT_LAYER=7\n\
             SET_FILAMENT_SENSOR SENSOR=end ENABLE={enable}\nASK\n\
             QUERY_FILAMENT_SENSOR SENSOR=end\nGET_RETRACTION\nM109 S200\nG90\nM82\nG92 E0\n\
             {lay}G1 X100 F1200\nG1 X10\n"
        );
        m.no_filament = true;
        m.start(&job);
        assert!(m.until(600, |m| {
            let status = m.controller.status();
            matches!(status.state, State::Waiting(_)) || !status.job
        }));
        let said = m.macros.says().lines.iter().map(ToString::to_string);
        (m.controller.status().state, said.collect::<Vec<_>>())
    };
    let (state, said) = run("0");
    assert_eq!(state, State::Idle);
    assert_eq!(said[..2], ["False", "5"]);
    assert_eq!(said[2], "Filament Sensor end: filament not detected");
    assert!(said[3].starts_with("RETRACT_LENGTH=0.00000 RETRACT_SPEED=20.00000"));
    assert!(matches!(run("1").0, State::Waiting(_)));
    // One that is called something else is not there, but for what the app calls it.
    let ends = |own: &str| {
        let more = format!("[filament_switch_sensor {own}]\nswitch_pin: gpio4\n");
        let mut m = Machine::new(settings(&more).profile, [100.0, 100.0, 20.0]);
        m.set_macros(&format!(
            "{PLAIN}{more}[gcode_macro NONE]\ngcode:\n  M400\n"
        ))
        .unwrap();
        ended(&mut m, "SET_FILAMENT_SENSOR SENSOR=encoder ENABLE=0\n")
    };
    assert_eq!(ends("filament"), Some(Ended::Done));
    assert!(matches!(
        ends("other"),
        Some(Ended::Failed(Trouble::Macro, _))
    ));
}

/// `[homing_heaters]`: what is said to be is off while it looks for its switches, and on again.
#[test]
fn heaters_are_off_while_it_homes() {
    let run = |more: &str| {
        let mut m = Machine::new(settings(more).profile, [100.0, 100.0, 20.0]);
        m.start("M104 S200\nM140 S60\nG4 P3000\nG28\nG4 P3000\n");
        let mut with = [[0; 2]; 2];
        while m.controller.status().job {
            m.step();
            let seeks = usize::from(m.controller.is_seeking());
            // What it was asked for stays so.
            if seeks == 1 {
                assert_eq!(m.controller.status().heat_target, [200.0, 60.0]);
            }
            for i in 0..2 {
                with[seeks][i] += usize::from(m.outputs.heat[i] > 0.0);
            }
        }
        assert_eq!(m.controller.status().ended, Some(Ended::Done));
        with
    };
    let [before, seeks] = run("");
    assert!(before.iter().chain(&seeks).all(|times| *times > 2000));
    let [after, seeks] = run("[homing_heaters]\n");
    // Up to a tick late.
    assert!(seeks.iter().all(|times| *times < 1000) && after.iter().all(|times| *times > 2000));
    let [_, seeks] =
        run("[homing_heaters]\nheaters: heater_bed\nsteppers: stepper_x, stepper_y, stepper_z\n");
    assert!(seeks[0] > 2000 && seeks[1] < 1000);
    let [_, only_x] = run("[homing_heaters]\nsteppers: stepper_x\n");
    assert!(only_x[0] > 1000);
    let wrong = format!("{PLAIN}[homing_heaters]\nheaters: heater_generic none\n");
    assert!(Settings::read(&wrong).is_err());
}

/// A sensor that is made of others, `temperature_combined`, and stops everything if those are too
/// far apart.
#[test]
fn one_sensor_is_made_of_several() {
    let with = |takes: &str| {
        format!(
            "[temperature_sensor room]\nsensor_type: Generic 3950\nsensor_pin: gpio55\n\
             [temperature_sensor all]\nsensor_type: temperature_combined\n\
             sensor_list: temperature_sensor room, extruder\ncombination_method: {takes}\n\
             maximum_deviation: 60\n"
        )
    };
    let wanted = [("min", 40.0), ("max", 80.0), ("mean", 60.0)];
    for (takes, wanted) in wanted {
        let mut m = Machine::new(settings(&with(takes)).profile, [100.0, 100.0, 20.0]);
        let all = |m: &Machine| says(&m.controller.status(), 1);
        for _ in 0..20 {
            m.blocks[0].set(80.0);
            m.blocks[3].set(40.0);
            m.run(200);
        }
        assert!((all(&m) - wanted).abs() < 1.5, "{takes} {}", all(&m));
        // One that is much hotter than the other.
        m.blocks[0].set(150.0);
        m.run(5000);
        assert!(matches!(
            m.controller.status().state,
            State::Stopped(Fault::Heat(..))
        ));
    }
    for wrong in [
        "maximum_deviation: 60",
        "combination_method: min",
        "temperature_sensor room, ",
    ] {
        let text = format!("{PLAIN}{}", with("min"));
        let text = match wrong.strip_suffix(", ") {
            Some(_) => text.replace(wrong, "temperature_sensor gone, "),
            None => text.replace(wrong, ""),
        };
        assert!(Settings::read(&text).is_err(), "{wrong}");
    }
}
