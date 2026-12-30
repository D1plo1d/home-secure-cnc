// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the settings of a motor and of what drives it, and writes what goes into each register:
//! at first, before its motor runs until it is stopped, after that, once nothing moves, and once
//! something does again.
//! `tools/klipper/drivers.py` compares that with Klipper.

use std::io::Read;

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    // Lines with a kind of chip, one of its registers and what it holds: what `DUMP_TMC` says of those.
    if std::env::args().any(|is| is == "says") {
        for line in text.lines() {
            let mut parts = line.split(' ');
            let mut next = || parts.next().unwrap();
            let mut all = hs_boards::shows(next());
            let name = next();
            let register = all.find(|it| {
                it.name.split('@').next() == name.split('@').next()
                    && (it.name == name || name == "IOIN")
            });
            println!("{}", register.unwrap().says(next().parse().unwrap()));
        }
        return;
    }
    let config = hs_cnc::Config::new(&text);
    let number = |key| {
        config
            .get("stepper_x", key)
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    let microsteps = number("microsteps");
    let steps = 200.0 * microsteps / number("rotation_distance");
    let section = hs_boards::driver_section(&config, "stepper_x").unwrap();
    let mut is = hs_boards::driver_registers(&config, section, microsteps as u32, steps).unwrap();
    let (idle, busy) = (is.idles(true), is.idles(false));
    for all in [&is.all, &is.feels[0], &is.feels[1], &idle, &busy] {
        let all: Vec<_> = all
            .iter()
            .map(|(at, is)| format!("{at:x}={is:x}"))
            .collect();
        println!("{}", all.join(" "));
    }
}
