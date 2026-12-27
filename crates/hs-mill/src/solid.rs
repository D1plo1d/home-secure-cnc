// SPDX-License-Identifier: AGPL-3.0-or-later

//! What shall be left of the stock, with zero at its bottom.

use crate::field::{FAR, Grid, distances};
use crate::{Place, Point};
use alloc::vec;
use alloc::vec::Vec;
use hs_cut::{Shape, spans};

/// Something of a drawing that is taken away: an area, down to so high above the bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    /// Its edge.
    pub shape: Shape,
    /// How high what is left there is.
    pub floor: f64,
}

/// A line that a tool follows with its middle.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The line.
    pub line: hs_cut::Line,
    /// How high above the bottom the tip of the tool gets.
    pub floor: f64,
}

/// A wall that goes straight up and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    /// From where to where it goes.
    pub ends: [Point; 2],
    /// Where it begins.
    pub low: f64,
    /// Up to where it goes.
    pub high: f64,
}

/// What shall be left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solid {
    /// Of models: three places each, counterclockwise seen from outside.
    pub triangles: Vec<[Place; 3]>,
    /// Of drawings.
    pub walls: Vec<Wall>,
    sheets: Vec<Sheet>,
    /// Lines that are followed.
    pub marks: Vec<Mark>,
}

/// One drawing: what is inside of its edge is as high as the stock, but for its areas.
#[derive(Clone, Debug, PartialEq)]
struct Sheet {
    edge: Shape,
    areas: Vec<Area>,
    high: f64,
    room: [Point; 2],
}

/// Whether a point is inside of an area.
pub(crate) fn is_in(shape: &Shape, p: Point) -> bool {
    let mut count = 0i32;
    for line in &shape.lines {
        let mut a = line.points[line.points.len() - 1];
        for &b in &line.points {
            if (a[1] <= p[1]) != (b[1] <= p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x > p[0] {
                    count += if shape.evenodd || b[1] > a[1] { 1 } else { -1 };
                }
            }
            a = b;
        }
    }
    if shape.evenodd {
        count % 2 != 0
    } else {
        count != 0
    }
}

impl Sheet {
    /// How high it is there, or nothing outside of it.
    fn height(&self, p: Point) -> Option<f64> {
        let [low, high] = self.room;
        let there = (0..2).all(|i| p[i] >= low[i] - 1.0 && p[i] <= high[i] + 1.0);
        if !there || !is_in(&self.edge, p) {
            return None;
        }
        let cut = self.areas.iter().filter(|area| is_in(&area.shape, p));
        Some(cut.fold(self.high, |low, area| low.min(area.floor)))
    }
}

fn less(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// Where on `a` other lines cross it, from 0 to 1.
fn meets(a: [Point; 2], b: [Point; 2]) -> [Option<f64>; 2] {
    let (r, s, q) = (less(a[1], a[0]), less(b[1], b[0]), less(b[0], a[0]));
    let turn = cross(r, s);
    let long = r[0] * r[0] + r[1] * r[1];
    if libm::fabs(turn) > 1e-9 * libm::sqrt(long * (s[0] * s[0] + s[1] * s[1])) {
        let (t, u) = (cross(q, s) / turn, cross(q, r) / turn);
        let is = t > 1e-9 && t < 1.0 - 1e-9 && (-1e-9..=1.0 + 1e-9).contains(&u);
        return [is.then_some(t), None];
    }
    if libm::fabs(cross(q, r)) > 1e-7 * libm::sqrt(long) {
        return [None; 2];
    }
    // They lie on each other: where the other one begins and ends.
    b.map(|p| {
        let w = less(p, a[0]);
        let t = (w[0] * r[0] + w[1] * r[1]) / long;
        (t > 1e-9 && t < 1.0 - 1e-9).then_some(t)
    })
}

impl Solid {
    /// Adds a sheet that is so high: what is inside of `edge`, without its areas.
    pub fn add_sheet(&mut self, edge: Shape, areas: Vec<Area>, high: f64) {
        let points = edge.lines.iter().flat_map(|line| &line.points);
        let none = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
        let room = points.fold(none, |[low, top], p| {
            [
                [low[0].min(p[0]), low[1].min(p[1])],
                [top[0].max(p[0]), top[1].max(p[1])],
            ]
        });
        let sheet = Sheet {
            edge,
            areas,
            high,
            room,
        };
        // Every edge there is, cut up where others cross it. What stands on one side of a piece
        // and not on the other is a wall.
        let shapes = core::iter::once(&sheet.edge).chain(sheet.areas.iter().map(|a| &a.shape));
        let mut sides: Vec<[Point; 2]> = Vec::new();
        for line in shapes.flat_map(|shape| &shape.lines) {
            let mut a = line.points[line.points.len() - 1];
            for &b in &line.points {
                if libm::hypot(b[0] - a[0], b[1] - a[1]) > 1e-7 {
                    sides.push([a, b]);
                }
                a = b;
            }
        }
        // By where they begin along X, so that only those that can meet are looked at.
        let low = |s: &[Point; 2]| s[0][0].min(s[1][0]);
        let high_x = |s: &[Point; 2]| s[0][0].max(s[1][0]);
        sides.sort_by(|a, b| low(a).total_cmp(&low(b)));
        let widest = sides.iter().fold(0.0f64, |w, s| w.max(high_x(s) - low(s)));
        let mut cuts = Vec::new();
        for (k, side) in sides.iter().enumerate() {
            cuts.clear();
            cuts.extend([0.0, 1.0]);
            let first = sides.partition_point(|s| low(s) < low(side) - widest - 1e-6);
            for (n, other) in sides.iter().enumerate().skip(first) {
                if low(other) > high_x(side) + 1e-6 {
                    break;
                }
                let apart = side[0][1].min(side[1][1]) > other[0][1].max(other[1][1]) + 1e-6
                    || other[0][1].min(other[1][1]) > side[0][1].max(side[1][1]) + 1e-6;
                if n != k && !apart {
                    cuts.extend(meets(*side, *other).into_iter().flatten());
                }
            }
            cuts.sort_by(f64::total_cmp);
            let along = |t: f64| [0, 1].map(|i| side[0][i] + t * (side[1][i] - side[0][i]));
            let way = less(side[1], side[0]);
            let long = libm::hypot(way[0], way[1]);
            // So far to each side is looked. What is thinner than that is not seen.
            let out = [-way[1] / long * 1e-4, way[0] / long * 1e-4];
            for pair in cuts.windows(2) {
                if (pair[1] - pair[0]) * long < 1e-7 {
                    continue;
                }
                let middle = along((pair[0] + pair[1]) / 2.0);
                let height = |way: f64| {
                    let p = [middle[0] + way * out[0], middle[1] + way * out[1]];
                    sheet.height(p).unwrap_or(f64::NEG_INFINITY)
                };
                let (a, b) = (height(1.0), height(-1.0));
                if a != b {
                    self.walls.push(Wall {
                        ends: [along(pair[0]), along(pair[1])],
                        low: a.min(b),
                        high: a.max(b),
                    });
                }
            }
        }
        self.sheets.push(sheet);
    }

    /// Lowest and highest place of all of it. Nothing if there is nothing in it.
    pub fn room(&self) -> Option<[Place; 2]> {
        let mut out = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        let mut see = |p: Place| {
            for i in 0..3 {
                out[0][i] = out[0][i].min(p[i]);
                out[1][i] = out[1][i].max(p[i]);
            }
        };
        self.triangles.iter().flatten().for_each(|p| see(*p));
        for sheet in &self.sheets {
            let [low, high] = sheet.room;
            see([low[0], low[1], 0.0]);
            see([high[0], high[1], sheet.high]);
        }
        for mark in &self.marks {
            let points = &mark.line.points;
            points.iter().for_each(|p| see([p[0], p[1], mark.floor]));
        }
        (out[0][0] <= out[1][0]).then_some(out)
    }

    /// How high it is within half a step of each place; [`NONE`] where there is nothing.
    pub(crate) fn heights(&self, grid: &Grid) -> Vec<f32> {
        let mut out = vec![NONE; grid.len()];
        let half = grid.step / 2.0;
        for triangle in &self.triangles {
            let [a, b, c] = *triangle;
            let low = [0, 1].map(|i| a[i].min(b[i]).min(c[i]));
            let high = [0, 1].map(|i| a[i].max(b[i]).max(c[i]));
            let top = a[2].max(b[2]).max(c[2]);
            // For a square that is all inside of it the plane says how high it gets.
            let turn = cross([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
            let up = plane(triangle);
            for j in grid.span(1, low[1] - half, high[1] + half) {
                for i in grid.span(0, low[0] - half, high[0] + half) {
                    let n = j * grid.nx + i;
                    if f64::from(out[n]) >= top {
                        continue;
                    }
                    let p = grid.at(i, j);
                    let all_in = libm::fabs(turn) > 1e-9
                        && [(a, b), (b, c), (c, a)].iter().all(|(a, b)| {
                            let way = [b[0] - a[0], b[1] - a[1]];
                            let far = cross(way, [p[0] - a[0], p[1] - a[1]]) * turn.signum();
                            far >= half * (libm::fabs(way[0]) + libm::fabs(way[1]))
                        });
                    let z = match (all_in, up) {
                        (true, Some([x, y, z])) => {
                            z + x * p[0] + y * p[1] + half * (libm::fabs(x) + libm::fabs(y))
                        }
                        _ => highest_in(triangle, p, half),
                    };
                    out[n] = out[n].max(z.min(top) as f32);
                }
            }
        }
        for sheet in &self.sheets {
            let [low, high] = sheet.room;
            for j in grid.span(1, low[1], high[1]) {
                let y = grid.at(0, j)[1];
                let row = j * grid.nx;
                let mut here = vec![NONE; grid.nx];
                for [from, to] in spans(&sheet.edge, y) {
                    here[grid.span(0, from, to)].fill(sheet.high as f32);
                }
                for area in &sheet.areas {
                    for [from, to] in spans(&area.shape, y) {
                        let some = &mut here[grid.span(0, from, to)];
                        some.iter_mut().for_each(|z| *z = z.min(area.floor as f32));
                    }
                }
                for (i, z) in here.into_iter().enumerate() {
                    out[row + i] = out[row + i].max(z);
                }
            }
        }
        out
    }

    /// The heights at which it has something flat to stand on, with more than `least` mm² of it.
    pub(crate) fn flats(&self, least: f64) -> Vec<f64> {
        let mut all: Vec<(f64, f64)> = Vec::new();
        for t in &self.triangles {
            let [a, b, c] = *t;
            let area = cross([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]) / 2.0;
            let flat = a[2].max(b[2]).max(c[2]) - a[2].min(b[2]).min(c[2]) < 1e-4;
            if flat && area > 0.0 {
                all.push((a[2], area));
            }
        }
        for sheet in &self.sheets {
            all.push((sheet.high, f64::INFINITY));
            all.extend(sheet.areas.iter().map(|area| (area.floor, f64::INFINITY)));
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (z, area) in all {
            match out.last_mut() {
                Some(last) if last.0 - z < 1e-3 => last.1 += area,
                _ => out.push((z, area)),
            }
        }
        out.retain(|(_, area)| *area > least);
        out.into_iter().map(|(z, _)| z).collect()
    }

    /// Whether anything of it is neither level nor straight up and down.
    pub(crate) fn is_curved(&self) -> bool {
        self.triangles.iter().any(|t| {
            let [x, y, z] = normal(t);
            let long = libm::sqrt(x * x + y * y + z * z);
            z > 0.02 * long && z < 0.9999 * long
        })
    }

    /// How much of it, in mm² seen from above, hangs over something that no tool from above gets
    /// to.
    pub(crate) fn hidden(&self) -> f64 {
        let down = self.triangles.iter().filter_map(|t| {
            let [x, y, z] = normal(t);
            let long = libm::sqrt(x * x + y * y + z * z);
            let high = t[0][2].min(t[1][2]).min(t[2][2]) > 0.05;
            (high && z < -0.02 * long).then_some(-z / 2.0)
        });
        down.sum()
    }

    /// How far each place is from what is higher than `level`, 0 where something is, and exact
    /// up to `near`. `high` is what [`Self::heights`] says.
    pub(crate) fn clearance(&self, grid: &Grid, high: &[f32], level: f64, near: f64) -> Vec<f32> {
        // What is as high as the level itself is not in the way.
        let level = level + 1e-3;
        let over = |n: usize| f64::from(high[n]) > level;
        let mut out = distances(grid, over);
        // The rough distances may say too much or too little by a step. Where it matters the
        // edges themselves say it.
        for (n, v) in out.iter_mut().enumerate() {
            if !over(n) && f64::from(*v) < near + 2.0 * grid.step {
                *v = (near + 2.0 * grid.step) as f32;
            }
        }
        let mut edge = |a: Point, b: Point| splat(grid, &mut out, [a, b], near);
        for wall in &self.walls {
            if wall.high > level && wall.low <= level {
                edge(wall.ends[0], wall.ends[1]);
            }
        }
        for t in &self.triangles {
            let low = t[0][2].min(t[1][2]).min(t[2][2]);
            if t[0][2].max(t[1][2]).max(t[2][2]) <= level {
                continue;
            }
            let [x, y, z] = normal(t);
            // What looks up and is all above the level has neighbours all round that say it.
            let looks_up = z > 1e-6 * (libm::fabs(x) + libm::fabs(y));
            if looks_up && low > level {
                continue;
            }
            let part = above(t, level);
            for k in 0..part.len() {
                let (a, b) = (part[k], part[(k + 1) % part.len()]);
                let cut = a[2] <= level + 1e-9 && b[2] <= level + 1e-9;
                if !looks_up || cut {
                    edge([a[0], a[1]], [b[0], b[1]]);
                }
            }
        }
        for (n, v) in out.iter_mut().enumerate() {
            if over(n) {
                *v = 0.0;
            }
        }
        out
    }
}

/// Where there is nothing.
pub(crate) const NONE: f32 = -FAR;

/// Writes down how far places are from a line, up to `near`, if nothing nearer is known.
fn splat(grid: &Grid, out: &mut [f32], [a, b]: [Point; 2], near: f64) {
    let way = less(b, a);
    let long = libm::hypot(way[0], way[1]);
    let pieces = libm::ceil(long / (4.0 * near)).max(1.0) as usize;
    if pieces > 1 {
        let at = |k: usize| {
            let t = k as f64 / pieces as f64;
            [a[0] + t * way[0], a[1] + t * way[1]]
        };
        for k in 0..pieces {
            splat(grid, out, [at(k), at(k + 1)], near);
        }
        return;
    }
    let square = long * long;
    for j in grid.span(1, a[1].min(b[1]) - near, a[1].max(b[1]) + near) {
        for i in grid.span(0, a[0].min(b[0]) - near, a[0].max(b[0]) + near) {
            let w = less(grid.at(i, j), a);
            let t = match square > 0.0 {
                true => ((w[0] * way[0] + w[1] * way[1]) / square).clamp(0.0, 1.0),
                false => 0.0,
            };
            let (x, y) = (w[0] - t * way[0], w[1] - t * way[1]);
            let far = x * x + y * y;
            let known = &mut out[j * grid.nx + i];
            if far < near * near && far < f64::from(*known) * f64::from(*known) {
                *known = libm::sqrt(far) as f32;
            }
        }
    }
}

/// Which way a triangle looks, twice as long as it is large.
pub(crate) fn normal([a, b, c]: &[Place; 3]) -> Place {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

/// How much its plane rises along X and Y, and how high it is at zero.
pub(crate) fn plane(t: &[Place; 3]) -> Option<Place> {
    let [x, y, z] = normal(t);
    (libm::fabs(z) > 1e-9).then(|| {
        let (u, v) = (-x / z, -y / z);
        [u, v, t[0][2] - u * t[0][0] - v * t[0][1]]
    })
}

/// The part of a triangle that is above a level: up to four corners.
fn above(t: &[Place; 3], level: f64) -> Vec<Place> {
    cut(t.to_vec(), |p| p[2] - level)
}

/// What is left of a flat shape where `keeps` is not below zero.
fn cut(shape: Vec<Place>, keeps: impl Fn(&Place) -> f64) -> Vec<Place> {
    let mut out = Vec::with_capacity(shape.len() + 1);
    for (k, a) in shape.iter().enumerate() {
        let b = &shape[(k + 1) % shape.len()];
        let (u, v) = (keeps(a), keeps(b));
        if u >= 0.0 {
            out.push(*a);
        }
        if (u >= 0.0) != (v >= 0.0) {
            let t = u / (u - v);
            out.push([0, 1, 2].map(|i| a[i] + t * (b[i] - a[i])));
        }
    }
    out
}

/// The highest place of a triangle in a square round `p`.
fn highest_in(t: &[Place; 3], p: Point, half: f64) -> f64 {
    let mut shape = t.to_vec();
    for i in 0..2 {
        shape = cut(shape, |q| q[i] - (p[i] - half));
        if shape.is_empty() {
            return f64::NEG_INFINITY;
        }
        shape = cut(shape, |q| p[i] + half - q[i]);
        if shape.is_empty() {
            return f64::NEG_INFINITY;
        }
    }
    shape.iter().fold(f64::NEG_INFINITY, |z, q| z.max(q[2]))
}
