// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every printer whose settings come with the app, as Klipper has them: each finds
//! its place and prints a square.

use hs_cnc::{Ended, Settings};
use hs_motion::Kinematics;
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
