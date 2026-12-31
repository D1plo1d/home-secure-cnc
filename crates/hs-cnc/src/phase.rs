// SPDX-License-Identifier: AGPL-3.0-or-later

//! Phase stepping: the motors of X and Y get exactly the current that is right for where they are to be, instead of steps
//! that their drivers make something of. It takes a board whose Klipper can do that, as github.com/hyiger/coreone-indx-klipper
//! (GPLv3) can for Prusa's xBuddy. No motor is quite even, and so each is given a little more or a little less in some places:
//! how much is found out with an accelerometer, about as Prusa's firmware does it (`feature/phase_stepping/calibration.cpp`,
//! GPLv3). This has the settings, and what is said of it between those who take part, as [`shake`](crate::shake) has.

use crate::config::{Config, Why, Wrong, full_steps, wrong};
use hs_motion::Kinematics;

/// The unevenness that comes back once, twice, up to so many times in a round of a motor's magnets, which is four whole
/// steps.
pub const WAVES: usize = 4;

/// How much further on the current is than it would be, in 1024ths of a round, and where in a round that begins, in the
/// same.
pub type Wave = [f32; 2];

/// Of a motor: each wave, for when it goes forwards, and for when it goes backwards.
pub type Evens = [[Wave; WAVES]; 2];

/// `[phase_stepping]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phase {
    /// Whether it is used, once X and Y know where they are and a print runs. Not unless somebody says so.
    pub enabled: bool,
    /// What was found out about the motors of X and Y.
    pub evens: [Evens; 2],
    /// How that is found out.
    pub tune: Tune,
}

/// What there is to know for finding out how uneven a motor is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    /// How far a belt goes in a round of its motor's magnets, in millimetres.
    pub round: f32,
    /// Between which speeds of the belt is looked for the one at which it shakes most, in mm/s.
    pub speeds: [f32; 2],
}

/// One way along a belt while an accelerometer listens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    /// Which it is, from 0 for each motor.
    pub no: u16,
    /// Whether that is Y's motor and not X's, and whether it goes backwards.
    pub motor: u8,
    /// See `motor`.
    pub back: bool,
    /// How fast the belt goes, in mm/s, and for how long is listened, in seconds.
    pub speed: f32,
    /// See `speed`.
    pub seconds: f32,
    /// What evens the motor out meanwhile.
    pub evens: Evens,
    /// Which wave becomes another while it goes, from 1, or none, and from what it does to what.
    pub wave: u8,
    /// See `wave`.
    pub from: Wave,
    /// See `wave`.
    pub to: Wave,
}

/// What comes after a [`Pass`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Passed {
    /// Another one.
    Next(Pass),
    /// That is what evens the motor out, and how much each of those two ways still shakes beside what it did, on average.
    Evens(Evens, [f32; 2]),
    /// It shakes no less with that than without it.
    Useless,
}

/// What the boards are to do about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phased {
    /// Whether X and Y go like that. Everything rests while this changes: see
    /// [`Inputs::phased`](crate::Inputs::phased).
    pub on: bool,
    /// What evens their motors out.
    pub evens: [Evens; 2],
    /// The way that is about to be gone, or being gone, and how long it takes to be as fast as that, in seconds.
    pub pass: Option<(Pass, f32)>,
}

impl Pass {
    /// The first of all.
    pub fn first(motor: u8, tune: &Tune) -> Self {
        Self {
            no: 0,
            motor,
            back: false,
            speed: tune.speeds[0],
            seconds: LISTENS,
            evens: Evens::default(),
            wave: 0,
            from: [0.0; 2],
            to: [0.0; 2],
        }
    }
}

/// How long is listened at each speed, in seconds.
pub const LISTENS: f32 = 0.5;

const SECTION: &str = "phase_stepping";

/// Reads that. It takes a motor for each belt.
pub(crate) fn phase(
    config: &Config<'_>,
    kinematics: &Kinematics,
) -> Result<Option<Phase>, Wrong> {
    if !config.has(SECTION) {
        return Ok(None);
    }
    if !matches!(kinematics, Kinematics::CoreXy | Kinematics::Cartesian) {
        return Err(wrong(SECTION, "enabled", Why::Unsupported));
    }
    let mut evens = [Evens::default(); 2];
    let keys = [
        ["x_1", "x_2", "x_3", "x_4"],
        ["y_1", "y_2", "y_3", "y_4"],
    ];
    for (evens, keys) in evens.iter_mut().zip(keys) {
        for (wave, key) in keys.into_iter().enumerate() {
            let mut all = config.list(SECTION, key);
            let no = || wrong(SECTION, key, Why::Number);
            if config.get(SECTION, key).is_none() {
                continue;
            }
            for evens in evens.iter_mut() {
                let [much, from] = [all.next(), all.next()].map(|it| it.flatten().ok_or(no()));
                evens[wave] = [much?, from?];
                // As much as `mag_limit` of the Klipper for that has it: beyond, a motor would go backwards.
                let most = MOST / (wave + 1) as f32;
                let is_sound = (0.0..=most).contains(&evens[wave][0])
                    && (-1024.0..=1024.0).contains(&evens[wave][1]);
                is_sound.then_some(()).ok_or(no())?;
            }
            if all.next().is_some() {
                return Err(no());
            }
        }
    }
    let far = config.number_or("stepper_x", "rotation_distance", 40.0, 0.01..=1000.0)?;
    // Prusa's `speed_range` of 400 whole steps in a turn is in turns a second.
    let least = config.number_or(SECTION, "speed_min", 0.2 * far, 1.0..=100.0)?;
    let tune = Tune {
        round: far / full_steps(config, "stepper_x")? * 4.0,
        speeds: [
            least,
            config.number_or(SECTION, "speed_max", 4.0 * far, least..=500.0)?,
        ],
    };
    Ok(Some(Phase {
        enabled: config.is_yes(SECTION, "enabled"),
        evens,
        tune,
    }))
}

/// How much further on a current may be at most, in 1024ths of a round, for the first wave.
pub const MOST: f32 = 120.0;
