// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Point;
use alloc::vec;
use alloc::vec::Vec;

/// Places at the same distance from each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// The first of them.
    pub from: Point,
    /// How far apart they are.
    pub step: f64,
    /// How many there are along X.
    pub nx: usize,
    /// How many there are along Y.
    pub ny: usize,
}

impl Grid {
    /// How many places there are.
    pub fn len(&self) -> usize {
        self.nx * self.ny
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where a place is.
    pub fn at(&self, i: usize, j: usize) -> Point {
        [
            self.from[0] + i as f64 * self.step,
            self.from[1] + j as f64 * self.step,
        ]
    }

    /// The columns, or rows, from `low` to `high`: those that lie in between, and no others.
    pub fn span(&self, axis: usize, low: f64, high: f64) -> core::ops::Range<usize> {
        let count = [self.nx, self.ny][axis] as f64;
        let to = |v: f64| (v - self.from[axis]) / self.step;
        let from = libm::ceil(to(low)).clamp(0.0, count) as usize;
        let until = (libm::floor(to(high)) + 1.0).clamp(0.0, count) as usize;
        from..until.max(from)
    }

    /// The place next to a point.
    pub fn near(&self, p: Point) -> usize {
        let to = |axis: usize, count: usize| {
            let v = libm::round((p[axis] - self.from[axis]) / self.step);
            v.clamp(0.0, count as f64 - 1.0) as usize
        };
        to(1, self.ny) * self.nx + to(0, self.nx)
    }

    /// What a field is between its places.
    pub fn between(&self, field: &[f32], p: Point) -> f64 {
        let x = ((p[0] - self.from[0]) / self.step).clamp(0.0, self.nx as f64 - 1.001);
        let y = ((p[1] - self.from[1]) / self.step).clamp(0.0, self.ny as f64 - 1.001);
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f64, y - j as f64);
        let of = |i: usize, j: usize| f64::from(field[j * self.nx + i]);
        (of(i, j) * (1.0 - u) + of(i + 1, j) * u) * (1.0 - v)
            + (of(i, j + 1) * (1.0 - u) + of(i + 1, j + 1) * u) * v
    }
}

/// Farther than anything is.
pub(crate) const FAR: f32 = 1e9;

/// How far each place is from the nearest where `is` holds, in millimetres: exact between places
/// (Felzenszwalb and Huttenlocher, "Distance Transforms of Sampled Functions").
pub fn distances(grid: &Grid, is: impl Fn(usize) -> bool) -> Vec<f32> {
    let (nx, ny) = (grid.nx, grid.ny);
    let mut out = vec![FAR; nx * ny];
    // Along each row first: how many places to the next one.
    for j in 0..ny {
        let row = &mut out[j * nx..(j + 1) * nx];
        let mut since = f32::INFINITY;
        for (i, v) in row.iter_mut().enumerate() {
            since = if is(j * nx + i) { 0.0 } else { since + 1.0 };
            *v = since;
        }
        since = f32::INFINITY;
        for v in row.iter_mut().rev() {
            since = if *v == 0.0 { 0.0 } else { since + 1.0 };
            *v = v.min(since);
        }
    }
    // And then down the columns: the lower edge of parabolas.
    let mut column = vec![0.0f32; ny];
    let mut on = vec![0usize; ny];
    let mut until = vec![0.0f32; ny + 1];
    for i in 0..nx {
        let mut count = 0usize;
        for j in 0..ny {
            let v = out[j * nx + i];
            column[j] = v * v;
            if !v.is_finite() || v >= FAR {
                continue;
            }
            let high = column[j] + (j * j) as f32;
            loop {
                if count == 0 {
                    until[0] = f32::NEG_INFINITY;
                    break;
                }
                let k = on[count - 1];
                let meet = (high - column[k] - (k * k) as f32) / (2 * (j - k)) as f32;
                if meet > until[count - 1] {
                    until[count] = meet;
                    break;
                }
                count -= 1;
            }
            on[count] = j;
            count += 1;
            until[count] = f32::INFINITY;
        }
        if count == 0 {
            for j in 0..ny {
                out[j * nx + i] = FAR;
            }
            continue;
        }
        let mut k = 0;
        for j in 0..ny {
            while until[k + 1] < j as f32 {
                k += 1;
            }
            let way = j as f32 - on[k] as f32;
            let square = way * way + column[on[k]];
            out[j * nx + i] = libm::sqrtf(square) * grid.step as f32;
        }
    }
    out
}

/// A line of the same height in a field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    /// Where it goes.
    pub points: Vec<Point>,
    /// Whether it goes back to where it began.
    pub closed: bool,
}

/// The lines along which a field is `level`, with what is lower to their right. Only between
/// places that are all `within`.
pub fn rings(grid: &Grid, field: &[f32], level: f64, within: impl Fn(usize) -> bool) -> Vec<Ring> {
    let (nx, ny) = (grid.nx, grid.ny);
    let level = level as f32;
    // Each crossing lies on an edge between two places: along X (even) or along Y (odd). The next
    // one after it, by the edge.
    let mut next: Vec<(u32, u32)> = Vec::new();
    for j in 0..ny.saturating_sub(1) {
        for i in 0..nx - 1 {
            let n = j * nx + i;
            let corner = [n, n + 1, n + nx + 1, n + nx];
            let high = corner.map(|c| field[c] >= level);
            if high == [true; 4] || high == [false; 4] || !corner.iter().all(|c| within(*c)) {
                continue;
            }
            // The four sides, counterclockwise: below, right, above, left.
            let side = [2 * n, 2 * (n + 1) + 1, 2 * (n + nx), 2 * n + 1].map(|s| s as u32);
            // Going round it counterclockwise, a line leaves where low turns into high, with the
            // low on its right.
            let mut into = [0u32; 2];
            let mut out = [0u32; 2];
            let (mut a, mut b) = (0, 0);
            for k in 0..4 {
                match (high[k], high[(k + 1) % 4]) {
                    (true, false) => {
                        into[a] = side[k];
                        a += 1;
                    }
                    (false, true) => {
                        out[b] = side[k];
                        b += 1;
                    }
                    _ => {}
                }
            }
            if a == 2 {
                // Two lines through one square. The middle says which corners belong together.
                let middle = corner.iter().map(|c| field[*c]).sum::<f32>() / 4.0;
                let other = usize::from((middle >= level) != high[0]);
                next.push((into[0], out[other]));
                next.push((into[1], out[1 - other]));
            } else {
                next.push((into[0], out[0]));
            }
        }
    }
    next.sort_unstable();
    let place = |edge: u32| -> Point {
        let n = edge as usize / 2;
        let m = if edge.is_multiple_of(2) {
            n + 1
        } else {
            n + nx
        };
        let (a, b) = (field[n], field[m]);
        let t = f64::from(((level - a) / (b - a)).clamp(0.0, 1.0));
        let [x, y] = grid.at(n % nx, n / nx);
        match edge % 2 {
            0 => [x + t * grid.step, y],
            _ => [x, y + t * grid.step],
        }
    };
    let mut has_before: Vec<u32> = next.iter().map(|(_, to)| *to).collect();
    has_before.sort_unstable();
    let mut used = vec![false; next.len()];
    let mut out = Vec::new();
    let follow = |start: usize, used: &mut Vec<bool>| {
        let first = next[start].0;
        let mut points = vec![place(first)];
        let mut at = start;
        loop {
            used[at] = true;
            let to = next[at].1;
            if to == first {
                return Ring {
                    points,
                    closed: true,
                };
            }
            let p = place(to);
            let last = points[points.len() - 1];
            if libm::hypot(p[0] - last[0], p[1] - last[1]) > 1e-6 {
                points.push(p);
            }
            match next.binary_search_by_key(&to, |(from, _)| *from) {
                Ok(k) if !used[k] => at = k,
                _ => {
                    return Ring {
                        points,
                        closed: false,
                    };
                }
            }
        }
    };
    // Those that begin somewhere, and then those that go round.
    for k in 0..next.len() {
        if !used[k] && has_before.binary_search(&next[k].0).is_err() {
            out.push(follow(k, &mut used));
        }
    }
    for k in 0..next.len() {
        if !used[k] {
            out.push(follow(k, &mut used));
        }
    }
    out.retain(|ring| ring.points.len() > 1);
    out
}

/// Numbers from 1 for places that hang together, sideways, where `is` holds; and how many.
pub fn patches(grid: &Grid, is: impl Fn(usize) -> bool) -> (Vec<u32>, usize) {
    let mut out = vec![0u32; grid.len()];
    let mut count = 0;
    let mut todo = Vec::new();
    for n in 0..grid.len() {
        if out[n] != 0 || !is(n) {
            continue;
        }
        count += 1;
        out[n] = count;
        todo.push(n);
        while let Some(at) = todo.pop() {
            let (i, j) = (at % grid.nx, at / grid.nx);
            let sides = [
                (i > 0).then(|| at - 1),
                (i + 1 < grid.nx).then_some(at + 1),
                (j > 0).then(|| at - grid.nx),
                (j + 1 < grid.ny).then_some(at + grid.nx),
            ];
            for next in sides.into_iter().flatten() {
                if out[next] == 0 && is(next) {
                    out[next] = count;
                    todo.push(next);
                }
            }
        }
    }
    (out, count as usize)
}
