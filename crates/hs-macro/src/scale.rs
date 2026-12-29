// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2024-2025  Gareth Farrington <gareth@waves.ky>
//
// What is asked, said and worked out here is Klipper's, from klippy/extras/load_cell.py and
// load_cell_probe.py (https://www.klipper3d.org), rewritten in Rust.

//! Load cells: how much is on them (`LOAD_CELL_READ`), what that is at rest (`LOAD_CELL_TARE`),
//! finding out what they count for a gram (`LOAD_CELL_CALIBRATE`), and whether they are well.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{Gathered, Got, Stands, Told, Want};

use crate::ask::Asks;
use crate::value::{Error, Value, fail};
use crate::{Macros, told};

/// What a chip with 24 bits says at most.
const MOST: f64 = 8_388_607.0;

/// What is known of a load cell.
#[derive(Clone, Debug, Default)]
pub(crate) struct Scale {
    section: String,
    per_gram: Option<f64>,
    /// What it counted at rest as that was found out, and what it does now as far as anybody knows.
    reference: Option<f64>,
    rest: Option<f64>,
    /// The same as the probe has made it out for itself last.
    felt: Option<f32>,
    is_inverted: bool,
}

/// What somebody is in the middle of: `LOAD_CELL_CALIBRATE`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Weighing {
    which: usize,
    rest: Option<f64>,
    per_gram: Option<f64>,
}

/// What is wanted of a load cell.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Weighs {
    Tare,
    Read,
    Look,
    /// For [`Weighing`]: with nothing on it, and with so many grams.
    Empty,
    Loaded(f64),
}

fn percent(counts: f64) -> f64 {
    counts / MOST * 100.0
}

impl Scale {
    fn grams(&self, counts: f64) -> Option<f64> {
        let (per_gram, rest, _) = (self.per_gram?, self.rest?, self.reference?);
        let sign = if self.is_inverted { -1.0 } else { 1.0 };
        Some(sign * (counts - rest) / per_gram)
    }

    fn name(&self) -> &str {
        self.section
            .split_ascii_whitespace()
            .last()
            .unwrap_or_default()
    }
}

/// All that a machine has.
pub(crate) fn scales(text: &str) -> Vec<Scale> {
    let config = hs_cnc::Config::new(text);
    let all = hs_cnc::scales(&config).map(|section| {
        let number = |key| config.get(section, key).and_then(|n| n.trim().parse().ok());
        let reference = number("reference_tare_counts");
        Scale {
            section: section.into(),
            per_gram: number("counts_per_gram"),
            reference,
            rest: reference,
            felt: None,
            is_inverted: config.get(section, "sensor_orientation").map(str::trim)
                == Some("inverted"),
        }
    });
    all.collect()
}

impl Macros {
    /// The probe has made out anew how it stands at rest.
    pub(crate) fn hear_scales(&mut self, stands: &Stands) {
        for (scale, weight) in self.scales.iter_mut().zip(&stands.weights) {
            let felt = Some(weight.rest).filter(|rest| *rest != 0.0);
            if felt.is_some() && felt != scale.felt {
                (scale.felt, scale.rest) = (felt, felt.map(f64::from));
            }
        }
    }

    /// What `printer["load_cell name"]` is, or what of that is the probe's.
    pub(crate) fn scale_shown(&self, name: &str) -> Option<Vec<(Value, Value)>> {
        let which = self.scales.iter().position(|scale| scale.section == name)?;
        let scale = &self.scales[which];
        let weight = self.seen.as_ref().map(|seen| seen.weights[which]);
        let weight = weight.unwrap_or(hs_cnc::Weight::NONE);
        let mut out = Vec::new();
        let mut put = |name: &str, value| out.push((Value::text(name), value));
        if weight.hertz > 0.0
            && let [Some(now), Some(a), Some(b)] = weight.counts.map(|n| scale.grams(n.into()))
        {
            let short = |grams: f64| Value::Float(libm::rint(grams * 10.0) / 10.0);
            put("force_g", short(now));
            put("min_force_g", short(a.min(b)));
            put("max_force_g", short(a.max(b)));
        }
        let whole = |is: Option<f64>| is.map_or(Value::None, |is| Value::Int(is as i64));
        let is_known = scale.per_gram.is_some() && scale.reference.is_some();
        put("is_calibrated", Value::Bool(is_known));
        let per_gram = scale.per_gram.map_or(Value::None, Value::Float);
        put("counts_per_gram", per_gram);
        put("reference_tare_counts", whole(scale.reference));
        put("tare_counts", whole(scale.rest));
        put("errors", Value::Int(weight.errors[0].into()));
        put("overflows", Value::Int(weight.errors[1].into()));
        put("sample_rate", Value::Float(weight.hertz.into()));
        Some(out)
    }

    /// The load cell that a line is about.
    fn scale_of(&self, line: &str) -> Result<usize, Error> {
        let named = told(line, "LOAD_CELL").ok();
        let is_it = |scale: &Scale| match &named {
            Some(name) => scale.name() == *name,
            None => !scale.section.contains(' '),
        };
        match self.scales.iter().position(is_it) {
            Some(which) => Ok(which),
            None => {
                let name = named.as_deref().unwrap_or("None");
                fail(format!("The value '{name}' is not valid for LOAD_CELL"))
            }
        }
    }

    /// Has it say what is on it, for a second.
    fn weigh(&mut self, which: usize, what: Weighs, stands: &Stands) -> Result<(), Error> {
        let weight = stands.weights[which];
        if weight.hertz == 0.0 {
            return fail("No samples returned from sensor!");
        }
        let want = match what {
            Weighs::Look => Want::Weigh(which as u8, 1, 10.0),
            _ => Want::Weigh(which as u8, weight.hertz as u32, 0.0),
        };
        self.asks(want, Asks::Weighs(which, what));
        Ok(())
    }

    /// Does what one of these commands says.
    pub(crate) fn see_to_scale(
        &mut self,
        name: &str,
        line: &str,
        stands: &Stands,
    ) -> Result<(), Error> {
        match name {
            "LOAD_CELL_TARE" => self.weigh(self.scale_of(line)?, Weighs::Tare, stands),
            "LOAD_CELL_READ" => self.weigh(self.scale_of(line)?, Weighs::Read, stands),
            "LOAD_CELL_DIAGNOSTIC" => {
                let which = self.scale_of(line)?;
                self.says.say("Collecting load cell data for 10 seconds...");
                self.weigh(which, Weighs::Look, stands)
            }
            "LOAD_CELL_CALIBRATE" => {
                let which = self.scale_of(line)?;
                if self.weighing.is_some() {
                    return fail("Already Calibrating a Load Cell. Use ABORT to quit.");
                }
                self.is_free()?;
                self.weighing = Some(Weighing {
                    which,
                    rest: None,
                    per_gram: None,
                });
                for text in [
                    "Starting load cell calibration.",
                    "1.) Remove all load and run TARE.",
                    "2.) Apply a known load, run CALIBRATE GRAMS=nnn.",
                    "Complete calibration with the ACCEPT command.",
                    "Use the ABORT command to quit.",
                ] {
                    self.says.say(text);
                }
                Ok(())
            }
            "LOAD_CELL_TEST_TAP" => {
                if !self.has(hs_cnc::LOAD_CELL) {
                    return fail(format!("Unknown command:\"{name}\""));
                }
                let or = |key: &str, usual: f64, range: core::ops::RangeInclusive<f64>| {
                    let Ok(said) = told(line, key) else {
                        return Ok(usual);
                    };
                    let is = said.trim().parse::<f64>().ok();
                    let is = is.filter(|is| range.contains(is));
                    is.ok_or_else(|| Error(format!("{key} is out of range")))
                };
                let taps = or("TAPS", 3.0, 1.0..=10.0)? as u8;
                let long = or("TIMEOUT", 30.0, 1.0..=120.0)? as f32;
                self.says.say(&format!("Tap the load cell {taps} times:"));
                self.asks(Want::Tap(long), Asks::Taps(taps, taps, long));
                Ok(())
            }
            _ => self.weigh_on(name, line, stands),
        }
    }

    /// `LOAD_CELL_CALIBRATE` goes on.
    fn weigh_on(&mut self, name: &str, line: &str, stands: &Stands) -> Result<(), Error> {
        let Some(now) = self.weighing else {
            return fail(format!("Unknown command:\"{name}\""));
        };
        match name {
            "TARE" => self.weigh(now.which, Weighs::Empty, stands),
            "CALIBRATE" => {
                if now.rest.is_none() {
                    self.says.say("You must use TARE first.");
                    return Ok(());
                }
                let grams = told(line, "GRAMS")?.trim().parse::<f64>().ok();
                let Some(grams) = grams.filter(|grams| (50.0..=25_000.0).contains(grams)) else {
                    return fail("GRAMS has to be from 50 to 25000");
                };
                self.weigh(now.which, Weighs::Loaded(grams), stands)
            }
            "ACCEPT" => {
                self.weighing = None;
                let (Some(rest), Some(per_gram)) = (now.rest, now.per_gram) else {
                    self.says.say("Calibration process is incomplete, aborting");
                    return Ok(());
                };
                let scale = &mut self.scales[now.which];
                (scale.per_gram, scale.reference) = (Some(per_gram), Some(libm::trunc(rest)));
                scale.rest = scale.reference;
                let section = scale.section.clone();
                for text in [
                    "Load cell calibration settings:".to_string(),
                    format!("counts_per_gram: {per_gram:.6}"),
                    format!("reference_tare_counts: {}", rest as i64),
                    "SAVE_CONFIG writes that down".into(),
                ] {
                    self.says.say(&text);
                }
                self.finds(&section, "counts_per_gram", format!("{per_gram:.5}"));
                let rest = format!("{}", rest as i64);
                self.finds(&section, "reference_tare_counts", rest);
                Ok(())
            }
            _ => {
                self.weighing = None;
                self.says.say("Load cell calibration aborted");
                Ok(())
            }
        }
    }

    /// Somebody has tapped it, or has not.
    pub(crate) fn has_tapped(
        &mut self,
        [left, all]: [u8; 2],
        long: f32,
        stands: &Stands,
    ) -> Result<(), Error> {
        if stands.told != Told::Got(Got::Yes) {
            return fail("Test timeout out");
        }
        self.says.say("Tap Detected!");
        if left <= 1 {
            self.says
                .say(&format!("Test complete, {all} taps detected"));
            return Ok(());
        }
        // For a finger to be gone.
        self.then("G4 P200".into());
        self.asks_after(Want::Tap(long), Asks::Taps(left - 1, all, long));
        Ok(())
    }

    /// It has said what is on it.
    pub(crate) fn has_weighed(
        &mut self,
        which: usize,
        what: Weighs,
        stands: &Stands,
    ) -> Result<(), Error> {
        let Told::Got(Got::Weighed(all)) = stands.told else {
            return fail("No samples returned from sensor!");
        };
        if let Weighs::Look = what {
            self.tells_health(&all);
            return Ok(());
        }
        let wrong = all.errors[0] + all.errors[1];
        if wrong > 0 {
            return fail(format!("Sensor reported {wrong} errors while sampling"));
        }
        if all.full > 0 {
            return fail("Some samples are saturated (+/-100%)");
        }
        let counts = f64::from(all.average);
        let share = percent(counts);
        let whole = counts as i64;
        match what {
            Weighs::Tare => {
                self.scales[which].rest = Some(libm::trunc(counts));
                self.says
                    .say(&format!("Load cell tare value: {share:.2}% ({whole})"));
            }
            Weighs::Read => {
                let text = match self.scales[which].grams(counts) {
                    Some(grams) => format!("{grams:.1}g ({share:.2}%)"),
                    None => format!("---.-g ({share:.2}%)"),
                };
                self.says.say(&text);
            }
            Weighs::Empty => {
                let Some(now) = &mut self.weighing else {
                    return Ok(());
                };
                (now.rest, now.per_gram) = (Some(counts), None);
                self.says
                    .say(&format!("Load cell tare value: {share:.2}% ({whole})"));
                if share > 2.0 {
                    self.says.say(
                        "WARNING: tare value is more than 2% away from 0! The load cell's range \
                         will be impacted. Check for external force on the load cell.",
                    );
                }
                self.says.say(
                    "Now apply a known force to the load cell and enter the force value with: \
                     CALIBRATE GRAMS=nnn",
                );
            }
            Weighs::Loaded(grams) => {
                let Some(Weighing {
                    rest: Some(rest), ..
                }) = self.weighing
                else {
                    return Ok(());
                };
                let per_gram = libm::trunc(rest - counts).abs() / grams;
                let most = libm::trunc((MOST - rest.abs()) / per_gram) / 1000.0;
                self.says.say(&format!(
                    "Calibration value: {share:.2}% ({whole}), Counts/gram: {per_gram:.5}, Total \
                     capacity: +/- {most:.2}Kg"
                ));
                if counts == rest {
                    return fail(
                        "ERROR: Tare and Calibration readings are the same! Check wiring and \
                         validate sensor with READ_LOAD_CELL command.",
                    );
                }
                if (share - percent(rest)).abs() < 1.0 {
                    return fail(
                        "ERROR: Tare and Calibration readings are less than 1% different! Use more \
                         force when calibrating or a higher sensor gain.",
                    );
                }
                if per_gram < 1.0 {
                    return fail("Invalid counts per gram value");
                }
                if let Some(now) = &mut self.weighing {
                    now.per_gram = Some(per_gram);
                }
                if most < 1.0 {
                    self.says.say(
                        "WARNING: Load cell capacity is less than 1kg! Check wiring and consider \
                         using a lower sensor gain.",
                    );
                }
                if most > 25.0 {
                    self.says.say(
                        "WARNING: Load cell capacity is more than 25Kg! Check wiring and consider \
                         using a higher sensor gain.",
                    );
                }
                self.says.say("Accept calibration with the ACCEPT command.");
            }
            Weighs::Look => {}
        }
        Ok(())
    }

    /// `LOAD_CELL_DIAGNOSTIC`.
    fn tells_health(&mut self, all: &Gathered) {
        let [errors, lost] = all.errors;
        let first = match errors + lost {
            0 => "Sensor reported no errors".into(),
            _ => format!("Sensor reported errors: {errors} errors, {lost} overflows"),
        };
        let [low, high] = [all.least, all.most].map(|counts| percent(counts.into()));
        let differ = match all.differ {
            999 => "999 or more".into(),
            differ => format!("{differ}"),
        };
        for text in [
            first,
            format!("Samples Collected: {}", all.count),
            format!(
                "Measured samples per second: {:.1}, configured: {:.1}",
                all.hertz[0], all.hertz[1]
            ),
            format!(
                "Good samples: {}, Saturated samples: {}, Unique values: {differ}",
                all.count - all.full,
                all.full
            ),
            format!("Sample range: [{low:.2}% to {high:.2}%]"),
            format!("Sample range / sensor capacity: {:.5}%", (high - low) / 2.0),
        ] {
            self.says.say(&text);
        }
    }
}
