// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::controller::{PinHow, Turn};
use crate::motor::Rows;
use crate::phase::Phase;
use crate::{
    Air, BUTTONS, COMBINED, Carriages, Combined, EXTRUDERS, Extras, FAN_NUMBERS, FEELERS,
    FanConfig, Feeder, Gantry, HEATERS, HeaterConfig, MORE_MOTORS, MORE_SWITCHES, Motor, NozzleFan,
    SCREWS, SKEWS, Shakes, Skew, Swelling, Twist,
};
use hs_motion::{Bed, Curve, EngineConfig, Shaper};

/// What a machine makes something with, and so what kind of job it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A print head: lays down plastic.
    Printer,
    /// A spindle: cuts material away.
    Mill,
    /// A laser: burns it away with light.
    Laser,
    /// A needle with a vacuum: picks small parts up and puts them down somewhere else.
    Needle,
}

impl Kind {
    /// All there are, in the order of their numbers.
    pub const ALL: [Self; 4] = [Self::Printer, Self::Mill, Self::Laser, Self::Needle];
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
    /// others are measured from: the print head, or else the spindle, or else the laser.
    pub const fn first(self) -> Kind {
        if self.has(Kind::Printer) {
            Kind::Printer
        } else if self.has(Kind::Mill) {
            Kind::Mill
        } else if self.has(Kind::Laser) {
            Kind::Laser
        } else {
            Kind::Needle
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
    /// There is no switch, but its motor feels that it cannot go on, and those that move it stop
    /// by themselves then. Klipper's `tmc2209_stepper_x:virtual_endstop`.
    pub stalls: bool,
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
    /// How fast that is, mm/s.
    pub back_speed: f32,
}

/// Something at the nozzle's side that feels the bed, or the nozzle itself, which feels a belt.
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
    /// Whether it is the switch as well of the axis that it is moved along, which is
    /// [`Profile::up`]. If not, it is [`Inputs::probe`](crate::Inputs).
    pub homes: bool,
    /// How often it feels each place.
    pub samples: Samples,
    /// Whether a chip on a board reads it: [`Inputs::weighs`](crate::Inputs). What lifts the nozzle
    /// stops by itself then. If it has no [`Self::eddy`] it is a load cell that the nozzle itself
    /// pushes, and where that touched is made out from how that eases as it goes up again.
    pub weighs: bool,
    /// Of a load cell: whether it was found out what it counts for a gram, and at rest. Until then
    /// nobody knows how hard the nozzle is pushed.
    pub is_known: bool,
    /// It measures how high it is over the metal of the bed, without touching it.
    pub eddy: Option<Eddy>,
}

/// What else a probe like that can do: feel that the nozzle touches the bed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eddy {
    /// Whether it was found out how fast it swings as low as [`Probe::height`]. Until then it says
    /// nothing.
    pub is_known: bool,
    /// By how much less its frequency goes up with each millimetre once the nozzle pushes, in Hz.
    /// Zero if that is not known.
    pub threshold: f32,
    /// How much higher the bed is felt like that than it is, in millimetres.
    pub offset: f32,
}

/// How often to feel the bed at each place, and what that comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Samples {
    /// How often.
    pub count: u8,
    /// How far to go up in between, in millimetres, and how fast, mm/s.
    pub lift: [f32; 2],
    /// How much they may differ, in millimetres, and how often to begin again if they do.
    pub tolerance: f32,
    /// See [`Self::tolerance`].
    pub retries: u8,
    /// Whether the middle one counts, and not the average.
    pub median: bool,
}

impl Samples {
    /// Once.
    pub const USUAL: Self = Self {
        count: 1,
        lift: [2.0, 5.0],
        tolerance: 0.1,
        retries: 0,
        median: false,
    };
}

/// Where the nozzle goes, in X and Y, for the bed to be felt.
pub type Places = [Option<[f32; 2]>; TILTS];

/// The most places to feel how the bed leans.
pub const TILTS: usize = 9;

/// How it is found out how high the nozzle is over its probe: Sovol's `[z_offset_calibration]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presses {
    /// Where the head goes in the end, and where the nozzle presses, in millimetres.
    pub middle: [f32; 2],
    /// See `middle`.
    pub pad: [f32; 2],
    /// How high it goes in between, and how fast.
    pub hop: [f32; 2],
    /// How fast it goes across, mm/s.
    pub across: f32,
    /// How much further the pad is from where it feels it than the bed is.
    pub thick: f32,
    /// How fast it presses, mm/s, and how often.
    pub speed: f32,
    /// See `speed`.
    pub samples: Samples,
}

/// What some machines have in their settings for commands that others do not know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct More {
    /// It has no `[extruder]`.
    pub headless: bool,
    /// Nothing moves X, Y or Z: `kinematics: none`.
    pub still: bool,
    /// `[force_move]`: a job may move a motor by itself, and say where the head is.
    pub force: bool,
    /// A line may say where the head is: `[force_move]`, `[homing_override]`.
    pub places: bool,
    /// One of its macros measures the bed.
    pub measures: bool,
    /// `[sdcard_loop]`.
    pub loops: bool,
    /// `[skew_correction]`, and those that have a name.
    pub skews: Option<[Option<(u64, Skew)>; SKEWS]>,
    /// Where the bed's screws are.
    pub screws: [Option<[f32; 2]>; SCREWS],
    /// `[bed_tilt]`: how much higher the bed is for each millimetre of X and of Y, and at
    /// zero; and where to feel that.
    pub tilt: Option<[f32; 3]>,
    /// See [`Self::tilt`].
    pub tilts: [Option<[f32; 2]>; TILTS],
    /// How it is found out how high the nozzle is over its probe.
    pub presses: Option<Presses>,
    /// How it is found out how the head shakes, if anything measures that.
    pub shakes: Option<Shakes>,
    /// How high above the bed the nozzle goes between the screws, and how fast, in millimetres
    /// and per second. And between the places for the tilt.
    pub across: [[f32; 2]; 2],
    /// `[z_tilt]` or `[quad_gantry_level]`, and where the nozzle goes for the bed to be felt.
    pub gantry: Option<(Gantry, Places)>,
    /// `[crash_detect]` for X and Y: their motors feel if the head is held up in a print, and stop
    /// by themselves. Then it finds its place again, and goes on.
    pub crashes: bool,
    /// `[phase_stepping]`: the motors of X and Y can go by currents instead of steps.
    pub phase: Option<Phase>,
    /// How the air in it is looked after.
    pub air: Option<Air>,
    /// Which of its fans `M106 P3` and the like mean: [`Extras::all`].
    pub numbers: [Option<u8>; FAN_NUMBERS],
    /// The fans that say how fast they turn also if they only get some of their power, as bits of [`FANS`](crate::FANS).
    pub sure: u32,
    /// Between which corners there is nothing in the way of the head, if not everywhere: `free_area`.
    pub free: Option<[[f32; 2]; 2]>,
    /// Which of [`Profile::buttons`] says that there is a nozzle in the head: `nozzle_present` of an INDX.
    pub nozzle: Option<u8>,
    /// Where the nozzle touches nothing unless there is a sheet on the bed: `sheet_point`.
    pub sheet: Option<[f32; 2]>,
    /// Where it goes there from, and leaves again to: there are things to both sides of it.
    pub sheet_from: Option<[f32; 2]>,
    /// How uneven the bed may be, and how far below what has been made the head may go, in millimetres, until somebody is
    /// asked: `uneven_bed` and `ceiling_clearance`.
    pub uneven: Option<f32>,
    /// See `uneven`.
    pub ceiling: Option<f32>,
    /// How much faster than usual the frame below the heatbed gets as warm as that, and up to how warm it matters to
    /// nobody, in °C: for `SOAK_BED`.
    pub soaks: [f32; 2],
    /// While the nozzle is hotter than that, in °C, the fan beside it does not go any faster than that.
    pub fan_in_heat: [f32; 2],
    /// An MMU3 puts filament into the print head: `[stock_mmu]`.
    pub mmu: bool,
    /// Something says when the power goes: [`CUT`](crate::CUT).
    pub cut: bool,
    /// It is noticed if the filament is stuck, by how hard the nozzle is pushed, and whether that is so without `M591`.
    pub jumps: Option<bool>,
    /// Files say some things as for Prusa's firmware: `prusa_gcode: True`.
    pub prusa: bool,
    /// It has a door that says whether it is open. Then nothing moves.
    pub door: bool,
    /// Whether lines of G-code come before the probe feels something and after that, and whether
    /// they do for each sample and not for all of them.
    pub prepares: Option<bool>,
    /// `[z_thermal_adjust]`.
    pub swelling: Option<Swelling>,
    /// `[axis_twist_compensation]`, along X and along Y.
    pub twists: [Option<Twist>; 2],
    /// `[homing_heaters]`: which heaters are off while it looks for a switch or for what a probe
    /// feels, and for which of X, Y and Z, both as bits.
    pub hushes: Option<[u16; 2]>,
    /// Sensors that are made of others: `temperature_combined`.
    pub combined: [Option<Combined>; COMBINED],
    /// What measures how thick filament is.
    pub gauge: Option<Gauge>,
    /// How hard the head comes down to feel the bed, in mm/s², or zero for as usual, and for how many
    /// seconds it stands still before that: `[smart_effector]`.
    pub lands: [f32; 2],
    /// Whether it goes back once Z has homed to where it was over the bed before that:
    /// `move_to_previous`.
    pub goes_back: bool,
    /// How much filament a job may push for each millimetre that the head goes, what is little enough
    /// at any rate, and the most without going anywhere, in millimetres.
    pub pushes: [f32; 3],
    /// Where the bed cannot be felt: from which corner to which. There it is as high as around that.
    pub faults: Faults,
    /// How a probe's pin is treated, if it has one: [`Profile::pin`].
    pub pin: PinHow,
    /// `[endstop_phase]`: where in a round of their magnets the motors of X, Y and Z are when their switches close.
    pub turns: Option<[Option<Turn>; 3]>,
}

impl More {
    /// Nothing of all that.
    pub const NONE: Self = Self {
        headless: false,
        still: false,
        force: false,
        places: false,
        measures: false,
        loops: false,
        skews: None,
        screws: [None; SCREWS],
        tilt: None,
        tilts: [None; TILTS],
        presses: None,
        shakes: None,
        across: [[5.0, 50.0]; 2],
        gantry: None,
        crashes: false,
        phase: None,
        air: None,
        numbers: [None; FAN_NUMBERS],
        sure: 0,
        door: false,
        prusa: false,
        cut: false,
        sheet: None,
        nozzle: None,
        free: None,
        sheet_from: None,
        uneven: None,
        ceiling: None,
        soaks: [1.0, 0.0],
        fan_in_heat: [f32::INFINITY, 1.0],
        mmu: false,
        jumps: None,
        prepares: None,
        swelling: None,
        twists: [None; 2],
        hushes: None,
        combined: [None; COMBINED],
        gauge: None,
        lands: [0.0; 2],
        goes_back: false,
        pushes: [f32::MAX; 3],
        pin: PinHow::USUAL,
        turns: None,
        faults: [None; FAULTS],
    };
}

/// Where to measure how flat the bed is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BedArea {
    /// The first place, X and Y, in millimetres.
    pub min: [f32; 2],
    /// The last.
    pub max: [f32; 2],
    /// How many places each way. A single row along a belt.
    pub count: [usize; 2],
    /// How high the head follows the bed whole, and from where on not at all.
    pub fade: [f32; 2],
    /// How high to go across, in millimetres, and how fast, mm/s.
    pub across: [f32; 2],
    /// Where it counts as neither high nor low, X and Y, in millimetres.
    pub zero: Option<[f32; 2]>,
    /// What is in between those places, and what the bed is followed to further up.
    pub curve: Curve,
    /// See [`Bed::target`](hs_motion::Bed).
    pub target: Option<f32>,
    /// How far a round bed is measured from the middle of all that.
    pub round: Option<f32>,
}

/// The most parts of a bed that are not to be felt: `faulty_region_1_min` and so on.
pub const FAULTS: usize = 8;
/// From which corner to which each of them goes.
pub type Faults = [Option<[[f32; 2]; 2]>; FAULTS];

impl BedArea {
    /// The same with its places as far apart as Klipper has them, which is in hundredths of a millimetre. For once: that
    /// of that may be another.
    #[must_use]
    pub fn stepped(mut self) -> Self {
        // As it was written: it is a hundredth less for Klipper if it is a hair less than that.
        let said = |at: f32| libm::round(f64::from(at) * 1e4) / 1e4;
        let apart = |i: usize| {
            let long = said(self.max[i]) - said(self.min[i]);
            let apart = long / (self.count[i] - 1).max(1) as f64;
            libm::floor(apart * 100.0) / 100.0
        };
        let apart = [apart(0), apart(1)];
        for i in 0..2 {
            let long = apart[self.round.map_or(i, |_| 0)] * (self.count[i] - 1) as f64;
            let from = match self.round {
                Some(_) => (said(self.min[i]) + said(self.max[i]) - long) / 2.0,
                None => said(self.min[i]),
            };
            (self.min[i], self.max[i]) = (said(from as f32) as f32, (from + long) as f32);
        }
        self
    }

    /// The same for what follows it.
    pub fn bed(&self) -> Bed {
        Bed {
            min: self.min,
            max: self.max,
            count: self.count.map(|count| count as u16),
            curve: self.curve,
            fade: self.fade,
            target: self.target,
            shift: [0.0; 3],
        }
    }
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
    /// What measures how thick it is says so: [`More::gauge`].
    Thickness,
}

/// Something else that feels filament.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feeler {
    /// What it is.
    pub kind: FilamentSensor,
    /// Its pin, if it is one of [`SPARE_PINS`](crate::SPARE_PINS), and whether that is connected to
    /// ground while there is filament.
    pub pin: (Option<u8>, bool),
    /// Whether a print comes to a pause if there is none: `pause_on_runout`.
    pub pauses: bool,
}

/// What measures how thick filament is: `[hall_filament_width_sensor]` or
/// `[tsl1401cl_filament_width_sensor]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gauge {
    /// Its pins, of [`SENSE_PINS`](crate::SENSE_PINS), if they are there.
    pub pins: [Option<u8>; 2],
    /// What both say together with filament of so many millimetres, twice. `None` for the
    /// second of the two kinds, whose one pin says it.
    pub known: Option<[(f64, f64); 2]>,
    /// How thick it is meant to be, in millimetres.
    pub usual: f64,
    /// How far it is from there to the nozzle.
    pub delay: f32,
    /// What is off by more is not true.
    pub most: f64,
    /// What is thinner or thicker is none.
    pub range: [f64; 2],
    /// How far apart it is measured.
    pub every: f32,
    /// Whether it is switched on at first, whether more or less is pushed for that, whether each
    /// measurement is said, and whether what is measured now counts until the first has got to the
    /// nozzle.
    pub is_on: bool,
    /// See [`Self::is_on`].
    pub pushes: bool,
    /// See [`Self::is_on`].
    pub tells: bool,
    /// See [`Self::is_on`].
    pub now_while_waiting: bool,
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

/// How one axis is shaped: Klipper's `[input_shaper]`, for that axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaping {
    /// One of [`Shaper::NAMES`].
    pub name: &'static str,
    /// What stands behind that in brackets, as [`Shaper::named`] takes it.
    pub tells: Option<[f32; 2]>,
    /// The frequency that it is there for, in Hz. Zero for no shaping.
    pub hertz: f32,
    /// How soon that dies down by itself, 0.1 for most machines.
    pub damping: f32,
}

impl Shaping {
    /// Of an axis nobody has said anything about.
    pub const NONE: Self = Self {
        name: "mzv",
        tells: None,
        hertz: 0.0,
        damping: 0.1,
    };

    /// The same with this name, however it is written, and what stands behind it: `ei(v_tol=0.02)`, `mzv(n=4, t=1.1)`.
    pub(crate) fn as_said(mut self, text: &str) -> Option<Self> {
        let (name, behind) = match text.split_once('(') {
            Some((name, behind)) => (name.trim(), behind.strip_suffix(')')?),
            None => (text, ""),
        };
        let mut names = Shaper::NAMES.iter().map(|(name, _)| *name);
        self.name = names.find(|n| n.eq_ignore_ascii_case(name))?;
        let keys: &[&str] = match self.name {
            "ei" => &["v_tol"],
            "mzv" => &["n", "t", "tau"],
            _ => &[],
        };
        // All of them have a name, or none does.
        let mut says = [None; 3];
        let has_names = behind.contains('=');
        for (i, one) in behind
            .split(',')
            .filter(|one| !one.trim().is_empty())
            .enumerate()
        {
            let (at, value) = match one.split_once('=') {
                Some((key, value)) => (keys.iter().position(|is| *is == key.trim())?, value),
                None if has_names => return None,
                None => (i, one),
            };
            let value = value.trim().parse::<f32>().ok()?;
            *says.get_mut(at).filter(|_| at < keys.len())? = Some(value);
        }
        self.tells = match (self.name, says) {
            (_, [None, None, None]) => None,
            ("ei", [lets, ..]) => Some([lets?, 0.0]),
            (_, [parts, periods, whole]) => {
                let parts = parts.unwrap_or(3.0);
                let periods = match (periods.unwrap_or(0.0), whole.unwrap_or(0.0)) {
                    (0.0, 0.0) => 0.75,
                    (periods, 0.0) => periods,
                    // As long as it would be with ever so many parts.
                    (_, whole) => whole * (parts - 1.0) / (parts + 2.0 * whole - 2.0),
                };
                Some([parts, periods])
            }
        };
        Some(self)
    }

    /// What that comes to. `None` for one that takes too long, or makes no sense.
    pub fn shaper(&self) -> Option<Shaper> {
        if self.hertz == 0.0 {
            return Some(Shaper::NONE);
        }
        let (_, most) = Shaper::NAMES.iter().find(|(name, _)| *name == self.name)?;
        // No more than half of what it takes to swing at all.
        let damping = (0.0..=most.min(0.5)).contains(&self.damping);
        if !(damping && (15.0..=1000.0).contains(&self.hertz)) {
            return None;
        }
        Shaper::named(self.name, self.tells, self.hertz, self.damping)
    }
}

/// How much filament `G10` pulls back, and `G11` pushes again: Klipper's
/// `[firmware_retraction]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retraction {
    /// How much, in millimetres.
    pub length: f32,
    /// How fast, in mm/s.
    pub speed: f32,
    /// How much more than that is pushed again, in millimetres.
    pub extra: f32,
    /// How fast that is, in mm/s.
    pub back_speed: f32,
}

/// Everything about one model of machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// What it makes things with.
    pub tools: Tools,
    /// Where each [`Kind`] of tool is, seen from [`Tools::first`], X and Y, in millimetres.
    pub offset: [[f32; 2]; 4],
    /// Motors, limits and tuning.
    pub engine: EngineConfig,
    /// The order in which to home the axes.
    pub home_order: [usize; 3],
    /// What the first motors of X, Y, Z and the extruder are called: [`Motor::marks`].
    pub firsts: [[u64; 2]; 4],
    /// What the motors go by, if a job may change that.
    pub rows: Option<Rows>,
    /// How each axis homes. With [`Kinematics::Delta`](hs_motion::Kinematics) these
    /// are the three carriages, and all of them home at once.
    pub home: [HomeConfig; 3],
    /// Where X and Y have to be to home Z, if it matters.
    pub home_z_over: Option<[f32; 2]>,
    /// How far up it goes before anything homes, 0 for not at all, how fast that is, and how
    /// fast it goes over [`Self::home_z_over`]. In millimetres and mm/s.
    pub hop: [f32; 3],
    /// What feels the bed, if anything does.
    pub probe: Option<Probe>,
    /// Where the bed is measured before the first job after it is switched on, if
    /// it is: that takes a probe.
    pub bed: Option<BedArea>,
    /// The bed is a belt, and Z moves it. How far it goes on when something is done,
    /// for that to fall off, in millimetres.
    pub belt: Option<f32>,
    /// The nozzle and the bed, and those that are among the `extras`.
    pub heaters: [Option<HeaterConfig>; HEATERS],
    /// Whatever else it has.
    pub extras: Extras,
    /// The part's fan.
    pub fan: FanConfig,
    /// The nozzle's own.
    pub nozzle_fan: NozzleFan,
    /// After so many seconds in which nobody uses it the heaters go off, and a printer's
    /// motors with them: Klipper's `[idle_timeout]`.
    pub idle: f32,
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
    /// A motor turns its needle: the one that a print head has for filament, with a degree
    /// against the clock for each millimetre of that.
    pub turns: bool,
    /// What says whether there is filament.
    pub sensor: FilamentSensor,
    /// Whether a print comes to a pause if that says that there is none.
    pub pauses: bool,
    /// What else does.
    pub feelers: [Option<Feeler>; FEELERS],
    /// What the shapers in `engine` are made from, if a job may change them.
    pub shaping: Option<[Shaping; 3]>,
    /// What `G10` and `G11` do, if anything.
    pub retraction: Option<Retraction>,
    /// How many steps the extruder's motor makes in a turn of the wheel that pushes the
    /// filament. Zero if that cannot be changed by a job.
    pub filament_turn: f32,
    /// For X, Y, Z and the filament, if nobody has measured yet how far one turn of its
    /// motor goes: the millimetres that `engine` has for one, which are not true. It
    /// only turns to be measured then.
    pub unmeasured: [Option<f32>; 4],
    /// What takes a section of its own.
    pub more: More,
    /// The motors that are not the first of their line.
    pub motors: [Option<Motor>; MORE_MOTORS],
    /// `[gcode_button]`: the pin of each, if it is one of [`SPARE_PINS`](crate::SPARE_PINS),
    /// and whether that is connected to ground when it is pressed.
    pub buttons: [Option<(Option<u8>, bool)>; BUTTONS],
    /// Its print heads, the first of which is always there.
    pub feeders: [Option<Feeder>; EXTRUDERS],
    /// The carriages of axes with more than one.
    pub carriages: Option<Carriages>,
}

/// What the first motors of most machines are called, as [`Profile::firsts`].
pub fn usual_firsts() -> [[u64; 2]; 4] {
    ["stepper_x", "stepper_y", "stepper_z", "extruder"]
        .map(|name| [crate::Words::mark(name.as_bytes()); 2])
}

impl Profile {
    /// The lines whose motors have to turn for an axis to move, whichever of two carriages is in
    /// use, as bits.
    pub fn pulls(&self, axis: usize) -> u8 {
        let mut all = self.engine.machine.pulls(axis);
        if let (Some(rows), Some(_)) = (&self.rows, &self.carriages) {
            let moves = |by: &crate::ByCarriage<f32>| {
                let mut others = by.iter().zip(rows.axes).skip(3);
                others.any(|(by, of)| *by != 0.0 && usize::from(of) == axis)
            };
            for (i, by) in rows.more.iter().enumerate() {
                all |= u8::from(by.as_ref().is_some_and(moves)) << (4 + i);
            }
        }
        all
    }

    /// Which of the switches of [`Self::motors`], and then of [`Self::buttons`], connect their
    /// pin to ground when they are pressed.
    pub fn closes_more(&self) -> [bool; MORE_SWITCHES] {
        let motors = self.motors.iter().map(|m| m.and_then(|m| m.switch));
        let mut all = motors
            .chain(self.buttons)
            .chain(self.feelers.map(|feeler| feeler.map(|it| it.pin)))
            .map(|one| one.is_some_and(|(_, closes)| closes));
        core::array::from_fn(|_| all.next().unwrap_or(false))
    }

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

    /// Whether Z homes by the probe, which then counts as its switch.
    pub fn probe_is_z(&self) -> bool {
        // What weighs says so as a switch of Z's own does.
        let homes = |probe: Probe| probe.homes && !probe.weighs;
        self.belt.is_none() && self.probe.is_some_and(homes)
    }

    /// How the probe's pin is treated, if it has one.
    pub fn pin(&self) -> Option<PinHow> {
        self.probe.filter(|probe| probe.pin).map(|_| self.more.pin)
    }

    /// The axis that the head goes up along, away from what is made: over a belt that is Y.
    pub fn up(&self) -> usize {
        match self.belt {
            Some(_) => 1,
            None => 2,
        }
    }

    /// The axes that know where they are before anything has homed.
    pub(crate) fn known(&self) -> [bool; 3] {
        if self.more.still {
            return [true; 3];
        }
        [false, false, self.belt.is_some() || self.is_flat()]
    }
}
