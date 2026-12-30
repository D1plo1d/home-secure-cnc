// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2026  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2020-2025  Dmitry Butyugin <dmbutyugin@google.com>
//
// What these commands say is as Klipper's klippy/extras/tmc.py, query_adc.py, mcp4018.py, smart_effector.py,
// ldc1612.py, adxl345.py and resonance_tester.py have it (https://www.klipper3d.org), rewritten in Rust.

//! Looking into what a machine is made of: what is in the registers of its motors' drivers, what its
//! sensors read, how hard a coil is driven, and what accelerometers say as nothing moves.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{Config, Got, PinSays, Shook, Stands, Thermistor, Told, Want};

use crate::ask::Asks;
use crate::printer::Printer;
use crate::value::{Error, Value, fail};
use crate::{Macros, eval::Sees, told};

/// What falls gets faster by that, in mm/s² for each second.
const FALLS: f64 = 9806.65;

/// What there is to be looked at.
#[derive(Clone, Debug, Default)]
pub(crate) struct Known {
    shakers: Vec<Shaker>,
    /// What says how much motors get, and what all of that is called.
    pots: Vec<(String, f64)>,
    /// The sections with a sensor that is a resistor or the like, which this one is made out by, and buttons that
    /// share a wire: what Klipper calls that, and which of [`hs_cnc::Profile::buttons`] it is.
    sensors: Vec<(String, Thermistor)>,
    buttons: Vec<(String, u8)>,
    pub angles: Vec<crate::angle::Sensor>,
}

/// An accelerometer.
#[derive(Clone, Debug)]
struct Shaker {
    section: String,
    /// Which axes `[resonance_tester]` has it for.
    axes: String,
    /// What it says of X, Y and Z, and how much one of its steps is, in mm/s².
    map: [(usize, f64); 3],
}

/// `DUMP_TMC`, one register after the other.
#[derive(Clone, Debug)]
pub(crate) struct Dump {
    kind: String,
    motor: String,
    /// The one that is wanted now of all, and whether the others are not.
    at: usize,
    alone: bool,
    /// Those that the chip cannot be asked for come first.
    asks: bool,
    said: String,
}

/// What each step of an accelerometer is, in mm/s²: Klipper's.
fn steps(kind: &str) -> [f64; 3] {
    match kind {
        "adxl345" => [0.003_774 * FALLS, 0.003_774 * FALLS, 0.003_906 * FALLS],
        "lis2dw" => [9.80665 * 1.952 / 4.0; 3],
        "lis3dh" => [9.80665 * 11.718 / 16.0; 3],
        "mpu9250" => [FALLS / 4096.0; 3],
        _ => [FALLS / 2048.0; 3],
    }
}

/// Which of an accelerometer's three each of X, Y and Z is, and how much a step of that is.
fn map(config: &Config<'_>, section: &str, kind: &str) -> Result<[(usize, f64); 3], Error> {
    let steps = steps(kind);
    let mut out = [0, 1, 2].map(|i| (i, steps[i]));
    if config.get(section, "axes_map").is_none() {
        return Ok(out);
    }
    let mut pieces = config.pieces(section, "axes_map");
    for to in &mut out {
        let piece = pieces.next().unwrap_or("").trim();
        let (sign, name) = match piece.strip_prefix('-') {
            Some(name) => (-1.0, name),
            None => (1.0, piece),
        };
        let at = ["x", "y", "z"].iter().position(|is| *is == name);
        let Some(at) = at else {
            return fail(format!("[{section}]: Invalid axes_map parameter"));
        };
        *to = (at, sign * steps[at]);
    }
    match pieces.next() {
        None => Ok(out),
        Some(_) => fail(format!("[{section}]: Invalid axes_map parameter")),
    }
}

/// What a `printer.cfg` has of all that.
pub(crate) fn known(text: &str) -> Result<Known, Error> {
    let config = Config::new(text);
    let mut out = Known {
        angles: crate::angle::sensors(&config),
        ..Known::default()
    };
    for section in hs_cnc::accelerometers(&config) {
        let kind = section.split_whitespace().next().unwrap_or("");
        let of = |key| config.get("resonance_tester", key).map(str::trim);
        let own = [of("accel_chip_x"), of("accel_chip_y"), of("accel_chip_z")];
        let own = match own[0] {
            None => [of("accel_chip"), of("accel_chip"), own[2]],
            Some(_) => own,
        };
        let axes = "xyz".chars().zip(own);
        let axes = axes.filter(|(_, name)| *name == Some(section));
        out.shakers.push(Shaker {
            section: section.into(),
            axes: axes.map(|(axis, _)| axis).collect(),
            map: map(&config, section, kind)?,
        });
    }
    for section in hs_cnc::digipots(&config) {
        let scale = config
            .get(section, "scale")
            .and_then(|is| is.trim().parse().ok());
        let name = section.split_whitespace().nth(1).unwrap_or("");
        out.pots.push((name.into(), scale.unwrap_or(1.0)));
    }
    for section in config.sections() {
        if config.get(section, "sensor_pin").is_some()
            && let Some(sensor) = hs_cnc::thermistor_of(&config, section)
        {
            out.sensors.push((section.into(), sensor));
        }
    }
    let buttons = config
        .sections()
        .filter(|it| it.starts_with("gcode_button "));
    for (i, section) in buttons.enumerate() {
        if config.get(section, "analog_range").is_some() {
            let name = format!("adc_button:{}", config.get(section, "pin").unwrap_or(""));
            if !out.buttons.iter().any(|(known, _)| *known == name) {
                out.buttons.push((name, i as u8));
            }
        }
    }
    Ok(out)
}

/// A number with or without `0x`.
pub(crate) fn whole(line: &str, key: &str, most: u32) -> Result<u32, Error> {
    let said = told(line, key)?;
    let is = match said.trim().to_lowercase().strip_prefix("0x") {
        Some(digits) => u32::from_str_radix(digits, 16).ok(),
        None => said.trim().parse().ok(),
    };
    match is.filter(|is| *is <= most) {
        Some(is) => Ok(is),
        None => fail(format!("Error on '{line}': unable to parse {said}")),
    }
}

impl Macros {
    /// Whether that is one of these commands, and this machine has what it is about. If so, it is seen to.
    pub(crate) fn looks_into(
        &mut self,
        name: &str,
        line: &str,
        stands: &Stands,
    ) -> Result<bool, Error> {
        match name {
            "DUMP_TMC" => self.dumps(line)?,
            "QUERY_ADC" => self.reads(line, stands)?,
            _ if self.has("stock_tool_offset_sensor") && self.finds_nozzle(name, line)? => {}
            _ if self.has("corexy_home_refine") && self.homes_precisely(name, line)? => {}
            "SET_DIGIPOT" if !self.known.pots.is_empty() => {
                let digipot = told(line, "DIGIPOT")?;
                let which = self.known.pots.iter().position(|(is, _)| *is == digipot);
                let Some(which) = which else {
                    return fail(format!("The value '{digipot}' is not valid for DIGIPOT"));
                };
                let scale = self.known.pots[which].1;
                let wiper = told(line, "WIPER")?.trim().parse::<f64>().ok();
                let Some(wiper) = wiper.filter(|is| (0.0..=scale).contains(is)) else {
                    return fail(format!("WIPER must be between 0 and {scale}"));
                };
                let to = (wiper * 127.0 / scale + 0.5) as u8;
                let said = format!("New value for DIGIPOT = {digipot}, wiper = {wiper:.2}");
                self.asks(Want::Pot(which as u8, to), Asks::Does(said));
            }
            "BLTOUCH_DEBUG" | "BLTOUCH_STORE" if self.has("bltouch") => {
                let names = PinSays::ALL.map(|(name, _)| name);
                let lines = |all: &[&str]| -> String {
                    let at = |name: &&str| names.iter().position(|is| is == name).unwrap_or(0);
                    let all = all.iter().map(|name| format!("TELL_PIN SAYS={}", at(name)));
                    all.collect::<Vec<_>>().join("\n")
                };
                if name == "BLTOUCH_DEBUG" {
                    let what = told(line, "COMMAND").unwrap_or_default();
                    if !names.contains(&&*what) {
                        let mut all = names;
                        all.sort_unstable();
                        let said = format!("BLTouch commands: {}", all.join(", "));
                        self.says.say(&said);
                        return Ok(true);
                    }
                    let said = format!("Sending BLTOUCH_DEBUG COMMAND={what}");
                    self.says.say(&said);
                    self.then(lines(&[&what]));
                } else {
                    let mode = told(line, "MODE").unwrap_or_default();
                    let mode_set = match &*mode {
                        "5V" => "set_5V_output_mode",
                        "OD" => "set_OD_output_mode",
                        _ => {
                            self.says.say("BLTouch output modes: 5V, OD");
                            return Ok(true);
                        }
                    };
                    let said = format!("Storing BLTouch output mode: {mode}");
                    self.says.say(&said);
                    let all = [
                        "pin_down",
                        mode_set,
                        "output_mode_store",
                        mode_set,
                        "pin_up",
                    ];
                    self.then(lines(&all));
                }
            }
            "SET_SMART_EFFECTOR" | "RESET_SMART_EFFECTOR" if self.has("smart_effector") => {
                self.sets_effector(name, line)?;
            }
            "LDC_CALIBRATE_DRIVE_CURRENT" => {
                let chip = told(line, "CHIP")?;
                let mut all = self.sections.iter().map(|section| &*section.name);
                let is_it = |name: &&str| {
                    name.starts_with("probe_eddy_current ")
                        && name.split_whitespace().last() == Some(&*chip)
                };
                let Some(section) = all.find(is_it).map(ToString::to_string) else {
                    return fail(format!("The value '{chip}' is not valid for CHIP"));
                };
                self.asks(Want::Current, Asks::Current(section));
            }
            "ACCELEROMETER_QUERY" => {
                let which = self.shaker(line)?;
                self.asks(Want::Shakes(which as u8, 1.0), Asks::Shakes(which, None));
            }
            "ACCELEROMETER_DEBUG_READ" => {
                let which = self.shaker(line)? as u8;
                let register = whole(line, "REG", 127)? as u8;
                self.asks(Want::Shaker(which, register, None), Asks::Shaker(None));
            }
            "ACCELEROMETER_DEBUG_WRITE" => {
                let which = self.shaker(line)? as u8;
                let (register, to) = (
                    whole(line, "REG", 127)? as u8,
                    whole(line, "VAL", 255)? as u8,
                );
                let then = Asks::Shaker(Some(to));
                self.asks(Want::Shaker(which, register, Some(to)), then);
            }
            "SHAPER_CALIBRATE" | "TEST_RESONANCES"
                if self.known.shakers.iter().any(|it| !it.axes.is_empty()) =>
            {
                self.shakes(name == "TEST_RESONANCES", line)?;
            }
            "MEASURE_AXES_NOISE" if self.known.shakers.iter().any(|it| !it.axes.is_empty()) => {
                let long = match told(line, "MEAS_TIME") {
                    Err(_) => 2.0,
                    Ok(said) => match said.trim().parse::<f32>() {
                        Ok(long) if long > 0.0 && long <= 60.0 => long,
                        _ => return fail("MEAS_TIME must be above 0 and at most 60"),
                    },
                };
                self.measures(0, long);
            }
            _ => return self.angles(name, line),
        }
        Ok(true)
    }

    /// `SHAPER_CALIBRATE`, `TEST_RESONANCES`: the controller has the head shaken, and knows accelerometers only by
    /// their numbers.
    fn shakes(&mut self, tests: bool, line: &str) -> Result<(), Error> {
        let mut out = String::from("SHAKE_HEAD");
        let mut add = |key: &str, value: &str| {
            out += &format!(" {key}={value}");
        };
        let axis = told(line, "AXIS")
            .ok()
            .map(|axis| axis.trim().to_lowercase());
        match axis.as_deref() {
            None if !tests => {}
            None => return fail(format!("Error on '{line}': missing AXIS")),
            Some(axis @ ("x" | "y" | "z")) => add("AXIS", &axis.to_uppercase()),
            Some(axis) if !tests => return fail(format!("Unsupported axis '{axis}'")),
            Some(axis) => {
                let parts: Vec<&str> = axis.split(',').collect();
                if !(2..=3).contains(&parts.len()) {
                    return fail(format!("Invalid format of axis '{axis}'"));
                }
                let mut along = [0.0; 3];
                for (to, part) in along.iter_mut().zip(parts) {
                    *to = match part.trim().parse::<f64>() {
                        Ok(part) if part.is_finite() => part,
                        _ => return fail(format!("Unable to parse axis direction '{axis}'")),
                    };
                }
                let long = libm::sqrt(along.iter().map(|part| part * part).sum());
                if long < 1e-6 {
                    return fail(format!("Unable to parse axis direction '{axis}'"));
                }
                for (key, part) in ["X", "Y", "Z"].into_iter().zip(along) {
                    add(key, &format!("{:.6}", part / long));
                }
            }
        }
        if let Ok(chips) = told(line, "CHIPS") {
            let mut all = 0;
            for name in chips.split(',').map(str::trim) {
                let is_it = |it: &Shaker| it.section == name;
                match self.known.shakers.iter().position(is_it) {
                    Some(which) if which < 8 => all |= 1 << which,
                    _ => return fail(format!("Name '{name}' is not valid for CHIPS parameter")),
                }
            }
            add("CHIPS", &format!("{all}"));
        }
        let is_name = |name: &str| {
            let all = name.chars().filter(|c| !matches!(c, '-' | '_'));
            !name.is_empty() && { all }.all(char::is_alphanumeric)
        };
        if told(line, "NAME").is_ok_and(|name| !is_name(&name)) {
            return fail("Invalid NAME parameter");
        }
        if tests {
            add("TEST", "1");
            if let Ok(point) = told(line, "POINT") {
                let numbers = point.split(',').map(|part| part.trim().parse::<f32>().ok());
                let numbers: Option<Vec<f32>> = numbers.collect();
                let Some([x, y, z]) = numbers.as_deref() else {
                    return fail("Invalid POINT parameter, must be 'x,y,z'");
                };
                for (key, at) in [("AT_X", x), ("AT_Y", y), ("AT_Z", z)] {
                    add(key, &format!("{at}"));
                }
            }
            let output = told(line, "OUTPUT").unwrap_or_else(|_| "resonances".into());
            for output in output.to_lowercase().split(',') {
                match output {
                    "resonances" => {}
                    "raw_data" => {
                        return fail("There is no place for raw_data here, only resonances");
                    }
                    _ => {
                        return fail(format!(
                            "Unsupported output '{output}', only 'resonances' and 'raw_data' are supported"
                        ));
                    }
                }
            }
        }
        for key in [
            "FREQ_START",
            "FREQ_END",
            "ACCEL_PER_HZ",
            "HZ_PER_SEC",
            "SWEEPING_ACCEL",
            "SWEEPING_PERIOD",
            "MAX_SMOOTHING",
            "INPUT_SHAPING",
        ] {
            if let Ok(value) = told(line, key) {
                add(key, value.trim());
            }
        }
        self.then(out);
        Ok(())
    }

    /// The next accelerometer that `[resonance_tester]` has, from this one on.
    fn measures(&mut self, from: usize, long: f32) {
        let mut all = self.known.shakers.iter().enumerate().skip(from);
        if let Some((which, _)) = all.find(|(_, it)| !it.axes.is_empty()) {
            let want = Want::Shakes(which as u8, long);
            self.asks_after(want, Asks::Shakes(which, Some(long)));
        }
    }

    /// The accelerometer that a line is about.
    fn shaker(&self, line: &str) -> Result<usize, Error> {
        let named = told(line, "CHIP").ok();
        let is_it = |it: &Shaker| match &named {
            Some(name) => it.section.split_whitespace().last() == Some(name),
            None => !it.section.contains(' '),
        };
        match self.known.shakers.iter().position(is_it) {
            Some(which) => Ok(which),
            None => {
                let name = named.as_deref().unwrap_or("None");
                fail(format!("The value '{name}' is not valid for CHIP"))
            }
        }
    }

    /// `SET_SMART_EFFECTOR`, `RESET_SMART_EFFECTOR`.
    fn sets_effector(&mut self, name: &str, line: &str) -> Result<(), Error> {
        let mut sections = self.sections.iter();
        let section = sections.find(|section| section.name == "smart_effector");
        let has_pin = section.is_some_and(|it| it.get("control_pin").is_some());
        if name.starts_with("RESET") {
            if !has_pin {
                return fail(format!("Unknown command:\"{name}\""));
            }
            let said = "SmartEffector sensitivity was reset".to_string();
            self.asks(Want::Effector(None), Asks::Does(said));
            return Ok(());
        }
        let number = |key: &str, now: f64| match told(line, key) {
            Err(_) => Ok(now),
            Ok(said) => match said.trim().parse::<f64>() {
                Ok(is) if is >= 0.0 => Ok(is),
                _ => fail(format!("{key} must have minimum of 0.0")),
            },
        };
        let sensitivity = match told(line, "SENSITIVITY") {
            Err(_) => None,
            Ok(_) => Some(whole(line, "SENSITIVITY", 255)?),
        };
        if sensitivity.is_some() && !has_pin {
            return fail("control_pin must be set in [smart_effector] for sensitivity programming");
        }
        let usual = |key: &str, usual: f64| {
            let is = section.and_then(|section| section.get(key));
            is.and_then(|is| is.trim().parse().ok()).unwrap_or(usual)
        };
        let now = self.effector;
        let accel = number("ACCEL", now[0].unwrap_or(usual("probe_accel", 0.0)))?;
        let rests = number(
            "RECOVERY_TIME",
            now[1].unwrap_or(usual("recovery_time", 0.4)),
        )?;
        self.effector = [Some(accel), Some(rests)];
        let mut said = String::from("SmartEffector:\n");
        if let Some(is) = sensitivity {
            said += &format!("sensitivity: {is}\n");
        }
        said += &match accel > 0.0 {
            true => format!("probing accelartion: {accel:.3}\n"),
            false => "probing acceleration control disabled\n".into(),
        };
        said += &match rests > 0.0 {
            true => format!("probe recovery time: {rests:.3}"),
            false => "probe recovery time disabled".into(),
        };
        let sets = format!("SET_PROBE_REST ACCEL={accel} TIME={rests}");
        match sensitivity {
            None => {
                self.says.say(&said);
                self.then(sets);
            }
            Some(_) => {
                self.then(sets);
                self.asks(
                    Want::Effector(sensitivity.map(|is| is as u8)),
                    Asks::Does(said),
                );
            }
        }
        Ok(())
    }

    /// `QUERY_ADC`.
    fn reads(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        let name = told(line, "NAME").unwrap_or_default();
        let ohms = match told(line, "PULLUP") {
            Err(_) => None,
            Ok(said) => match said.trim().parse::<f64>() {
                Ok(ohms) if ohms > 0.0 => Some(ohms),
                _ => return fail("PULLUP must be above 0.0"),
            },
        };
        let button = self.known.buttons.iter().find(|(is, _)| *is == name);
        if let Some((_, button)) = button {
            self.asks(Want::Share(*button), Asks::Reads(name, ohms));
            return Ok(());
        }
        let sensor = self.known.sensors.iter().find(|(is, _)| *is == name);
        let Some((_, sensor)) = sensor else {
            let sensors = self.known.sensors.iter().map(|(name, _)| name);
            let buttons = self.known.buttons.iter().map(|(name, _)| name);
            let mut all: Vec<&String> = sensors.chain(buttons).collect();
            all.sort();
            let all: Vec<String> = all.iter().map(|name| format!("\"{name}\"")).collect();
            let said = format!("Available ADC objects: {}", all.join(", "));
            self.says.say_all(&said);
            return Ok(());
        };
        let sees = Printer {
            macros: self,
            stands,
            said: Default::default(),
        };
        let is = sees.number(&name, "temperature");
        let share = is.map(|warm| f64::from(sensor.share_at(warm as f32)));
        self.has_read(&name, share.unwrap_or(0.0), ohms);
        Ok(())
    }

    fn has_read(&mut self, name: &str, share: f64, ohms: Option<f64>) {
        let when = f64::from(self.now) / 1000.0;
        let mut said = format!("ADC object \"{name}\" has value {share:.6} (timestamp {when:.3})");
        if let Some(ohms) = ohms {
            let part = share.clamp(0.00001, 0.99999);
            let is = ohms * part / (1.0 - part);
            said += &format!("\n resistance {is:.3} (with {ohms:.0} pullup)");
        }
        self.says.say(&said);
    }

    /// `DUMP_TMC`.
    fn dumps(&mut self, line: &str) -> Result<(), Error> {
        let motor = told(line, "STEPPER")?;
        let mut all = self.sections.iter();
        let kind = all.find_map(|section| {
            let (kind, of) = section.name.split_once(' ')?;
            let is_it = hs_boards::KINDS.contains(&kind)
                && (of.trim() == motor || of.split_whitespace().last() == Some(&*motor));
            is_it.then(|| kind.to_string())
        });
        let Some(kind) = kind else {
            return fail(format!("The value '{motor}' is not valid for STEPPER"));
        };
        let mut dump = Dump {
            kind,
            motor,
            at: 0,
            alone: false,
            asks: false,
            said: "========== Write-only registers ==========".into(),
        };
        if let Ok(name) = told(line, "REGISTER") {
            let name = name.to_uppercase();
            let mut all = hs_boards::shows(&dump.kind);
            let is_it = |it: &hs_boards::Shows<'_>| {
                it.name == name || name == "IOIN" && it.name.starts_with("IOIN@")
            };
            let Some(at) = all.position(|it| is_it(&it)) else {
                return fail(format!("Unknown register name '{name}'"));
            };
            let is_asked = hs_boards::shows(&dump.kind).nth(at);
            dump.asks = is_asked.is_some_and(|it| it.is_asked);
            (dump.at, dump.alone, dump.said) = (at, true, String::new());
            if !dump.asks {
                // It is looked for among all that it was told.
                dump.at = 0;
                dump.said = name;
            }
        }
        self.dumps_on(dump);
        Ok(())
    }

    /// Asks for the next register, or says all of it.
    fn dumps_on(&mut self, mut dump: Dump) {
        let want = if dump.asks {
            let mut all = hs_boards::shows(&dump.kind).filter(|it| it.is_asked);
            // Two of them are one, which says itself which it is.
            let next = all.nth(dump.at);
            if next.is_some_and(|next| next.name == "IOIN@TMC220x") {
                dump.at += 1;
            }
            let mut all = hs_boards::shows(&dump.kind).filter(|it| it.is_asked);
            match all.nth(dump.at) {
                Some(next) => Want::Register(0, next.at),
                None => return self.says.say_all(&dump.said),
            }
        } else {
            Want::Written(0, dump.at as u8)
        };
        let motor = dump.motor.clone();
        self.asks_of(want, Asks::Dumps(dump.into()), &motor);
    }

    fn has_dumped(&mut self, mut dump: Dump, got: Got) -> Result<(), Error> {
        let mut all = hs_boards::shows(&dump.kind);
        if dump.asks {
            let Got::Holds(_, value) = got else {
                return fail(format!("Unable to read tmc '{}'", dump.motor));
            };
            let is = all.filter(|it| it.is_asked).nth(dump.at);
            let line = is.map_or(String::new(), |is| is.says(value));
            if dump.alone {
                self.says.say_all(&line);
                return Ok(());
            }
            dump.said += "\n";
            dump.said += &line;
            dump.at += 1;
            self.dumps_on(dump);
            return Ok(());
        }
        match got {
            Got::Holds(at, value) => {
                let is = all.find(|it| !it.is_asked && it.at == at);
                if let Some(is) = is {
                    if dump.alone && is.name == dump.said {
                        self.says.say_all(&is.says(value));
                        return Ok(());
                    }
                    if !dump.alone {
                        dump.said += "\n";
                        dump.said += &is.says(value);
                    }
                }
                dump.at += 1;
            }
            _ if dump.alone => {
                return fail(format!("Unknown register name '{}'", dump.said));
            }
            _ => {
                (dump.asks, dump.at) = (true, 0);
                dump.said += "\n========== Queried registers ==========";
            }
        }
        self.dumps_on(dump);
        Ok(())
    }

    /// A board has done or found out what one of these commands wanted.
    pub(crate) fn has_looked(&mut self, asked: Asks, stands: &Stands) -> Result<(), Error> {
        let got = match stands.told {
            Told::Got(got) => got,
            _ => Got::Nothing,
        };
        match (asked, got) {
            (Asks::Dumps(dump), got) => return self.has_dumped(*dump, got),
            (Asks::Angle(asked), got) => return self.has_angled(asked, got),
            (Asks::Homes(now), got) => return self.precise_on(now, got, stands),
            (Asks::Tells(_), Got::Word(_)) => {}
            (Asks::Tells(why), _) => return fail(why),
            (Asks::Does(said), Got::Yes) => self.says.say(&said),
            (Asks::Does(_), _) => return fail("The board did not do it"),
            (Asks::Reads(name, ohms), Got::Is(share)) => {
                self.has_read(&name, share.into(), ohms);
            }
            (Asks::Reads(name, _), _) => return fail(format!("'{name}' has not been read yet")),
            (Asks::Current(section), Got::Is(is)) => {
                self.says.say(&format!(
                    "{section}: reg_drive_current: {is}\n\
                     The SAVE_CONFIG command will update the printer config file\n\
                     with the above and restart the printer."
                ));
                self.finds(&section, "reg_drive_current", format!("{is}"));
            }
            (Asks::Current(_), _) => return fail("The coil does not answer"),
            (Asks::Shaker(None), Got::Holds(at, is)) => {
                let said = format!("Accelerometer REG[{at:#x}] = {is:#x}");
                self.says.say(&said);
            }
            (Asks::Shaker(Some(to)), Got::Holds(_, is)) if is == u32::from(to) => {}
            (Asks::Shaker(_), _) => {
                return fail("Failed to read or set an accelerometer register");
            }
            (Asks::Shakes(which, long), Got::Shook(shook)) if shook.count > 0 => {
                self.has_shaken(which, long, &shook);
            }
            (Asks::Shakes(..), _) => return fail("No accelerometer measurements found"),
            // If it says nothing there is nothing to be found, and that is seen then.
            (Asks::Listens, _) => {}
            (Asks::Finds(sweep), got) => return self.has_found_nozzle(&sweep, got),
            _ => {}
        }
        Ok(())
    }

    fn has_shaken(&mut self, which: usize, long: Option<f32>, shook: &Shook) {
        let shaker = &self.known.shakers[which];
        let Some(long) = long else {
            let [x, y, z] = shaker.map.map(|(i, step)| f64::from(shook.last[i]) * step);
            let said = format!("accelerometer values (x, y, z): {x:.6}, {y:.6}, {z:.6}");
            return self.says.say(&said);
        };
        // What it strays by is spread over all frequencies up to half of how often it measures.
        let most = f64::from(shook.count) / f64::from(long) / 2.0;
        let [x, y, z] = shaker.map.map(|(i, step)| {
            let strays = f64::from(shook.strays[i]) * step;
            strays * strays / most
        });
        let said = format!(
            "Axes noise for {}-axis accelerometer: {x:.6} (x), {y:.6} (y), {z:.6} (z)",
            shaker.axes
        );
        self.says.say(&said);
        self.measures(which + 1, long);
    }
}

impl Printer<'_> {
    /// A number of something that it is made of.
    pub(crate) fn number(&self, name: &str, of: &str) -> Option<f64> {
        let Value::Dict(pairs) = self.object(name)? else {
            return None;
        };
        let is = crate::value::find(&pairs.borrow(), &Value::text(of)).cloned()?;
        match is {
            Value::Float(is) => Some(is),
            Value::Int(is) => Some(is as f64),
            _ => None,
        }
    }
}
