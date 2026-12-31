// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding out how the head shakes, with an accelerometer on it: Klipper's `SHAPER_CALIBRATE`.
//! This has its settings, and what is said of it between those who take part: the controller has
//! the head be shaken, the board that the accelerometer is on tells what that measures, and
//! `hs-shake` works out on the other core what suits that.

use crate::config::{Config, Why, Wrong, places, wrong};
use crate::phase::{Pass, Passed, Tune};

/// The most places at which the head is shaken.
pub const SHAKES: usize = 4;
/// The accelerometers that are known. All but the first can be asked by two wires, too, and the
/// two after that only by two. The last is the one in the head of an INDX, which that has asked by itself.
pub const ACCELEROMETERS: [&str; 7] = [
    "adxl345",
    "lis2dw",
    "lis3dh",
    "bmi160",
    "mpu9250",
    "icm20948",
    "indx_accelerometer",
];

/// Klipper's `[resonance_tester]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shakes {
    /// Where the head is shaken, in millimetres.
    pub places: [Option<[f32; 3]>; SHAKES],
    /// What measures that along X, Y and Z, if anything does: one of [`accelerometers`].
    pub chips: [Option<u8>; 3],
    /// How fast it goes there, in mm/s.
    pub speed: f32,
    /// How it is shaken, unless a command says otherwise.
    pub how: Shake,
    /// And along Z: the highest frequency, how hard, and how hard it sways.
    pub how_z: [f32; 3],
}

/// What a command wants to have shaken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShakePlan {
    /// Which ways, one after the other: a millimetre of each.
    pub along: [Option<[f32; 3]>; 2],
    /// Which accelerometers are to measure it, as bits, if not those that go with the way.
    pub chips: u8,
    /// Where, if not at the places in the settings.
    pub at: Option<[f32; 3]>,
    /// Whether to find a shaper for it, and not only where it rings.
    pub finds: bool,
    /// Whether what is measured is recorded as well.
    pub records: bool,
    /// Whether it is shaped meanwhile.
    pub is_shaped: bool,
    /// How.
    pub how: Shake,
}

impl ShakePlan {
    /// Which accelerometers measure it that way, as bits.
    pub fn chips(&self, shakes: &Shakes, which: usize) -> u8 {
        let along = self.along.get(which).copied().flatten().unwrap_or_default();
        if self.chips != 0 {
            return self.chips;
        }
        let all = (0..3).filter(|i| along[*i] != 0.0);
        let all = all.filter_map(|i| shakes.chips[i]);
        all.fold(0, |all, chip| all | 1 << chip)
    }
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
    /// Which way: one of [`ShakePlan::along`].
    pub axis: u8,
    /// And what that is.
    pub along: [f32; 3],
    /// Which of [`accelerometers`] measures it.
    pub chip: u8,
    /// Whether a shaper is to be found, and not only where it rings.
    pub finds: bool,
    /// Whether it is the first time for that, and whether the last.
    pub is_first: bool,
    /// See `is_first`.
    pub is_last: bool,
    /// The highest frequency, in Hz.
    pub most: f32,
    /// See [`Shake::smooth`].
    pub smooth: f32,
    /// How fast the machine goes round a right angle, in mm/s.
    pub corner: f32,
    /// Where it is shaken, if that is at several places.
    pub at: Option<[f32; 3]>,
    /// Whether several accelerometers measure it, or some were asked for.
    pub is_named: bool,
    /// The head is not shaken, but goes one way for what makes its motors even: only that is listened to.
    pub pass: Option<(Pass, Tune)>,
}

/// How many can be recorded: accelerometers, and from [`ANGLE_TAPE`] on what says how far a motor has turned.
pub const TAPES: usize = 16;
/// See [`TAPES`].
pub const ANGLE_TAPE: u8 = 8;

/// What is recorded of one of them, one after the other: Klipper's `ACCELEROMETER_MEASURE`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taped {
    /// From now on.
    Begins,
    /// It has said this, in steps of its own. How far a motor has turned is the first of these, in 65,536ths of a
    /// turn.
    Sample([i16; 3]),
    /// So many got lost.
    Skips(u16),
    /// That was all. There were so many a second, and the first was so many microseconds after the chip was
    /// switched on.
    Ends(f32, u64),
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
    /// This is recorded of one of them, whatever else is going on.
    Tape(u8, Taped),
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

/// Where it rings most: frequencies, in Hz, and how much there is of each beside the first.
pub type Rings = [[f32; 2]; 5];

/// What has come of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rang {
    /// What suits that.
    Suits(Shaped),
    /// Where it rings.
    Rings(Rings),
    /// What comes after a [`Pass`].
    Passed(Passed),
}

/// Which section has the accelerometer for X, Y or Z, and which of [`accelerometers`] that is.
pub fn accelerometer<'a>(config: &Config<'a>, axis: usize) -> Option<(u8, &'a str)> {
    let section = "resonance_tester";
    let key = ["accel_chip_x", "accel_chip_y", "accel_chip_z"][axis];
    let usual = || (axis < 2).then(|| config.get(section, "accel_chip"));
    let name = config.get(section, key).or_else(|| usual().flatten())?;
    let mut all = (0_u8..).zip(accelerometers(config));
    all.find(|(_, section)| *section == name.trim())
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
    let chips = [0, 1, 2].map(|axis| accelerometer(config, axis).map(|(which, _)| which));
    if chips == [None; 3] {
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
        chips,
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
        how_z: [
            or("max_freq_z", 100.0, least..=300.0)?,
            or("accel_per_hz_z", 15.0, 0.1..=500.0)?,
            or("sweeping_accel_z", 50.0, 0.1..=10_000.0)?,
        ],
    }))
}
