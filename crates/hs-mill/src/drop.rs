// SPDX-License-Identifier: AGPL-3.0-or-later

//! How far down a tool gets at a place until it touches a model.

use crate::solid::{Solid, normal, plane};
use crate::{Kind, Place, Point};
use alloc::vec::Vec;

/// The triangles that look up, by where they are.
pub(crate) struct Surface<'a> {
    of: &'a [[Place; 3]],
    from: Point,
    size: f64,
    nx: usize,
    ny: usize,
    /// Where those of each square begin in `list`.
    starts: Vec<u32>,
    list: Vec<u32>,
    radius: f64,
    kind: Kind,
}

impl<'a> Surface<'a> {
    pub fn new(solid: &'a Solid, kind: Kind, radius: f64) -> Option<Self> {
        let of = &solid.triangles[..];
        let looks_up = |t: &[Place; 3]| {
            let [x, y, z] = normal(t);
            z > 1e-6 * (libm::fabs(x) + libm::fabs(y))
        };
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in of.iter().filter(|t| looks_up(t)).flatten() {
            for i in 0..2 {
                low[i] = low[i].min(p[i]);
                high[i] = high[i].max(p[i]);
            }
        }
        if low[0] > high[0] {
            return None;
        }
        // About as large as the tool, and not too many of them.
        let most = (high[0] - low[0]).max(high[1] - low[1]);
        let size = radius.max(most / 600.0);
        let from = [low[0] - radius, low[1] - radius];
        let count = |i: usize| ((high[i] - low[i] + 2.0 * radius) / size) as usize + 1;
        let (nx, ny) = (count(0), count(1));
        let squares = |t: &[Place; 3]| {
            // Every square from which it can be touched.
            let range = |i: usize, count: usize| {
                let low = t[0][i].min(t[1][i]).min(t[2][i]) - radius - from[i];
                let high = t[0][i].max(t[1][i]).max(t[2][i]) + radius - from[i];
                let to = |v: f64| ((v / size).max(0.0) as usize).min(count - 1);
                to(low)..=to(high)
            };
            (range(0, nx), range(1, ny))
        };
        let mut starts = alloc::vec![0u32; nx * ny + 1];
        for t in of.iter().filter(|t| looks_up(t)) {
            let (xs, ys) = squares(t);
            for j in ys {
                for i in xs.clone() {
                    starts[j * nx + i + 1] += 1;
                }
            }
        }
        for k in 1..starts.len() {
            starts[k] += starts[k - 1];
        }
        let mut next = starts.clone();
        let mut list = alloc::vec![0u32; starts[nx * ny] as usize];
        for (k, t) in of.iter().enumerate().filter(|(_, t)| looks_up(t)) {
            let (xs, ys) = squares(t);
            for j in ys {
                for i in xs.clone() {
                    let at = &mut next[j * nx + i];
                    list[*at as usize] = k as u32;
                    *at += 1;
                }
            }
        }
        // The highest first, so that the rest need not be looked at once one is high enough.
        let top = |k: u32| {
            of[k as usize]
                .iter()
                .fold(f64::NEG_INFINITY, |z, p| z.max(p[2]))
        };
        for k in 0..nx * ny {
            let some = &mut list[starts[k] as usize..starts[k + 1] as usize];
            some.sort_by(|a, b| top(*b).total_cmp(&top(*a)));
        }
        Some(Self {
            of,
            from,
            size,
            nx,
            ny,
            starts,
            list,
            radius,
            kind,
        })
    }

    /// How high the tip of the tool is when it touches something, or nothing if it cannot.
    pub fn touch(&self, p: Point) -> f64 {
        let none = f64::NEG_INFINITY;
        let to = |i: usize| (p[i] - self.from[i]) / self.size;
        let (x, y) = (to(0), to(1));
        if x < 0.0 || y < 0.0 || x as usize >= self.nx || y as usize >= self.ny {
            return none;
        }
        let k = y as usize * self.nx + x as usize;
        let some = &self.list[self.starts[k] as usize..self.starts[k + 1] as usize];
        let mut best = none;
        for &n in some {
            let t = &self.of[n as usize];
            if t.iter().all(|q| q[2] <= best) {
                // None after it is higher.
                break;
            }
            best = best.max(match self.kind {
                Kind::Ball => ball(t, p, self.radius),
                _ => flat(t, p, self.radius),
            });
        }
        best
    }
}

/// Whether a place is in a triangle, seen from above.
fn covers(t: &[Place; 3], p: Point) -> bool {
    (0..3).all(|k| {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-9
    })
}

fn ball(t: &[Place; 3], p: Point, radius: f64) -> f64 {
    let mut best = f64::NEG_INFINITY;
    let square = radius * radius;
    // Its face.
    let [x, y, z] = normal(t);
    let long = libm::sqrt(x * x + y * y + z * z);
    let up = [x / long, y / long, z / long];
    let touch = [p[0] - radius * up[0], p[1] - radius * up[1]];
    if covers(t, touch)
        && let Some([u, v, at]) = plane(t)
    {
        // Nothing else of the same triangle is higher.
        return at + u * touch[0] + v * touch[1] + radius * up[2] - radius;
    }
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        // A corner.
        let far = (a[0] - p[0]) * (a[0] - p[0]) + (a[1] - p[1]) * (a[1] - p[1]);
        if far <= square {
            best = best.max(a[2] + libm::sqrt(square - far) - radius);
        }
        // An edge: from the side, the ball is a circle there.
        let way = [b[0] - a[0], b[1] - a[1]];
        let long = libm::hypot(way[0], way[1]);
        if long < 1e-9 {
            continue;
        }
        let way = [way[0] / long, way[1] / long];
        let to = [p[0] - a[0], p[1] - a[1]];
        let side = to[0] * way[1] - to[1] * way[0];
        let round = square - side * side;
        if round <= 0.0 {
            continue;
        }
        let round = libm::sqrt(round);
        let rise = (b[2] - a[2]) / long;
        let steep = libm::sqrt(1.0 + rise * rise);
        let s = to[0] * way[0] + to[1] * way[1] + round * rise / steep;
        if (0.0..=long).contains(&s) {
            best = best.max(a[2] + rise * s + round / steep - radius);
        }
    }
    best
}

fn flat(t: &[Place; 3], p: Point, radius: f64) -> f64 {
    let mut best = f64::NEG_INFINITY;
    let Some([u, v, at]) = plane(t) else {
        return best;
    };
    let slope = libm::hypot(u, v);
    // The rim on the higher side.
    let touch = match slope > 1e-12 {
        true => [p[0] + radius * u / slope, p[1] + radius * v / slope],
        false => p,
    };
    if covers(t, touch) {
        return at + u * touch[0] + v * touch[1];
    }
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        let way = [b[0] - a[0], b[1] - a[1]];
        let to = [p[0] - a[0], p[1] - a[1]];
        let square = way[0] * way[0] + way[1] * way[1];
        if square < 1e-18 {
            if to[0] * to[0] + to[1] * to[1] <= radius * radius {
                best = best.max(a[2].max(b[2]));
            }
            continue;
        }
        // Between where the edge goes in under the tool and where it comes out.
        let middle = (to[0] * way[0] + to[1] * way[1]) / square;
        let side = (to[0] * way[1] - to[1] * way[0]) * (to[0] * way[1] - to[1] * way[0]) / square;
        let half = radius * radius - side;
        if half < 0.0 {
            continue;
        }
        let half = libm::sqrt(half / square);
        let (from, until) = ((middle - half).max(0.0), (middle + half).min(1.0));
        if from <= until {
            let z = |s: f64| a[2] + s * (b[2] - a[2]);
            best = best.max(z(from).max(z(until)));
        }
    }
    best
}
