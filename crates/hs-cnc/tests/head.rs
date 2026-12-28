// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings of a printer with a board on its print head, on a CAN bus.

use hs_cnc::{HeadPin, Settings, Why};

/// The Ender 3 V2 of Klipper's examples, as if it had such a board.
fn printer() -> String {
    let own = include_str!("ender3-v2.cfg");
    let mut out = String::from("[mcu EBB]\ncanbus_uuid: ef8cf24c2b30\n");
    let mut section = "";
    for line in own.lines() {
        if line.starts_with('[') {
            section = line.trim();
        }
        let key = line.split(':').next().unwrap_or("").trim();
        let pin = match (section, key) {
            ("[extruder]", "step_pin") => "EBB:PD0",
            ("[extruder]", "dir_pin") => "!EBB: PD1",
            ("[extruder]", "enable_pin") => "!EBB:PD2",
            ("[extruder]", "heater_pin") => "EBB:PB13",
            ("[extruder]", "sensor_pin") => "EBB:PA3",
            ("[fan]", "pin") => "EBB:PA0",
            ("[stepper_x]", "endstop_pin") => "^!EBB:PB6",
            _ => {
                out += &format!("{line}\n");
                continue;
            }
        };
        out += &format!("{key}: {pin}\n");
    }
    out + "\n[tmc2209 extruder]\nuart_pin: EBB:PB9\nrun_current: 0.65\nstealthchop_threshold: 0\n\
           [home_secure]\nfilament_path: 80\n"
}

fn read(from: &str, to: &str) -> Result<Settings, (String, String, Why)> {
    let text = printer();
    assert!(text.contains(from), "{from}\n{text}");
    Settings::read(&text.replace(from, to))
        .map_err(|e| (e.section.to_string(), e.key.to_string(), e.why))
}

#[test]
fn pins_of_the_head_are_its_own() {
    let head = read("", "").unwrap().head.unwrap();
    assert_eq!(head.uuid, [0xef, 0x8c, 0xf2, 0x4c, 0x2b, 0x30]);
    assert_eq!(head.step, HeadPin::new("PD0", 0, false).unwrap());
    assert_eq!(head.dir, HeadPin::new("PD1", 0, true).unwrap());
    assert_eq!(head.enable, HeadPin::new("PD2", 0, true));
    assert_eq!(head.fan, [HeadPin::new("PA0", 0, false), None]);
    assert_eq!(head.switches[0], HeadPin::new("PB6", 1, true));
    // Those of the other axes are on this chip.
    assert_eq!(head.switches[1..], [None; 4]);
    let heater = head.heater.unwrap();
    assert_eq!(heater.sensor, HeadPin::new("PA3", 0, false).unwrap());
    let [hot, cold] = heater.shares;
    assert!(0.0 < hot && hot < cold && cold < 1.0, "{hot} {cold}");
    let driver = head.driver.unwrap();
    assert_eq!((driver.run, driver.hold, driver.sense), (0.65, 2.0, 0.110));
    assert_eq!((driver.microsteps, driver.quiet_below), (16, Some(0.0)));
}

#[test]
fn a_printer_without_one_has_none() {
    let text = include_str!("ender3-v2.cfg");
    let s = Settings::read(&format!("{text}\n[home_secure]\nfilament_path: 80\n")).unwrap();
    assert_eq!(s.head, None);
    // Neither has one whose second board is not on a bus.
    let s = read("canbus_uuid: ef8cf24c2b30", "serial: /dev/serial1");
    assert_eq!(s.unwrap().head, None);
}

#[test]
fn what_it_cannot_do_is_said() {
    let wrong = |from: &str, to: &str, section: &str, key: &str, why: Why| {
        let got = read(from, to).map(|_| ());
        assert_eq!(got, Err((section.into(), key.into(), why)), "{to}");
    };
    use Why::{Clash, Missing, Number, Unsupported};
    for uuid in [
        "",
        "ef8cf24c2b3",
        "ef8cf24c2b301",
        "ef8cf24c2bxy",
        "ef8cf24c2b3é",
    ] {
        let got = read("ef8cf24c2b30", uuid).map(|_| ());
        assert!(got.is_err(), "{uuid}");
    }
    // Half of a motor here and half there.
    wrong("!EBB: PD1", "!PD1", "extruder", "dir_pin", Clash);
    wrong("EBB:PA3", "PA3", "extruder", "sensor_pin", Clash);
    // A motor here and the rest there.
    wrong(
        "step_pin: EBB:PD0",
        "step_pin: PD0",
        "fan",
        "pin",
        Unsupported,
    );
    // Two boards.
    let two = "pin: TWO:PA0\n[mcu TWO]\ncanbus_uuid: 112233445566\n[fan]";
    wrong("pin: EBB:PA0", two, "fan", "pin", Unsupported);
    wrong(
        "run_current: 0.65",
        "",
        "tmc2209 extruder",
        "run_current",
        Missing,
    );
    wrong(
        "run_current: 0.65",
        "run_current: 3",
        "tmc2209 extruder",
        "run_current",
        Number,
    );
    wrong(
        "[tmc2209 extruder]",
        "[tmc5160 extruder]",
        "tmc5160 extruder",
        "cs_pin",
        Unsupported,
    );
    let touch = "[bltouch]\nsensor_pin: EBB:PB8\ncontrol_pin: EBB:PB7\nz_offset: 1\n[home_secure]";
    wrong("[home_secure]", touch, "bltouch", "sensor_pin", Unsupported);
}
