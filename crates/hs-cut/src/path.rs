// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Line, Point, Shape, bounds, far};
use alloc::vec::Vec;

/// Where a line at one height is inside of a shape: from and to which X, from the left.
pub fn spans(shape: &Shape, y: f64) -> Vec<[f64; 2]> {
    let mut cuts: Vec<(f64, i32)> = Vec::new();
    for Line { points, .. } in &shape.lines {
        for (k, a) in points.iter().enumerate() {
            let b = &points[(k + 1) % points.len()];
            if (a[1] <= y) != (b[1] <= y) {
                let x = a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                cuts.push((x, if b[1] > a[1] { 1 } else { -1 }));
            }
        }
    }
    cuts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut round = 0;
    for (x, way) in cuts {
        let is_in = |round: i32| match shape.evenodd {
            true => round % 2 != 0,
            false => round != 0,
        };
        let was = is_in(round);
        round += if shape.evenodd { 1 } else { way };
        match (was, is_in(round)) {
            (false, true) => out.push([x, x]),
            (true, false) => {
                if let Some(last) = out.last_mut() {
                    last[1] = x;
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a place is inside of a closed line.
fn is_inside(line: &Line, [x, y]: Point) -> bool {
    let mut inside = false;
    for (k, a) in line.points.iter().enumerate() {
        let b = &line.points[(k + 1) % line.points.len()];
        if (a[1] <= y) != (b[1] <= y) && a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) > x {
            inside = !inside;
        }
    }
    inside
}

/// More lines than this are not looked at for what lies in what: that takes the square of it.
const MANY: usize = 4000;

/// For each line, inside of how many closed ones it lies.
fn depths(lines: &[Line]) -> Vec<usize> {
    if lines.len() > MANY {
        return alloc::vec![0; lines.len()];
    }
    let boxes: Vec<[Point; 2]> = lines.iter().map(|line| bounds(&line.points)).collect();
    let within = |a: usize, b: usize| {
        let ([low, high], [least, most]) = (boxes[a], boxes[b]);
        a != b
            && lines[b].closed
            && (0..2).all(|i| low[i] >= least[i] && high[i] <= most[i])
            && (0..2).any(|i| low[i] > least[i] || high[i] < most[i])
            && is_inside(&lines[b], lines[a].points[0])
    };
    (0..lines.len())
        .map(|a| (0..lines.len()).filter(|b| within(a, *b)).count())
        .collect()
}

/// In which order to cut, from where the head is: what is inside of something else before that
/// falls out, and otherwise the next one along. Open lines may be turned round for it.
pub fn in_order(lines: Vec<Line>, mut at: Point) -> Vec<Line> {
    let depths = depths(&lines);
    let mut left: Vec<(usize, Line)> = depths.into_iter().zip(lines).collect();
    let mut out = Vec::with_capacity(left.len());
    while let Some(depth) = left.iter().map(|(depth, _)| *depth).max() {
        let mut best = (f64::INFINITY, 0, false);
        for (k, (d, line)) in left.iter().enumerate() {
            if *d != depth {
                continue;
            }
            let ends = [line.points.first(), line.points.last()];
            let [first, last] = ends.map(|end| end.map_or(f64::INFINITY, |p| far(at, *p)));
            if first < best.0 {
                best = (first, k, false);
            }
            if !line.closed && last < best.0 {
                best = (last, k, true);
            }
        }
        let (_, mut line) = left.swap_remove(best.1);
        if best.2 {
            line.points.reverse();
        }
        let end = match line.closed {
            true => line.points.first(),
            false => line.points.last(),
        };
        at = end.copied().unwrap_or(at);
        out.push(line);
    }
    out
}

/// Moves closed lines by half of what the beam takes away, so that what is cut out has the size
/// that was drawn: the outside of a piece further out, a hole in it further in. Open lines stay.
pub fn widened(lines: Vec<Line>, kerf: f64) -> Vec<Line> {
    if kerf <= 0.0 {
        return lines;
    }
    let depths = depths(&lines);
    let moved = lines.into_iter().zip(depths).map(|(line, depth)| {
        if !line.closed || line.points.len() < 3 {
            return line;
        }
        let out = if depth % 2 == 0 {
            kerf / 2.0
        } else {
            -kerf / 2.0
        };
        grown(line, out)
    });
    moved.collect()
}

/// A closed line that goes round so much further out, or further in below zero.
fn grown(line: Line, by: f64) -> Line {
    let mut points: Vec<Point> = Vec::with_capacity(line.points.len());
    for p in &line.points {
        if points.last().is_none_or(|last| far(*last, *p) > 1e-4) {
            points.push(*p);
        }
    }
    while points.len() > 1 && far(points[0], points[points.len() - 1]) <= 1e-4 {
        points.pop();
    }
    let count = points.len();
    if count < 3 {
        return line;
    }
    let twice: f64 = (0..count)
        .map(|k| {
            let (a, b) = (points[k], points[(k + 1) % count]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum();
    // Out is to the right of the way that it goes if that is against the clock.
    let by = if twice > 0.0 { by } else { -by };
    let normal = |k: usize| {
        let (a, b) = (points[k % count], points[(k + 1) % count]);
        let long = far(a, b);
        [(b[1] - a[1]) / long, (a[0] - b[0]) / long]
    };
    let mut out = Vec::with_capacity(count);
    for (k, p) in points.iter().enumerate() {
        let (a, b) = (normal(k + count - 1), normal(k));
        let dot = a[0] * b[0] + a[1] * b[1];
        if dot > -0.8 {
            let much = by / (1.0 + dot);
            out.push([p[0] + (a[0] + b[0]) * much, p[1] + (a[1] + b[1]) * much]);
        } else {
            // A point that is so sharp would go on for ever.
            out.push([p[0] + a[0] * by, p[1] + a[1] * by]);
            out.push([p[0] + b[0] * by, p[1] + b[1] * by]);
        }
    }
    Line {
        points: out,
        closed: true,
    }
}
