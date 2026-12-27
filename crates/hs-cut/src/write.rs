// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Does, Drawing, Line, Point, Shape, bounds, far, in_order, spans, widened};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// How something is burnt.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Burn {
    /// In % of all that the laser has.
    pub power: f64,
    /// In millimetres a second.
    pub speed: f64,
    /// How often it goes along each line; or how far apart the lines are of an area, in
    /// millimetres.
    pub count: f64,
}

/// How a sheet is cut, marked and engraved: a person has found out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    /// Through.
    pub cut: Burn,
    /// Only a line on it.
    pub mark: Burn,
    /// An area.
    pub area: Burn,
    /// How wide a cut is, in millimetres.
    pub kerf: f64,
    /// The number behind an `S` that is full power on this machine.
    pub full: f64,
}

impl Settings {
    fn of(&self, does: Does) -> Burn {
        match does {
            Does::Cut => self.cut,
            Does::Mark => self.mark,
            Does::Area => self.area,
        }
    }
}

/// A drawing, turned, made larger and put somewhere: X is `a * x + b * y + e`, and Y
/// `c * x + d * y + f`.
#[derive(Clone, Copy, Debug)]
pub struct Placed<'a> {
    /// What it is.
    pub drawing: &'a Drawing,
    /// `[a, b, c, d]`.
    pub turn: [f64; 4],
    /// `[e, f]`.
    pub at: Point,
}

impl Placed<'_> {
    fn shape(&self, shape: &Shape) -> Shape {
        let [a, b, c, d] = self.turn;
        let [e, f] = self.at;
        let to = |[x, y]: Point| [a * x + b * y + e, c * x + d * y + f];
        let lines = shape.lines.iter().map(|line| Line {
            points: line.points.iter().copied().map(to).collect(),
            closed: line.closed,
        });
        Shape {
            lines: lines.collect(),
            evenodd: shape.evenodd,
        }
    }
}

/// The G-code, and what there is to say of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    /// The G-code.
    pub text: String,
    /// How long it takes, about.
    pub seconds: f64,
    /// Between where the beam is on: the lowest X and Y, and the highest.
    pub room: [Point; 2],
}

/// To a thousandth, without what says nothing.
fn number(v: f64) -> String {
    let n = libm::round(v * 1000.0) as i64;
    let sign = if n < 0 { "-" } else { "" };
    let (whole, part) = (n.unsigned_abs() / 1000, n.unsigned_abs() % 1000);
    if part == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{part:03}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// What may stand in a comment without meaning anything there.
fn plain(text: &str) -> String {
    let safe = |c: char| match c {
        '=' | ':' | ';' => ' ',
        c if c.is_control() => ' ',
        c => c,
    };
    text.chars().map(safe).take(120).collect::<String>()
}

struct Writer {
    out: String,
    at: Point,
    seconds: f64,
    speed: f64,
    full: f64,
    room: [Point; 2],
}

impl Writer {
    fn line(&mut self, text: &str) {
        self.out += text;
        self.out.push('\n');
    }

    /// Goes there in the dark.
    fn go(&mut self, to: Point) {
        let way = far(self.at, to);
        if way > 0.001 {
            self.line(&format!("G0 X{} Y{}", number(to[0]), number(to[1])));
            self.seconds += way / 150.0 + 0.05;
            self.at = to;
        }
    }

    /// Goes there at the speed that is set, with so much power.
    fn burn(&mut self, to: Point, power: f64) {
        let s = libm::round(power / 100.0 * self.full * 10.0) / 10.0;
        let (x, y) = (number(to[0]), number(to[1]));
        self.line(&format!("G1 X{x} Y{y} S{}", number(s)));
        if power > 0.0 {
            let ([low, high], [least, most]) = (bounds(&[self.at, to]), self.room);
            self.room = [
                [low[0].min(least[0]), low[1].min(least[1])],
                [high[0].max(most[0]), high[1].max(most[1])],
            ];
        }
        self.seconds += far(self.at, to) / self.speed;
        self.at = to;
    }

    /// Line by line, to and fro.
    fn engrave(&mut self, shapes: &[Shape], how: Burn) {
        let boxes: Vec<[Point; 2]> = shapes
            .iter()
            .map(|shape| bounds(shape.lines.iter().flat_map(|line| &line.points)))
            .collect();
        let low = boxes.iter().fold(f64::INFINITY, |y, b| y.min(b[0][1]));
        let high = boxes.iter().fold(f64::NEG_INFINITY, |y, b| y.max(b[1][1]));
        let mut back = false;
        let mut row = 0.5;
        loop {
            let y = low + row * how.count;
            row += 1.0;
            if y >= high || y.is_nan() {
                return;
            }
            let there = shapes.iter().zip(&boxes);
            let there = there.filter(|(_, [low, high])| y > low[1] && y < high[1]);
            let mut all: Vec<[f64; 2]> = there.flat_map(|(shape, _)| spans(shape, y)).collect();
            all.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
            // What lies on something else is not burnt twice.
            let mut one: Vec<[f64; 2]> = Vec::new();
            for [from, to] in all {
                match one.last_mut() {
                    Some(last) if from <= last[1] + 0.01 => last[1] = last[1].max(to),
                    _ if to - from > 0.01 => one.push([from, to]),
                    _ => {}
                }
            }
            if one.is_empty() {
                continue;
            }
            if back {
                one.reverse();
                one.iter_mut().for_each(|span| span.reverse());
            }
            for (k, [from, to]) in one.into_iter().enumerate() {
                // Across a small gap it goes on at the same speed, in the dark.
                if k > 0 && libm::fabs(from - self.at[0]) < 20.0 {
                    self.burn([from, y], 0.0);
                } else {
                    self.go([from, y]);
                }
                self.burn([to, y], how.power);
            }
            back = !back;
            self.seconds += 0.1;
        }
    }

    /// Along the lines, each as often as it is said.
    fn follow(&mut self, lines: Vec<Line>, how: Burn) {
        for Line { points, closed } in in_order(lines, self.at) {
            let Some(first) = points.first().copied() else {
                continue;
            };
            self.go(first);
            for pass in 0..how.count as u32 {
                let way: Vec<Point> = match (closed, pass % 2) {
                    (true, _) => points[1..].iter().copied().chain([first]).collect(),
                    (false, 0) => points[1..].to_vec(),
                    (false, _) => points.iter().rev().skip(1).copied().collect(),
                };
                for p in way {
                    if far(self.at, p) > 0.005 {
                        self.burn(p, how.power);
                    }
                }
            }
        }
    }
}

/// Writes down how pieces are cut from a sheet: first what is engraved, then what is marked,
/// then the cuts, holes before what they are in.
///
/// Everything is with `M4`, so that each millimetre gets the same, also where the head slows
/// down.
pub fn gcode(name: &str, sheet: &str, pieces: &[Placed<'_>], settings: &Settings) -> Made {
    let mut to = Writer {
        out: String::new(),
        at: [0.0; 2],
        seconds: 0.0,
        speed: 1.0,
        full: settings.full,
        room: [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
    };
    for does in [Does::Area, Does::Mark, Does::Cut] {
        let mut shapes: Vec<Shape> = Vec::new();
        for piece in pieces {
            let mine = piece
                .drawing
                .shapes
                .iter()
                .filter(|(what, _)| *what == does);
            let mine = mine.map(|(_, shape)| piece.shape(shape));
            if does == Does::Cut {
                // What lies in what is a matter of each piece.
                let lines = mine.flat_map(|shape| shape.lines).collect();
                shapes.push(Shape {
                    lines: widened(lines, settings.kerf),
                    evenodd: false,
                });
            } else {
                shapes.extend(mine);
            }
        }
        if shapes.iter().all(|shape| shape.lines.is_empty()) {
            continue;
        }
        let how = settings.of(does);
        to.speed = how.speed;
        to.line(&format!("G1 F{} S0", number(how.speed * 60.0)));
        if does == Does::Area {
            to.engrave(&shapes, how);
        } else {
            to.follow(shapes.into_iter().flat_map(|s| s.lines).collect(), how);
        }
    }
    let seconds = libm::ceil(to.seconds).to_string();
    let mut text = format!("; for a laser cutter\n;TIME:{seconds}\n; {}\n", plain(name));
    if !sheet.is_empty() {
        text += &format!("; sheet = {}\n", plain(sheet));
    }
    text += "G21\nG90\nM4 S0\nM8\n";
    text += &to.out;
    text += "M9\nM5\nG0 X0 Y0\nM2\n";
    Made {
        text,
        seconds: to.seconds,
        room: to.room,
    }
}
