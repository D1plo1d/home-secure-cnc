// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings of printers with boards of their own.

use hs_boards::{At, Pin, Wired, Wires, Wiring};
use hs_cnc::{Does, Why};

/// The Ender 3 V2 of Klipper's examples, as if it had such a board.
fn printer() -> String {
    let own = include_str!("../../hs-cnc/tests/ender3-v2.cfg");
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

type Read = Result<Wiring, (String, String, Why)>;

fn read_text(text: &str) -> Read {
    let mut out = None;
    let read = Wiring::read(text, &mut out).map(|(_, wiring)| wiring);
    read.map_err(|e| (e.section.to_string(), e.key.to_string(), e.why))
}

fn read(from: &str, to: &str) -> Read {
    let text = printer();
    assert!(text.contains(from), "{from}\n{text}");
    read_text(&text.replace(from, to))
}

fn pin(name: &str, pull: i8, inverted: bool) -> Pin {
    Pin {
        name: name.into(),
        pull,
        inverted,
    }
}

fn on(board: &Wired, does: impl Fn(&Does) -> bool) -> Vec<Pin> {
    let jobs = board.jobs.iter().filter(|job| does(&job.does));
    jobs.map(|job| job.pin.clone()).collect()
}

#[test]
fn pins_of_the_head_are_its_own() {
    let wiring = read("", "").unwrap();
    let [head] = &wiring.boards[..] else { panic!() };
    assert_eq!(head.at, At::Can([0xef, 0x8c, 0xf2, 0x4c, 0x2b, 0x30]));
    let [motor] = &head.motors[..] else { panic!() };
    assert_eq!((motor.axis, motor.number), (3, 3));
    assert_eq!(motor.step, pin("PD0", 0, false));
    assert_eq!(motor.dir, pin("PD1", 0, true));
    assert_eq!(motor.enable, Some(pin("PD2", 0, true)));
    assert_eq!(on(head, |does| *does == Does::Fan), [pin("PA0", 0, false)]);
    // Those of the other axes are on this chip.
    let switches = on(head, |does| matches!(does, Does::Feels(_)));
    assert_eq!(switches, [pin("PB6", 1, true)]);
    let sensor = head.jobs.iter().find_map(|job| match job.does {
        Does::Reads(0, shares) => Some((shares, job.pin.clone())),
        _ => None,
    });
    let ([hot, cold], at) = sensor.unwrap();
    assert_eq!(at, pin("PA3", 0, false));
    assert!(0.0 < hot && hot < cold && cold < 1.0, "{hot} {cold}");
    let driver = motor.driver.as_ref().unwrap();
    assert!(matches!(&driver.wires, Wires::Uart { rx, tx, address: 0, .. } if rx == tx));
    let takes = wiring.takes();
    assert_eq!(takes.motors[..4], [false, false, false, true]);
    assert_eq!((takes.heats, takes.reads, takes.feels), (1, 1, 1));
    assert!(takes.fan && !takes.nozzle_fan);
}

#[test]
fn a_printer_without_one_has_none() {
    let text = include_str!("../../hs-cnc/tests/ender3-v2.cfg");
    let text = format!("{text}\n[home_secure]\nfilament_path: 80\n");
    assert!(read_text(&text).unwrap().is_empty());
    // Neither has one whose second board is on some other computer's wire.
    let wiring = read("canbus_uuid: ef8cf24c2b30", "serial: /dev/serial1");
    assert!(wiring.unwrap().is_empty());
}

/// The Ender 3 V2 as it is, on a wire of this chip.
#[test]
fn a_mainboard_keeps_everything() {
    let text = include_str!("../../hs-cnc/tests/ender3-v2.cfg");
    let text = text.replace("/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0", "uart1");
    let text = format!(
        "{text}\n[home_secure]\nfilament_path: 80\n[board_pins]\naliases:\n  EXP1_1=PC6,\n  \
         EXP1_3=PB10\n[fan_generic side]\npin: !EXP1_3\n"
    );
    let wiring = read_text(&text).unwrap();
    let [main] = &wiring.boards[..] else {
        panic!("{text}")
    };
    assert_eq!(
        (main.name.as_str(), &main.at),
        ("mcu", &At::Serial(0, 250_000))
    );
    assert_eq!(wiring.takes().motors[..4], [true; 4]);
    assert_eq!(wiring.takes().heats, 0b11);
    let side = on(main, |does| matches!(does, Does::Slot { .. }));
    assert_eq!(side, [pin("PB10", 0, true)]);
}

/// The pins of the bus are free then, also for the filament's own motor.
#[test]
fn a_bus_can_be_behind_the_usb_port() {
    let wiring = read("filament_path: 80", "canbus: usb").unwrap();
    assert!(wiring.is_bus_on_usb && wiring.needs_usb() && wiring.usb().is_none());
    let motor = |text: &str| {
        let text = text.replace("filament_path: 80", "filament_path: 80\ncanbus: usb");
        let text = text.replace("step_pin: EBB:PD0", "step_pin: PD0");
        let text = text.replace("dir_pin: !EBB: PD1", "dir_pin: PD1");
        let text = text.replace("enable_pin: !EBB:PD2", "enable_pin: PD2");
        text.replace("uart_pin: EBB:PB9", "uart_pin: PB9")
    };
    let wiring = read_text(&motor(&printer())).unwrap();
    assert!(!wiring.takes().motors[3]);
    let one = read("canbus_uuid: ef8cf24c2b30", "serial: usb:30FF").unwrap();
    assert_eq!(one.usb(), Some((0, Some("30FF"))));
    assert!(one.needs_usb() && !read("80", "81").unwrap().needs_usb());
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
    // The bus takes the pins that the filament's motor would have here.
    wrong(
        "step_pin: EBB:PD0",
        "step_pin: PD0",
        "mcu",
        "canbus_uuid",
        Clash,
    );
    wrong(
        "canbus_uuid: ef8cf24c2b30",
        "serial: uart1",
        "mcu",
        "serial",
        Clash,
    );
    // There is one USB port, for one board or for an adapter to the bus.
    let usb = "[mcu TWO]\nserial: usb\n[mcu EBB]\nserial: usb:30FF\n";
    let is = "[mcu EBB]\ncanbus_uuid: ef8cf24c2b30\n";
    wrong(is, usb, "mcu", "serial", Unsupported);
    let both = "canbus: usb\nfilament_path: 80\n[mcu TWO]\nserial: usb";
    wrong("filament_path: 80", both, "mcu", "serial", Unsupported);
    // A Palette needs that, too.
    let palette = format!("{usb}[palette2]\nserial: usb\n").replace("[mcu TWO]\nserial: usb\n", "");
    wrong(is, &palette, "palette2", "serial", Clash);
    wrong(
        "filament_path: 80",
        "canbus: can0",
        "home_secure",
        "canbus",
        Unsupported,
    );
    // Two boards at one place, and more than there is room for.
    let two = "[mcu TWO]\ncanbus_uuid: ef8cf24c2b30\n[mcu EBB]";
    wrong("[mcu EBB]", two, "mcu", "serial", Clash);
    let many = (0..8).map(|i| format!("[mcu M{i}]\ncanbus_uuid: 11223344556{i}\n"));
    let many = many.collect::<String>() + "[mcu EBB]";
    wrong("[mcu EBB]", &many, "mcu", "canbus_uuid", Unsupported);
    wrong("run_current: 0.65", "", "tmc2209", "run_current", Missing);
    wrong(
        "run_current: 0.65",
        "run_current: 3",
        "tmc2209",
        "run_current",
        Number,
    );
    wrong(
        "[tmc2209 extruder]",
        "[tmc5160 extruder]",
        "tmc5160",
        "cs_pin",
        Missing,
    );
    wrong(
        "[tmc2209 extruder]",
        "[tmc5262 extruder]",
        "tmc5262",
        "cs_pin",
        Missing,
    );
}

/// A BLTouch hangs on the board that is at the head, both of its wires.
#[test]
fn a_touch_probe_may_be_on_one() {
    let touch = "[bltouch]\nsensor_pin: EBB:PB8\ncontrol_pin: EBB:PB7\nz_offset: 1\n[home_secure]";
    let wiring = read("[home_secure]", touch).unwrap();
    assert!(wiring.takes().probe_pin);
    assert_eq!(wiring.takes().feels >> 3 & 1, 1);
}

/// A second board may have something else.
#[test]
fn several_boards_share_the_work() {
    let two = "pin: TWO:PA0\n[mcu TWO]\ncanbus_uuid: 112233445566\n[fan]";
    let wiring = read("pin: EBB:PA0", two).unwrap();
    let names: Vec<&str> = wiring.boards.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["EBB", "TWO"]);
    assert!(wiring.takes().fan);
}

/// What says how the head shakes, and the bed, if that has one of its own.
#[test]
fn accelerometers_are_asked_by_their_boards() {
    let with = |more: &str| {
        let text = format!("{more}\nprobe_points: 100, 100, 20\n[fan]");
        read("[fan]", &text)
    };
    let one = with("[adxl345]\ncs_pin: EBB:PB12\n[resonance_tester]\naccel_chip: adxl345").unwrap();
    let [shakes] = &one.boards[0].shakes[..] else {
        panic!("{:?}", one.boards[0].shakes)
    };
    assert_eq!(shakes.which, 0);
    let Ok(Wires::Spi {
        cs,
        soft: None,
        bus: None,
        speed: 5_000_000,
        ..
    }) = &shakes.wires
    else {
        panic!("{shakes:?}")
    };
    assert_eq!(*cs, pin("PB12", 0, false));

    let two = "[adxl345 head]\ncs_pin: EBB:PB12\nspi_software_sclk_pin: EBB:PB10\n\
               spi_software_mosi_pin: EBB:PB11\nspi_software_miso_pin: EBB:PB2\n\
               [adxl345 bed]\ncs_pin: BED:PA1\nspi_bus: spi1\n[mcu BED]\ncanbus_uuid: 112233445566\n\
               [resonance_tester]\naccel_chip_x: adxl345 head\naccel_chip_y: adxl345 bed";
    let two = with(two).unwrap();
    let which = |board: usize| two.boards[board].shakes[0].which;
    assert_eq!((which(0), which(1)), (0, 1));

    // Others can be asked by two wires, too.
    let pair = "[mpu9250]\ni2c_mcu: EBB\ni2c_software_scl_pin: EBB:PB3\n\
                i2c_software_sda_pin: EBB:PB4\n[resonance_tester]\naccel_chip: mpu9250";
    let pair = with(pair).unwrap();
    let shakes = &pair.boards[0].shakes[0];
    let wires = shakes.wires.as_ref().unwrap_err();
    assert_eq!(
        (shakes.kind, wires.address, wires.speed),
        (4, 0x68, 400_000)
    );
    assert_eq!(
        wires.soft,
        Some([pin("PB3", 0, false), pin("PB4", 0, false)])
    );

    // One that is wired to something else is not there, and one of another kind.
    for other in [
        "[adxl345]\ncs_pin: rpi:None",
        "[lis2dw]\ni2c_mcu: rpi",
        "[adxl345]\ni2c_mcu: EBB",
    ] {
        let chip = other[1..].split(']').next().unwrap();
        let none = with(&format!("{other}\n[resonance_tester]\naccel_chip: {chip}")).unwrap();
        assert_eq!(none.boards[0].shakes, []);
    }
    let text = "[adxl345]\ncs_pin: EBB:PB12\n[resonance_tester]\naccel_chip: adxl345\n[fan]";
    let missing = read("[fan]", text).unwrap_err();
    assert_eq!(
        (&*missing.0, &*missing.1),
        ("resonance_tester", "probe_points")
    );
}

/// Each heater and each fan is told apart, also those that only a large printer has.
#[test]
fn the_last_of_many_heaters_has_the_last_of_many_fans() {
    let mut more = String::new();
    for i in 0..8 {
        more += &format!(
            "[heater_generic h{i}]\nheater_pin: EBB:PC{i}\nsensor_pin: EBB:PA{i}\nsensor_type: Generic 3950\n\
             control: watermark\nmin_temp: 0\nmax_temp: 90\ngcode_id: H{i}\n"
        );
    }
    for i in 0..15 {
        more += &format!("[fan_generic f{i}]\npin: EBB:PD{i}\n");
    }
    more += "[heater_fan last]\npin: EBB:PE1\nheater: h7\n[homing_heaters]\nheaters: heater_generic h7\n";
    let text = printer()
        .replace("EBB:PA3", "EBB:PF1")
        .replace("EBB:PA0", "EBB:PF2")
        .replace("[home_secure]", &format!("{more}[home_secure]"))
        .replace("EBB:PD", "EBB:PG")
        .replace("EBB: PD1", "EBB: PG20")
        .replace("step_pin: EBB:PG0", "step_pin: EBB:PG21")
        .replace("enable_pin: !EBB:PG2", "enable_pin: !EBB:PG22");
    let mut out = None;
    let (settings, _) = Wiring::read(&text, &mut out).unwrap();
    let last = hs_cnc::HEATERS - 1;
    let profile = &settings.profile;
    assert!(profile.heaters[last].is_some());
    let fan = profile.extras.all[23].unwrap();
    let hs_cnc::What::Fan(.., hs_cnc::Rule::Heaters(which, _)) = fan.what else {
        panic!("{fan:?}");
    };
    assert_eq!(which, 1 << last);
    assert_eq!(profile.more.hushes.unwrap()[0], 1 << last);
    // One more of either is one too many.
    let many = text.replace(
        "[homing_heaters]",
        "[fan_generic f15]\npin: EBB:PE2\n[homing_heaters]",
    );
    assert!(read_text(&many).is_err());
}
