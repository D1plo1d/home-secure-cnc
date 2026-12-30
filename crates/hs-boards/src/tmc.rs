// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2023  Kevin O'Connor <kevin@koconnor.net>
//
// What goes into the registers of what drives a motor, from Klipper's klippy/extras/tmc.py,
// tmc2130.py, tmc2208.py, tmc2209.py, tmc2240.py, tmc5160.py and tmc2660.py (https://www.klipper3d.org),
// rewritten in Rust. `chips.rs` has what is different from chip to chip, taken from there, and
// `tools/klipper/drivers.py compare` sets up made-up ones with both.

use crate::chips::TABLES;
use alloc::vec::Vec;
use hs_cnc::{Config, Drives, Why, Words, Wrong};

/// How a chip is told anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// By four wires.
    Spi,
    /// By four, twenty bits at a time, and nothing can be read back.
    Short,
    /// By one, which it may share with others up to this address.
    Uart(u8),
    /// By either.
    Either(u8),
}

/// What there is to know of a kind of chip.
pub struct Table {
    pub wire: Wire,
    /// Its own clock.
    pub hertz: f32,
    /// The most amperes, or zero if that depends on a resistor.
    pub most: f32,
    /// The addresses of its registers.
    pub registers: &'static [u8],
    /// A field's name, which register it is in, its bits there, and whether it may be negative.
    pub fields: &'static [(&'static str, u8, u32, bool)],
    /// What is in some of them unless somebody says otherwise.
    pub usual: &'static [(&'static str, u32)],
}

/// Klipper's names for them, in the order of its tables.
pub const KINDS: [&str; 7] = [
    "tmc2130", "tmc2208", "tmc2209", "tmc2240", "tmc5160", "tmc2660", "tmc5262",
];

/// A chip that drives a motor, and what it is told.
#[derive(Clone, Debug, PartialEq)]
pub struct Registers {
    /// Which of `TABLES` it is.
    pub kind: u8,
    /// What it is told at first, in this order.
    pub all: Vec<(u8, u32)>,
    /// What it is told before its motor runs until it is stopped, and after that. Only for one
    /// that can feel that, by a pin that it has.
    pub feels: [Vec<(u8, u32)>; 2],
    /// What it is told to feel in the middle of a print that its motor cannot go on, if it is to:
    /// `[crash_detect]`.
    pub crash: Vec<(u8, u32)>,
    /// How much it gives its motor.
    pub power: Power,
}

/// How much a chip gives its motor, and what that goes by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    /// Its resistor, in ohms.
    sense: f64,
    /// Amperes while it runs, and while it holds.
    run: f64,
    hold: f64,
    /// The most.
    most: f64,
    /// How far a 256th of a whole step goes, in millimetres.
    part: f64,
    /// `idle_current_percent` of a TMC2660, which knows of no other power while it holds, as a
    /// share; and whether that is what it gives now.
    idle: f64,
    idles: bool,
}

impl Registers {
    /// Does what a job says, and hands back which registers are others then.
    pub fn change(&mut self, says: Drives) -> Vec<(u8, u32)> {
        let mut out = Vec::new();
        match says {
            Drives::AsSetUp | Drives::Again => {}
            Drives::Amperes([run, hold]) => {
                let most = self.power.most;
                let new =
                    |new: Option<f32>, was: f64| new.map_or(was, |new| f64::from(new).min(most));
                self.power.run = new(run, self.power.run);
                self.power.hold = new(hold, self.power.hold);
                for (name, value) in self.amperes() {
                    self.put(name, value, &mut out);
                }
            }
            Drives::Field(mark, value) => {
                let all = TABLES[usize::from(self.kind)].fields.iter();
                let mut all = all.filter(|field| Words::mark(field.0.as_bytes()) == mark);
                match all.next() {
                    Some((name, ..)) => self.put(name, value as u32, &mut out),
                    None => {
                        let known = crate::dump::field(KINDS[usize::from(self.kind)], mark);
                        if let Some(field) = known {
                            self.put_into("", field, value as u32, &mut out);
                        }
                    }
                }
            }
            Drives::Speed(mark, speed) => {
                let table = &TABLES[usize::from(self.kind)];
                let mut all = table.fields.iter();
                let name = all.find(|field| Words::mark(field.0.as_bytes()) == mark);
                if let Some((name, ..)) = name.filter(|_| table.hertz > 0.0) {
                    let ticks = ticks(table.hertz, self.power.part, speed.into());
                    self.put(name, ticks, &mut out);
                }
            }
        }
        out
    }

    /// Nothing has moved for a while, or something does again. Hands back which registers are
    /// others then.
    pub fn idles(&mut self, idles: bool) -> Vec<(u8, u32)> {
        let mut out = Vec::new();
        if self.power.idle < 1.0 && self.power.idles != idles {
            self.power.idles = idles;
            for (name, value) in self.amperes() {
                self.put(name, value, &mut out);
            }
        }
        out
    }

    /// The fields that say how much it gives its motor.
    fn amperes(&self) -> Vec<(&'static str, u32)> {
        let Power {
            sense, run, hold, ..
        } = self.power;
        match KINDS[usize::from(self.kind)] {
            "tmc2240" => {
                let range = self.get("current_range") as usize;
                let (scale, run, hold) = scaled(full(range, sense), run, hold);
                Vec::from([
                    ("globalscaler", scale),
                    ("ihold", hold as u32),
                    ("irun", run as u32),
                ])
            }
            "tmc5160" => {
                let (scale, run, hold) = scaled(FULL / sense, run, hold);
                Vec::from([
                    ("globalscaler", scale),
                    ("ihold", hold as u32),
                    ("irun", run as u32),
                ])
            }
            "tmc5262" => {
                let ranges = ["current_range", "current_range_scale"].map(|name| self.get(name));
                let (run, hold) = whole_current(whole(ranges, sense), run, hold);
                Vec::from([("ihold", hold), ("irun", run)])
            }
            "tmc2660" => {
                let part = if self.power.idles {
                    self.power.idle
                } else {
                    1.0
                };
                let (fine, run) = short_current(sense, run * part);
                Vec::from([("cs", run as u32), ("vsense", fine.into())])
            }
            _ => {
                let (fine, run, hold) = current(sense, run, hold);
                Vec::from([
                    ("vsense", fine.into()),
                    ("ihold", hold as u32),
                    ("irun", run as u32),
                ])
            }
        }
    }

    /// What is in a register.
    pub fn of(&self, register: u8) -> u32 {
        let is = self.all.iter().find(|(at, _)| *at == register);
        is.map_or(0, |(_, value)| *value)
    }

    /// How often it halves a whole step fewer than 256 times: nought is 256 of them, and eight one.
    pub fn parts(&self) -> u32 {
        self.get("mres").min(8)
    }

    fn field(&self, name: &str) -> Option<(u8, u32)> {
        let table = &TABLES[usize::from(self.kind)];
        let field = table.fields.iter().find(|field| field.0 == name)?;
        Some((table.registers[usize::from(field.1)], field.2))
    }

    fn get(&self, name: &str) -> u32 {
        let Some((register, mask)) = self.field(name) else {
            return 0;
        };
        let is = self.all.iter().find(|(at, _)| *at == register);
        is.map_or(0, |(_, value)| (value & mask) >> mask.trailing_zeros())
    }

    /// Puts it into all that it is told, and what is another then into `out` as well.
    fn put(&mut self, name: &str, value: u32, out: &mut Vec<(u8, u32)>) {
        if let Some(field) = self.field(name) {
            self.put_into(name, field, value, out);
        }
    }

    fn put_into(
        &mut self,
        name: &str,
        (register, mask): (u8, u32),
        value: u32,
        out: &mut Vec<(u8, u32)>,
    ) {
        let value = value << mask.trailing_zeros() & mask;
        // While it feels its end, these are for that.
        if !FEELS.contains(&name) {
            let feels = self.feels.iter_mut().flatten();
            for (_, is) in feels.filter(|(at, _)| *at == register) {
                *is = *is & !mask | value;
            }
            let crash = self.crash.iter_mut().filter(|(at, _)| *at == register);
            for (_, is) in crash.filter(|_| !CRASH.contains(&name)) {
                *is = *is & !mask | value;
            }
        }
        let at = self.all.iter().position(|(at, _)| *at == register);
        let at = at.unwrap_or_else(|| {
            self.all.push((register, 0));
            self.all.len() - 1
        });
        let is = &mut self.all[at].1;
        let new = *is & !mask | value;
        if core::mem::replace(is, new) == new {
            return;
        }
        match out.iter_mut().find(|(at, _)| *at == register) {
            Some(told) => told.1 = new,
            None => out.push((register, new)),
        }
    }
}

/// What besides is another while it feels whether that is held up in a print.
const CRASH: [&str; 2] = ["sgt", "sfilt"];
/// What is another while a chip feels whether its motor is at its end.
const FEELS: [&str; 7] = [
    "tpwmthrs",
    "en_spreadcycle",
    "en_pwm_mode",
    "diag0_stall",
    "diag1_stall",
    "tcoolthrs",
    "thigh",
];

/// The amperes of a TMC5160 at its most, times its resistor.
const FULL: f64 = 0.325 / core::f64::consts::SQRT_2;

/// Those of a TMC2240 in one of its ranges, with a resistor of so many ohms.
fn full(range: usize, resistor: f64) -> f64 {
    [11_750.0, 24_000.0, 36_000.0, 36_000.0][range & 3] / resistor / core::f64::consts::SQRT_2
}

/// Those of a TMC5262, which has two ranges in one.
fn whole([range, scale]: [u32; 2], resistor: f64) -> f64 {
    let peak = 18.0 * f64::from(range + 1) * f64::from(scale + 1) / (4.0 * resistor / 1000.0);
    peak / core::f64::consts::SQRT_2
}

/// `irun` and `ihold` of such a one, of 250.
fn whole_current(full: f64, run: f64, hold: f64) -> (u32, u32) {
    // As Python rounds: of two that are as near it is the even one.
    let is_run = libm::rint(run / full * 250.0).clamp(1.0, 250.0);
    let is_hold = libm::rint(hold.min(run) / run * is_run).clamp(0.0, is_run);
    (is_run as u32, is_hold as u32)
}

/// How long a chip takes for `part` of a step at a speed, as it counts.
fn ticks(hertz: f32, part: f64, speed: f64) -> u32 {
    if speed <= 0.0 {
        return 0xf_ffff;
    }
    (f64::from(hertz) * part / speed + 0.5).min(1_048_575.0) as u32
}

/// How a TMC2660 is told how much: `vsense` and `cs`.
fn short_current(sense: f64, run: f64) -> (bool, i32) {
    let volts = |fine| if fine { 0.165 } else { 0.310 };
    let bits = |fine| {
        let bits = 32.0 * sense * run * core::f64::consts::SQRT_2 / volts(fine);
        ((bits + 0.5) as i32 - 1).clamp(0, 31)
    };
    let amperes = |bits: i32, fine| {
        f64::from(bits + 1) * volts(fine) / (32.0 * sense * core::f64::consts::SQRT_2)
    };
    let fine = bits(true);
    if fine == 31 && amperes(31, true) < run {
        let coarse = bits(false);
        let off = |amperes: f64| libm::fabs(run - amperes);
        if off(amperes(coarse, false)) < off(amperes(31, true)) {
            return (false, coarse);
        }
    }
    (true, fine)
}

/// The section of what drives the motor of this one, and which kind it is.
pub fn section<'a>(config: &Config<'a>, motor: &str) -> Option<(&'a str, usize)> {
    config.sections().find_map(|section| {
        let (kind, of) = section.split_once(' ')?;
        let kind = KINDS.iter().position(|known| *known == kind)?;
        (of.trim() == motor).then_some((section, kind))
    })
}

/// How this kind is told anything.
pub fn wire(kind: usize) -> Wire {
    TABLES[kind].wire
}

/// What has been put into its registers, in the order in which each got its first.
struct Fields {
    table: &'static Table,
    all: Vec<(u8, u32)>,
}

impl Fields {
    fn find(&self, name: &str) -> Option<(u8, u32, bool)> {
        let field = self.table.fields.iter().find(|field| field.0 == name)?;
        Some((self.table.registers[usize::from(field.1)], field.2, field.3))
    }

    fn get(&self, name: &str) -> u32 {
        let Some((register, mask, _)) = self.find(name) else {
            return 0;
        };
        let is = self.all.iter().find(|(at, _)| *at == register);
        is.map_or(0, |(_, value)| (value & mask) >> mask.trailing_zeros())
    }

    /// What its register has in it then. Nothing happens to one that it has not got.
    fn set(&mut self, name: &str, value: u32) -> Option<(u8, u32)> {
        let (register, mask, _) = self.find(name)?;
        let at = self.all.iter().position(|(at, _)| *at == register);
        let at = at.unwrap_or_else(|| {
            self.all.push((register, 0));
            self.all.len() - 1
        });
        let is = &mut self.all[at].1;
        *is = *is & !mask | value << mask.trailing_zeros() & mask;
        Some((register, *is))
    }

    /// Sets it to what the settings say, or to what is usual.
    fn from(
        &mut self,
        config: &Config<'_>,
        [section, known]: [&str; 2],
        name: &str,
        usual: u32,
    ) -> Result<(), Wrong> {
        let known = kind(known);
        let no = wrong(known, "driver_", Why::Number);
        let Some((_, mask, signed)) = self.find(name) else {
            return Ok(());
        };
        let mut key = alloc::string::String::from("driver_");
        key.push_str(name);
        let Some(text) = config.get(section, &key) else {
            self.set(name, usual);
            return Ok(());
        };
        let most = i64::from(mask >> mask.trailing_zeros());
        let number = match text.strip_prefix("0x") {
            Some(text) => i64::from_str_radix(text, 16).ok(),
            None => text.parse::<i64>().ok(),
        };
        let value = if most == 1 {
            Some(i64::from(config.is_yes(section, &key)))
        } else if signed {
            number.filter(|value| (-(most / 2 + 1)..=most / 2).contains(value))
        } else {
            number.filter(|value| (0..=most).contains(value))
        };
        self.set(name, value.ok_or(no)? as u32);
        Ok(())
    }
}

fn kind(known: &str) -> &'static str {
    KINDS.into_iter().find(|kind| *kind == known).unwrap_or("")
}

fn wrong(section: &'static str, key: &'static str, why: Why) -> Wrong {
    Wrong { section, key, why }
}

/// `cs`, for so many amperes through a resistor of so many ohms.
fn bits(sense: f64, amperes: f64, fine: bool) -> i32 {
    let volts = if fine { 0.18 } else { 0.32 };
    let bits = 32.0 * (sense + 0.020) * amperes * core::f64::consts::SQRT_2 / volts;
    ((bits + 0.5) as i32 - 1).clamp(0, 31)
}

fn amperes(sense: f64, bits: i32, fine: bool) -> f64 {
    let volts = if fine { 0.18 } else { 0.32 };
    f64::from(bits + 1) * volts / (32.0 * (sense + 0.020) * core::f64::consts::SQRT_2)
}

/// How a TMC2130 and its kin are told how much: `vsense`, `irun` and `ihold`.
fn current(sense: f64, run: f64, hold: f64) -> (bool, i32, i32) {
    let mut fine = true;
    let mut bits_run = bits(sense, run, true);
    if bits_run == 31 {
        let most = amperes(sense, 31, true);
        let coarse = bits(sense, run, false);
        let other = amperes(sense, coarse, false);
        if most < run && libm::fabs(run - other) < libm::fabs(run - most) {
            (fine, bits_run) = (false, coarse);
        }
    }
    (fine, bits_run, bits(sense, hold.min(run), fine))
}

/// The same for those that have a scale for all of it, which reaches as far as `full` amperes:
/// `globalscaler`, `irun` and `ihold`.
fn scaled(full: f64, run: f64, hold: f64) -> (u32, i32, i32) {
    let scale = ((run * 256.0 / full + 0.5) as u32).max(32);
    let scale = if scale >= 256 { 0 } else { scale };
    let of = if scale == 0 { 256.0 } else { f64::from(scale) };
    let bits = |amperes: f64| {
        let bits = amperes * 256.0 * 32.0 / (of * full) - 1.0 + 0.5;
        (bits as i32).clamp(0, 31)
    };
    (scale, bits(run), bits(hold.min(run)))
}

/// The rest of what a TMC5262 is told, which is much the same whatever anybody says, and its chopper last.
fn whole_one(
    config: &Config<'_>,
    here: [&str; 2],
    mut fields: Fields,
    at: usize,
    power: Power,
) -> Result<Registers, Wrong> {
    for (name, value) in [
        ("en_pwm_mode", 0),
        ("tpwmthrs", 0),
        ("tcoolthrs", 0),
        ("thigh", 0),
        ("do0_error", 0),
        ("do0_scope_en", 0),
        ("clock_divider", 15),
        ("clk_sys_sel", 1),
        ("clk_fsm_ena", 1),
        ("step_dir", 1),
    ] {
        fields.set(name, value);
    }
    let is_later =
        |name: &str| ["iholddelay", "irundelay", "tpowerdown", "slope_control"].contains(&name);
    let is_table = |name: &str| {
        fields
            .table
            .usual
            .iter()
            .take_while(|(name, _)| *name != "offset_sin90")
            .any(|(it, _)| *it == name)
    };
    let rest: Vec<_> = fields
        .table
        .usual
        .iter()
        .filter(|(name, _)| !is_table(name) && *name != "offset_sin90")
        .collect();
    for (name, usual) in rest.iter().filter(|(name, _)| !is_later(name)) {
        fields.from(config, here, name, *usual)?;
    }
    fields.set("sgt", 0);
    for (name, usual) in rest.iter().filter(|(name, _)| is_later(name)) {
        fields.from(config, here, name, *usual)?;
    }
    let chopper = fields.find("toff").map(|(register, ..)| register);
    let chopper = fields.all.iter().position(|(at, _)| Some(*at) == chopper);
    if let Some(chopper) = chopper {
        let last = fields.all.remove(chopper);
        fields.all.push(last);
    }
    Ok(Registers {
        kind: at as u8,
        all: fields.all,
        feels: [Vec::new(), Vec::new()],
        crash: Vec::new(),
        power,
    })
}

/// Reads what a chip is told, whose section and kind these are: [`section`]. Its motor makes
/// `microsteps` of each step, and so many of those for a millimetre.
pub fn read(
    config: &Config<'_>,
    (section, at): (&str, usize),
    microsteps: u32,
    steps_per_mm: f64,
) -> Result<Registers, Wrong> {
    let known = KINDS[at];
    let table = &TABLES[at];
    let mut fields = Fields {
        table,
        all: Vec::new(),
    };
    let by_wire = match table.wire {
        Wire::Uart(_) => true,
        Wire::Spi | Wire::Short => false,
        Wire::Either(_) => config.get(section, "uart_pin").is_some(),
    };
    if matches!(table.wire, Wire::Uart(_)) {
        fields.set("pdn_disable", 1);
        if known == "tmc2209" {
            // Several on one wire do not talk at the same time then.
            fields.set("senddelay", 2);
        }
    }
    let or = |key, usual, range| config.number_in(section, known, key, usual, range);
    // Its resistor, and how much it can do.
    let (sense, most) = match known {
        "tmc2240" => {
            let resistor = f64::from(or("rref", 12_000.0, 12_000.0..=60_000.0)?);
            (resistor, 36_000.0 / resistor / core::f64::consts::SQRT_2)
        }
        "tmc5262" => {
            let resistor = f64::from(or("rref", 12_000.0, 10_000.0..=14_000.0)?);
            (resistor, whole([3, 3], resistor))
        }
        "tmc2660" => {
            if config.get(section, "sense_resistor").is_none() {
                return Err(wrong(known, "sense_resistor", Why::Missing));
            }
            let resistor = or("sense_resistor", 0.05, 0.001..=10.0)?;
            (f64::from(resistor), f64::from(table.most))
        }
        "tmc5160" => (
            f64::from(or("sense_resistor", 0.075, 0.001..=10.0)?),
            f64::from(table.most),
        ),
        _ => (
            f64::from(or("sense_resistor", 0.110, 0.001..=10.0)?),
            f64::from(table.most),
        ),
    };
    let range = f32::MIN_POSITIVE..=most as f32;
    if config.get(section, "run_current").is_none() {
        return Err(wrong(known, "run_current", Why::Missing));
    }
    let exact = |key: &'static str, usual: f64| -> Result<f64, Wrong> {
        or(key, usual as f32, range.clone())?;
        let value = config.get(section, key).and_then(|text| text.parse().ok());
        Ok(value.unwrap_or(usual))
    };
    let (run, hold) = (exact("run_current", 0.0)?, exact("hold_current", most)?);
    let idle = match known {
        "tmc2660" => or("idle_current_percent", 100.0, 0.0..=100.0)?,
        _ => 100.0,
    };
    // The registers get their first in this order.
    let put = |fields: &mut Fields, run: i32, hold: i32| {
        fields.set("ihold", hold as u32);
        fields.set("irun", run as u32);
    };
    match known {
        "tmc2240" => {
            let full = |range: usize| full(range, sense);
            let range = (0..4).find(|range| run <= full(*range)).unwrap_or(3);
            fields.set("current_range", range as u32);
            let (scale, run, hold) = scaled(full(range), run, hold);
            fields.set("globalscaler", scale);
            put(&mut fields, run, hold);
        }
        "tmc5160" => {
            let (scale, run, hold) = scaled(FULL / sense, run, hold);
            fields.set("globalscaler", scale);
            put(&mut fields, run, hold);
        }
        "tmc5262" => {
            // The least of both that is enough: first of the finer one.
            let mut all = [[0, 0], [0, 1], [0, 2], [0, 3], [1, 3], [2, 3]].into_iter();
            let ranges = all.find(|ranges| run <= whole(*ranges, sense));
            let ranges = ranges.unwrap_or([3, 3]);
            fields.set("current_range", ranges[0]);
            fields.set("current_range_scale", ranges[1]);
            let (run, hold) = whole_current(whole(ranges, sense), run, hold);
            fields.set("irun", run);
            fields.set("ihold", hold);
        }
        "tmc2660" => {
            let (fine, run) = short_current(sense, run);
            fields.set("sdoff", 0);
            fields.set("cs", run as u32);
            fields.set("vsense", fine.into());
        }
        _ => {
            let (fine, run, hold) = current(sense, run, hold);
            fields.set("vsense", fine.into());
            put(&mut fields, run, hold);
        }
    }
    let parts = 8 - microsteps.trailing_zeros();
    fields.set("mres", parts);
    let smooth = config.get(section, "interpolate").is_none();
    let smooth = smooth || config.is_yes(section, "interpolate");
    fields.set("intpol", smooth.into());
    if by_wire {
        fields.set("mstep_reg_select", 1);
    }
    let here = [section, known];
    let is_table = |name: &str| {
        ["mslut", "w0", "w1", "w2", "w3", "x1", "x2", "x3", "start_"]
            .iter()
            .any(|kind| name.starts_with(kind))
    };
    for (name, usual) in table.usual.iter().filter(|(name, _)| is_table(name)) {
        fields.from(config, here, name, *usual)?;
    }
    if matches!(known, "tmc2240" | "tmc5262") {
        fields.from(config, here, "offset_sin90", 0)?;
    }
    if known == "tmc5262" {
        return whole_one(
            config,
            here,
            fields,
            at,
            Power {
                sense,
                run,
                hold,
                most,
                part: 1.0 / steps_per_mm / f64::from(1u32 << parts),
                idle: 1.0,
                idles: false,
            },
        );
    }
    // How long it takes for a 256th of a whole step at a speed.
    let part = 1.0 / steps_per_mm / f64::from(1u32 << parts);
    let at_speed = |key: &'static str, usual: u32| -> Result<(bool, u32), Wrong> {
        let Some(_) = config.get(section, key) else {
            return Ok((false, usual));
        };
        let speed = f64::from(or(key, 0.0, 0.0..=1e9)?);
        Ok((true, ticks(table.hertz, part, speed)))
    };
    let (quiet, below) = at_speed("stealthchop_threshold", 0xf_ffff)?;
    fields.set("tpwmthrs", below);
    fields.set("en_pwm_mode", quiet.into());
    fields.set("en_spreadcycle", (!quiet).into());
    for (name, key) in [
        ("tcoolthrs", "coolstep_threshold"),
        ("thigh", "high_velocity_threshold"),
    ] {
        if !matches!(known, "tmc2208" | "tmc2660") && fields.find(name).is_some() {
            let (_, ticks) = at_speed(key, 0)?;
            fields.set(name, ticks);
        }
    }
    for (name, usual) in table.usual.iter().filter(|(name, _)| !is_table(name)) {
        fields.from(config, here, name, *usual)?;
    }
    if known == "tmc2660" && fields.get("chm") == 0 && fields.get("hstrt") + fields.get("hend") > 15
    {
        return Err(wrong(known, "driver_", Why::Clash));
    }
    let all = fields.all.clone();
    // What Klipper calls a virtual endstop.
    let pin = match fields.find("diag0_stall") {
        Some(_) if config.get(section, "diag0_pin").is_some() => "diag0_stall",
        Some(_) => "diag1_stall",
        None => "",
    };
    let mut before: Vec<(&str, u32)> = Vec::new();
    let mut set = |name: &'static str, value: u32, fields: &mut Fields| {
        before.push((name, fields.get(name)));
        fields.set(name, value)
    };
    let mut told: Vec<(u8, u32)> = Vec::new();
    let tell = |told: &mut Vec<(u8, u32)>, is: Option<(u8, u32)>| {
        let Some((register, value)) = is else { return };
        match told.iter_mut().find(|(at, _)| *at == register) {
            Some(told) => told.1 = value,
            None => told.push((register, value)),
        }
    };
    if fields.find("en_pwm_mode").is_none() {
        // These feel it only while they are quiet, and the others only while they are not,
        tell(&mut told, set("tpwmthrs", 0, &mut fields));
        tell(&mut told, set("en_spreadcycle", 0, &mut fields));
    } else if fields.get("sg4_thrs") != 0 {
        // but for one that has both ways of it.
        tell(&mut told, set("en_pwm_mode", 1, &mut fields));
        tell(&mut told, set("tpwmthrs", 0, &mut fields));
        tell(&mut told, set(pin, 1, &mut fields));
    } else {
        tell(&mut told, set("en_pwm_mode", 0, &mut fields));
        tell(&mut told, set(pin, 1, &mut fields));
    }
    if fields.get("tcoolthrs") == 0 {
        tell(&mut told, set("tcoolthrs", 0xf_ffff, &mut fields));
    }
    if fields.find("thigh").is_some() {
        tell(&mut told, set("thigh", 0, &mut fields));
    }
    let mut after = Vec::new();
    for (name, value) in before {
        let is = fields.set(name, value);
        tell(&mut after, is);
    }
    // It is not to feel that as easily as at its end, and as soon as it does, not on average.
    let mut crash = Vec::new();
    let of = section.split_once(' ').map_or("", |(_, of)| of.trim());
    let is_its = |name: &&str| name.strip_prefix("crash_detect ").map(str::trim) == Some(of);
    if let Some(here) = config.sections().find(is_its) {
        const S: &str = "crash_detect";
        if fields.find("sgt").is_none() {
            return Err(wrong(S, "crash_sgt", Why::Unsupported));
        }
        let usual = [fields.get("sgt"), fields.get("sfilt")];
        let least = config.number_in(here, S, "crash_sgt", 2.0, -64.0..=63.0)? as i32;
        crash = told.clone();
        fields.set("sfilt", 0);
        tell(&mut crash, fields.set("sgt", least as u32 & 0x7f));
        fields.set("sfilt", usual[1]);
        let is = fields.set("sgt", usual[0]);
        tell(&mut told, is);
        tell(&mut after, is);
    }
    let feels = match known {
        "tmc2208" | "tmc2660" => [Vec::new(), Vec::new()],
        _ => [told, after],
    };
    Ok(Registers {
        kind: at as u8,
        all,
        feels,
        crash,
        power: Power {
            sense,
            run,
            hold,
            most,
            part,
            idle: f64::from(idle) / 100.0,
            idles: false,
        },
    })
}
