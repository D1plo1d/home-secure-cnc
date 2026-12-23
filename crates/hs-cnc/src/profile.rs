// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::HeaterConfig;
use hs_motion::EngineConfig;

/// What kind of machine it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Lays down plastic.
    Printer,
    /// Cuts material away.
    Mill,
}

/// How an axis finds out where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeConfig {
    /// Whether the switch is at the high end.
    pub at_max: bool,
    /// Where the axis is when the switch is just pressed, in millimetres.
    pub at: f32,
    /// Speed to look for it, mm/s.
    pub fast: f32,
    /// Speed to touch it again for an exact place, mm/s.
    pub slow: f32,
    /// How far to back off in between, in millimetres.
    pub back_off: f32,
}

/// Everything about one model of machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// What kind of machine it is.
    pub kind: Kind,
    /// Motors, limits and tuning.
    pub engine: EngineConfig,
    /// The order in which to home the axes.
    pub home_order: [usize; 3],
    /// How each axis homes.
    pub home: [HomeConfig; 3],
    /// Where X and Y have to be to home Z, if it matters.
    pub home_z_over: Option<[f32; 2]>,
    /// The nozzle and the bed.
    pub heaters: [Option<HeaterConfig>; 2],
    /// Filament is not pushed through a nozzle colder than this, °C.
    pub coldest: f32,
    /// How far to lift out of the way in a pause, in millimetres.
    pub lift: f32,
    /// How much filament to pull back in a pause, in millimetres.
    pub retract: f32,
    /// Fastest the spindle turns, in turns a minute. Zero for none.
    pub spindle: f32,
}
