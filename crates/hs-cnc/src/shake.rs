// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding out how the head shakes, with an accelerometer on it: Klipper's `SHAPER_CALIBRATE`.
//! This has its settings, and what is said of it between those who take part: the controller has
//! the head be shaken, the board that the accelerometer is on tells what that measures, and
//! `hs-shake` works out on the other core what suits that.

use crate::config::{Config, Why, Wrong, places, wrong};

/// The most places at which the head is shaken.
pub const SHAKES: usize = 4;
/// The accelerometers that are known. All but the first can be asked by two wires, too, and the
/// last two only by two.
pub const ACCELEROMETERS: [&str; 6] = [
    "adxl345", "lis2dw", "lis3dh", "bmi160", "mpu9250", "icm20948",
];

/// Klipper's `[resonance_tester]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shakes {
    /// Where the head is shaken, in millimetres.
    pub places: [Option<[f32; 3]>; SHAKES],
    /// Whether anything measures that along X, and along Y.
    pub axes: [bool; 2],
    /// How fast it goes there, in mm/s.
    pub speed: f32,
    /// How it is shaken, unless a command says otherwise.
    pub how: Shake,
}

/// How the head is shaken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    /// From which frequency to which, in Hz, and how much higher it is a second later.
    pub hertz: [f32; 2],
    /// See `hertz`.
    pub faster: f32,
    /// How hard, in mm/s² for each Hz.
    pub accel: f32,
    /// How hard it sways meanwhile, in mm/s², and how long there and back takes, in seconds.
    pub sway: [f32; 2],
    /// By how much corners may be rounded, in millimetres.
    pub smooth: f32,
}

/// One time that the head is shaken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaking {
    /// 0 for X, 1 for Y.
    pub axis: u8,
    /// Whether it is at the first place for that, and whether at the last.
    pub is_first: bool,
    /// See `is_first`.
    pub is_last: bool,
    /// The highest frequency, in Hz.
    pub most: f32,
    /// See [`Shake::smooth`].
    pub smooth: f32,
    /// How fast the machine goes round a right angle, in mm/s.
    pub corner: f32,
}

/// What is measured, one after the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shaken {
    /// It begins.
    Begins(Shaking),
    /// The accelerometer has said this, in steps of its own.
    Sample([i16; 3]),
    /// Something that it has said got lost.
    Skips,
    /// It is over, and there were so many samples a second.
    Ends(f32),
}

/// What suits an axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaped {
    /// One of [`Shaper::NAMES`](hs_motion::Shaper::NAMES).
    pub name: &'static str,
    /// Its frequency, in Hz.
    pub hertz: f32,
    /// How much of the ringing it leaves, from 0 to 1.
    pub left: f32,
    /// By how much it rounds corners, in millimetres.
    pub smooth: f32,
    /// More acceleration than this rounds them too much, in mm/s².
    pub accel: f32,
}

/// Which section has the accelerometer for X, or for Y.
pub fn accelerometer<'a>(config: &Config<'a>, axis: usize) -> Option<&'a str> {
    let section = "resonance_tester";
    let key = ["accel_chip_x", "accel_chip_y"][axis];
    let name = config
        .get(section, key)
        .or_else(|| config.get(section, "accel_chip"))?;
    accelerometers(config).find(|section| *section == name)
}

/// Every accelerometer that a board of the printer's own can ask, in the order of the settings:
/// [`Want::Shakes`](crate::Want).
pub fn accelerometers<'a>(config: &Config<'a>) -> impl Iterator<Item = &'a str> {
    config.sections().filter(|name| is_asked(config, name))
}

fn is_asked(config: &Config<'_>, name: &str) -> bool {
    let kind = name.split_ascii_whitespace().next().unwrap_or("");
    if !ACCELEROMETERS.contains(&kind) {
        return false;
    }
    match config.get(name, "cs_pin") {
        Some(pin) => config.is_on_board(pin),
        // By two wires, which most of them can.
        None => {
            let board = config.get(name, "i2c_mcu").unwrap_or("mcu").trim();
            kind != "adxl345" && config.boards().any(|(it, _)| it == board)
        }
    }
}

/// Reads that. Nothing if there is no accelerometer that it knows how to ask: on a board of the
/// printer's own.
pub(crate) fn shakes(config: &Config<'_>) -> Result<Option<Shakes>, Wrong> {
    let section = "resonance_tester";
    let axes = [0, 1].map(|axis| accelerometer(config, axis).is_some());
    if axes == [false; 2] {
        return Ok(None);
    }
    let places = places(config, section, "probe_points")?;
    if places[0].is_none() {
        return Err(wrong(section, "probe_points", Why::Missing));
    }
    let or = |key, usual, range| config.number_or(section, key, usual, range);
    let least = or("min_freq", 5.0, 1.0..=300.0)?;
    Ok(Some(Shakes {
        places,
        axes,
        speed: or("move_speed", 50.0, 0.1..=1000.0)?,
        how: Shake {
            hertz: [least, or("max_freq", 135.0, least..=300.0)?],
            faster: or("hz_per_sec", 1.0, 0.1..=2.0)?,
            accel: or("accel_per_hz", 60.0, 0.1..=500.0)?,
            sway: [
                or("sweeping_accel", 400.0, 0.1..=10_000.0)?,
                or("sweeping_period", 1.2, 0.0..=10.0)?,
            ],
            smooth: or("max_smoothing", f32::INFINITY, 0.05..=f32::INFINITY)?,
        },
    }))
}
