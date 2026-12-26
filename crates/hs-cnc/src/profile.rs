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
    /// Burns it away with light.
    Laser,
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

/// Something at the nozzle's side that feels the bed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// Where it is, seen from the nozzle, X and Y, in millimetres.
    pub offset: [f32; 2],
    /// How high the nozzle is when it feels the bed, in millimetres.
    pub height: f32,
    /// How fast to feel for the bed, mm/s.
    pub speed: f32,
    /// Whether it has a pin that a servo signal puts out and in, as a BLTouch.
    pub pin: bool,
    /// Whether it is Z's switch as well. If not, it is [`Inputs::probe`](crate::Inputs).
    pub homes: bool,
}

/// Where to measure how flat the bed is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BedArea {
    /// The first place, X and Y, in millimetres.
    pub min: [f32; 2],
    /// The last.
    pub max: [f32; 2],
    /// How many places each way.
    pub count: [usize; 2],
    /// How high the head follows the bed whole, and from where on not at all.
    pub fade: [f32; 2],
}

/// What says whether there is filament.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FilamentSensor {
    /// Nothing does.
    #[default]
    None,
    /// A switch that is pressed while there is some: Klipper's `[filament_switch_sensor]`.
    Switch,
    /// A wheel that filament turns as it goes by, and whose pin changes at least once in so
    /// many millimetres of it: Klipper's `[filament_motion_sensor]`.
    Wheel(f32),
}

/// What keeps a laser's beam in. Its light itself is
/// [`MachineConfig::beam`](hs_motion::MachineConfig).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Laser {
    /// It has a lid or a door that says whether it is shut: [`Inputs::open`](crate::Inputs).
    pub lid: bool,
    /// Something says whether it is cooled: [`Inputs::uncooled`](crate::Inputs).
    pub cooling: bool,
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
    /// How each axis homes. With [`Kinematics::Delta`](hs_motion::Kinematics) these
    /// are the three carriages, and all of them home at once.
    pub home: [HomeConfig; 3],
    /// Where X and Y have to be to home Z, if it matters.
    pub home_z_over: Option<[f32; 2]>,
    /// What feels the bed, if anything does.
    pub probe: Option<Probe>,
    /// Where the bed is measured before the first job after it is switched on, if
    /// it is: that takes a probe.
    pub bed: Option<BedArea>,
    /// The bed is a belt, and Z moves it. How far it goes on when something is done,
    /// for that to fall off, in millimetres.
    pub belt: Option<f32>,
    /// The nozzle and the bed.
    pub heaters: [Option<HeaterConfig>; 2],
    /// Filament is not pushed through a nozzle colder than this, °C.
    pub coldest: f32,
    /// How far to lift out of the way in a pause, in millimetres.
    pub lift: f32,
    /// How much filament to pull back in a pause, in millimetres.
    pub retract: f32,
    /// Fastest the spindle turns, in turns a minute. Zero for none. For a laser, the number
    /// behind an `S` that is its full power.
    pub spindle: f32,
    /// What a laser has to keep people safe.
    pub laser: Option<Laser>,
    /// What says whether there is filament.
    pub sensor: FilamentSensor,
    /// For X, Y, Z and the filament, if nobody has measured yet how far one turn of its
    /// motor goes: the millimetres that `engine` has for one, which are not true. It
    /// only turns to be measured then.
    pub unmeasured: [Option<f32>; 4],
}

impl Profile {
    /// Whether nothing moves the head up and down, or the bed: Z is one place then, and
    /// always known. Many lasers are like that.
    pub fn is_flat(&self) -> bool {
        let limits = &self.engine.limits;
        self.kind == Kind::Laser && limits.min[2] == limits.max[2]
    }

    /// The axes that know where they are before anything has homed.
    pub(crate) fn known(&self) -> [bool; 3] {
        [false, false, self.belt.is_some() || self.is_flat()]
    }
}
