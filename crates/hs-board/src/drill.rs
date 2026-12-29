// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads drill files: Excellon, as KiCad, Eagle, Altium, EasyEDA and others write them.

use crate::gerber::What;
use crate::{Point, far};
use alloc::string::String;
use alloc::vec::Vec;

/// A hole, or a slot from one place to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// Its middle, or that of its one end.
    pub from: Point,
    /// The same, or that of its other end.
    pub to: Point,
    /// How wide it is.
    pub wide: f64,
    /// Whether it is to have copper on its wall. Here that says only what it is for.
    pub plated: bool,
}

impl Hole {
    /// Whether it is longer than it is wide.
    pub fn is_slot(&self) -> bool {
        far(self.from, self.to) > 1e-6
    }
}

/// How numbers without a point are written.
#[derive(Clone, Copy)]
struct Form {
    unit: f64,
    /// Zeros in front are there (`LZ`), and those at the end left out.
    leading: bool,
    /// Digits in front of the point and behind it.
    digits: [u32; 2],
}

impl Form {
    fn number(&self, text: &str) -> Option<f64> {
        if text.contains('.') {
            return Some(text.parse::<f64>().ok()? * self.unit);
        }
        let (sign, digits) = match text.strip_prefix('-') {
            Some(digits) => (-1.0, digits),
            None => (1.0, text.strip_prefix('+').unwrap_or(text)),
        };
        if digits.is_empty() || digits.len() > 15 {
            return None;
        }
        let value: f64 = digits.parse().ok()?;
        let by = match self.leading {
            // The first digits are those in front of the point.
            true => digits.len() as f64 - f64::from(self.digits[0]),
            false => self.digits[1].into(),
        };
        Some(sign * value / libm::pow(10.0, by) * self.unit)
    }

    /// `X10Y20`, from where it is.
    fn place(&self, text: &str, at: Point, relative: bool) -> Option<Point> {
        let mut to = at;
        let mut rest = text;
        while let Some(letter) = rest.chars().next() {
            let axis = match letter {
                'X' => 0,
                'Y' => 1,
                _ => return None,
            };
            let end = rest[1..].find(['X', 'Y']).map_or(rest.len(), |k| k + 1);
            let value = self.number(rest[1..end].trim())?;
            to[axis] = if relative { at[axis] + value } else { value };
            rest = &rest[end..];
        }
        Some(to)
    }
}

/// Whether a text looks like a drill file.
pub(crate) fn is(text: &str) -> bool {
    let start = text.trim_start();
    start.starts_with("M48") || start.starts_with(';') && text.contains("\nM48") || {
        let mut lines = text.lines().take(200).map(str::trim);
        start.starts_with('%') && lines.any(|l| l.starts_with('T') && l.contains('C'))
    }
}

/// Reads a drill file: what holes there are, and whether it says that they are plated. What is wrong with it is said in a sentence.
pub fn holes(text: &str) -> Result<(Vec<Hole>, What), String> {
    let mut form = Form {
        unit: 25.4,
        leading: false,
        digits: [2, 4],
    };
    let (mut tools, mut out): (Vec<(u32, f64, bool)>, Vec<Hole>) = Default::default();
    let (mut what, mut plated) = (What::Unsaid, true);
    let mut tool = None;
    let (mut at, mut relative) = ([0.0; 2], false);
    // Whether it is a router, which may be down in the board.
    let (mut routes, mut down) = (false, false);
    // Some begin with a `%` of their own, before the head.
    let mut head = text.contains("M48");
    let mut began = false;
    let bad = |line: &str| {
        let line: String = line.chars().take(40).collect();
        alloc::format!("“{line}” makes no sense in it.")
    };
    for line in text.lines().map(str::trim) {
        if let Some(said) = line.strip_prefix(';') {
            let said = said.trim().trim_start_matches("#@!").trim();
            if let Some(function) = said.strip_prefix("TF.FileFunction,") {
                what = What::said(function);
                plated = what != What::Holes(false);
            } else if let Some(kind) = said.strip_prefix("TYPE=") {
                plated = !kind.starts_with("NON");
                what = What::Holes(plated);
            } else if let Some(form_) = said.strip_prefix("FILE_FORMAT=") {
                let digits = form_.split_once(':');
                let digits = digits.and_then(|(a, b)| Some([a.parse().ok()?, b.parse().ok()?]));
                form.digits = digits.unwrap_or(form.digits);
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if head {
            began |= line == "M48";
            if line == "%" || line == "M95" {
                head = !began;
                continue;
            }
            let word = line.split(',').next().unwrap_or("");
            if matches!(word, "METRIC" | "INCH") {
                let metric = word == "METRIC";
                form.unit = if metric { 1.0 } else { 25.4 };
                form.digits = if metric { [3, 3] } else { [2, 4] };
                for more in line.split(',').skip(1) {
                    match more {
                        "LZ" => form.leading = true,
                        "TZ" => form.leading = false,
                        // `000.000`: how many digits there are.
                        more => {
                            if let Some((a, b)) = more.split_once('.') {
                                form.digits = [a.len() as u32, b.len() as u32];
                            }
                        }
                    }
                }
                continue;
            }
            if line == "M71" || line == "M72" {
                form.unit = if line == "M71" { 1.0 } else { 25.4 };
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix('T') {
            let end = rest.find(|c: char| !c.is_ascii_digit());
            let (number, more) = rest.split_at(end.unwrap_or(rest.len()));
            let number: u32 = number.parse().map_err(|_| bad(line))?;
            // `T1F00S00C0.8`
            if let Some((_, wide)) = more.split_once('C') {
                let end = wide.find(|c: char| !c.is_ascii_digit() && c != '.');
                let wide: f64 = wide[..end.unwrap_or(wide.len())]
                    .parse()
                    .map_err(|_| bad(line))?;
                tools.retain(|(n, _, _)| *n != number);
                tools.push((number, wide * form.unit, plated));
            }
            if !head {
                // T0 puts the last one away.
                tool = tools.iter().find(|(n, _, _)| *n == number).copied();
                if tool.is_none() && number != 0 {
                    return Err(alloc::format!(
                        "It drills with T{number}, and does not say how wide that is."
                    ));
                }
            }
            continue;
        }
        if head {
            continue;
        }
        let mut hole = |from: Point, to: Point| match tool {
            Some((_, wide, plated)) if wide > 0.0 => {
                out.push(Hole {
                    from,
                    to,
                    wide,
                    plated,
                });
                Ok(())
            }
            _ => Err(String::from("It drills before it says with what.")),
        };
        match line {
            "M30" | "M00" => break,
            "M71" | "METRIC" => form.unit = 1.0,
            "M72" | "INCH" => form.unit = 25.4,
            "G90" => relative = false,
            "G91" => relative = true,
            "G05" | "G81" => (routes, down) = (false, false),
            "M15" => down = true,
            "M16" | "M17" => down = false,
            _ if line.starts_with(['X', 'Y']) => {
                if let Some((from, to)) = line.split_once("G85") {
                    let from = form.place(from, at, relative).ok_or_else(|| bad(line))?;
                    at = form.place(to, from, relative).ok_or_else(|| bad(line))?;
                    hole(from, at)?;
                } else {
                    let to = form.place(line, at, relative).ok_or_else(|| bad(line))?;
                    if !routes {
                        hole(to, to)?;
                    } else if down {
                        hole(at, to)?;
                    }
                    at = to;
                }
            }
            _ if line.starts_with("G00") || line.starts_with("G01") => {
                routes = true;
                let to = form
                    .place(&line[3..], at, relative)
                    .ok_or_else(|| bad(line))?;
                if down && line.starts_with("G01") {
                    hole(at, to)?;
                }
                at = to;
            }
            // The same again beside it: `R05X0.1`.
            _ if line.starts_with('R') => {
                let end = line.find(['X', 'Y']).ok_or_else(|| bad(line))?;
                let count: u32 = line[1..end].parse().map_err(|_| bad(line))?;
                let by = form
                    .place(&line[end..], [0.0; 2], false)
                    .ok_or_else(|| bad(line))?;
                for _ in 0..count.min(10_000) {
                    at = [at[0] + by[0], at[1] + by[1]];
                    hole(at, at)?;
                }
            }
            _ if line.starts_with(['G', 'M', '%']) || line.starts_with("FMAT") => {}
            _ => return Err(bad(line)),
        }
    }
    if out
        .iter()
        .any(|h| !h.from.iter().chain(&h.to).all(|v| v.is_finite()))
    {
        return Err("A hole is nowhere.".into());
    }
    Ok((out, what))
}
