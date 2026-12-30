// SPDX-License-Identifier: AGPL-3.0-or-later

//! The nozzles of an INDX are taken out of their docks and put away again, as `tools/printers/prusa/indx.cfg` has it.
//! What is in the way of the head, and what its lock does, is made up here out of where Prusa has the docks.

use hs_boards::Wiring;
use hs_cnc::{Boards, Command, Ended, Reason, State, Told};
use motion_sim::board::{Sim, built};
use motion_sim::indx::Indx;
use motion_sim::machine::{Machine, Rough};

const ONE: [&str; 6] = [
    include_str!("../../printers/prusa/coreone-indx.cfg"),
    include_str!("../../printers/prusa/gcode.cfg"),
    include_str!("../../printers/prusa/indx.cfg"),
    include_str!("../../printers/prusa/indx-offsets.cfg"),
    include_str!("../../printers/prusa/indx-find.cfg"),
    include_str!("../../printers/prusa/service.cfg"),
];
const L: &str = include_str!("../../printers/prusa/coreonel-indx.cfg");

/// The docks, and what is in them and in the head.
struct Docks {
    at: [[f64; 2]; 8],
    /// How warm each nozzle in a dock is, °C.
    docks: [Option<f64>; 8],
    /// How far the lock is open, in millimetres of the filament's motor.
    open: f64,
    /// Which nozzle is in the head.
    held: Option<usize>,
    /// How far the motor of the filament had gone.
    fed: f64,
    /// So many times more the lock jams.
    jams: u32,
    /// How often a nozzle was taken, and put away.
    taken: u32,
    put: u32,
    is_in: bool,
    /// Where each nozzle is in the head, from where it should be.
    off: [[f64; 3]; 8],
}

impl Docks {
    fn new(at: [[f64; 2]; 8], held: Option<usize>) -> Self {
        let docks = core::array::from_fn(|i| (Some(i) != held).then_some(25.0));
        Self {
            at,
            docks,
            open: 0.0,
            held,
            fed: 0.0,
            jams: 0,
            taken: 0,
            put: 0,
            is_in: false,
            off: [[0.0; 3]; 8],
        }
    }

    /// Looks at where the head is now.
    fn look(&mut self, m: &mut Machine) {
        let [x, y, _, e] = m.position();
        let by = e - core::mem::replace(&mut self.fed, e);
        m.nozzle = self.held.map_or([0.0; 3], |held| self.off[held]);
        let deep = self.at[0][1];
        if y > deep + 27.0 {
            self.is_in = false;
            return;
        }
        // It has to be right in front of one only once it goes into it.
        let wide = if y > deep + 8.0 { 1.5 } else { 0.3 };
        let near = self.at.iter().position(|dock| (dock[0] - x).abs() < wide);
        let Some(which) = near else {
            // The sides of the docks, but for the grille's lever, which is worked in front of an empty one.
            let is_lever =
                self.docks[3].is_none() && y > deep + 15.0 && (100.0..160.0).contains(&x);
            assert!(is_lever, "the head is among the docks, at {x} {y}");
            return;
        };
        let deep = self.at[which][1];
        let there = self.docks[which].is_some();
        let clash = there && self.held.is_some();
        assert!(
            !clash,
            "dock {which} is not empty, and the head has nozzle {:?}",
            self.held
        );
        let shut = self.open < 11.0 && self.held.is_none();
        assert!(
            !(there && shut && y < deep + 6.0 && !self.is_in),
            "the lock is shut at {y}"
        );
        // The lock can only be turned in front of a dock.
        self.open = (self.open - by).clamp(0.0, 12.5);
        if y > deep + 0.3 {
            return;
        }
        self.is_in = true;
        let head = head(m);
        if self.held.is_some() && self.open > 11.0 {
            if self.jams > 0 {
                (self.jams, self.open) = (self.jams - 1, 0.0);
                return;
            }
            let target = head.config[0];
            assert_eq!(
                target,
                0,
                "it is let go of while it is heated: {} {:?} {:?}",
                m.ms,
                m.position(),
                m.said
            );
            let head = self::head(m);
            self.docks[which] = Some(head.temp);
            (self.held, head.nozzle) = (None, false);
            self.put += 1;
        } else if self.held.is_none() && self.open < 0.5 && there && by > 0.0 {
            if self.jams > 0 {
                self.jams -= 1;
                return;
            }
            head.temp = self.docks[which].take().expect("it is there");
            (self.held, head.nozzle) = (Some(which), true);
            self.taken += 1;
        }
    }
}

fn head(m: &mut Machine) -> &mut Indx {
    let boards = m.boards.as_mut().expect("they are there");
    let prusa = boards.prusa().expect("it is there");
    prusa.head.as_mut().expect("it has one")
}

fn printer(text: &str, held: Option<usize>) -> Option<(Machine, Docks)> {
    printer_at(text, held, [80.0, 60.0, 20.0])
}

fn printer_at(text: &str, held: Option<usize>, start: [f64; 3]) -> Option<(Machine, Docks)> {
    printer_with(text, held, start, true)
}

/// `knows`: whether Prusa's firmware is on the card.
fn printer_with(
    text: &str,
    held: Option<usize>,
    start: [f64; 3],
    knows: bool,
) -> Option<(Machine, Docks)> {
    let path = built().filter(|path| path.join("klipper-serial/src/indx_head.c").exists())?;
    let text = format!("{text}\n{}", ONE[1..].join("\n"));
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    boards.per_gram = 78.125;
    boards.knows_firmware = knows;
    let prusa = boards.prusa().unwrap();
    prusa.head.as_mut().unwrap().nozzle = held.is_some();
    if text.contains("CORE One L+") {
        prusa.coil.as_mut().unwrap().at = [307.0, 10.0, 0.0];
    }
    let mut machine = Machine::new(settings.profile, start).with_boards(boards);
    machine.stiff = 3000.0;
    machine.set_macros(&text).expect("they make sense");
    let docks = match text.contains("CORE One L+") {
        true => [25.0, 60.0, 95.0, 130.0, 180.0, 215.0, 250.0, 285.0].map(|x| [x, -32.0]),
        false => [2.0, 37.0, 72.0, 107.0, 154.0, 189.0, 224.0, 259.0].map(|x| [x, -29.0]),
    };
    let is_ready = |m: &Machine| m.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, is_ready),
        "{:?}",
        machine.controller.status()
    );
    let mut docks = Docks::new(docks, held);
    docks.fed = machine.position()[3];
    Some((machine, docks))
}

/// Goes on until that is so.
fn until(m: &mut Machine, docks: &mut Docks, seconds: u32, is: impl Fn(&Machine) -> bool) -> bool {
    for _ in 0..seconds * 1000 {
        if is(m) {
            return true;
        }
        m.step();
        docks.look(m);
    }
    is(m)
}

fn finish(m: &mut Machine, docks: &mut Docks, seconds: u32) {
    let done = until(m, docks, seconds, |m| !m.controller.status().job);
    let status = m.controller.status();
    let said = m.said.clone();
    assert!(
        done && status.ended == Some(Ended::Done),
        "{status:?}, {said:?}"
    );
}

#[test]
fn nozzles_are_changed() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    m.bed = |x, y| 0.004 * x - 0.002 * y;
    m.start("G28 XY\nT0 S1 L2 D0\nG28 Z\nG1 X100 Y100 Z5 F6000\nM104 T0 S215\nM104 T5 S230\nM109 S215\n");
    finish(&mut m, &mut docks, 200);
    assert_eq!((docks.held, docks.taken, docks.put), (Some(0), 1, 0));
    assert!(head(&mut m).temp > 210.0);
    // Z homes where Prusa has it, near where the sheet is looked for: Z_SAFE_HOMING_X_POINT.
    let off = m.position()[2] - 5.0 - (m.bed)(10.0, 10.0);
    assert!(off.abs() < 0.03, "{off}");
    m.start("G90\nG28\nM104 T0 S215\nM104 T5 S230\nG1 X100 Y100 Z5 F6000\nT5\nM400\nG4 P1\n");
    finish(&mut m, &mut docks, 200);
    let [x, y, z, _] = m.position();
    assert_eq!((docks.held, docks.taken, docks.put), (Some(5), 2, 1));
    assert_eq!(head(&mut m).config[0], 0);
    assert!(
        (x - 100.0).abs() < 0.1 && (y - 100.0).abs() < 0.1,
        "{x} {y} {z}"
    );
}

/// A file as PrusaSlicer's profiles for an INDX make it (`PrusaResearch` 2.5.20: `C1_INDX_8T_common`, PLA and a nozzle of
/// 0.4 mm), with two nozzles that take turns in each layer.
fn sliced(name: &str, tools: [usize; 2]) -> String {
    let purge = |parts: &[(&str, f64, f64)], all: f64, slow: f64, fast: f64| -> String {
        let line = |&(way, share, by): &(&str, f64, f64)| {
            let speed = if share < 0.16 { slow } else { fast };
            format!(
                "G1 {way} E{:.4} F{:.1}\n",
                share * all,
                by / (share * all) * speed
            )
        };
        parts.iter().map(line).collect()
    };
    let mut out = format!(
        "M17\nM862.3 P \"{name}\"\nM862.5 P2\nM862.6 P\"Input shaper\"\nM862.6 P\"INDX lock\"\nM115 U7.0.1+16905\n\
         M591 S0\nM555 X100 Y96 W40 H44\nM862.1 T{0} P0.4 A0 F1\nM862.1 T{1} P0.4 A0 F1\nG90\nM83\nM140 S60\nM141 S20\n\
         G28 XY\nT{0} S1 L2 D0\nM104 S120\nG28 Z\nG0 Z40 F10000\nM190 R60\nG1 F10000\nM574 S{0} V35 T215 F4.6\n\
         M574 S{1} V35 T215 F4.6\nG427 R2 P3\nT{1} S1 L0 D0\nM106 S70\nG0 Z40 F10000\nM104 S100\nM190 R60\nM107\n\
         G29 G\nM109 R170\nM84 E\nG29 P1\nG29 P3.2\nG29 P3.13\nG29 A\nG0 Z1\nM569 S0 E\nG92 E0\nM83\nG1 F21000\n\
         M204 S7000\nM104 S185\nG12 S90\nM109 C170\nM104 S235\nG12 S30\nM106 S255\nM906 P1\nM109 C230\nM104 S230\n\
         G1 E1.6 F1200\nG91\nM83\nM572 S0.0\n",
        tools[0], tools[1]
    );
    let first = [
        ("X-0.2", 0.15, 0.2),
        ("X0.40", 0.3, 0.4),
        ("Y-0.5", 0.1, 0.5),
        ("Y-0.5", 0.1, 0.5),
        ("X-0.4", 0.2, 0.4),
        ("Y1.00", 0.18, 1.0),
        ("X0.20", 0.05, 0.2),
        ("Y0.20", 0.02, 0.2),
    ];
    out += &purge(&first, 5.0, 180.0, 360.0);
    out += "M400\nM906 P0\nG1 Y0 E-0.8 F2400\nG1 Y5 F21000\nG90\nM83\nG12 S91\nG0 Z1.2\nG4 S0\nM221 S100\n";
    let next = [
        ("X0.40", 0.15, 0.4),
        ("Y-1.20", 0.35, 1.2),
        ("X-0.4", 0.2, 0.4),
        ("Y1.20", 0.25, 1.2),
        ("X0.20", 0.05, 0.2),
    ];
    let mut held = 1;
    for layer in 1..4 {
        let z = 0.2 * f64::from(layer);
        out += &format!("G92 E0.0\nG1 Z{z:.2} F720\nM106 S{}\n", 80 * (layer - 1));
        for turn in 0..2 {
            if turn == 1 {
                held = 1 - held;
                let tool = tools[held];
                let (again, hot) = (layer > 1, if layer > 1 { 220 } else { 230 });
                out += &format!(
                    "M83\nG1 E-0.8 F2400\nG1 F21000\nM204 S7000\nG27 W3 Z1.5 P2 R8 V30 A1\nP0 S1 L0 D0\nT{tool} S1 L0 D0\n\
                     M104 S{}\nG12 S90\nG0 Z{:.2}\nM109 C{}\nM104 S{}\n",
                    hot - 45,
                    z + 0.8,
                    hot - 60,
                    hot + 5
                );
                out += if again { "G1 E1.6 F1200\n" } else { "" };
                out += &format!("G12 S30\nM106 S255\nM906 P1\nM109 C{hot}\nM104 S{hot}\n");
                out += if again {
                    "G1 E8 F1200\nG1 E0.8 F1200\n"
                } else {
                    "G1 E1.6 F1200\n"
                };
                out += "G91\nM83\nM572 S0.0\nG1 X-0.2 E0 F1200\n";
                out += &purge(&next, 12.0, 180.0, 360.0);
                out += &format!(
                    "M400\nM906 P0\nG1 Y0 E-0.8 F2400\nG1 Y5 F21000\nG90\nM83\nG12 S91\nG0 Z{:.2}\nG4 S0\n",
                    z + 1.0
                );
            }
            let x = 100 + 20 * held;
            out += &format!("G1 X{x} Y100 F21000\nG1 Z{z:.2} F720\nG1 E0.8 F2400\nM204 S4000\n");
            for [x, y] in [[x + 15, 100], [x + 15, 115], [x, 115], [x, 100]] {
                out += &format!("G1 X{x} Y{y} E0.5 F3000\n");
            }
        }
    }
    out += &format!(
        "G1 Z1.6 F720\nM104 T{} S0\nM104 T{} S0\n",
        tools[0], tools[1]
    );
    out + "M140 S0\nM141 S0\nM107\nM106 P6 S0\nP0 S1\nG1 X242 Y205 F10200\nG4\nM572 S0\nM221 S100\nM84 X Y E\nM77\n"
}

#[test]
fn a_file_for_an_indx_is_printed_as_it_is() {
    for (text, name) in [(L, "COREONELINDX"), (ONE[0], "COREONEINDX")] {
        let Some((mut m, mut docks)) = printer(text, None) else {
            return;
        };
        docks.off[2] = [0.13, -0.08, 0.1];
        docks.off[6] = [-0.11, 0.06, -0.09];
        m.start(&sliced(name, [2, 6]));
        let can_skip = |m: &Machine| m.controller.status().can_skip;
        assert!(
            until(&mut m, &mut docks, 600, can_skip),
            "{name}: {:?} {:?}",
            m.controller.status(),
            m.said
        );
        m.controller.command(Command::Skip).unwrap();
        // It prints where the slicer has it, with the nozzle that it is to be.
        let lays = |which: usize, z: f64| {
            move |m: &Machine| {
                let [x, y, at] = [0, 1, 2].map(|i| m.position()[i] + m.nozzle[i]);
                let from = 100.0 + 20.0 * which as f64;
                (x - from - 7.0).abs() < 3.0 && (y - 100.0).abs() < 0.05 && (at - z).abs() < 0.03
            }
        };
        for (which, z) in [(1, 0.2), (0, 0.2), (0, 0.4), (1, 0.4), (1, 0.6), (0, 0.6)] {
            let there = until(&mut m, &mut docks, 600, lays(which, z));
            assert!(
                there,
                "{name} {which} {z}: {:?} {:?}",
                m.controller.status(),
                m.said
            );
            assert_eq!(docks.held, Some([2, 6][which]), "{name} {z}");
            let warm = head(&mut m).temp;
            assert!(warm > 214.0, "{name} {which} {z}: {warm}");
        }
        finish(&mut m, &mut docks, 600);
        // Each once more for where it is. And the first one is in the way of where the L looks for the sheet.
        let all = if name == "COREONELINDX" { 9 } else { 7 };
        assert_eq!(
            (docks.held, docks.taken, docks.put),
            (None, all, all),
            "{name}"
        );
        // What each has in its nozzle is remembered. The last one is put away as it has printed.
        let by = m.controller.status().pulled.by;
        assert!(by[2] == 0.0 && by[6] >= 8.0 && by[0] < 0.0, "{by:?}");
    }
}

fn waits(m: &Machine) -> bool {
    matches!(m.controller.status().state, State::Waiting(_))
}

fn says(m: &Machine, what: &str) -> bool {
    m.macros.says().lines.iter().any(|said| said.contains(what))
        || m.said.iter().any(|said| said.contains(what))
}

#[test]
fn a_lock_that_jams_is_tried_again() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    m.start("G28 XY\nT7 S1\n");
    docks.jams = 1;
    finish(&mut m, &mut docks, 200);
    assert_eq!((docks.held, docks.taken, docks.put), (Some(7), 1, 0));
    // It opens the fourth time only, and somebody has a look before that.
    docks.jams = 3;
    m.start("G28\nG1 X100 Y100 Z5\nT1\nG4 P100\n");
    assert!(
        until(&mut m, &mut docks, 200, waits),
        "{:?}",
        m.controller.status()
    );
    assert!(says(&m, "Tool 7 did not stay in its dock"), "{:?}", m.said);
    assert_eq!((docks.held, docks.jams), (Some(7), 0));
    m.controller.command(Command::Resume).unwrap();
    finish(&mut m, &mut docks, 200);
    assert_eq!((docks.held, docks.taken, docks.put), (Some(1), 2, 1));
    // It never does: the job ends, and what is in the head is not known any more.
    docks.jams = 99;
    m.start("G28\nT2\nG4 P100\n");
    assert!(until(&mut m, &mut docks, 200, waits));
    m.controller.command(Command::Resume).unwrap();
    assert!(until(&mut m, &mut docks, 200, |m| !m
        .controller
        .status()
        .job));
    assert_ne!(m.controller.status().ended, Some(Ended::Done));
    docks.jams = 0;
    m.start("G28 XY\nT2\n");
    assert!(until(&mut m, &mut docks, 200, |m| !m
        .controller
        .status()
        .job));
    assert!(says(&m, "nobody knows which"), "{:?}", m.said);
    m.start("INDX_HOLDS TOOL=1\nG28 XY\nT2\n");
    finish(&mut m, &mut docks, 200);
    assert_eq!(docks.held, Some(2));
}

#[test]
fn a_nozzle_that_comes_off_is_taken_again() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    let lines = "G1 X180 E2 F1200\nG1 X100 E2 F1200\n".repeat(8);
    m.start(&format!(
        "G90\nM83\nG28 XY\nT4 S1\nG28 Z\nM109 S215\nG1 X100 Y100 Z0.2 F9000\n{lines}G4 P1\n"
    ));
    let lays = |m: &Machine| m.position()[3] > 20.0;
    assert!(
        until(&mut m, &mut docks, 300, lays),
        "{:?} {:?}",
        m.controller.status(),
        m.said
    );
    let hot = head(&mut m).temp;
    head(&mut m).nozzle = false;
    (docks.held, docks.docks[4]) = (None, Some(hot));
    assert!(
        until(&mut m, &mut docks, 20, waits),
        "{:?}",
        m.controller.status()
    );
    let status = m.controller.status();
    assert_eq!(
        (status.state, status.heat_target[0]),
        (State::Waiting(Reason::Nozzle), 0.0)
    );
    assert!(m.position()[2] > 1.0);
    m.controller.command(Command::Resume).unwrap();
    let again = |m: &Machine| {
        let [x, y, z, _] = m.position();
        (z - 0.2).abs() < 0.05 && (y - 100.0).abs() < 0.1 && x > 120.0
    };
    assert!(
        until(&mut m, &mut docks, 300, again),
        "{:?} {:?}",
        m.controller.status(),
        m.said
    );
    assert_eq!(docks.held, Some(4));
    assert!(head(&mut m).temp > 205.0, "{}", head(&mut m).temp);
    finish(&mut m, &mut docks, 200);
}

#[test]
fn the_grille_is_worked_where_a_nozzle_is_out() {
    for text in [ONE[0], L] {
        let Some((mut m, mut docks)) = printer(text, None) else {
            return;
        };
        m.start("G28 XY\nT6 S1\nCHAMBER_VENTS STATE=close\nCHAMBER_VENTS STATE=open\nG4 P1\n");
        finish(&mut m, &mut docks, 300);
        assert_eq!(docks.held, Some(6));
    }
}

/// A small print with one nozzle, and then with another.
fn job(first: usize, then: usize) -> String {
    let lines =
        |z: f64| format!("G1 Z{z} F720\n") + &"G1 X180 E2 F2400\nG1 X100 E2 F2400\n".repeat(6);
    format!(
        "M190 S60\nG90\nM83\nG28 XY\nT{first} S1\nG28 Z\nM104 T{then} S220\nM109 T{first} S215\nG1 X100 Y100 Z0.2 F9000\n{}{}\
         G1 X100 Y110 F9000\nG27 W3 Z1.5 P2 R2 V30\nP0 S1 L0 D0\nT{then} S1 L0 D0\nG12 S90\nM109 C220\nG12 S91\n\
         G1 X100 Y120 F9000\nG1 Z0.4 F720\nG1 E2 F1800\n{}G4 P1\n",
        lines(0.2),
        lines(0.4),
        lines(0.6)
    )
}

#[test]
fn a_pause_waits_until_a_nozzle_is_changed() {
    for (in_bin, quits) in [(false, false), (true, false), (false, true), (true, true)] {
        let Some((mut m, mut docks)) = printer(ONE[0], None) else {
            return;
        };
        m.start(&job(1, 6));
        let docked = |m: &Machine| m.position()[1] < -20.0;
        assert!(until(&mut m, &mut docks, 600, docked));
        assert!(until(&mut m, &mut docks, 600, |m| m.position()[1] > 90.0));
        assert!(until(&mut m, &mut docks, 600, docked));
        if in_bin {
            assert!(until(&mut m, &mut docks, 60, |m| m.position()[0] > 255.0));
        }
        let command = if quits {
            Command::Cancel
        } else {
            Command::Pause
        };
        m.controller.command(command).unwrap();
        // It gets out of the cleaner only at the back, and never over the docks.
        let left = |m: &mut Machine, docks: &mut Docks, is: fn(&Machine) -> bool| {
            for _ in 0..60_000 {
                until(m, docks, 0, |_| false);
                m.step();
                docks.look(m);
                let [x, y, ..] = m.position();
                assert!(!(249.0..259.0).contains(&x) || y > 160.0, "{x} {y}");
                if is(m) {
                    return true;
                }
            }
            false
        };
        if quits {
            assert!(left(&mut m, &mut docks, |m| !m.controller.status().job));
            let status = m.controller.status();
            assert_eq!(status.ended, Some(Ended::Cancelled), "{in_bin}");
            continue;
        }
        assert!(
            left(&mut m, &mut docks, waits),
            "{:?}",
            m.controller.status()
        );
        m.run(3000);
        let [x, y, ..] = m.position();
        assert!(
            (-0.1..248.1).contains(&x) && (-0.1..205.1).contains(&y),
            "{x} {y}"
        );
        m.controller.command(Command::Resume).unwrap();
        finish(&mut m, &mut docks, 600);
        assert_eq!((docks.held, docks.taken), (Some(6), 2));
    }
}

#[test]
fn a_print_goes_on_with_the_right_nozzle() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    let print = job(1, 6);
    m.start(&print);
    let lays = |z: f64| {
        move |m: &Machine| {
            let [x, y, at, _] = m.position();
            let there =
                (110.0..170.0).contains(&x) && (99.0..121.0).contains(&y) && (at - z).abs() < 0.05;
            there && m.controller.status().laying > 0
        }
    };
    // It runs into something.
    assert!(
        until(&mut m, &mut docks, 600, lays(0.4)),
        "{:?} {:?}",
        m.controller.status(),
        m.said
    );
    m.held_up = 12;
    let goes_back = |m: &Machine| m.controller.status().state == State::Returning;
    assert!(
        until(&mut m, &mut docks, 5, goes_back),
        "{:?} {:?}",
        m.position(),
        m.controller.status()
    );
    assert!(
        until(&mut m, &mut docks, 200, lays(0.4)),
        "{:?} {:?}",
        m.controller.status(),
        m.said
    );
    assert_eq!((docks.held, docks.taken), (Some(1), 1));
    assert!(until(&mut m, &mut docks, 600, |m| lays(0.6)(m)
        && m.position()[1] > 119.0));
    assert_eq!((docks.held, docks.taken), (Some(6), 2));
    until(&mut m, &mut docks, 5, |_| false);
    let place = m.controller.place().expect("it prints");
    let (at, kept) = (m.position(), m.macros.kept());
    // The power goes, and comes back. It may have gone as the nozzle was changed.
    for held in [Some(6), None] {
        let (mut m, mut docks) = printer_at(ONE[0], held, [at[0], at[1], at[2]]).unwrap();
        docks.docks[6] = held.is_none().then_some(25.0);
        m.macros.restore(&kept);
        m.return_to(&print, &place);
        let height = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Height);
        assert!(
            until(&mut m, &mut docks, 600, height),
            "{:?} {:?}",
            m.controller.status(),
            m.said
        );
        assert_eq!(docks.held, Some(6));
        while m.position()[2] > at[2] + 0.02 {
            m.controller.command(Command::Trim(-0.02)).unwrap();
            assert!(until(&mut m, &mut docks, 5, |m| !m
                .controller
                .status()
                .moving));
        }
        m.controller.command(Command::Touches(0.0)).unwrap();
        let ready = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Returned);
        assert!(
            until(&mut m, &mut docks, 600, ready),
            "{:?} {:?}",
            m.controller.status(),
            m.said
        );
        assert!(head(&mut m).temp > 210.0);
        m.controller.command(Command::Resume).unwrap();
        finish(&mut m, &mut docks, 600);
        assert_eq!(docks.held, Some(6));
    }
}

#[test]
fn where_each_nozzle_is_is_found_out() {
    for (text, coil) in [(ONE[0], [257.4, 8.3, 0.1]), (L, [307.2, 10.6, -0.1])] {
        let Some((mut m, mut docks)) = printer(text, None) else {
            return;
        };
        let off = [[0.12, -0.05, 0.08], [-0.15, 0.11, -0.13], [0.02, 0.2, 0.0]];
        (docks.off[1], docks.off[3], docks.off[7]) = (off[0], off[1], off[2]);
        m.bed = |x, y| 0.001 * x - 0.0004 * y;
        m.boards
            .as_mut()
            .unwrap()
            .prusa()
            .unwrap()
            .coil
            .as_mut()
            .unwrap()
            .at = coil;
        m.start("M140 S60\nG28 XY\nT1 S1 L2 D0\nG28 Z\nMEASURE_NOZZLES TOOLS=1,3,7\nMEASURE_NOZZLES R=2 P=3 TOOLS=1,3,7\nT3 S1\nG1 X100 Y100 Z1 F6000\nM400\nG4 P500\nT7 S1\nG1 X100 Y100 Z1 F6000\nM400\nG4 P500\n");
        let mut ends = Vec::new();
        for which in [3, 7] {
            let there = |m: &Machine| {
                let [x, y, z, _] =
                    [0, 1, 2, 3].map(|i| m.position()[i] + if i < 3 { m.nozzle[i] } else { 0.0 });
                (x - 100.0).abs() < 0.5 && (y - 100.0).abs() < 0.5 && z < 1.6
            };
            assert!(
                until(&mut m, &mut docks, 1200, there),
                "{:?} {:?}",
                m.controller.status(),
                m.macros.says()
            );
            until(&mut m, &mut docks, 0, |_| false);
            for _ in 0..200 {
                m.step();
                docks.look(&mut m);
            }
            assert_eq!(docks.held, Some(which));
            ends.push([0, 1, 2].map(|i| m.position()[i] + m.nozzle[i]));
            until(&mut m, &mut docks, 2, |_| false);
        }
        // Whichever it is, it is at the same place. The second time it was known better where the coil is.
        let apart = [0, 1, 2].map(|i| ends[0][i] - ends[1][i]);
        println!("{apart:?} apart");
        assert!(apart.iter().all(|by| by.abs() < 0.02), "{ends:?}");
        finish(&mut m, &mut docks, 200);
        assert!(
            !m.boards
                .as_mut()
                .unwrap()
                .prusa()
                .unwrap()
                .coil
                .as_ref()
                .unwrap()
                .full
        );
    }
}

#[test]
fn without_the_firmware_of_its_sensor_somebody_is_asked() {
    let Some((mut m, mut docks)) = printer_with(ONE[0], None, [80.0, 60.0, 20.0], false) else {
        return;
    };
    m.start("G28 XY\nT1 S1\nG28 Z\nMEASURE_NOZZLES TOOLS=1,3\n");
    assert!(
        until(&mut m, &mut docks, 900, waits),
        "{:?}",
        m.controller.status()
    );
    assert!(
        says(&m, "could not be found out where nozzle 1 is"),
        "{:?}",
        m.macros.says()
    );
    m.controller.command(Command::Resume).unwrap();
    assert!(until(&mut m, &mut docks, 900, |m| !m
        .controller
        .status()
        .job));
    assert!(matches!(
        m.controller.status().ended,
        Some(Ended::Failed(..))
    ));
    assert!(
        says(&m, "cannot be found out where nozzle 1 is"),
        "{:?}",
        m.said
    );
}

/// Somebody types that. What it came to, and what was said meanwhile.
fn types(m: &mut Machine, docks: &mut Docks, line: &str) -> (Told, String) {
    // It keeps the last ones only.
    m.macros.say("----");
    assert!(m.macros.tell(line));
    m.controller.command(Command::Errand).expect("it is free");
    let told = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
    assert!(until(m, docks, 1, |m| m.controller.status().state != State::Idle));
    assert!(
        until(m, docks, 1500, told),
        "{line}: {:?}",
        m.controller.status()
    );
    let all = m.macros.says().lines.iter().rev();
    let mut said: Vec<String> = all.take_while(|line| *line != "----").cloned().collect();
    said.reverse();
    let told = m.controller.status().told;
    println!("{line}: {told:?} {said:?} {:?}", m.said);
    (told, said.join("\n"))
}

fn does(m: &mut Machine, docks: &mut Docks, line: &str) -> bool {
    !matches!(types(m, docks, line).0, Told::Failed(_))
}

#[test]
fn docks_are_found_that_are_a_little_beside() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    m.rough = Rough::new(0.04, [0.4, 0.3], 0.315);
    assert!(does(&mut m, &mut docks, "COREXY_HOME_CALIBRATE"));
    for (dock, [by_x, by_y]) in [(2, [0.62, -0.38]), (7, [-0.45, 0.7])] {
        let at = [docks.at[dock][0] + by_x, docks.at[dock][1] + by_y];
        docks.at[dock] = at;
        // The head is not quite flush in it.
        m.docks = vec![[at[0], at[1] - 1.0, 2.0]];
        assert!(does(
            &mut m,
            &mut docks,
            &format!("INDX_DOCK_FIND DOCK={dock}\n")
        ));
        let z = m.position()[2];
        // Somebody lets go too early once.
        assert!(m.push([at[0], at[1] + 20.0, z]));
        assert!(does(&mut m, &mut docks, "INDX_DOCK_HERE"));
        assert!(m.position()[1] > at[1] + 15.0);
        assert!(m.push([at[0], at[1] - 0.9, z]));
        assert!(does(&mut m, &mut docks, "INDX_DOCK_HERE"));
        // And then it goes there by itself.
        assert!(does(&mut m, &mut docks, &format!("T{dock} S1\nP0")));
        assert!(docks.docks[dock].is_some());
    }
    assert_eq!((docks.taken, docks.put), (2, 2));
}

#[test]
fn its_cleaner_is_found() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    m.rough = Rough::new(0.04, [0.0; 2], 0.315);
    assert!(does(&mut m, &mut docks, "COREXY_HOME_CALIBRATE"));
    let by = [0.8, -1.1];
    let middle = 260.35 - 6.03 + by[0];
    m.walls = vec![[
        [middle - 0.845, 63.5 + 20.0],
        [middle + 0.845, 63.5 + 95.0 + by[1]],
    ]];
    assert!(does(&mut m, &mut docks, "INDX_BIN_FIND"));
    let kept = m.macros.kept();
    assert!(
        kept.contains("'indx_bin': [0.8") && kept.contains(", -1.1"),
        "{kept}"
    );
    // It is not there at all.
    m.walls.clear();
    assert!(!does(&mut m, &mut docks, "INDX_BIN_FIND"));
}

#[test]
fn it_is_seen_whether_the_gantry_is_square() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    // Nobody left a nozzle in those.
    (docks.docks[0], docks.docks[7]) = (None, None);
    for (askew, says) in [(0.3, "is square"), (-0.9, "is not square")] {
        m.docks = vec![[2.0, -30.0, 2.0], [259.0, -30.0 + askew, 2.0]];
        assert!(does(&mut m, &mut docks, "_SQUARE_BEGINS"));
        let asks = m.macros.says().asks.clone().expect("it says something");
        println!("{asks:?}");
        assert!(asks.title.contains(says), "{asks:?}");
        let words = asks.texts[0].split_whitespace();
        let by: f64 = words.filter_map(|word| word.parse().ok()).next().unwrap();
        // At 70 mm/s it goes 0.07 mm in the millisecond that is the least that is simulated.
        assert!((by - askew).abs() < 0.1, "{by} for {askew}");
        let z = m.position()[2];
        assert!(m.push([130.0, 100.0, z]));
    }
}

#[test]
fn a_nozzle_is_emptied_over_the_bin() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    let job = |tool: usize| {
        format!(
            "G90\nM83\nG28\nT{tool} S1\nM109 S215\nG1 X100 Y100 Z0.3 F9000\nG1 X120 E3 F1800\n\
             G1 E-0.8 F2400\nG1 Z30 F720\nM104 S0\n"
        )
    };
    m.start(&job(3));
    let from = m.position()[3];
    finish(&mut m, &mut docks, 900);
    let [x, y, _, e] = m.position();
    println!("{x} {y} {}", e - from);
    // There is where it is cleaned.
    assert!(x > 230.0 && y > 80.0, "{x} {y}");
    let by = m.controller.status().pulled.by;
    assert_eq!((by[3], by[5]), (8.0, -1.0), "{by:?}");
    // Another one is not pushed in for that, and it is once it prints again.
    m.start(&job(5));
    finish(&mut m, &mut docks, 900);
    let by = m.controller.status().pulled.by;
    assert_eq!((by[3], by[5]), (8.0, 8.0), "{by:?}");
    m.start(&job(3).replace("M104 S0\n", "G4 P3000\n"));
    let prints = |m: &Machine| (m.position()[0] - 119.0).abs() < 0.5 && m.position()[2] < 0.5;
    assert!(until(&mut m, &mut docks, 900, prints));
    let by = m.controller.status().pulled.by;
    assert_eq!((by[3], by[5]), (0.0, 8.0), "{by:?}");
}

#[test]
fn a_nozzle_that_was_just_taken_stays_on_if_filament_goes_back_first() {
    for (more, most, least) in [
        ("", 1.2, -0.8),
        ("G1 E1 F600\n", 1.2, 0.2),
        ("G1 E2 F600\n", 2.0, 1.2),
    ] {
        let Some((mut m, mut docks)) = printer(ONE[0], None) else {
            return;
        };
        m.start(&format!("P0\nG90\nM83\nG28\nT3 S1\nM109 S215\nM400\nG4 P500\n{more}G1 E-0.8 F2400\nM400\nG4 P2000\nM112\n"));
        let taken = |m: &Machine| {
            m.controller.status().heat[0] > 210.0 && m.controller.status().homed == [true; 3]
        };
        assert!(until(&mut m, &mut docks, 900, taken));
        let from = m.position()[3];
        let (mut up, mut down) = (0.0_f64, f64::MAX);
        for _ in 0..5000 {
            m.step();
            let e = m.position()[3] - from;
            (up, down) = (up.max(e), if up > 0.0 { down.min(e) } else { down });
            if m.controller.status().state != State::Running {
                break;
            }
        }
        println!("{more:?} {up} {down} {}", m.position()[3] - from);
        assert!((up - most).abs() < 0.05, "{up}");
        assert!((m.position()[3] - from - least).abs() < 0.05);
    }
}

#[test]
fn how_it_shakes_is_measured_in_the_head() {
    let Some((mut m, mut docks)) = printer(ONE[0], None) else {
        return;
    };
    let mut rings = motion_sim::rings::Rings::new([62.0, 45.0]);
    rings.samples_a_second = 1604.0;
    m.rings = Some(rings);
    m.start("G28\nSHAPER_CALIBRATE\n");
    let mut found = [None; 2];
    let is_idle = |m: &Machine| m.controller.status().state == State::Idle;
    for _ in 0..900_000 {
        m.step();
        docks.look(&mut m);
        if let Told::Shaped(axis, shaped) = m.controller.status().told {
            found[usize::from(axis)] = Some(shaped);
        }
        if is_idle(&m) {
            break;
        }
    }
    assert_eq!(
        m.controller.status().ended,
        Some(Ended::Done),
        "{:?}",
        m.said
    );
    for (found, rings) in found.into_iter().zip([62.0, 45.0]) {
        println!("{rings} Hz: {found:?}");
        let found = found.expect("something was found");
        assert!((found.hertz / rings - 1.0).abs() < 0.15 && found.left < 0.05);
    }
}
