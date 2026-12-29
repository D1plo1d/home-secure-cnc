// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021-2026  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2024  Eric Callahan <arksine.code@gmail.com>
//
// What is done, asked, said and worked out here is Klipper's, from
// klippy/extras/probe_eddy_current.py and temperature_probe.py (https://www.klipper3d.org),
// rewritten in Rust.

//! Finding out what a coil that feels the bed does: how fast it swings at which height
//! (`PROBE_EDDY_CURRENT_CALIBRATE`), what that comes to as it gets warm
//! (`TEMPERATURE_PROBE_CALIBRATE`), and by how much it slows down as the nozzle touches
//! (`PROBE_EDDY_CURRENT_TAP_CALIBRATE`).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{Stands, Status, Tapped, Told};

use crate::hand::Guide;
use crate::value::{Error, fail};
use crate::{Macros, told};

/// How high it is looked at, and how far apart, in millimetres.
const HEIGHTS: usize = 101;
const APART: f64 = 0.04;
/// It begins so far above where the nozzle touches.
const FIRST: f64 = 0.05;
/// It always comes down to a place, from so much above.
const ABOVE: f64 = 0.5;
/// The heights at which it is looked at again and again as it gets warm, and how far apart.
const WARMED: usize = 9;
const WARMED_APART: f64 = 0.5;

/// What is being found out just now.
#[derive(Clone, Debug)]
pub(crate) enum Coil {
    /// How fast it swings at which height. Where the nozzle touches, how fast to go, what was seen,
    /// each as the machine has told it, and how warm it was as that began.
    Curve(f64, f64, Vec<[f64; 3]>, Option<f64>),
    /// The same at a few heights, for how warm it is now.
    Warm(f64, Vec<(f64, f64)>),
    /// What the last touch came to: only to say so.
    Tapped,
    /// The same, to try again with what that says.
    Refine(String),
    /// A touch with so much to stop for.
    Taps(f64, bool),
}

/// `TEMPERATURE_PROBE_CALIBRATE`, all the time that it takes.
#[derive(Clone, Debug)]
pub(crate) struct Drift {
    /// Until it is so warm, with so many degrees in between, and how often that is.
    target: f64,
    step: f64,
    count: usize,
    /// Where the nozzle is as somebody is asked.
    start: [f64; 2],
    /// How warm it was, and how fast it swung at each height.
    seen: Vec<(f64, Vec<f64>)>,
    /// It is looked at again as soon as it is so warm.
    next: Option<f64>,
    /// Where it waits for that.
    waits: f64,
    /// What `MANUAL_METHOD=tap` and the like said.
    says: String,
}

/// The best curve through these: `a`, `b` and `c` of `a + b x + c x²`.
fn curve(all: impl Iterator<Item = (f64, f64)> + Clone) -> Option<[f64; 3]> {
    let count = all.clone().count() as f64;
    // Seen from the middle, where numbers are small.
    let base = all.clone().map(|(x, _)| x).sum::<f64>() / count;
    let mut sums = [0.0; 5];
    let mut to = [0.0; 3];
    for (x, y) in all {
        let mut power = 1.0;
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum += power;
            if let Some(to) = to.get_mut(i) {
                *to += power * y;
            }
            power *= x - base;
        }
    }
    let mut by = [0, 1, 2].map(|i| [sums[i], sums[i + 1], sums[i + 2]]);
    for i in 0..3 {
        let most = (i..3).max_by(|a, b| by[*a][i].abs().total_cmp(&by[*b][i].abs()))?;
        by.swap(i, most);
        to.swap(i, most);
        if by[i][i].abs() < 1e-9 {
            return None;
        }
        for row in 0..3 {
            if row != i {
                let share = by[row][i] / by[i][i];
                let from = by[i];
                for (is, from) in by[row].iter_mut().zip(from) {
                    *is -= share * from;
                }
                to[row] -= share * to[i];
            }
        }
    }
    let [a, b, c] = [0, 1, 2].map(|i| to[i] / by[i][i]);
    Some([a - b * base + c * base * base, b - 2.0 * c * base, c])
}

impl Macros {
    /// The section of the coil, and its own name.
    pub(crate) fn coil(&self) -> Option<(&str, &str)> {
        let mut all = self.sections.iter().map(|section| &*section.name);
        all.find_map(|name| {
            let own = name.strip_prefix(hs_cnc::EDDY)?;
            own.starts_with(' ').then_some((name, own.trim()))
        })
    }

    /// Its section, if a command is about that.
    fn coil_of(&self, line: &str, key: &str) -> Result<String, Error> {
        let Some((section, own)) = self.coil() else {
            return fail(format!("Unknown command:\"{line}\""));
        };
        match told(line, key) {
            Ok(name) if name != own => fail(format!("The value '{name}' is not valid for {key}")),
            _ => Ok(section.into()),
        }
    }

    /// How high it is for how fast it swings, as that is written down.
    fn known_curve(&self) -> Vec<(f64, f64)> {
        let section = self.coil().map_or("", |(section, _)| section);
        let section = self.sections.iter().find(|s| s.name == section);
        let said = section.and_then(|section| section.get("calibrate"));
        let pairs = said.unwrap_or("").split([',', '\n']);
        pairs
            .filter_map(|pair| {
                let (z, hertz) = pair.split_once(':')?;
                Some((z.trim().parse().ok()?, hertz.trim().parse().ok()?))
            })
            .collect()
    }

    fn keep_curve(&mut self, section: &str, all: &[(f64, f64)]) {
        let mut text = String::new();
        for (i, (z, hertz)) in all.iter().enumerate() {
            text += match i % 3 {
                0 => "\n  ",
                _ => "",
            };
            text += &format!("{z:.6}:{hertz:.3}");
            if i + 1 < all.len() {
                text.push(',');
            }
        }
        self.says
            .say("How fast it swings at which height: SAVE_CONFIG writes that down");
        self.finds(section, "calibrate", text);
    }

    /// `Z_OFFSET_APPLY_PROBE` with such a probe.
    pub(crate) fn keep_coil(&mut self, line: &str, offset: f64) {
        let Some((section, _)) = self.coil() else {
            return;
        };
        let section = section.to_string();
        if told(line, "METHOD").is_ok_and(|how| how.eq_ignore_ascii_case("tap")) {
            let was = self.number(&section, "tap_z_offset").unwrap_or(0.0);
            return self.will_be(&section, "tap_z_offset", was - offset);
        }
        let mut all = self.known_curve();
        all.iter_mut().for_each(|(z, _)| *z -= offset);
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.keep_curve(&section, &all);
    }

    /// How warm it is, if something says so.
    fn coil_warm(&self, extras: &[[f32; 3]]) -> Option<f64> {
        let name = format!("temperature_probe {}", self.coil()?.1);
        let sections = self.sections.iter().map(|section| &*section.name);
        let things = sections.filter(|name| hs_cnc::is_extra(name).is_some());
        let at = things.into_iter().position(|thing| thing == name)?;
        Some(extras.get(at)?[0].into())
    }

    /// Does what one of these commands says.
    pub(crate) fn see_to_coil(
        &mut self,
        name: &str,
        line: &str,
        stands: &Stands,
    ) -> Result<(), Error> {
        match name {
            "PROBE_EDDY_CURRENT_CALIBRATE" => {
                self.coil_of(line, "CHIP")?;
                let speed = told(line, "PROBE_SPEED").unwrap_or("5".into());
                let speed = speed.trim().parse().ok().filter(|speed| *speed > 0.0);
                let Some(speed) = speed else {
                    return fail("PROBE_SPEED is no speed");
                };
                // Z may home by what is to be found out.
                self.lent = stands.homed == [true, true, false];
                let first = if self.lent {
                    "TAKE_HEIGHT KNOWN=1\nM400"
                } else {
                    "M400"
                };
                self.asks_height_after(line, crate::hand::Of::Curve(speed), first.into())
            }
            "PROBE_EDDY_CURRENT_TAP_CALIBRATE" => {
                self.coil_of(line, "CHIP")?;
                self.is_free()?;
                let near = self.known_curve();
                let slope = curve(near.into_iter().filter(|(z, _)| *z <= 0.75));
                let more = line[name.len()..].to_string();
                match told(line, "TAP").ok().as_deref() {
                    None => {
                        match slope {
                            Some([a, b, c]) => {
                                let says = format!("Calibration: f={a:.3} s={b:.3} q={c:.3}");
                                self.says.say(&says);
                            }
                            None => self.says.say("Main calibration data not available."),
                        }
                        self.guide = Some(Guide::Coil(Coil::Tapped));
                        self.then("TELL_TAP\nGUIDE_ON".into());
                    }
                    Some("guess") => {
                        self.refined = None;
                        let Some([_, slope, _]) = slope else {
                            return fail("Must complete PROBE_EDDY_CURRENT_CALIBRATE first");
                        };
                        self.tries_tap(slope * -0.15, 1, &more, false);
                    }
                    Some("refine") => {
                        self.refined = None;
                        self.guide = Some(Guide::Coil(Coil::Refine(more)));
                        self.then("TELL_TAP\nGUIDE_ON".into());
                    }
                    Some("verify") => {
                        let Some(refined) = self.refined else {
                            return fail("Must complete valid 'refine' step first");
                        };
                        self.tries_tap(refined, 5, &more, true);
                    }
                    Some(_) => return fail("Please provide a valid TAP parameter"),
                }
                Ok(())
            }
            "TEMPERATURE_PROBE_CALIBRATE" => self.warms_up(line, stands),
            "TEMPERATURE_PROBE_NEXT" => self.next_warm(),
            "TEMPERATURE_PROBE_COMPLETE" => {
                self.is_free()?;
                match &self.drift {
                    Some(drift) => {
                        let enough = drift.seen.len() >= 3;
                        self.ends_drift(enough);
                        Ok(())
                    }
                    None => fail(format!("Unknown command:\"{name}\"")),
                }
            }
            _ => fail(format!("Unknown command:\"{name}\"")),
        }
    }

    fn tries_tap(&mut self, most: f64, samples: u8, more: &str, keeps: bool) {
        // What it was told for that itself comes first, and the first counts.
        self.says.say(&format!(
            "Tap probing with TAP_THRESHOLD={most:.3} SAMPLES={samples}"
        ));
        self.guide = Some(Guide::Coil(Coil::Taps(most, keeps)));
        self.then(format!(
            "PROBE METHOD=tap TAP_THRESHOLD={most:.3} SAMPLES={samples}{more}\nGUIDE_ON"
        ));
    }

    /// How a tap came out, as Klipper says it.
    fn tells_tap(&mut self, tap: &Tapped) {
        if *tap == Tapped::default() {
            return self.says.say("Run tap probe for last tap analysis.");
        }
        let [below, slope, bends] = tap.slopes;
        for text in [
            format!(
                "Last tap: z={:.6} f={:.3} s={slope:.3} q={bends:.3}",
                tap.at, tap.hertz
            ),
            format!("  depress_dist={:.6} depress_slope={below:.3}", tap.pushed),
            format!("  contact_slope_delta={:.3}", below - slope),
        ] {
            self.says.say(&text);
        }
        if !tap.is_right {
            self.says.say("Warning! Last tap did not succeed.");
        }
    }

    /// The nozzle touches the bed so high up, and it is now to be seen how fast it swings at which
    /// height.
    pub(crate) fn begins_curve(&mut self, [x, y, z]: [f64; 3], speed: f64, stands: &Stands) {
        let off = self.probe().map_or([0.0; 3], |(_, off)| off);
        let lines = format!(
            "GO_BY_HAND Z={:.6} SPEED={speed}\nGO_BY_HAND X={:.4} Y={:.4} SPEED={speed}\n\
             GO_BY_HAND Z={:.6} SPEED={speed}\n",
            z + 5.0,
            x - off[0],
            y - off[1],
            z + FIRST
        );
        let warm = self.coil_warm(&stands.extras);
        let seen = Vec::with_capacity(HEIGHTS);
        self.guide = Some(Guide::Coil(Coil::Curve(z, speed, seen, warm)));
        self.then(lines + &Self::hears(z + FIRST, speed));
    }

    /// Lines that have it heard there.
    fn hears(at: f64, speed: f64) -> String {
        format!(
            "GO_BY_HAND Z={:.6} SPEED={speed}\nGO_BY_HAND Z={at:.6} SPEED={speed}\nHEAR_COIL\nGUIDE_ON",
            at + ABOVE
        )
    }

    /// The machine has got to where the last lines took it.
    pub(crate) fn coil_on(&mut self, coil: Coil, stands: &Stands) -> Result<(), Error> {
        let heard = match stands.told {
            Told::Heard(heard) => Some(heard.map(f64::from)),
            _ => None,
        };
        match coil {
            Coil::Curve(zero, speed, mut seen, warm) => {
                let Some(heard) = heard else {
                    return fail("Failed calibration - incomplete sensor data");
                };
                seen.push(heard);
                if seen.len() < HEIGHTS {
                    let next = zero + FIRST + seen.len() as f64 * APART;
                    self.guide = Some(Guide::Coil(Coil::Curve(zero, speed, seen, warm)));
                    self.then(Self::hears(next, speed));
                    return Ok(());
                }
                let is = self.coil_warm(&stands.extras);
                if let (Some(was), Some(is), Some((_, own))) = (warm, is, self.coil()) {
                    let section = format!("temperature_probe {own}");
                    let warm = (was + is) / 2.0;
                    self.says.say(&format!(
                        "{section}: Z Calibration Temperature set to {warm:.2}. SAVE_CONFIG writes \
                         that down"
                    ));
                    self.finds(&section, "calibration_temp", format!("{warm:.6}"));
                }
                self.found_curve(zero, &seen)
            }
            Coil::Warm(zero, mut seen) => {
                let (Some([_, hertz, _]), Some(warm)) = (heard, self.coil_warm(&stands.extras))
                else {
                    self.ends_drift(false);
                    return Ok(());
                };
                seen.push((warm, hertz));
                if seen.len() < WARMED {
                    let next = zero + FIRST + seen.len() as f64 * WARMED_APART;
                    let speed = self.speeds()[0];
                    self.guide = Some(Guide::Coil(Coil::Warm(zero, seen)));
                    self.then(Self::hears(next, speed));
                    return Ok(());
                }
                self.has_warm(zero, &seen);
                Ok(())
            }
            Coil::Tapped => {
                let Told::Tapped(tap) = stands.told else {
                    return Ok(());
                };
                self.tells_tap(&tap);
                Ok(())
            }
            Coil::Refine(more) => {
                let tap = match stands.told {
                    Told::Tapped(tap) if tap.is_right => tap,
                    _ => return fail("Must complete valid 'tap' probe first"),
                };
                let differs = f64::from(tap.slopes[0] - tap.slopes[1]);
                self.says.say(&format!(
                    "TAP_THRESHOLD tests should remain below {:.3}",
                    differs * 0.9
                ));
                self.tries_tap(differs * 0.2, 1, &more, false);
                self.refines = true;
                Ok(())
            }
            Coil::Taps(most, keeps) => {
                let refines = core::mem::take(&mut self.refines);
                let Told::Probe([.., z]) = stands.told else {
                    return fail("The probe felt nothing");
                };
                self.says.say(&format!("Tap probing reports z={z:.6}"));
                if refines {
                    self.refined = Some(most);
                }
                if keeps && let Some((section, _)) = self.coil() {
                    let section = section.to_string();
                    self.will_be(&section, "tap_threshold", most);
                }
                Ok(())
            }
        }
    }

    /// How high it is was only taken to be so for that.
    pub(crate) fn gives_back(&mut self) {
        if core::mem::take(&mut self.lent) {
            self.then("TAKE_HEIGHT KNOWN=0".into());
        }
    }

    /// It has been heard everywhere: how much of that is good for something.
    fn found_curve(&mut self, zero: f64, seen: &[[f64; 3]]) -> Result<(), Error> {
        self.gives_back();
        let (mut last, mut last_off, mut last_at) = (4e7, 0.0, 0.0);
        let mut good: Vec<(f64, f64)> = Vec::new();
        let (mut all_off, mut all_apart) = (0.0, 0.0);
        for [at, hertz, off] in seen {
            let at = at - zero;
            if *hertz > last {
                self.says
                    .say(&format!("Frequency stops decreasing at step {at:.3}"));
                break;
            }
            let both = libm::hypot(last_off, *off);
            let slower = last - hertz;
            last = *hertz;
            if slower < 2.5 * both {
                self.says.say(&format!(
                    "Frequency too noisy at step {last_at:.3} -> {at:.3}: diff {slower:.3}, \
                     MAD_Hz {last_off:.3} -> {off:.3}"
                ));
                break;
            }
            all_off += off;
            all_apart += off * (at - last_at) / slower;
            (last_off, last_at) = (*off, at);
            good.push((at, *hertz));
        }
        if good.len() <= 8 {
            return fail("Failed calibration - No usable data");
        }
        let count = good.len() as f64;
        let range = good[0].1 - good[good.len() - 1].1;
        self.says.say(&format!(
            "probe_eddy_current: noise {:.6}mm, MAD_Hz={:.3}, total frequency range: {range:.3} Hz",
            all_apart / count,
            all_off / count
        ));
        if let Some((section, _)) = self.coil() {
            let section = section.to_string();
            self.keep_curve(&section, &good);
        }
        Ok(())
    }

    // ---- As it gets warm ----

    fn of_drift(&self, key: &str) -> Option<f64> {
        let name = format!("temperature_probe {}", self.coil()?.1);
        self.number(&name, key)
    }

    /// How fast it goes up, down onto a place, and across.
    fn drift_goes(&self) -> [f64; 3] {
        let [down, up] = self.speeds();
        [up, down, self.of_drift("speed").unwrap_or(up.max(down))]
    }

    /// `TEMPERATURE_PROBE_CALIBRATE`.
    fn warms_up(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        self.coil_of(line, "PROBE")?;
        let Some(now) = self.coil_warm(&stands.extras) else {
            return fail("There is no [temperature_probe] of that name");
        };
        if stands.homed != [true; 3] {
            return fail("Printer must be homed before calibration");
        }
        self.is_free()?;
        if self.drift.is_some() {
            return fail(
                "Already in probe drift calibration. Use TEMPERATURE_PROBE_COMPLETE or ABORT to \
                 exit.",
            );
        }
        let number = |key: &str| {
            told(line, key)?
                .trim()
                .parse::<f64>()
                .map_err(|_| Error(format!("{key} is no number")))
        };
        let target = number("TARGET")?;
        let step = match told(line, "STEP") {
            Ok(_) => number("STEP")?,
            Err(_) => 2.0,
        };
        let count = (target - now) / step + 0.5;
        if target.is_nan() || target <= now || step < 1.0 || count < 3.0 {
            return fail(
                "Invalid STEP and/or TARGET parameters resulted in too few expected samples",
            );
        }
        let place = {
            let name = format!(
                "temperature_probe {}",
                self.coil().map_or("", |(_, own)| own)
            );
            self.numbers(&name, "calibration_position")
        };
        let place = place.filter(|place| place.len() == 3);
        let nozzle = self.of_drift("calibration_extruder_temp");
        let high = self.of_drift("extruder_heating_z").unwrap_or(50.0);
        let [_, _, across] = self.drift_goes();
        let mut lines = String::new();
        if nozzle.is_some() {
            lines += &format!("GO_BY_HAND Z={high} SPEED={across}\n");
        }
        if let Some(place) = &place {
            lines += &format!("GO_BY_HAND X={} Y={} SPEED={across}\n", place[0], place[1]);
        }
        if let Some(nozzle) = nozzle {
            lines += &format!(
                "SET_HEATER_TEMPERATURE HEATER=extruder TARGET={nozzle}\n\
                 TEMPERATURE_WAIT SENSOR=extruder MINIMUM={nozzle}\n"
            );
        }
        if let Some(place) = &place {
            lines += &format!("GO_BY_HAND Z={} SPEED={across}\n", place[2]);
        }
        let taps = told(line, "MANUAL_METHOD").is_ok_and(|how| how.eq_ignore_ascii_case("tap"));
        let more = line.split_once(char::is_whitespace);
        let says = more.filter(|_| taps).map_or("", |(_, more)| more);
        self.drift = Some(Drift {
            target,
            step,
            count: count as usize,
            start: [stands.bare[0], stands.bare[1]],
            seen: Vec::new(),
            next: None,
            waits: 0.0,
            says: says.into(),
        });
        let line = format!("MANUAL_PROBE {says}");
        self.asks_height_after(&line, crate::hand::Of::Warm, lines + "M400")
    }

    /// The nozzle touches the bed there, as warm as it is now.
    pub(crate) fn begins_warm(&mut self, [x, y, z]: [f64; 3]) {
        let off = self.probe().map_or([0.0; 3], |(_, off)| off);
        let [up, down, across] = self.drift_goes();
        let high = self.of_drift("horizontal_move_z").unwrap_or(2.0);
        if let Some(drift) = &mut self.drift
            && drift.seen.is_empty()
        {
            drift.start = [x, y];
        }
        let lines = format!(
            "GO_BY_HAND Z={:.6} SPEED={up}\nGO_BY_HAND X={:.4} Y={:.4} SPEED={across}\n",
            z + high,
            x - off[0],
            y - off[1]
        );
        self.guide = Some(Guide::Coil(Coil::Warm(z, Vec::with_capacity(WARMED))));
        self.then(lines + &Self::hears(z + FIRST, down));
    }

    /// It was heard at all of the heights.
    fn has_warm(&mut self, zero: f64, seen: &[(f64, f64)]) {
        let bed = self.of_drift("calibration_bed_temp");
        let [_, down, _] = self.drift_goes();
        let rests = zero + self.of_drift("resting_z").unwrap_or(0.4);
        let Some(drift) = &mut self.drift else {
            return;
        };
        let warm = seen.iter().map(|(warm, _)| warm).sum::<f64>() / seen.len() as f64;
        drift
            .seen
            .push((warm, seen.iter().map(|(_, hertz)| *hertz).collect()));
        if warm >= drift.target {
            return self.ends_drift(true);
        }
        let next = warm + drift.step;
        (drift.next, drift.waits) = (Some(next), rests);
        let text = format!(
            "temperature_probe: collected sample {}/{} at temp {warm:.2}C, next sample scheduled \
             at temp {next:.2}C",
            drift.seen.len(),
            drift.count
        );
        let mut lines = format!("GO_BY_HAND Z={rests:.6} SPEED={down}\n");
        if let Some(bed) = bed.filter(|_| drift.seen.len() == 1) {
            lines += &format!("SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET={bed}\n");
        }
        self.says.say(&text);
        self.then(lines);
    }

    /// `TEMPERATURE_PROBE_NEXT`.
    fn next_warm(&mut self) -> Result<(), Error> {
        self.is_free()?;
        let [up, down, across] = self.drift_goes();
        let high = self.of_drift("horizontal_move_z").unwrap_or(2.0);
        let Some(drift) = &mut self.drift else {
            return fail("Unknown command:\"TEMPERATURE_PROBE_NEXT\"");
        };
        drift.next = None;
        let ([x, y], z) = (drift.start, drift.waits);
        let lines = format!(
            "GO_BY_HAND Z={:.6} SPEED={up}\nGO_BY_HAND X={x:.4} Y={y:.4} SPEED={across}\n\
             GO_BY_HAND Z={z:.6} SPEED={down}\nM400",
            z + high
        );
        let line = format!("MANUAL_PROBE {}", drift.says);
        self.asks_height_after(&line, crate::hand::Of::Warm, lines)
    }

    /// To be told now and then how the machine is: whether a coil is as warm as it was waited for.
    pub fn warms(&mut self, status: &Status) {
        let Some(next) = self.drift.as_ref().and_then(|drift| drift.next) else {
            return;
        };
        if self
            .coil_warm(&status.extras)
            .is_some_and(|now| now >= next)
            && self.tell("TEMPERATURE_PROBE_NEXT")
            && let Some(drift) = &mut self.drift
        {
            drift.next = None;
        }
    }

    /// Whether that is going on, and nobody is asked for a height just now.
    pub(crate) fn drifts(&self) -> bool {
        self.drift.is_some()
    }

    /// It is over, one way or another.
    pub(crate) fn ends_drift(&mut self, is_good: bool) {
        let mut lines = String::new();
        for (key, heater) in [
            ("calibration_extruder_temp", "extruder"),
            ("calibration_bed_temp", "heater_bed"),
        ] {
            if self.of_drift(key).is_some() {
                lines += &format!("SET_HEATER_TEMPERATURE HEATER={heater} TARGET=0\n");
            }
        }
        self.then(lines);
        let Some(drift) = self.drift.take() else {
            return;
        };
        let name = self.coil().map_or("", |(_, own)| own);
        let section = format!("temperature_probe {name}");
        let seen = &drift.seen;
        if !is_good || seen.len() < 3 {
            return self.says.say(&format!("{section}: calibration aborted"));
        }
        let mut all = Vec::new();
        for i in 0..WARMED {
            let at = seen.iter().map(|(warm, hertz)| (*warm, hertz[i]));
            match curve(at) {
                Some(is) => all.push(is),
                None => {
                    return self.says.say("calibration error, unable to fit polynomial");
                }
            }
        }
        // Whatever the height, it has to swing the slower the higher it is, as warm as it may get.
        let from = seen[0].0;
        let to = self.of_drift("max_validation_temp").unwrap_or(60.0);
        let to = to.max(seen[seen.len() - 1].0);
        let is = |[a, b, c]: [f64; 3], warm: f64| a + b * warm + c * warm * warm;
        for warm in from as i32..=to as i32 {
            let warm = f64::from(warm);
            if all
                .windows(2)
                .any(|two| is(two[1], warm) >= is(two[0], warm))
            {
                return self.says.say(&format!(
                    "{section}: invalid calibration detected, curves overlap at temp {warm:.0}C."
                ));
            }
        }
        let text: String = all
            .iter()
            .map(|[a, b, c]| format!("\n  {a:.6}, {b:.6}, {c:.6}"))
            .collect();
        self.finds(&section, "drift_calibration", text);
        self.finds(&section, "drift_calibration_min_temp", format!("{from:.6}"));
        self.says.say(&format!(
            "{section}: generated {WARMED} 2D polynomials. SAVE_CONFIG writes that down"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_goes_through_what_was_seen() {
        let is = |x: f64| 3.1e6 - 120.0 * x + 0.4 * x * x;
        let seen = (0..12).map(|i| (25.0 + 3.0 * f64::from(i), is(25.0 + 3.0 * f64::from(i))));
        let [a, b, c] = curve(seen).unwrap();
        assert!((a - 3.1e6).abs() < 0.01 && (b + 120.0).abs() < 1e-3 && (c - 0.4).abs() < 1e-4);
        assert_eq!(curve([(1.0, 2.0), (2.0, 3.0)].into_iter()), None);
    }
}
