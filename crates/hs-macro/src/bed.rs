// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019 Eric Callahan <arksine.code@gmail.com>
//
// `Macros::adapted` is Klipper's, from klippy/extras/bed_mesh.py (https://www.klipper3d.org),
// rewritten in Rust.

//! What is on the bed, as the job says before it begins (`EXCLUDE_OBJECT_DEFINE`), and a mesh of
//! just that part of the bed (`BED_MESH_CALIBRATE ADAPTIVE=1`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::Macros;
use crate::value::Value;
use hs_cnc::{Object, Words, object};

/// The most objects, and the most corners of all of them.
const MOST: (usize, usize) = (200, 6000);
/// The longest line that is looked at.
const LONGEST: usize = 32_768;

/// Something on the bed.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) name: String,
    pub(crate) middle: Option<[f32; 2]>,
    pub(crate) outline: Vec<[f32; 2]>,
}

/// Reads a job for them as its bytes go by.
#[derive(Clone, Debug, Default)]
pub(crate) struct Parts {
    pub(crate) all: Vec<Part>,
    /// Where in the job it is, and the line so far, as long as that may be one of these.
    at: u32,
    line: Vec<u8>,
    skips: bool,
}

const DEFINE: &[u8] = b"EXCLUDE_OBJECT_DEFINE";

impl Parts {
    /// The bytes of the job from there on.
    pub(crate) fn read(&mut self, at: u32, bytes: &[u8]) {
        if at != self.at {
            // It goes on from somewhere: the beginning of the line is not known.
            (self.skips, self.at) = (at != 0, at);
            self.line.clear();
            if at == 0 {
                self.all.clear();
            }
        }
        self.at += bytes.len() as u32;
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let ends = piece.last() == Some(&b'\n');
            if !self.skips {
                self.line.extend_from_slice(piece);
                let said = self.line.trim_ascii_start();
                let same = said.len().min(DEFINE.len());
                self.skips =
                    !said[..same].eq_ignore_ascii_case(&DEFINE[..same]) || said.len() > LONGEST;
                if ends && !self.skips && said.len() > DEFINE.len() {
                    let part = part(said);
                    self.define(part);
                }
            }
            if ends {
                self.skips = false;
            }
            if ends || self.skips {
                self.line.clear();
            }
        }
    }

    fn define(&mut self, part: Option<Part>) {
        let corners: usize = self.all.iter().map(|part| part.outline.len()).sum();
        if let Some(part) = part
            && self.all.len() < MOST.0
            && corners + part.outline.len() <= MOST.1
        {
            let at = self.all.partition_point(|other| other.name <= part.name);
            self.all.insert(at, part);
        }
    }
}

fn part(line: &[u8]) -> Option<Part> {
    let words = Words::read(line)?;
    let text = |key: &str| -> Option<Vec<u8>> { Some(words.value(key)?.bytes().collect()) };
    let numbers = |key: &str| -> Vec<[f32; 2]> {
        let text = text(key).unwrap_or_default();
        let text = core::str::from_utf8(&text).unwrap_or("");
        let numbers = text.split(['[', ']', ',', ' ']).filter(|n| !n.is_empty());
        let numbers: Vec<f32> = numbers.map_while(|n| n.parse().ok()).collect();
        let pairs = numbers.as_chunks::<2>().0;
        pairs.to_vec()
    };
    let name = String::from_utf8_lossy(&text("NAME")?).to_uppercase();
    Some(Part {
        name,
        middle: numbers("CENTER").first().copied(),
        outline: numbers("POLYGON"),
    })
}

impl Part {
    fn value(&self) -> Value {
        let short = |v: f32| Value::Float(format!("{v}").parse().unwrap_or(v.into()));
        let pair = |at: [f32; 2]| Value::list(at.map(short).into());
        let mut all = Vec::from([(Value::text("name"), Value::text(&*self.name))]);
        if let Some(middle) = self.middle {
            all.push((Value::text("center"), pair(middle)));
        }
        if !self.outline.is_empty() {
            let outline = self.outline.iter().copied().map(pair);
            all.push((Value::text("polygon"), Value::list(outline.collect())));
        }
        Value::dict(all)
    }
}

impl Macros {
    /// Has it read a job as it goes by: `bytes` are those from `at` on.
    pub fn sees(&mut self, at: u32, bytes: &[u8]) {
        if self.has("exclude_object") {
            self.parts.read(at, bytes);
        }
    }

    pub(crate) fn objects(&self) -> Value {
        Value::list(self.parts.all.iter().map(Part::value).collect())
    }

    /// The names of these.
    pub(crate) fn named(&self, of: &[Option<Object>]) -> Value {
        let all = self.parts.all.iter();
        let all = all.filter(|part| of.contains(&Some(object(part.name.as_bytes()))));
        Value::list(all.map(|part| Value::text(&*part.name)).collect())
    }

    /// `BED_MESH_CALIBRATE ADAPTIVE=1` as one that says where: around what is on the bed. As it is
    /// if there is nothing to go by.
    pub(crate) fn adapted(&self, line: &str) -> Option<String> {
        let words = Words::read(line.as_bytes())?;
        let number = |key: &str| words.number(key).ok().flatten();
        if number("ADAPTIVE").unwrap_or(0.0) == 0.0 {
            return None;
        }
        let mesh = self.sections.iter().find(|s| s.name == "bed_mesh")?;
        let pair = |key: &str| -> Option<[f64; 2]> {
            let mut all = mesh.get(key)?.split(',').map(|v| v.trim().parse().ok());
            let one: f64 = all.next()??;
            Some([one, all.next().flatten().unwrap_or(one)])
        };
        let corners = self.parts.all.iter().flat_map(|part| &part.outline);
        let mut corners = corners.map(|at| at.map(f64::from)).peekable();
        corners.peek()?;
        let margin = pair("adaptive_margin").map_or(0.0, |[margin, _]| margin);
        let margin = number("ADAPTIVE_MARGIN").unwrap_or(margin);
        let radius = pair("mesh_radius").map(|[radius, _]| radius);
        let (min, max) = match radius {
            Some(r) => ([-r, -r], [r, r]),
            None => (pair("mesh_min")?, pair("mesh_max")?),
        };
        let count = match radius {
            Some(_) => pair("round_probe_count").unwrap_or([5.0; 2]),
            None => pair("probe_count").unwrap_or([3.0; 2]),
        };
        let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
        for at in corners {
            for i in 0..2 {
                (low[i], high[i]) = (low[i].min(at[i]), high[i].max(at[i]));
            }
        }
        for i in 0..2 {
            low[i] = (low[i] - margin).max(min[i]);
            high[i] = (high[i] + margin).min(max[i]);
        }
        let size = [0, 1].map(|i| high[i] - low[i]);
        let new = [0, 1].map(|i| libm::ceil(count[i] * (size[i] / (max[i] - min[i]))));
        let least = match new[0].max(new[1]) > 6.0 && new[0].min(new[1]) < 4.0 {
            true => 4.0,
            false => 3.0,
        };
        let new = new.map(|count| count.max(least));
        let size = [0, 1].map(|i| size[i].max(new[i]));
        let name = words.name;
        let name = core::str::from_utf8(name).unwrap_or("BED_MESH_CALIBRATE");
        match radius {
            Some(radius) => {
                let around = libm::sqrt(size[0] * size[0] + size[1] * size[1]) / 2.0;
                let middle = [0, 1].map(|i| low[i] + size[i] / 2.0);
                let off = libm::sqrt(middle[0] * middle[0] + middle[1] * middle[1]);
                if around + off >= radius {
                    return None;
                }
                // It takes an odd number for there to be a middle.
                let most = new[0].max(new[1]);
                let most = most + (most + 1.0) % 2.0;
                Some(format!(
                    "{name} MESH_RADIUS={around:.4} MESH_ORIGIN={:.4},{:.4} ROUND_PROBE_COUNT={most}",
                    middle[0], middle[1]
                ))
            }
            None => Some(format!(
                "{name} MESH_MIN={:.4},{:.4} MESH_MAX={:.4},{:.4} PROBE_COUNT={},{}",
                low[0],
                low[1],
                low[0] + size[0],
                low[1] + size[1],
                new[0],
                new[1]
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_is_on_the_bed_however_it_comes() {
        let job = b"; made\nEXCLUDE_OBJECT_DEFINE NAME=b CENTER=20,25.5 POLYGON=[[10,20],[30,20],[30,31],[10,31]]\n\
            EXCLUDE_OBJECT_DEFINE NAME='a 1'\nEXCLUDE_OBJECT_START NAME=b\nG1 X5\n";
        for piece in [1, 7, 64, 1000] {
            let mut parts = Parts::default();
            for (k, bytes) in job.chunks(piece).enumerate() {
                parts.read((k * piece) as u32, bytes);
            }
            let names: Vec<&str> = parts.all.iter().map(|part| &*part.name).collect();
            assert_eq!(names, ["A 1", "B"]);
            assert_eq!(parts.all[1].middle, Some([20.0, 25.5]));
            assert_eq!(parts.all[1].outline.len(), 4);
            // Another job begins.
            parts.read(0, b"G28\n");
            assert!(parts.all.is_empty());
        }
    }

    #[test]
    fn measures_the_bed_where_something_is() {
        let config = "[exclude_object]\n[bed_mesh]\nmesh_min: 10, 10\nmesh_max: 210, 230\nprobe_count: 9, 9\n";
        let mut macros = Macros::read(config).unwrap();
        let line = "BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=5";
        assert_eq!(macros.adapted(line), None);
        let job = b"EXCLUDE_OBJECT_DEFINE NAME=b POLYGON=[[50,60],[110,60],[110,90],[50,90]]\n";
        macros.sees(0, job);
        assert_eq!(macros.adapted("BED_MESH_CALIBRATE"), None);
        assert_eq!(
            macros.adapted(line).unwrap(),
            "BED_MESH_CALIBRATE MESH_MIN=45.0000,55.0000 MESH_MAX=115.0000,95.0000 PROBE_COUNT=4,3"
        );
    }
}
