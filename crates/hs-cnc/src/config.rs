// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a machine is, in the words of a `printer.cfg`, so that the settings of a
//! printer that runs Klipper can be taken over as they are.
//!
//! Only what is about the machine is read. Pins are the board's own, so of a pin
//! only its `!` counts: a motor that turns the other way round, or a switch that
//! connects to ground when it is pressed, or while there is filament for a
//! `[filament_switch_sensor]`; which way round a `[filament_motion_sensor]` is does not
//! matter. Three sections are not Klipper's:
//! `[spindle]` with `max_speed`, `[laser]` ([`laser`] has what is in it) and `[needle]`
//! ([`NEEDLE`]), which with `[extruder]` say what the machine makes things with: one of them or several; and
//! `[home_secure]` with
//! `filament_path`, in millimetres, and `belt_clear`: this printer's bed is a belt
//! that Z moves, and goes on by so many millimetres when something is done. In
//! `unmeasured` it has what a person is still going to measure with the machine, and
//! that may be missing: `turn-x`, `turn-y`, `turn-z`, `turn-a` for a delta's towers,
//! `turn-e`, `end-x`, `end-y`, `path`.
//!
//! Pins of an `[mcu]` or an `[mcu name]` that has a `canbus_uuid`, or whose `serial` is a wire of
//! this chip, are the exception: they are on a board of the machine's own, and used as they are
//! ([`Pin`]).
//!
//! An axis without a switch has `endstop_pin: none`. A person pushes it to one of its ends
//! by hand then, and `position_endstop` is where that is.

use crate::extra::{
    BLTOUCH_PIN, BOARD_SENSORS, CHAIN_PIN, CHIP, FILAMENT_PIN, LASER_PINS, PROBE_PIN, SERVO,
    extra_sections, is_extra,
};
use crate::one_wire;
use crate::{
    Air, BED, BEHIND, BUTTONS, BedArea, ByCarriage, CARRIAGES, COMBINED, CUT, Carriage, Carriages,
    Combined, Control, Cooling, DOOR, Does, EXTRUDERS, Eddy, Extra, Extras, FAN_NUMBERS, FANS,
    FAULTS, FEELERS, FIRST_SWITCHES, FanConfig, Faults, Feeder, Feeler, FilamentSensor, Filter,
    Gantry, Gauge, HEATERS, HeaterConfig, HomeConfig, Kind, LIFTS, Laser, MESH, MORE_MOTORS, More,
    Motor, NOZZLE, Names, NozzleFan, Ohms, OneWire, Order, PRESSED, Pin, PinHow, Presses, Probe,
    Profile, Retraction, Role, Rule, SCREWS, SENSE_PINS, SKEWS, SMOOTH_TIME, SPARE_PINS, Samples,
    Shaping, Slot, Source, Swelling, TILTS, Takes, Thermistor, Tools, Twist, Verify, WIRED, What,
    Words,
};
use hs_motion::{
    BeamConfig, Curve, Delta, EngineConfig, Kinematics, Limits, MEASURED, MachineConfig, Round,
    SLOT_HZ, Shaper, StepperConfig, WIDEST,
};
use libm::fabsf;

/// A machine's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// For the controller.
    pub profile: Profile,
    /// The sensors of the nozzle and the bed, and those on [`SENSE_PINS`].
    pub sensors: [Thermistor; HEATERS],
    /// Those that say it over one wire.
    pub wires: [Option<OneWire>; WIRED],
    /// Whether the switch of X, Y and Z connects its pin to ground when it is
    /// pressed, and not when it is let go; then the same of a probe that is not Z's
    /// switch, and of the filament's switch while there is filament.
    pub closes: [bool; FIRST_SWITCHES],
    /// Width of the nozzle, in millimetres. Zero for a mill.
    pub nozzle: f32,
    /// How far filament goes from where it is pushed in to the nozzle, in
    /// millimetres.
    pub path: f32,
    /// How wide and deep the bed is, if the head gets further than that, in
    /// millimetres. Both are the same for a round one.
    pub bed: Option<[f32; 2]>,
    /// Something about it has not been tried or measured yet, so it is not to be given
    /// work.
    pub unchecked: bool,
    /// A person is still going to measure something of it with the machine.
    pub unmeasured: bool,
    /// The names of its macros.
    pub names: Names,
    /// Those of its [buttons](Profile::buttons) that share a wire.
    pub ohms: [Option<Ohms>; BUTTONS],
}

/// What is wrong with a machine's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wrong {
    /// The section: `stepper_x`.
    pub section: &'static str,
    /// The setting: `rotation_distance`.
    pub key: &'static str,
    /// What is wrong with it.
    pub why: Why,
}

/// Why a setting will not do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It is not there.
    Missing,
    /// It is not a number, or not a sensible one.
    Number,
    /// It is something that is not supported.
    Unsupported,
    /// The axis finds its place with a probe or without a switch.
    NoSwitch,
    /// It does not go with the others.
    Clash,
}

///
/// Whoever wants to know which pins are on boards of the machine's own is told of each.
pub struct Config<'a>(pub &'a str, Option<Each<'a>>);

/// Is told what each pin is for.
type Each<'a> = &'a dyn Fn(Does, Pin<'_>);

impl<'a> Config<'a> {
    /// Of a text that nobody has to be told of the pins of.
    pub fn new(text: &'a str) -> Self {
        Self(text, None)
    }

    /// Whether there is this section.
    pub fn has(&self, section: &str) -> bool {
        self.0.lines().any(|line| heading(line) == Some(section))
    }

    /// The names of all sections. One that is there twice is one, as with Klipper.
    pub fn sections(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        let text = self.0;
        let all = move || text.lines().filter_map(heading);
        all().filter(move |name| {
            let first = all().find(|other| other == name);
            first.is_some_and(|first| core::ptr::eq(first.as_ptr(), name.as_ptr()))
        })
    }

    /// What a setting says. The last one counts, as with Klipper.
    pub fn get(&self, section: &str, key: &str) -> Option<&'a str> {
        let mut inside = false;
        let mut found = None;
        for line in self.0.lines() {
            if let Some(name) = heading(line) {
                inside = name == section;
            } else if inside
                && !line.starts_with([' ', '\t'])
                && let Some((name, value)) = line.split_once([':', '='])
                && name.trim().eq_ignore_ascii_case(key)
            {
                found = Some(uncommented(value));
            }
        }
        found.filter(|value| !value.is_empty())
    }

    /// A number, or what goes without.
    pub fn number_or(
        &self,
        section: &'static str,
        key: &'static str,
        otherwise: f32,
        range: core::ops::RangeInclusive<f32>,
    ) -> Result<f32, Wrong> {
        self.number_in(section, section, key, otherwise, range)
    }

    /// The same of `[home_secure]`, and nothing if it is not there.
    fn maybe(
        &self,
        key: &'static str,
        range: core::ops::RangeInclusive<f32>,
    ) -> Result<Option<f32>, Wrong> {
        const S: &str = "home_secure";
        self.get(S, key)
            .map(|_| self.number(S, key, range))
            .transpose()
    }

    /// The same of a section that has a name that people give it. If it is wrong it is called
    /// `known`.
    pub fn number_in(
        &self,
        section: &str,
        known: &'static str,
        key: &'static str,
        otherwise: f32,
        range: core::ops::RangeInclusive<f32>,
    ) -> Result<f32, Wrong> {
        match self.get(section, key) {
            None => Ok(otherwise),
            Some(value) => value
                .parse()
                .ok()
                .filter(|value| range.contains(value))
                .ok_or(wrong(known, key, Why::Number)),
        }
    }

    /// A number that has to be there.
    pub fn number(
        &self,
        section: &'static str,
        key: &'static str,
        range: core::ops::RangeInclusive<f32>,
    ) -> Result<f32, Wrong> {
        if self.get(section, key).is_none() {
            return Err(wrong(section, key, Why::Missing));
        }
        self.number_or(section, key, 0.0, range)
    }

    /// Whether a setting is there and says yes.
    pub fn is_yes(&self, section: &str, key: &str) -> bool {
        self.get(section, key).is_some_and(|value| {
            ["true", "yes", "1", "on"]
                .iter()
                .any(|yes| value.eq_ignore_ascii_case(yes))
        })
    }

    /// Whether a setting is not there, or says yes.
    fn is_not_no(&self, section: &str, key: &str) -> bool {
        self.get(section, key).is_none() || self.is_yes(section, key)
    }

    /// What a sensor for filament on a load cell's chip says without any there, and with some, if both are known
    /// and can be told from each other.
    pub fn hall(&self, section: &str) -> Option<[i32; 2]> {
        let says = |key| self.get(section, key)?.parse::<i32>().ok();
        let knows = [says("fs_ref_nins")?, says("fs_ref_ins")?];
        let is_one = knows.iter().all(|says| HALL_SAYS.contains(says));
        (is_one && knows[0].abs_diff(knows[1]) > 6).then_some(knows)
    }

    /// What has commas in between, or a line of its own each that begins with a space.
    pub fn pieces(&self, section: &str, key: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let (mut inside, mut open) = (false, false);
        let section = Words::mark(section.as_bytes());
        let key = Words::mark(key.as_bytes());
        let lines = self.0.lines().filter_map(move |line| {
            if let Some(name) = heading(line) {
                (inside, open) = (Words::mark(name.as_bytes()) == section, false);
                return None;
            }
            if line.starts_with([' ', '\t']) {
                return (inside && open).then(|| uncommented(line));
            }
            open = false;
            let (name, value) = line.split_once([':', '=']).filter(|_| inside)?;
            open = Words::mark(name.trim().as_bytes()) == key;
            open.then(|| uncommented(value))
        });
        let pieces = lines.flat_map(|line| line.split(',').map(str::trim));
        pieces.filter(|piece| !piece.is_empty())
    }

    /// Numbers with commas in between, or each on a line of its own that begins with a space.
    /// Nothing for what is none.
    pub(crate) fn list(
        &self,
        section: &str,
        key: &str,
    ) -> impl Iterator<Item = Option<f32>> + use<'a> {
        let pieces = self.pieces(section, key);
        pieces.map(|piece| piece.parse().ok().filter(|v: &f32| v.is_finite()))
    }

    /// Two numbers with a comma in between; one alone is both if `alone`.
    fn pair(
        &self,
        section: &'static str,
        key: &'static str,
        alone: bool,
    ) -> Result<Option<[f32; 2]>, Wrong> {
        let Some(value) = self.get(section, key) else {
            return Ok(None);
        };
        let number = |text: &str| text.trim().parse::<f32>().ok().filter(|v| v.is_finite());
        let both = match value.split_once(',') {
            Some((a, b)) => number(a).zip(number(b)),
            None if alone => number(value).map(|one| (one, one)),
            None => None,
        };
        both.map(|(a, b)| Some([a, b]))
            .ok_or(wrong(section, key, Why::Number))
    }
}

impl Config<'_> {
    /// Whether a person is still going to measure this.
    fn is_unmeasured(&self, what: &str) -> bool {
        self.get("home_secure", "unmeasured")
            .is_some_and(|all| all.split_ascii_whitespace().any(|one| one == what))
    }
}

/// What a setting of a `printer.cfg` says, if it is there. Of a value of several lines only the
/// first.
pub fn setting<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    Config::new(text).get(section, key)
}

fn heading(line: &str) -> Option<&str> {
    let (name, _) = line.strip_prefix('[')?.split_once(']')?;
    Some(name.trim())
}

fn uncommented(value: &str) -> &str {
    value.split(['#', ';']).next().unwrap_or("").trim()
}

pub(crate) fn wrong(section: &'static str, key: &'static str, why: Why) -> Wrong {
    Wrong { section, key, why }
}

mod kinds;

use crate::motor::Rows;
use hs_motion::{Goes, LINES, Line};
use kinds::{Frame, reach_of};

const AXES: [&str; 3] = ["stepper_x", "stepper_y", "stepper_z"];
const TOWERS: [&str; 3] = ["stepper_a", "stepper_b", "stepper_c"];
/// How far a belt goes in one job, in millimetres; and a position that a belt has in
/// Klipper's settings, and nothing else.
const BELT: (f32, f32) = (15_000.0, 10_000.0);
/// As far as the planner reckons, in millimetres.
const FAR: f32 = 1000.0;
/// How far a machine that has nothing for X, Y and Z may be told to go.
const STILL: f32 = 2000.0;
/// As fast as the planner goes, in mm/s. Settings may say more, and often do.
const FASTEST: f32 = hs_motion::FASTEST;
/// As hard as the planner accelerates, in mm/s².
const HARDEST: f32 = 200_000.0;
/// The most steps a second a motor is asked for. A pulse and the gap after it take
/// two microseconds at least. That is what 2 m/s come to across a CoreXY with 160 steps for
/// a millimetre, when one motor does all of the work, and some to spare.
const MOST_STEPS: f32 = 460_000.0;
/// The most for a millimetre.
const FINEST: f32 = 40_000.0;
/// Seconds until the heaters of a machine that nobody uses go off, as with Klipper.
const IDLE: f32 = 600.0;
/// And of the extruder's, for filament that is laid down: pressure advance comes on top.
const MOST_FEED: f32 = 200_000.0;
/// What the engine is told that a motor of which nobody knows it moves in one turn, in
/// millimetres. It is made more if that would be too many steps to count.
const TURN: f32 = 40.0;
/// How fast such a motor turns at most, in turns a second, and how fast it gets there.
const TURNS: (f32, f32) = (1.0, 4.0);

impl Settings {
    /// Reads a `printer.cfg`, or the part of it that matters here.
    pub fn read(text: &str) -> Result<Self, Wrong> {
        let mut out = None;
        Self::read_to(text, &mut out)?;
        out.ok_or(wrong("printer", "kinematics", Why::Missing))
    }

    /// The same, to where there is room for them: they are some kilobytes, and a chip's stack
    /// has no room for a copy at every step on the way.
    pub fn read_to<'o>(text: &str, out: &'o mut Option<Self>) -> Result<&'o mut Self, Wrong> {
        Self::read_config(&Config::new(text), out)
    }

    /// The same, and `each` is told of every pin that is on a board of the machine's own, but
    /// for those of the motors: [`Config::pin`].
    pub fn read_pins<'o>(
        text: &str,
        out: &'o mut Option<Self>,
        each: &dyn Fn(Does, Pin<'_>),
    ) -> Result<&'o mut Self, Wrong> {
        Self::read_config(&Config(text, Some(each)), out)
    }

    fn read_config<'o>(
        config: &Config<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        let tools = tools(config);
        let prints = tools.has(Kind::Printer);
        let kinematics = match config.get("printer", "kinematics") {
            Some("cartesian") => Kinematics::Cartesian,
            Some("corexy") => Kinematics::CoreXy,
            Some("corexz") if prints => Kinematics::CoreXz,
            Some("hybrid_corexy") if prints => Kinematics::HybridCoreXy,
            Some("hybrid_corexz") if prints => Kinematics::HybridCoreXz,
            Some("delta") if prints => return Self::delta(config, out),
            Some("rotary_delta") if prints => return Self::rotary(config, out),
            Some("deltesian") if prints => return Self::deltesian(config, out),
            Some("polar") if prints => return Self::polar(config, out),
            Some("winch") if prints => return Self::winch(config, out),
            Some("generic_cartesian") if prints => return Self::generic(config, out),
            Some("none") if prints => return Self::still(config, out),
            Some(_) => return Err(wrong("printer", "kinematics", Why::Unsupported)),
            None => return Err(wrong("printer", "kinematics", Why::Missing)),
        };
        let [x, y, z] = AXES;
        // Many lasers have nothing that goes up or down.
        let flat = tools == Tools::only(Kind::Laser) && !config.has(z);
        let steppers = [
            stepper(config, x, 0)?,
            stepper(config, y, 1)?,
            match flat {
                true => motor(2, 100.0, false),
                false => stepper(config, z, 2)?,
            },
            // The engine has four, whether or not there is a fourth.
            fourth(config)?,
        ];
        let (mut min, mut max) = ([0.0; 3], [0.0; 3]);
        let mut home = [HomeConfig {
            by_hand: false,
            stalls: false,
            at_max: false,
            at: 0.0,
            fast: 5.0,
            slow: 2.0,
            back_off: 4.0,
            back_speed: 20.0,
        }; 3];
        let mut closes = [false; FIRST_SWITCHES];
        let endless = config.number_or(z, "position_max", 0.0, -FAR..=1e9)? >= BELT.1;
        let belt = match config.get("home_secure", "belt_clear") {
            None if !endless => None,
            // How long its belt is nobody can guess.
            _ => Some(config.number("home_secure", "belt_clear", 1.0..=5000.0)?),
        };
        // Where on a belt a beam or a cutter is to begin nobody can say.
        if belt.is_some() && tools != Tools::only(Kind::Printer) && tools != Tools::only(Kind::Mill)
        {
            return Err(wrong("home_secure", "belt_clear", Why::Unsupported));
        }
        let mut probe = probe(config)?;
        // The nozzle feels the belt that it is pushed against, and Y homes by that.
        let feels_belt = config.get(AXES[1], "endstop_pin");
        let feels_belt = feels_belt.is_some_and(|pin| pin.contains("y_virtual_endstop"));
        if let Some((probe, _)) = &mut probe {
            probe.homes |= belt.is_some() && feels_belt;
        }
        for (i, axis) in AXES.into_iter().enumerate() {
            if i == 2 && belt.is_some() {
                (min[2], max[2]) = (-50.0, BELT.0);
                continue;
            }
            if i == 2 && flat {
                continue;
            }
            min[i] = config.number_or(axis, "position_min", 0.0, -FAR..=FAR)?;
            max[i] = config.number(axis, "position_max", -FAR..=FAR)?;
            if max[i] - min[i] < 10.0 {
                return Err(wrong(axis, "position_max", Why::Clash));
            }
            (home[i], closes[i]) = match probe {
                Some((probe, closes)) if i == 2 && probe.homes => {
                    let fast = config.number_or(axis, "homing_speed", 5.0, 0.1..=500.0)?;
                    let home = HomeConfig {
                        by_hand: false,
                        stalls: probe.weighs,
                        at_max: false,
                        at: probe.height,
                        fast,
                        slow: probe.speed.min(fast),
                        back_off: 3.0,
                        back_speed: 20.0,
                    };
                    (home, closes)
                }
                // A belt starts on the next part by itself, and nobody may be there to push.
                _ if belt.is_some() && is_none(config.get(axis, "endstop_pin")) => {
                    return Err(wrong(axis, "endstop_pin", Why::NoSwitch));
                }
                _ => switch(config, axis, min[i], max[i])?,
            };
        }
        if let Some((probe, _)) = &mut probe
            && belt.is_some()
            && probe.homes
        {
            // Where Y is when it feels the belt, for homing and for measuring that.
            home[1].at += probe.height;
            probe.height = home[1].at;
        }
        if let Some((probe, on)) = probe
            && !probe.homes
        {
            closes[3] = on;
        }

        let frame = Frame::new(kinematics, steppers, [min, max], AXES);
        let all = Self::others(config, frame, out)?;
        let profile = &mut all.profile;
        profile.home = home;
        profile.more.phase = crate::phase::phase(config, &profile.engine.machine.kinematics)?;
        profile.more.crashes = crashes(config, [home[0].stalls, home[1].stalls])?;
        // A head that goes up to find its place does so before it goes across
        // anything.
        if home[2].at_max {
            profile.home_order = [2, 0, 1];
        }
        if config.is_yes("home_secure", "y_homes_first") {
            profile
                .home_order
                .swap(usize::from(home[2].at_max), 1 + usize::from(home[2].at_max));
        }
        profile.home_z_over = match home_z_over(config, min, max)? {
            // A probe has to be over the bed.
            None if belt.is_some() => None,
            None => probe.filter(|(probe, _)| probe.homes).map(|(probe, _)| {
                [0, 1].map(|i| {
                    let middle = (min[i] + max[i]) / 2.0 - probe.offset[i];
                    middle.clamp(min[i], max[i])
                })
            }),
            place => place,
        };
        profile.probe = probe.map(|(probe, _)| probe);
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        profile.bed = bed(config, offset, min, max, belt.is_some())?;
        profile.belt = belt;
        let hop = |key, usual, range| config.number_or("safe_z_home", key, usual, range);
        profile.hop = [
            hop("z_hop", 0.0, 0.0..=100.0)?,
            hop("z_hop_speed", 15.0, 0.1..=500.0)?,
            hop("speed", 50.0, 0.1..=5000.0)?,
        ];
        // The filament's is known already.
        closes[4..].copy_from_slice(&all.closes[4..]);
        all.closes = closes;
        Ok(all)
    }

    /// What is the same however the head moves: speeds, heaters and the rest. How it
    /// finds its place is for the caller to fill in. One after the other, and each in its place, as all of it
    /// together takes much of a small stack.
    fn others<'o>(
        config: &Config<'_>,
        frame: Frame<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<&'o mut Self, Wrong> {
        let (all, taken) = Self::frame_and_motors(config, frame, out)?;
        all.add_sensors(config, taken)?;
        all.add_rest(config)?;
        Ok(all)
    }

    /// Its frame and motors, what feels things there, and which pins all that takes.
    #[inline(never)]
    fn frame_and_motors<'o>(
        config: &Config<'_>,
        frame: Frame<'_>,
        out: &'o mut Option<Self>,
    ) -> Result<(&'o mut Self, u64), Wrong> {
        let Frame {
            mut kinematics,
            steppers,
            min,
            max,
            ..
        } = frame;
        let mut more = match &frame.generic {
            Some(generic) => generic.more(config)?,
            None => frame.more,
        };
        let mut rows = frame.generic.as_ref().map(|generic| generic.rows);
        if config.has(OTHER)
            && let Some(own) = Rows::of(kinematics)
        {
            // The motor of the second carriage goes by Y or Z as well, so it has a line of its own.
            let steps = stepper(config, OTHER, 0)?.steps_per_mm;
            more[0] = Some(Line {
                stepper: motor(4, steps, false),
                goes: Goes::By(own.share(&own.more[0].unwrap_or_default(), &Rows::FIRST)),
            });
            kinematics = Kinematics::Mix(own.first.map(|by| own.share(&by, &Rows::FIRST)));
            rows = Some(own);
        }
        let tools = tools(config);
        let prints = tools.has(Kind::Printer);
        let filament = match prints {
            false => (FilamentSensor::None, false),
            true => filament(config)?,
        };
        let laser = match tools.has(Kind::Laser) {
            true => Some(laser(config)?),
            false => None,
        };
        let mut offset = [[0.0; 2]; 4];
        for (kind, section) in OTHERS {
            if tools.has(kind) && tools.first() != kind {
                for (to, key) in offset[kind as usize]
                    .iter_mut()
                    .zip(["x_offset", "y_offset"])
                {
                    *to = config.number(section, key, -500.0..=500.0)?;
                }
            }
        }
        // One without has no filament either.
        let prints = prints && config.has("extruder");
        let max_speed = config.number("printer", "max_velocity", 1.0..=100_000.0)?;
        // How much faster than the head a motor may have to go.
        let most = match kinematics {
            Kinematics::Cartesian => FASTEST,
            Kinematics::Delta(_) | Kinematics::Rotary(_) | Kinematics::Deltesian(_) => {
                let finest = steppers[..3].iter().map(|m| m.steps_per_mm);
                MOST_STEPS / (Round::STEEPEST * finest.fold(0.0, f32::max))
            }
            // How fast the bed turns is seen to by itself.
            Kinematics::Polar(_) => MOST_STEPS / steppers[1].steps_per_mm,
            Kinematics::Winch(_) => {
                let finest = steppers[..3].iter().map(|m| m.steps_per_mm);
                MOST_STEPS / finest.fold(0.0, f32::max)
            }
            // Those that go by two axes, when both of these go as fast.
            _ => {
                let mix = kinematics.mix().unwrap_or_default();
                let both = |by: &[f32; 3]| by.iter().filter(|by| **by != 0.0).count() > 1;
                let all = mix.iter().zip(&steppers).filter(|(by, _)| both(by));
                let finest = all.fold(0.0, |most: f32, (by, motor)| {
                    let much = by.iter().map(|by| by * by).sum::<f32>();
                    most.max(libm::sqrtf(much) * motor.steps_per_mm)
                });
                if finest > 0.0 {
                    MOST_STEPS / finest
                } else {
                    FASTEST
                }
            }
        };
        let speed = max_speed.min(FASTEST).min(most);
        let accel = config.number("printer", "max_accel", 1.0..=100_000.0)?;
        let z_speed = config.number_or("printer", "max_z_velocity", speed, 0.1..=100_000.0)?;
        let z_accel = match kinematics {
            // Klipper has none there.
            Kinematics::Rotary(_) => accel,
            _ => config.number_or("printer", "max_z_accel", accel, 1.0..=100_000.0)?,
        };
        let e = "extruder";
        let turns = turns(config);
        // What Klipper has an extruder do by itself unless it is told: as much as when the
        // head goes as fast as it can and lays down a line four nozzles wide and high.
        let alone = match prints {
            false => 1.0,
            true => {
                let nozzle = config.number(e, "nozzle_diameter", 0.05..=3.0)?;
                let filament = config.number_or(e, "filament_diameter", 1.75, 1.0..=5.0)?;
                4.0 * nozzle * nozzle / (core::f32::consts::PI * 0.25 * filament * filament)
            }
        };
        let shaping = [
            shaping(
                config,
                ["shaper_freq_x", "shaper_type_x", "damping_ratio_x"],
            )?,
            shaping(
                config,
                ["shaper_freq_y", "shaper_type_y", "damping_ratio_y"],
            )?,
            shaping(
                config,
                ["shaper_freq_z", "shaper_type_z", "damping_ratio_z"],
            )?,
        ];
        let shapers = shaping.map(|axis| axis.shaper().unwrap_or(Shaper::NONE));
        let engine = EngineConfig {
            machine: MachineConfig {
                kinematics,
                steppers,
                shapers,
                more,
                pressure_advance: config.number_or(e, "pressure_advance", 0.0, 0.0..=2.0)?,
                pressure_smooth: match prints {
                    // Nothing is late for it then.
                    false if laser.is_some() => 0.0,
                    _ => config
                        .number_or(e, "pressure_advance_smooth_time", 0.04, 0.0..=0.2)?
                        .min(0.05),
                },
                beam: laser.map(|(beam, _)| beam),
            },
            limits: Limits {
                speed,
                accel,
                axis_speed: [
                    speed,
                    speed,
                    z_speed.min(speed),
                    match turns {
                        // Once round in a second, unless it is said.
                        true => config.number_or(NEEDLE, "max_velocity", 360.0, 1.0..=FASTEST)?,
                        false => config
                            .number_or(
                                e,
                                "max_extrude_only_velocity",
                                max_speed * alone,
                                0.1..=100_000.0,
                            )?
                            .min(FASTEST),
                    },
                ],
                axis_accel: [
                    accel,
                    accel,
                    z_accel.min(accel),
                    match turns {
                        true => config.number_or(NEEDLE, "max_accel", 3600.0, 1.0..=HARDEST)?,
                        false => config
                            .number_or(e, "max_extrude_only_accel", accel * alone, 0.1..=1e9)?
                            .min(HARDEST),
                    },
                ],
                feed: FASTEST.min(MOST_FEED / steppers[3].steps_per_mm),
                corner_speed: config.number_or(
                    "printer",
                    "square_corner_velocity",
                    5.0,
                    0.0..=100.0,
                )?,
                cruise_ratio: config
                    .number_or("printer", "minimum_cruise_ratio", 0.5, 0.0..=0.99)?
                    .min(0.95),
                extruder_jump: config.number_or(
                    e,
                    "instantaneous_corner_velocity",
                    1.0,
                    0.0..=100.0,
                )?,
                min,
                max,
                round: frame.round,
                swing: frame.swing,
            },
            start: 0.25,
            patience: 0.1,
        };
        let mut engine = engine;
        let is_unmeasured = config.get("home_secure", "unmeasured").is_some();
        let unmeasured = unmeasured(config, kinematics)?;
        for (i, turn) in unmeasured.into_iter().enumerate() {
            if let Some(turn) = turn {
                engine.limits.axis_speed[i] = turn * TURNS.0;
                engine.limits.axis_accel[i] = turn * TURNS.1;
                if i == 3 {
                    engine.limits.feed = turn * TURNS.0;
                }
            }
        }
        for (i, (speed, motor)) in engine
            .limits
            .axis_speed
            .iter_mut()
            .zip(&steppers)
            .enumerate()
        {
            // What turns the bed is no motor of X's.
            let turns = i < 2 && matches!(kinematics, Kinematics::Polar(_));
            if !turns && motor.steps_per_mm != hs_motion::NO_MOTOR {
                *speed = speed.min(MOST_STEPS / motor.steps_per_mm);
            }
        }
        let start = [0, 1, 2].map(|i| 0.0f32.clamp(min[i], max[i]));
        if !engine.is_sound(start) {
            return Err(wrong("printer", "max_velocity", Why::Clash));
        }

        let mut taken = reserved(config, laser.is_some());
        let first = Feeder {
            heater: NOZZLE as u8,
            motor: Some(3),
            press: [
                engine.machine.pressure_advance,
                engine.machine.pressure_smooth,
            ],
            speed: engine.limits.axis_speed[3],
            accel: engine.limits.axis_accel[3],
            feed: engine.limits.feed,
            jump: engine.limits.extruder_jump,
            coldest: config.number_or(e, "min_extrude_temp", 170.0, 0.0..=500.0)?,
        };
        let mut motors = Motors {
            config,
            steppers: &steppers,
            taken: &mut taken,
            all: [None; MORE_MOTORS],
        };
        let carriages = match &frame.generic {
            Some(generic) => {
                generic.add(&mut motors)?;
                generic.shared(config, &motors.all)?
            }
            None => {
                motors.add_joining(frame.firsts.map(|(section, _)| section))?;
                if let Kinematics::Winch(_) = kinematics {
                    motors.add_cables()?;
                }
                carriages(&mut motors, kinematics)?
            }
        };
        let feeders = match prints {
            true => feeders(config, &mut motors, first, [max_speed, accel])?,
            false => [Some(first), None, None, None],
        };
        motors.add_named(&mut engine.machine.more)?;
        let motors = motors.all;
        let lifts = 1 + motors
            .iter()
            .flatten()
            .filter(|motor| motor.line == 2)
            .count();
        let buttons = buttons(config, &mut taken)?;
        let all = out.insert(Self {
            profile: Profile {
                tools,
                offset,
                engine,
                home_order: [0, 1, 2],
                firsts: marks_of(&frame),
                rows,
                home: [HomeConfig {
                    by_hand: false,
                    stalls: false,
                    at_max: false,
                    at: 0.0,
                    fast: 5.0,
                    slow: 2.0,
                    back_off: 4.0,
                    back_speed: 20.0,
                }; 3],
                home_z_over: None,
                hop: [0.0, 15.0, 50.0],
                probe: None,
                bed: None,
                belt: None,
                heaters: [None; HEATERS],
                extras: Extras::NONE,
                fan: fan(config, "fan", "fan")?,
                nozzle_fan: nozzle_fan(config)?,
                idle: config.number_or("idle_timeout", "timeout", IDLE, 0.1..=1e6)?,
                coldest: config.number_or(e, "min_extrude_temp", 170.0, 0.0..=500.0)?,
                lift: 10.0,
                retract: 2.0,
                spindle: match tools.has(Kind::Mill) {
                    true => config.number("spindle", "max_speed", 1.0..=100_000.0)?,
                    false => 0.0,
                },
                laser: laser.map(|(_, laser)| laser),
                turns,
                sensor: filament.0,
                pauses: feelers(config)
                    .next()
                    .is_none_or(|name| pauses(config, name)),
                feelers: match tools.has(Kind::Printer) {
                    true => more_feelers(config, &mut taken)?,
                    false => [None; FEELERS],
                },
                shaping: config.has("input_shaper").then_some(shaping),
                retraction: retraction(config)?,
                filament_turn: match prints && !config.is_unmeasured("turn-e") {
                    true if config.get(e, "microsteps").is_some() => steps_in_a_turn(config, e)?,
                    _ => 0.0,
                },
                unmeasured,
                more: More {
                    gantry: gantry(config, lifts)?,
                    ..More::NONE
                },
                motors,
                feeders,
                carriages,
                buttons,
            },
            sensors: [Thermistor::epcos(); HEATERS],
            wires: [None; WIRED],
            closes: [
                false,
                false,
                false,
                false,
                filament.1,
                is_reversed(config.get("probe_pressure", "pin")),
            ],
            nozzle: match prints {
                false => 0.0,
                true => config.number(e, "nozzle_diameter", 0.05..=3.0)?,
            },
            path: match prints {
                false => 0.0,
                true if config.is_unmeasured("path") => 0.0,
                true => config.number("home_secure", "filament_path", 0.0..=3000.0)?,
            },
            bed: config.pair("home_secure", "bed_size", true)?,
            unchecked: config.get("home_secure", "unchecked").is_some() || is_unmeasured,
            unmeasured: is_unmeasured,
            names: Names::NONE,
            ohms: ohms(config)?,
        });
        Ok((all, taken))
    }

    /// What it has of heaters, sensors and other things.
    #[inline(never)]
    fn add_sensors(&mut self, config: &Config<'_>, mut taken: u64) -> Result<(), Wrong> {
        let Profile {
            heaters,
            extras: things,
            tools,
            ..
        } = &mut self.profile;
        let sensors = &mut self.sensors;
        if tools.has(Kind::Printer) {
            let e = "extruder";
            if config.has(e) {
                (heaters[NOZZLE], sensors[NOZZLE]) = heater(config, e, e)?;
            }
            if config.has("heater_bed") {
                (heaters[BED], sensors[BED]) = heater(config, "heater_bed", "heater_bed")?;
            }
        }
        self.wires = one_wires(config, &mut taken)?;
        extras(config, taken, heaters, sensors, things)?;
        wired(config, heaters, sensors)
    }

    /// The rest, and what macros are called.
    #[inline(never)]
    fn add_rest(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        let Profile {
            extras: things,
            more: rest,
            firsts,
            engine,
            ..
        } = &mut self.profile;
        let steps_per_mm = [0, 1, 2].map(|i| engine.machine.steppers[i].steps_per_mm);
        *rest = More {
            swelling: swelling(config, things)?,
            gauge: gauge(config)?,
            pushes: pushes(config)?,
            pin: pin_how(config)?,
            faults: faults(config)?,
            goes_back: config.is_yes("safe_z_home", "move_to_previous"),
            lands: match feels_by_effector(config) {
                false => [0.0; 2],
                true => [
                    config.number_or("smart_effector", "probe_accel", 0.0, 0.0..=1e6)?,
                    config.number_or("smart_effector", "recovery_time", 0.4, 0.0..=60.0)?,
                ],
            },
            air: air(config, things)?,
            numbers: numbers(config, things)?,
            sure: sure(config),
            gantry: rest.gantry,
            turns: crate::controller::turns(config, firsts, steps_per_mm)?,
            ..more(config)?
        };
        self.names =
            Names::read(config.0).ok_or(wrong("gcode_macro", "gcode", Why::Unsupported))?;
        Ok(())
    }

    /// A machine that has nothing for X, Y and Z, but heaters, fans or motors that go by themselves: Klipper's
    /// `kinematics/none.py`. Moves take as long as they would.
    #[inline(never)]
    fn still<'o>(config: &Config<'_>, out: &'o mut Option<Self>) -> Result<&'o mut Self, Wrong> {
        let none = |axis| motor(axis, hs_motion::NO_MOTOR, false);
        let steppers = [none(0), none(1), none(2), fourth(config)?];
        let ends = [[-STILL; 3], [STILL; 3]];
        let frame = Frame::new(Kinematics::Cartesian, steppers, ends, AXES);
        Self::others(config, frame, out)
    }

    /// A printer whose head hangs from three carriages: Klipper's
    /// `kinematics/delta.py`.
    fn delta<'o>(config: &Config<'_>, out: &'o mut Option<Self>) -> Result<&'o mut Self, Wrong> {
        let p = "printer";
        let radius = config.number(p, "delta_radius", 20.0..=FAR)?;
        let [a, b, c] = TOWERS;
        let mut arms = [0.0; 3];
        let mut ends = [0.0; 3];
        let mut angles = [210.0, 330.0, 90.0];
        let mut home = [None; 3];
        let mut closes = [false; FIRST_SWITCHES];
        for (i, tower) in TOWERS.into_iter().enumerate() {
            // Those of the first count for the others, unless they say otherwise.
            arms[i] = match i {
                0 => config.number(a, "arm_length", 20.0..=2000.0)?,
                _ => config.number_or(tower, "arm_length", arms[0], 20.0..=2000.0)?,
            };
            ends[i] = match i {
                0 => config.number(a, "position_endstop", 10.0..=FAR)?,
                _ => config.number_or(tower, "position_endstop", ends[0], 10.0..=FAR)?,
            };
            angles[i] = config.number_or(tower, "angle", angles[i], -360.0..=720.0)?;
            let pin = config.get(tower, "endstop_pin");
            if pin.is_some_and(|pin| pin.contains("virtual_endstop")) || is_none(pin) {
                return Err(wrong(tower, "endstop_pin", Why::NoSwitch));
            }
            closes[i] = is_reversed(pin);
        }
        let delta = Delta::new(radius, arms, angles);
        let rise = [0, 1, 2].map(|i| {
            let (arm, r) = (arms[i], radius);
            libm::sqrtf((arm * arm - r * r).max(0.0))
        });
        if rise.iter().any(|rise| *rise < 10.0) {
            return Err(wrong(a, "arm_length", Why::Clash));
        }
        let tops = [0, 1, 2].map(|i| ends[i] + rise[i]);
        for (i, home) in home.iter_mut().enumerate() {
            let fast = config.number_or(a, "homing_speed", 5.0, 0.1..=500.0)?;
            *home = Some(HomeConfig {
                by_hand: false,
                stalls: false,
                at_max: true,
                at: tops[i],
                fast,
                // Klipper has half of it. But here where the switches close is how
                // high the nozzle is.
                slow: config.number_or(
                    a,
                    "second_homing_speed",
                    (fast / 2.0).min(10.0),
                    0.05..=500.0,
                )?,
                back_off: config
                    .number_or(a, "homing_retract_dist", 5.0, 0.0..=20.0)?
                    .max(1.0),
                back_speed: config.number_or(a, "homing_retract_speed", fast, 0.1..=500.0)?,
            });
        }
        let reach = config.number_or(p, "print_radius", radius, 10.0..=FAR)?;
        let round = Round::new(&delta, radius, reach, tops);
        let low = config.number_or(p, "minimum_z_position", 0.0, -20.0..=20.0)?;
        let high = ends.into_iter().fold(f32::MAX, f32::min);
        let (min, max) = (
            [-round.reach, -round.reach, low],
            [round.reach, round.reach, high],
        );
        let steppers = [
            stepper(config, a, 0)?,
            stepper(config, b, 1)?,
            stepper(config, c, 2)?,
            fourth(config)?,
        ];
        // Everything that is not about how it moves is as with any other printer.
        let mut frame = Frame::new(Kinematics::Delta(delta), steppers, [min, max], TOWERS);
        frame.round = Some(round);
        let all = Self::others(config, frame, out)?;
        let profile = &mut all.profile;
        for (to, home) in profile.home.iter_mut().zip(home.into_iter().flatten()) {
            *to = home;
        }
        profile.home_order = [0, 1, 2];
        if let Some((probe, on)) = probe(config)? {
            // The carriages' switches are at the top: the probe is only for the bed.
            let probe = Probe {
                homes: false,
                ..probe
            };
            closes[3] = on;
            profile.probe = Some(probe);
        }
        let offset = profile.probe.map_or([0.0; 2], |probe| probe.offset);
        profile.bed = bed(config, offset, min, max, false)?;
        // The filament's is known already.
        closes[4..].copy_from_slice(&all.closes[4..]);
        all.closes = closes;
        if !profile.engine.is_sound([0.0, 0.0, low.max(0.0)]) {
            return Err(wrong(p, "delta_radius", Why::Clash));
        }
        Ok(all)
    }
}

/// The sections of all tools but the print head.
const OTHERS: [(Kind, &str); 3] = [
    (Kind::Mill, "spindle"),
    (Kind::Laser, "laser"),
    (Kind::Needle, NEEDLE),
];

/// `[needle]`: a needle with a vacuum. Its settings are those of the motor that turns it, if one
/// does: `microsteps`, `full_steps_per_rotation`, `gear_ratio`, `dir_pin`, and `rotation_distance`
/// in degrees, which is 360 if the motor turns it itself; `max_velocity` and `max_accel` in degrees
/// a second. It is wired to where a print head has its extruder, so there is one of the two. What
/// switches the vacuum is an `[output_pin vacuum]`.
const NEEDLE: &str = "needle";

/// The motor on the fourth line: the filament's or the needle's, or one that is not there.
fn fourth(config: &Config<'_>) -> Result<StepperConfig, Wrong> {
    match config.has("extruder") {
        true => stepper(config, "extruder", 3),
        false if turns(config) => stepper(config, NEEDLE, 3),
        false => Ok(motor(3, 100.0, false)),
    }
}

/// Whether a motor turns the needle.
fn turns(config: &Config<'_>) -> bool {
    config.get(NEEDLE, "rotation_distance").is_some() && !config.has("extruder")
}

/// What a machine has, by its sections: `[extruder]`, `[spindle]`, `[laser]` and `[needle]`, in any
/// combination. One with none of them goes by files as a printer does: [`More::headless`](crate::More).
fn tools(config: &Config<'_>) -> Tools {
    OTHERS
        .into_iter()
        .filter(|(_, section)| config.has(section))
        .fold(None, |all: Option<Tools>, (kind, _)| {
            Some(all.map_or(Tools::only(kind), |all| all.with(kind)))
        })
        .map_or(Tools::only(Kind::Printer), |all| {
            match config.has("extruder") {
                true => all.with(Kind::Printer),
                false => all,
            }
        })
}

/// What a laser's `[laser]` says: how its power is told to it, and what keeps its beam in.
///
/// - `type`: `diode` or `co2`.
/// - `x_offset`, `y_offset`: where its beam is, seen from the print head or the spindle, if
///   it is not the only tool.
/// - `cycle_time`: how long one cycle of its power input takes, in seconds, as Klipper has it
///   for any pin.
/// - `max_power`: the most it may ever have, from 0 to 1. A CO₂ tube does not last at 1.
/// - `min_power`: the least that lights it at all, 0 unless said otherwise. A CO₂ tube
///   stays dark below a tenth or so.
/// - `scale`: what `S` is full power, as with Klipper's pins: 1000 unless said otherwise, as
///   Grbl and LightBurn have it.
/// - `lid_pin`: the switch of its lid or door, or `none`. It has to connect its pin to ground
///   while it is shut (`!`), so that a wire that has come off counts as open.
/// - `cooling_pin`: the same for what says that it is cooled. A CO₂ tube has to have it.
///
/// The last two have to be there, so that nobody leaves them out without a thought.
fn laser(config: &Config<'_>) -> Result<(BeamConfig, Laser), Wrong> {
    const L: &str = "laser";
    let source = match config.get(L, "type") {
        Some(name) if name.eq_ignore_ascii_case("diode") => Source::Diode,
        Some(name) if name.eq_ignore_ascii_case("co2") => Source::Co2,
        Some(_) => return Err(wrong(L, "type", Why::Unsupported)),
        None => return Err(wrong(L, "type", Why::Missing)),
    };
    // Low for on would be on while the chip starts.
    if is_reversed(config.get(L, "pwm_pin")) {
        return Err(wrong(L, "pwm_pin", Why::Unsupported));
    }
    let guard = |key: &'static str| match config.get(L, key) {
        None => Err(wrong(L, key, Why::Missing)),
        none if is_none(none) => Ok(false),
        pin if is_reversed(pin) => Ok(true),
        Some(_) => Err(wrong(L, key, Why::Unsupported)),
    };
    let cycle = config.number(L, "cycle_time", 0.000_02..=0.002)?;
    let most = config.number(L, "max_power", 0.01..=1.0)?;
    let beam = BeamConfig {
        // The one of the extruder's steps. It is on a pin of its own all the same: which of
        // the two the pulses go to is up to whoever plays them, by `Controller::lights`.
        bit: 6,
        cycle: libm::roundf(cycle * SLOT_HZ as f32) as u16,
        most,
        least: config.number_or(L, "min_power", 0.0, 0.0..=0.5)?,
    };
    if beam.least >= most {
        return Err(wrong(L, "min_power", Why::Clash));
    }
    let laser = Laser {
        source,
        scale: config.number_or(L, "scale", 1000.0, 1.0..=100_000.0)?,
        lid: guard("lid_pin")?,
        cooling: guard("cooling_pin")?,
    };
    if source == Source::Co2 && !laser.cooling {
        return Err(wrong(L, "cooling_pin", Why::Missing));
    }
    Ok((beam, laser))
}

/// Klipper's section for a nozzle that feels the bed with a load cell.
pub const LOAD_CELL: &str = "load_cell_probe";
/// Which section says that filament is felt on the other channel of a load cell's chip, and which that it is
/// noticed there if it is stuck: as in github.com/hyiger/coreone-indx-klipper.
pub const HALL: &str = "hx71x_filament_sensor";
/// What it can say if it is wired: Prusa's.
pub const HALL_SAYS: core::ops::RangeInclusive<i32> = 2000..=2_000_000;
/// See [`HALL`].
pub const STUCK: &str = "estall_detect";

/// The sections of a machine's load cells: `[load_cell_probe]`, `[load_cell]` and
/// `[load_cell name]`.
pub fn scales<'a>(config: &Config<'a>) -> impl Iterator<Item = &'a str> + use<'a> {
    config.sections().filter(|name| {
        let kind = name.split_ascii_whitespace().next();
        *name == LOAD_CELL || kind == Some("load_cell")
    })
}

/// The sections of what says how much motors get, and may be told another amount later: `SET_DIGIPOT`.
pub fn digipots<'a>(config: &Config<'a>) -> impl Iterator<Item = &'a str> + use<'a> {
    let is_it = |name: &&str| name.split_ascii_whitespace().next() == Some("mcp4018");
    config.sections().filter(is_it)
}

/// The setting of such a section that says on which pin its chip has something new.
pub fn scale_pin(config: &Config<'_>, section: &str) -> &'static str {
    match config.get(section, "sensor_type").unwrap_or("").trim() {
        is if is.starts_with("ads") => "data_ready_pin",
        // It has no pin: it is on the board that this hangs on.
        "indx_head" => "sensor_type",
        _ => "dout_pin",
    }
}

/// Klipper's section for a probe that measures eddy currents in the bed.
pub const EDDY: &str = "probe_eddy_current";

/// What that is called whole, if there is one.
pub fn eddy<'a>(config: &Config<'a>) -> Option<&'a str> {
    let mut all = config.sections();
    all.find(|name| name.split_ascii_whitespace().next() == Some(EDDY))
}

/// The probe that measures eddy currents.
fn eddy_probe(config: &Config<'_>, section: &str, homes: bool) -> Result<Probe, Wrong> {
    let or = |key, usual, range| config.number_in(section, EDDY, key, usual, range);
    match config.get(section, "sensor_type") {
        Some("ldc1612") => {}
        Some(_) => return Err(wrong(EDDY, "sensor_type", Why::Unsupported)),
        None => return Err(wrong(EDDY, "sensor_type", Why::Missing)),
    }
    // Only a board that it is wired to can stop in time.
    let board = config.get(section, "i2c_mcu").unwrap_or("mcu").trim();
    if !config.boards().any(|(name, _)| name == board) {
        return Err(wrong(EDDY, "i2c_mcu", Why::Unsupported));
    }
    let key = match config.get(section, "descend_z") {
        Some(_) => "descend_z",
        // As it was called until 2026.
        None => "z_offset",
    };
    if config.get(section, key).is_none() {
        return Err(wrong(EDDY, "descend_z", Why::Missing));
    }
    let height = or(key, 0.0, 0.01..=10.0)?;
    let mut seen = [f32::MAX, f32::MIN];
    for pair in config.pieces(section, "calibrate") {
        let at = pair
            .split_once(':')
            .and_then(|(at, _)| at.trim().parse().ok());
        let at = at.ok_or(wrong(EDDY, "calibrate", Why::Number))?;
        seen = [seen[0].min(at), seen[1].max(at)];
    }
    Ok(Probe {
        offset: [
            or("x_offset", 0.0, -200.0..=200.0)?,
            or("y_offset", 0.0, -200.0..=200.0)?,
        ],
        height,
        speed: or("speed", 5.0, 0.1..=100.0)?.min(10.0),
        pin: false,
        homes,
        samples: samples(config, section, EDDY)?,
        weighs: true,
        is_known: true,
        eddy: Some(Eddy {
            is_known: seen[0] <= height && height < seen[1],
            threshold: or("tap_threshold", 0.0, 0.0..=1e9)?,
            offset: or("tap_z_offset", 0.0, -5.0..=5.0)?,
        }),
    })
}

/// Whether Z homes by the probe.
fn homes_by_probe(config: &Config<'_>) -> bool {
    let own = kinds::carriage_of(config, 2).unwrap_or("stepper_z");
    let pin = config.get(own, "endstop_pin");
    pin.is_some_and(|pin| pin.contains("z_virtual_endstop"))
}

/// What feels the bed, if anything, and whether its pin is connected to ground when
/// it does.
fn probe(config: &Config<'_>) -> Result<Option<(Probe, bool)>, Wrong> {
    let homes = homes_by_probe(config);
    if let Some(section) = eddy(config) {
        return Ok(Some((eddy_probe(config, section, homes)?, false)));
    }
    let (section, pin, key) = if config.has("bltouch") {
        ("bltouch", true, "sensor_pin")
    } else if config.has("probe") {
        ("probe", false, "pin")
    } else if config.has("smart_effector") {
        // Duet's, or whatever else feels the nozzle being pushed.
        ("smart_effector", false, "pin")
    } else if config.has(LOAD_CELL) {
        // Only a board that it is wired to can stop in time.
        let key = scale_pin(config, LOAD_CELL);
        let pin = config.get(LOAD_CELL, key);
        match pin.is_some_and(|pin| config.is_on_board(pin)) {
            true => (LOAD_CELL, false, key),
            false => return Err(wrong(LOAD_CELL, key, Why::Unsupported)),
        }
    } else if homes {
        return Err(wrong("probe", "z_offset", Why::Missing));
    } else {
        return Ok(None);
    };
    let probe = Probe {
        offset: [
            config.number_or(section, "x_offset", 0.0, -200.0..=200.0)?,
            config.number_or(section, "y_offset", 0.0, -200.0..=200.0)?,
        ],
        height: config.number(section, "z_offset", -50.0..=100.0)?,
        speed: config
            .number_or(section, "speed", 5.0, 0.1..=100.0)?
            .min(10.0),
        pin,
        homes,
        samples: samples(config, section, section)?,
        weighs: section == LOAD_CELL,
        is_known: section != LOAD_CELL
            || config.get(section, "counts_per_gram").is_some()
                && (config.get(section, "reference_tare_counts").is_some()
                    || config.is_yes(section, "force_safety_limit_from_tare")),
        eddy: None,
    };
    Ok(Some((probe, is_reversed(config.get(section, key)))))
}

fn feels_by_effector(config: &Config<'_>) -> bool {
    config.has("smart_effector") && !config.has("bltouch") && !config.has("probe")
}

/// How often the probe feels each place.
fn samples(config: &Config<'_>, section: &str, known: &'static str) -> Result<Samples, Wrong> {
    let usual = Samples::USUAL;
    let or = |key, usual, range| config.number_in(section, known, key, usual, range);
    let most = crate::controller::SAMPLES as f32;
    Ok(Samples {
        count: or("samples", 1.0, 1.0..=most)? as u8,
        lift: [
            or("sample_retract_dist", usual.lift[0], 0.1..=50.0)?,
            or(
                "lift_speed",
                or("speed", usual.lift[1], 0.1..=100.0)?,
                0.1..=500.0,
            )?,
        ],
        tolerance: or("samples_tolerance", usual.tolerance, 0.0..=10.0)?,
        retries: or("samples_tolerance_retries", 0.0, 0.0..=255.0)? as u8,
        median: match config.get(section, "samples_result") {
            None | Some("average") => false,
            Some("median") => true,
            Some(_) => return Err(wrong(known, "samples_result", Why::Unsupported)),
        },
    })
}

/// Places, one behind the other or each on a line of its own.
pub(crate) fn places<const D: usize, const N: usize>(
    config: &Config<'_>,
    section: &'static str,
    key: &'static str,
) -> Result<[Option<[f32; D]>; N], Wrong> {
    let mut out = [None; N];
    let mut place = [0.0; D];
    let mut count = 0;
    for number in config.list(section, key) {
        place[count % D] = number.ok_or(wrong(section, key, Why::Number))?;
        count += 1;
        if count % D == 0 {
            let free = out.get_mut(count / D - 1);
            *free.ok_or(wrong(section, key, Why::Unsupported))? = Some(place);
        }
    }
    match count % D {
        0 => Ok(out),
        _ => Err(wrong(section, key, Why::Number)),
    }
}

/// Whether X's and Y's motors feel if the head is held up in a print. Either of them moves the head
/// both ways on many machines, so it takes both, and that they feel their ends like that as well.
fn crashes(config: &Config<'_>, stalls: [bool; 2]) -> Result<bool, Wrong> {
    let there = ["crash_detect stepper_x", "crash_detect stepper_y"].map(|name| config.has(name));
    match there {
        [false, false] => Ok(false),
        [true, true] if stalls == [true; 2] => Ok(true),
        _ => Err(wrong("crash_detect", "crash_sgt", Why::Clash)),
    }
}

/// The fans that a setting names, as bits of [`Extras::all`].
fn fans(
    config: &Config<'_>,
    all: &Extras,
    section: &'static str,
    key: &'static str,
) -> Result<u32, Wrong> {
    let names = config.get(section, key);
    let names = names.ok_or(wrong(section, key, Why::Missing))?;
    names.split(',').try_fold(0, |bits, name| {
        let at = extra_sections(config.0).position(|it| it == name.trim());
        let is_fan = |at: &usize| {
            let extra = all.all.get(*at).and_then(Option::as_ref);
            extra.is_some_and(|extra| matches!(extra.what, What::Fan(.., Rule::Asked)))
        };
        let at = at.filter(is_fan).ok_or(wrong(section, key, Why::Missing))?;
        Ok(bits | 1 << at)
    })
}

/// How the air in a machine that is closed is looked after: `[chamber_cooling]` and what belongs to that.
fn air(config: &Config<'_>, all: &Extras) -> Result<Option<Air>, Wrong> {
    const COOLS: &str = "chamber_cooling";
    const FILTERS: &str = "chamber_filtration";
    const PROTECTS: &str = "chamber_protection";
    let there = [COOLS, FILTERS, PROTECTS].map(|name| config.has(name));
    if there == [false; 3] {
        return Ok(None);
    }
    let mut sensor = 0;
    for (section, there) in [(COOLS, there[0]), (PROTECTS, there[2])] {
        if !there {
            continue;
        }
        let name = config.get(section, "sensor");
        let name = name.unwrap_or("temperature_sensor chamber");
        let at = extra_sections(config.0).position(|it| it == name);
        let found = at.and_then(|at| all.all.get(at)?.as_ref());
        sensor = match found.map(|extra| extra.what) {
            Some(What::Sensor(at, _)) => at,
            _ => return Err(wrong(section, "sensor", Why::Missing)),
        };
    }
    let or = |section, key, usual, most| config.number_or(section, key, usual, 0.0..=most);
    let is_corrected = config.get(COOLS, "bed_correction") != Some("False") && there[0];
    Ok(Some(Air {
        sensor,
        cools: match there[0] {
            true => (
                fans(config, all, COOLS, "fans")?,
                or(COOLS, "max_auto_speed", 0.4, 1.0)?,
            ),
            false => (0, 0.0),
        },
        most: or(COOLS, "max_target", 55.0, 200.0)?,
        warmer: match is_corrected {
            true => [
                or(COOLS, "correction_gain", 6.0, 50.0)?,
                config.number_or(COOLS, "correction_chamber_max", 60.0, 21.0..=200.0)?,
            ],
            false => [0.0; 2],
        },
        filters: match there[1] {
            true => Some(Filter {
                fans: fans(config, all, FILTERS, "fans")?,
                speeds: [
                    or(FILTERS, "print_speed", 0.4, 1.0)?,
                    or(FILTERS, "after_print_speed", 0.4, 1.0)?,
                ],
                after: or(FILTERS, "after_print_time", 600.0, 5400.0)? as u32,
                always: config.is_yes(FILTERS, "always"),
            }),
            false => None,
        },
        protects: match there[2] {
            true => {
                let hot = or(PROTECTS, "overheating_temp", 60.0, 200.0)?;
                let far = config.number_or(PROTECTS, "critical_temp", 65.0, hot..=200.0)?;
                let again = or(PROTECTS, "recovery_temp", 55.0, hot)?;
                Some((fans(config, all, PROTECTS, "fans")?, [hot, far, again]))
            }
            false => None,
        },
    }))
}

/// Which fans `M106 P3` and the like mean: `fan_numbers: 3=chamber_fans, 4=filtration_fan`.
fn numbers(config: &Config<'_>, all: &Extras) -> Result<[Option<u8>; FAN_NUMBERS], Wrong> {
    let mut out = [None; FAN_NUMBERS];
    let (section, key) = ("home_secure", "fan_numbers");
    for pair in config.get(section, key).unwrap_or("").split(',') {
        if pair.trim().is_empty() {
            continue;
        }
        let bad = wrong(section, key, Why::Number);
        let (number, name) = pair.split_once('=').ok_or(bad)?;
        let number: usize = number.trim().parse().map_err(|_| bad)?;
        let at = extra_sections(config.0).position(|it| {
            let of = it.strip_prefix("fan_generic ");
            of.is_some_and(|of| of.trim() == name.trim())
        });
        let at = at.filter(|at| all.all.get(*at).is_some_and(Option::is_some));
        *out.get_mut(number).ok_or(bad)? = Some(at.ok_or(bad)? as u8);
    }
    Ok(out)
}

/// The fans whose board counts how fast they turn by itself, as bits of [`FANS`].
fn sure(config: &Config<'_>) -> u32 {
    let is_sure = |section: &str| {
        let pin = config.get(section, "tachometer_pin").unwrap_or("");
        BEHIND.iter().any(|behind| pin.starts_with(behind))
    };
    let extras = extra_sections(config.0).enumerate();
    let extras = extras.filter(|(_, section)| !is_nozzle_fan(config, section));
    let extras = extras.map(|(i, section)| (2 + i, section));
    let all = extras
        .chain([(0, "fan")])
        .chain(nozzle_fan_of(config).map(|it| (1, it)));
    all.filter(|(i, section)| *i < FANS && is_sure(section))
        .fold(0, |bits, (i, _)| bits | 1 << i)
}

/// What takes a section of its own for commands that other machines do not know.
fn more(config: &Config<'_>) -> Result<More, Wrong> {
    let mut more = More {
        force: config.is_yes("force_move", "enable_force_move"),
        places: config.is_yes("force_move", "enable_force_move")
            || config.has("homing_override")
            || config.has("corexy_home_refine"),
        // A line that goes on from the one before it is part of a macro.
        measures: config.0.lines().any(|line| {
            let line = line.trim_start();
            ["BED_MESH_CALIBRATE", "BED_MESH_PROFILE"]
                .iter()
                .any(|says| {
                    line.get(..says.len())
                        .is_some_and(|line| line.eq_ignore_ascii_case(says))
                })
        }),
        loops: config.has("sdcard_loop"),
        door: config.has("door_sensor"),
        jumps: config
            .has(STUCK)
            .then(|| config.is_not_no(STUCK, "default_enabled")),
        cut: config.has("power_panic"),
        mmu: config.has("stock_mmu"),
        nozzle: config
            .sections()
            .filter(|section| section.starts_with("gcode_button "))
            .position(|section| {
                let pin = config.get(section, "pin").map(str::trim);
                pin.is_some_and(|pin| pin == "indx_head:nozzle_present")
            })
            .map(|at| at as u8),
        free: match config.get("home_secure", "free_area") {
            None => None,
            Some(_) => {
                let mut all = config.list("home_secure", "free_area");
                let all: [Option<f32>; 5] = core::array::from_fn(|_| all.next().flatten());
                match all {
                    [Some(a), Some(b), Some(c), Some(d), None] if a < c && b < d => {
                        Some([[a, b], [c, d]])
                    }
                    _ => return Err(wrong("home_secure", "free_area", Why::Number)),
                }
            }
        },
        sheet: config.pair("home_secure", "sheet_point", false)?,
        sheet_from: config.pair("home_secure", "sheet_from", false)?,
        uneven: config.maybe("uneven_bed", 0.1..=20.0)?,
        ceiling: config.maybe("ceiling_clearance", 1.0..=1000.0)?,
        fan_in_heat: match config.pair("home_secure", "fan_in_heat", false)? {
            Some([above, most]) if (0.0..=1.0).contains(&most) => [above, most],
            Some(_) => return Err(wrong("home_secure", "fan_in_heat", Why::Number)),
            None => More::NONE.fan_in_heat,
        },
        soaks: match config.maybe("expansion_joints", 1.0..=2.0)? {
            // Prusa's of the second kind: `ejg2_frame_heatup_speedup` and `ejg2_frame_soak_min_target`.
            Some(2.0) => [2.0, 85.0],
            None | Some(1.0) => More::NONE.soaks,
            Some(_) => return Err(wrong("home_secure", "expansion_joints", Why::Number)),
        },
        prusa: config.is_yes("home_secure", "prusa_gcode"),
        headless: !config.has("extruder"),
        still: config.get("printer", "kinematics") == Some("none"),
        ..More::NONE
    };
    let skew = "skew_correction";
    if config.has(skew) {
        let mut skews = [None; SKEWS];
        let named = config.0.lines().filter_map(heading);
        let named = named.filter_map(|section| Some((section, section.split_once(' ')?)));
        let mut free = skews.iter_mut();
        for (section, (_, name)) in named.filter(|(_, (kind, _))| *kind == skew) {
            let of = |key| {
                let value = config.get(section, key);
                let value = value.ok_or(wrong(skew, key, Why::Missing))?;
                let value = value.parse::<f64>().ok().filter(|v| v.abs() < 1.0);
                value.ok_or(wrong(skew, key, Why::Number))
            };
            let free = free
                .next()
                .ok_or(wrong(skew, "xy_skew", Why::Unsupported))?;
            *free = Some((
                Words::mark(name.trim().as_bytes()),
                [of("xy_skew")?, of("xz_skew")?, of("yz_skew")?],
            ));
        }
        more.skews = Some(skews);
    }
    let across = |section| {
        let height = config.number_or(section, "horizontal_move_z", 5.0, 0.0..=100.0)?;
        let speed = config.number_or(section, "speed", 50.0, 0.01..=10_000.0)?;
        Ok([height, speed])
    };
    let screws = "screws_tilt_adjust";
    if config.has(screws) {
        const KEYS: [&str; SCREWS] = [
            "screw1", "screw2", "screw3", "screw4", "screw5", "screw6", "screw7", "screw8",
        ];
        for (screw, key) in more.screws.iter_mut().zip(KEYS) {
            *screw = config.pair(screws, key, false)?;
        }
        more.across[0] = across(screws)?;
        if more.screws[..3].contains(&None) {
            return Err(wrong(screws, "screw3", Why::Missing));
        }
    }
    let tilt = "bed_tilt";
    if config.has(tilt) {
        let or = |key| config.number_or(tilt, key, 0.0, -10.0..=10.0);
        more.tilt = Some([or("x_adjust")?, or("y_adjust")?, or("z_adjust")?]);
        more.tilts = places(config, tilt, "points")?;
        more.across[1] = across(tilt)?;
    }
    more.presses = presses(config)?;
    more.shakes = crate::shake::shakes(config)?;
    more.twists = twists(config)?;
    more.prepares = prepares(config);
    more.hushes = hushes(config)?;
    more.combined = combined(config)?;
    Ok(more)
}

/// `sensor_type: temperature_combined`: see [`More::combined`].
fn combined(config: &Config<'_>) -> Result<[Option<Combined>; COMBINED], Wrong> {
    let mut out = [None; COMBINED];
    let all = extra_sections(config.0).filter(|section| is_combined(config, section));
    for (to, section) in out.iter_mut().zip(all) {
        let kind = is_extra(section).map_or("temperature_sensor", |(kind, _)| kind);
        let no = |key, why| wrong(kind, key, why);
        let missing = no("sensor_list", Why::Missing);
        let mut of = 0;
        for name in config
            .get(section, "sensor_list")
            .ok_or(missing)?
            .split(',')
        {
            let name = name.trim();
            let at = match name {
                "extruder" => NOZZLE,
                "heater_bed" => BED,
                _ => {
                    let mut others = extra_sections(config.0);
                    let is_one = |other: &&str| {
                        // One of those would have to be worked out first.
                        *other == name
                            && config.get(other, "sensor_type").is_some()
                            && !is_combined(config, other)
                    };
                    let other = others.find(is_one);
                    let other = other.ok_or(no("sensor_list", Why::Unsupported))?;
                    sensor_of(config, other, kind)?
                }
            };
            of |= 1 << at;
        }
        let takes = match config.get(section, "combination_method") {
            Some("min") => Takes::Least,
            Some("max") => Takes::Most,
            Some("mean") => Takes::Mean,
            Some(_) => return Err(no("combination_method", Why::Unsupported)),
            None => return Err(no("combination_method", Why::Missing)),
        };
        let apart = config.number_in(section, kind, "maximum_deviation", 0.0, 0.0..=1e9)?;
        if apart == 0.0 {
            return Err(no("maximum_deviation", Why::Missing));
        }
        *to = Some(Combined {
            at: sensor_of(config, section, kind)? as u8,
            of,
            takes,
            apart,
        });
    }
    Ok(out)
}

/// `[homing_heaters]`: see [`More::hushes`]. All, if it does not say which.
fn hushes(config: &Config<'_>) -> Result<Option<[u16; 2]>, Wrong> {
    const SECTION: &str = "homing_heaters";
    if !config.has(SECTION) {
        return Ok(None);
    }
    let all = |key, bit: &dyn Fn(&str) -> Option<usize>| {
        let Some(names) = config.get(SECTION, key) else {
            return Ok(u16::MAX);
        };
        let mut names = names.split(',').map(|name| bit(name.trim()));
        names
            .try_fold(0, |all, bit| Some(all | 1 << bit?))
            .ok_or(wrong(SECTION, key, Why::Unsupported))
    };
    let heater = |name: &str| match name {
        "extruder" => Some(NOZZLE),
        "heater_bed" => Some(BED),
        _ => {
            let is_it = |section: &str| {
                let kind = is_extra(section);
                section == name && matches!(kind, Some(("heater_generic" | "extruder", _)))
            };
            let own = extra_sections(config.0).find(|section| is_it(section))?;
            sensor_of(config, own, "heater_generic").ok()
        }
    };
    let motor = |name: &str| {
        let axis = name.strip_prefix("stepper_")?.bytes().next()?;
        let at = |of: &[u8; 3]| of.iter().position(|it| *it == axis);
        at(b"xyz")
            .or_else(|| at(b"abc"))
            .filter(|_| config.has(name))
    };
    Ok(Some([all("heaters", &heater)?, all("steppers", &motor)?]))
}

/// Whether a probe has lines of G-code that come before it feels something, or after: see
/// [`More::prepares`].
fn prepares(config: &Config<'_>) -> Option<bool> {
    let mut inside = false;
    let has = config.0.lines().any(|line| {
        if let Some(name) = heading(line) {
            inside = name == "probe";
        }
        let key = line.split([':', '=']).next().unwrap_or("").trim_end();
        let is_one = ["activate_gcode", "deactivate_gcode"];
        inside && is_one.iter().any(|it| key.eq_ignore_ascii_case(it))
    });
    let each = config.get("probe", "deactivate_on_each_sample");
    let not = |value: &str| {
        ["false", "no", "off", "0"]
            .iter()
            .any(|is| value.eq_ignore_ascii_case(is))
    };
    has.then(|| !each.is_some_and(not))
}

/// `[axis_twist_compensation]`: how much the bed is higher than the probe says.
fn twists(config: &Config<'_>) -> Result<[Option<Twist>; 2], Wrong> {
    const SECTION: &str = "axis_twist_compensation";
    let mut out = [None; 2];
    let keys = [
        [
            "z_compensations",
            "compensation_start_x",
            "compensation_end_x",
        ],
        [
            "zy_compensations",
            "compensation_start_y",
            "compensation_end_y",
        ],
    ];
    for (to, [all, from, till]) in out.iter_mut().zip(keys) {
        let found: [Option<[f32; 1]>; MESH] = places(config, SECTION, all)?;
        let count = found.iter().flatten().count();
        if count == 0 {
            continue;
        }
        let twist = Twist {
            from: config.number(SECTION, from, -FAR..=FAR)?,
            to: config.number(SECTION, till, -FAR..=FAR)?,
            count: count as u8,
            by: found.map(|by| by.map_or(0.0, |[by]| by)),
        };
        if count == 1 || fabsf(twist.to - twist.from) < 1.0 {
            return Err(wrong(SECTION, all, Why::Clash));
        }
        *to = Some(twist);
    }
    Ok(out)
}

/// `[z_thermal_adjust]`, whose sensor is one of `extras`.
fn swelling(config: &Config<'_>, extras: &Extras) -> Result<Option<Swelling>, Wrong> {
    const SECTION: &str = "z_thermal_adjust";
    let at = extra_sections(config.0).position(|section| section == SECTION);
    let Some(what) = at.and_then(|at| extras.all.get(at)?.as_ref()) else {
        return Ok(None);
    };
    let What::Sensor(sensor, _) = what.what else {
        return Ok(None);
    };
    let or = |key, usual, range| config.number_or(SECTION, key, usual, range);
    Ok(Some(Swelling {
        sensor,
        by: or("temp_coeff", 0.0, -1.0..=1.0)?,
        smooth: or("smooth_time", 2.0, 0.01..=1e6)?,
        below: or("z_adjust_off_above", 1e8, -1e8..=1e8)?,
        most: or("max_z_adjustment", 1e8, 0.0..=1e8)?,
    }))
}

/// How it is found out how high the nozzle is over its probe: Sovol's `[z_offset_calibration]`, with
/// a pad beside the bed that feels being pressed, `[probe_pressure]`. That has to be on a board of
/// the machine's own, which stops the motors that press.
fn presses(config: &Config<'_>) -> Result<Option<Presses>, Wrong> {
    let (section, pad) = ("z_offset_calibration", "probe_pressure");
    let is_there = config
        .get(pad, "pin")
        .is_some_and(|pin| config.is_on_board(pin));
    if !config.has(section) || !is_there {
        return Ok(None);
    }
    let at = |key| {
        let at = config.pair(section, key, false)?;
        at.ok_or(wrong(section, key, Why::Missing))
    };
    let or = |key, usual, range| config.number_or(section, key, usual, range);
    let speed = config.number_or(pad, "speed", 5.0, 0.1..=20.0)?;
    Ok(Some(Presses {
        middle: at("center_xy_position")?,
        pad: at("endstop_xy_position")?,
        hop: [
            or("z_hop", 10.0, 1.0..=100.0)?,
            or("z_hop_speed", 5.0, 0.1..=100.0)?,
        ],
        across: or("speed", 180.0, 0.1..=1000.0)?,
        thick: or("internalendstopoffset", 0.75, -10.0..=10.0)?,
        speed,
        samples: samples(config, pad, pad)?,
    }))
}

/// Where to measure the bed, if it is to be. `offset`: where the probe is beside the nozzle,
/// or a sheet of paper under that.
fn bed(
    config: &Config<'_>,
    offset: [f32; 2],
    low: [f32; 3],
    high: [f32; 3],
    is_belt: bool,
) -> Result<Option<BedArea>, Wrong> {
    let section = "bed_mesh";
    if !config.has(section) {
        return Ok(None);
    }
    let round = config.number_or(section, "mesh_radius", 0.0, 0.0..=FAR)?;
    let round = libm::floorf(round * 10.0 + 0.001) / 10.0;
    let (min, max, count) = if round > 0.0 {
        let count = config.number_or(section, "round_probe_count", 5.0, 3.0..=99.0)?;
        if count % 2.0 != 1.0 {
            return Err(wrong(section, "round_probe_count", Why::Number));
        }
        let [x, y] = config
            .pair(section, "mesh_origin", false)?
            .unwrap_or([0.0; 2]);
        ([x - round, y - round], [x + round, y + round], [count; 2])
    } else {
        let missing = |key| wrong(section, key, Why::Missing);
        (
            config
                .pair(section, "mesh_min", false)?
                .ok_or(missing("mesh_min"))?,
            config
                .pair(section, "mesh_max", false)?
                .ok_or(missing("mesh_max"))?,
            config
                .pair(section, "probe_count", true)?
                .unwrap_or([3.0; 2]),
        )
    };
    // Only where the probe gets to.
    let (mut from, mut to) = (min, max);
    // Along a belt there is nothing to measure, as that goes on for ever.
    if is_belt && count[1] != 1.0 {
        return Err(wrong(section, "probe_count", Why::Unsupported));
    }
    // Of a round one what is in reach is not round, so that is found out place by place.
    let ways = match round > 0.0 {
        true => 0,
        false => 2 - usize::from(is_belt),
    };
    for i in 0..ways {
        from[i] = min[i].max(low[i] + offset[i]);
        to[i] = max[i].min(high[i] + offset[i]);
        if to[i] - from[i] < 10.0 {
            return Err(wrong(section, "mesh_max", Why::Clash));
        }
    }
    if count[0] < 2.0 || count[1] < 2.0 && !is_belt || !fits(count) {
        return Err(wrong(section, "probe_count", Why::Number));
    }
    // Klipper's 0 is to follow it all the way up.
    let whole = config.number_or(section, "fade_start", 1.0, 0.0..=100.0)?;
    let none = config.number_or(section, "fade_end", 0.0, 0.0..=1000.0)?;
    let area = BedArea {
        min: from,
        max: to,
        count: count.map(|count| count as usize),
        curve: Curve {
            between: config
                .pair(section, "mesh_pps", true)?
                .map_or(Curve::USUAL.between, |all| {
                    all.map(|one| one.clamp(0.0, 50.0) as u8)
                }),
            tension: match config.get(section, "algorithm") {
                Some("bicubic") => {
                    Some(config.number_or(section, "bicubic_tension", 0.2, 0.0..=2.0)?)
                }
                None | Some("lagrange") => None,
                Some(_) => return Err(wrong(section, "algorithm", Why::Unsupported)),
            },
        },
        target: match config.get(section, "fade_target") {
            None => None,
            Some(_) => Some(config.number(section, "fade_target", -10.0..=10.0)?),
        },
        round: (round > 0.0).then_some(round),
        zero: config.pair(section, "zero_reference_position", false)?,
        fade: [whole, none.max(whole)],
        across: [
            // The probe is not always out of the way before it is up.
            config
                .number_or(
                    section,
                    ["horizontal_move_z", "horizontal_move_y"][usize::from(is_belt)],
                    5.0,
                    0.1..=100.0,
                )?
                .max(1.0),
            config.number_or(section, "speed", 50.0, 0.1..=2000.0)?,
        ],
    };
    Ok(Some(area))
}

/// Where the bed is measured, wherever the probe gets to, and where it is not to be: for whoever goes round it by hand.
pub fn bed_area(config: &Config<'_>) -> Option<(BedArea, Faults)> {
    let is_belt = config.get("home_secure", "belt_clear").is_some();
    let area = bed(config, [0.0; 2], [-FAR; 3], [FAR; 3], is_belt).ok()??;
    Some((area, faults(config).ok()?))
}

/// Whether there is room for so many places.
pub(crate) fn fits(count: [f32; 2]) -> bool {
    count.iter().all(|count| *count <= WIDEST as f32) && count[0] * count[1] <= MEASURED as f32
}

/// Where the bed is not to be felt.
fn faults(config: &Config<'_>) -> Result<Faults, Wrong> {
    const KEYS: [[&str; 2]; FAULTS] = [
        ["faulty_region_1_min", "faulty_region_1_max"],
        ["faulty_region_2_min", "faulty_region_2_max"],
        ["faulty_region_3_min", "faulty_region_3_max"],
        ["faulty_region_4_min", "faulty_region_4_max"],
        ["faulty_region_5_min", "faulty_region_5_max"],
        ["faulty_region_6_min", "faulty_region_6_max"],
        ["faulty_region_7_min", "faulty_region_7_max"],
        ["faulty_region_8_min", "faulty_region_8_max"],
    ];
    let section = "bed_mesh";
    if config.get(section, "faulty_region_9_min").is_some() {
        return Err(wrong(section, "faulty_region_9_min", Why::Unsupported));
    }
    let mut out = [None; FAULTS];
    for i in 0..FAULTS {
        let [low, high] = KEYS[i];
        let Some(from) = config.pair(section, low, false)? else {
            break;
        };
        let to = config.pair(section, high, false)?;
        let to = to.ok_or(wrong(section, high, Why::Missing))?;
        let new = [
            [from[0].min(to[0]), from[1].min(to[1])],
            [from[0].max(to[0]), from[1].max(to[1])],
        ];
        // As with Klipper none may have a corner in another.
        let corners = |[a, b]: [[f32; 2]; 2]| [a, [a[0], b[1]], b, [b[0], a[1]]];
        let is_in = |[x, y]: [f32; 2], [a, b]: [[f32; 2]; 2]| {
            (a[0]..=b[0]).contains(&x) && (a[1]..=b[1]).contains(&y)
        };
        let mut others = out.iter().flatten();
        if others.any(|other| {
            corners(new).iter().any(|at| is_in(*at, *other))
                || corners(*other).iter().any(|at| is_in(*at, new))
        }) {
            return Err(wrong(section, low, Why::Clash));
        }
        out[i] = Some(new);
    }
    Ok(out)
}

fn motor(axis: u8, steps_per_mm: f32, reversed: bool) -> StepperConfig {
    StepperConfig {
        steps_per_mm,
        step_bit: 2 * axis,
        dir_bit: 2 * axis + 1,
        reversed,
    }
}

/// Whether it is said that there is no such pin.
fn is_none(pin: Option<&str>) -> bool {
    pin.is_some_and(|pin| pin.eq_ignore_ascii_case("none"))
}

/// Whether a pin's name says that it works the other way round.
fn is_reversed(pin: Option<&str>) -> bool {
    pin.is_some_and(|pin| pin.trim_start_matches(['^', '~']).starts_with('!'))
}

impl<'a> Config<'a> {
    /// The boards that the machine has of its own and that this chip talks to: their names, and
    /// what says how to reach them, if that is there already. One that is on some other
    /// computer's `serial` is none.
    pub fn boards(&self) -> impl Iterator<Item = (&'a str, Option<&'a str>)> {
        self.sections().filter_map(|heading| {
            let name = match heading {
                "mcu" => "mcu",
                other => other.strip_prefix("mcu ")?.trim(),
            };
            let wire = self.get(heading, "canbus_uuid").or_else(|| {
                let serial = self.get(heading, "serial")?;
                is_wire(serial).then_some(serial)
            });
            // One with neither is still to be said which it is.
            let elsewhere = heading == "mcu" || self.get(heading, "serial").is_some();
            (wire.is_some() || !elsewhere).then_some((name, wire))
        })
    }

    /// Where a pin is, if that is on a board of the machine's own.
    pub fn pin(&self, text: &'a str) -> Option<Pin<'a>> {
        let name = text.trim_start_matches(['^', '~', '!', ' ']);
        let marks = &text[..text.len() - name.len()];
        let (board, name) = name.split_once(':').unwrap_or(("mcu", name));
        let (board, name) = (board.trim(), name.trim());
        let is_board = |name: &str| self.boards().any(|(it, _)| it == name);
        // One of a chip that has more of them is told by what that is on.
        let whole = &text[marks.len()..];
        let chip = self.chip(board).filter(|_| !is_board(board));
        let (board, name) = match chip {
            Some(chip) => (
                self.get(chip, "i2c_mcu").unwrap_or("mcu").trim(),
                whole.trim(),
            ),
            None => (board, name),
        };
        // One that is measured beside two others is on their board.
        let board = match is_board(board) {
            true => board,
            // It is called by both names then: no board has a pin with a colon in it.
            false if BEHIND.contains(&board) => {
                return Some(Pin {
                    board: self.behind(board)?,
                    name: text[marks.len()..].trim(),
                    pull: 0,
                    inverted: marks.contains('!'),
                    cycle: None,
                    range: None,
                    hard: false,
                });
            }
            false => {
                let beside = self.get(self.scaled(board)?, "vref_pin")?;
                let on = beside
                    .split_once(':')
                    .map_or("mcu", |(board, _)| board.trim());
                Some(on).filter(|on| is_board(on))?
            }
        };
        Some(Pin {
            board,
            name: self.alias(board, name).unwrap_or(name),
            pull: i8::from(marks.contains('^')) - i8::from(marks.contains('~')),
            inverted: marks.contains('!'),
            cycle: None,
            range: None,
            hard: false,
        })
    }

    /// The section of a chip that has pins of its own, by what comes before those: `[ads1x1x name]`
    /// and `[sx1509 name]`. What [`Self::pin`] calls one of them has that before it.
    pub fn chip(&self, name: &str) -> Option<&'a str> {
        self.sections().find(|section| {
            let Some((kind, of)) = section.split_once(' ') else {
                return false;
            };
            match kind {
                "ads1x1x" => of.trim() == name,
                "sx1509" => name.strip_prefix("sx1509_") == Some(of.trim()),
                _ => false,
            }
        })
    }

    /// The board that one of [`BEHIND`] hangs on, if the machine has that.
    pub fn behind(&self, name: &str) -> Option<&'a str> {
        let known = BEHIND.into_iter().find(|known| *known == name)?;
        let bus = "puppybus";
        if !self.has(known) || !self.has(bus) || !self.has(BEHIND[0]) {
            return None;
        }
        let pin = self.get(bus, "de_pin").unwrap_or("PB7");
        self.pin(pin).map(|pin| pin.board)
    }

    /// The section of an `[adc_scaled name]`, whose pins say what the most and the least are that
    /// others on its board read.
    pub fn scaled(&self, name: &str) -> Option<&'a str> {
        self.sections().find(|section| {
            let of = section.strip_prefix("adc_scaled ");
            of.is_some_and(|of| of.trim() == name.trim())
        })
    }

    /// What `[board_pins]` calls this one.
    fn alias(&self, board: &str, name: &str) -> Option<&'a str> {
        let kinds = |section: &&str| section.split_ascii_whitespace().next() == Some("board_pins");
        self.sections().filter(kinds).find_map(|section| {
            let mut boards = self.get(section, "mcu").unwrap_or("mcu").split(',');
            boards.find(|it| it.trim() == board)?;
            let (mut inside, mut open) = (false, false);
            self.0.lines().find_map(|line| {
                if let Some(name) = heading(line) {
                    (inside, open) = (name == section, false);
                    return None;
                }
                let pairs = match line
                    .split_once(':')
                    .filter(|_| !line.starts_with([' ', '\t']))
                {
                    Some((key, pairs)) => {
                        open = inside && key.trim().starts_with("aliases");
                        pairs
                    }
                    None => line,
                };
                uncommented(pairs)
                    .split(',')
                    .filter(|_| open)
                    .find_map(|pair| {
                        let (known, pin) = pair.split_once('=')?;
                        (known.trim() == name).then_some(pin.trim())
                    })
            })
        })
    }

    /// The pins of a setting that are on boards of the machine's own: one, or all of a
    /// `multi_pin:name`. None if it is wired to this chip.
    fn pins(&self, section: &str, key: &str) -> impl Iterator<Item = Pin<'a>> {
        let text = self.get(section, key).unwrap_or("").trim();
        let bare = text.trim_start_matches(['^', '~', '!', ' ']);
        let of = bare.strip_prefix("multi_pin:");
        // All of them the other way round.
        let turned = of.is_some() && text[..text.len() - bare.len()].contains('!');
        let all = of.map(|of| {
            let many = self.sections().find(|section| {
                let of_these = section.strip_prefix("multi_pin ");
                of_these.map(str::trim) == Some(of.trim())
            });
            many.and_then(|many| self.get(many, "pins")).unwrap_or("")
        });
        let all = all.unwrap_or(text).split(',').map(str::trim);
        all.filter(|pin| !pin.is_empty())
            .filter_map(|pin| self.pin(pin))
            .map(move |pin| Pin {
                inverted: pin.inverted != turned,
                ..pin
            })
    }

    /// Says what the pins of a setting are for, and whether there are any on such a board.
    fn found(&self, does: Does, section: &str, key: &str) -> bool {
        let mut any = false;
        let cycle = match key {
            "heater_pin" => "pwm_cycle_time",
            _ => "cycle_time",
        };
        let cycle = self.get(section, cycle).and_then(|text| text.parse().ok());
        let cycle = cycle.filter(|cycle| CYCLES.contains(cycle));
        let hard = key == "pin" && self.is_yes(section, "hardware_pwm");
        for pin in self.pins(section, key) {
            let range = analog(self, section);
            let pin = Pin {
                cycle,
                hard,
                range,
                ..pin
            };
            any = true;
            if let Some(each) = self.1 {
                each(does, pin);
            }
        }
        any
    }
}

/// Between which shares of the board's supply a switch is pressed that says it by its voltage: Klipper's
/// `analog_range`, in ohms to ground.
fn analog(config: &Config<'_>, section: &str) -> Option<[f32; 2]> {
    let (low, high) = config.get(section, "analog_range")?.split_once(',')?;
    let ohms = |text: &str| text.trim().parse::<f32>().ok().filter(|ohms| *ohms >= 0.0);
    let pull = config
        .get(section, "analog_pullup_resistor")
        .map_or(Some(4700.0), ohms)?;
    let share = |ohms: f32| ohms / (ohms + pull);
    Some([share(ohms(low)?), share(ohms(high)?)])
}

/// How long a round of what is switched on for a share of the time may take, in seconds.
const CYCLES: core::ops::RangeInclusive<f32> = 0.000_002..=10.0;
/// The shortest that this chip can share out by itself.
const SHORTEST: u32 = 10;

/// Whether Klipper's `serial` is a wire of this chip: `uart1`, `uart2`, or its `usb`, or a
/// certain board there: `usb:36FFD8054255373740662057`.
fn is_wire(serial: &str) -> bool {
    matches!(serial, "uart1" | "uart2" | "usb") || serial.starts_with("usb:")
}

impl Config<'_> {
    /// Whether a pin is on a board of the machine's own.
    pub(crate) fn is_on_board(&self, pin: &str) -> bool {
        let name = pin.trim_start_matches(['^', '~', '!', ' ']);
        let board = name
            .split_once(':')
            .map_or("mcu", |(board, _)| board.trim());
        let board = match self.chip(board) {
            Some(chip) => self.get(chip, "i2c_mcu").unwrap_or("mcu").trim(),
            None => board,
        };
        self.boards().any(|(it, _)| it == board) || self.behind(board).is_some()
    }
}

/// Says of everything that every printer has which pins of its own boards it is on.
#[inline(never)]
fn wired(
    config: &Config<'_>,
    heaters: &[Option<HeaterConfig>; HEATERS],
    sensors: &[Thermistor; HEATERS],
) -> Result<(), Wrong> {
    for (i, section) in ["extruder", "heater_bed"].into_iter().enumerate() {
        let Some(heater) = &heaters[i] else { continue };
        let on = config.found(Does::Heats(i as u8), section, "heater_pin");
        let shares = window(&sensors[i], [heater.min_temp, heater.max_temp]);
        let reads = match behind(config, section) {
            Some(pin) => {
                if let Some(each) = config.1 {
                    each(
                        Does::Speaks(i as u8, [heater.min_temp, heater.max_temp]),
                        pin,
                    );
                }
                true
            }
            None => config.found(Does::Reads(i as u8, shares), section, "sensor_pin"),
        };
        // The board that heats has to see for itself when that is too much.
        if on != reads {
            return Err(wrong(section, "sensor_pin", Why::Clash));
        }
    }
    config.found(Does::Fan, "fan", "pin");
    tacho(config, "fan", 0)?;
    if let Some(section) = nozzle_fan_of(config) {
        config.found(Does::NozzleFan, section, "pin");
        tacho(config, section, 1)?;
    }
    for (i, section) in extra_sections(config.0).enumerate() {
        if !is_nozzle_fan(config, section) {
            tacho(config, section, 2 + i)?;
        }
    }
    for (i, section) in ends_of(config).into_iter().enumerate() {
        let does = Does::Feels(i as u8);
        let pin = config.get(section, "endstop_pin").unwrap_or("");
        if i < 2 && pin.starts_with("probe:") {
            for section in ["probe", "smart_effector"] {
                if config.found(does, section, "pin") {
                    break;
                }
            }
        } else if let Some((kind, motor)) = pin
            .split_once(':')
            .filter(|(_, pin)| pin.trim() == "virtual_endstop")
            .and_then(|(chip, _)| chip.trim().split_once('_'))
        {
            if let Some((section, key)) = stall_pin(config, kind, motor) {
                config.found(does, section, key);
            }
        } else if !pin.contains("virtual_endstop") {
            config.found(does, section, "endstop_pin");
        }
    }
    let probe = Does::Feels(3);
    if config.has("bltouch") {
        config.found(probe, "bltouch", "sensor_pin");
        config.found(Does::ProbePin, "bltouch", "control_pin");
    } else if !AXES[..2].iter().any(|axis| {
        // It is that axis's switch.
        let pin = config.get(axis, "endstop_pin");
        pin.is_some_and(|pin| pin.starts_with("probe:"))
    }) && !config.found(probe, "probe", "pin")
    {
        config.found(probe, "smart_effector", "pin");
    }
    let homes = homes_by_probe(config);
    let weighs = Does::Weighs(if homes { 2 } else { 3 });
    if let Some(section) = eddy(config) {
        // It has no pin of its own.
        if let Some(each) = config.1 {
            each(
                weighs,
                Pin {
                    range: None,
                    board: config.get(section, "i2c_mcu").unwrap_or("mcu").trim(),
                    name: "",
                    pull: 0,
                    inverted: false,
                    cycle: None,
                    hard: false,
                },
            );
        }
    } else if config.has(LOAD_CELL) {
        config.found(weighs, LOAD_CELL, scale_pin(config, LOAD_CELL));
    }
    if config.has("z_offset_calibration") {
        config.found(Does::Feels(PRESSED), "probe_pressure", "pin");
    }
    if let Some(section) = feelers(config).next() {
        config.found(Does::Feels(4), section, "switch_pin");
    }
    for section in extra_sections(config.0) {
        let Some((kind, _)) = is_extra(section) else {
            continue;
        };
        if !has_sensor(config, section) || is_combined(config, section) {
            continue;
        }
        if config.get(section, "sensor_type") == Some(one_wire::KIND) {
            // It is on this chip, and what heats on a board that board has to see.
            let heats = config.get(section, "heater_pin");
            if heats.is_some_and(|pin| config.is_on_board(pin)) {
                return Err(wrong(kind, "sensor_pin", Why::Clash));
            }
            continue;
        }
        let at = sensor_of(config, section, kind)?;
        let limit = |key, usual| config.number_in(section, kind, key, usual, -1000.0..=1e9);
        let limits = [limit("min_temp", -273.15)?, limit("max_temp", 1e9)?];
        if let Some(pin) = behind(config, section) {
            if let Some(each) = config.1 {
                each(Does::Speaks(at as u8, limits), pin);
            }
            continue;
        }
        let speaks = is_paired(config, section);
        if speaks || config.get(section, "sensor_pin").is_none() {
            let key = if speaks { "i2c_mcu" } else { "sensor_mcu" };
            let board = config.get(section, key).unwrap_or("mcu").trim();
            if let (Some(each), Some((board, _))) =
                (config.1, config.boards().find(|(it, _)| *it == board))
            {
                each(
                    match speaks {
                        true => Does::Speaks(at as u8, limits),
                        false => Does::Warms(at as u8, limits),
                    },
                    Pin {
                        board,
                        name: "ADC_TEMPERATURE",
                        pull: 0,
                        inverted: false,
                        cycle: None,
                        range: None,
                        hard: false,
                    },
                );
            }
            continue;
        }
        let shares = window(&sensors[at], limits);
        config.found(Does::Reads(at as u8, shares), section, "sensor_pin");
        let heats = config.get(section, "heater_pin");
        if heats.is_some_and(|pin| !config.is_on_board(pin)) {
            return Err(wrong(kind, "sensor_pin", Why::Clash));
        }
    }
    Ok(())
}

/// Says what tells how fast this fan turns, if anything on a board of the machine's own does.
fn tacho(config: &Config<'_>, section: &str, fan: usize) -> Result<(), Wrong> {
    const KEY: &str = "tachometer_pin";
    if fan >= FANS || config.get(section, KEY).is_none() {
        return Ok(());
    }
    let pulses = config.number_in(section, "fan", "tachometer_ppr", 2.0, 1.0..=20.0)?;
    let is_there = config.found(Does::Turns(fan as u8, pulses as u8), section, KEY);
    if is_there && config.get(section, "tachometer_select_pin").is_some() {
        config.found(Does::Selects(fan as u8), section, "tachometer_select_pin");
    }
    Ok(())
}

/// Between which shares of its voltage a sensor is as cold and as hot as it may be.
fn window(sensor: &Thermistor, [least, most]: [f32; 2]) -> [f32; 2] {
    let [a, b] = [most, least].map(|temp| sensor.share_at(temp));
    [a.min(b), a.max(b)]
}

/// Whether its sensor is a chip that says by two wires how warm it is.
fn is_paired(config: &Config<'_>, section: &str) -> bool {
    let kind = config.get(section, "sensor_type");
    kind.is_some_and(|kind| crate::PAIRED.contains(&kind))
}

/// What says how warm it is if that is one of [`BEHIND`]: as a pin.
fn behind<'a>(config: &Config<'a>, section: &str) -> Option<Pin<'a>> {
    let kind = config.get(section, "sensor_type")?;
    let name = match (BEHIND.into_iter().position(|it| it == kind)?, section) {
        (0, _) => "stock_extension:temperature",
        (1, "heater_bed") => "stock_ac_controller:bed",
        (1, _) => "stock_ac_controller:mcu",
        (_, "extruder") => "indx_head:nozzle",
        _ => match config.get(section, "indx_head_sensor") {
            Some("board") => "indx_head:board",
            Some("mcu") => "indx_head:mcu",
            Some("ambient") => "indx_head:ambient",
            _ => return None,
        },
    };
    Some(Pin {
        board: config.behind(kind)?,
        name,
        pull: 0,
        inverted: false,
        cycle: None,
        range: None,
        hard: false,
    })
}

/// Whether its sensor is made of others.
fn is_combined(config: &Config<'_>, section: &str) -> bool {
    config.get(section, "sensor_type") == Some("temperature_combined")
}

/// Whether what has a sensor has one that is on a board of the machine's own.
fn has_sensor(config: &Config<'_>, section: &str) -> bool {
    match config.get(section, "sensor_type") {
        Some("temperature_mcu") => {
            let of = config.get(section, "sensor_mcu").unwrap_or("mcu").trim();
            config.boards().any(|(board, _)| board == of)
        }
        Some("temperature_host") => false,
        // They count as those.
        Some("temperature_combined" | one_wire::KIND) => true,
        Some(kind) if BEHIND.contains(&kind) => behind(config, section).is_some(),
        _ if is_paired(config, section) => {
            let of = config.get(section, "i2c_mcu").unwrap_or("mcu").trim();
            config.boards().any(|(board, _)| board == of)
        }
        _ => config
            .get(section, "sensor_pin")
            .is_some_and(|pin| config.is_on_board(pin)),
    }
}

/// What a person still has to measure of X, Y, Z and the filament, by the motor's
/// section.
fn measures(section: &str) -> &'static str {
    match section {
        "stepper_x" => "turn-x",
        "stepper_y" => "turn-y",
        "stepper_z" => "turn-z",
        "extruder" => "turn-e",
        // A delta's are all the same.
        _ => "turn-a",
    }
}

/// How far the engine reckons that one turn of each motor goes, if nobody has measured
/// it.
fn unmeasured(config: &Config<'_>, kinematics: Kinematics) -> Result<[Option<f32>; 4], Wrong> {
    let sections = match kinematics {
        Kinematics::Delta(_) => TOWERS,
        _ => AXES,
    };
    let mut out = [None; 4];
    for (out, section) in out.iter_mut().zip(sections.into_iter().chain(["extruder"])) {
        if config.has(section) && config.is_unmeasured(measures(section)) {
            *out = Some(turn(steps_in_a_turn(config, section)?));
        }
    }
    // Both motors of a CoreXY or CoreXZ move the head together: that goes for both or for none.
    let one = |a: usize, b: usize| out[a].is_some() != out[b].is_some();
    let clash = match kinematics {
        Kinematics::CoreXy => one(0, 1),
        Kinematics::CoreXz => one(0, 2),
        _ => false,
    };
    if clash {
        return Err(wrong("home_secure", "unmeasured", Why::Clash));
    }
    Ok(out)
}

/// The sections that have the switches of X, Y and Z, or what stands for those.
pub fn ends_of<'a>(config: &Config<'a>) -> [&'a str; 3] {
    match config.get("printer", "kinematics") {
        Some("delta" | "rotary_delta" | "winch") => TOWERS,
        Some("deltesian") => ["stepper_left", "stepper_y", "stepper_right"],
        Some("polar") => ["stepper_arm", "", "stepper_z"],
        Some("generic_cartesian") => {
            [0, 1, 2].map(|axis| kinds::carriage_of(config, axis).unwrap_or(""))
        }
        _ => AXES,
    }
}

/// The sections of the first motors of X, Y and Z.
pub fn firsts_of<'a>(config: &Config<'a>) -> [&'a str; 3] {
    match config.get("printer", "kinematics") {
        Some("polar") => ["stepper_bed", "stepper_arm", "stepper_z"],
        Some("generic_cartesian") => match kinds::Generic::read(config) {
            Ok(generic) => [0, 1, 2].map(|i| generic.first(i)),
            Err(_) => [""; 3],
        },
        _ => ends_of(config),
    }
}

/// What the carriages of axes with several are called, in the order of [`Carriages::order`]. None if there are none.
pub fn carriages_of<'a>(config: &Config<'a>) -> ByCarriage<Option<&'a str>> {
    let mut out = [None; CARRIAGES];
    let bare = |section: &'a str| {
        section
            .split_once(' ')
            .map_or(section, |(_, name)| name.trim())
    };
    if config.get("printer", "kinematics") == Some("generic_cartesian") {
        if let Ok(generic) = kinds::Generic::read(config) {
            for (to, section) in out.iter_mut().zip(generic.order()) {
                *to = section.map(bare);
            }
        }
    } else if config.has(OTHER) {
        let axis = match config.get(OTHER, "axis") {
            Some("y" | "Y") => 1,
            _ => 0,
        };
        (out[0], out[1]) = (Some(AXES[axis]), Some(OTHER));
    }
    out
}

/// What a motor goes by if that is what `carriages` says of it, as `SET_STEPPER_CARRIAGES` has it: so much of each.
pub fn shares_of(config: &Config<'_>, carriages: &str) -> Option<ByCarriage<f32>> {
    kinds::shares(config, carriages).map(|(by, _)| by)
}

/// The sections of [`Profile::motors`], in their order, and those with the switches that they stop
/// at.
pub fn motors_of<'a>(config: &Config<'a>) -> [Option<[&'a str; 2]>; MORE_MOTORS] {
    let mut out = [None; MORE_MOTORS];
    let mut free = out.iter_mut();
    let mut add = |section: &'a str, ends: &'a str| {
        if let Some(to) = free.next() {
            *to = Some([section, ends]);
        }
    };
    let of = |section: &str| config.sections().find(|other| *other == section);
    let generic = config.get("printer", "kinematics") == Some("generic_cartesian");
    if let Some(generic) = generic.then(|| kinds::Generic::read(config).ok()).flatten() {
        generic
            .others()
            .for_each(|[section, ends]| add(section, ends));
    } else {
        for (_, section) in MORE {
            let first = section.trim_end_matches(|c: char| c.is_ascii_digit());
            let there = of(section).filter(|_| config.has(first));
            there.into_iter().for_each(|section| add(section, section));
        }
        let winch = config.get("printer", "kinematics") == Some("winch");
        let cables = kinds::CABLES.into_iter().filter(|_| winch).map_while(of);
        cables.for_each(|section| add(section, section));
        of(OTHER)
            .into_iter()
            .for_each(|section| add(section, section));
    }
    for head in HEADS.into_iter().map_while(of) {
        let own = ["step_pin", "dir_pin", "rotation_distance"];
        if own.iter().any(|key| config.get(head, key).is_some()) {
            add(head, head);
        }
    }
    for section in config.sections() {
        let kind = section.split_once(' ').map(|(kind, _)| kind);
        if kind.is_some_and(|kind| NAMED.contains(&kind)) {
            add(section, section);
        }
    }
    out
}

/// What the first motors of X, Y, Z and the extruder are called.
fn marks_of(frame: &Frame<'_>) -> [[u64; 2]; 4] {
    let [x, y, z] = frame.firsts.map(|(section, _)| section);
    [x, y, z, "extruder"].map(|section| {
        let bare = section.split_once(' ').map_or(section, |(_, name)| name);
        [section, bare.trim()].map(|name| Words::mark(name.as_bytes()))
    })
}

fn turn(steps: f32) -> f32 {
    TURN.max(steps / 2500.0)
}

const FULL: &str = "full_steps_per_rotation";

/// How many whole steps this motor has in a turn.
pub(crate) fn full_steps(config: &Config<'_>, section: &'static str) -> Result<f32, Wrong> {
    config.number_or(section, FULL, 200.0, 20.0..=1000.0)
}

/// How many steps a motor makes until what it drives has gone round once.
fn steps_in_a_turn(config: &Config<'_>, section: &'static str) -> Result<f32, Wrong> {
    steps_in_a_turn_of(config, section, section)
}

/// The same of a section that has a name that people give it.
fn steps_in_a_turn_of(
    config: &Config<'_>,
    section: &str,
    known: &'static str,
) -> Result<f32, Wrong> {
    let steps = config.number_in(section, known, FULL, 200.0, 20.0..=1000.0)?;
    if config.get(section, "microsteps").is_none() {
        return Err(wrong(known, "microsteps", Why::Missing));
    }
    let parts = config.number_in(section, known, "microsteps", 16.0, 1.0..=256.0)?;
    let mut gears = 1.0;
    for pair in config.get(section, "gear_ratio").unwrap_or("").split(',') {
        if pair.trim().is_empty() {
            continue;
        }
        let ratio = pair.split_once(':').and_then(|(a, b)| {
            let (a, b): (f32, f32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            Some(a / b).filter(|ratio| (0.01..=1000.0).contains(ratio))
        });
        gears *= ratio.ok_or(wrong(known, "gear_ratio", Why::Number))?;
    }
    Ok(steps * parts * gears)
}

/// How many steps the motor of this section makes for a millimetre. `known` is what it is called
/// if that is wrong, and what counts for what it does not say.
pub fn steps_per_mm(config: &Config<'_>, section: &str, known: &'static str) -> Result<f64, Wrong> {
    let or = |key, usual, range: core::ops::RangeInclusive<f32>| {
        let usual = config.number_or(known, key, usual, range.clone())?;
        config.number_in(section, known, key, usual, range)
    };
    if config.is_unmeasured(measures(known)) {
        let steps = steps_in_a_turn(config, known)?;
        return Ok(f64::from(steps / turn(steps)));
    }
    let turn = or("rotation_distance", 0.0, 0.01..=1000.0)?;
    let parts = or("microsteps", 16.0, 1.0..=256.0)?;
    if turn <= 0.0 {
        return Err(wrong(known, "rotation_distance", Why::Missing));
    }
    let steps = steps_in_a_turn(config, known)?;
    let known_parts = config.number(known, "microsteps", 1.0..=256.0)?;
    Ok(f64::from(steps / known_parts * parts) / f64::from(turn))
}

/// The motor that feels that it is at its end, if that is what this pin is: Klipper's
/// `tmc2209_stepper_x:virtual_endstop`.
pub fn feels_itself<'a>(config: &Config<'a>, pin: &'a str) -> Option<&'a str> {
    let (chip, pin) = pin.split_once(':')?;
    let (kind, motor) = chip.trim().split_once('_')?;
    if pin.trim() != "virtual_endstop" || !kind.starts_with("tmc") {
        return None;
    }
    let (section, _) = stall_pin(config, kind, motor)?;
    section.split_once(' ').map(|(_, motor)| motor.trim())
}

/// The section of what drives such a motor, and the setting that has its pin.
fn stall_pin<'a>(config: &Config<'a>, kind: &str, motor: &str) -> Option<(&'a str, &'static str)> {
    let section = config.sections().find(|section| {
        let is = section.split_once(' ');
        is.is_some_and(|(is, of)| is == kind && of.trim() == motor)
    })?;
    let keys = ["diag_pin", "diag0_pin", "diag1_pin"];
    let key = keys
        .into_iter()
        .find(|key| config.get(section, key).is_some())?;
    Some((section, key))
}

/// The motors that are not the first of their line, and those of a delta's towers.
const MORE: [(u8, &str); 14] = [
    (0, "stepper_x1"),
    (0, "stepper_x2"),
    (0, "stepper_x3"),
    (1, "stepper_y1"),
    (1, "stepper_y2"),
    (1, "stepper_y3"),
    (2, "stepper_z1"),
    (2, "stepper_z2"),
    (2, "stepper_z3"),
    (2, "stepper_z4"),
    (2, "stepper_z5"),
    (0, "stepper_a1"),
    (1, "stepper_b1"),
    (2, "stepper_c1"),
];

/// A spare pin by its name: `gpio56`. It is taken then.
fn take_pin(text: &str, taken: &mut u64) -> Result<u8, Why> {
    let name = text.trim_start_matches(['^', '~', '!', ' ']);
    let number = name.strip_prefix("gpio").and_then(|n| n.parse().ok());
    let number = number.filter(|n| SPARE_PINS.contains(n));
    let number: u8 = number.ok_or(Why::Unsupported)?;
    if *taken >> number & 1 != 0 {
        return Err(Why::Clash);
    }
    *taken |= 1 << number;
    Ok(number)
}

/// The pin of a button, if it is on this chip, and whether that is low while somebody presses it.
type Button = (Option<u8>, bool);

/// Those of them that share a wire.
fn ohms(config: &Config<'_>) -> Result<[Option<Ohms>; BUTTONS], Wrong> {
    const SECTION: &str = "gcode_button";
    let mut out = [None; BUTTONS];
    let is_it = |section: &&str| section.split_ascii_whitespace().next() == Some(SECTION);
    for (to, section) in out.iter_mut().zip(config.sections().filter(is_it)) {
        if config.get(section, "analog_range").is_none() {
            continue;
        }
        let no = |why| wrong(SECTION, "analog_range", why);
        let mut all = config.pieces(section, "analog_range").map(str::parse);
        let (Some(Ok(least)), Some(Ok(most)), None) = (all.next(), all.next(), all.next()) else {
            return Err(no(Why::Number));
        };
        let pin = config.get(section, "pin").unwrap_or("");
        let pin = match config.is_on_board(pin) {
            true => None,
            false => {
                let bare = pin.trim_start_matches(['^', '~', '!', ' ']);
                let number = bare.strip_prefix("gpio").and_then(|n| n.parse().ok());
                let at = SENSE_PINS.iter().position(|pin| Some(*pin) == number);
                let at = at.ok_or(wrong(SECTION, "pin", Why::Unsupported))?;
                // What says how warm something is needs it for itself.
                let mut others = config.sections();
                if others.any(|other| config.get(other, "sensor_pin") == Some(bare)) {
                    return Err(wrong(SECTION, "pin", Why::Clash));
                }
                Some(at as u8)
            }
        };
        let pullup = "analog_pullup_resistor";
        *to = Some(Ohms {
            pin,
            is: [least, most],
            pullup: config.number_in(section, SECTION, pullup, 4_700.0, 0.001..=1e9)?,
        });
    }
    Ok(out)
}

/// `[gcode_button name]`: the pins, and whether they are low while somebody presses.
fn buttons(config: &Config<'_>, taken: &mut u64) -> Result<[Option<Button>; BUTTONS], Wrong> {
    const SECTION: &str = "gcode_button";
    let mut out = [None; BUTTONS];
    const DOORS: &str = "door_sensor";
    const CUTS: &str = "power_panic";
    let all = config.sections().filter(|section| {
        section
            .split_once(' ')
            .is_some_and(|(kind, _)| kind == SECTION)
    });
    let door = config.has(DOORS).then_some((DOOR, DOORS));
    let cut = config.has(CUTS).then_some((CUT, CUTS));
    for (i, section) in all.enumerate().chain(door).chain(cut) {
        if i == DOOR && section != DOORS || i == CUT && section != CUTS {
            return Err(wrong(SECTION, "pin", Why::Unsupported));
        }
        let to = out
            .get_mut(i)
            .ok_or(wrong(SECTION, "pin", Why::Unsupported))?;
        let pin = config.get(section, "pin");
        let pin = pin.ok_or(wrong(SECTION, "pin", Why::Missing))?;
        let there = config.is_on_board(pin);
        // Several on one wire are told apart by their resistors: [`ohms`].
        let is_shared = config.get(section, "analog_range").is_some();
        if is_shared && i < DOOR {
            if there {
                let does = Does::Feels((FIRST_SWITCHES + MORE_MOTORS + i) as u8);
                config.found(does, section, "pin");
            }
            *to = Some((None, true));
            continue;
        }
        if is_shared && !(there && analog(config, section).is_some()) {
            return Err(wrong(SECTION, "analog_range", Why::Unsupported));
        }
        let number = match there {
            true => {
                let does = Does::Feels((FIRST_SWITCHES + MORE_MOTORS + i) as u8);
                config.found(does, section, "pin");
                None
            }
            false => Some(take_listening(pin, taken).map_err(|why| wrong(SECTION, "pin", why))?),
        };
        *to = Some((number, is_reversed(Some(pin))));
    }
    Ok(out)
}

/// The same of a pin that listens. Two of them only measure.
fn take_listening(text: &str, taken: &mut u64) -> Result<u8, Why> {
    let number = take_pin(text, taken)?;
    match SENSE_PINS.contains(&number) {
        true => Err(Why::Unsupported),
        false => Ok(number),
    }
}

/// The motors that people give a name, and what comes before it.
const NAMED: [&str; 2] = ["extruder_stepper", "manual_stepper"];
/// The other print heads.
const HEADS: [&str; EXTRUDERS - 1] = ["extruder1", "extruder2", "extruder3"];
const OTHER: &str = "dual_carriage";
/// What `generic_cartesian` calls what moves along an axis.
const CARRIAGE: &str = "carriage";

/// Every motor but the first four. The pins that they need are taken then.
struct Motors<'a, 'c> {
    config: &'a Config<'c>,
    steppers: &'a [StepperConfig; 4],
    taken: &'a mut u64,
    all: [Option<Motor>; MORE_MOTORS],
}

impl Motors<'_, '_> {
    /// Adds one, and says which it is.
    fn add(
        &mut self,
        section: &str,
        known: &'static str,
        line: u8,
        role: Role,
        // The section that has its switch, and one that may have the same.
        (ends, first): (&str, Option<&str>),
    ) -> Result<u8, Wrong> {
        let config = self.config;
        let turn = steps_in_a_turn_of(config, section, known)?;
        let missing = |key| wrong(known, key, Why::Missing);
        config
            .get(section, "rotation_distance")
            .ok_or(missing("rotation_distance"))?;
        let far = config.number_in(section, known, "rotation_distance", 1.0, 0.01..=1000.0)?;
        let steps = turn / far;
        if !(0.5..=FINEST).contains(&steps) {
            return Err(wrong(known, "rotation_distance", Why::Number));
        }
        let mut pin = |key: &'static str| {
            let text = config.get(section, key).ok_or(missing(key))?;
            take_pin(text, self.taken).map_err(|why| wrong(known, key, why))
        };
        let there = |section: &str, key| {
            let pin = config.get(section, key);
            pin.is_some_and(|pin| config.is_on_board(pin))
        };
        // On a board of the machine's own they are for `hs-boards` to read.
        let pins = match there(section, "step_pin") {
            true => None,
            false => Some([pin("step_pin")?, pin("dir_pin")?]),
        };
        let free = self.all.iter().position(Option::is_none);
        let free = free.ok_or(wrong(known, "step_pin", Why::Unsupported))?;
        let own = config.get(ends, "endstop_pin");
        let own = own.filter(|pin| !pin.contains("virtual_endstop"));
        let shared = first.and_then(|first| config.get(first, "endstop_pin"));
        let switch = match own.filter(|own| Some(*own) != shared) {
            None => None,
            Some(_) if there(ends, "endstop_pin") => {
                let does = Does::Feels((FIRST_SWITCHES + free) as u8);
                config.found(does, ends, "endstop_pin");
                Some((None, is_reversed(own)))
            }
            Some(own) => {
                let pin = take_listening(own, self.taken);
                let pin = pin.map_err(|why| wrong(known, "endstop_pin", why))?;
                Some((Some(pin), is_reversed(Some(own))))
            }
        };
        let turned = is_reversed(config.get(section, "dir_pin"));
        let bare = section.split_once(' ').map_or(section, |(_, name)| name);
        self.all[free] = Some(Motor {
            marks: [section, bare.trim()].map(|name| Words::mark(name.as_bytes())),
            role,
            line,
            // A line of its own has nobody's direction.
            turned: turned
                != self
                    .steppers
                    .get(usize::from(line))
                    .is_some_and(|m| m.reversed),
            steps,
            turn,
            pins,
            switch,
        });
        Ok((free + self.steppers.len()) as u8)
    }

    /// Those that go together with the first of their line.
    fn add_joining(&mut self, firsts: [&str; 3]) -> Result<(), Wrong> {
        let config = self.config;
        for (line, section) in MORE {
            let first = firsts[usize::from(line)];
            // Klipper counts on from one until there is none.
            let (of, number) = section.split_at(section.len() - 1);
            let is_next = |other: &str| {
                let before = other.strip_prefix(of).and_then(|n| n.parse::<u8>().ok());
                before.map(|n| n + 1) == number.parse().ok()
            };
            let before = number == "1" || MORE.iter().any(|(_, o)| is_next(o) && config.has(o));
            if first != of || !config.has(section) || !before {
                continue;
            }
            let main = &self.steppers[usize::from(line)];
            // They go by the same pulses.
            if !config.is_unmeasured(measures(first)) {
                let is = stepper(config, section, line)?.steps_per_mm;
                if fabsf(is / main.steps_per_mm - 1.0) > 1e-5 {
                    return Err(wrong(section, "rotation_distance", Why::Clash));
                }
            }
            self.add(section, section, line, Role::Joins, (section, Some(first)))?;
        }
        Ok(())
    }

    /// Those of the cables beyond the first three.
    fn add_cables(&mut self) -> Result<(), Wrong> {
        for (i, section) in kinds::CABLES.into_iter().enumerate() {
            if !self.config.has(section) {
                break;
            }
            self.add(section, section, 4 + i as u8, Role::Joins, (section, None))?;
        }
        Ok(())
    }

    /// Those with a name.
    /// Those that people give a name. One that nothing else takes along gets a line of its own as
    /// long as there are any, and has to share that of the filament otherwise.
    fn add_named(&mut self, more: &mut [Option<Line>; LINES]) -> Result<(), Wrong> {
        let config = self.config;
        for section in config.sections() {
            let Some((kind, _)) = section.split_once(' ') else {
                continue;
            };
            let Some(known) = NAMED.into_iter().find(|known| *known == kind) else {
                continue;
            };
            let or = |key, usual, range| config.number_in(section, known, key, usual, range);
            let role = match known == NAMED[0] {
                true => Role::Helps(match config.get(section, "extruder") {
                    None => None,
                    Some("extruder") => Some(0),
                    Some(name) => {
                        let at = HEADS.iter().position(|head| *head == name);
                        let at = at.filter(|_| config.has(name));
                        Some(at.ok_or(wrong(known, "extruder", Why::Unsupported))? as u8 + 1)
                    }
                }),
                false => Role::Manual(
                    [
                        or("velocity", 5.0, 0.001..=FASTEST)?,
                        or("accel", 0.0, 0.0..=1e9)?,
                    ],
                    [
                        or("position_min", f32::MIN, f32::MIN..=f32::MAX)?,
                        or("position_max", f32::MAX, f32::MIN..=f32::MAX)?,
                    ],
                ),
            };
            let own = matches!(role, Role::Manual(..))
                .then(|| more.iter().position(Option::is_none))
                .flatten();
            let line = own.map_or(3, |own| (self.steppers.len() + own) as u8);
            self.add(section, known, line, role, (section, None))?;
            if let Some(own) = own
                && let Some(added) = self.all.iter().flatten().last()
            {
                more[own] = Some(Line {
                    stepper: motor(line, added.steps, false),
                    goes: Goes::Alone,
                });
            }
        }
        Ok(())
    }
}

/// An axis with a second carriage, if there is one.
#[inline(never)]
fn carriages(
    motors: &mut Motors<'_, '_>,
    kinematics: Kinematics,
) -> Result<Option<Carriages>, Wrong> {
    let config = motors.config;
    if !config.has(OTHER) {
        return Ok(None);
    }
    let axis = match config.get(OTHER, "axis") {
        Some("x" | "X") => 0,
        Some("y" | "Y") => 1,
        Some(_) => return Err(wrong(OTHER, "axis", Why::Unsupported)),
        None => return Err(wrong(OTHER, "axis", Why::Missing)),
    };
    // With Klipper those are the only ones that can have them.
    let line = match kinematics {
        Kinematics::Cartesian => axis,
        Kinematics::Mix(_) if axis == 0 => 4,
        _ => return Err(wrong("printer", "kinematics", Why::Unsupported)),
    };
    let motor = motors.add(OTHER, OTHER, line as u8, Role::Carriage, (OTHER, None))?;
    let main = motors.steppers[axis].steps_per_mm;
    let same = line == 4
        || motors.all[usize::from(motor) - 4].is_some_and(|m| fabsf(m.steps / main - 1.0) < 1e-5);
    if !same {
        return Err(wrong(OTHER, "rotation_distance", Why::Clash));
    }
    let mut out = Carriages {
        all: [None; CARRIAGES],
        order: [None; CARRIAGES],
    };
    out.all[axis] = Some(carriage(config, (AXES[axis], AXES[axis]), axis, None)?);
    out.all[3] = Some(carriage(config, (OTHER, OTHER), axis, Some(motor))?);
    (out.order[0], out.order[1]) = (Some(axis as u8), Some(3));
    go_beside(config, (OTHER, OTHER), &mut out, [axis, 3])?;
    Ok(Some(out))
}

/// One of several carriages of an axis, with this motor's switch if that is not the axis's own: its section, and what
/// that is called if it is wrong.
fn carriage(
    config: &Config<'_>,
    (section, known): (&str, &'static str),
    axis: usize,
    motor: Option<u8>,
) -> Result<Carriage, Wrong> {
    let (low, high) = reach_of(config, section, known)?;
    let (home, _) = switch_of(config, section, known, [low, high], false)?;
    if home.by_hand {
        return Err(wrong(known, "endstop_pin", Why::NoSwitch));
    }
    // As Klipper has it: without `stepper_`, or the name behind the kind.
    let bare = section
        .split_once(' ')
        .map_or(section, |(_, name)| name.trim());
    Ok(Carriage {
        mark: Words::mark(bare.strip_prefix("stepper_").unwrap_or(bare).as_bytes()),
        axis: axis as u8,
        motor,
        reach: [low, high],
        home,
        beside: None,
    })
}

/// The second of these two, whose section this is, may run into the first.
fn go_beside(
    config: &Config<'_>,
    (section, known): (&str, &'static str),
    all: &mut Carriages,
    [first, second]: [usize; 2],
) -> Result<(), Wrong> {
    let reach = |at: usize| all.all[at].map_or([0.0; 2], |one| one.reach);
    let [low, high] = [0, 1].map(|end| fabsf(reach(first)[end] - reach(second)[end]));
    let apart = config.number_in(section, known, "safe_distance", low.min(high), 0.0..=FAR)?;
    for (at, other) in [(first, second), (second, first)] {
        if let Some(one) = &mut all.all[at] {
            one.beside = Some((other as u8, apart));
        }
    }
    Ok(())
}

/// How filament is pushed into each nozzle but the first, of which this is.
#[inline(never)]
fn feeders(
    config: &Config<'_>,
    motors: &mut Motors<'_, '_>,
    first: Feeder,
    [max_speed, accel]: [f32; 2],
) -> Result<[Option<Feeder>; EXTRUDERS], Wrong> {
    let mut out = [None; EXTRUDERS];
    out[0] = Some(first);
    for (i, e) in HEADS.into_iter().enumerate() {
        if !config.has(e) {
            break;
        }
        let motor = match ["step_pin", "dir_pin", "rotation_distance"]
            .iter()
            .any(|key| config.get(e, key).is_some())
        {
            true => Some(motors.add(e, e, 3, Role::Extruder(i as u8 + 1), (e, None))?),
            false => None,
        };
        let steps = motor
            .and_then(|m| motors.all[usize::from(m) - 4])
            .map(|m| m.steps);
        let steps = steps.unwrap_or(motors.steppers[3].steps_per_mm);
        out[i + 1] = Some(Feeder {
            heater: sensor_of(config, e, e)? as u8,
            motor,
            ..feeder(config, e, steps, [max_speed, accel])?
        });
    }
    Ok(out)
}

/// How a BLTouch is treated.
fn pin_how(config: &Config<'_>) -> Result<PinHow, Wrong> {
    let section = "bltouch";
    let usual = PinHow::USUAL;
    let is = |key, usual| match config.get(section, key) {
        None => usual,
        Some(_) => config.is_yes(section, key),
    };
    Ok(PinHow {
        stows: is("stow_on_each_sample", usual.stows),
        touches: is("probe_with_touch_mode", usual.touches),
        volts: match config.get(section, "set_output_mode") {
            None => None,
            Some("5V") => Some(true),
            Some("OD") => Some(false),
            Some(_) => return Err(wrong(section, "set_output_mode", Why::Unsupported)),
        },
        says_in: is("pin_up_reports_not_triggered", usual.says_in),
        says_touch: is("pin_up_touch_mode_reports_triggered", usual.says_touch),
        takes: (1000.0 * config.number_or(section, "pin_move_time", 0.68, 0.001..=60.0)?) as u32,
    })
}

/// How much filament a job may push: [`More::pushes`](crate::More). Klipper has a limit without being told,
/// which stops many a print that begins with a long line at the edge of the bed. Here there is
/// one if somebody wants it.
fn pushes(config: &Config<'_>) -> Result<[f32; 3], Wrong> {
    let e = "extruder";
    let mut out = [f32::MAX; 3];
    if config.get(e, "max_extrude_cross_section").is_some() {
        let filament = config.number_or(e, "filament_diameter", 1.75, 1.0..=5.0)?;
        let area = config.number(e, "max_extrude_cross_section", 0.001..=1000.0)?;
        out[0] = area / (core::f32::consts::PI * 0.25 * filament * filament);
        out[1] = out[0] * config.number_or(e, "nozzle_diameter", 0.4, 0.05..=3.0)?;
    }
    if config.get(e, "max_extrude_only_distance").is_some() {
        out[2] = config.number(e, "max_extrude_only_distance", 0.0..=1e6)?;
    }
    Ok(out)
}

/// What an extruder does unless it is told otherwise.
fn feeder(
    config: &Config<'_>,
    e: &'static str,
    steps_per_mm: f32,
    [max_speed, accel]: [f32; 2],
) -> Result<Feeder, Wrong> {
    // What Klipper has an extruder do by itself unless it is told: as much as when the
    // head goes as fast as it can and lays down a line four nozzles wide and high.
    let nozzle = config.number(e, "nozzle_diameter", 0.05..=3.0)?;
    let filament = config.number_or(e, "filament_diameter", 1.75, 1.0..=5.0)?;
    let alone = 4.0 * nozzle * nozzle / (core::f32::consts::PI * 0.25 * filament * filament);
    let speed = config.number_or(
        e,
        "max_extrude_only_velocity",
        max_speed * alone,
        0.1..=100_000.0,
    )?;
    let accel = config.number_or(e, "max_extrude_only_accel", accel * alone, 0.1..=1e9)?;
    let smooth = config.number_or(e, "pressure_advance_smooth_time", 0.04, 0.0..=0.2)?;
    Ok(Feeder {
        heater: NOZZLE as u8,
        motor: Some(3),
        press: [
            config.number_or(e, "pressure_advance", 0.0, 0.0..=2.0)?,
            smooth.min(0.05),
        ],
        speed: speed.min(FASTEST).min(MOST_STEPS / steps_per_mm),
        accel: accel.min(HARDEST),
        feed: FASTEST.min(MOST_FEED / steps_per_mm),
        jump: config.number_or(e, "instantaneous_corner_velocity", 1.0, 0.0..=100.0)?,
        coldest: config.number_or(e, "min_extrude_temp", 170.0, 0.0..=500.0)?,
    })
}

/// How a gantry is put straight, with so many motors that lift it.
#[inline(never)]
fn gantry(
    config: &Config<'_>,
    motors: usize,
) -> Result<Option<(Gantry, crate::profile::Places)>, Wrong> {
    let (tilt, quad) = ("z_tilt", "quad_gantry_level");
    let section = match (config.has(tilt), config.has(quad)) {
        (false, false) => return Ok(None),
        (true, false) => tilt,
        (false, true) => quad,
        (true, true) => return Err(wrong(quad, "points", Why::Clash)),
    };
    let key = match section == tilt {
        true => "z_positions",
        false => "gantry_corners",
    };
    let at: [Option<[f32; 2]>; LIFTS] = places(config, section, key)?;
    let points: [Option<[f32; 2]>; TILTS] = places(config, section, "points")?;
    let count = |all: &[Option<[f32; 2]>]| all.iter().flatten().count();
    let fits = match section == tilt {
        true => motors >= 2 && count(&at) == motors,
        false => motors == 4 && count(&at) >= 2,
    };
    if !fits {
        return Err(wrong(section, key, Why::Clash));
    }
    let enough = match section == tilt {
        true => count(&points) >= 2,
        false => count(&points) == 4,
    };
    if !enough {
        return Err(wrong(section, "points", Why::Missing));
    }
    let gantry = Gantry {
        at,
        twists: match section == tilt {
            true => None,
            false => Some(config.number_or(section, "max_adjust", 4.0, 0.001..=100.0)?),
        },
        across: [
            config.number_or(section, "horizontal_move_z", 5.0, 0.0..=100.0)?,
            config.number_or(section, "speed", 50.0, 0.01..=10_000.0)?,
        ],
        retries: config.number_or(section, "retries", 0.0, 0.0..=30.0)? as u8,
        tolerance: config.number_or(section, "retry_tolerance", 0.0, 0.0..=1.0)?,
    };
    Ok(Some((gantry, points)))
}

fn stepper(config: &Config<'_>, section: &'static str, axis: u8) -> Result<StepperConfig, Wrong> {
    let steps_per_mm = if config.is_unmeasured(measures(section)) {
        let steps = steps_in_a_turn(config, section)?;
        steps / turn(steps)
    } else if config.get(section, "step_distance").is_some() {
        // Klipper's name for it before 2021.
        1.0 / config.number(section, "step_distance", 1e-5..=1.0)?
    } else {
        let turn = config.number(section, "rotation_distance", 0.01..=1000.0)?;
        steps_in_a_turn(config, section)? / turn
    };
    if !(0.5..=FINEST).contains(&steps_per_mm) {
        return Err(wrong(section, "rotation_distance", Why::Number));
    }
    Ok(motor(
        axis,
        steps_per_mm,
        is_reversed(config.get(section, "dir_pin")),
    ))
}

const SWITCH: &str = "filament_switch_sensor";
const WHEEL: &str = "filament_motion_sensor";
/// Klipper's sections for what measures how thick filament is. The second only does that.
const GAUGES: [&str; 2] = [
    "hall_filament_width_sensor",
    "tsl1401cl_filament_width_sensor",
];

/// The sections of all that feels filament, the one that comes first in the order in which they are
/// numbered: `SET_FILAMENT_SENSOR` and [`Status::feels`](crate::Status).
pub fn feelers<'a>(config: &Config<'a>) -> impl Iterator<Item = &'a str> + use<'a> {
    let is = |name: &&str| {
        let kind = name.split_ascii_whitespace().next();
        kind == Some(SWITCH) || kind == Some(WHEEL)
    };
    let gauge = config.sections().filter(|name| *name == GAUGES[0]);
    config.sections().filter(is).chain(gauge)
}

/// Whether a print comes to a pause if this says that there is no filament.
fn pauses(config: &Config<'_>, section: &str) -> bool {
    config.get(section, "pause_on_runout").is_none() || config.is_yes(section, "pause_on_runout")
}

/// What says whether there is filament, and whether that connects its pin to ground while
/// there is. Klipper lets people give these any name.
fn filament(config: &Config<'_>) -> Result<(FilamentSensor, bool), Wrong> {
    let hall = config
        .sections()
        .find(|name| name.split_ascii_whitespace().next() == Some(HALL));
    match feelers(config).next() {
        Some(name) => feeler(config, name),
        None if hall.is_some_and(|name| config.hall(name).is_some()) => {
            Ok((FilamentSensor::Switch, false))
        }
        None => Ok((FilamentSensor::None, false)),
    }
}

/// The same of one of them.
fn feeler(config: &Config<'_>, name: &str) -> Result<(FilamentSensor, bool), Wrong> {
    let section = match name.split_ascii_whitespace().next() {
        Some(SWITCH) => SWITCH,
        Some(WHEEL) => WHEEL,
        _ => return Ok((FilamentSensor::Thickness, false)),
    };
    let Some(pin) = config.get(name, "switch_pin") else {
        return Err(wrong(section, "switch_pin", Why::Missing));
    };
    if section == SWITCH {
        return Ok((FilamentSensor::Switch, is_reversed(Some(pin))));
    }
    let every = match config.get(name, "detection_length") {
        None => 7.0,
        Some(every) => match every.trim().parse::<f32>() {
            Ok(every) if (0.5..=200.0).contains(&every) => every,
            _ => return Err(wrong(WHEEL, "detection_length", Why::Number)),
        },
    };
    Ok((FilamentSensor::Wheel(every), false))
}

/// Those that come after the first.
fn more_feelers(config: &Config<'_>, taken: &mut u64) -> Result<[Option<Feeler>; FEELERS], Wrong> {
    let mut out = [None; FEELERS];
    for (i, section) in feelers(config).skip(1).enumerate() {
        let to = out
            .get_mut(i)
            .ok_or(wrong(SWITCH, "switch_pin", Why::Unsupported))?;
        let (kind, closes) = feeler(config, section)?;
        let number = match config.get(section, "switch_pin") {
            Some(pin) if config.is_on_board(pin) => {
                let at = FIRST_SWITCHES + MORE_MOTORS + BUTTONS + i;
                config.found(Does::Feels(at as u8), section, "switch_pin");
                None
            }
            Some(pin) => {
                let number = take_listening(pin, taken);
                Some(number.map_err(|why| wrong(SWITCH, "switch_pin", why))?)
            }
            None => None,
        };
        *to = Some(Feeler {
            kind,
            pin: (number, closes),
            pauses: pauses(config, section),
        });
    }
    Ok(out)
}

/// What measures how thick filament is.
fn gauge(config: &Config<'_>) -> Result<Option<Gauge>, Wrong> {
    let Some(kind) = GAUGES.into_iter().find(|name| config.has(name)) else {
        return Ok(None);
    };
    let or = |key, usual, range| config.number_in(kind, kind, key, usual, range);
    let needs = |key: &'static str| match config.get(kind, key) {
        Some(_) => or(key, 0.0, 0.0..=1e6),
        None => Err(wrong(kind, key, Why::Missing)),
    };
    let is_hall = kind == GAUGES[0];
    let keys: &[&'static str] = if is_hall { &["adc1", "adc2"] } else { &["pin"] };
    let mut pins = [None; 2];
    for (i, key) in keys.iter().enumerate() {
        let pin = config
            .get(kind, key)
            .ok_or(wrong(kind, key, Why::Missing))?;
        if config.is_on_board(pin) {
            config.found(Does::Gauges(i as u8), kind, key);
            continue;
        }
        let bare = pin.trim_start_matches(['^', '~', '!', ' ']);
        let number = bare.strip_prefix("gpio").and_then(|n| n.parse().ok());
        let at = SENSE_PINS.iter().position(|pin| Some(*pin) == number);
        pins[i] = Some(at.ok_or(wrong(kind, key, Why::Unsupported))? as u8);
        // What says how warm something is needs it for itself.
        let mut others = config.sections();
        if others.any(|other| config.get(other, "sensor_pin") == Some(bare)) {
            return Err(wrong(kind, key, Why::Clash));
        }
    }
    let usual = needs("default_nominal_filament_diameter")?;
    let most = match config.get(kind, "max_difference") {
        None if is_hall => 0.2,
        _ => needs("max_difference")?,
    };
    if usual <= 1.0 || most >= usual {
        return Err(wrong(kind, "max_difference", Why::Clash));
    }
    let is = |key, usual| match config.get(kind, key) {
        None => usual,
        Some(_) => config.is_yes(kind, key),
    };
    let (usual, most) = (round(usual), round(most));
    let known = [
        ("Raw_dia1", 9500.0, "Cal_dia1", 1.5),
        ("Raw_dia2", 10_500.0, "Cal_dia2", 2.0),
    ];
    let mut both = [(0.0, 0.0); 2];
    for (to, (raw, was, thick, mm)) in both.iter_mut().zip(known) {
        *to = (
            round(or(raw, was, -1e6..=1e6)?),
            round(or(thick, mm, 0.0..=10.0)?),
        );
    }
    if both[0].0 == both[1].0 {
        return Err(wrong(kind, "Raw_dia1", Why::Clash));
    }
    Ok(Some(Gauge {
        pins,
        known: is_hall.then_some(both),
        usual,
        delay: needs("measurement_delay")?,
        most,
        range: match is_hall {
            true => [
                round(or("min_diameter", 1.0, 0.0..=10.0)?),
                match config.get(kind, "max_diameter") {
                    None => usual + most,
                    Some(_) => round(needs("max_diameter")?),
                },
            ],
            false => [0.5, f64::MAX],
        },
        every: or("measurement_interval", 10.0, 0.0..=1000.0)?,
        is_on: !is_hall || is("enable", false),
        pushes: is("enable_flow_compensation", true),
        tells: is("logging", false),
        now_while_waiting: is("use_current_dia_while_delay", false),
    }))
}

/// What somebody has written with a few digits behind the point, as exactly as he meant it.
fn round(is: f32) -> f64 {
    libm::rint(f64::from(is) * 1e5) / 1e5
}

/// How an axis finds its place, and whether its switch closes when pressed.
fn switch(
    config: &Config<'_>,
    axis: &'static str,
    min: f32,
    max: f32,
) -> Result<(HomeConfig, bool), Wrong> {
    switch_of(config, axis, axis, [min, max], axis == "stepper_z")
}

/// The same of a section that has a name that people give it, `known` if it is wrong. `is_z` if it is
/// Z's.
fn switch_of(
    config: &Config<'_>,
    section: &str,
    axis: &'static str,
    [min, max]: [f32; 2],
    is_z: bool,
) -> Result<(HomeConfig, bool), Wrong> {
    let or = |key, usual, range| config.number_in(section, axis, key, usual, range);
    let pin = switch_pin(config, section, is_z);
    let by_hand = is_none(pin);
    // How high a nozzle is a hand cannot say well enough, before every first layer.
    let vague = by_hand && is_z && tools(config).has(Kind::Printer);
    let stalls = pin.and_then(|pin| {
        let (kind, motor) = pin.split_once(':')?.0.trim().split_once('_')?;
        feels_itself(config, pin)?;
        let (section, key) = stall_pin(config, kind, motor)?;
        config
            .get(section, key)
            .filter(|pin| config.is_on_board(pin))
    });
    let is_none = stalls.is_none() && pin.is_some_and(|pin| pin.contains("virtual_endstop"));
    if is_none || vague {
        return Err(wrong(axis, "endstop_pin", Why::NoSwitch));
    }
    let pin = stalls.or(pin);
    let end = config.get(section, "homing_positive_dir");
    let what = if axis == "stepper_x" {
        "end-x"
    } else {
        "end-y"
    };
    let at = if !is_z && config.is_unmeasured(what) {
        // Which end it is at has to be known all the same. As if it were right at the
        // edge of the bed, until somebody has measured.
        match end {
            Some(yes) if yes.eq_ignore_ascii_case("true") => max,
            Some(_) => min,
            None => return Err(wrong(axis, "homing_positive_dir", Why::Missing)),
        }
    } else {
        if config.get(section, "position_endstop").is_none() {
            return Err(wrong(axis, "position_endstop", Why::Missing));
        }
        or("position_endstop", 0.0, -FAR..=FAR)?
    };
    if !(min..=max).contains(&at) {
        return Err(wrong(axis, "position_endstop", Why::Clash));
    }
    let quarter = (max - min) / 4.0;
    let at_max = match end {
        Some(yes) => yes.eq_ignore_ascii_case("true"),
        None if at <= min + quarter => false,
        None if at >= max - quarter => true,
        None => return Err(wrong(axis, "position_endstop", Why::Clash)),
    };
    let fast = or("homing_speed", 5.0, 0.1..=500.0)?;
    let home = HomeConfig {
        by_hand,
        stalls: stalls.is_some(),
        at_max,
        at,
        fast,
        slow: or("second_homing_speed", fast / 2.0, 0.05..=500.0)?,
        back_off: or("homing_retract_dist", 5.0, 0.0..=50.0)?,
        back_speed: or("homing_retract_speed", fast, 0.1..=500.0)?,
    };
    Ok((home, is_reversed(pin)))
}

/// The pin of an axis's switch. X and Y may have the probe for one, `probe:y_virtual_endstop`,
/// if that is on the print head's board: it is the nozzle then, which feels being pushed.
fn switch_pin<'a>(config: &Config<'a>, axis: &str, is_z: bool) -> Option<&'a str> {
    let pin = config.get(axis, "endstop_pin");
    if is_z || !pin?.starts_with("probe:") {
        return pin;
    }
    let probe = ["probe", "smart_effector"].iter().find_map(|section| {
        let pin = config.get(section, "pin")?;
        // Over a belt it is wired as any switch of Y's would be.
        let is_belt = config.get("home_secure", "belt_clear").is_some();
        (is_belt || config.is_on_board(pin)).then_some(pin)
    });
    probe.or(pin)
}

fn home_z_over(
    config: &Config<'_>,
    min: [f32; 3],
    max: [f32; 3],
) -> Result<Option<[f32; 2]>, Wrong> {
    let (section, key) = ("safe_z_home", "home_xy_position");
    let Some(place) = config.get(section, key) else {
        return Ok(None);
    };
    let place = place.split_once(',').and_then(|(x, y)| {
        let at: [f32; 2] = [x.trim().parse().ok()?, y.trim().parse().ok()?];
        (0..2)
            .all(|i| (min[i]..=max[i]).contains(&at[i]))
            .then_some(at)
    });
    place.map(Some).ok_or(wrong(section, key, Why::Number))
}

fn shaping(
    config: &Config<'_>,
    [hertz, kind, damping]: [&'static str; 3],
) -> Result<Shaping, Wrong> {
    let section = "input_shaper";
    let name = config
        .get(section, kind)
        .or_else(|| config.get(section, "shaper_type"));
    let known = Shaping::NONE.as_said(name.unwrap_or(Shaping::NONE.name));
    let shaping = Shaping {
        hertz: config.number_or(section, hertz, 0.0, 0.0..=200.0)?,
        damping: config.number_or(section, damping, Shaping::NONE.damping, 0.0..=0.5)?,
        ..known.ok_or(wrong(section, kind, Why::Unsupported))?
    };
    match shaping.shaper() {
        Some(_) => Ok(shaping),
        None => Err(wrong(section, hertz, Why::Number)),
    }
}

/// What `G10` and `G11` do.
fn retraction(config: &Config<'_>) -> Result<Option<Retraction>, Wrong> {
    let section = "firmware_retraction";
    if !config.has(section) {
        return Ok(None);
    }
    Ok(Some(Retraction {
        length: config.number_or(section, "retract_length", 0.0, 0.0..=100.0)?,
        speed: config.number_or(section, "retract_speed", 20.0, 1.0..=1000.0)?,
        extra: config.number_or(section, "unretract_extra_length", 0.0, 0.0..=100.0)?,
        back_speed: config.number_or(section, "unretract_speed", 10.0, 1.0..=1000.0)?,
    }))
}

fn heater(
    config: &Config<'_>,
    section: &str,
    known: &'static str,
) -> Result<(Option<HeaterConfig>, Thermistor), Wrong> {
    let or = |key, usual, range| config.number_in(section, known, key, usual, range);
    let needs = |key, range| match config.get(section, key) {
        None => Err(wrong(known, key, Why::Missing)),
        Some(_) => or(key, 0.0, range),
    };
    let max_temp = needs("max_temp", 30.0..=500.0)?;
    let min_temp = or("min_temp", 0.0, -273.15..=50.0)?;
    let verify = verify(config, section)?;
    // What hangs behind a board of the machine's own is only told how hot to be.
    let pin = config.get(section, "heater_pin").unwrap_or("");
    let is_told = matches!(
        (section, pin),
        ("heater_bed", "stock_ac_controller:bed") | ("extruder", "indx_head:heater")
    );
    let ([kp, ki, kd], max_delta) = match config.get(section, "control") {
        None if is_told => ([0.0; 3], None),
        Some("pid") => {
            let kp = needs("pid_kp", 0.0..=10_000.0)?;
            let ki = needs("pid_ki", 0.0..=10_000.0)?;
            let kd = needs("pid_kd", 0.0..=100_000.0)?;
            ([kp, ki, kd], None)
        }
        Some("watermark") => ([0.0; 3], Some(or("max_delta", 2.0, 0.1..=20.0)?)),
        Some(_) => return Err(wrong(known, "control", Why::Unsupported)),
        None => return Err(wrong(known, "control", Why::Missing)),
    };
    let heater = HeaterConfig {
        min_temp,
        max_temp,
        max_power: or("max_power", 1.0, 0.01..=1.0)?,
        pid_kp: kp,
        pid_ki: ki,
        pid_kd: kd,
        max_delta,
        is_told,
        every: match config.get(section, "sensor_type") {
            Some(one_wire::KIND) => or("ds18_report_time", 3.0, 1.0..=600.0)?,
            _ => 0.0,
        },
        smooth_time: or("smooth_time", SMOOTH_TIME, 0.01..=60.0)?,
        verify,
    };
    Ok((Some(heater), sensor(config, section, known)?))
}

/// Those that say how warm it is over one wire: `sensor_type: DS18B20`. With Klipper they are on the computer beside the
/// printer's board. Here they are on this chip, so that they need a `sensor_pin`, which several of them may have.
#[inline(never)]
fn one_wires(config: &Config<'_>, taken: &mut u64) -> Result<[Option<OneWire>; WIRED], Wrong> {
    let mut out: [Option<OneWire>; WIRED] = [None; WIRED];
    let heads = config.has("extruder").then_some(("extruder", NOZZLE));
    let bed = config.has("heater_bed").then_some(("heater_bed", BED));
    let others = extra_sections(config.0).filter_map(|section| {
        let kind = is_extra(section)?.0;
        let known = KNOWN.into_iter().find(|name| *name == kind)?;
        Some((section, known, None))
    });
    let first = heads.into_iter().chain(bed);
    let all = first.map(|(section, at)| (section, section, Some(at)));
    let is_it = |(section, ..): &(&str, &'static str, _)| {
        config.get(section, "sensor_type") == Some(one_wire::KIND)
    };
    for (section, known, at) in all.chain(others).filter(is_it) {
        let no = |key, why| wrong(known, key, why);
        let at = match at {
            Some(at) => at,
            None => sensor_of(config, section, known)?,
        };
        let number = match config.get(section, "serial_no") {
            None => return Err(no("serial_no", Why::Missing)),
            Some("any") => None,
            Some(text) => Some(OneWire::number(text).ok_or(no("serial_no", Why::Number))?),
        };
        let name = config.get(section, "sensor_pin");
        let name = name.ok_or(no("sensor_pin", Why::Missing))?;
        let pin = name.trim().trim_start_matches(['^', '~']);
        let pin = pin.strip_prefix("gpio").and_then(|n| n.parse::<u8>().ok());
        let is_other = |other: &&OneWire| Some(other.pin) == pin;
        let pin = match out.iter().flatten().find(is_other) {
            // Whoever has no number is alone.
            Some(other) if other.number.is_none() || number.is_none() => {
                return Err(no("serial_no", Why::Clash));
            }
            Some(other) if other.number == number => return Err(no("serial_no", Why::Clash)),
            Some(other) => other.pin,
            None => take_listening(name, taken).map_err(|why| no("sensor_pin", why))?,
        };
        let one = OneWire {
            at: at as u8,
            pin,
            number,
            every: config.number_in(section, known, "ds18_report_time", 3.0, 1.0..=600.0)?,
        };
        let to = out.iter_mut().find(|to| to.is_none());
        *to.ok_or(no("sensor_pin", Why::Unsupported))? = Some(one);
    }
    Ok(out)
}

/// What reads how warm something is that has a pin of its own for that: `sensor_pin`.
pub fn thermistor_of(config: &Config<'_>, section: &str) -> Option<Thermistor> {
    sensor(config, section, "extruder").ok()
}

/// The hotends that a printer may have one of: `[hotends]`, with a name for each, and what its sensor is called. Behind that,
/// for `CHOOSE_HOTEND`, comes how hot it may be, °C.
fn hotends<'a>(config: &Config<'a>) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
    let mut inside = false;
    let mut lines = config.0.lines();
    core::iter::from_fn(move || {
        lines.by_ref().find_map(|line| {
            if let Some(name) = heading(line) {
                inside = name == "hotends";
                return None;
            }
            let (name, is) = line.split_once([':', '=']).filter(|_| inside)?;
            let (sensor, _) = uncommented(is).rsplit_once(',')?;
            Some((name.trim(), sensor.trim()))
        })
    })
}

/// Which other one of `[hotends]` it is if a cold printer's nozzle is said to be so hot, °C, which it cannot be: the one whose
/// sensor makes sense of that. A sensor that is broken or not plugged in makes sense to none.
pub fn other_hotend<'a>(config: &Config<'a>, says: f32) -> Option<&'a str> {
    let is = config.get("extruder", "sensor_type")?;
    let pull_up = config.number_in(
        "extruder",
        "extruder",
        "pullup_resistor",
        4700.0,
        100.0..=100_000.0,
    );
    let pull_up = f64::from(pull_up.ok()?);
    let share = thermistor(config, "extruder", is, pull_up)?.share_at(says);
    let mut others = hotends(config).filter(|(_, sensor)| *sensor != is);
    let fits = |(_, sensor): &(&str, &str)| {
        let sensor = thermistor(config, "extruder", sensor, pull_up);
        // Prusa's: src/common/tool/printer/tools_xbuddy.cpp, `ntc_table_coldest_c` and `ntc_table_hottest_c`.
        sensor.is_some_and(|sensor| (-30.0..=320.0).contains(&sensor.read(share)))
    };
    Some(others.find(fits)?.0)
}

/// The thermistor of a section.
fn sensor(config: &Config<'_>, section: &str, known: &'static str) -> Result<Thermistor, Wrong> {
    let or = |key, usual, range| config.number_in(section, known, key, usual, range);
    let pull_up = or("pullup_resistor", 4700.0, 100.0..=100_000.0)?;
    let inline = or("inline_resistor", 0.0, 0.0..=10_000.0)?;
    let name =
        config
            .get(section, "sensor_type")
            .ok_or(wrong(known, "sensor_type", Why::Missing))?;
    if name == one_wire::KIND
        || is_paired(config, section)
        || is_combined(config, section)
        || BEHIND.contains(&name)
    {
        // What it says needs nothing made of it.
        return match has_sensor(config, section) {
            true => Ok(Thermistor::epcos()),
            false => Err(wrong(known, "sensor_type", Why::Unsupported)),
        };
    }
    let ohms = |key, usual| or(key, usual, 1.0..=1e6);
    let ohms = [
        ohms("rtd_nominal_r", 100.0)?,
        ohms("rtd_reference_r", 430.0)?,
    ];
    if let Some(chip) = Thermistor::chip(name, ohms[0], ohms[1]) {
        // This chip has no wires for one.
        let on = config.get(section, "sensor_pin");
        return match on.is_some_and(|pin| config.is_on_board(pin)) {
            true => Ok(chip),
            false => Err(wrong(known, "sensor_type", Why::Unsupported)),
        };
    }
    let sensor = thermistor(config, section, name, f64::from(pull_up)).ok_or(wrong(
        known,
        "sensor_type",
        Why::Unsupported,
    ))?;
    Ok(sensor.behind(f64::from(inline)))
}

/// How a fan behaves: `[fan]`, or the same of another one.
fn fan(config: &Config<'_>, section: &str, known: &'static str) -> Result<FanConfig, Wrong> {
    let usual = FanConfig::USUAL;
    let or = |key, usual, range| config.number_in(section, known, key, usual, range);
    Ok(FanConfig {
        max_power: or("max_power", usual.max_power, 0.01..=1.0)?,
        kick_start_time: or("kick_start_time", usual.kick_start_time, 0.0..=60.0)?,
        off_below: or("off_below", usual.off_below, 0.0..=1.0)?,
        stopped: match config.get(section, "shutdown_speed") {
            None => None,
            Some(_) => Some(or("shutdown_speed", 0.0, 0.0..=1.0)?),
        },
    })
}

/// A `[heater_fan]` that is the nozzle's.
fn is_nozzle_fan(config: &Config<'_>, section: &str) -> bool {
    section.split_ascii_whitespace().next() == Some("heater_fan")
        && config
            .get(section, "heater")
            .is_none_or(|all| all.split(',').any(|one| one.trim() == "extruder"))
}

/// The first `[heater_fan]` that is the nozzle's. Without one it is as if there were: there is
/// a fan on every nozzle, or the filament melts above it.
fn nozzle_fan(config: &Config<'_>) -> Result<NozzleFan, Wrong> {
    let usual = NozzleFan::USUAL;
    let Some(section) = nozzle_fan_of(config) else {
        return Ok(usual);
    };
    let or = |key, usual, range| config.number_in(section, "heater_fan", key, usual, range);
    Ok(NozzleFan {
        fan: fan(config, section, "heater_fan")?,
        above: or("heater_temp", usual.above, -50.0..=500.0)?,
        speed: or("fan_speed", usual.speed, 0.0..=1.0)?,
    })
}

/// The section of the fan that cools the nozzle's own cold end.
pub fn nozzle_fan_of<'a>(config: &Config<'a>) -> Option<&'a str> {
    let is_its = |name: &&str| is_nozzle_fan(config, name);
    config.0.lines().filter_map(heading).find(is_its)
}

/// How it is noticed that a heater does not do as it should: Klipper's `[verify_heater]`,
/// each setting by itself.
fn verify(config: &Config<'_>, heater: &str) -> Result<Verify, Wrong> {
    let usual = match heater {
        "heater_bed" => Verify::BED,
        _ => Verify::NOZZLE,
    };
    // Of `heater_generic name` Klipper has only the name here.
    let name = heater
        .split_once(' ')
        .map_or(heater, |(_, name)| name.trim());
    let mut sections = config.0.lines().filter_map(heading);
    let section = sections.find(|section| {
        section
            .split_once(' ')
            .is_some_and(|(kind, of)| kind == "verify_heater" && of.trim() == name)
    });
    let section = section.unwrap_or("verify_heater");
    let or = |key, usual, least| {
        config.number_in(section, "verify_heater", key, usual, least..=100_000.0)
    };
    Ok(Verify {
        max_error: or("max_error", usual.max_error, 0.0)?,
        check_gain_time: or("check_gain_time", usual.check_gain_time, 1.0)?,
        hysteresis: or("hysteresis", usual.hysteresis, 0.0)?,
        heating_gain: or("heating_gain", usual.heating_gain, 0.001)?,
    })
}

/// The spare pins that are given something to do.
struct Pins {
    slots: [Option<Slot>; crate::SLOTS],
    /// Those that are taken, as bits.
    taken: u64,
}

impl Pins {
    /// A slot for the pin that a setting names: `gpio56`, `!gpio56`, or `multi_pin:name`.
    fn slot(
        &mut self,
        config: &Config<'_>,
        [section, known]: [&str; 2],
        key: &'static str,
        cycle: f32,
        // Whether a board of the machine's own has it on if it stops by itself.
        stays: bool,
    ) -> Result<u8, Wrong> {
        let known = KNOWN.into_iter().find(|name| *name == known).unwrap_or("");
        let no = |why| wrong(known, key, why);
        let name = config.get(section, key).ok_or(no(Why::Missing))?;
        let mut slot = Slot {
            pins: 0,
            inverted: 0,
            cycle: libm::roundf(cycle * 1e6) as u32,
            servo: false,
        };
        if config.pins(section, key).next().is_some() {
            let at = self.slots.iter().position(Option::is_none);
            let at = at.ok_or(no(Why::Unsupported))?;
            self.slots[at] = Some(slot);
            let does = Does::Slot {
                at: at as u8,
                stays,
                heats: key == "heater_pin",
            };
            config.found(does, section, key);
            return Ok(at as u8);
        }
        if slot.cycle < SHORTEST {
            return Err(wrong(known, "cycle_time", Why::Number));
        }
        let turned = key != "pins" && is_reversed(Some(name));
        let bare = |name: &str| -> Option<u8> {
            let name = name.trim().trim_start_matches(['^', '~', '!', ' ']);
            let number = name.strip_prefix("gpio")?.parse().ok()?;
            SPARE_PINS.contains(&number).then_some(number)
        };
        let mut add = |name: &str| {
            let bit = 1u64 << bare(name).ok_or(no(Why::Unsupported))?;
            if self.taken & bit != 0 {
                return Err(no(Why::Clash));
            }
            self.taken |= bit;
            slot.pins |= bit;
            if is_reversed(Some(name.trim())) != turned {
                slot.inverted |= bit;
            }
            Ok(())
        };
        match name.split_once("multi_pin:") {
            None if key == "pins" => name.split(',').try_for_each(add)?,
            None => {
                add(name.trim_start_matches(['^', '~', '!', ' ']))?;
            }
            Some((_, of)) => {
                let of = of.trim();
                let mut sections = config.0.lines().filter_map(heading);
                let many = sections.find(|section| {
                    let parts = section.split_once(' ');
                    parts.is_some_and(|(kind, name)| kind == "multi_pin" && name.trim() == of)
                });
                let pins = many.and_then(|many| config.get(many, "pins"));
                pins.ok_or(no(Why::Missing))?.split(',').try_for_each(add)?;
            }
        }
        let free = self.slots.iter().position(Option::is_none);
        let free = free.ok_or(no(Why::Unsupported))?;
        self.slots[free] = Some(slot);
        Ok(free as u8)
    }
}

/// The most servos, whose pulses have to be exact.
const SERVOS: usize = 2;

/// The sections of these, for what is said if something is wrong with one.
const KNOWN: [&str; crate::KINDS.len()] = {
    let mut all = ["static_digital_output"; crate::KINDS.len()];
    let mut i = 0;
    while i < crate::KINDS.len() {
        all[i] = crate::KINDS[i];
        i += 1;
    }
    all
};

/// The pins that what is known to be there needs, as bits.
fn reserved(config: &Config<'_>, laser: bool) -> u64 {
    // Those of a laser are its own.
    let mut taken = match laser {
        true => SPARE_PINS[..LASER_PINS].iter().map(|pin| 1u64 << pin).sum(),
        false => 0,
    };
    let kind_is = |section: &str, kind: &str| section.split_ascii_whitespace().next() == Some(kind);
    for (kinds, pin) in [
        (["bltouch", "bltouch"], BLTOUCH_PIN),
        (["bltouch", "probe"], PROBE_PIN),
        (
            ["filament_switch_sensor", "filament_motion_sensor"],
            FILAMENT_PIN,
        ),
    ] {
        let mut sections = config.0.lines().filter_map(heading);
        if sections.any(|section| kinds.iter().any(|kind| kind_is(section, kind))) {
            taken |= 1 << pin;
        }
    }
    taken
}

/// Fans, pins, lights, servos, heaters and sensors that not every machine has. The heaters and
/// the sensors of these go to `heaters` and `sensors`.
#[inline(never)]
fn extras(
    config: &Config<'_>,
    taken: u64,
    heaters: &mut [Option<HeaterConfig>; HEATERS],
    sensors: &mut [Thermistor; HEATERS],
    out: &mut Extras,
) -> Result<(), Wrong> {
    let mut pins = Pins {
        slots: [None; crate::SLOTS],
        taken,
    };
    // A pin that a thermistor is on switches nothing.
    for section in extra_sections(config.0) {
        let Some((kind, _)) = is_extra(section) else {
            continue;
        };
        if config.get(section, "sensor_pin").is_none() {
            continue;
        }
        if let at @ ..BOARD_SENSORS = sensor_of(config, section, kind)? {
            let bit = 1 << SENSE_PINS[at - 2];
            if pins.taken & bit != 0 {
                return Err(wrong(kind, "sensor_pin", Why::Clash));
            }
            pins.taken |= bit;
        }
    }
    let mut own = false;
    let mut used = [false; HEATERS + 1];
    let sections = || config.0.lines().filter_map(heading);
    for (i, section) in extra_sections(config.0).enumerate() {
        let Some((kind, name)) = is_extra(section) else {
            continue;
        };
        let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
        let no = |key, why| wrong(kind, key, why);
        if i >= out.all.len() {
            return Err(no("pin", Why::Unsupported));
        }
        // Which heaters a list names. Those of a name of their own may come later.
        let which = |key: &'static str, usual: &'static str| -> Result<u16, Wrong> {
            let mut bits = 0;
            for name in config.get(section, key).unwrap_or(usual).split(',') {
                bits |= 1
                    << match name.trim() {
                        "extruder" => NOZZLE,
                        "heater_bed" => BED,
                        name => {
                            let own = sections().find(|section| {
                                matches!(
                                    is_extra(section),
                                    Some(("heater_generic" | "extruder", of)) if of == name
                                ) || (is_extra(name).is_some() && *section == name)
                            });
                            let own = own.ok_or(no(key, Why::Unsupported))?;
                            sensor_of(config, own, "heater_generic")?
                        }
                    };
            }
            Ok(bits)
        };
        let speed = |usual| or("fan_speed", usual, 0.0..=1.0);
        let colour = || -> Result<[f32; 4], Wrong> {
            Ok([
                or("initial_red", 0.0, 0.0..=1.0)?,
                or("initial_green", 0.0, 0.0..=1.0)?,
                or("initial_blue", 0.0, 0.0..=1.0)?,
                or("initial_white", 0.0, 0.0..=1.0)?,
            ])
        };
        let here = [section, kind];
        let mut sees = |known| -> Result<usize, Wrong> {
            let at = sensor_of(config, section, known)?;
            match core::mem::replace(&mut used[at], true) {
                true => Err(no("sensor_pin", Why::Clash)),
                false => Ok(at),
            }
        };
        // Klipper's `[fan]`: a hundredth of a second.
        let cycle = |usual| or("cycle_time", usual, CYCLES);
        let what = match kind {
            "heater_fan" if !own && is_nozzle_fan(config, section) => {
                own = true;
                // Its place is taken all the same, so that everybody counts alike.
                continue;
            }
            "fan_generic" | "heater_fan" | "controller_fan" | "temperature_fan" => {
                let rule = match kind {
                    "fan_generic" => Rule::Asked,
                    "heater_fan" => Rule::Heaters(
                        which("heater", "extruder")?,
                        or("heater_temp", 50.0, -50.0..=500.0)?,
                    ),
                    "controller_fan" => Rule::Motors(
                        which("heater", "extruder")?,
                        or("idle_speed", speed(1.0)?, 0.0..=1.0)?,
                        or("idle_timeout", 30.0, 0.0..=1e6)? as u32,
                    ),
                    _ => {
                        let at = sees(kind)?;
                        let max_temp = or("max_temp", f32::NAN, 0.0..=500.0)?;
                        let min_temp = or("min_temp", f32::NAN, -273.15..=500.0)?;
                        if max_temp.is_nan() {
                            return Err(no("max_temp", Why::Missing));
                        }
                        if min_temp.is_nan() {
                            return Err(no("min_temp", Why::Missing));
                        }
                        if at < HEATERS && config.get(section, "sensor_pin").is_some() {
                            sensors[at] = sensor(config, section, kind)?;
                        }
                        let needs = |key| match config.get(section, key) {
                            None => Err(no(key, Why::Missing)),
                            Some(_) => or(key, 0.0, 0.0..=100_000.0),
                        };
                        Rule::Cools(Cooling {
                            sensor: at as u8,
                            target: or("target_temp", max_temp.min(40.0), min_temp..=max_temp)?,
                            range: [min_temp, max_temp],
                            speed: [
                                or("min_speed", 0.3, 0.0..=1.0)?,
                                or("max_speed", 1.0, 0.01..=1.0)?,
                            ],
                            control: match config.get(section, "control") {
                                Some("pid") => Control::Pid([
                                    needs("pid_kp")?,
                                    needs("pid_ki")?,
                                    needs("pid_kd")?,
                                    or("pid_deriv_time", 2.0, 0.01..=1000.0)?,
                                ]),
                                Some("watermark") => {
                                    Control::Watermark(or("max_delta", 2.0, 0.01..=100.0)?)
                                }
                                Some(_) => return Err(no("control", Why::Unsupported)),
                                None => return Err(no("control", Why::Missing)),
                            },
                        })
                    }
                };
                let stays = matches!(kind, "heater_fan" | "temperature_fan");
                let fan = fan(config, section, kind)?;
                let stays = fan.stopped.map_or(stays, |speed| speed > 0.5);
                let slot = pins.slot(config, here, "pin", cycle(0.01)?, stays)?;
                What::Fan(slot, fan, speed(1.0)?, rule)
            }
            "output_pin" | "pwm_tool" | "pwm_cycle_time" => {
                let shares = kind != "output_pin" || config.is_yes(section, "pwm");
                let scale = match shares {
                    true => or("scale", 1.0, f32::MIN_POSITIVE..=1e9)?,
                    false => 1.0,
                };
                let start = or("value", 0.0, 0.0..=scale)? / scale;
                let stopped = or("shutdown_value", 0.0, 0.0..=scale)? / scale;
                let slot = pins.slot(config, here, "pin", cycle(0.1)?, stopped > 0.5)?;
                What::Pin(slot, scale, shares, [start, stopped])
            }
            "led" => {
                let mut slots = [None; 4];
                let keys = ["red_pin", "green_pin", "blue_pin", "white_pin"];
                for (slot, key) in slots.iter_mut().zip(keys) {
                    if config.get(section, key).is_some() {
                        *slot = Some(pins.slot(config, here, key, cycle(0.01)?, false)?);
                    }
                }
                if slots == [None; 4] {
                    return Err(no("red_pin", Why::Missing));
                }
                What::Light(slots, colour()?)
            }
            "neopixel" => {
                let pin = config.get(section, "pin").ok_or(no("pin", Why::Missing))?;
                let is_on_board = config.is_on_board(pin);
                let pin = pin.strip_prefix("gpio").and_then(|n| n.parse::<u8>().ok());
                if !is_on_board && pin != Some(CHAIN_PIN) {
                    return Err(no("pin", Why::Unsupported));
                }
                // This chip has a pin for one, and a board for as many as it has pins.
                if !is_on_board && out.chain().is_some() {
                    return Err(no("pin", Why::Clash));
                }
                let count = or("chain_count", 1.0, 1.0..=300.0)? as u16;
                // One for all of them, or one for each.
                let names = config.get(section, "color_order");
                let names = names.map_or(1, |names| names.split(',').count());
                if names != 1 && names != usize::from(count) {
                    return Err(no("color_order", Why::Clash));
                }
                let orders = (0..count.into()).map(|k| config.order(section, k));
                let mut orders = orders.enumerate();
                let wrong = orders.find(|(_, order)| order.is_none());
                let order = config.order(section, 0).filter(|_| wrong.is_none());
                let order = order.ok_or(no("color_order", Why::Unsupported))?;
                config.found(Does::Chain(i as u8, count, order), section, "pin");
                What::Chain(count, order, colour()?, !is_on_board)
            }
            "dotstar" | "pca9533" | "pca9632" => {
                // For `hs-boards` to read. This chip has nothing that they could be on.
                let (key, is_there) = match kind {
                    "dotstar" => {
                        let pin = config.get(section, "data_pin");
                        let pin = pin.ok_or(no("data_pin", Why::Missing))?;
                        ("data_pin", config.is_on_board(pin))
                    }
                    _ => {
                        let name = config.get(section, "i2c_mcu").unwrap_or("mcu").trim();
                        ("i2c_mcu", config.boards().any(|(board, _)| board == name))
                    }
                };
                if !is_there {
                    return Err(no(key, Why::Unsupported));
                }
                let count = match kind {
                    "dotstar" => or("chain_count", 1.0, 1.0..=300.0)? as u16,
                    _ => 1,
                };
                let order = config.order(section, 0);
                let order = order.ok_or(no("color_order", Why::Unsupported))?;
                What::Chain(count, order, colour()?, false)
            }
            "servo" => {
                let least = or("minimum_pulse_width", 0.001, 0.0001..=0.019)?;
                let most = or("maximum_pulse_width", 0.002, 0.0001..=0.019)?;
                let angle = or("maximum_servo_angle", 180.0, 1.0..=3600.0)?;
                if most <= least {
                    return Err(no("maximum_pulse_width", Why::Clash));
                }
                let start = match config.get(section, "initial_angle") {
                    Some(_) => {
                        let to = or("initial_angle", 0.0, 0.0..=360.0)?.min(angle);
                        least + to * (most - least) / angle
                    }
                    None => match or("initial_pulse_width", 0.0, 0.0..=most)? {
                        0.0 => 0.0,
                        width => width.max(least),
                    },
                };
                if pins.slots.iter().flatten().filter(|s| s.servo).count() >= SERVOS {
                    return Err(no("pin", Why::Unsupported));
                }
                let slot = pins.slot(config, here, "pin", SERVO, false)?;
                if let Some(slot) = &mut pins.slots[slot as usize] {
                    slot.servo = true;
                }
                What::Servo(slot, [least, most], angle, start)
            }
            "heater_generic" | "extruder" => {
                let at = sees(kind)?;
                if at >= HEATERS {
                    return Err(no("sensor_type", Why::Unsupported));
                }
                (heaters[at], sensors[at]) = heater(config, section, kind)?;
                What::Heater(at as u8, pins.slot(config, here, "heater_pin", 0.1, false)?)
            }
            _ => {
                let at = sees(kind)?;
                if at < HEATERS && config.get(section, "sensor_pin").is_some() {
                    sensors[at] = sensor(config, section, kind)?;
                }
                let min_temp = or("min_temp", -273.15, -273.15..=1e9)?;
                What::Sensor(at as u8, [min_temp, or("max_temp", 1e9, min_temp..=1e9)?])
            }
        };
        out.all[i] = Some(Extra {
            mark: Words::mark(name.as_bytes()),
            what,
        });
    }
    // What is only ever on needs no name.
    let mut first = out
        .all
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |at| at + 1);
    for section in sections() {
        let known = "static_digital_output";
        if section
            .split_once(' ')
            .is_none_or(|(kind, _)| kind != known)
        {
            continue;
        }
        let slot = pins.slot(config, [section, known], "pins", 0.1, true);
        let place = out.all.get_mut(first);
        let place = place.ok_or(wrong(known, "pins", Why::Unsupported))?;
        *place = Some(Extra {
            mark: 0,
            what: What::Pin(slot?, 1.0, false, [1.0; 2]),
        });
        first += 1;
    }
    out.slots = pins.slots;
    Ok(())
}

/// Which sensor a section has: one of [`SENSE_PINS`], one on a board of the machine's own, or
/// the chip's.
pub fn sensor_of(config: &Config<'_>, section: &str, known: &'static str) -> Result<usize, Wrong> {
    if has_sensor(config, section) {
        // They count in the order in which they are written down.
        let mut all = extra_sections(config.0).filter(|section| has_sensor(config, section));
        let at = all
            .position(|it| it == section)
            .map(|at| BOARD_SENSORS + at);
        return at
            .filter(|at| *at < HEATERS)
            .ok_or(wrong(known, "sensor_pin", Why::Unsupported));
    }
    if let Some("temperature_mcu" | "temperature_host") = config.get(section, "sensor_type") {
        return Ok(CHIP);
    }
    let pin = config.get(section, "sensor_pin");
    let pin = pin.ok_or(wrong(known, "sensor_pin", Why::Missing))?;
    let number = pin.strip_prefix("gpio").and_then(|n| n.parse::<u8>().ok());
    let at = SENSE_PINS.iter().position(|pin| Some(*pin) == number);
    at.map(|at| at + 2)
        .ok_or(wrong(known, "sensor_pin", Why::Unsupported))
}

impl<'a> Config<'a> {
    /// The sections of [`Extras::all`](crate::Extras), in their order.
    pub fn extras(&self) -> impl Iterator<Item = &'a str> {
        extra_sections(self.0)
    }

    /// In which order this one of the lights of a section wants its colours, counted from zero.
    pub fn order(&self, section: &str, light: usize) -> Option<Order> {
        let usual = match section.split_ascii_whitespace().next() {
            Some("neopixel") => "GRB",
            // Klipper asks nobody.
            Some("dotstar" | "pca9533") => return order("RGBW"),
            _ => "RGBW",
        };
        let names = self.get(section, "color_order").unwrap_or(usual);
        let mut names = names.split(',').map(str::trim);
        let first = names.next()?;
        order(match light {
            0 => first,
            _ => names.nth(light - 1).unwrap_or(first),
        })
    }
}

/// In which order a light wants its colours: `GRB`, say.
fn order(name: &str) -> Option<Order> {
    let mut order = [0; 4];
    let mut seen = [false; 4];
    if !(3..=4).contains(&name.len()) {
        return None;
    }
    for (to, letter) in order.iter_mut().zip(name.bytes()) {
        let at = b"RGBW".iter().position(|known| *known == letter)?;
        if core::mem::replace(&mut seen[at], true) {
            return None;
        }
        *to = at as u8;
    }
    (seen[..3] == [true; 3]).then_some(Order(order, name.len() as u8))
}

/// What a section says of `kind` with a number behind it, up to 99.
fn numbered(config: &Config<'_>, section: &str, kind: &str, i: usize) -> Option<f32> {
    let mut key = [0; 16];
    let digits = [i / 10, i % 10].map(|digit| b'0' + digit as u8);
    let digits = if i < 10 { &digits[1..] } else { &digits[..] };
    let len = kind.len() + digits.len();
    let key = key.get_mut(..len).filter(|_| i < 100)?;
    key[..kind.len()].copy_from_slice(kind.as_bytes());
    key[kind.len()..].copy_from_slice(digits);
    let value: f32 = config
        .get(section, core::str::from_utf8(key).ok()?)?
        .parse()
        .ok()?;
    value.is_finite().then_some(value)
}

/// What is no thermistor: one that everybody knows, or that has an `[adc_temperature name]`.
/// `of`: the section that has it.
fn amplified(config: &Config<'_>, of: &str, name: &str, pull_up: f64) -> Option<Thermistor> {
    let or = |key: &str, usual: f32| match config.get(of, key) {
        Some(value) => value.parse().ok().filter(|v: &f32| v.is_finite()),
        None => Some(usual),
    };
    let volts = [or("adc_voltage", 5.0)?, or("voltage_offset", 0.0)?];
    if volts[0] <= 0.0 {
        return None;
    }
    let own = config.0.lines().filter_map(heading).find(|heading| {
        heading
            .strip_prefix("adc_temperature ")
            .is_some_and(|its| its.trim() == name)
    });
    let Some(section) = own else {
        return Thermistor::amplifier(name, pull_up, volts);
    };
    let ohms = config.get(section, "resistance1").is_some();
    let kind = if ohms { "resistance" } else { "voltage" };
    // One that there is no other for is wrong.
    let all = (1..).map_while(|i| {
        let t = numbered(config, section, "temperature", i)?;
        let at = numbered(config, section, kind, i);
        Some((t, at.unwrap_or(f32::NAN)))
    });
    Thermistor::own(all, pull_up, (!ohms).then_some(volts))
}

/// The thermistor of that name: one with a `[thermistor name]` of its own, or one
/// that everybody knows.
fn thermistor(config: &Config<'_>, of: &str, name: &str, pull_up: f64) -> Option<Thermistor> {
    let own = config.0.lines().filter_map(heading).find(|heading| {
        heading
            .strip_prefix("thermistor ")
            .is_some_and(|of| of.trim() == name)
    });
    let Some(section) = own else {
        return Thermistor::named(name, pull_up).or_else(|| amplified(config, of, name, pull_up));
    };
    let number = |key: &str| -> Option<f64> {
        let value: f64 = config.get(section, key)?.parse().ok()?;
        value.is_finite().then_some(value)
    };
    let point = |t: &str, r: &str| {
        let (t, r) = (number(t)?, number(r)?);
        ((-50.0..=500.0).contains(&t) && r > 0.0).then_some((t, r))
    };
    let first = point("temperature1", "resistance1")?;
    if config.get(section, "beta").is_some() {
        let beta = number("beta").filter(|beta| *beta > 0.0)?;
        return Some(Thermistor::beta(pull_up, first, beta));
    }
    let mut points = [
        first,
        point("temperature2", "resistance2")?,
        point("temperature3", "resistance3")?,
    ];
    points.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // The hotter it is, the less it resists.
    points
        .windows(2)
        .all(|two| two[0].0 < two[1].0 && two[0].1 > two[1].1)
        .then(|| Thermistor::three_points(pull_up, points))
}

impl Profile {
    /// Nothing at all: no heaters, and motors that nobody has said anything
    /// about. What a controller is given until somebody says what it drives.
    pub fn nothing() -> Self {
        let text = "[printer]\nkinematics: cartesian\nmax_velocity: 10\nmax_accel: 100\n\
            [spindle]\nmax_speed: 1\n\
            [stepper_x]\nmicrosteps: 16\nrotation_distance: 40\nposition_max: 10\nposition_endstop: 0\n\
            [stepper_y]\nmicrosteps: 16\nrotation_distance: 40\nposition_max: 10\nposition_endstop: 0\n\
            [stepper_z]\nmicrosteps: 16\nrotation_distance: 8\nposition_max: 10\nposition_endstop: 0\n";
        match Settings::read(text) {
            Ok(settings) => settings.profile,
            Err(_) => unreachable!("tested"),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::format;
    use std::string::String;

    /// Klipper's for the Ender 3 V2, with a few comments.
    const ENDER: &str = include_str!("../tests/ender3-v2.cfg");

    #[test]
    fn it_goes_as_fast_as_its_motors_can_be_stepped() {
        let limits = |kinematics: &str, micro: u32| {
            let text: String = ENDER
                .replace("microsteps: 16", &format!("microsteps: {micro}"))
                .replace("max_velocity: 300", "max_velocity: 5000")
                .replace(
                    "kinematics: cartesian",
                    &format!("kinematics: {kinematics}"),
                );
            Settings::read(&text).unwrap().profile.engine.limits
        };
        // 80 and 160 steps for a millimetre, which is what there is.
        for micro in [16, 32] {
            assert_eq!(limits("cartesian", micro).speed, 2000.0);
            assert_eq!(limits("corexy", micro).speed, 2000.0);
        }
        // At 320, one motor of a CoreXY takes 1.41 times as many as the head goes across.
        assert_eq!(limits("cartesian", 64).axis_speed[0], 1437.5);
        let speed = limits("corexy", 64).speed;
        assert!((1016.0..1017.0).contains(&speed), "{speed}");
    }

    #[test]
    fn what_is_still_to_be_measured_may_be_missing() {
        let without: String = ENDER
            .lines()
            .filter(|line| !line.starts_with("rotation_distance"))
            .map(|line| format!("{line}\n"))
            .collect();
        let read = |more: &str| Settings::read(&format!("{without}\n[home_secure]\n{more}\n"));
        assert_eq!(
            read("filament_path: 400").unwrap_err().key,
            "rotation_distance"
        );
        let s = read("unmeasured: turn-x turn-y turn-z turn-e path").unwrap();
        assert!(s.unmeasured && s.unchecked && s.path == 0.0);
        assert_eq!(s.profile.unmeasured, [Some(40.0); 4]);
        // Two hundred steps of 16 parts.
        let steps = s.profile.engine.machine.steppers.map(|m| m.steps_per_mm);
        assert_eq!(steps, [80.0; 4]);
        // One that is not said to be is missing still.
        let wrong = read("filament_path: 400\nunmeasured: turn-x turn-y turn-z").unwrap_err();
        assert_eq!(
            (wrong.section, wrong.key),
            ("extruder", "rotation_distance")
        );
        let wrong =
            read("filament_path: 400\nunmeasured: turn-x turn-y turn-z turn-e").map(|s| s.path);
        assert_eq!(wrong, Ok(400.0));

        // Where the switches are may be measured, but not at which end.
        let ends = |more: &str| {
            let text = ENDER.replace("position_endstop: 0\n", &format!("{more}\n"));
            Settings::read(&format!(
                "{text}\n[home_secure]\nfilament_path: 400\nunmeasured: end-x end-y"
            ))
        };
        assert_eq!(ends("").unwrap_err().key, "homing_positive_dir");
        let s = ends("homing_positive_dir: true").unwrap();
        let (home, max) = (s.profile.home, s.profile.engine.limits.max);
        assert!(home[0].at_max && home[0].at == max[0] && home[1].at == max[1]);
        let s = ends("homing_positive_dir: false").unwrap();
        let (home, min) = (s.profile.home, s.profile.engine.limits.min);
        assert!(!home[0].at_max && home[0].at == min[0]);
    }

    #[test]
    fn an_extruder_alone_does_what_klipper_has_it_do() {
        let limits = |text: &str| Settings::read(text).unwrap().profile.engine.limits;
        let near = |is: f32, should: f32| assert!((is / should - 1.0).abs() < 1e-4, "{is}");
        // 4 × 0.4² mm² of 1.75 mm filament, as a share of 300 mm/s and 3000 mm/s².
        let not_said = limits(ENDER);
        near(not_said.axis_speed[3], 79.824);
        near(not_said.axis_accel[3], 798.24);
        let thick = limits(&ENDER.replace("filament_diameter: 1.750", "filament_diameter: 2.85"));
        near(thick.axis_speed[3], 79.824 * (1.75f32 / 2.85).powi(2));
        let said = "[extruder]\nmax_extrude_only_velocity: 25\nmax_extrude_only_accel: 1500";
        let said = limits(&ENDER.replace("[extruder]", said));
        assert_eq!((said.axis_speed[3], said.axis_accel[3]), (25.0, 1500.0));
        // While it lays filament down it goes as the head does.
        assert!(said.feed > 1000.0 * 0.999);
    }

    #[test]
    fn both_motors_of_a_corexy_are_measured_or_none() {
        let text = ENDER.replace("cartesian", "corexy");
        let read = |more: &str| {
            Settings::read(&format!(
                "{text}\n[home_secure]\nfilament_path: 1\nunmeasured: {more}"
            ))
        };
        assert_eq!(read("turn-x").unwrap_err().why, Why::Clash);
        let s = read("turn-x turn-y").unwrap();
        assert_eq!(s.profile.unmeasured, [Some(40.0), Some(40.0), None, None]);
    }

    #[test]
    fn reads_a_printers_own_settings() {
        let s = Settings::read(ENDER).unwrap();
        let machine = s.profile.engine.machine;
        assert_eq!(machine.kinematics, Kinematics::Cartesian);
        let steps = machine.steppers.map(|m| m.steps_per_mm);
        assert_eq!(&steps[..3], [80.0, 80.0, 400.0]);
        assert!((steps[3] - 93.0).abs() < 0.05, "{}", steps[3]);
        assert_eq!(
            machine.steppers.map(|m| m.reversed),
            [false, false, true, false]
        );
        let limits = s.profile.engine.limits;
        assert_eq!((limits.min, limits.max), ([0.0; 3], [235.0, 235.0, 250.0]));
        assert_eq!((limits.speed, limits.axis_speed[2]), (300.0, 5.0));
        let [nozzle, bed] = [0, 1].map(|i| s.profile.heaters[i].unwrap());
        assert_eq!((nozzle.max_temp, nozzle.pid_kd), (250.0, 108.982));
        assert_eq!((bed.max_temp, bed.verify), (130.0, Verify::BED));
        assert_eq!(s.sensors, [Thermistor::epcos(); HEATERS]);
        assert_eq!(s.profile.home[0].fast, 50.0);
        assert_eq!((s.nozzle, s.closes), (0.4, [false; FIRST_SWITCHES]));
        assert_eq!(s.profile.tools, Tools::only(Kind::Printer));
    }

    fn with(from: &str, to: &str) -> Result<Settings, Wrong> {
        assert!(ENDER.contains(from), "{from}");
        Settings::read(&ENDER.replace(from, to))
    }

    #[test]
    fn knows_what_feels_the_filament() {
        let read = |more: &str| Settings::read(&format!("{ENDER}\n{more}"));
        let sees = |more: &str| read(more).map(|s| (s.profile.sensor, s.closes[4]));
        assert_eq!(sees(""), Ok((FilamentSensor::None, false)));
        let section = "[filament_switch_sensor my sensor]\npause_on_runout: True\n";
        for (pin, closes) in [("^PA4", false), ("^!PA4", true)] {
            assert_eq!(
                sees(&format!("{section}switch_pin: {pin}")),
                Ok((FilamentSensor::Switch, closes))
            );
        }
        let missing = sees(section).unwrap_err();
        assert_eq!((missing.key, missing.why), ("switch_pin", Why::Missing));
        // As Klipper has it if nothing is said.
        let wheel = "[filament_motion_sensor wheel]\nextruder: extruder\nswitch_pin: PA4\n";
        for (more, every) in [("", 7.0), ("detection_length: 3.5\n", 3.5)] {
            let read = sees(&format!("{wheel}{more}"));
            assert_eq!(read, Ok((FilamentSensor::Wheel(every), false)));
        }
        let short = sees(&format!("{wheel}detection_length: 0")).unwrap_err();
        assert_eq!(short.key, "detection_length");
        // There is one pin for them.
        let both = sees(&format!("{wheel}{section}switch_pin: PA5")).unwrap_err();
        assert_eq!(both.why, Why::Unsupported);
    }

    #[test]
    fn says_what_is_wrong() {
        let wrongs = [
            (
                "kinematics: cartesian",
                "kinematics: hexapod",
                "printer",
                "kinematics",
                Why::Unsupported,
            ),
            (
                "rotation_distance: 8\n",
                "",
                "stepper_z",
                "rotation_distance",
                Why::Missing,
            ),
            (
                "rotation_distance: 8\n",
                "rotation_distance: NaN\n",
                "stepper_z",
                "rotation_distance",
                Why::Number,
            ),
            (
                "rotation_distance: 8\n",
                "rotation_distance: -8\n",
                "stepper_z",
                "rotation_distance",
                Why::Number,
            ),
            (
                "endstop_pin: ^PA7",
                "endstop_pin: probe:z_virtual_endstop",
                "probe",
                "z_offset",
                Why::Missing,
            ),
            (
                "position_max: 250",
                "position_max: 5",
                "stepper_z",
                "position_max",
                Why::Clash,
            ),
            (
                "position_endstop: 0.0",
                "position_endstop: 125",
                "stepper_z",
                "position_endstop",
                Why::Clash,
            ),
            (
                "position_endstop: 0.0",
                "position_endstop: -1",
                "stepper_z",
                "position_endstop",
                Why::Clash,
            ),
            (
                "max_temp: 250",
                "max_temp: 2500",
                "extruder",
                "max_temp",
                Why::Number,
            ),
            ("pid_Kp: 21.527\n", "", "extruder", "pid_kp", Why::Missing),
            (
                "max_velocity: 300",
                "max_velocity: inf",
                "printer",
                "max_velocity",
                Why::Number,
            ),
        ];
        for (from, to, section, key, why) in wrongs {
            assert_eq!(with(from, to), Err(wrong(section, key, why)), "{to}");
        }
        assert!(Settings::read("").is_err());
        // This chip has no wires for what a board of the printer's own can have.
        for sensor in ["PT999", "MAX6675"] {
            let wrong = with("EPCOS 100K B57560G104F", sensor).unwrap_err();
            assert_eq!(wrong.why, Why::Unsupported, "{sensor}");
        }
    }

    #[test]
    fn reads_the_finer_points() {
        let s = with(
            "[printer]",
            "[input_shaper]\nshaper_freq_x: 45\nshaper_freq_y: 38.5\nshaper_type: ei\n\
             [safe_z_home]\nhome_xy_position: 110, 110\n[printer]",
        )
        .unwrap();
        assert_eq!(s.profile.engine.machine.shapers[1], Shaper::ei(38.5, 0.1));
        assert_eq!(s.profile.home_z_over, Some([110.0, 110.0]));
        assert_eq!(s.path, 450.0);
        let s = with(
            "rotation_distance: 34.406",
            "rotation_distance: 22.6789511\ngear_ratio: 50:10",
        )
        .unwrap();
        assert!((s.profile.engine.machine.steppers[3].steps_per_mm - 705.5).abs() < 0.1);
        // A switch at the far end, that closes.
        let s = with(
            "endstop_pin: ^PA7\nposition_endstop: 0.0",
            "endstop_pin: ^!PA7\nposition_endstop: 250",
        )
        .unwrap();
        assert!(s.profile.home[2].at_max && s.closes[2] && !s.closes[0]);
        assert_eq!(s.profile.home_order, [2, 0, 1]);
        // The last one counts, and comments do not.
        let s = with(
            "max_accel: 3000",
            "max_accel: 3000\nmax_accel = 1000 # slower\n#max_accel: 9",
        )
        .unwrap();
        assert_eq!(s.profile.engine.limits.accel, 1000.0);
        // A bed that is only switched on and off.
        let s = with(
            "control: pid\n# tuned for stock hardware with 50",
            "control: watermark\n# tuned for stock hardware with 50",
        )
        .unwrap();
        let [nozzle, bed] = [0, 1].map(|i| s.profile.heaters[i].unwrap().max_delta);
        assert_eq!((nozzle, bed), (None, Some(2.0)));
    }

    #[test]
    fn reads_what_is_about_fans_and_heat() {
        let usual = Settings::read(ENDER).unwrap().profile;
        assert_eq!(usual.fan, FanConfig::USUAL);
        assert_eq!(usual.nozzle_fan, NozzleFan::USUAL);
        assert_eq!(usual.idle, 600.0);
        let more = "\n[fan]\npin: PA0\nmax_power: 0.8\nkick_start_time: 0.5\noff_below: 0.1\n\
                    [heater_fan bed]\npin: gpio56\nheater: heater_bed\nheater_temp: 70\n\
                    [heater_fan hotend]\npin: PC1\nheater: extruder\nheater_temp: 60\nfan_speed: 0.7\n\
                    [verify_heater heater_bed]\ncheck_gain_time: 240\n[idle_timeout]\ntimeout: 360\n";
        let profile = Settings::read(&format!("{ENDER}{more}")).unwrap().profile;
        let fan = FanConfig {
            max_power: 0.8,
            kick_start_time: 0.5,
            off_below: 0.1,
            stopped: None,
        };
        assert_eq!(profile.fan, fan);
        let nozzle_fan = NozzleFan {
            above: 60.0,
            speed: 0.7,
            ..NozzleFan::USUAL
        };
        assert_eq!((profile.nozzle_fan, profile.idle), (nozzle_fan, 360.0));
        let [nozzle, bed] = [0, 1].map(|i| profile.heaters[i].unwrap().verify);
        assert_eq!(nozzle, Verify::NOZZLE);
        let slow = Verify {
            check_gain_time: 240.0,
            ..Verify::BED
        };
        assert_eq!(bed, slow);
        for (section, key, value) in [
            ("fan", "off_below", "2"),
            ("fan", "max_power", "0"),
            ("heater_fan hotend", "fan_speed", "fast"),
            ("idle_timeout", "timeout", "0"),
        ] {
            let bad = format!("{ENDER}\n[{section}]\n{key}: {value}\n");
            let wrong = Settings::read(&bad).unwrap_err();
            assert_eq!((wrong.key, wrong.why), (key, Why::Number), "{section}");
        }
    }

    #[test]
    fn nothing_is_made_up() {
        // How far filament goes, and how a heater is controlled.
        let wrong = with("filament_path", "#").unwrap_err();
        assert_eq!((wrong.key, wrong.why), ("filament_path", Why::Missing));
        let wrong = with("control: pid", "#").unwrap_err();
        assert_eq!((wrong.key, wrong.why), ("control", Why::Missing));
        let s = with(
            "[home_secure]",
            "[home_secure]\nbed_size: 220, 210\nunchecked: height",
        )
        .unwrap();
        assert_eq!((s.bed, s.unchecked), (Some([220.0, 210.0]), true));
    }

    #[test]
    fn a_thermistor_may_be_described() {
        // The Kingroon KP3S's.
        let own = "[thermistor Kingroon_B3950]\ntemperature1: 25.0\nresistance1: 103180.0\n\
            temperature2: 150.0\nresistance2: 1366.2\ntemperature3: 250.0\nresistance3: 168.6\n\
            [printer]";
        let text = ENDER
            .replace("EPCOS 100K B57560G104F", "Kingroon_B3950")
            .replace("[printer]", own);
        let sensor = Settings::read(&text).unwrap().sensors[0];
        // Through 4.7 kohm it has this share of the supply at 150 degrees.
        assert!((sensor.read(1366.2 / (4700.0 + 1366.2)) - 150.0).abs() < 0.1);
        let wrong = Settings::read(&text.replace("resistance2: 1366.2", "resistance2: 0"));
        assert_eq!(wrong.unwrap_err().why, Why::Unsupported);
    }

    #[test]
    fn nothing_is_a_machine_too() {
        let nothing = Profile::nothing();
        assert_eq!(nothing.heaters, [None; HEATERS]);
        assert!(crate::Controller::<8>::new(&nothing, 0.01).is_some());
    }

    /// Whatever it is sent, it says yes to nothing that the controller does not
    /// take, and does not fall over.
    #[test]
    fn takes_nothing_that_makes_no_sense() {
        let mut dice = 1u32;
        let mut roll = |below: usize| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (dice >> 8) as usize % below
        };
        let odd = [
            "", "0", "-1", "1e30", "NaN", "inf", "[x]", ":", "9999999", "0.0001", "!", "ü",
        ];
        let mut good = 0;
        for _ in 0..4000 {
            let lines: std::vec::Vec<&str> =
                ENDER.lines().filter(|l| !l.starts_with('#')).collect();
            let mut text = String::new();
            let changed = [roll(lines.len()), roll(lines.len())];
            for (i, line) in lines.iter().enumerate() {
                if changed.contains(&i) {
                    let key = line.split(':').next().unwrap_or("");
                    text += &format!("{key}: {}\n", odd[roll(odd.len())]);
                } else {
                    text += &format!("{line}\n");
                }
            }
            if let Ok(settings) = Settings::read(&text) {
                good += 1;
                assert!(
                    crate::Controller::<8>::new(&settings.profile, 0.012).is_some(),
                    "{text}"
                );
            }
        }
        assert!(good > 300, "{good}");
    }
}
