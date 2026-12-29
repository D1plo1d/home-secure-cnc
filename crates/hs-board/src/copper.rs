// SPDX-License-Identifier: AGPL-3.0-or-later

//! How far each place of the board is from the copper.

use crate::gerber::Thing;
use crate::{Point, far};
use alloc::vec;
use alloc::vec::Vec;
use hs_cut::{Line, Shape, spans};
use hs_mill::Grid;

/// How far a place is from a line, in millimetres.
fn off(p: Point, [a, b]: [Point; 2]) -> f64 {
    let way = [b[0] - a[0], b[1] - a[1]];
    let square = way[0] * way[0] + way[1] * way[1];
    let w = [p[0] - a[0], p[1] - a[1]];
    let t = match square > 0.0 {
        true => ((w[0] * way[0] + w[1] * way[1]) / square).clamp(0.0, 1.0),
        false => 0.0,
    };
    libm::hypot(w[0] - t * way[0], w[1] - t * way[1])
}

/// Goes over all places within `reach` of a line, and some more.
fn beside(grid: &Grid, [a, b]: [Point; 2], reach: f64, mut see: impl FnMut(usize, Point)) {
    let rows = grid.span(1, a[1].min(b[1]) - reach, a[1].max(b[1]) + reach);
    for j in rows {
        let y = grid.at(0, j)[1];
        // The part of the line that is near enough to this row.
        let share = |y: f64| match b[1] - a[1] {
            0.0 => None,
            high => Some(((y - a[1]) / high).clamp(0.0, 1.0)),
        };
        let (s, t) = share(y - reach).zip(share(y + reach)).unwrap_or((0.0, 1.0));
        let x = |t: f64| a[0] + t * (b[0] - a[0]);
        let (low, high) = (x(s).min(x(t)), x(s).max(x(t)));
        for i in grid.span(0, low - reach, high + reach) {
            see(j * grid.nx + i, [grid.at(i, j)[0], y]);
        }
    }
}

/// A part of a grid that has all of a thing in it, and where it begins.
fn part(grid: &Grid, [low, high]: [Point; 2], more: f64) -> (Grid, [usize; 2]) {
    let [xs, ys] = [0, 1].map(|axis| grid.span(axis, low[axis] - more, high[axis] + more));
    let part = Grid {
        from: grid.at(xs.start, ys.start),
        step: grid.step,
        nx: xs.len(),
        ny: ys.len(),
    };
    (part, [xs.start, ys.start])
}

/// How far each place is from the edge of an area, below zero inside of it.
fn area(grid: &Grid, shape: &Shape, near: f64) -> Vec<f32> {
    let mut out = vec![near as f32; grid.len()];
    for Line { points, .. } in &shape.lines {
        for (k, a) in points.iter().enumerate() {
            let line = [*a, points[(k + 1) % points.len()]];
            beside(grid, line, near, |n, p| {
                out[n] = out[n].min(off(p, line) as f32);
            });
        }
    }
    for j in 0..grid.ny {
        for [from, to] in spans(shape, grid.at(0, j)[1]) {
            for i in grid.span(0, from, to) {
                let d = &mut out[j * grid.nx + i];
                *d = -libm::fabsf(*d);
            }
        }
    }
    out
}

fn paint(grid: &Grid, out: &mut [f32], (adds, thing): &(bool, Thing), near: f64) {
    let mut put = |n: usize, d: f32| {
        out[n] = match adds {
            true => out[n].min(d),
            // What is wiped out is as far away as its edge, seen from inside of it.
            false => out[n].max(-d),
        };
    };
    let (part, [x, y], some) = match thing {
        Thing::Stroke(line, half) => {
            beside(grid, *line, near + half, |n, p| {
                put(n, (off(p, *line) - half).min(near) as f32);
            });
            return;
        }
        Thing::Area(shape) => {
            let (part, at) = part(grid, thing.room(), near);
            let some = area(&part, shape, near);
            (part, at, some)
        }
        Thing::Group(all) => {
            let (part, at) = part(grid, thing.room(), near);
            (part, at, field(&part, all, near))
        }
    };
    for j in 0..part.ny {
        for i in 0..part.nx {
            put((y + j) * grid.nx + x + i, some[j * part.nx + i]);
        }
    }
}

/// How far each place is from what is drawn, in millimetres: below zero in it, and `near` where
/// that is as far or farther. Of what was partly wiped out it may be a little less than it is,
/// and never more.
pub fn field(grid: &Grid, things: &[(bool, Thing)], near: f64) -> Vec<f32> {
    let mut out = vec![near as f32; grid.len()];
    for thing in things {
        paint(grid, &mut out, thing, near);
    }
    out
}

/// Marks the places that a tool of half that width goes over on its way.
pub(crate) fn sweep(grid: &Grid, a: Point, b: Point, half: f64, mut see: impl FnMut(usize)) {
    beside(grid, [a, b], half, |n, p| {
        if off(p, [a, b]) <= half {
            see(n);
        }
    });
}

/// A line's length.
pub(crate) fn long(points: &[Point]) -> f64 {
    points.windows(2).map(|pair| far(pair[0], pair[1])).sum()
}
