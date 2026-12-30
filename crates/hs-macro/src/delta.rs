// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2026  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2025-2026  Dmitry Butyugin <dmbutyugin@google.com>
//
// This is Klipper's, from klippy/extras/delta_calibrate.py, klippy/kinematics/delta.py,
// klippy/kinematics/rotary_delta.py and klippy/mathutil.py (https://www.klipper3d.org), rewritten in Rust.

//! `DELTA_CALIBRATE` and `DELTA_ANALYZE`: what a delta's settings have to be for the bed to be
//! flat, and for what it prints to be as large as it should.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;
use libm::{atan2, cos, sin, sqrt};

use hs_cnc::Stands;

use crate::value::{Error, fail};
use crate::{Macros, told};

/// A place as the steps that each carriage is below its switch: whatever the settings say it is.
type Steps = [f64; 3];

const SECTION: &str = "delta_calibrate";
const TOWERS: [&str; 3] = ["stepper_a", "stepper_b", "stepper_c"];
/// The object of Klipper's `docs/prints/calibrate_size.stl`: its arms' angles, how far out their
/// pillars are, and how far from a pillar's middle its ridge.
const ARMS: [f64; 6] = [210.0, 270.0, 330.0, 30.0, 90.0, 150.0];
const OUT: f64 = 65.0;
const RIDGE: f64 = 4.5;
/// How much a distance counts beside a height.
const DISTANCES: f64 = 0.5;

/// A delta as its settings have it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Delta {
    radius: f64,
    angles: [f64; 3],
    ends: [f64; 3],
    arms: [f64; 3],
    /// Millimetres for each step, or radians if the arms have elbows.
    steps: [f64; 3],
    elbows: Option<Elbows>,
}

/// What a `rotary_delta` has instead of towers. The radius is that of the shoulders then, and the
/// arms are those below the elbows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Elbows {
    /// How high the shoulders are.
    height: f64,
    upper: [f64; 3],
}

impl Delta {
    /// How far an arm has turned that holds the head there.
    fn turned(&self, elbows: &Elbows, i: usize, [x, y, z]: [f64; 3]) -> f64 {
        let angle = self.angles[i].to_radians();
        let aside = y * cos(angle) - x * sin(angle);
        let out = x * cos(angle) + y * sin(angle) - self.radius;
        let up = z - elbows.height;
        let upper2 = elbows.upper[i] * elbows.upper[i];
        let lower2 = self.arms[i] * self.arms[i] - aside * aside;
        let c1 = 0.5 / up * (out * out + up * up + upper2 - lower2);
        let c2 = out / up;
        let scale = c2 * c2 + 1.0;
        let elbow = c1 * c2 + sqrt(scale * upper2 - c1 * c1);
        atan2(c1 * scale - c2 * elbow, elbow)
    }

    fn towers(&self) -> [[f64; 2]; 3] {
        self.angles.map(|angle| {
            let angle = angle.to_radians();
            [cos(angle) * self.radius, sin(angle) * self.radius]
        })
    }

    /// How high the carriages are at their switches, as the arms have them.
    fn tops(&self) -> [f64; 3] {
        if let Some(elbows) = &self.elbows {
            return [0, 1, 2].map(|i| self.turned(elbows, i, [0.0, 0.0, self.ends[i]]));
        }
        [0, 1, 2]
            .map(|i| self.ends[i] + sqrt(self.arms[i] * self.arms[i] - self.radius * self.radius))
    }

    /// Where the head is.
    fn at(&self, steps: Steps) -> [f64; 3] {
        let (towers, tops) = (self.towers(), self.tops());
        let ball = |i: usize| {
            if let Some(elbows) = &self.elbows {
                let turned = tops[i] - steps[i] * self.steps[i];
                let angle = self.angles[i].to_radians();
                let out = self.radius + elbows.upper[i] * cos(turned);
                let up = elbows.height + elbows.upper[i] * sin(turned);
                return [out * cos(angle), out * sin(angle), up];
            }
            [
                towers[i][0],
                towers[i][1],
                tops[i] - steps[i] * self.steps[i],
            ]
        };
        let [a, b, c] = [ball(0), ball(1), ball(2)];
        let [ra, rb, rc] = self.arms.map(|arm| arm * arm);
        let sub = |a: [f64; 3], b: [f64; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (ab, ac) = (sub(b, a), sub(c, a));
        let d = sqrt(dot(ab, ab));
        let ex = ab.map(|v| v / d);
        let i = dot(ex, ac);
        let ey = sub(ac, ex.map(|v| v * i));
        let len = sqrt(dot(ey, ey));
        let ey = ey.map(|v| v / len);
        let ez = [
            ex[1] * ey[2] - ex[2] * ey[1],
            ex[2] * ey[0] - ex[0] * ey[2],
            ex[0] * ey[1] - ex[1] * ey[0],
        ];
        let j = dot(ey, ac);
        let x = (ra - rb + d * d) / (2.0 * d);
        let y = (ra - rc - x * x + (x - i) * (x - i) + j * j) / (2.0 * j);
        let z = -sqrt(ra - x * x - y * y);
        [0, 1, 2].map(|k| a[k] + ex[k] * x + ey[k] * y + ez[k] * z)
    }

    /// The other way round.
    fn steps(&self, [x, y, z]: [f64; 3]) -> Steps {
        let (towers, tops) = (self.towers(), self.tops());
        [0, 1, 2].map(|i| {
            if let Some(elbows) = &self.elbows {
                return (tops[i] - self.turned(elbows, i, [x, y, z])) / self.steps[i];
            }
            let (dx, dy, arm) = (towers[i][0] - x, towers[i][1] - y, self.arms[i]);
            (tops[i] - z - sqrt(arm * arm - dx * dx - dy * dy)) / self.steps[i]
        })
    }

    /// How many of its settings are looked for: more if something was measured that the head has
    /// made.
    fn dials(&self, extended: bool) -> usize {
        match (&self.elbows, extended) {
            (None, false) => 6,
            (None, true) => 9,
            (Some(_), false) => 4,
            (Some(_), true) => 7,
        }
    }

    /// One of these.
    fn dial(&mut self, i: usize) -> &mut f64 {
        if let Some(elbows) = &mut self.elbows {
            return match i {
                0 => &mut elbows.height,
                1..=3 => &mut self.ends[i - 1],
                4 => &mut self.radius,
                _ => &mut self.angles[(i - 5).min(2)],
            };
        }
        match i {
            0 => &mut self.radius,
            1 | 2 => &mut self.angles[i - 1],
            3..=5 => &mut self.ends[i - 3],
            _ => &mut self.arms[(i - 6).min(2)],
        }
    }
}

/// Looks for the settings, a little at a time.
#[derive(Clone, Debug)]
pub(crate) struct Solve {
    now: Delta,
    by: Vec<f64>,
    best: f64,
    rounds: u32,
    /// Heights that are known at some places, first of all those that somebody has measured, and
    /// how many of them that is.
    heights: Vec<(f64, Steps)>,
    by_hand: usize,
    /// How far it is between two places.
    distances: Vec<(f64, Steps, Steps)>,
}

impl Solve {
    fn new(
        delta: Delta,
        by_hand: &[(f64, Steps)],
        felt: &[(f64, Steps)],
        distances: Vec<(f64, Steps, Steps)>,
    ) -> Self {
        let mut new = Self {
            now: delta,
            by: alloc::vec![1.0; delta.dials(!distances.is_empty())],
            best: 0.0,
            rounds: 0,
            heights: [by_hand, felt].concat(),
            by_hand: by_hand.len(),
            distances,
        };
        new.best = new.wrong();
        new
    }

    /// How wrong they are as they are now.
    fn wrong(&self) -> f64 {
        let square = |by: f64| by * by;
        let heights = self.heights.iter();
        let heights = heights.map(|(z, at)| square(self.now.at(*at)[2] - z));
        let mut all: f64 = heights.sum();
        if !self.distances.is_empty() {
            let felt = (self.heights.len() - self.by_hand) as f64;
            all *= self.distances.len() as f64 / (DISTANCES * felt);
        }
        for (apart, a, b) in &self.distances {
            let (a, b) = (self.now.at(*a), self.now.at(*b));
            let is = sqrt((0..3).map(|k| square(a[k] - b[k])).sum());
            all += square(is - apart);
        }
        // An arm that is too short for it.
        if all.is_nan() { f64::MAX } else { all }
    }

    /// One round more. Whether that was the last.
    fn step(&mut self) -> bool {
        self.rounds += 1;
        for i in 0..self.by.len() {
            let was = *self.now.dial(i);
            let mut better = false;
            for to in [was + self.by[i], was - self.by[i]] {
                *self.now.dial(i) = to;
                let wrong = self.wrong();
                if wrong < self.best {
                    (self.best, better) = (wrong, true);
                    break;
                }
            }
            if better {
                self.by[i] *= 1.1;
            } else {
                *self.now.dial(i) = was;
                self.by[i] *= 0.9;
            }
        }
        self.by.iter().sum::<f64>() <= 0.00001 || self.rounds >= 10_000
    }
}

/// What `DELTA_ANALYZE` has been told of the object, until it goes by it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Object {
    middle: Option<[f64; 6]>,
    pillars: Option<[f64; 3]>,
    outer: Option<[f64; 6]>,
    outer_pillars: Option<[f64; 6]>,
    scale: Option<f64>,
    /// Heights that were measured, and where.
    heights: Vec<(f64, Steps)>,
}

impl Object {
    fn distances(&self, delta: &Delta) -> Option<Vec<(f64, Steps, Steps)>> {
        let ([a, b, c], scale) = (self.pillars?, self.scale.unwrap_or(1.0));
        let (middle, outer) = (self.middle?, self.outer?);
        let outer_pillars = self.outer_pillars?;
        let ways = ARMS.map(|angle| [cos(angle.to_radians()), sin(angle.to_radians())]);
        let (near, far) = (RIDGE * scale, (OUT + RIDGE) * scale);
        let steps = |[wx, wy]: [f64; 2], out: f64, [x, y]: [f64; 2]| {
            delta.steps([wx * out + x, wy * out + y, 0.0])
        };
        let widths = [a, c, b, a, c, b];
        let mut out = Vec::new();
        for i in 0..6 {
            let at = |far| steps(ways[i], far, [0.0; 2]);
            out.push((middle[i] - widths[i], at(near), at(far)));
        }
        for i in 0..6 {
            let from = ways[i].map(|way| way * OUT * scale);
            let at = |far| steps(ways[(i + 2) % 6], far, from);
            out.push((outer[i] - outer_pillars[i], at(near), at(far)));
        }
        Some(out)
    }
}

impl Macros {
    /// The delta that this is, as its settings have it.
    pub(crate) fn delta(&self) -> Option<Delta> {
        let kinematics = self.sections.iter().find(|s| s.name == "printer")?;
        let bends = match kinematics.get("kinematics")?.trim() {
            "delta" => false,
            "rotary_delta" => true,
            _ => return None,
        };
        // The others are as the first, if they say nothing.
        let each = |key: &str| {
            let first = self.number(TOWERS[0], key)?;
            Some(TOWERS.map(|tower| self.number(tower, key).unwrap_or(first)))
        };
        let usual = match bends {
            false => [210.0, 330.0, 90.0],
            true => [30.0, 150.0, 270.0],
        };
        let mut steps = [0.0; 3];
        for (steps, tower) in steps.iter_mut().zip(TOWERS) {
            let turn = match bends {
                false => self.number(tower, "rotation_distance")?,
                true => core::f64::consts::TAU,
            };
            let micro = self.number(tower, "microsteps")?;
            let full = self
                .number(tower, "full_steps_per_rotation")
                .unwrap_or(200.0);
            *steps = turn / (full * micro * self.gears(tower));
        }
        Some(Delta {
            radius: self.number(
                "printer",
                if bends {
                    "shoulder_radius"
                } else {
                    "delta_radius"
                },
            )?,
            angles: [0, 1, 2].map(|i| self.number(TOWERS[i], "angle").unwrap_or(usual[i])),
            ends: each("position_endstop")?,
            arms: each(if bends {
                "lower_arm_length"
            } else {
                "arm_length"
            })?,
            steps,
            elbows: match bends {
                false => None,
                true => Some(Elbows {
                    height: self.number("printer", "shoulder_height")?,
                    upper: each("upper_arm_length")?,
                }),
            },
        })
    }

    /// `gear_ratio`: `80:16, 2:1`, say.
    pub(crate) fn gears(&self, section: &str) -> f64 {
        let section = self.sections.iter().find(|s| s.name == section);
        let all = section.and_then(|s| s.get("gear_ratio")).unwrap_or("");
        let ratios = all.split(',').filter_map(|pair| {
            let (a, b) = pair.split_once(':')?;
            Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?)
        });
        ratios.product()
    }

    /// Where `DELTA_CALIBRATE` feels the bed.
    pub(crate) fn delta_places(&self) -> Option<Vec<[f64; 2]>> {
        let radius = self.number(SECTION, "radius").filter(|r| *r > 0.0)?;
        let mut out = Vec::from([[0.0, 0.0]]);
        for (i, share) in [0.95, 0.90, 0.85, 0.70, 0.75, 0.80].into_iter().enumerate() {
            let angle = (90.0 + 60.0 * i as f64).to_radians();
            out.push([cos(angle) * radius * share, sin(angle) * radius * share]);
        }
        Some(out)
    }

    /// What is written down under such names: numbers, and the places that go with them.
    fn written<const N: usize>(&self, name: &str, places: [&str; N]) -> Vec<(f64, [Steps; N])> {
        let mut out = Vec::new();
        for i in 0..1000 {
            let Some(value) = self.number(SECTION, &format!("{name}{i}")) else {
                break;
            };
            let all = places.map(|place| {
                let all = self.numbers(SECTION, &format!("{name}{i}_{place}"));
                all.and_then(|all| <[f64; 3]>::try_from(all).ok())
            });
            if all.iter().any(Option::is_none) {
                break;
            }
            out.push((value, all.map(Option::unwrap_or_default)));
        }
        out
    }

    fn heights_by_hand(&self) -> Vec<(f64, Steps)> {
        let all = self.written("manual_height", ["pos"]);
        let all = all.into_iter().map(|(z, [at])| (z, at));
        all.chain(self.object.heights.iter().copied()).collect()
    }

    fn distances(&self) -> Vec<(f64, Steps, Steps)> {
        let all = self.written("distance", ["pos1", "pos2"]);
        all.into_iter().map(|(far, [a, b])| (far, a, b)).collect()
    }

    /// The bed has been felt at these places, where the nozzle is so high over it.
    pub(crate) fn found_delta(&mut self, found: &[[f64; 3]], over: f64) {
        let Some(delta) = self.delta() else { return };
        let felt: Vec<_> = found.iter().map(|at| (over, delta.steps(*at))).collect();
        let distances = self.distances();
        self.solve(delta, felt, distances);
    }

    fn solve(
        &mut self,
        delta: Delta,
        felt: Vec<(f64, Steps)>,
        distances: Vec<(f64, Steps, Steps)>,
    ) {
        let by_hand = self.heights_by_hand();
        self.says.say("Working on calibration...");
        self.solves = Some(Box::new(Solve::new(delta, &by_hand, &felt, distances)));
    }

    /// Goes on with that, if it is at it.
    pub(crate) fn solve_on(&mut self) {
        let Some(solve) = &mut self.solves else {
            return;
        };
        if !solve.step() {
            return;
        }
        let Some(solve) = self.solves.take() else {
            return;
        };
        let delta = &solve.now;
        for (i, tower) in TOWERS.into_iter().enumerate() {
            let all = [
                ("position_endstop", delta.ends[i]),
                ("angle", delta.angles[i]),
                ("arm_length", delta.arms[i]),
            ];
            let all = &all[..if delta.elbows.is_some() { 2 } else { 3 }];
            let text: Vec<_> = all
                .iter()
                .map(|(key, value)| format!("{key}: {value:.6}"))
                .collect();
            self.says.say(&format!("{tower}: {}", text.join(" ")));
            for (key, value) in all {
                self.finds(tower, key, format!("{value:.6}"));
            }
        }
        let radius = delta.radius;
        match &delta.elbows {
            None => {
                self.says.say(&format!(
                    "delta_radius: {radius:.6}. SAVE_CONFIG writes that down"
                ));
                self.finds("printer", "delta_radius", format!("{radius:.6}"));
            }
            Some(Elbows { height, .. }) => {
                self.says.say(&format!(
                    "shoulder_radius: {radius:.6} shoulder_height: {height:.6}. SAVE_CONFIG \
                     writes that down"
                ));
                self.finds("printer", "shoulder_radius", format!("{radius:.6}"));
                self.finds("printer", "shoulder_height", format!("{height:.6}"));
            }
        }
        self.found.retain(|(section, ..)| section != SECTION);
        let place = |[a, b, c]: Steps| format!("{a:.3},{b:.3},{c:.3}");
        for (i, (z, at)) in solve.heights.iter().enumerate() {
            let name = match i.checked_sub(solve.by_hand) {
                Some(i) => format!("height{i}"),
                None => format!("manual_height{i}"),
            };
            self.finds(SECTION, &name, format!("{z}"));
            self.finds(SECTION, &format!("{name}_pos"), place(*at));
        }
        for (i, (apart, a, b)) in solve.distances.iter().enumerate() {
            self.finds(SECTION, &format!("distance{i}"), format!("{apart}"));
            self.finds(SECTION, &format!("distance{i}_pos1"), place(*a));
            self.finds(SECTION, &format!("distance{i}_pos2"), place(*b));
        }
    }

    /// `DELTA_ANALYZE`.
    pub(crate) fn analyze(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        let Some(delta) = self.delta().filter(|_| self.has(SECTION)) else {
            return fail("Delta calibrate is only for delta printers");
        };
        if let Ok(height) = told(line, "MANUAL_HEIGHT") {
            let Ok(height) = height.trim().parse::<f64>() else {
                return fail("MANUAL_HEIGHT is no height");
            };
            let [x, y, z] = stands.bare;
            self.object.heights.push((height, delta.steps(stands.bare)));
            self.says.say(&format!(
                "Adding manual height: {x:.3},{y:.3},{z:.3} is actually z={height:.3}"
            ));
            return Ok(());
        }
        if let Some(all) = parts(line, "CENTER_DISTS")? {
            self.object.middle = Some(all);
        }
        if let Some(all) = parts(line, "CENTER_PILLAR_WIDTHS")? {
            self.object.pillars = Some(all);
        }
        if let Some(all) = parts(line, "OUTER_DISTS")? {
            self.object.outer = Some(all);
        }
        if let Some(all) = parts(line, "OUTER_PILLAR_WIDTHS")? {
            self.object.outer_pillars = Some(all);
        }
        if let Some([scale]) = parts(line, "SCALE")? {
            self.object.scale = Some(scale);
        }
        let Ok(what) = told(line, "CALIBRATE") else {
            return Ok(());
        };
        if what != "extended" {
            return fail("Unknown calibrate action");
        }
        let object = &self.object;
        let nothing = object.middle.is_none()
            && object.pillars.is_none()
            && object.outer.is_none()
            && object.outer_pillars.is_none();
        let distances = match (object.distances(&delta), nothing) {
            (Some(all), _) => all,
            (None, true) => self.distances(),
            (None, false) => return fail("Not all measurements provided"),
        };
        let felt = self.written("height", ["pos"]);
        let felt: Vec<_> = felt.into_iter().map(|(z, [at])| (z, at)).collect();
        if felt.is_empty() {
            return fail("Must run basic calibration with DELTA_CALIBRATE first");
        }
        self.solve(delta, felt, distances);
        Ok(())
    }
}

/// So many numbers with commas between them, if the line says anything of `key`.
fn parts<const N: usize>(line: &str, key: &str) -> Result<Option<[f64; N]>, Error> {
    let Ok(text) = told(line, key) else {
        return Ok(None);
    };
    let all: Option<Vec<f64>> = text.split(',').map(|v| v.trim().parse().ok()).collect();
    match all.map(<[f64; N]>::try_from) {
        Some(Ok(all)) => Ok(Some(all)),
        Some(Err(_)) => fail(format!("Parameter '{key}' must have {N} values")),
        None => fail(format!("Unable to parse parameter '{key}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    const DELTA: &str = "[printer]\nkinematics: delta\ndelta_radius: 130\n\
        [stepper_a]\nrotation_distance: 40\nmicrosteps: 16\nposition_endstop: 370\n\
        arm_length: 280\n[stepper_b]\nrotation_distance: 80\ngear_ratio: 40:20\nmicrosteps: 16\n\
        [stepper_c]\nrotation_distance: 40\nmicrosteps: 8\nfull_steps_per_rotation: 400\n\
        [delta_calibrate]\nradius: 100\n";
    /// How high a bed is, felt with a delta that is a little different.
    const HEIGHTS: [f64; 7] = [-0.1712, 0.5547, 0.2706, -0.1404, -0.3809, -0.544, -0.1447];

    fn finds(macros: &mut Macros) -> Vec<f64> {
        solved(macros);
        let mut out = Vec::from([number(macros, "printer", "delta_radius")]);
        for key in ["angle", "position_endstop", "arm_length"] {
            out.extend(TOWERS.map(|tower| number(macros, tower, key)));
        }
        out
    }

    fn number(macros: &Macros, section: &str, key: &str) -> f64 {
        let mut all = macros.found.iter();
        let it = all.find(|(s, k, _)| s == section && k == key).unwrap();
        it.2.parse::<f64>().unwrap()
    }

    fn solved(macros: &mut Macros) {
        for _ in 0..10_000 {
            macros.solve_on();
            if macros.solves.is_none() {
                break;
            }
        }
    }

    fn are<const N: usize>(found: &[f64], wanted: [f64; N], close: f64) {
        for (found, wanted) in found.iter().zip(wanted) {
            assert!((found - wanted).abs() < close, "{found}, not {wanted}");
        }
    }

    /// Klipper's own code comes to these.
    #[test]
    fn finds_what_klipper_finds() {
        let mut macros = Macros::read(DELTA).unwrap();
        let places = macros.delta_places().unwrap().into_iter().zip(HEIGHTS);
        let felt: Vec<_> = places.map(|([x, y], z)| [x, y, z]).collect();
        macros.found_delta(&felt, 0.0);
        let found = finds(&mut macros);
        are(
            &found,
            [
                130.357664, 210.270652, 329.650300, 90.0, 370.284053, 370.885961, 369.331690,
                280.0, 280.0, 280.0,
            ],
            2e-6,
        );
        // It is written down, and then the object is measured that it has printed.
        let was = macros
            .found
            .iter()
            .filter(|(section, ..)| section == SECTION);
        let was: Vec<String> = was
            .map(|(_, key, value)| format!("{key}: {value}\n"))
            .collect();
        assert_eq!(was.len(), 14);
        let mut macros = Macros::read(&format!("{DELTA}{}", was.concat())).unwrap();
        let stands = Stands::at_first();
        for line in [
            "DELTA_ANALYZE CENTER_DISTS=74.2,74.1,73.9,74.0,73.8,74.3 CENTER_PILLAR_WIDTHS=9,9.1,8.9",
            "DELTA_ANALYZE OUTER_DISTS=74.1,74,73.9,74.2,74,73.8",
        ] {
            macros.analyze(line, &stands).unwrap();
        }
        let go = "DELTA_ANALYZE CALIBRATE=extended";
        assert!(macros.analyze(go, &stands).is_err());
        assert!(
            macros
                .analyze("DELTA_ANALYZE OUTER_DISTS=1,2", &stands)
                .is_err()
        );
        let last = "DELTA_ANALYZE OUTER_PILLAR_WIDTHS=9,9,9.1,8.9,9,9 CALIBRATE=extended";
        macros.analyze(last, &stands).unwrap();
        let found = finds(&mut macros);
        are(
            &found,
            [
                130.960709, 210.306627, 329.096328, 90.0, 370.685941, 370.977572, 368.934183,
                279.911862, 281.294109, 284.790444,
            ],
            // The places are written down to a thousandth of a step.
            1e-4,
        );
        assert!(
            macros
                .found
                .iter()
                .any(|(_, key, _)| key == "distance11_pos2")
        );
    }
    /// The same of arms with elbows. Klipper's own code comes to these too.
    #[test]
    fn finds_what_klipper_finds_with_elbows() {
        let text = "[printer]\nkinematics: rotary_delta\nshoulder_radius: 33.9\n\
            shoulder_height: 412.9\n[stepper_a]\ngear_ratio: 107:16, 60:16\nmicrosteps: 16\n\
            position_endstop: 252\nupper_arm_length: 170\nlower_arm_length: 320\n\
            [stepper_b]\ngear_ratio: 107:16, 60:16\nmicrosteps: 16\n\
            [stepper_c]\ngear_ratio: 107:16, 60:16\nmicrosteps: 16\n\
            [delta_calibrate]\nradius: 100\n";
        let finds = |macros: &mut Macros| {
            solved(macros);
            let mut out = Vec::from(
                ["shoulder_radius", "shoulder_height"].map(|key| number(macros, "printer", key)),
            );
            for key in ["angle", "position_endstop"] {
                out.extend(TOWERS.map(|tower| number(macros, tower, key)));
            }
            out
        };
        let mut macros = Macros::read(text).unwrap();
        let places = macros.delta_places().unwrap().into_iter().zip(HEIGHTS);
        let felt: Vec<_> = places.map(|([x, y], z)| [x, y, z]).collect();
        macros.found_delta(&felt, 0.0);
        let found = finds(&mut macros);
        are(
            &found,
            [
                33.9, 412.000811, 30.0, 150.0, 270.0, 251.415505, 251.155815, 251.718016,
            ],
            2e-6,
        );
        let was = macros
            .found
            .iter()
            .filter(|(section, ..)| section == SECTION);
        let was: Vec<String> = was
            .map(|(_, key, value)| format!("{key}: {value}\n"))
            .collect();
        let mut macros = Macros::read(&format!("{text}{}", was.concat())).unwrap();
        let line = "DELTA_ANALYZE CENTER_DISTS=74.2,74.1,73.9,74.0,73.8,74.3 \
            CENTER_PILLAR_WIDTHS=9,9.1,8.9 OUTER_DISTS=74.1,74,73.9,74.2,74,73.8 \
            OUTER_PILLAR_WIDTHS=9,9,9.1,8.9,9,9 CALIBRATE=extended";
        macros.analyze(line, &Stands::at_first()).unwrap();
        let found = finds(&mut macros);
        are(
            &found,
            [
                33.210641, 411.174711, 29.893679, 149.817994, 270.0, 250.599251, 250.297061,
                250.852017,
            ],
            1e-4,
        );
    }
}
