// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a machine is, in the words of a `printer.cfg`, so that the settings of a
//! printer that runs Klipper can be taken over as they are.
//!
//! Only what is about the machine is read. Pins are the board's own, so of a pin
//! only its `!` counts: a motor that turns the other way round, or a switch that
//! connects to ground when it is pressed. Two sections are not Klipper's:
//! `[spindle]` with `max_speed`, which makes it a mill, and `[home_secure]` with
//! `filament_path`, in millimetres.

use crate::{HeaterConfig, HomeConfig, Kind, Profile, Thermistor, Verify};
use hs_motion::{Engine, EngineConfig, Kinematics, Limits, MachineConfig, Shaper, StepperConfig};

/// A machine's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// For the controller.
    pub profile: Profile,
    /// The sensors of the nozzle and the bed.
    pub sensors: [Thermistor; 2],
    /// Whether the switch of X, Y and Z connects its pin to ground when it is
    /// pressed, and not when it is let go.
    pub closes: [bool; 3],
    /// Width of the nozzle, in millimetres. Zero for a mill.
    pub nozzle: f32,
    /// How far filament goes from where it is pushed in to the nozzle, in
    /// millimetres.
    pub path: f32,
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

struct Config<'a>(&'a str);

impl<'a> Config<'a> {
    fn has(&self, section: &str) -> bool {
        self.0.lines().any(|line| heading(line) == Some(section))
    }

    /// What a setting says. The last one counts, as with Klipper.
    fn get(&self, section: &str, key: &str) -> Option<&'a str> {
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

    fn number_or(
        &self,
        section: &'static str,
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
                .ok_or(wrong(section, key, Why::Number)),
        }
    }

    fn number(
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
}

fn heading(line: &str) -> Option<&str> {
    let (name, _) = line.strip_prefix('[')?.split_once(']')?;
    Some(name.trim())
}

fn uncommented(value: &str) -> &str {
    value.split(['#', ';']).next().unwrap_or("").trim()
}

fn wrong(section: &'static str, key: &'static str, why: Why) -> Wrong {
    Wrong { section, key, why }
}

const AXES: [&str; 3] = ["stepper_x", "stepper_y", "stepper_z"];
/// As far as the planner reckons, in millimetres.
const FAR: f32 = 1000.0;
/// As fast as the planner goes, in mm/s. Settings may say more, and often do.
const FASTEST: f32 = 1000.0;
/// The most steps a second a motor is asked for. A pulse and the gap after it take
/// two microseconds at least.
const MOST_STEPS: f32 = 200_000.0;

impl Settings {
    /// Reads a `printer.cfg`, or the part of it that matters here.
    pub fn read(text: &str) -> Result<Self, Wrong> {
        let config = Config(text);
        let mill = config.has("spindle");
        let kinematics = match config.get("printer", "kinematics") {
            Some("cartesian") => Kinematics::Cartesian,
            Some("corexy") => Kinematics::CoreXy,
            Some(_) => return Err(wrong("printer", "kinematics", Why::Unsupported)),
            None => return Err(wrong("printer", "kinematics", Why::Missing)),
        };
        let [x, y, z] = AXES;
        let steppers = [
            stepper(&config, x, 0)?,
            stepper(&config, y, 1)?,
            stepper(&config, z, 2)?,
            match mill {
                // There is none, but the engine has four.
                true => motor(3, 100.0, false),
                false => stepper(&config, "extruder", 3)?,
            },
        ];
        let (mut min, mut max) = ([0.0; 3], [0.0; 3]);
        let mut home = [HomeConfig {
            at_max: false,
            at: 0.0,
            fast: 5.0,
            slow: 2.0,
            back_off: 4.0,
        }; 3];
        let mut closes = [false; 3];
        for (i, axis) in AXES.into_iter().enumerate() {
            min[i] = config.number_or(axis, "position_min", 0.0, -FAR..=FAR)?;
            max[i] = config.number(axis, "position_max", -FAR..=FAR)?;
            if max[i] - min[i] < 10.0 {
                return Err(wrong(axis, "position_max", Why::Clash));
            }
            (home[i], closes[i]) = switch(&config, axis, min[i], max[i])?;
        }

        let speed = config
            .number("printer", "max_velocity", 1.0..=100_000.0)?
            .min(FASTEST);
        let accel = config.number("printer", "max_accel", 1.0..=100_000.0)?;
        let z_speed = config.number_or("printer", "max_z_velocity", speed, 0.1..=100_000.0)?;
        let z_accel = config.number_or("printer", "max_z_accel", accel, 1.0..=100_000.0)?;
        let e = "extruder";
        let engine = EngineConfig {
            machine: MachineConfig {
                kinematics,
                steppers,
                shapers: [
                    shaper(&config, "shaper_freq_x", "shaper_type_x")?,
                    shaper(&config, "shaper_freq_y", "shaper_type_y")?,
                ],
                pressure_advance: config.number_or(e, "pressure_advance", 0.0, 0.0..=2.0)?,
                pressure_smooth: config
                    .number_or(e, "pressure_advance_smooth_time", 0.04, 0.0..=0.2)?
                    .min(0.05),
            },
            limits: Limits {
                speed,
                accel,
                axis_speed: [
                    speed,
                    speed,
                    z_speed.min(speed),
                    config.number_or(e, "max_extrude_only_velocity", 40.0, 1.0..=500.0)?,
                ],
                axis_accel: [
                    accel,
                    accel,
                    z_accel.min(accel),
                    config.number_or(e, "max_extrude_only_accel", 1000.0, 1.0..=100_000.0)?,
                ],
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
            },
            start: 0.25,
            patience: 0.1,
        };
        let mut engine = engine;
        for (speed, motor) in engine.limits.axis_speed.iter_mut().zip(&steppers) {
            *speed = speed.min(MOST_STEPS / motor.steps_per_mm);
        }
        let start = [0, 1, 2].map(|i| 0.0f32.clamp(min[i], max[i]));
        if Engine::<4>::new(&engine, start).is_none() {
            return Err(wrong("printer", "max_velocity", Why::Clash));
        }

        let (mut heaters, mut sensors) = ([None; 2], [Thermistor::epcos(); 2]);
        if !mill {
            (heaters[0], sensors[0]) = heater(&config, e)?;
            if config.has("heater_bed") {
                (heaters[1], sensors[1]) = heater(&config, "heater_bed")?;
            }
        }
        Ok(Self {
            profile: Profile {
                kind: if mill { Kind::Mill } else { Kind::Printer },
                engine,
                // A head that goes up to find its place does so before it goes
                // across anything.
                home_order: if home[2].at_max { [2, 0, 1] } else { [0, 1, 2] },
                home,
                home_z_over: home_z_over(&config, min, max)?,
                heaters,
                coldest: config.number_or(e, "min_extrude_temp", 170.0, 0.0..=500.0)?,
                lift: 10.0,
                retract: 2.0,
                spindle: match mill {
                    true => config.number("spindle", "max_speed", 1.0..=100_000.0)?,
                    false => 0.0,
                },
            },
            sensors,
            closes,
            nozzle: match mill {
                true => 0.0,
                false => config.number(e, "nozzle_diameter", 0.05..=3.0)?,
            },
            path: config.number_or("home_secure", "filament_path", 100.0, 0.0..=3000.0)?,
        })
    }
}

fn motor(axis: u8, steps_per_mm: f32, reversed: bool) -> StepperConfig {
    StepperConfig {
        steps_per_mm,
        step_bit: 2 * axis,
        dir_bit: 2 * axis + 1,
        reversed,
    }
}

/// Whether a pin's name says that it works the other way round.
fn is_reversed(pin: Option<&str>) -> bool {
    pin.is_some_and(|pin| pin.trim_start_matches(['^', '~']).starts_with('!'))
}

fn stepper(config: &Config<'_>, section: &'static str, axis: u8) -> Result<StepperConfig, Wrong> {
    // Klipper's name for it before 2021.
    let steps_per_mm = if config.get(section, "step_distance").is_some() {
        1.0 / config.number(section, "step_distance", 1e-5..=1.0)?
    } else {
        let turn = config.number(section, "rotation_distance", 0.01..=1000.0)?;
        let steps = config.number_or(section, "full_steps_per_rotation", 200.0, 20.0..=1000.0)?;
        let parts = config.number(section, "microsteps", 1.0..=256.0)?;
        let mut gears = 1.0;
        for pair in config.get(section, "gear_ratio").unwrap_or("").split(',') {
            if pair.trim().is_empty() {
                continue;
            }
            let ratio = pair.split_once(':').and_then(|(a, b)| {
                let (a, b): (f32, f32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                Some(a / b).filter(|ratio| (0.01..=1000.0).contains(ratio))
            });
            gears *= ratio.ok_or(wrong(section, "gear_ratio", Why::Number))?;
        }
        steps * parts * gears / turn
    };
    if !(0.5..=4000.0).contains(&steps_per_mm) {
        return Err(wrong(section, "rotation_distance", Why::Number));
    }
    Ok(motor(
        axis,
        steps_per_mm,
        is_reversed(config.get(section, "dir_pin")),
    ))
}

/// How an axis finds its place, and whether its switch closes when pressed.
fn switch(
    config: &Config<'_>,
    axis: &'static str,
    min: f32,
    max: f32,
) -> Result<(HomeConfig, bool), Wrong> {
    let pin = config.get(axis, "endstop_pin");
    if pin.is_some_and(|pin| pin.contains("virtual_endstop")) {
        return Err(wrong(axis, "endstop_pin", Why::NoSwitch));
    }
    let at = config.number(axis, "position_endstop", -FAR..=FAR)?;
    if !(min..=max).contains(&at) {
        return Err(wrong(axis, "position_endstop", Why::Clash));
    }
    let quarter = (max - min) / 4.0;
    let at_max = match config.get(axis, "homing_positive_dir") {
        Some(yes) => yes.eq_ignore_ascii_case("true"),
        None if at <= min + quarter => false,
        None if at >= max - quarter => true,
        None => return Err(wrong(axis, "position_endstop", Why::Clash)),
    };
    let fast = config.number_or(axis, "homing_speed", 5.0, 0.1..=500.0)?;
    let home = HomeConfig {
        at_max,
        at,
        fast,
        slow: config.number_or(axis, "second_homing_speed", fast / 2.0, 0.05..=500.0)?,
        // It is always touched twice.
        back_off: config
            .number_or(axis, "homing_retract_dist", 5.0, 0.0..=50.0)?
            .max(1.0),
    };
    Ok((home, is_reversed(pin)))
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

fn shaper(config: &Config<'_>, hertz: &'static str, kind: &'static str) -> Result<Shaper, Wrong> {
    let section = "input_shaper";
    let hertz = config.number_or(section, hertz, 0.0, 0.0..=200.0)?;
    if hertz == 0.0 {
        return Ok(Shaper::NONE);
    }
    let name = config
        .get(section, kind)
        .or_else(|| config.get(section, "shaper_type"));
    if hertz < 15.0 {
        return Err(wrong(section, kind, Why::Number));
    }
    match name.unwrap_or("mzv") {
        "zv" => Ok(Shaper::zv(hertz, 0.1)),
        "mzv" => Ok(Shaper::mzv(hertz, 0.1)),
        "ei" => Ok(Shaper::ei(hertz, 0.1)),
        _ => Err(wrong(section, kind, Why::Unsupported)),
    }
}

fn heater(
    config: &Config<'_>,
    section: &'static str,
) -> Result<(Option<HeaterConfig>, Thermistor), Wrong> {
    let bed = section == "heater_bed";
    let max_temp = config.number(section, "max_temp", 30.0..=500.0)?;
    let min_temp = config.number_or(section, "min_temp", 0.0, -50.0..=50.0)?;
    let verify = if bed { Verify::BED } else { Verify::NOZZLE };
    let tuned = config.get(section, "control") == Some("pid");
    let [kp, ki, kd] = if tuned {
        [
            config.number(section, "pid_kp", 0.0..=10_000.0)?,
            config.number(section, "pid_ki", 0.0..=10_000.0)?,
            config.number(section, "pid_kd", 0.0..=100_000.0)?,
        ]
    } else if bed {
        // Only switched on and off until now: gentle ones that do for most beds.
        [54.0, 0.77, 948.0]
    } else {
        return Err(wrong(section, "control", Why::Unsupported));
    };
    let pull_up = config.number_or(section, "pullup_resistor", 4700.0, 100.0..=100_000.0)?;
    let sensor =
        config
            .get(section, "sensor_type")
            .ok_or(wrong(section, "sensor_type", Why::Missing))?;
    let sensor = Thermistor::named(sensor, f64::from(pull_up)).ok_or(wrong(
        section,
        "sensor_type",
        Why::Unsupported,
    ))?;
    let heater = HeaterConfig {
        min_temp,
        max_temp,
        max_power: config.number_or(section, "max_power", 1.0, 0.01..=1.0)?,
        pid_kp: kp,
        pid_ki: ki,
        pid_kd: kd,
        verify,
    };
    Ok((Some(heater), sensor))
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
        let [nozzle, bed] = s.profile.heaters.map(Option::unwrap);
        assert_eq!((nozzle.max_temp, nozzle.pid_kd), (250.0, 108.982));
        assert_eq!((bed.max_temp, bed.verify), (130.0, Verify::BED));
        assert_eq!(s.sensors, [Thermistor::epcos(); 2]);
        assert_eq!(s.profile.home[0].fast, 50.0);
        assert_eq!((s.nozzle, s.closes), (0.4, [false; 3]));
        assert_eq!(s.profile.kind, Kind::Printer);
    }

    fn with(from: &str, to: &str) -> Result<Settings, Wrong> {
        assert!(ENDER.contains(from), "{from}");
        Settings::read(&ENDER.replace(from, to))
    }

    #[test]
    fn says_what_is_wrong() {
        let wrongs = [
            (
                "kinematics: cartesian",
                "kinematics: delta",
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
                "stepper_z",
                "endstop_pin",
                Why::NoSwitch,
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
        assert_eq!(
            with("EPCOS 100K B57560G104F", "PT1000").unwrap_err().why,
            Why::Unsupported
        );
    }

    #[test]
    fn reads_the_finer_points() {
        let s = with(
            "[printer]",
            "[input_shaper]\nshaper_freq_x: 45\nshaper_freq_y: 38.5\nshaper_type: ei\n\
             [safe_z_home]\nhome_xy_position: 110, 110\n[home_secure]\nfilament_path = 420\n[printer]",
        )
        .unwrap();
        assert_eq!(s.profile.engine.machine.shapers[1], Shaper::ei(38.5, 0.1));
        assert_eq!(s.profile.home_z_over, Some([110.0, 110.0]));
        assert_eq!(s.path, 420.0);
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
        // A bed that was only switched on and off.
        let s = with(
            "control: pid\n# tuned for stock hardware with 50",
            "control: watermark\n# tuned for stock hardware with 50",
        )
        .unwrap();
        assert_eq!(s.profile.heaters[1].unwrap().pid_kp, 54.0);
    }

    #[test]
    fn nothing_is_a_machine_too() {
        let nothing = Profile::nothing();
        assert_eq!(nothing.heaters, [None; 2]);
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
