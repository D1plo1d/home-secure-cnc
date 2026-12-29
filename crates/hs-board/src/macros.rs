// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shapes of a Gerber file's own (`%AM...*%`), whose sizes are worked out when they are used.

use crate::gerber::{Thing, circle, polygon};
use crate::{Point, far};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cut::{Line, Shape};

/// One of them, as it is written: its statements.
#[derive(Clone, Debug)]
pub(crate) struct Macro {
    pub name: String,
    pub body: Vec<String>,
}

/// Its variables, `$1` first.
type Known = Vec<f64>;

/// A sum, as `$1+$2x0.5`: what is left of the text is for the caller.
struct Sum<'a> {
    text: &'a [u8],
    known: &'a Known,
}

impl Sum<'_> {
    fn next(&mut self) -> Option<u8> {
        self.text = self.text.trim_ascii_start();
        self.text.first().copied()
    }

    fn all(&mut self, deep: u32) -> Option<f64> {
        let mut sum = self.product(deep)?;
        while let Some(sign @ (b'+' | b'-')) = self.next() {
            self.text = &self.text[1..];
            let other = self.product(deep)?;
            sum = if sign == b'+' {
                sum + other
            } else {
                sum - other
            };
        }
        Some(sum)
    }

    fn product(&mut self, deep: u32) -> Option<f64> {
        let mut product = self.one(deep)?;
        while let Some(sign @ (b'x' | b'X' | b'/')) = self.next() {
            self.text = &self.text[1..];
            let other = self.one(deep)?;
            product = match sign {
                b'/' => product / other,
                _ => product * other,
            };
        }
        Some(product)
    }

    fn one(&mut self, deep: u32) -> Option<f64> {
        if deep > 50 {
            return None;
        }
        match self.next()? {
            sign @ (b'+' | b'-') => {
                self.text = &self.text[1..];
                let one = self.one(deep + 1)?;
                Some(if sign == b'-' { -one } else { one })
            }
            b'(' => {
                self.text = &self.text[1..];
                let sum = self.all(deep + 1)?;
                (self.next()? == b')').then_some(())?;
                self.text = &self.text[1..];
                Some(sum)
            }
            b'$' => {
                self.text = &self.text[1..];
                let digits = self.text.iter().take_while(|c| c.is_ascii_digit()).count();
                let (number, rest) = self.text.split_at(digits);
                self.text = rest;
                let number: usize = core::str::from_utf8(number).ok()?.parse().ok()?;
                // One that nobody has said is zero.
                Some(
                    self.known
                        .get(number.checked_sub(1)?)
                        .copied()
                        .unwrap_or(0.0),
                )
            }
            _ => {
                let is = |c: &&u8| c.is_ascii_digit() || **c == b'.';
                let digits = self.text.iter().take_while(is).count();
                let (number, rest) = self.text.split_at(digits);
                self.text = rest;
                core::str::from_utf8(number).ok()?.parse().ok()
            }
        }
    }
}

fn value(text: &str, known: &Known) -> Option<f64> {
    let mut sum = Sum {
        text: text.as_bytes(),
        known,
    };
    let value = sum.all(0)?;
    (sum.next().is_none() && value.is_finite()).then_some(value)
}

/// Turned about the middle of the macro, by so many degrees.
fn turned(points: Vec<Point>, by: f64) -> Vec<Point> {
    let (sin, cos) = (libm::sin(by.to_radians()), libm::cos(by.to_radians()));
    let turn = |[x, y]: Point| [x * cos - y * sin, x * sin + y * cos];
    points.into_iter().map(turn).collect()
}

fn area(points: Vec<Point>) -> Thing {
    let line = Line {
        points,
        closed: true,
    };
    Thing::Area(Shape {
        lines: [line].into(),
        evenodd: false,
    })
}

fn bar(a: Point, b: Point, wide: f64) -> Vec<Point> {
    let long = far(a, b);
    if long == 0.0 {
        return Vec::new();
    }
    let side = [
        (b[1] - a[1]) / long * wide / 2.0,
        (a[0] - b[0]) / long * wide / 2.0,
    ];
    let put = |p: Point, s: f64| [p[0] + s * side[0], p[1] + s * side[1]];
    [put(a, 1.0), put(b, 1.0), put(b, -1.0), put(a, -1.0)].into()
}

impl Macro {
    /// What it looks like with these numbers, about 0, in the unit of the file: what is added
    /// (true) and what is taken away from that, one after the other.
    pub fn made(&self, given: &[f64]) -> Option<Vec<(bool, Thing)>> {
        let mut known: Known = given.into();
        let mut out = Vec::new();
        for statement in &self.body {
            let text = statement.trim();
            if text.is_empty() || text.starts_with("0 ") || text == "0" {
                continue;
            }
            if let Some(text) = text.strip_prefix('$') {
                let (number, sum) = text.split_once('=')?;
                let number: usize = number
                    .trim()
                    .parse()
                    .ok()
                    .filter(|n| (1..1000).contains(n))?;
                let sum = value(sum, &known)?;
                if known.len() < number {
                    known.resize(number, 0.0);
                }
                known[number - 1] = sum;
                continue;
            }
            let all: Option<Vec<f64>> = text.split(',').map(|v| value(v, &known)).collect();
            let all = all?;
            let of = |i: usize| all.get(i).copied();
            let at = |i: usize| Some([of(i)?, of(i + 1)?]);
            let shown = of(1)? != 0.0;
            match all[0] as i32 {
                // A circle.
                1 => {
                    let middle = turned([at(3)?].into(), of(5).unwrap_or(0.0))[0];
                    out.push((shown, Thing::Stroke([middle; 2], of(2)? / 2.0)));
                }
                // A line with square ends.
                2 | 20 => {
                    let points = bar(at(3)?, at(5)?, of(2)?);
                    out.push((shown, area(turned(points, of(7).unwrap_or(0.0)))));
                }
                // A rectangle about its middle.
                21 => {
                    let ([w, h], [x, y]) = (at(2)?, at(4)?);
                    let points = bar([x - w / 2.0, y], [x + w / 2.0, y], h);
                    out.push((shown, area(turned(points, of(6).unwrap_or(0.0)))));
                }
                // A rectangle from its corner.
                22 => {
                    let ([w, h], [x, y]) = (at(2)?, at(4)?);
                    let points = bar([x, y + h / 2.0], [x + w, y + h / 2.0], h);
                    out.push((shown, area(turned(points, of(6).unwrap_or(0.0)))));
                }
                // An outline.
                4 => {
                    let count = of(2)?;
                    if !(1.0..=20_000.0).contains(&count) {
                        return None;
                    }
                    let count = count as usize;
                    let points: Option<Vec<Point>> = (0..=count).map(|k| at(3 + 2 * k)).collect();
                    let by = of(5 + 2 * count).unwrap_or(0.0);
                    out.push((shown, area(turned(points?, by))));
                }
                // A polygon whose corners are alike.
                5 => {
                    let points = polygon(at(3)?, of(5)?, of(2)?, 0.0)?;
                    out.push((shown, area(turned(points, of(6).unwrap_or(0.0)))));
                }
                // Rings with a cross.
                6 => {
                    let (middle, [mut wide, thick]) = (at(1)?, at(3)?);
                    let ([gap, count], [cross, long]) = (at(5)?, at(7)?);
                    let by = of(9).unwrap_or(0.0);
                    let centre = turned([middle].into(), by)[0];
                    for _ in 0..count.clamp(0.0, 100.0) as usize {
                        if wide <= 0.0 {
                            break;
                        }
                        let mut lines = Vec::from([circle(centre, wide / 2.0)]);
                        if wide > 2.0 * thick {
                            lines.push(circle(centre, wide / 2.0 - thick));
                        }
                        let evenodd = true;
                        out.push((true, Thing::Area(Shape { lines, evenodd })));
                        wide -= 2.0 * (thick + gap);
                    }
                    for [x, y] in [[long / 2.0, 0.0], [0.0, long / 2.0]] {
                        let [cx, cy] = middle;
                        let points = bar([cx - x, cy - y], [cx + x, cy + y], cross);
                        out.push((true, area(turned(points, by))));
                    }
                }
                // A ring with four gaps.
                7 => {
                    let (middle, [outer, inner], gap) = (at(1)?, at(3)?, of(5)?);
                    let by = of(6).unwrap_or(0.0);
                    let centre = turned([middle].into(), by)[0];
                    out.push((true, Thing::Stroke([centre; 2], outer / 2.0)));
                    out.push((false, Thing::Stroke([centre; 2], inner / 2.0)));
                    for [x, y] in [[outer, 0.0], [0.0, outer]] {
                        let [cx, cy] = middle;
                        let points = bar([cx - x, cy - y], [cx + x, cy + y], gap);
                        out.push((false, area(turned(points, by))));
                    }
                }
                _ => return None,
            }
        }
        out.retain(|(_, thing)| match thing {
            Thing::Area(shape) => shape.lines.iter().all(|line| line.points.len() > 2),
            Thing::Stroke(_, r) => *r > 0.0,
            Thing::Group(_) => true,
        });
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_are_worked_out() {
        let known = Known::from([2.0, 0.5]);
        for (text, is) in [
            ("1", 1.0),
            ("$1+$2x4", 4.0),
            ("($1+$2)x4", 10.0),
            ("-$1/4-1", -1.5),
            ("$1 - -1", 3.0),
            ("$9", 0.0),
        ] {
            assert_eq!(value(text, &known), Some(is), "{text}");
        }
        for text in ["", "1+", "(1", "1)", "$", "a", "1/0"] {
            assert_eq!(value(text, &known), None, "{text}");
        }
    }
}
