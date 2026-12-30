// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019 Eric Callahan <arksine.code@gmail.com>
//
// What `BED_MESH_PROFILE`, `BED_MESH_OUTPUT` and `BED_MESH_MAP` do and say, and how a profile is written down, is as
// Klipper's klippy/extras/bed_mesh.py has it (https://www.klipper3d.org), rewritten in Rust.

//! How uneven a bed was when it was measured, by the names that somebody has given that. The controller
//! only knows the one that it follows.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{borrow::ToOwned, vec};
use hs_cnc::{Bed, BedArea, Config, Curve, FAULTS, FOLLOWED, Stands};

use crate::config::Section;
use crate::value::{Error, Value, fail};
use crate::{Macros, told};

/// How many heights go in one line: `HEIGHTS` of the controller's.
const HEIGHTS: usize = 8;
const VERSION: &str = "1";

/// A bed as it was measured.
#[derive(Clone, Debug, PartialEq)]
struct Sheet {
    bed: Bed,
    heights: Vec<f32>,
}

/// One that has a name, and whether that is in the settings.
#[derive(Clone, Debug)]
struct Profile {
    name: String,
    sheet: Sheet,
    is_written: bool,
}

/// What the next one is called that the controller says.
#[derive(Clone, Debug, PartialEq)]
enum Next {
    /// It is new, and is kept by this name.
    New(String),
    /// It is kept already.
    Known(String),
    /// It is only of a part of the bed.
    Part,
}

/// All that is known of the bed.
#[derive(Clone, Debug, Default)]
pub(crate) struct Meshes {
    /// Where it is measured, and where it is not to be.
    pub(crate) area: Option<(BedArea, [Option<[[f32; 2]; 2]>; FAULTS])>,
    profiles: Vec<Profile>,
    /// The last one, what it is called, and the controller's number for it.
    now: Option<(Sheet, String)>,
    no: u16,
    next: Option<Next>,
    /// Those that are to go from the settings.
    gone: Vec<String>,
}

/// Lines that have the controller follow a bed that is so high. Where that is no number nobody knows.
pub(crate) fn lines(bed: &Bed, heights: &[f32]) -> String {
    let Bed {
        min,
        max,
        count,
        curve,
        ..
    } = bed;
    let mut out = String::from("SET_HEIGHT AT=0\n");
    for (i, row) in heights.chunks(HEIGHTS).enumerate() {
        // Those beside one that nobody knows go by themselves.
        let mut at = i * HEIGHTS;
        for some in row.split(|height| !height.is_finite()) {
            if !some.is_empty() {
                let all: Vec<String> = some.iter().map(|height| format!("{height:.6}")).collect();
                out += &format!("SET_HEIGHT AT={at} Z={}\n", all.join(","));
            }
            at += some.len() + 1;
        }
    }
    let way = match curve.tension {
        None => "lagrange".into(),
        Some(tension) => format!("bicubic BICUBIC_TENSION={tension}"),
    };
    out + &format!(
        "BED_MESH_CALIBRATE METHOD=given MESH_MIN={},{} MESH_MAX={},{} PROBE_COUNT={},{} MESH_PPS={},{} \
         ALGORITHM={way}",
        min[0], min[1], max[0], max[1], count[0], count[1], curve.between[0], curve.between[1]
    )
}

impl Sheet {
    /// How high it is with the places in between.
    fn followed(&self) -> Option<(hs_cnc::Mesh, Vec<f32>)> {
        let mut heights = self.heights.clone();
        let mut out = vec![0.0; FOLLOWED];
        let mesh = self.bed.mesh(None, &mut heights, &mut out).ok()?;
        let [across, along] = mesh.count();
        out.truncate(across * along);
        Some((mesh, out))
    }

    fn rows(&self) -> impl Iterator<Item = &[f32]> {
        self.heights.chunks(self.bed.count[0].into())
    }

    /// The way that Klipper calls what is in between.
    fn algorithm(&self) -> &'static str {
        match self.bed.curve {
            Curve {
                between: [0, 0], ..
            } => "direct",
            Curve { tension: None, .. } => "lagrange",
            Curve { .. } => "bicubic",
        }
    }

    /// The settings that Klipper has for it, but for its heights.
    fn settings(&self) -> [(&'static str, String); 10] {
        let Bed {
            min,
            max,
            count,
            curve,
            ..
        } = self.bed;
        [
            ("x_count", count[0].to_string()),
            ("y_count", count[1].to_string()),
            ("mesh_x_pps", curve.between[0].to_string()),
            ("mesh_y_pps", curve.between[1].to_string()),
            ("algo", self.algorithm().into()),
            ("tension", format!("{}", curve.tension.unwrap_or(0.2))),
            ("min_x", format!("{}", min[0])),
            ("max_x", format!("{}", max[0])),
            ("min_y", format!("{}", min[1])),
            ("max_y", format!("{}", max[1])),
        ]
    }

    fn value(rows: impl Iterator<Item = Vec<f32>>) -> Value {
        let short = |height: f32| {
            let short = libm::round(f64::from(height) * 1e6) / 1e6;
            Value::Float(short)
        };
        Value::list(
            rows.map(|row| Value::list(row.into_iter().map(short).collect()))
                .collect(),
        )
    }

    fn points(&self) -> Value {
        Self::value(self.rows().map(<[f32]>::to_vec))
    }
}

/// One of Klipper's that is in the settings, as in `[bed_mesh default]`.
fn read(section: &Section, area: Option<&BedArea>) -> Option<Sheet> {
    let get = |key: &str| section.get(key).map(str::trim);
    let number = |key: &str| get(key)?.parse::<f32>().ok().filter(|n| n.is_finite());
    if get("version") != Some(VERSION) {
        return None;
    }
    let whole = |key: &str| get(key)?.parse::<u16>().ok();
    let count = [whole("x_count")?, whole("y_count")?];
    let between = [whole("mesh_x_pps")?, whole("mesh_y_pps")?];
    let heights = section.get("points")?.split([',', '\n']).map(str::trim);
    let heights = heights.filter(|height| !height.is_empty());
    let heights: Option<Vec<f32>> = heights.map(|height| height.parse().ok()).collect();
    let sheet = Sheet {
        bed: Bed {
            min: [number("min_x")?, number("min_y")?],
            max: [number("max_x")?, number("max_y")?],
            count,
            curve: Curve {
                between: between.map(|between| between.min(50) as u8),
                tension: match get("algo")? {
                    "bicubic" => Some(number("tension").unwrap_or(0.2)),
                    _ => None,
                },
            },
            fade: area.map_or([0.0; 2], |area| area.fade),
            target: area.and_then(|area| area.target),
            shift: [0.0; 3],
        },
        heights: heights?,
    };
    (sheet.heights.len() == sheet.bed.places()).then_some(sheet)
}

impl Meshes {
    pub(crate) fn of(text: &str, sections: &[Section]) -> Self {
        let area = hs_cnc::bed_area(&Config::new(text));
        let all = sections.iter().filter_map(|section| {
            Some(Profile {
                name: section.name.strip_prefix("bed_mesh ")?.trim().into(),
                sheet: read(section, area.as_ref().map(|(area, _)| area))?,
                is_written: true,
            })
        });
        Self {
            profiles: all.collect(),
            area,
            ..Self::default()
        }
    }

    /// Takes over what the ones before knew that is not in the settings.
    pub(crate) fn go_on(&mut self, old: Self) {
        (self.now, self.no, self.next) = (old.now, old.no, old.next);
        for one in old.profiles {
            if !one.is_written && !self.profiles.iter().any(|it| it.name == one.name) {
                self.profiles.push(one);
            }
        }
    }

    fn named(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|one| one.name == name)
    }

    fn keep(&mut self, name: &str, sheet: Sheet) {
        self.gone.retain(|gone| gone != name);
        self.profiles.retain(|one| one.name != name);
        self.profiles.push(Profile {
            name: name.into(),
            sheet,
            is_written: false,
        });
    }

    /// What `printer.bed_mesh` is while the bed is followed, or is not.
    pub(crate) fn value(&self, follows: bool) -> Value {
        let pair = |[a, b]: [f32; 2]| {
            let short = |at: f32| Value::Float(format!("{at}").parse().unwrap_or(at.into()));
            Value::Tuple(vec![short(a), short(b)].into())
        };
        let nothing = || Value::list(vec![Value::list(Vec::new())]);
        let now = self.now.as_ref().filter(|_| follows);
        let (points, all, ends, name) = match now {
            None => (nothing(), nothing(), [[0.0; 2]; 2], ""),
            Some((sheet, name)) => {
                let all = sheet.followed().map(|(mesh, heights)| {
                    Sheet::value(heights.chunks(mesh.count()[0]).map(<[f32]>::to_vec))
                });
                (
                    sheet.points(),
                    all.unwrap_or_else(nothing),
                    [sheet.bed.min, sheet.bed.max],
                    &**name,
                )
            }
        };
        let profiles = self.profiles.iter().map(|one| {
            let settings = one.sheet.settings().into_iter().map(|(key, value)| {
                let value = match (value.parse::<i64>(), value.parse::<f64>()) {
                    (Ok(value), _) if key.contains("count") || key.contains("pps") => {
                        Value::Int(value)
                    }
                    (_, Ok(value)) => Value::Float(value),
                    _ => Value::text(value),
                };
                (Value::text(key), value)
            });
            let value = Value::named([
                ("points", one.sheet.points()),
                ("mesh_params", Value::dict(settings.collect())),
            ]);
            (Value::text(&*one.name), value)
        });
        Value::named([
            ("profile_name", Value::text(name)),
            ("mesh_min", pair(ends[0])),
            ("mesh_max", pair(ends[1])),
            ("probed_matrix", points),
            ("mesh_matrix", all),
            ("profiles", Value::dict(profiles.collect())),
        ])
    }
}

impl Macros {
    /// The bed was measured, or somebody has said how it is: how high it is there, by Y and then by X
    /// (`hs_cnc::Controller::bed_measured`). To be told as soon as `Status::meshed` is another.
    pub fn measured(&mut self, no: u16, bed: &Bed, heights: &[f32]) {
        let meshes = &mut self.meshes;
        if meshes.no == no && meshes.now.is_some() {
            return;
        }
        meshes.no = no;
        let sheet = Sheet {
            bed: *bed,
            heights: heights.into(),
        };
        // It is only looked up somewhere else.
        if let Some((now, _)) = &mut meshes.now
            && now.heights == sheet.heights
            && meshes.next.is_none()
        {
            now.bed = sheet.bed;
            return;
        }
        let name = match meshes.next.take() {
            Some(Next::Known(name)) => name,
            Some(Next::Part) => format!("adaptive-{no:X}"),
            Some(Next::New(name)) => {
                meshes.keep(&name, sheet.clone());
                self.says.say(&format!(
                    "Bed Mesh state has been saved to profile [{name}] for the current session. \
                     SAVE_CONFIG writes that down"
                ));
                name
            }
            // The printer has done so by itself.
            None => {
                meshes.keep("default", sheet.clone());
                "default".into()
            }
        };
        meshes.now = Some((sheet, name));
    }

    /// Which number of [`Self::measured`] it knows of.
    pub fn knows_measured(&self) -> Option<u16> {
        self.meshes.now.as_ref().map(|_| self.meshes.no)
    }

    /// `BED_MESH_CALIBRATE` begins: what comes of it is kept by a name.
    pub(crate) fn names_mesh(&mut self, line: &str, is_part: bool) -> Result<(), Error> {
        if told(line, "METHOD").is_ok_and(|how| how.eq_ignore_ascii_case("given")) {
            return Ok(());
        }
        let name = told(line, "PROFILE").unwrap_or_else(|_| "default".into());
        if name.trim().is_empty() {
            return fail("Value for parameter 'PROFILE' must be specified");
        }
        self.meshes.next = Some(match is_part {
            true => Next::Part,
            false => Next::New(name),
        });
        Ok(())
    }

    /// `BED_MESH_PROFILE`. `false` if it is the controller's to see to: one that nobody knows is measured then.
    pub(crate) fn mesh_profile(&mut self, line: &str, stands: &Stands) -> Result<bool, Error> {
        let options = ["LOAD", "SAVE", "REMOVE"];
        let option = options
            .iter()
            .find_map(|key| Some((*key, told(line, key).ok()?)));
        let Some((key, name)) = option else {
            self.says.say(&format!("Invalid syntax '{line}'"));
            return Ok(true);
        };
        if name.trim().is_empty() {
            return fail(format!("Value for parameter '{key}' must be specified"));
        }
        let meshes = &mut self.meshes;
        match key {
            "LOAD" => {
                let Some(known) = meshes.named(&name) else {
                    if meshes.profiles.is_empty() {
                        return Ok(false);
                    }
                    return fail(format!("bed_mesh: Unknown profile [{name}]"));
                };
                let is_now = |(sheet, _): &(Sheet, String)| sheet.heights == known.sheet.heights;
                if meshes.now.as_ref().is_some_and(is_now) && stands.meshed == meshes.no {
                    // The controller still has it.
                    if let Some((_, now)) = &mut meshes.now {
                        *now = name;
                    }
                    return Ok(false);
                }
                let lines = lines(&known.sheet.bed, &known.sheet.heights);
                meshes.next = Some(Next::Known(name));
                self.then(lines);
            }
            "SAVE" if name == "default" => self
                .says
                .say("Profile 'default' is reserved, please choose another profile name."),
            "SAVE" => match meshes.now.clone().filter(|_| stands.follows) {
                None => self.says.say(&format!(
                    "Unable to save to profile [{name}], the bed has not been probed"
                )),
                Some((sheet, _)) => {
                    meshes.keep(&name, sheet);
                    self.says.say(&format!(
                        "Bed Mesh state has been saved to profile [{name}] for the current session. \
                         SAVE_CONFIG writes that down"
                    ));
                }
            },
            _ if meshes.named(&name).is_none() => self
                .says
                .say(&format!("No profile named [{name}] to remove")),
            _ => {
                meshes.profiles.retain(|one| one.name != name);
                self.says.say(&format!(
                    "Profile [{name}] removed from storage for this session. SAVE_CONFIG writes that down"
                ));
                meshes.gone.push(name);
            }
        }
        Ok(true)
    }

    /// `BED_MESH_OUTPUT` and `BED_MESH_MAP`.
    pub(crate) fn shows_mesh(&mut self, name: &str, line: &str, stands: &Stands) {
        let is_wanted = told(line, "PGP").is_ok_and(|is| !matches!(is.trim(), "0" | ""));
        if name == "BED_MESH_OUTPUT" && is_wanted {
            return self.shows_places();
        }
        let now = self.meshes.now.clone().filter(|_| stands.follows);
        let Some((sheet, _)) = now else {
            return self.says.say("Bed has not been probed");
        };
        let round = |height: &f32| libm::round(f64::from(*height) * 1e6) / 1e6;
        let Bed { min, max, .. } = sheet.bed;
        if name == "BED_MESH_MAP" {
            let rows = sheet.rows().map(|row| {
                let row: Vec<String> = row
                    .iter()
                    .map(|height| format!("{}", round(height)))
                    .collect();
                format!("[{}]", row.join(", "))
            });
            let rows: Vec<String> = rows.collect();
            return self.says.say_all(&format!(
                "mesh_map_output {{\"mesh_min\": [{}, {}], \"mesh_max\": [{}, {}], \"z_positions\": [{}]}}",
                min[0],
                min[1],
                max[0],
                max[1],
                rows.join(", ")
            ));
        }
        let mut text = String::from("Mesh Leveling Probed Z positions:\n");
        for row in sheet.rows() {
            row.iter()
                .for_each(|height| text += &format!(" {:.6}", round(height)));
            text += "\n";
        }
        self.says.say_all(&text);
        let Some((mesh, heights)) = sheet.followed() else {
            return;
        };
        let [across, along] = mesh.count();
        let mean = heights.iter().sum::<f32>() / heights.len() as f32;
        let [low, high] = mesh.range();
        let high_move = self.number("bed_mesh", "horizontal_move_z").unwrap_or(5.0);
        let mut text = format!(
            "Mesh X,Y: {across},{along}\nSearch Height: {high_move:.0}\nMesh Offsets: X={:.4}, Y={:.4}\n\
             Mesh Average: {mean:.2}\nMesh Range: min={low:.4} max={high:.4}\n\
             Interpolation Algorithm: {}\nMeasured points:\n",
            sheet.bed.shift[0],
            sheet.bed.shift[1],
            sheet.algorithm()
        );
        for row in heights.chunks(across).rev() {
            row.iter()
                .for_each(|height| text += &format!("  {:.6}", round(height)));
            text += "\n";
        }
        self.says.say_all(&text);
    }

    fn shows_places(&mut self) {
        let Some((area, faults)) = &self.meshes.area else {
            return;
        };
        let [dx, dy] = self.probe().map_or([0.0; 2], |(name, _)| {
            ["x_offset", "y_offset"].map(|key| self.number(name, key).unwrap_or(0.0))
        });
        let mut text =
            String::from("bed_mesh: generated points\nIndex |  Tool Adjusted  |   Probe\n");
        for (i, (_, [x, y])) in hs_cnc::bed_spots(&area.stepped(), faults)
            .into_iter()
            .enumerate()
        {
            let [x, y] = [x, y].map(f64::from);
            let tool = format!("({:.1}, {:.1})", x - dx, y - dy);
            text += &format!("  {i:<4}| {tool:<16}| ({x:.1}, {y:.1})\n");
        }
        if let Some([x, y]) = area.zero {
            text += &format!("bed_mesh: zero_reference_position is ({x:.2}, {y:.2})\n");
        }
        self.says.say_all(&text);
    }

    /// What `SAVE_CONFIG` is to write down of them.
    pub(crate) fn finds_meshes(&mut self) {
        for name in core::mem::take(&mut self.meshes.gone) {
            self.found
                .push((format!("bed_mesh {name}"), String::new(), String::new()));
        }
        let mut new = Vec::new();
        for one in self
            .meshes
            .profiles
            .iter_mut()
            .filter(|one| !one.is_written)
        {
            one.is_written = true;
            let mut points = String::new();
            for row in one.sheet.rows() {
                let row: Vec<String> = row.iter().map(|height| format!("{height:.6}")).collect();
                points += &format!("\n  {}", row.join(", "));
            }
            let section = format!("bed_mesh {}", one.name);
            let all = one.sheet.settings().into_iter();
            // The last comes first in a section that is there already.
            new.extend(
                all.rev()
                    .map(|(key, value)| (section.clone(), key.to_owned(), value)),
            );
            new.push((section.clone(), "points".into(), points));
            new.push((section, "version".into(), VERSION.into()));
        }
        for (section, key, value) in new {
            self.finds(&section, &key, value);
        }
    }
}
