// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the tools go.

use crate::drop::Surface;
use crate::field::{Grid, Ring, distances, patches, rings};
use crate::solid::{Mark, NONE, Solid};
use crate::{Place, Point};
use alloc::vec;
use alloc::vec::Vec;

/// What a tool looks like at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An end mill: flat.
    Flat,
    /// A ball.
    Ball,
    /// A point, for lines.
    Vee,
}

/// A tool, and how it is used in this stock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool {
    /// What it looks like.
    pub kind: Kind,
    /// How wide it is, in millimetres.
    pub width: f64,
    /// How much it takes off at once, downwards.
    pub depth: f64,
    /// How far apart its lines are where it clears something.
    pub over: f64,
    /// How far apart they are where it follows a surface.
    pub fine: f64,
    /// How fast it goes, in millimetres a minute.
    pub feed: f64,
    /// How fast it goes down.
    pub plunge: f64,
    /// Turns a minute.
    pub turns: f64,
    /// How long it is from the tip to where it no longer cuts, or gets wider.
    pub reach: f64,
    /// Of a point: the angle between its sides, in degrees.
    pub angle: f64,
}

impl Tool {
    fn radius(&self) -> f64 {
        self.width / 2.0
    }

    /// How much higher than its tip it is, so far from its middle.
    fn rise(&self, far: f64) -> f64 {
        let radius = self.radius();
        match self.kind {
            Kind::Flat => 0.0,
            Kind::Ball => radius - libm::sqrt((radius * radius - far * far).max(0.0)),
            Kind::Vee => far / libm::tan(self.angle.to_radians() / 2.0),
        }
    }
}

/// What a part hangs on until somebody cuts it off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bridges {
    /// How high they are above the bottom.
    pub high: f64,
    /// How wide.
    pub wide: f64,
    /// About how far from each other.
    pub apart: f64,
}

/// What it is cut from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stock {
    /// Along X, along Y, and how thick.
    pub size: Place,
    /// How far below its bottom a cut goes that goes through.
    pub under: f64,
    /// How high above it a tool goes from one place to another.
    pub safe: f64,
    /// How much is left at walls at first, and taken off at last.
    pub spare: f64,
    /// Without any, the parts have to be held in another way.
    pub bridges: Option<Bridges>,
}

/// What is to be made, of what, and with what.
#[derive(Clone, Copy, Debug)]
pub struct Job<'a> {
    /// What shall be left, with its bottom at 0.
    pub solid: &'a Solid,
    /// What it is cut from.
    pub stock: Stock,
    /// In any order.
    pub tools: &'a [Tool],
}

/// How a tool gets somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// As fast as it goes, through the air.
    Fast,
    /// Cutting.
    Cut,
    /// Cutting, and mostly downwards.
    Down,
}

/// One straight move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    /// Where to: Z from the bottom of the stock.
    pub to: Place,
    /// How.
    pub way: Way,
}

/// Where the tools go, and what comes out.
#[derive(Clone, Debug)]
pub struct Plan {
    /// Which tool goes where, one after the other.
    pub work: Vec<(usize, Vec<Move>)>,
    /// The places that `left` and `goal` are about.
    pub grid: Grid,
    /// How high the stock is afterwards.
    pub left: Vec<f32>,
    /// How high it should be, or below zero where it is not said.
    pub goal: Vec<f32>,
    /// Where more is left than should be, as no tool gets there, in mm².
    pub missed: f64,
    /// What hangs over something, in mm²: it is cut straight down.
    pub hidden: f64,
    /// How deep each of the tools gets.
    pub deep: Vec<f64>,
}

struct Planner<'a> {
    job: Job<'a>,
    grid: Grid,
    high: Vec<f32>,
    left: Vec<f32>,
    /// How far down a wall is done, at the places beside it: what is taken off there at last is
    /// thinner than the grid is fine.
    walls: Vec<f32>,
    /// Where parts hang on what is round them.
    hangs: Vec<Point>,
    moves: Vec<Move>,
    at: Option<Place>,
    tool: Tool,
}

/// How much too high something may stay.
const ENOUGH: f64 = 0.02;

fn far(a: Point, b: Point) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}

fn flat([x, y, _]: Place) -> Point {
    [x, y]
}

/// What a tool keeps away from, as a field: how far each place is from it.
struct Keep<'f> {
    field: &'f [f32],
    from: f64,
}

/// How bridges raise a tool.
#[derive(Clone, Default)]
struct Raised {
    at: Vec<Point>,
    high: f64,
    half: f64,
}

impl Raised {
    fn over(&self, p: Point, z: f64) -> f64 {
        let near = self
            .at
            .iter()
            .map(|b| far(*b, p))
            .fold(f64::INFINITY, f64::min);
        z.max(self.high - (near - self.half).max(0.0))
    }
}

impl Planner<'_> {
    /// Every place within the tool, so much smaller than it is, and how far it is from the middle.
    fn under(&self, p: Point, less: f64) -> impl Iterator<Item = (usize, f64)> + use<> {
        let radius = (self.tool.radius() - less).max(self.grid.step * 0.1);
        let grid = self.grid;
        let rows = grid.span(1, p[1] - radius, p[1] + radius);
        rows.flat_map(move |j| {
            let y = grid.at(0, j)[1] - p[1];
            let half = libm::sqrt((radius * radius - y * y).max(0.0));
            grid.span(0, p[0] - half, p[0] + half).map(move |i| {
                let x = grid.at(i, 0)[0] - p[0];
                (j * grid.nx + i, libm::sqrt(x * x + y * y))
            })
        })
    }

    /// Whether the tool would take anything off there.
    fn needs(&self, p: Point, z: f64) -> bool {
        self.under(p, self.grid.step)
            .any(|(n, far)| f64::from(self.left[n]) > z + self.tool.rise(far) + ENOUGH)
    }

    /// How high the stock is under the tool. At a wall that is not done so far down, there is some
    /// left that is too thin for the grid.
    fn top(&self, p: Point, keep: Option<&Keep<'_>>) -> f64 {
        let mut top = f64::NEG_INFINITY;
        for (n, _) in self.under(p, -self.grid.step) {
            top = top.max(self.left[n].into());
            if keep.is_some_and(|keep| keep.field[n] == 0.0) {
                top = top.max(self.walls[n].into());
            }
        }
        top
    }

    /// Takes off what a straight cut takes off.
    fn take(&mut self, a: Place, b: Place) {
        let radius = self.tool.radius();
        let long = far(flat(a), flat(b));
        let pieces = libm::ceil(long / (2.0 * radius).max(self.grid.step)).max(1.0) as usize;
        for k in 0..pieces {
            let at = |k: usize| {
                let t = k as f64 / pieces as f64;
                [0, 1, 2].map(|i| a[i] + t * (b[i] - a[i]))
            };
            let (a, b) = (at(k), at(k + 1));
            let way = [b[0] - a[0], b[1] - a[1]];
            let square = way[0] * way[0] + way[1] * way[1];
            for j in self
                .grid
                .span(1, a[1].min(b[1]) - radius, a[1].max(b[1]) + radius)
            {
                for i in self
                    .grid
                    .span(0, a[0].min(b[0]) - radius, a[0].max(b[0]) + radius)
                {
                    let p = self.grid.at(i, j);
                    let w = [p[0] - a[0], p[1] - a[1]];
                    let t = match square > 0.0 {
                        true => ((w[0] * way[0] + w[1] * way[1]) / square).clamp(0.0, 1.0),
                        false => 0.0,
                    };
                    let off = libm::hypot(w[0] - t * way[0], w[1] - t * way[1]);
                    if off <= radius {
                        let z = (a[2] + t * (b[2] - a[2]) + self.tool.rise(off)) as f32;
                        let left = &mut self.left[j * self.grid.nx + i];
                        *left = left.min(z);
                    }
                }
            }
        }
        if square_of(a, b) == 0.0 {
            // Straight down.
            self.take_here([b[0], b[1], a[2].min(b[2])]);
        }
    }

    fn take_here(&mut self, p: Place) {
        for (n, far) in self.under(flat(p), 0.0) {
            let z = (p[2] + self.tool.rise(far)) as f32;
            self.left[n] = self.left[n].min(z);
        }
    }

    fn go(&mut self, to: Place, way: Way) {
        if let Some(at) = self.at {
            if at == to {
                return;
            }
            if way != Way::Fast {
                self.take(at, to);
            }
        }
        self.at = Some(to);
        self.moves.push(Move { to, way });
    }

    /// Along a line, without the points that say nothing.
    fn follow(&mut self, points: &[Place], way: Way) {
        for p in simple(points) {
            self.go(p, way);
        }
    }

    fn above(&self) -> f64 {
        self.job.stock.size[2] + self.job.stock.safe
    }

    fn up(&mut self) {
        if let Some([x, y, z]) = self.at
            && z < self.above()
        {
            self.go([x, y, self.above()], Way::Fast);
        }
    }

    /// Goes to a place above another one, and down to just above the stock.
    fn over(&mut self, p: Point, keep: Option<&Keep<'_>>) -> f64 {
        self.up();
        self.go([p[0], p[1], self.above()], Way::Fast);
        let top = self.top(p, keep).max(0.0);
        self.go([p[0], p[1], (top + 1.0).min(self.above())], Way::Fast);
        top
    }

    /// Whether the way there is clear of all that is to stay.
    fn is_clear(&self, keep: &Keep<'_>, a: Point, b: Point) -> bool {
        let count = libm::ceil(2.0 * far(a, b) / self.grid.step).max(1.0) as usize;
        (0..=count).all(|k| {
            let t = k as f64 / count as f64;
            let p = [0, 1].map(|i| a[i] + t * (b[i] - a[i]));
            self.grid.between(keep.field, p) >= keep.from - 0.01
        })
    }

    /// How steeply it may go down: so that it never goes down faster than it may.
    fn slope(&self) -> f64 {
        (self.tool.plunge / self.tool.feed).clamp(0.02, 0.3)
    }

    /// Cuts along a line at one height. It gets there from beside it if that is clear, or from
    /// above, down along the line itself.
    fn cut(&mut self, ring: &Ring, z: f64, keep: &Keep<'_>, raised: &Raised) {
        let mut points = ring.points.clone();
        let near = |points: &[Point], at: Point| {
            let all = points.iter().enumerate();
            let by = |(_, p): &(usize, &Point)| far(**p, at);
            all.min_by(|a, b| by(a).total_cmp(&by(b)))
                .map_or(0, |(k, _)| k)
        };
        if let Some(at) = self.at.filter(|_| ring.closed) {
            let k = near(&points, flat(at));
            points.rotate_left(k);
        }
        let first = points[0];
        if ring.closed {
            points.push(first);
        }
        let points = dense(&points, raised, z);
        let place = |p: Point, z: f64| [p[0], p[1], raised.over(p, z)];
        let beside = self.at.is_some_and(|at| {
            let near = far(flat(at), first) <= (3.0 * self.tool.over).max(self.tool.width);
            near && libm::fabs(at[2] - z) < 1e-6 && self.is_clear(keep, flat(at), first)
        });
        if beside {
            self.go(place(first, z), Way::Cut);
        } else {
            let top = self.over(first, Some(keep));
            if top > z + 0.05 {
                self.down(&points, ring.closed, top, z, raised);
                if ring.closed {
                    // All of it once more from where it got down.
                    return;
                }
            } else {
                self.go(place(first, z), Way::Down);
            }
        }
        let all: Vec<Place> = points.iter().map(|p| place(*p, z)).collect();
        self.follow(&all, Way::Cut);
    }

    /// Down along a line: round and round, or to and fro. Of one that is closed all is cut
    /// afterwards.
    fn down(&mut self, points: &[Point], closed: bool, top: f64, z: f64, raised: &Raised) {
        let long: f64 = points.windows(2).map(|w| far(w[0], w[1])).sum();
        let place = |p: Point, z: f64| [p[0], p[1], raised.over(p, z)];
        if long < self.tool.radius().max(1.0) {
            self.go(place(points[0], z), Way::Down);
            if closed {
                let all: Vec<Place> = points.iter().map(|p| place(*p, z)).collect();
                self.follow(&all, Way::Cut);
            }
            return;
        }
        self.go([points[0][0], points[0][1], top], Way::Down);
        let (slope, count) = (self.slope(), points.len());
        let mut way = vec![[points[0][0], points[0][1], top]];
        let (mut k, mut forth, mut now) = (0usize, true, top);
        while now > z {
            if k + 1 == count && forth {
                if closed {
                    k = 0;
                } else {
                    forth = false;
                }
            } else if k == 0 && !forth {
                forth = true;
            }
            let next = if forth { k + 1 } else { k - 1 };
            let long = far(points[k], points[next]);
            let to = now - long * slope;
            if to <= z && long > 0.0 {
                // It gets there in between.
                let t = (now - z) / (long * slope);
                let p = [0, 1].map(|i| points[k][i] + t * (points[next][i] - points[k][i]));
                way.push(place(p, z));
            }
            now = to.max(z);
            way.push(place(points[next], now));
            k = next;
        }
        self.follow(&way, Way::Cut);
        if closed {
            let round = points[k..].iter().chain(&points[1..=k]);
            let all: Vec<Place> = round.map(|p| place(*p, z)).collect();
            self.follow(&all, Way::Cut);
        } else {
            let back: Vec<Place> = points[..=k].iter().rev().map(|p| place(*p, z)).collect();
            self.follow(&back, Way::Cut);
        }
    }

    /// Where a tool touches a wall from `p`, if that is as near as it gets.
    fn beside(&self, keep: &Keep<'_>, p: Point) -> Point {
        let (grid, step) = (self.grid, self.grid.step);
        let of = |x: f64, y: f64| grid.between(keep.field, [p[0] + x, p[1] + y]);
        let way = [
            of(step, 0.0) - of(-step, 0.0),
            of(0.0, step) - of(0.0, -step),
        ];
        let long = libm::hypot(way[0], way[1]).max(1e-9);
        [0, 1].map(|i| p[i] - way[i] / long * keep.from)
    }

    /// The places round there.
    fn wall(&self, keep: &Keep<'_>, p: Point) -> impl Iterator<Item = usize> + use<> {
        let (grid, step) = (self.grid, self.grid.step);
        let to = self.beside(keep, p);
        let rows = grid.span(1, to[1] - step, to[1] + step);
        rows.flat_map(move |j| {
            grid.span(0, to[0] - step, to[0] + step)
                .map(move |i| j * grid.nx + i)
        })
    }

    /// Cuts what is worth it of a line: of the last one along a wall, `keep` says where that is.
    fn cut_worth(&mut self, ring: &Ring, z: f64, is_last: bool, keep: &Keep<'_>, raised: &Raised) {
        let mut some = self.worth(ring, z, is_last.then_some(keep), raised);
        while !some.is_empty() {
            let k = self.nearest(&some);
            let piece = some.swap_remove(k);
            self.cut(&piece, z, keep, raised);
            if is_last {
                for p in &piece.points {
                    for n in self.wall(keep, *p) {
                        self.walls[n] = self.walls[n].min(z as f32);
                    }
                }
            }
        }
    }

    /// The pieces of a line along which there is something to take off.
    fn worth(&self, ring: &Ring, z: f64, wall: Option<&Keep<'_>>, raised: &Raised) -> Vec<Ring> {
        let count = ring.points.len();
        let wall_needs = |p: Point| {
            wall.is_some_and(|keep| {
                let mut all = self.wall(keep, p);
                all.any(|n| f64::from(self.walls[n]) > z + ENOUGH)
            })
        };
        let mut is: Vec<bool> = ring
            .points
            .iter()
            .map(|p| self.needs(*p, raised.over(*p, z)) || wall_needs(*p))
            .collect();
        if !is.contains(&true) {
            return Vec::new();
        }
        // A bit more at each end, and small gaps are gone over.
        let more = libm::ceil(self.tool.radius() / self.grid.step) as usize;
        let mut wide = vec![false; count];
        for (k, _) in is.iter().enumerate().filter(|(_, is)| **is) {
            for n in 0..=2 * more {
                match ring.closed {
                    true => wide[(k + count * (1 + more / count) + n - more) % count] = true,
                    false if (more..count + more).contains(&(k + n)) => wide[k + n - more] = true,
                    false => {}
                }
            }
        }
        is = wide;
        if ring.closed && !is.contains(&false) {
            return [ring.clone()].into();
        }
        let start = if ring.closed {
            is.iter().position(|is| !is).unwrap_or(0)
        } else {
            0
        };
        let mut out: Vec<Ring> = Vec::new();
        let mut on = false;
        for k in 0..count {
            let k = (start + k) % count;
            if is[k] {
                if !on {
                    out.push(Ring::default());
                }
                let last = out.last_mut().expect("just made");
                last.points.push(ring.points[k]);
            }
            on = is[k];
        }
        out.retain(|ring| ring.points.len() > 1);
        out
    }
}

fn square_of(a: Place, b: Place) -> f64 {
    let way = [b[0] - a[0], b[1] - a[1]];
    way[0] * way[0] + way[1] * way[1]
}

/// With points close enough to each other where bridges are.
fn dense(points: &[Point], raised: &Raised, z: f64) -> Vec<Point> {
    if raised.at.is_empty() || z >= raised.high {
        return points.to_vec();
    }
    let reach = raised.half + raised.high - z;
    let mut out = vec![points[0]];
    for pair in points.windows(2) {
        let long = far(pair[0], pair[1]);
        let near = raised.at.iter().any(|b| {
            let middle = [0, 1].map(|i| (pair[0][i] + pair[1][i]) / 2.0);
            far(*b, middle) < reach + long / 2.0 + 0.5
        });
        let count = match near {
            true => libm::ceil(long / 0.25).max(1.0) as usize,
            false => 1,
        };
        for k in 1..=count {
            let t = k as f64 / count as f64;
            out.push([0, 1].map(|i| pair[0][i] + t * (pair[1][i] - pair[0][i])));
        }
    }
    out
}

/// Without points that are on a line between others, or as good as.
fn simple(points: &[Place]) -> Vec<Place> {
    const OFF: f64 = 0.004;
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut todo = vec![(0, points.len() - 1)];
    while let Some((from, to)) = todo.pop() {
        let (a, b) = (points[from], points[to]);
        let way = [0, 1, 2].map(|i| b[i] - a[i]);
        let square: f64 = way.iter().map(|v| v * v).sum();
        let mut worst = (OFF * OFF, 0);
        for (k, p) in points.iter().enumerate().take(to).skip(from + 1) {
            let w = [0, 1, 2].map(|i| p[i] - a[i]);
            let t = match square > 0.0 {
                true => ((0..3).map(|i| w[i] * way[i]).sum::<f64>() / square).clamp(0.0, 1.0),
                false => 0.0,
            };
            let off: f64 = (0..3)
                .map(|i| (w[i] - t * way[i]) * (w[i] - t * way[i]))
                .sum();
            if off > worst.0 {
                worst = (off, k);
            }
        }
        if worst.1 > 0 {
            keep[worst.1] = true;
            todo.push((from, worst.1));
            todo.push((worst.1, to));
        }
    }
    let kept = points.iter().zip(keep).filter(|(_, keep)| *keep);
    kept.map(|(p, _)| *p).collect()
}

/// What the clearing of one tool needs to know at every level.
struct Clearing {
    /// How far each place is from what the part covers, seen from above.
    beside: Vec<f32>,
    /// Holes that are cleared altogether.
    small: Vec<bool>,
    /// The tool's middle stays so far from a wall, and at first so far.
    keeps: [f64; 2],
    /// Where its middle may be.
    within: Vec<bool>,
}

impl Planner<'_> {
    fn clearing(&self) -> Clearing {
        let (radius, step) = (self.tool.radius(), self.grid.step);
        let keeps = [radius, radius + self.job.stock.spare];
        let near = keeps[1] + 2.0 * step;
        let beside = self.job.solid.clearance(&self.grid, &self.high, 0.0, near);
        // Places that are not the part's, by where they hang together. The first is outside.
        let (of, count) = patches(&self.grid, |n| beside[n] > 0.0);
        let mut widest = vec![0.0f32; count + 1];
        for (n, of) in of.iter().enumerate() {
            widest[*of as usize] = widest[*of as usize].max(beside[n]);
        }
        let outside = of[0];
        // What would fall out of a larger one stays in it, on bridges.
        let is_small =
            |of: u32| of != 0 && of != outside && f64::from(widest[of as usize]) < 3.0 * radius;
        let small: Vec<bool> = of.iter().map(|of| is_small(*of)).collect();
        let edge = keeps[1] + 1.5 * step;
        let within = beside.iter().zip(&small);
        let within = within.map(|(far, small)| *small || f64::from(*far) <= edge);
        Clearing {
            within: within.collect(),
            beside,
            small,
            keeps,
        }
    }

    /// Clears what is above one level, without cutting the parts out.
    fn clear(&mut self, of: &Clearing, z: f64) {
        let [last, first] = of.keeps;
        let step = self.grid.step;
        let near = first + 2.0 * step;
        let solid = self.job.solid;
        let mut field = solid.clearance(&self.grid, &self.high, z.max(0.0), near);
        let is_top = field.iter().all(|v| *v > 0.0);
        if is_top {
            // Nothing of the part is that high: from the edge inwards.
            field = distances(&self.grid, |n| !of.within[n]);
            let more = (last - step) as f32;
            field.iter_mut().for_each(|v| *v += more);
        }
        let grid = self.grid;
        let is_free = |n: usize| of.within[n] && f64::from(field[n]) >= last;
        let (patch, count) = patches(&grid, is_free);
        let mut widest = vec![0.0f32; count + 1];
        for (n, of) in patch.iter().enumerate() {
            widest[*of as usize] = widest[*of as usize].max(field[n]);
        }
        let most = f64::from(widest[1..].iter().copied().fold(0.0, f32::max));
        // From far away to what stays.
        let mut levels = vec![last];
        let mut next = match is_top || first == last {
            true => last + self.tool.over,
            false => first,
        };
        while next < most {
            levels.push(next);
            next += self.tool.over;
        }
        levels.reverse();
        let patch_of = |ring: &Ring| {
            ring.points.iter().find_map(|p| {
                let n = grid.near(*p);
                let (i, j) = (n % grid.nx, n / grid.nx);
                let xs = i.saturating_sub(1)..(i + 2).min(grid.nx);
                let mut ys = j.saturating_sub(1)..(j + 2).min(grid.ny);
                ys.find_map(|j| xs.clone().map(|i| patch[j * grid.nx + i]).find(|p| *p != 0))
            })
        };
        let is_beside = |ring: &Ring| {
            let mut points = ring.points.iter();
            points.all(|p| {
                let is_far = grid.between(&of.beside, *p) > last - 1.5 * step;
                is_far && !of.small[grid.near(*p)]
            })
        };
        // For each patch the lines at each distance, the last of them those along the walls.
        let mut todo: Vec<Vec<Vec<Ring>>> = vec![Vec::new(); count + 1];
        for level in levels {
            let mut some = vec![Vec::new(); count + 1];
            for ring in rings(&grid, &field, level, |n| of.within[n]) {
                // What goes round the outside of a part is for when it is cut out.
                if !is_beside(&ring)
                    && let Some(patch) = patch_of(&ring)
                {
                    some[patch as usize].push(ring);
                }
            }
            for (all, some) in todo.iter_mut().zip(some) {
                all.push(some);
            }
        }
        let keep = Keep {
            field: &field,
            from: last,
        };
        for (patch_number, of_patch) in todo.into_iter().enumerate().skip(1) {
            let count = of_patch.len();
            for (k, mut level) in of_patch.into_iter().enumerate() {
                while !level.is_empty() {
                    let ring = level.swap_remove(self.nearest(&level));
                    let is_last = k + 1 == count && !is_top;
                    self.cut_worth(&ring, z, is_last, &keep, &Raised::default());
                }
            }
            if self.tool.kind == Kind::Flat {
                self.rest(z, &keep, |n| {
                    patch[n] == patch_number as u32
                        && f64::from(field[n]) >= last
                        && (of.beside[n] == 0.0 || of.small[n])
                });
            }
        }
    }

    /// Which of some lines begins nearest to where the tool is.
    fn nearest(&self, some: &[Ring]) -> usize {
        let at = self.at.map_or([0.0; 2], flat);
        let by = |ring: &Ring| match ring.closed {
            true => ring
                .points
                .iter()
                .map(|p| far(*p, at))
                .fold(f64::INFINITY, f64::min),
            false => far(ring.points[0], at),
        };
        let all = some.iter().enumerate().map(|(k, ring)| (k, by(ring)));
        all.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(k, _)| k)
    }

    /// What stayed between the lines: small spots, one after the other.
    fn rest(&mut self, z: f64, keep: &Keep<'_>, is_here: impl Fn(usize) -> bool) {
        let spots: Vec<usize> = (0..self.grid.len())
            .filter(|n| f64::from(self.left[*n]) > z + ENOUGH && is_here(*n))
            .collect();
        for n in spots {
            if f64::from(self.left[n]) <= z + ENOUGH {
                continue;
            }
            let p = self.grid.at(n % self.grid.nx, n / self.grid.nx);
            let beside = self.at.is_some_and(|at| {
                libm::fabs(at[2] - z) < 1e-6
                    && far(flat(at), p) < 2.0 * self.tool.width
                    && self.is_clear(keep, flat(at), p)
            });
            if beside {
                self.go([p[0], p[1], z], Way::Cut);
            } else {
                self.over(p, Some(keep));
                self.go([p[0], p[1], z], Way::Down);
            }
        }
    }

    /// Cuts the parts out, each all the way before the next.
    fn cut_out(&mut self, of: &Clearing, levels: &[f64]) {
        let grid = self.grid;
        let is_slot = |n: usize| of.within[n] && !of.small[n];
        let mut outlines = rings(&grid, &of.beside, of.keeps[0], is_slot);
        let around = match of.keeps[0] == of.keeps[1] {
            true => Vec::new(),
            false => rings(&grid, &of.beside, of.keeps[1], is_slot),
        };
        let keep = Keep {
            field: &of.beside,
            from: of.keeps[0],
        };
        while !outlines.is_empty() {
            // Holes before what they are in.
            let small = |ring: &Ring| (ring.points.len(), ring.closed);
            let k = (0..outlines.len()).min_by_key(|k| small(&outlines[*k]));
            let ring = outlines.swap_remove(k.unwrap_or(0));
            let raised = self.bridges(&ring, &keep);
            let first: Vec<&Ring> = around
                .iter()
                .filter(|other| belongs(other, &ring))
                .collect();
            for z in levels {
                for around in &first {
                    self.cut_worth(around, *z, false, &keep, &raised);
                }
                self.cut_worth(&ring, *z, true, &keep, &raised);
            }
        }
    }

    /// Where a part hangs on what is round it: where its edge is straight, if it is anywhere.
    /// The same for every tool that goes round it.
    fn bridges(&mut self, ring: &Ring, keep: &Keep<'_>) -> Raised {
        let Some(bridges) = self.job.stock.bridges else {
            return Raised::default();
        };
        let points = &ring.points;
        let radius = self.tool.radius();
        let is_known = self.hangs.iter().any(|b| {
            let near = points
                .iter()
                .map(|p| far(*p, *b))
                .fold(f64::INFINITY, f64::min);
            near < radius + 0.3
        });
        let mut along = vec![0.0];
        for pair in points.windows(2) {
            along.push(along[along.len() - 1] + far(pair[0], pair[1]));
        }
        let long = along[along.len() - 1];
        let half = bridges.wide / 2.0 + radius;
        let thick = self.job.stock.size[2];
        // Not so many that they meet.
        let most = (long / (4.0 * half)) as usize;
        let count = (libm::round(long / bridges.apart) as usize)
            .max(2)
            .min(most.max(1));
        let share = long / count as f64;
        for n in 0..if is_known { 0 } else { count } {
            let middle = (n as f64 + 0.5) * share;
            // How much it turns within a bridge's width of there.
            let bend = |k: usize| {
                let find = |to: f64| along.partition_point(|a| *a < to).min(points.len() - 1);
                let (a, b) = (find(along[k] - half), find(along[k] + half));
                let cord = far(points[a], points[b]);
                (along[b] - along[a]) - cord
            };
            let score = |k: &usize| {
                let off = libm::fabs(along[*k] - middle) / share;
                bend(*k) + 0.2 * off * half
            };
            let range = |k: &usize| libm::fabs(along[*k] - middle) <= share / 3.0;
            let best = (0..points.len())
                .filter(range)
                .min_by(|a, b| score(a).total_cmp(&score(b)));
            if let Some(k) = best {
                // At the wall itself, as other tools go round at another distance.
                self.hangs.push(self.beside(keep, points[k]));
            }
        }
        Raised {
            at: self.hangs.clone(),
            high: bridges.high.min(thick / 2.0),
            half: libm::hypot(half, radius),
        }
    }

    /// Along lines, with the tool's middle on them.
    fn mark(&mut self, mark: &Mark) {
        let points = &mark.line.points;
        if points.len() < 2 {
            return;
        }
        let thick = self.job.stock.size[2];
        let count = libm::ceil((thick - mark.floor) / self.tool.depth - 1e-6).max(1.0);
        let mut points = points.clone();
        if mark.line.closed {
            points.push(points[0]);
        }
        for k in 1..=count as usize {
            let z = thick - (thick - mark.floor) * k as f64 / count;
            let here = |at: Place| far(flat(at), points[0]) < 1e-6 && at[2] < thick;
            if !self.at.is_some_and(here) {
                self.over(points[0], None);
            }
            self.go([points[0][0], points[0][1], z], Way::Down);
            let all: Vec<Place> = points.iter().map(|p| [p[0], p[1], z]).collect();
            self.follow(&all, Way::Cut);
            if !mark.line.closed {
                points.reverse();
            }
        }
    }

    /// Follows the surface line by line: those along X where it is not steep along Y, and those
    /// along Y for the rest.
    fn finish(&mut self) {
        let solid = self.job.solid;
        let Some(surface) = Surface::new(solid, self.tool.kind, self.tool.radius()) else {
            return;
        };
        let (grid, radius) = (self.grid, self.tool.radius());
        let thick = self.job.stock.size[2];
        let near = radius + 2.0 * grid.step;
        let beside = solid.clearance(&grid, &self.high, 0.0, near);
        let lowest = |p: Point| surface.touch(p).max(0.0);
        let mut tip = vec![f32::NAN; grid.len()];
        let mut over = 0.0f64;
        for (n, tip) in tip.iter_mut().enumerate() {
            if f64::from(beside[n]) <= radius {
                let z = lowest(grid.at(n % grid.nx, n / grid.nx));
                *tip = z as f32;
                if beside[n] == 0.0 {
                    over = over.max(f64::from(self.left[n]) - z);
                }
            }
        }
        // Where the stock is still much higher it goes down to it bit by bit.
        let count = libm::ceil((over / self.tool.depth - 0.05).max(1.0)) as usize;
        for k in (0..count).rev() {
            let floor = match k {
                0 => f64::NEG_INFINITY,
                _ => thick - (count - k) as f64 * self.tool.depth,
            };
            for axis in 0..2 {
                self.rows(&surface, &tip, &beside, floor, axis);
            }
        }
    }

    fn rows(
        &mut self,
        surface: &Surface<'_>,
        tip: &[f32],
        beside: &[f32],
        floor: f64,
        axis: usize,
    ) {
        let grid = self.grid;
        let other = 1 - axis;
        let (radius, fine) = (self.tool.radius(), self.tool.fine);
        let (along, across) = ([grid.nx, grid.ny][axis], [grid.nx, grid.ny][other]);
        let wide = (across - 1) as f64 * grid.step;
        let step = grid.step.min(radius / 4.0);
        let samples = ((along - 1) as f64 * grid.step / step) as usize;
        let height = |p: Point| surface.touch(p).max(0.0).max(floor);
        let rise = |n: usize, axis: usize| {
            let by = [1, grid.nx][axis];
            let of = |n: Option<usize>| n.and_then(|n| tip.get(n)).copied().unwrap_or(f32::NAN);
            let (a, b, c) = (of(n.checked_sub(by)), tip[n], of(n.checked_add(by)));
            let one = libm::fabsf(b - a);
            let two = libm::fabsf(c - b);
            one.max(two) / grid.step as f32
        };
        let mut back = false;
        for row in 0..=(wide / fine) as usize {
            let place = |k: usize| {
                let mut p = grid.from;
                p[axis] += k as f64 * step;
                p[other] += (row as f64 * fine).min(wide);
                p
            };
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for k in 0..=samples {
                let p = place(k);
                let n = grid.near(p);
                if tip[n].is_nan() {
                    continue;
                }
                let (here, there) = (rise(n, axis), rise(n, other));
                let is_mine = match axis {
                    0 => there <= 1.0 || there <= here,
                    _ => there <= 1.0 && here > 1.0 || there < here,
                };
                if !is_mine {
                    continue;
                }
                let z = height(p);
                let worth = self.under(p, 0.0).any(|(n, far)| {
                    beside[n] == 0.0 && f64::from(self.left[n]) > z + self.tool.rise(far) + ENOUGH
                });
                if !worth {
                    continue;
                }
                match runs.last_mut() {
                    Some(last) if ((k - last.1) as f64) * step < self.tool.width => last.1 = k,
                    _ => runs.push((k, k)),
                }
            }
            if back {
                runs.reverse();
            }
            for (from, to) in runs {
                let mut points: Vec<Point> = (from..=to).map(place).collect();
                if back {
                    points.reverse();
                }
                let first = points[0];
                let beside = self
                    .at
                    .filter(|at| at[2] < thick_of(self) && far(flat(*at), first) <= 3.0 * fine);
                match beside {
                    Some(at) => {
                        let way = trace(&height, &[flat(at), first]);
                        self.follow(&way, Way::Cut);
                    }
                    None => {
                        self.over(first, None);
                        self.go([first[0], first[1], height(first)], Way::Down);
                    }
                }
                let way = trace(&height, &points);
                self.follow(&way, Way::Cut);
            }
            back = !back;
        }
    }
}

fn thick_of(of: &Planner<'_>) -> f64 {
    of.job.stock.size[2] + 0.01
}

/// A line over a surface, with points as close as it takes.
fn trace(height: &impl Fn(Point) -> f64, points: &[Point]) -> Vec<Place> {
    fn between(
        height: &impl Fn(Point) -> f64,
        a: Place,
        b: Place,
        deep: u32,
        out: &mut Vec<Place>,
    ) {
        let p = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let z = height(p);
        let off = libm::fabs(z - (a[2] + b[2]) / 2.0);
        if off > 0.004 && deep > 0 && far(flat(a), flat(b)) > 1e-4 {
            let middle = [p[0], p[1], z];
            between(height, a, middle, deep - 1, out);
            out.push(middle);
            between(height, middle, b, deep - 1, out);
        }
    }
    let place = |p: Point| [p[0], p[1], height(p)];
    let mut out = vec![place(points[0])];
    for p in &points[1..] {
        let (a, b) = (out[out.len() - 1], place(*p));
        between(height, a, b, 7, &mut out);
        out.push(b);
    }
    out
}

/// Whether one line runs beside another all the way.
fn belongs(ring: &Ring, to: &Ring) -> bool {
    let p = ring.points[0];
    let near = to
        .points
        .iter()
        .map(|q| far(p, *q))
        .fold(f64::INFINITY, f64::min);
    near < 3.0
}

/// Heights from the top of the stock down, no more than `depth` apart, with all in `flats`.
fn levels(top: f64, flats: &[f64], bottom: f64, depth: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut from = top;
    let flats = flats
        .iter()
        .copied()
        .filter(|z| *z < top - 1e-6 && *z > bottom + 1e-6);
    for to in flats.chain([bottom]) {
        let count = libm::ceil((from - to) / depth - 1e-6).max(1.0) as usize;
        for k in 1..=count {
            out.push(from - (from - to) * k as f64 / count as f64);
        }
        from = to;
    }
    out
}

/// Works out where the tools go. `None` if there is nothing to cut, or nothing to cut it with.
/// `said` hears how much of it is done, from 0 to 1.
pub fn plan(job: Job<'_>, said: &mut dyn FnMut(f64)) -> Option<Plan> {
    let Job {
        solid,
        stock,
        tools,
    } = job;
    let [low, high] = solid.room()?;
    let thick = stock.size[2];
    let widest = tools.iter().map(|t| t.width).fold(0.0f64, f64::max);
    let round = tools.iter().filter(|t| t.kind != Kind::Vee);
    let finest = round.map(Tool::radius).fold(f64::INFINITY, f64::min);
    let finest = if finest.is_finite() { finest } else { 1.0 };
    let more = widest + stock.spare + 1.0;
    let size = [0, 1].map(|i| high[i] - low[i] + 2.0 * more);
    let step = (finest / 6.0)
        .min(0.5)
        .max(libm::sqrt(size[0] * size[1] / 2.5e6))
        .max(0.04);
    let grid = Grid {
        // Not on round numbers, where the edges of parts are.
        from: [0, 1].map(|i| low[i] - more - 0.37 * step),
        step,
        nx: (size[0] / step) as usize + 2,
        ny: (size[1] / step) as usize + 2,
    };
    let mut order: Vec<usize> = (0..tools.len()).collect();
    let rank = |t: &Tool| match t.kind {
        Kind::Flat => 0,
        Kind::Vee => 1,
        Kind::Ball => 2,
    };
    order.sort_by(|a, b| {
        let (a, b) = (&tools[*a], &tools[*b]);
        let wide = b.width.total_cmp(&a.width);
        rank(a).cmp(&rank(b)).then(wide)
    });
    let has = |kind: Kind| {
        order
            .iter()
            .copied()
            .filter(move |t| tools[*t].kind == kind)
    };
    let mut clears: Vec<usize> = has(Kind::Flat).collect();
    if clears.is_empty() {
        clears.extend(has(Kind::Ball).next());
    }
    let curved = solid.is_curved();
    let finishes = match curved {
        true => has(Kind::Ball).next_back().or(clears.last().copied()),
        false => None,
    };
    let marks = match solid.marks.is_empty() {
        true => None,
        // The narrowest there is.
        false => has(Kind::Vee).next_back().or(order
            .iter()
            .copied()
            .min_by(|a, b| tools[*a].width.total_cmp(&tools[*b].width))),
    };
    let high = solid.heights(&grid);
    let mut planner = Planner {
        job,
        grid,
        left: vec![thick as f32; grid.len()],
        walls: vec![thick as f32; grid.len()],
        hangs: Vec::new(),
        high,
        moves: Vec::new(),
        at: None,
        tool: *tools.first()?,
    };
    let is_solid = !solid.triangles.is_empty() || !solid.walls.is_empty();
    let flats = solid.flats(1.0);
    let mut work: Vec<(usize, Vec<Move>)> = Vec::new();
    // Without bridges a part is loose once it is cut out, so that comes last of all.
    let mut last = None;
    let count = order.len() as f64;
    for (n, t) in order.iter().copied().enumerate() {
        let done = n as f64 / count;
        said(done);
        planner.tool = tools[t];
        planner.at = None;
        let mut cuts_out = None;
        if is_solid && clears.contains(&t) {
            let of = planner.clearing();
            let mut all = levels(thick, &flats, 0.0, planner.tool.depth);
            // The bottom itself is only cut where something goes through.
            all.pop();
            if of.small.contains(&true) {
                let from = all.last().copied().unwrap_or(thick);
                all.extend(levels(from, &[], -stock.under, planner.tool.depth));
            }
            let mut before = thick;
            // What follows the surface afterwards should not find steps that are too high for it.
            let stairs = finishes.map(|f| planner.tool.depth.min(tools[f].width / 2.0).max(0.2));
            let share = 1.0 / all.len().max(1) as f64;
            for (k, z) in all.iter().enumerate() {
                said(done + 0.8 * k as f64 * share / count);
                planner.clear(&of, *z);
                if let Some(high) = stairs {
                    let count = libm::ceil((before - z) / high - 1e-6) as usize;
                    for k in 1..count {
                        let z = z + (before - z) * k as f64 / count as f64;
                        planner.clear(&of, z);
                    }
                }
                before = *z;
            }
            if curved {
                // And between the last level and the bottom.
                let high = stairs.unwrap_or(planner.tool.depth);
                let count = libm::ceil(before.max(0.0) / high - 1e-6) as usize;
                for k in (1..count).rev() {
                    planner.clear(&of, before * k as f64 / count as f64);
                }
            }
            cuts_out = Some(of);
        }
        if marks == Some(t) {
            solid.marks.iter().for_each(|mark| planner.mark(mark));
        }
        if finishes == Some(t) {
            said(done + 0.85 / count);
            planner.finish();
        }
        if let Some(of) = cuts_out {
            let down = levels(thick, &[], -stock.under, planner.tool.depth);
            if stock.bridges.is_some() || n + 1 == order.len() {
                planner.cut_out(&of, &down);
            } else if last.is_none() {
                last = Some((t, of, down));
            }
        }
        planner.up();
        work.push((t, core::mem::take(&mut planner.moves)));
    }
    if let Some((t, of, down)) = last {
        planner.tool = tools[t];
        planner.at = None;
        planner.cut_out(&of, &down);
        planner.up();
        work.push((t, core::mem::take(&mut planner.moves)));
    }
    work.retain(|(_, moves)| moves.iter().any(|m| m.way != Way::Fast));
    if work.is_empty() {
        return None;
    }
    let deep = tools.iter().enumerate().map(|(t, _)| {
        let mine = work.iter().filter(|(of, _)| *of == t);
        let lowest = mine.flat_map(|(_, moves)| moves).map(|m| m.to[2]);
        lowest.fold(0.0, |deep: f64, z| deep.max(thick - z))
    });
    let deep = deep.collect();
    let missed = missed(&grid, &planner.high, &planner.left);
    said(1.0);
    Some(Plan {
        work,
        missed,
        deep,
        hidden: solid.hidden(),
        goal: planner.high,
        left: planner.left,
        grid,
    })
}

/// Where more than a bit is left, in mm². At a step a place may be on either side of it.
fn missed(grid: &Grid, goal: &[f32], left: &[f32]) -> f64 {
    let mut count = 0usize;
    for j in 1..grid.ny - 1 {
        for i in 1..grid.nx - 1 {
            let n = j * grid.nx + i;
            if goal[n] == NONE || left[n] < goal[n] + 0.3 {
                continue;
            }
            let round = [n - 1, n + 1, n - grid.nx, n + grid.nx];
            let most = round.iter().fold(goal[n], |z, n| z.max(goal[*n]));
            count += usize::from(left[n] > most + 0.3);
        }
    }
    count as f64 * grid.step * grid.step
}
