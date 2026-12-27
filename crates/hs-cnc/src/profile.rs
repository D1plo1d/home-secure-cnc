// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::HeaterConfig;
use hs_motion::EngineConfig;

/// What a machine makes something with, and so what kind of job it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A print head: lays down plastic.
    Printer,
    /// A spindle: cuts material away.
    Mill,
    /// A laser: burns it away with light.
    Laser,
}

impl Kind {
    /// All there are, in the order of their numbers.
    pub const ALL: [Self; 3] = [Self::Printer, Self::Mill, Self::Laser];
}

/// The tools of one machine: one or more [`Kind`]s. Only one of them works at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tools(u8);

impl Tools {
    /// A machine with this one alone.
    pub const fn only(kind: Kind) -> Self {
        Self(1 << kind as u8)
    }

    /// The same with this one as well.
    #[must_use]
    pub const fn with(self, kind: Kind) -> Self {
        Self(self.0 | 1 << kind as u8)
    }

    /// Whether it has this one.
    pub const fn has(self, kind: Kind) -> bool {
        self.0 & (1 << kind as u8) != 0
    }

    /// Whether it has more than one.
    pub const fn is_mixed(self) -> bool {
        self.0.count_ones() > 1
    }

    /// The one that is in use when the machine is switched on, and that the places of the
    /// others are measured from: the print head, or else the spindle.
    pub const fn first(self) -> Kind {
        if self.has(Kind::Printer) {
            Kind::Printer
        } else if self.has(Kind::Mill) {
            Kind::Mill
        } else {
            Kind::Laser
        }
    }

    /// Each of them.
    pub fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::ALL.into_iter().filter(move |kind| self.has(*kind))
    }
}

/// How an axis finds out where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeConfig {
    /// There is no switch: a person pushes the axis to its end, with the motors off, and says
    /// so ([`Command::Here`](crate::Command)).
    pub by_hand: bool,
    /// Whether the switch, or where it is pushed to, is at the high end.
    pub at_max: bool,
    /// Where the axis is when the switch is just pressed, or when it has been pushed to its
    /// end, in millimetres.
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

/// What makes a laser's light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A module with laser diodes, cooled by a fan of its own.
    Diode,
    /// A glass or metal tube with CO₂, on a power supply of many kilovolts. Water or a fan
    /// has to cool it, or it cracks.
    Co2,
}

/// A laser, and what keeps its beam in. Its light itself is
/// [`MachineConfig::beam`](hs_motion::MachineConfig).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laser {
    /// What makes the light.
    pub source: Source,
    /// The number behind an `S` that is its full power.
    pub scale: f32,
    /// It has a lid or a door that says whether it is shut: [`Inputs::open`](crate::Inputs).
    pub lid: bool,
    /// Something says whether it is cooled: [`Inputs::uncooled`](crate::Inputs).
    pub cooling: bool,
}

/// Everything about one model of machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// What it makes things with.
    pub tools: Tools,
    /// Where each [`Kind`] of tool is, seen from [`Tools::first`], X and Y, in millimetres.
    pub offset: [[f32; 2]; 3],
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
    /// Fastest the spindle turns, in turns a minute. Zero for none.
    pub spindle: f32,
    /// The laser, if it has one.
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
        !self.tools.has(Kind::Printer)
            && !self.tools.has(Kind::Mill)
            && limits.min[2] == limits.max[2]
    }

    /// The axes that a person pushes to their place.
    pub fn by_hand(&self) -> [bool; 3] {
        let known = self.known();
        [0, 1, 2].map(|i| self.home[i].by_hand && !known[i])
    }

    /// The axes that know where they are before anything has homed.
    pub(crate) fn known(&self) -> [bool; 3] {
        [false, false, self.belt.is_some() || self.is_flat()]
    }
}
