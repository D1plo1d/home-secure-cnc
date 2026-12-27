// SPDX-License-Identifier: AGPL-3.0-or-later

//! Has the heaters of a `printer.cfg` looked after for a while, with sensors that read what
//! they are told: for `tools/klipper/heat.py`, which has Klipper do the same.
//!
//! `heat <printer.cfg> <told> <out>`: a row every 0.3 s, all numbers 8 bytes, the lowest
//! first. Told are the share of the supply that the nozzle's and the bed's pin have, and what
//! each heater is asked for before that, or nothing (NaN); less than nothing has it find out
//! its settings at that temperature. Out come for each of the two: what it reads, the power,
//! what is made of the readings, whether it is there, what is wrong with it, `pid_kp`,
//! `pid_ki` and `pid_kd` once they are found out, and what it is asked for.

use hs_cnc::{HeatFault, Heater, Settings};
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn said(name: &str, why: &std::io::Error) -> String {
    format!("{name}: {why}")
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config, told, out] = args.as_slice() else {
        return Err("usage: heat <printer.cfg> <told> <out>".into());
    };
    let text = std::fs::read_to_string(config).map_err(|e| said(config, &e))?;
    let settings = Settings::read(&text).map_err(|why| format!("{config}: {why:?}"))?;
    let bytes = std::fs::read(told).map_err(|e| said(told, &e))?;
    let numbers: Vec<f64> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|eight| f64::from_le_bytes(*eight))
        .collect();
    let mut heaters = settings.profile.heaters.map(|h| h.map(Heater::new));
    let mut faults = [None; 2];
    let mut rows = Vec::new();
    for row in numbers.as_chunks::<4>().0 {
        for i in 0..2 {
            let Some(heater) = heaters[i].as_mut() else {
                rows.extend([f64::NAN; 9]);
                continue;
            };
            let asked = row[2 + i] as f32;
            if asked >= 0.0 {
                heater.set(asked);
            } else if asked < 0.0 {
                heater.tune(-asked);
            }
            let read = settings.sensors[i].read(row[i] as f32);
            let power = match heater.step(Some(read)) {
                Ok(power) if faults[i].is_none() => power,
                Ok(_) => 0.0,
                Err(fault) => {
                    faults[i].get_or_insert(fault);
                    0.0
                }
            };
            let wrong = match faults[i] {
                None => 0.0,
                Some(HeatFault::Sensor) => 1.0,
                Some(HeatFault::TooHot) => 2.0,
                Some(HeatFault::NotHeating) => 3.0,
                Some(HeatFault::LosingHeat) => 4.0,
            };
            let ready = f64::from(u8::from(heater.is_ready()));
            rows.extend([read, power, heater.now()].map(f64::from));
            rows.extend([ready, wrong]);
            rows.extend(heater.tuned().unwrap_or([0.0; 3]).map(f64::from));
            rows.push(f64::from(heater.target()));
        }
    }
    let bytes: Vec<u8> = rows.into_iter().flat_map(f64::to_le_bytes).collect();
    std::fs::write(out, bytes).map_err(|e| said(out, &e))
}
