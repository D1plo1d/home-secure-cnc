// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files that were sliced for a Prusa CORE One's own firmware, as they are, with `tools/printers/prusa/gcode.cfg`.
//! Its board has Klipper's own code for boards, and what hangs behind that is made up.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, Reason, State};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const L: &str = include_str!("../../printers/prusa/coreonel.cfg");
const SAYS: &str = include_str!("../../printers/prusa/gcode.cfg");

/// The codes that PrusaSlicer's own profiles have before and after a print, and a small square.
fn sliced(name: &str) -> String {
    let mut out = format!(
        "M17\nM862.1 P0.4 A0 F0\nM862.3 P \"{name}\"\nM862.5 P2\nM862.6 P\"Input shaper\"\nM115 U7.0.0+16903\n\
         M555 X100 Y96 W40 H44\nG90\nM83\nM140 S60\nM109 R170\nM84 E\nG28\nM141 S20\nM106 S70\nG0 Z40 F10000\n\
         M104 T0 S100\nM190 R60\nM107\nG29 G\nM109 R170\nM302 S155\nG1 E-2 F2400\nM84 E\n\
         G29 P9 X208 Y-2.5 W32 H4\nM84 E\nG29 P1\nG29 P1 X150 Y0 W100 H20 C\nG29 P3.2\nG29 P3.13\nG29 A\n\
         M104 S215\nG0 X249 Y-2.5 Z15 F4800\nM109 S215\nG92 E0\nM569 S0 E\nM591 S0\nG92 E0\nG1 E2 F2400\n\
         G0 E5 X235 Z0.2 F500\nG0 X225 E4 F500\nG0 X215 E4 F650\nG0 X205 E4 F800\nG0 X202 Z0.05 F8000\n\
         G0 X199 Z0.2 F8000\nM591 R\nG92 E0\nM221 S100\nM572 S0.036\nM142 S36\n"
    );
    for layer in 1..4 {
        out += &format!(
            "G92 E0.0\nM201 X7000 Y7000\nM204 S4000\nG1 X100 Y100 Z{:.2} F9000\nM106 S{}\n",
            0.2 * f64::from(layer),
            80 * (layer - 1)
        );
        for [x, y] in [[140, 100], [140, 140], [100, 140], [100, 100]] {
            out += &format!("G1 X{x} Y{y} E1.4 F3000\n");
        }
    }
    out + "G1 Z5 F720\nM104 S0\nM140 S0\nM141 S0\nM107\nG1 X242 Y211 F10200\nG4\nM572 S0\nM84 X Y E\n"
}

fn printer(text: &str) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let text = format!("{text}\n{SAYS}");
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let boards = Sim::new(&path, settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.set_macros(&text).expect("they make sense");
    machine.bed = |x, y| 0.1 * (x / 90.0).sin() + 0.05 * (y / 80.0).cos();
    assert!(machine.until(40, |m| m.controller.status().boards == Boards::Ready));
    Some(machine)
}

/// How far the nozzle is above the bed, which is not flat.
fn above(m: &Machine) -> f64 {
    let [x, y, z, _] = m.position();
    z - (m.bed)(x, y)
}

#[test]
fn a_file_for_prusas_firmware_is_printed_as_it_is() {
    for (text, name, lever) in [(ONE, "COREONE", -18.0), (L, "COREONEL", -7.0)] {
        let Some(mut m) = printer(text) else { return };
        // It has dripped, and that comes off bit by bit.
        m.ooze = ([0.4, 60.0, 0.1], false);
        m.start(&sliced(name));
        // The lever of the chamber's grille.
        assert!(
            m.until(200, |m| (m.position()[1] - lever).abs() < 0.2),
            "{name}"
        );
        // All of the bed has to be warm: that takes minutes, and cannot be seen from its sensor.
        assert!(m.until(200, |m| m.controller.status().can_skip), "{name}");
        m.run(60_000);
        assert!(m.controller.status().can_skip, "{name}");
        assert!(m.until(400, |m| m.ooze.0[0] == 0.0), "{name}");
        // The first layer is where it belongs.
        let is_there = |m: &Machine| {
            let [x, y, _, e] = m.position();
            (x - 120.0).abs() < 5.0 && (y - 100.0).abs() < 0.2 && e > 0.1 && above(m) < 0.3
        };
        assert!(
            m.until(900, is_there),
            "{name}: {:?}",
            m.controller.status().state
        );
        assert!((above(&m) - 0.2).abs() < 0.03, "{name}: {}", above(&m));
        assert!(m.finish(120), "{name}");
        assert_eq!(m.controller.status().ended, Some(Ended::Done), "{name}");
    }
}

#[test]
fn a_nozzle_that_stays_dirty_is_for_somebody_to_wipe() {
    let Some(mut m) = printer(ONE) else { return };
    m.ooze = ([0.4, 60.0, 0.0], false);
    m.start("G28\nTOUCH_CLEAN X=208 Y=-2.5 W=32 H=4\nG1 X100 Y100 F9000\n");
    let is_dirty = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Dirty);
    assert!(m.until(400, is_dirty), "{:?}", m.controller.status());
    // It is wiped, and goes on.
    m.ooze.0 = [0.0; 3];
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(60));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn the_heat_soak_can_be_skipped() {
    let Some(mut m) = printer(ONE) else { return };
    m.start("M190 S60\nG29 G\nG4 P100\n");
    assert!(m.until(200, |m| m.controller.status().can_skip));
    m.controller.command(Command::Skip).unwrap();
    m.run(2000);
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn filament_is_felt_in_the_print_head() {
    let knows = "[hx71x_filament_sensor extruder]\nfs_ref_nins: 10000\nfs_ref_ins: 60000\n";
    let text = ONE.replace("[hx71x_filament_sensor extruder]\n", knows);
    assert_ne!(text, ONE);
    let Some(mut m) = printer(&text) else { return };
    let head = |m: &mut Machine, says| m.boards.as_mut().unwrap().second = says;
    head(&mut m, 57_000);
    // Both channels are measured while it prints, and only the one while it feels the bed.
    let line = "G1 X150 E6 F1200\nG1 X100 E6 F1200\n";
    m.start(&format!(
        "M104 S200\nG28\nM109 S200\nG91\nG1 Z5\nG90\nM83\n{}",
        line.repeat(40)
    ));
    let lays = |m: &Machine| m.position()[3] > 20.0;
    assert!(m.until(300, lays), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().filament, Some(true));
    head(&mut m, 12_000);
    let is_out = |m: &Machine| m.controller.status().state == State::Waiting(Reason::RanOut);
    assert!(m.until(30, is_out), "{:?}", m.controller.status().state);
    head(&mut m, 57_000);
    m.run(1000);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.until(60, |m| m.controller.status().state == State::Running));
    m.run(5000);
    // Filament is stuck: the motor pushes the head up as hard as it can, slips, and pushes again. Prusa's threshold is
    // about 17 kg.
    let mut is_stuck = false;
    for i in 0..3000 {
        m.leans = if i % 300 < 150 { 0.0 } else { 20_000.0 };
        m.run(1);
        is_stuck |= m.controller.status().state == State::Pausing;
    }
    m.leans = 0.0;
    assert!(is_stuck);
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Stuck);
    assert!(m.until(30, waits), "{:?}", m.controller.status().state);
}

/// There is no sheet: at that place there is a hole.
fn bare(x: f64, y: f64) -> f64 {
    if x > 243.0 && y < 2.0 { -4.0 } else { 0.0 }
}

#[test]
fn a_bed_without_a_sheet_is_noticed() {
    let Some(mut m) = printer(ONE) else { return };
    m.bed = bare;
    m.start("G28\nG1 X100 Y100 F9000\n");
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Sheet);
    assert!(m.until(200, waits), "{:?}", m.controller.status());
    // There is still none.
    m.controller.command(Command::Resume).unwrap();
    m.run(2000);
    assert!(m.until(100, waits), "{:?}", m.controller.status());
    m.bed = |_, _| 0.0;
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(100));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn a_bed_that_leans_hangs_itself_straight() {
    let Some(mut m) = printer(ONE) else { return };
    m.bed = |x, _| 0.01 * x;
    m.start("G28\nBED_MESH_CALIBRATE PROBE_COUNT=3,3\nG1 X100 Y100 F9000\n");
    let leans = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Uneven);
    assert!(m.until(300, leans), "{:?}", m.controller.status());
    m.controller.command(Command::Align).unwrap();
    // As far as it goes, and somewhat further.
    assert!(
        m.until(100, |m| m.position()[2] > 280.0),
        "{:?}",
        m.position()
    );
    m.bed = |x, _| 0.001 * x;
    m.run(3000);
    m.slips(265.0);
    assert!(m.finish(600), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn what_is_made_already_may_be_too_high() {
    let Some(mut m) = printer(ONE) else { return };
    let tall = "M104 S200\nG28\nM109 S200\nM83\nG1 X50 Y50 Z120 F6000\nG1 X60 E1\nG1 Z121\nG1 X200 Y200\n\
                G1 Z30\nG1 X190\nG1 Z0.2\nG1 X180 E1\n";
    m.start(tall);
    // 90 mm are nothing, and 120 are.
    let waits = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Ceiling);
    assert!(m.until(400, waits), "{:?}", m.controller.status());
    assert!(m.position()[2] > 29.0, "{:?}", m.position());
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(200));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
}

#[test]
fn its_lights_and_its_filter_are_seen_to() {
    let Some(mut m) = printer(ONE) else { return };
    let light = |m: &mut Machine| {
        let there = m.boards.as_mut().unwrap().prusa().unwrap();
        [
            there.config[4],
            there.config[5],
            there.config[6],
            there.config[7],
        ]
    };
    m.run(6000);
    assert_eq!(light(&mut m), [0; 4]);
    // It prints with something that gives off fumes, for a while.
    let waits = "G4 S10\n".repeat(75);
    m.start(&format!(
        "M104 S200\nG28\nSET_FAN_SPEED FAN=filtration_fan SPEED=0.5\n{waits}G1 X100 F6000\n"
    ));
    m.run(120_000);
    let is = light(&mut m);
    assert!(is[1] > 100 && is[2] == 255 && is[0] == 0, "{is:?}");
    assert!(m.finish(1000));
    m.run(3000);
    assert_eq!(light(&mut m)[..3], [0, 255, 0]);
    let kept = m.macros.kept();
    assert!(
        kept.contains("filter_minutes") && kept.contains("20"),
        "{kept}"
    );
}
