// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every printer whose settings come with the app, as Klipper has them: each finds
//! its place and prints a square.

use hs_boards::Wiring;
use hs_cnc::{Boards, Ended, Settings};
use hs_motion::Kinematics;
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;

/// How many tests they are shared between, to run side by side.
const SHARES: usize = 4;

#[test]
fn the_first_share_prints() {
    prints(0);
}
#[test]
fn the_second_share_prints() {
    prints(1);
}
#[test]
fn the_third_share_prints() {
    prints(2);
}
#[test]
fn the_last_share_prints() {
    prints(3);
}

/// The same with the boards that they come with, each of which has Klipper on it: whether the
/// settings for those are right, and that everything is said that such a board has to be told.
/// Where on it each thing is wired is another place here, as the board that is not there has fewer
/// pins (`tools/own-board`).
#[test]
fn the_first_share_prints_with_its_own_board() {
    prints_with_its_own_board(0);
}
#[test]
fn the_second_share_prints_with_its_own_board() {
    prints_with_its_own_board(1);
}

#[test]
fn the_third_share_prints_with_its_own_board() {
    prints_with_its_own_board(2);
}
#[test]
fn the_last_share_prints_with_its_own_board() {
    prints_with_its_own_board(3);
}

/// Puts everything where there is a pin: what measures has one of the first sixteen.
fn placed(wires: &str) -> String {
    let mut places = Vec::new();
    let (mut sees, mut section) = (0, "");
    let mut out = String::new();
    for line in wires.lines() {
        if line.starts_with('[') {
            section = line;
        }
        let (key, value) = line.split_once(": ").unwrap_or((line, ""));
        let is_pin = key.ends_with("_pin") || key == "pin" || key == "pins";
        match key {
            // They answer on the wire that they are told on here.
            "tx_pin" => {}
            _ if !is_pin || value.contains("virtual_endstop") => out += &format!("{line}\n"),
            _ => {
                let is_name = |c: char| c.is_alphanumeric() || c == '.';
                let mut all = Vec::new();
                for pin in value.split(',') {
                    let bare = pin.trim().trim_start_matches(|c| !is_name(c));
                    let marks = &pin.trim()[..pin.trim().len() - bare.len()];
                    let at = places.iter().position(|(was, _)| was == bare);
                    let at = at.unwrap_or_else(|| {
                        let to = if key == "sensor_pin" && section != "[bltouch]" {
                            sees += 1;
                            sees - 1
                        } else {
                            16 + places.len()
                        };
                        places.push((bare.to_string(), to));
                        places.len() - 1
                    });
                    let to = places[at].1;
                    let port = char::from(b"ABCD"[to / 16]);
                    all.push(format!("{marks}P{port}{}", to % 16));
                }
                out += &format!("{key}: {}\n", all.join(", "));
            }
        }
    }
    out
}

fn prints_with_its_own_board(share: usize) {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return;
    };
    let text = include_str!("../../../web/printers/klipper.json");
    let all: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut wrong = Vec::new();
    let configs = all["configs"].as_object().unwrap();
    let only = std::env::var("ONLY").unwrap_or_default();
    let whole = configs.iter().filter(|(name, of)| {
        of["wires"].is_string() && (only.is_empty() || only.split(",").any(|o| name.contains(o)))
    });
    for (name, of) in whole.skip(share).step_by(SHARES) {
        let settings = of["settings"].as_str().unwrap();
        // Somebody has to say how it is connected.
        let wires = placed(of["wires"].as_str().unwrap()).replace("/dev/ttyAMA0", "uart1");
        let mut text = format!("{settings}{wires}[home_secure]\nfilament_path: 400\n");
        if name.contains("cr30") {
            text += "belt_clear: 250\n";
        }
        let mut room = None;
        let read = Wiring::read(&text, &mut room);
        let (settings, wiring) = read.unwrap_or_else(|why| panic!("{name}: {why:?}"));
        assert_eq!(wiring.takes().motors[..4], [true; 4], "{name}");
        let limits = settings.profile.engine.limits;
        let [x, y] = match settings.profile.engine.machine.kinematics {
            Kinematics::Delta(_) => [0.0; 2],
            _ => [0, 1].map(|i| (limits.min[i] + limits.max[i]) / 2.0),
        };
        let start = [x - 7.0, y + 11.0, 20.0].map(f64::from);
        let mut machine =
            Machine::new(settings.profile, start).with_boards(Sim::new(&path, settings, wiring, 0));
        let is_ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
        if !machine.until(20, is_ready) {
            wrong.push(format!("{name}: {:?}", machine.controller.status().boards));
            continue;
        }
        machine.blocks[0].set(200.0);
        machine.run(700);
        let z = 0.3 + limits.min[2].max(0.0);
        let (a, b) = (x - 10.0, x + 10.0);
        machine.start(&format!(
            "G28\nG90\nM83\nM109 S200\nM106 S128\nG1 Z{z} F300\nG1 X{a} Y{y} F6000\nG92 E0\n\
             G1 X{b} E1 F1800\nG1 X{a} E1\n"
        ));
        let done = machine.finish(2000);
        machine.run(150);
        let status = machine.controller.status();
        let [at, .., fed] = machine.position();
        let is_there = (at - f64::from(a)).abs() < 0.05 && (fed - 2.0).abs() < 0.01;
        if !done || status.ended != Some(Ended::Done) || !is_there {
            let position = machine.position();
            wrong.push(format!(
                "{name}: {:?} {:?} {position:?}",
                status.state, status.ended
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn prints(share: usize) {
    let text = include_str!("../../../web/printers/klipper.json");
    let all: serde_json::Value = serde_json::from_str(text).unwrap();
    let configs = all["configs"].as_object().unwrap();
    let mut kinds = [0; 4];
    let mut wrong = Vec::new();
    for (i, (name, settings)) in configs.iter().enumerate() {
        // What a person has to say about each, as nobody else knows.
        let mut text = String::from(settings["settings"].as_str().unwrap());
        text += "[home_secure]\nfilament_path: 400\n";
        if name.contains("cr30") {
            text += "belt_clear: 250\n";
        }
        let settings = Settings::read(&text).unwrap_or_else(|why| panic!("{name}: {why:?}"));
        let profile = settings.profile;
        let limits = &profile.engine.limits;
        let round = matches!(profile.engine.machine.kinematics, Kinematics::Delta(_));
        let middle = match round {
            true => [0.0; 2],
            false => [0, 1].map(|i| (limits.min[i] + limits.max[i]) / 2.0),
        };
        for (count, is) in kinds.iter_mut().zip([
            round,
            profile.probe.is_some(),
            profile.bed.is_some(),
            profile.belt.is_some(),
        ]) {
            *count += u32::from(is);
        }
        if i % SHARES != share {
            continue;
        }
        // The mesh starts from what is felt where Z is found.
        fn slope(x: f64, y: f64) -> f64 {
            0.001 * x - 0.0007 * y
        }
        let start = [middle[0] - 7.0, middle[1] + 11.0, 20.0].map(f64::from);
        let mut machine = Machine::new(profile, start);
        if profile.bed.is_some() {
            machine.bed = slope;
        }
        machine.watch();
        let [x, y] = middle;
        let (a, b, c, d) = (x - 10.0, x + 10.0, y - 10.0, y + 10.0);
        // Some start above zero.
        let z = 0.3 + limits.min[2].max(0.0);
        machine.start(&format!(
            "G28\nG90\nM83\nM109 S200\nG1 Z{z} F300\nG1 X{a} Y{c} F6000\nG1 X{b} E1 F1800\n\
             G1 Y{d} E1\nG1 X{a} E1\nG1 Y{c} E1\n"
        ));
        let done = machine.finish(2000);
        let status = machine.controller.status();
        if !done || status.ended != Some(Ended::Done) || machine.motors.bad_pulses > 0 {
            wrong.push(format!("{name}: {:?} {:?}", status.state, status.ended));
            continue;
        }
        let path = machine.path.as_ref().unwrap();
        let laid = path
            .windows(2)
            .filter(|w| w[1][3] > w[0][3] && (w[1][0], w[1][1]) != (w[0][0], w[0][1]));
        let gaps: Vec<f64> = laid
            .map(|w| w[1][2] - (machine.bed)(w[1][0], w[1][1]))
            .collect();
        let low = gaps.iter().copied().fold(f64::MAX, f64::min);
        let high = gaps.iter().copied().fold(f64::MIN, f64::max);
        // On a belt Z starts wherever it is.
        let off = if profile.belt.is_some() {
            20.0
        } else {
            limits.min[2].max(0.0).into()
        };
        // Switches set zero to where the bed would be if it were flat, here.
        let switched = profile.probe.is_some_and(|probe| !probe.homes) && profile.bed.is_some();
        let off = off
            - if switched {
                slope(middle[0].into(), middle[1].into())
            } else {
                0.0
            };
        if gaps.len() < 100 || low < off + 0.27 || high > off + 0.33 {
            wrong.push(format!(
                "{name}: {} points, {low:.3} to {high:.3}",
                gaps.len()
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Deltas, probes, beds that are measured, and belts.
    assert_eq!(kinds, [6, 22, 21, 1]);
}
