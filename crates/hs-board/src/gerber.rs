// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads Gerber files: RS-274X, with what X2 and X3 say of a file, and what older programs wrote.

use crate::macros::Macro;
use crate::{Point, far};
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use hs_cut::{Line, Shape};

/// Something that is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    /// A line with round ends, or a disc if they are the same: its ends, and half of its width.
    Stroke([Point; 2], f64),
    /// An area.
    Area(Shape),
    /// Several, that are added (true) or taken away again from what of it is there already.
    Group(Vec<(bool, Thing)>),
}

impl Thing {
    /// The same with every place moved. `scale`: by how much that makes it larger.
    #[must_use]
    pub fn moved(&self, to: &impl Fn(Point) -> Point, scale: f64) -> Self {
        match self {
            Self::Stroke(ends, half) => Self::Stroke(ends.map(to), half * scale),
            Self::Area(shape) => Self::Area(Shape {
                lines: shape
                    .lines
                    .iter()
                    .map(|line| Line {
                        points: line.points.iter().copied().map(to).collect(),
                        closed: line.closed,
                    })
                    .collect(),
                evenodd: shape.evenodd,
            }),
            Self::Group(all) => {
                let all = all.iter();
                Self::Group(
                    all.map(|(adds, one)| (*adds, one.moved(to, scale)))
                        .collect(),
                )
            }
        }
    }

    /// The lowest and the highest X and Y of it.
    pub fn room(&self) -> [Point; 2] {
        match self {
            Self::Stroke(ends, half) => {
                let [low, high] = room(ends.iter().copied());
                [low.map(|v| v - half), high.map(|v| v + half)]
            }
            Self::Area(shape) => room(shape.lines.iter().flat_map(|l| l.points.iter().copied())),
            Self::Group(all) => {
                let shown = all.iter().filter(|(adds, _)| *adds);
                room(shown.flat_map(|(_, one)| one.room()))
            }
        }
    }
}

/// The lowest and the highest X and Y of some places.
pub(crate) fn room(points: impl IntoIterator<Item = Point>) -> [Point; 2] {
    let none = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    points.into_iter().fold(none, |[low, high], p| {
        [
            [low[0].min(p[0]), low[1].min(p[1])],
            [high[0].max(p[0]), high[1].max(p[1])],
        ]
    })
}

/// Which side of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The one that is seen from above.
    Front,
    /// The other one.
    Back,
    /// One in between, of a board with more than two.
    Inner,
}

/// What a file says that it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    /// It does not say.
    #[default]
    Unsaid,
    /// Copper.
    Copper(Side),
    /// The edge of the board.
    Edge,
    /// Holes: whether they are plated.
    Holes(bool),
    /// Something that takes no milling: solder mask, paste, print, drawings.
    Other,
}

impl What {
    /// From `Copper,L1,Top`, as X2 has it.
    pub(crate) fn said(text: &str) -> Self {
        let mut words = text.split(',').map(str::trim);
        match words.next().unwrap_or("") {
            "Copper" => Self::Copper(match words.nth(1) {
                Some("Top") => Side::Front,
                Some("Bot") => Side::Back,
                _ => Side::Inner,
            }),
            "Profile" => Self::Edge,
            "Plated" | "MixedPlating" => Self::Holes(true),
            "NonPlated" => Self::Holes(false),
            "" => Self::Unsaid,
            _ => Self::Other,
        }
    }
}

/// What is in a Gerber file, in millimetres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// What is drawn (true) and wiped out again (false), one after the other.
    pub things: Vec<(bool, Thing)>,
    /// Where the middle of whatever draws a line goes: of a board's edge that is the edge.
    pub ways: Vec<[Point; 2]>,
    /// What it says that it is.
    pub what: What,
}

/// How far a straight piece may be from the curve, in millimetres.
const FINE: f64 = 0.002;
/// No file for a board that somebody mills at home has more in it.
const MOST: usize = 2_000_000;

/// A circle, as a line of straight pieces.
pub(crate) fn circle(middle: Point, radius: f64) -> Line {
    Line {
        // Fine enough if it is in inches.
        points: arc(middle, radius, 0.0, core::f64::consts::TAU, 0.0002),
        closed: true,
    }
}

/// From one angle, so far round. Without the last place of a whole circle.
fn arc(middle: Point, radius: f64, from: f64, way: f64, fine: f64) -> Vec<Point> {
    let step = 2.0 * libm::acos((1.0 - fine / radius.max(fine)).max(0.5));
    let count = libm::ceil(libm::fabs(way) / step).clamp(4.0, 2000.0) as usize;
    let whole = libm::fabs(way) > core::f64::consts::TAU - 1e-9;
    (0..if whole { count } else { count + 1 })
        .map(|k| {
            let a = from + way * k as f64 / count as f64;
            [
                middle[0] + radius * libm::cos(a),
                middle[1] + radius * libm::sin(a),
            ]
        })
        .collect()
}

/// The corners of a polygon that is as wide as its circle.
pub(crate) fn polygon(middle: Point, wide: f64, corners: f64, by: f64) -> Option<Vec<Point>> {
    if !(3.0..=100.0).contains(&corners) || !wide.is_finite() {
        return None;
    }
    let count = corners as usize;
    let at = |k: usize| {
        let a = core::f64::consts::TAU * k as f64 / count as f64 + by.to_radians();
        let half = wide / 2.0;
        [
            middle[0] + half * libm::cos(a),
            middle[1] + half * libm::sin(a),
        ]
    };
    Some((0..count).map(at).collect())
}

/// What draws.
#[derive(Clone, Debug)]
enum Tip {
    /// A disc: half of its width.
    Round(f64),
    /// Something else, about 0. If it is a rectangle, half of its width and height, for lines.
    Shape(Vec<(bool, Thing)>, Option<Point>),
    /// Something that the file has drawn before.
    Block(Vec<(bool, Thing)>),
}

struct Reader {
    layer: Layer,
    macros: Vec<Macro>,
    tips: Vec<(u32, Tip)>,
    tip: Option<usize>,
    /// Millimetres in the file's unit.
    unit: f64,
    /// How many digits there are in front of the point and behind it, for X and for Y.
    digits: [[u32; 2]; 2],
    /// Zeros at the end are left out, and not those in front.
    trailing: bool,
    relative: bool,
    at: Point,
    /// 1: straight. 2 and 3: with the clock and against it.
    motion: u8,
    /// Arcs of a quarter at most, whose middle has no sign.
    quarters: bool,
    region: Option<Vec<Point>>,
    /// The last of D01 to D03.
    does: u8,
    dark: bool,
    mirror: [bool; 2],
    turn: f64,
    scale: f64,
    /// Copies side by side: how many, and how far apart; and from where on in `things`.
    copies: Option<([u32; 2], Point, usize)>,
    /// Blocks that are being drawn: their number, and what was drawn before.
    blocks: Vec<(u32, Vec<(bool, Thing)>)>,
    ended: bool,
}

/// Without what goes to and fro in the same place, by which an area with a hole in it is
/// written as one line.
fn open_cuts(points: &[Point]) -> Vec<Line> {
    let count = points.len();
    let key = |p: Point| p.map(|v| libm::round(v * 1e5) as i64);
    let mut ends: Vec<([i64; 2], [i64; 2], usize)> = (0..count)
        .map(|k| (key(points[k]), key(points[(k + 1) % count]), k))
        .collect();
    ends.sort_unstable();
    let mut gone = vec![false; count];
    for (a, b, k) in ends.iter().copied() {
        if gone[k] || a == b {
            gone[k] = true;
            continue;
        }
        let from = ends.partition_point(|(c, d, _)| (*c, *d) < (b, a));
        let back = ends[from..]
            .iter()
            .take_while(|(c, d, _)| (*c, *d) == (b, a));
        if let Some((_, _, other)) = back.copied().find(|(_, _, other)| !gone[*other]) {
            (gone[k], gone[other]) = (true, true);
        }
    }
    if !gone.contains(&true) {
        return [Line {
            points: points.into(),
            closed: true,
        }]
        .into();
    }
    // What is left, joined up again.
    let mut left: Vec<([i64; 2], usize)> = (0..count)
        .filter(|k| !gone[*k])
        .map(|k| (key(points[k]), k))
        .collect();
    left.sort_unstable();
    let mut used = vec![false; count];
    let mut out = Vec::new();
    for start in 0..left.len() {
        if used[left[start].1] {
            continue;
        }
        let mut line = Vec::new();
        let mut k = left[start].1;
        loop {
            used[k] = true;
            line.push(points[k]);
            let to = key(points[(k + 1) % count]);
            let from = left.partition_point(|(p, _)| *p < to);
            let next = left[from..].iter().take_while(|(p, _)| *p == to);
            match next.map(|(_, k)| *k).find(|k| !used[*k]) {
                Some(next) => k = next,
                None => break,
            }
        }
        if line.len() > 2 {
            out.push(Line {
                points: line,
                closed: true,
            });
        }
    }
    out
}

impl Reader {
    fn number(&self, text: &str, axis: usize) -> Option<f64> {
        if text.contains('.') {
            return Some(text.parse::<f64>().ok()? * self.unit);
        }
        let (sign, digits) = match text.as_bytes().first()? {
            b'-' => (-1.0, &text[1..]),
            b'+' => (1.0, &text[1..]),
            _ => (1.0, text),
        };
        if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let [whole, part] = self.digits[axis];
        let mut value = digits.parse::<f64>().ok()?;
        if self.trailing {
            let missing = (whole + part) as i32 - digits.len() as i32;
            value *= libm::pow(10.0, missing.into());
        }
        Some(sign * value / libm::pow(10.0, part.into()) * self.unit)
    }

    /// Where something that is drawn about 0 comes to lie.
    fn placed(&self, things: &[(bool, Thing)], at: Point) -> Vec<(bool, Thing)> {
        let (sin, cos) = (
            libm::sin(self.turn.to_radians()),
            libm::cos(self.turn.to_radians()),
        );
        let to = |[x, y]: Point| {
            let x = if self.mirror[0] { -x } else { x } * self.scale;
            let y = if self.mirror[1] { -y } else { y } * self.scale;
            [x * cos - y * sin + at[0], x * sin + y * cos + at[1]]
        };
        let things = things.iter();
        things
            .map(|(adds, one)| (*adds, one.moved(&to, self.scale)))
            .collect()
    }

    fn draw(&mut self, thing: Thing) {
        self.layer.things.push((self.dark, thing));
    }

    fn flash(&mut self, at: Point) -> Result<(), String> {
        let tip = self.tip.ok_or("It draws before it says with what.")?;
        match self.tips[tip].1.clone() {
            Tip::Round(half) => self.draw(Thing::Stroke([at; 2], half * self.scale)),
            Tip::Shape(things, _) => {
                let mut things = self.placed(&things, at);
                match things.len() {
                    0 => {}
                    1 if things[0].0 => self.draw(things.remove(0).1),
                    _ => self.draw(Thing::Group(things)),
                }
            }
            Tip::Block(things) => {
                let dark = self.dark;
                let things = self.placed(&things, at).into_iter();
                let things = things.map(|(adds, one)| (adds == dark, one));
                self.layer.things.extend(things);
            }
        }
        Ok(())
    }

    fn line(&mut self, points: &[Point]) -> Result<(), String> {
        let tip = self.tip.ok_or("It draws before it says with what.")?;
        let tip = self.tips[tip].1.clone();
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if self.blocks.is_empty() {
                self.layer.ways.push([a, b]);
            }
            match &tip {
                Tip::Round(half) => self.draw(Thing::Stroke([a, b], half * self.scale)),
                // A rectangle along a line: the corners that stick out furthest.
                Tip::Shape(_, Some([w, h])) => {
                    let (w, h) = (w * self.scale, h * self.scale);
                    let way = [b[0] - a[0], b[1] - a[1]];
                    let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
                    let (x, y) = (sign(way[0]) * w, sign(way[1]) * h);
                    let of = |p: Point, x: f64, y: f64| [p[0] + x, p[1] + y];
                    let points = [
                        of(a, -x, -y),
                        of(a, x, -y),
                        of(b, x, -y),
                        of(b, x, y),
                        of(b, -x, y),
                        of(a, -x, y),
                    ];
                    self.draw(Thing::Area(Shape {
                        lines: [Line {
                            points: points.into(),
                            closed: true,
                        }]
                        .into(),
                        evenodd: false,
                    }));
                }
                _ => return Err("It draws a line with something that is neither round nor a rectangle, which no program should.".into()),
            }
        }
        Ok(())
    }

    /// The places from where it is to `to`, on a curve or straight.
    fn way(&self, to: Point, centre: Point) -> Vec<Point> {
        use core::f64::consts::{FRAC_PI_2, TAU};
        let from = self.at;
        if self.motion == 1 {
            return [from, to].into();
        }
        let clockwise = self.motion == 2;
        let round = |centre: Point| {
            let middle = [from[0] + centre[0], from[1] + centre[1]];
            let angle = |p: Point| libm::atan2(p[1] - middle[1], p[0] - middle[0]);
            let mut way = angle(to) - angle(from);
            if clockwise {
                way = -way;
            }
            if way < 0.0 {
                way += TAU;
            }
            let off = libm::fabs(far(middle, from) - far(middle, to));
            (middle, way, off)
        };
        let (middle, way) = if self.quarters {
            // Of the four that it may be, the one that is a quarter at most and round.
            let [x, y] = centre;
            let four = [[x, y], [-x, y], [x, -y], [-x, -y]].map(round);
            let short = four.iter().filter(|(_, way, _)| *way <= FRAC_PI_2 + 1e-3);
            match short.min_by(|a, b| a.2.total_cmp(&b.2)) {
                Some((middle, way, _)) => (*middle, *way),
                None => return [from, to].into(),
            }
        } else {
            let (middle, way, _) = round(centre);
            // Back to where it began is all the way round.
            (middle, if far(from, to) < 1e-7 { TAU } else { way })
        };
        let radius = far(middle, from);
        if radius < 1e-7 || way < 1e-9 {
            return [from, to].into();
        }
        let start = libm::atan2(from[1] - middle[1], from[0] - middle[0]);
        let way = if clockwise { -way } else { way };
        let mut points = arc(middle, radius, start, way, FINE);
        points[0] = from;
        if libm::fabs(way) > TAU - 1e-9 {
            points.push(to);
        } else if let Some(last) = points.last_mut() {
            *last = to;
        }
        points
    }

    fn end_contour(&mut self) {
        if let Some(points) = self.region.as_mut().map(core::mem::take)
            && points.len() > 2
        {
            let lines = open_cuts(&points);
            self.draw(Thing::Area(Shape {
                lines,
                evenodd: true,
            }));
        }
    }

    fn word(&mut self, text: &str) -> Result<(), String> {
        let bad = || {
            format!(
                "“{}” makes no sense in it.",
                text.chars().take(40).collect::<String>()
            )
        };
        if let Some(said) = text.strip_prefix("G04") {
            if let Some(said) = said.trim().strip_prefix("#@!") {
                self.attribute(said.trim());
            }
            return Ok(());
        }
        let bytes = text.as_bytes();
        let (mut to, mut centre, mut moves) = (self.at, [0.0; 2], false);
        if self.relative {
            to = [0.0; 2];
        }
        let mut does = None;
        let mut k = 0;
        while k < bytes.len() {
            let letter = bytes[k];
            if letter.is_ascii_whitespace() {
                k += 1;
                continue;
            }
            let rest = &bytes[k + 1..];
            let is = |c: &&u8| c.is_ascii_digit() || matches!(**c, b'+' | b'-' | b'.');
            let long = rest.iter().take_while(is).count();
            let number = core::str::from_utf8(&rest[..long]).map_err(|_| bad())?;
            k += 1 + long;
            match letter {
                b'X' | b'Y' => {
                    let axis = usize::from(letter - b'X');
                    to[axis] = self.number(number, axis).ok_or_else(bad)?;
                    moves = true;
                }
                b'I' | b'J' => {
                    let axis = usize::from(letter - b'I');
                    centre[axis] = self.number(number, axis).ok_or_else(bad)?;
                }
                b'G' => match number.parse::<u32>().map_err(|_| bad())? {
                    0 | 1 => self.motion = 1,
                    2 => self.motion = 2,
                    3 => self.motion = 3,
                    36 => self.region = Some(Vec::new()),
                    37 => {
                        self.end_contour();
                        self.region = None;
                    }
                    70 => self.unit = 25.4,
                    71 => self.unit = 1.0,
                    74 => self.quarters = true,
                    75 => self.quarters = false,
                    90 => self.relative = false,
                    91 => self.relative = true,
                    54 | 55 => {}
                    _ => return Err(bad()),
                },
                b'D' => {
                    let number = number.parse::<u32>().map_err(|_| bad())?;
                    match number {
                        1..=3 => does = Some(number as u8),
                        _ => {
                            let known = self.tips.iter().position(|(n, _)| *n == number);
                            self.tip = Some(known.ok_or_else(|| {
                                format!("It draws with D{number}, and does not say what that is.")
                            })?);
                        }
                    }
                }
                b'M' => self.ended |= matches!(number, "02" | "2" | "00" | "0"),
                b'N' => {}
                _ => return Err(bad()),
            }
        }
        if self.relative {
            to = [self.at[0] + to[0], self.at[1] + to[1]];
        }
        if let Some(does) = does {
            self.does = does;
        } else if !moves {
            return Ok(());
        }
        match (self.does, self.region.is_some()) {
            (1, true) => {
                let points = self.way(to, centre);
                let region = self.region.get_or_insert_default();
                let skip = usize::from(!region.is_empty());
                region.extend(points.into_iter().skip(skip));
            }
            (1, false) => {
                let points = self.way(to, centre);
                if far(self.at, to) < 1e-9 && points.len() == 2 {
                    // A line of no length is a dot.
                    self.line(&[to, to])?;
                } else {
                    self.line(&points)?;
                }
            }
            (2, true) => self.end_contour(),
            (3, false) => self.flash(to)?,
            _ => {}
        }
        self.at = to;
        Ok(())
    }

    fn attribute(&mut self, text: &str) {
        if let Some(function) = text.strip_prefix("TF.FileFunction,") {
            self.layer.what = What::said(function);
        }
    }

    fn end_copies(&mut self) {
        let Some(([nx, ny], [dx, dy], from)) = self.copies.take() else {
            return;
        };
        let once: Vec<_> = self.layer.things[from.min(self.layer.things.len())..].to_vec();
        for i in 0..nx {
            for j in 0..ny {
                if (i, j) != (0, 0) && self.layer.things.len() < MOST {
                    let by = [f64::from(i) * dx, f64::from(j) * dy];
                    let to = |p: Point| [p[0] + by[0], p[1] + by[1]];
                    let all = once.iter().map(|(dark, one)| (*dark, one.moved(&to, 1.0)));
                    self.layer.things.extend(all);
                }
            }
        }
    }

    /// `%...%`: one statement, or for a macro several.
    fn extended(&mut self, statements: &[&str]) -> Result<(), String> {
        let first = statements[0].trim();
        if let Some(name) = first.strip_prefix("AM") {
            let body = statements[1..].iter().map(|s| s.replace(['\n', '\r'], ""));
            self.macros.retain(|m| m.name != name);
            self.macros.push(Macro {
                name: name.into(),
                body: body.collect(),
            });
            return Ok(());
        }
        for text in statements
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let bad = || {
                format!(
                    "“{}” makes no sense in it.",
                    text.chars().take(40).collect::<String>()
                )
            };
            let Some((code, rest)) = text.split_at_checked(2) else {
                return Err(bad());
            };
            match code {
                "FS" => {
                    self.trailing = rest.contains('T');
                    self.relative = rest.contains('I');
                    for (axis, letter) in ['X', 'Y'].into_iter().enumerate() {
                        let digits = rest.split_once(letter).map(|(_, d)| d.as_bytes());
                        let digits = digits.filter(|d| d.len() > 1).ok_or_else(bad)?;
                        let of = |c: u8| c.is_ascii_digit().then(|| u32::from(c - b'0'));
                        let digits = of(digits[0]).zip(of(digits[1])).ok_or_else(bad)?;
                        self.digits[axis] = digits.into();
                    }
                }
                "MO" => self.unit = if rest.starts_with("IN") { 25.4 } else { 1.0 },
                "AD" => self.define(rest).ok_or_else(bad)?,
                "LP" => self.dark = !rest.starts_with('C'),
                "LM" => self.mirror = ['X', 'Y'].map(|axis| rest.contains(axis)),
                "LR" => self.turn = rest.parse().map_err(|_| bad())?,
                "LS" => {
                    let scale = rest.parse().ok().filter(|s: &f64| *s > 0.0);
                    self.scale = scale.ok_or_else(bad)?;
                }
                "SR" => {
                    self.end_copies();
                    let of = |letter: char| -> Option<f64> {
                        let (_, rest) = rest.split_once(letter)?;
                        let end = rest.find(|c: char| c.is_ascii_uppercase());
                        rest[..end.unwrap_or(rest.len())].parse().ok()
                    };
                    let count =
                        [of('X'), of('Y')].map(|n| n.unwrap_or(1.0).clamp(1.0, 1000.0) as u32);
                    let apart = [of('I'), of('J')].map(|v| v.unwrap_or(0.0) * self.unit);
                    if count != [1, 1] {
                        self.copies = Some((count, apart, self.layer.things.len()));
                    }
                }
                "AB" => match rest.strip_prefix('D') {
                    Some(number) => {
                        let number = number.parse().map_err(|_| bad())?;
                        let before = core::mem::take(&mut self.layer.things);
                        self.blocks.push((number, before));
                    }
                    None => {
                        let (number, before) = self.blocks.pop().ok_or_else(bad)?;
                        let things = core::mem::replace(&mut self.layer.things, before);
                        self.tips.retain(|(n, _)| *n != number);
                        self.tips.push((number, Tip::Block(things)));
                        self.tip = None;
                    }
                },
                "TF" => self.attribute(text),
                // The whole picture the other way round: what is copper is said by what is not.
                "IP" if rest.starts_with("NEG") => {
                    return Err("It is drawn as a negative, which is not read.".into());
                }
                "TA" | "TO" | "TD" | "IP" | "IN" | "LN" | "AS" | "IR" | "OF" | "SF" | "MI"
                | "IC" | "ID" => {}
                "G0" | "G7" | "G9" => self.word(text)?,
                _ => return Err(bad()),
            }
        }
        Ok(())
    }

    /// `D10C,0.5X0.2`: what D10 is.
    fn define(&mut self, text: &str) -> Option<()> {
        let text = text.strip_prefix('D')?;
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let (number, rest) = text.split_at(digits);
        let number: u32 = number.parse().ok()?;
        let (name, sizes) = rest.split_once(',').unwrap_or((rest, ""));
        let sizes = sizes.split('X').filter(|s| !s.trim().is_empty());
        let given: Option<Vec<f64>> = sizes.map(|s| s.trim().parse().ok()).collect();
        let given = given?;
        let unit = self.unit;
        let of = |i: usize| given.get(i).map(|v| v * unit);
        let area = |line: Line, hole: Option<f64>| {
            let hole = hole.filter(|d| *d > 0.0).map(|d| circle([0.0; 2], d / 2.0));
            let lines = [line].into_iter().chain(hole).collect();
            let shape = Shape {
                lines,
                evenodd: true,
            };
            Vec::from([(true, Thing::Area(shape))])
        };
        let closed = |points: Vec<Point>| Line {
            points,
            closed: true,
        };
        let tip = match name {
            "C" => match of(1).filter(|d| *d > 0.0) {
                None => Tip::Round(of(0)? / 2.0),
                hole => Tip::Shape(area(circle([0.0; 2], of(0)? / 2.0), hole), None),
            },
            "R" => {
                let (x, y) = (of(0)? / 2.0, of(1)? / 2.0);
                let points = [[-x, -y], [x, -y], [x, y], [-x, y]];
                Tip::Shape(area(closed(points.into()), of(2)), Some([x, y]))
            }
            "O" => {
                let (w, h) = (of(0)?, of(1)?);
                let half = w.min(h) / 2.0;
                let (x, y) = (w / 2.0 - half, h / 2.0 - half);
                let mut things = Vec::from([(true, Thing::Stroke([[-x, -y], [x, y]], half))]);
                if let Some(hole) = of(2).filter(|d| *d > 0.0) {
                    things.push((false, Thing::Stroke([[0.0; 2]; 2], hole / 2.0)));
                }
                Tip::Shape(things, None)
            }
            "P" => {
                let points = polygon(
                    [0.0; 2],
                    of(0)?,
                    *given.get(1)?,
                    given.get(2).copied().unwrap_or(0.0),
                )?;
                Tip::Shape(area(closed(points), of(3)), None)
            }
            name => {
                let known = self.macros.iter().find(|m| m.name == name)?;
                let things = known.made(&given)?;
                let to = |p: Point| p.map(|v| v * unit);
                let things = things
                    .into_iter()
                    .map(|(adds, one)| (adds, one.moved(&to, unit)));
                Tip::Shape(things.collect(), None)
            }
        };
        self.tips.retain(|(n, _)| *n != number);
        self.tips.push((number, tip));
        self.tip = None;
        Some(())
    }
}

impl Layer {
    /// Reads a file. What is wrong with it is said in a sentence.
    pub fn read(text: &str) -> Result<Self, String> {
        let mut reader = Reader {
            layer: Self::default(),
            macros: Vec::new(),
            tips: Vec::new(),
            tip: None,
            unit: 25.4,
            digits: [[2, 4]; 2],
            trailing: false,
            relative: false,
            at: [0.0; 2],
            motion: 1,
            quarters: false,
            region: None,
            does: 2,
            dark: true,
            mirror: [false; 2],
            turn: 0.0,
            scale: 1.0,
            copies: None,
            blocks: Vec::new(),
            ended: false,
        };
        let mut rest = text;
        while !reader.ended {
            rest = rest.trim_start();
            if let Some(from) = rest.strip_prefix('%') {
                let Some((inside, after)) = from.split_once('%') else {
                    return Err("The end of it is missing.".into());
                };
                rest = after;
                let statements: Vec<&str> = inside.split('*').collect();
                reader.extended(&statements)?;
            } else if let Some((word, after)) = rest.split_once('*') {
                rest = after;
                reader.word(word.trim())?;
            } else {
                break;
            }
            if reader.layer.things.len() > MOST {
                return Err("There is more in it than this can work with.".into());
            }
        }
        reader.end_contour();
        reader.end_copies();
        let is_real = |thing: &Thing| thing.room().iter().flatten().all(|v| v.is_finite());
        reader.layer.things.retain(|(_, thing)| is_real(thing));
        Ok(reader.layer)
    }

    /// Whether a text looks like one.
    pub fn is(text: &str) -> bool {
        let start: String = text.chars().take(20_000).collect();
        start.contains("%FS") || start.contains("%ADD") || start.contains("%MO")
    }

    /// The lowest and the highest X and Y of what is drawn, or nothing.
    pub fn room(&self) -> Option<[Point; 2]> {
        let shown = self.things.iter().filter(|(dark, _)| *dark);
        let all = room(shown.flat_map(|(_, thing)| thing.room()));
        (all[0][0] <= all[1][0]).then_some(all)
    }

    /// The holes of a drill file that is written as Gerber: what is flashed and drawn is drilled.
    pub fn holes(&self) -> Vec<crate::Hole> {
        let plated = self.what != What::Holes(false);
        let round = self.things.iter().filter_map(|(dark, thing)| match thing {
            Thing::Stroke([from, to], half) if *dark => Some(crate::Hole {
                from: *from,
                to: *to,
                wide: 2.0 * half,
                plated,
            }),
            _ => None,
        });
        round.collect()
    }

    /// The lines of a board's edge, and of what is cut out of it: the middle of whatever draws them,
    /// or if it is drawn as areas their edges.
    pub fn lines(&self) -> Vec<[Point; 2]> {
        let mut out = self.ways.clone();
        for (_, thing) in &self.things {
            if let (true, Thing::Area(shape)) = (self.ways.is_empty(), thing) {
                for Line { points, .. } in &shape.lines {
                    let next = points.iter().cycle().skip(1);
                    out.extend(points.iter().zip(next).map(|(a, b)| [*a, *b]));
                }
            }
        }
        out.retain(|[a, b]| far(*a, *b) > 1e-6);
        out
    }
}
