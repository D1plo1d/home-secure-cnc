// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2019-2025  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2022  Jeremy Tan <jeremytkw98@gmail.com>
//
// What is asked, said and worked out here is Klipper's, from klippy/extras/manual_probe.py,
// probe.py, bed_screws.py and axis_twist_compensation.py (https://www.klipper3d.org), rewritten
// in Rust.

//! What takes somebody's hand, step by step: a sheet of paper under the nozzle to find out how
//! high something is (`TESTZ`, then `ACCEPT`), or the screws of the bed (`ACCEPT` or `ADJUSTED`).
//! `ABORT` leaves either.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_cnc::{Stands, Told};

use crate::coil::Coil;
use crate::value::{Error, Value, fail};
use crate::{Macros, told};

/// It comes down onto a place from at least this much above it.
const ABOVE: f64 = 0.5;
/// The most that `TESTZ Z=+` and `-` move, in millimetres.
const MOST: f64 = 0.2;
/// The most places along an axis whose twist is looked at.
const PLACES: usize = hs_cnc::MESH;

/// What somebody is in the middle of.
#[derive(Clone, Debug)]
pub(crate) enum Guide {
    /// How high something is.
    Height(Box<Height>),
    /// The screws of the bed: the fine places or the others, which of them, and how many were
    /// right in a row.
    Screws(bool, usize, i32),
    /// What a coil that feels the bed does.
    Coil(Coil),
}

/// See [`Guide::Height`].
#[derive(Clone, Debug)]
pub(crate) struct Height {
    of: Of,
    now: Now,
    speed: f64,
    /// Where it was before anything was tried, and what was tried, the lowest first.
    start: [f64; 3],
    tried: Vec<f64>,
    /// How high it is, and the nearest below and above that were tried.
    at: f64,
    around: [Option<f64>; 2],
    /// Nobody is asked: the nozzle touches, with these words for that (`MANUAL_METHOD=tap`).
    taps: Option<String>,
}

/// Whose height.
#[derive(Clone, Debug)]
pub(crate) enum Of {
    /// Where the nozzle is for a coil to be looked at, which goes so fast then.
    Curve(f64),
    /// The same as it gets warm.
    Warm,
    /// It is only said.
    Nothing,
    /// The switch of Z: `Z_ENDSTOP_CALIBRATE`.
    Switch,
    /// The probe: `PROBE_CALIBRATE`, and where it felt the bed.
    Probe([f64; 3]),
    /// The probe along an axis: `AXIS_TWIST_COMPENSATION_CALIBRATE`.
    Twist(Twist),
    /// The bed at some places: `DELTA_CALIBRATE`, or `BED_MESH_CALIBRATE` without a probe.
    Round(Round),
}

#[derive(Clone, Debug)]
pub(crate) struct Round {
    /// Where the nozzle goes, and what it found there.
    places: Vec<[f64; 2]>,
    found: Vec<[f64; 3]>,
    /// How high it goes across, how fast, and how fast up.
    high: f64,
    speed: f64,
    lift: f64,
    /// What the probe is told, or somebody is asked at each.
    feels: Option<String>,
    /// For a mesh its rows and columns, and what is said of where it is.
    mesh: Option<(Vec<[usize; 2]>, String)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Twist {
    /// Along X (0) or Y.
    axis: usize,
    from: f64,
    to: f64,
    /// Where it stays along the other one.
    beside: f64,
    count: usize,
    /// How far off the probe was, and how high it felt the bed last.
    off: Vec<f64>,
    felt: f64,
}

/// How far that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Now {
    /// The probe feels the bed.
    Feels,
    /// On its way to where somebody is asked.
    Goes,
    /// Somebody is asked.
    Asks,
    /// The nozzle touches by itself.
    Taps,
}

/// Sections that a probe can have.
const PROBES: [&str; 4] = ["probe", "bltouch", "smart_effector", hs_cnc::LOAD_CELL];

impl Macros {
    /// A number of the machine's settings.
    pub(crate) fn number(&self, section: &str, key: &str) -> Option<f64> {
        let section = self.sections.iter().find(|s| s.name == section)?;
        section.get(key)?.trim().parse().ok()
    }

    /// Numbers of the machine's settings, with commas between them.
    pub(crate) fn numbers(&self, section: &str, key: &str) -> Option<Vec<f64>> {
        let section = self.sections.iter().find(|s| s.name == section)?;
        let all = section.get(key)?.split(',').map(|n| n.trim().parse().ok());
        all.collect()
    }

    /// The probe, and where it is beside the nozzle.
    pub(crate) fn probe(&self) -> Option<(&'static str, [f64; 3])> {
        if let Some((section, _)) = self.coil() {
            let off = ["x_offset", "y_offset"].map(|key| self.number(section, key));
            let [x, y] = off.map(|off| off.unwrap_or(0.0));
            // It says where the bed is, and not where it is itself.
            return Some((hs_cnc::EDDY, [x, y, 0.0]));
        }
        let name = PROBES.into_iter().find(|name| self.has(name))?;
        let off = ["x_offset", "y_offset", "z_offset"];
        Some((name, off.map(|key| self.number(name, key).unwrap_or(0.0))))
    }

    /// How fast the probe goes down, and up again.
    pub(crate) fn speeds(&self) -> [f64; 2] {
        let probe = self.probe().map_or("", |(name, _)| name);
        let probe = self.coil().map_or(probe, |(section, _)| section);
        let down = self.number(probe, "speed").unwrap_or(5.0);
        [down, self.number(probe, "lift_speed").unwrap_or(down)]
    }

    /// Does what one of these commands says. `false` if nothing asks for that now.
    pub(crate) fn by_hand(
        &mut self,
        name: &str,
        line: &str,
        stands: &Stands,
    ) -> Result<bool, Error> {
        match name {
            "MANUAL_PROBE" => self.height(line, Of::Nothing, Now::Goes, "M400".into())?,
            "Z_ENDSTOP_CALIBRATE" => {
                if self.number("stepper_z", "position_endstop").is_none() {
                    return Ok(false);
                }
                self.height(line, Of::Switch, Now::Goes, "M400".into())?;
            }
            "PROBE_CALIBRATE" => {
                // What says how high it is by itself has nothing to be told.
                if self.probe().is_none() || self.coil().is_some() {
                    return Ok(false);
                }
                let feels = format!("PROBE{}", &line[name.len()..]);
                self.height(line, Of::Probe([0.0; 3]), Now::Feels, feels)?;
            }
            "AXIS_TWIST_COMPENSATION_CALIBRATE" => self.twist(line)?,
            "DELTA_CALIBRATE" => return self.calibrate_delta(line),
            "BED_SCREWS_ADJUST" => {
                self.is_free()?;
                if self.numbers("bed_screws", "screw1").is_none() {
                    return Ok(false);
                }
                let [high, speed] = self.screws_go();
                self.guide = Some(Guide::Screws(false, 0, 0));
                let lines = format!(
                    "GO_BY_HAND Z={high} SPEED={speed}\n{}",
                    self.goes_to_screw(false, 0)
                );
                self.then(lines);
            }
            "GUIDE_ON" => return self.guide_on(stands),
            "TESTZ" => return self.test(line, stands),
            "ACCEPT" | "NEXT" | "ADJUSTED" | "ABORT" => return self.goes_on(name, stands),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn is_free(&self) -> Result<(), Error> {
        match &self.guide {
            Some(Guide::Height(now)) if now.now == Now::Asks => {
                fail("Already in a manual Z probe. Use ABORT to abort it.")
            }
            Some(Guide::Screws(..)) => fail("Already in bed_screws helper; use ABORT to exit"),
            // What was to come before that has failed.
            _ => Ok(()),
        }
    }

    fn height(&mut self, line: &str, of: Of, now: Now, first: String) -> Result<(), Error> {
        self.is_free()?;
        let speed = match told(line, "SPEED") {
            Ok(speed) => speed.trim().parse().ok().filter(|speed| *speed > 0.0),
            Err(_) => Some(5.0),
        };
        let Some(speed) = speed else {
            return fail("SPEED is no speed");
        };
        let how = told(line, "MANUAL_METHOD").unwrap_or("manual".into());
        let taps = match &*how {
            "manual" => None,
            // All that it was told is for that, too.
            "tap" if self.coil().is_some() => {
                let words = line.split_once(char::is_whitespace);
                Some(words.map_or("", |(_, words)| words).to_string())
            }
            _ => return fail("Not supported manual method"),
        };
        self.guide = Some(Guide::Height(Box::new(Height {
            of,
            now,
            speed,
            start: [0.0; 3],
            tried: Vec::new(),
            at: 0.0,
            around: [None; 2],
            taps,
        })));
        self.then(first + "\nGUIDE_ON");
        Ok(())
    }

    /// Has somebody, or the nozzle itself, say how high the bed is, once these lines are done.
    pub(crate) fn asks_height_after(
        &mut self,
        line: &str,
        of: Of,
        first: String,
    ) -> Result<(), Error> {
        self.height(line, of, Now::Goes, first)
    }

    /// `AXIS_TWIST_COMPENSATION_CALIBRATE`.
    fn twist(&mut self, line: &str) -> Result<(), Error> {
        const SECTION: &str = "axis_twist_compensation";
        if !self.has(SECTION) || self.probe().is_none() {
            return fail("AXIS_TWIST_COMPENSATION requires [probe] to be defined");
        }
        let count = told(line, "SAMPLE_COUNT").unwrap_or("3".into());
        let count = count.trim().parse().ok();
        let Some(count) = count.filter(|count| (2..=PLACES).contains(count)) else {
            return fail(format!("SAMPLE_COUNT to probe must be 2 to {PLACES}"));
        };
        let axis = match &*told(line, "AXIS").unwrap_or("X".into()) {
            "X" => 0,
            "Y" => 1,
            _ => return fail("AXIS_TWIST_COMPENSATION_CALIBRATE: Invalid axis."),
        };
        let keys = [
            ["calibrate_start_x", "calibrate_end_x", "calibrate_y"],
            ["calibrate_start_y", "calibrate_end_y", "calibrate_x"],
        ][axis];
        let [Some(from), Some(to), Some(beside)] = keys.map(|key| self.number(SECTION, key)) else {
            return fail(format!(
                "AXIS_TWIST_COMPENSATION requires {} to be defined",
                keys.join(", ")
            ));
        };
        let twist = Twist {
            axis,
            from,
            to,
            beside,
            count,
            off: Vec::new(),
            felt: 0.0,
        };
        self.is_free()?;
        // What was known of it goes.
        let forget = format!("SET_TWIST AXIS={axis} COUNT=0\n");
        let first = forget + &self.feels_twist(&twist);
        self.height(line, Of::Twist(twist), Now::Feels, first)
    }

    /// The place on the bed that is next.
    fn twisted(twist: &Twist) -> [f64; 2] {
        let apart = (twist.to - twist.from) / (twist.count - 1) as f64;
        let along = twist.from + twist.off.len() as f64 * apart;
        match twist.axis {
            0 => [along, twist.beside],
            _ => [twist.beside, along],
        }
    }

    /// How high it goes across, and how fast.
    fn twist_goes(&self) -> [f64; 2] {
        ["horizontal_move_z", "speed"]
            .map(|key| self.number("axis_twist_compensation", key))
            .into_iter()
            .zip([5.0, 50.0])
            .map(|(told, usual)| told.unwrap_or(usual))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or([5.0, 50.0])
    }

    /// Lines that have the probe feel that place.
    fn feels_twist(&mut self, twist: &Twist) -> String {
        self.says.say(&format!(
            "AXIS_TWIST_COMPENSATION_CALIBRATE: Probing point {} of {}",
            twist.off.len() + 1,
            twist.count
        ));
        let [x, y] = Self::twisted(twist);
        let off = self.probe().map_or([0.0; 3], |(_, off)| off);
        let ([high, across], [_, lift]) = (self.twist_goes(), self.speeds());
        format!(
            "GO_BY_HAND Z={high} SPEED={lift}\nGO_BY_HAND X={:.4} Y={:.4} SPEED={across}\nPROBE",
            x - off[0],
            y - off[1]
        )
    }

    /// The machine has got to where the last lines took it.
    fn guide_on(&mut self, stands: &Stands) -> Result<bool, Error> {
        let mut now = match self.guide.take() {
            Some(Guide::Height(now)) => now,
            Some(Guide::Coil(coil)) => {
                self.coil_on(coil, stands)?;
                return Ok(true);
            }
            other => {
                self.guide = other;
                return Ok(false);
            }
        };
        match now.now {
            Now::Feels => {
                let Told::Probe(felt) = stands.told else {
                    return fail("The probe felt nothing");
                };
                let felt = felt.map(f64::from);
                let [down, lift] = self.speeds();
                let lines = match &mut now.of {
                    Of::Round(round) => {
                        let over = self.probe().map_or(0.0, |(_, [.., over])| over);
                        let [x, y, _] = stands.bare;
                        round.found.push([x, y, felt[2] + over]);
                        self.next_place(now, over);
                        return Ok(true);
                    }
                    Of::Twist(twist) => {
                        twist.felt = felt[2];
                        let [high, across] = self.twist_goes();
                        let [x, y] = Self::twisted(twist);
                        format!(
                            "GO_BY_HAND Z={high} SPEED={lift}\nGO_BY_HAND X={x:.4} Y={y:.4} SPEED={across}\n"
                        )
                    }
                    of => {
                        *of = Of::Probe(felt);
                        format!(
                            "GO_BY_HAND Z={:.4} SPEED={lift}\nGO_BY_HAND X={:.4} Y={:.4} SPEED={down}\n",
                            stands.bare[2] + 5.0,
                            felt[0],
                            felt[1]
                        )
                    }
                };
                now.now = Now::Goes;
                self.then(lines + "GUIDE_ON");
            }
            Now::Goes if now.taps.is_some() => {
                now.now = Now::Taps;
                now.start = stands.bare;
                let words = now.taps.as_deref().unwrap_or("");
                self.then(format!("PROBE METHOD=tap {words}\nGUIDE_ON"));
            }
            Now::Taps => {
                let Told::Probe([.., z]) = stands.told else {
                    return fail("The probe felt nothing");
                };
                self.found_height(now, Some(z.into()), stands);
                return Ok(true);
            }
            Now::Goes => {
                now.now = Now::Asks;
                now.start = stands.bare;
                self.says.say(
                    "Starting manual Z probe. Use TESTZ to adjust position.\n\
                     Finish with ACCEPT or ABORT command.",
                );
                self.tell_height(&mut now, stands, None);
            }
            // After `TESTZ`.
            Now::Asks => {
                let before = now.at;
                self.tell_height(&mut now, stands, Some(before));
            }
        }
        self.guide = Some(Guide::Height(now));
        Ok(true)
    }

    fn tell_height(&mut self, now: &mut Height, stands: &Stands, before: Option<f64>) {
        now.at = stands.bare[2];
        if before.is_some_and(|before| same(before, now.at)) {
            self.says
                .say("WARNING: No change in position (reached stepper resolution)");
        }
        let tried = || now.tried.iter().copied();
        let below = tried().rfind(|z| *z < now.at && !same(*z, now.at));
        let above = tried().find(|z| *z > now.at && !same(*z, now.at));
        now.around = [below, above];
        let [below, above] = now
            .around
            .map(|z| z.map_or("??????".to_string(), |z| format!("{z:.3}")));
        self.says.say(&format!(
            "Z position: {below} --> {:.3} <-- {above}",
            now.at
        ));
    }

    /// `TESTZ`: a little higher or lower.
    fn test(&mut self, line: &str, stands: &Stands) -> Result<bool, Error> {
        let Some(Guide::Height(now)) = &mut self.guide else {
            return Ok(false);
        };
        if now.now != Now::Asks {
            return Ok(false);
        }
        let by = told(line, "Z")?;
        let z = stands.bare[2];
        now.at = z;
        let at = now.tried.partition_point(|t| *t < z && !same(*t, z));
        if now.tried.get(at).is_none_or(|tried| !same(*tried, z)) {
            now.tried.insert(at, z);
        }
        let to = match by.trim() {
            way @ ("+" | "++") => {
                let next = now.tried.get(at + 1).copied().unwrap_or(f64::MAX);
                let next = if way == "+" {
                    (next / 2.0) + (z / 2.0)
                } else {
                    next
                };
                next.min(z + MOST)
            }
            way @ ("-" | "--") => {
                let next = at.checked_sub(1).map_or(-f64::MAX, |at| now.tried[at]);
                let next = if way == "-" {
                    (next / 2.0) + (z / 2.0)
                } else {
                    next
                };
                next.max(z - MOST)
            }
            by => match by.parse::<f64>().ok().filter(|by| by.is_finite()) {
                Some(by) => z + by,
                None => return fail(format!("TESTZ: unable to parse '{by}'")),
            },
        };
        let speed = now.speed;
        let mut lines = String::new();
        if z < to + ABOVE {
            lines += &format!("GO_BY_HAND Z={:.6} SPEED={speed}\n", to + ABOVE);
        }
        lines += &format!("GO_BY_HAND Z={to:.6} SPEED={speed}\nGUIDE_ON");
        self.then(lines);
        Ok(true)
    }

    /// `ACCEPT`, `ADJUSTED` or `ABORT`.
    fn goes_on(&mut self, name: &str, stands: &Stands) -> Result<bool, Error> {
        match self.guide.take() {
            Some(Guide::Height(now)) if now.now == Now::Asks && name != "ADJUSTED" => {
                let at = stands.bare;
                let beside = (0..2).any(|i| !same(at[i], now.start[i]));
                let mut found = (name != "ABORT").then_some(at[2]);
                if found.is_some() && (beside || at[2] >= now.start[2]) {
                    self.says.say(
                        "Manual probe failed! Use TESTZ commands to position the\n\
                         nozzle prior to running ACCEPT.",
                    );
                    found = None;
                }
                self.found_height(now, found, stands);
            }
            Some(Guide::Screws(fine, at, right)) if name != "NEXT" => {
                if name != "ABORT" {
                    let right = if name == "ADJUSTED" { 0 } else { right + 1 };
                    self.next_screw(fine, at, right);
                }
            }
            other => {
                self.guide = other;
                // Nobody is asked, but that takes long.
                let ends = name == "ABORT" && self.drifts();
                if ends {
                    self.ends_drift(false);
                }
                return Ok(ends);
            }
        }
        Ok(true)
    }

    /// Somebody has said that it is right here, or has given up.
    fn found_height(&mut self, mut now: Box<Height>, found: Option<f64>, stands: &Stands) {
        let Some(z) = found else {
            if matches!(now.of, Of::Warm) {
                self.ends_drift(false);
            }
            if matches!(now.of, Of::Curve(_)) {
                self.gives_back();
            }
            if matches!(now.of, Of::Twist(_)) {
                self.says
                    .say("AXIS_TWIST_COMPENSATION_CALIBRATE: Probe cancelled, calibration aborted");
            }
            return;
        };
        match &mut now.of {
            Of::Nothing => self.says.say(&format!("Z position is {z:.3}")),
            Of::Curve(speed) => {
                let [x, y, _] = now.start;
                self.begins_curve([x, y, z], *speed, stands);
            }
            Of::Warm => {
                let [x, y, _] = now.start;
                self.begins_warm([x, y, z]);
            }
            Of::Round(round) => {
                round.found.push([now.start[0], now.start[1], z]);
                self.next_place(now, 0.0);
            }
            Of::Switch => {
                let was = self.number("stepper_z", "position_endstop").unwrap_or(0.0);
                self.will_be("stepper_z", "position_endstop", was - z);
            }
            Of::Probe(felt) => {
                if let Some((name, [_, _, off])) = self.probe() {
                    self.will_be(name, "z_offset", off - z + felt[2]);
                }
            }
            Of::Twist(twist) => {
                twist.off.push(twist.felt - z);
                if twist.off.len() == twist.count {
                    return self.found_twist(twist);
                }
                let lines = self.feels_twist(twist) + "\nGUIDE_ON";
                now.now = Now::Feels;
                now.tried.clear();
                self.guide = Some(Guide::Height(now));
                self.then(lines);
            }
        }
    }

    fn found_twist(&mut self, twist: &Twist) {
        const SECTION: &str = "axis_twist_compensation";
        let mean = twist.off.iter().sum::<f64>() / twist.count as f64;
        let all: Vec<f64> = twist.off.iter().map(|off| mean - off).collect();
        let Twist { axis, from, to, .. } = twist;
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
        ][*axis];
        let shown: Vec<String> = all.iter().map(|by| format!("{by:.6}")).collect();
        let shown = shown.join(", ");
        // It goes by that from now on, too.
        let mut lines = format!(
            "SET_TWIST AXIS={axis} COUNT={} FROM={from} TO={to}",
            all.len()
        );
        for (at, by) in all.iter().enumerate() {
            lines += &format!("\nSET_TWIST AXIS={axis} AT={at} BY={by:.6}");
        }
        self.then(lines);
        self.says.say(&format!(
            "AXIS_TWIST_COMPENSATION_CALIBRATE: Calibration complete, offsets: {shown}, mean \
             z_offset: {mean:.6}. SAVE_CONFIG writes that down"
        ));
        for (key, value) in keys
            .into_iter()
            .zip([shown, from.to_string(), to.to_string()])
        {
            self.finds(SECTION, key, value);
        }
    }

    /// Whether `BED_MESH_CALIBRATE` is done with a sheet of paper.
    pub(crate) fn is_by_hand(&self, line: &str) -> bool {
        let method = told(line, "METHOD").unwrap_or_default();
        self.has("bed_mesh")
            && (self.probe().is_none() || method.eq_ignore_ascii_case("manual"))
            && !method.eq_ignore_ascii_case("given")
    }

    /// `BED_MESH_CALIBRATE METHOD=manual`.
    pub(crate) fn mesh_by_hand(&mut self, line: &str) -> Result<(), Error> {
        const SECTION: &str = "bed_mesh";
        let pair = |key: &str| -> Option<[f64; 2]> {
            let all = told(line, &key.to_uppercase()).ok();
            let all = match &all {
                Some(all) => all.split(',').map(|v| v.trim().parse().ok()).collect(),
                None => self.numbers(SECTION, key),
            };
            match all.as_deref() {
                Some([one]) => Some([*one, *one]),
                Some([a, b, ..]) => Some([*a, *b]),
                _ => None,
            }
        };
        let radius = pair("mesh_radius").map(|[radius, _]| radius);
        let (min, max, count) = match radius {
            Some(r) => {
                let [x, y] = pair("mesh_origin").unwrap_or([0.0; 2]);
                let count = pair("round_probe_count").unwrap_or([5.0; 2]);
                (Some([x - r, y - r]), Some([x + r, y + r]), count)
            }
            None => {
                let count = pair("probe_count").unwrap_or([3.0; 2]);
                (pair("mesh_min"), pair("mesh_max"), count)
            }
        };
        let most = hs_cnc::MESH as f64;
        let (Some(min), Some(max)) = (min, max) else {
            return fail("[bed_mesh] does not say where it is");
        };
        if count.iter().any(|count| !(2.0..=most).contains(count)) {
            return fail(format!("BED_MESH_CALIBRATE: 2 to {most} places each way"));
        }
        let count = count.map(|count| count as usize);
        let (mut places, mut at) = (Vec::new(), Vec::new());
        for row in 0..count[1] {
            for i in 0..count[0] {
                let column = if row % 2 == 0 { i } else { count[0] - 1 - i };
                let share = [column, row];
                let place = [0, 1]
                    .map(|k| min[k] + (max[k] - min[k]) * share[k] as f64 / (count[k] - 1) as f64);
                let off = [0, 1].map(|k| place[k] - (min[k] + max[k]) / 2.0);
                // A round bed is not as far in its corners.
                if radius.is_none_or(|r| off[0] * off[0] + off[1] * off[1] <= r * r + 1e-6) {
                    places.push(place);
                    at.push([row, column]);
                }
            }
        }
        let says = format!(
            "MESH_MIN={:.4},{:.4} MESH_MAX={:.4},{:.4} PROBE_COUNT={},{}",
            min[0], min[1], max[0], max[1], count[0], count[1]
        );
        let round = self.round(line, SECTION, places, None, Some((at, says)));
        self.begin_round(line, round)
    }

    fn calibrate_delta(&mut self, line: &str) -> Result<bool, Error> {
        let Some(places) = self.delta().and_then(|_| self.delta_places()) else {
            return Ok(false);
        };
        let method = told(line, "METHOD").unwrap_or_default();
        let by_hand = self.probe().is_none() || method.eq_ignore_ascii_case("manual");
        // What it says of how to feel goes for the probe.
        let rest = &line["DELTA_CALIBRATE".len()..];
        let feels = (!by_hand).then(|| format!("PROBE{rest}"));
        let round = self.round(line, "delta_calibrate", places, feels, None);
        self.begin_round(line, round)?;
        Ok(true)
    }

    fn round(
        &self,
        line: &str,
        section: &str,
        places: Vec<[f64; 2]>,
        feels: Option<String>,
        mesh: Option<(Vec<[usize; 2]>, String)>,
    ) -> Round {
        let high = told(line, "HORIZONTAL_MOVE_Z").ok();
        let high = high.and_then(|high| high.trim().parse().ok());
        let high = high.or_else(|| self.number(section, "horizontal_move_z"));
        let speed = self.number(section, "speed").unwrap_or(50.0);
        Round {
            places,
            found: Vec::new(),
            high: high.unwrap_or(5.0),
            speed,
            lift: if feels.is_some() {
                self.speeds()[1]
            } else {
                speed
            },
            feels,
            mesh,
        }
    }

    fn begin_round(&mut self, line: &str, round: Round) -> Result<(), Error> {
        let first = Self::goes_to_place(&round, round.speed);
        let now = match round.feels {
            Some(_) => Now::Feels,
            None => Now::Goes,
        };
        self.height(line, Of::Round(round), now, first)
    }

    /// Lines that take the head to the next place, and have the probe feel that.
    fn goes_to_place(round: &Round, up: f64) -> String {
        let Round { high, speed, .. } = round;
        let [x, y] = round.places[round.found.len()];
        let feels = round.feels.as_deref().unwrap_or("M400");
        format!(
            "GO_BY_HAND Z={high} SPEED={up}\nGO_BY_HAND X={x:.4} Y={y:.4} SPEED={speed}\n{feels}"
        )
    }

    /// One more place is known, or all of them.
    fn next_place(&mut self, mut now: Box<Height>, over: f64) {
        let Of::Round(round) = &now.of else { return };
        let (high, lift) = (round.high, round.lift);
        if round.found.len() < round.places.len() {
            let lines = Self::goes_to_place(round, lift) + "\nGUIDE_ON";
            now.now = match round.feels {
                Some(_) => Now::Feels,
                None => Now::Goes,
            };
            now.tried.clear();
            self.guide = Some(Guide::Height(now));
            return self.then(lines);
        }
        let mut lines = format!("GO_BY_HAND Z={high} SPEED={lift}");
        match &round.mesh {
            Some((at, says)) => {
                for ([row, column], [.., z]) in at.iter().zip(&round.found) {
                    lines += &format!("\nSET_HEIGHT ROW={row} COLUMN={column} Z={z:.5}");
                }
                lines += &format!("\nBED_MESH_CALIBRATE METHOD=given {says}");
            }
            None => self.found_delta(&round.found, over),
        }
        self.then(lines);
    }

    /// The screws of the bed, coarse or fine.
    fn screws(&self, fine: bool) -> Vec<([f64; 2], String)> {
        const SECTION: &str = "bed_screws";
        let section = self.sections.iter().find(|s| s.name == SECTION);
        let mut out = Vec::new();
        for i in 1..100 {
            let key = format!("screw{i}");
            let Some(&[x, y]) = self.numbers(SECTION, &key).as_deref() else {
                break;
            };
            let name = section.and_then(|section| section.get(&format!("{key}_name")));
            let name = name.map_or(format!("screw at {x:.3},{y:.3}"), Into::into);
            match fine {
                false => out.push(([x, y], name)),
                true => {
                    let fine = self.numbers(SECTION, &format!("{key}_fine_adjust"));
                    if let Some(&[x, y]) = fine.as_deref() {
                        out.push(([x, y], name));
                    }
                }
            }
        }
        out
    }

    /// How high it goes across them, and how fast.
    fn screws_go(&self) -> [f64; 2] {
        let or = |key, usual| self.number("bed_screws", key).unwrap_or(usual);
        [or("horizontal_move_z", 5.0), or("speed", 50.0)]
    }

    /// Lines that take the head to a screw, once it has said which that is.
    fn goes_to_screw(&mut self, fine: bool, at: usize) -> String {
        let ([high, speed], or) = (self.screws_go(), |key, usual| {
            self.number("bed_screws", key).unwrap_or(usual)
        });
        let (lift, low) = (or("probe_speed", 5.0), or("probe_height", 0.0));
        let screws = self.screws(fine);
        let Some(([x, y], name)) = screws.get(at) else {
            return String::new();
        };
        self.says.say(&format!(
            "Adjust {name}. Then run ACCEPT, ADJUSTED, or ABORT\n\
             Use ADJUSTED if a significant screw adjustment is made"
        ));
        format!(
            "GO_BY_HAND Z={high} SPEED={lift}\nGO_BY_HAND X={x} Y={y} SPEED={speed}\nGO_BY_HAND Z={low} SPEED={lift}"
        )
    }

    fn next_screw(&mut self, fine: bool, at: usize, right: i32) {
        let all = self.screws(false).len() as i32;
        let next = if at + 1 < self.screws(fine).len() && right < all {
            (fine, at + 1, right)
        } else if right < all {
            // Round again, until none of them had to be turned.
            (false, 0, right)
        } else if !fine && !self.screws(true).is_empty() {
            (true, 0, 0)
        } else {
            let [high, _] = self.screws_go();
            let lift = self.number("bed_screws", "probe_speed").unwrap_or(5.0);
            self.then(format!("GO_BY_HAND Z={high} SPEED={lift}"));
            return self.says.say("Bed screws tool completed successfully");
        };
        self.guide = Some(Guide::Screws(next.0, next.1, next.2));
        let lines = self.goes_to_screw(next.0, next.1);
        self.then(lines);
    }

    /// What `printer.manual_probe` says.
    pub(crate) fn probes_by_hand(&self) -> Value {
        let none = || Value::None;
        let or = |z: Option<f64>| z.map_or(Value::None, Value::Float);
        let now = match &self.guide {
            Some(Guide::Height(now)) if now.now == Now::Asks => Some(now),
            _ => None,
        };
        Value::named([
            ("is_active", Value::Bool(now.is_some())),
            (
                "z_position",
                now.map_or_else(none, |now| Value::Float(now.at)),
            ),
            ("z_position_lower", or(now.and_then(|now| now.around[0]))),
            ("z_position_upper", or(now.and_then(|now| now.around[1]))),
        ])
    }

    /// What `printer.bed_screws` says.
    pub(crate) fn screws_by_hand(&self) -> Value {
        let (state, at, right) = match self.guide {
            Some(Guide::Screws(fine, at, right)) => {
                let state = Value::text(if fine { "fine" } else { "adjust" });
                (state, at, right)
            }
            _ => (Value::None, 0, 0),
        };
        Value::named([
            (
                "is_active",
                Value::Bool(matches!(self.guide, Some(Guide::Screws(..)))),
            ),
            ("state", state),
            ("current_screw", Value::Int(at as i64)),
            ("accepted_screws", Value::Int(right.into())),
        ])
    }
}

/// Whether two heights are the same step of a motor, as good as.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}
