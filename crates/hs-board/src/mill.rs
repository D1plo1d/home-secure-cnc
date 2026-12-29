// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a mill makes a board.

use crate::copper::{long, sweep};
use crate::gerber::{Thing, room};
use crate::{Hole, Place, Point, far, field};
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::f64::consts::TAU;
use hs_mill::{Grid, Kind, Ring, distances, patches, rings};

/// What is to be made, in the places of its files.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// The copper in front and at the back. Without one there is nothing to cut on that side.
    pub copper: [Option<Vec<(bool, Thing)>>; 2],
    /// Its edge, and that of what is cut out of it, as straight pieces in any order.
    pub edge: Vec<[Point; 2]>,
    /// What is drilled.
    pub holes: Vec<Hole>,
}

/// A tool that cuts sideways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cutter {
    /// What it looks like: an end mill, or a point.
    pub kind: Kind,
    /// How wide it is, in millimetres; of a point: at its very tip.
    pub width: f64,
    /// Of a point: the angle between its sides, in degrees.
    pub angle: f64,
    /// How deep it goes at once.
    pub depth: f64,
    /// How fast it goes, in millimetres a minute.
    pub feed: f64,
    /// How fast it goes down.
    pub plunge: f64,
    /// Turns a minute.
    pub turns: f64,
    /// How long it is from its tip to where it no longer cuts.
    pub reach: f64,
}

impl Cutter {
    /// How wide what it cuts is at the top, so far down.
    pub fn wide(&self, deep: f64) -> f64 {
        match self.kind {
            Kind::Vee => self.width + 2.0 * deep * libm::tan(self.angle.to_radians() / 2.0),
            _ => self.width,
        }
    }
}

/// How copper is cut round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Copper {
    /// With what. Its depth is how deep it goes in all.
    pub tool: Cutter,
    /// How much copper goes round what stays, in millimetres; 1000 or more for all of it. At
    /// least as wide as the tool cuts.
    pub wide: f64,
    /// How far apart its lines are, as a share of what it cuts.
    pub over: f64,
}

/// A drill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drill {
    /// How wide it is.
    pub width: f64,
    /// How far it goes before it comes up to clear itself.
    pub depth: f64,
    /// How fast it goes down, in millimetres a minute.
    pub plunge: f64,
    /// Turns a minute.
    pub turns: f64,
    /// How long it is.
    pub reach: f64,
}

/// What a board hangs on until somebody breaks it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bridges {
    /// How high they are above the bottom.
    pub high: f64,
    /// How wide.
    pub wide: f64,
    /// About how far from each other.
    pub apart: f64,
}

/// Two holes beside the board, that go on into what is under it. With pins in them the board can
/// be turned over, and everything is where it was. Or a camera on the mill looks where they are
/// then, and nothing has to go in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pins {
    /// How wide they are.
    pub width: f64,
    /// How far they go into what is under the board.
    pub deep: f64,
    /// A camera looks for them, and there are no pins.
    pub seen: bool,
}

impl Pins {
    /// Where the holes are on stock of this size: at the same places from either side.
    pub(crate) fn places(&self, stock: Point) -> [Point; 2] {
        let y = 3.0 + self.width / 2.0;
        [[stock[0] / 2.0, y], [stock[0] / 2.0, stock[1] - y]]
    }
}

/// The stock, and how it is worked on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct How {
    /// How thick it is.
    pub thick: f64,
    /// How far below it a cut goes that goes through.
    pub under: f64,
    /// How high above it a tool travels.
    pub safe: f64,
    /// How much another drill may differ from a hole and still be used for it.
    pub near: f64,
    /// How many boards side by side, along X and Y.
    pub copies: [usize; 2],
    /// What boards hang on.
    pub bridges: Option<Bridges>,
    /// For a board that is turned over.
    pub pins: Option<Pins>,
}

/// How a tool gets somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// As fast as it goes, through the air.
    Fast,
    /// Cutting.
    Cut,
    /// Down.
    Down,
}

/// One straight move. Z is 0 at the top of the stock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    /// Where to.
    pub to: Place,
    /// How.
    pub way: Way,
}

/// What one tool does.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    /// What a person calls the tool.
    pub name: String,
    /// Whether the stock is turned over before.
    pub turned: bool,
    /// Turns a minute.
    pub turns: f64,
    /// How fast it cuts, and goes down, in millimetres a minute.
    pub feed: [f64; 2],
    /// Where it goes.
    pub moves: Vec<Move>,
    /// How deep it gets, and how long it is.
    pub deep: [f64; 2],
}

/// What comes out, seen from the side that is worked on.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// How large a dot is, in millimetres.
    pub step: f64,
    /// How many along X, and along Y.
    pub size: [usize; 2],
    /// 0: nothing that is said. 1: copper that is wanted. 2: copper that is left over. 3: cut away.
    /// 4: a hole, or outside. 5: where two pieces of copper that should not be are still joined.
    pub dots: Vec<u8>,
}

/// How a mill makes the board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Made {
    /// What the tools do, one after the other.
    pub work: Vec<Work>,
    /// How large the stock is at least, along X and Y.
    pub stock: Point,
    /// How large one board is.
    pub board: Point,
    /// Where copper that should not be joined still is, by the side (0: front), in the places
    /// of the stock.
    pub joined: Vec<(usize, Point)>,
    /// Holes that none of the tools can make, by how wide they are, and how many.
    pub left: Vec<(f64, usize)>,
    /// Something is cut out of the board that is too narrow for the tool.
    pub narrow: bool,
    /// How each side looks.
    pub pictures: [Option<Picture>; 2],
}

/// To a thousandth, without what says nothing.
pub(crate) fn number(v: f64) -> String {
    let n = libm::round(v * 1000.0) as i64;
    let sign = if n < 0 { "-" } else { "" };
    let (whole, part) = (n.unsigned_abs() / 1000, n.unsigned_abs() % 1000);
    if part == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{part:03}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

fn called(tool: &Cutter) -> String {
    match tool.kind {
        Kind::Vee => format!("V-bit, {}°", number(tool.angle)),
        _ => format!("end mill, {} mm", number(tool.width)),
    }
}

/// A tool on its way.
struct Path {
    moves: Vec<Move>,
    at: Option<Place>,
    safe: f64,
}

impl Path {
    fn new(safe: f64) -> Self {
        Self {
            moves: Vec::new(),
            at: None,
            safe,
        }
    }

    fn go(&mut self, to: Place, way: Way) {
        if self.at != Some(to) {
            self.moves.push(Move { to, way });
            self.at = Some(to);
        }
    }

    fn up(&mut self) {
        if let Some([x, y, z]) = self.at
            && z < self.safe
        {
            self.go([x, y, self.safe], Way::Fast);
        }
    }

    /// Above a place, close to the stock.
    fn over(&mut self, [x, y]: Point) {
        self.up();
        self.go([x, y, self.safe], Way::Fast);
        self.go([x, y, self.safe.min(0.5)], Way::Fast);
    }

    fn at(&self) -> Point {
        self.at.map_or([0.0; 2], |[x, y, _]| [x, y])
    }

    /// Round and round a line that ends where it began, down from `from` to `to` by no more than
    /// `slope` for each millimetre and `depth` for each time round, and once round at the bottom.
    /// `raised` says how high it stays at least, so far along it.
    fn round(
        &mut self,
        line: &[Point],
        [from, to]: [f64; 2],
        [slope, depth]: [f64; 2],
        raised: &impl Fn(f64) -> f64,
    ) {
        let whole = long(line);
        if whole < 1e-6 {
            // Only down.
            let [x, y] = line[0];
            let mut z = from;
            while z > to {
                z = (z - depth).max(to);
                self.go([x, y, z], Way::Down);
                self.go([x, y, from.max(z)], Way::Fast);
            }
            self.go([x, y, to], Way::Down);
            return;
        }
        let slope = slope.min(depth / whole);
        let mut z = from;
        let mut last = z <= to;
        loop {
            let mut along = 0.0;
            for pair in line.windows(2) {
                let part = far(pair[0], pair[1]);
                let next = (z - slope * part).max(to);
                if next == to && z > to && slope > 0.0 {
                    // It gets there on the way.
                    let t = (z - to) / (slope * part);
                    let p = [0, 1].map(|i| pair[0][i] + t * (pair[1][i] - pair[0][i]));
                    self.go([p[0], p[1], to.max(raised(along + t * part))], Way::Cut);
                }
                z = next;
                along += part;
                let [x, y] = pair[1];
                self.go([x, y, z.max(raised(along))], Way::Cut);
            }
            if last {
                return;
            }
            last = z <= to;
        }
    }
}

/// Without points that are on a line between others, or as good as.
fn simple(points: &[Point]) -> Vec<Point> {
    const OFF: f64 = 0.002;
    if points.len() < 3 {
        return points.into();
    }
    let mut keep = vec![false; points.len()];
    (keep[0], keep[points.len() - 1]) = (true, true);
    // One that is closed has to be more than there and back.
    let mut todo = vec![(0, points.len() - 1)];
    while let Some((from, to)) = todo.pop() {
        let (a, b) = (points[from], points[to]);
        let way = [b[0] - a[0], b[1] - a[1]];
        let length = far(a, b);
        let mut worst = (OFF, 0);
        for (k, p) in points.iter().enumerate().take(to).skip(from + 1) {
            let w = [p[0] - a[0], p[1] - a[1]];
            let along = w[0] * way[0] + w[1] * way[1];
            let off = match length > 1e-9 && along > 0.0 && along < length * length {
                true => libm::fabs(w[0] * way[1] - w[1] * way[0]) / length,
                false => far(*p, a).min(far(*p, b)),
            };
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

/// Which of some lines begins nearest to a place, and at which of its points.
fn nearest(some: &[Ring], at: Point) -> (usize, usize) {
    let mut best = (f64::INFINITY, 0, 0);
    for (k, ring) in some.iter().enumerate() {
        // Every one of a long line is not looked at.
        let by = (ring.points.len() / 24).max(1);
        for (n, p) in ring.points.iter().enumerate().step_by(by) {
            let off = far(*p, at);
            if off < best.0 {
                best = (off, k, n);
            }
            if !ring.closed {
                break;
            }
        }
    }
    (best.1, best.2)
}

/// A closed line from one of its points and back there.
fn from_there(ring: Ring, first: usize) -> Vec<Point> {
    let mut points = ring.points;
    if ring.closed {
        points.rotate_left(first);
        points.push(points[0]);
    }
    points
}

/// One side of a board as it is worked on.
struct Face {
    side: usize,
    grid: Grid,
    dots: Vec<u8>,
}

/// Where things of the files come to lie on the stock.
#[derive(Clone, Copy)]
struct Put {
    low: Point,
    margin: Point,
    /// If it is turned over, how wide a board is with what is beside it on both sides.
    over: Option<f64>,
}

impl Put {
    fn to(&self, p: Point) -> Point {
        let [x, y] = [0, 1].map(|i| p[i] - self.low[i] + self.margin[i]);
        [self.over.map_or(x, |wide| wide - x), y]
    }
}

/// Cuts round the copper. What comes out, and where it is joined.
fn isolate(
    things: &[(bool, Thing)],
    edge: &[[Point; 2]],
    how: &Copper,
    safe: f64,
    said: &mut dyn FnMut(f64),
) -> Option<(Path, Grid, Vec<u8>, Vec<Point>)> {
    let tool = &how.tool;
    let cuts = tool.wide(tool.depth);
    let half = cuts / 2.0;
    let all = how.wide >= 1000.0;
    let wide = how.wide.max(cuts);
    let shown = things.iter().filter(|(dark, _)| *dark);
    let [mut low, mut high] = room(shown.flat_map(|(_, thing)| thing.room()));
    if low[0] > high[0] {
        return None;
    }
    if all {
        let [a, b] = room(edge.iter().flatten().copied());
        (low, high) = (
            [0, 1].map(|i| low[i].min(a[i])),
            [0, 1].map(|i| high[i].max(b[i])),
        );
    }
    let more = if all { cuts } else { wide } + cuts + 0.5;
    let size = [0, 1].map(|i| high[i] - low[i] + 2.0 * more);
    let step = (half / 3.0)
        .min(0.05)
        .max(libm::sqrt(size[0] * size[1] / 6e6))
        .max(0.01);
    let grid = Grid {
        // Not on round numbers, where the edges of things are.
        from: [0, 1].map(|i| low[i] - more - 0.37 * step),
        step,
        nx: (size[0] / step) as usize + 2,
        ny: (size[1] / step) as usize + 2,
    };
    let last = (wide - half).max(half);
    let near = if all { 2.0 * cuts + 0.5 } else { last } + 3.0 * step;
    let mut away = field(&grid, things, near);
    said(0.3);
    let mut levels = vec![half];
    let apart = (how.over * cuts).max(step);
    let most = if all {
        let beyond = distances(&grid, |n| f64::from(away[n]) < near - 1e-3);
        let mut most = 0.0f32;
        for (n, d) in away.iter_mut().enumerate() {
            if beyond[n] > 0.0 {
                *d = near as f32 + beyond[n];
            }
            let p = grid.at(n % grid.nx, n / grid.nx);
            if (0..2).all(|i| p[i] >= low[i] - half && p[i] <= high[i] + half) {
                most = most.max(*d);
            } else {
                // Outside of the board nothing has to go but what is next to copper.
                *d = d.min(near as f32 - step as f32);
            }
        }
        f64::from(most)
    } else {
        last
    };
    while levels[levels.len() - 1] + apart < most - 1e-9 {
        levels.push(levels[levels.len() - 1] + apart);
    }
    if !all && last > levels[levels.len() - 1] + 1e-6 {
        levels.push(last);
    }
    let mut path = Path::new(safe);
    let mut cut = vec![false; grid.len()];
    let z = -tool.depth;
    let count = levels.len() as f64;
    for (n, level) in levels.iter().enumerate() {
        said(0.3 + 0.5 * n as f64 / count);
        let inside = |n: usize| {
            let p = grid.at(n % grid.nx, n / grid.nx);
            !all || (0..2).all(|i| p[i] >= low[i] - cuts && p[i] <= high[i] + cuts)
        };
        let mut todo = rings(&grid, &away, *level, inside);
        todo.retain(|ring| long(&ring.points) > step);
        while !todo.is_empty() {
            let (k, first) = nearest(&todo, path.at());
            let points = simple(&from_there(todo.swap_remove(k), first));
            // Beside where it is, it goes there without coming up, if there is no copper on the way.
            let here = path.at();
            let clear =
                path.at.is_some_and(|at| at[2] == z) && far(here, points[0]) <= 2.0 * cuts && {
                    let count = libm::ceil(2.0 * far(here, points[0]) / step).max(1.0);
                    (0..=count as usize).all(|k| {
                        let t = k as f64 / count;
                        let p = [0, 1].map(|i| here[i] + t * (points[0][i] - here[i]));
                        grid.between(&away, p) >= half - 0.002
                    })
                };
            let mut from = points[0];
            if clear {
                sweep(&grid, here, from, half, |n| cut[n] = true);
                path.go([from[0], from[1], z], Way::Cut);
            } else {
                path.over(from);
                path.go([from[0], from[1], z], Way::Down);
            }
            for p in &points[1..] {
                path.go([p[0], p[1], z], Way::Cut);
                sweep(&grid, from, *p, half, |n| cut[n] = true);
                from = *p;
            }
        }
    }
    path.up();
    // Which pieces of copper there are, and which are still in one piece with another.
    let (copper, _) = patches(&grid, |n| away[n] < 0.0);
    let (left, count) = patches(&grid, |n| !cut[n]);
    let mut of = vec![0u32; count + 1];
    let mut is_joined = vec![false; count + 1];
    for (n, left) in left.iter().enumerate() {
        let (piece, of) = (copper[n], &mut of[*left as usize]);
        if *left != 0 && piece != 0 {
            is_joined[*left as usize] |= *of != 0 && *of != piece;
            *of = piece;
        }
    }
    said(0.9);
    // From each piece outwards, until they meet.
    let mut whose = copper.clone();
    let mut front: Vec<usize> = (0..grid.len())
        .filter(|n| copper[*n] != 0 && is_joined[left[*n] as usize])
        .collect();
    let mut meets: Vec<usize> = Vec::new();
    while !front.is_empty() {
        let mut next = Vec::new();
        for n in front {
            let (i, j) = (n % grid.nx, n / grid.nx);
            let sides = [
                (i > 0).then(|| n - 1),
                (i + 1 < grid.nx).then_some(n + 1),
                (j > 0).then(|| n - grid.nx),
                (j + 1 < grid.ny).then_some(n + grid.nx),
            ];
            for m in sides.into_iter().flatten().filter(|m| left[*m] == left[n]) {
                if whose[m] == 0 {
                    whose[m] = whose[n];
                    next.push(m);
                } else if whose[m] != whose[n] {
                    meets.push(m);
                }
            }
        }
        front = next;
    }
    let mut dots: Vec<u8> = (0..grid.len())
        .map(|n| match (away[n] < 0.0, cut[n]) {
            (true, _) => 1,
            (_, true) => 3,
            _ => 2,
        })
        .collect();
    let mut joined: Vec<Point> = Vec::new();
    for n in meets {
        dots[n] = 5;
        let p = grid.at(n % grid.nx, n / grid.nx);
        if joined.len() < 500 && joined.iter().all(|q| far(*q, p) > 1.0) {
            joined.push(p);
        }
    }
    Some((path, grid, dots, joined))
}

/// Round a hole or a slot, so far from its middle.
fn around(hole: &Hole, by: f64) -> Vec<Point> {
    let (a, b) = (hole.from, hole.to);
    if by < 1e-3 {
        return match hole.is_slot() {
            true => [a, b, a].into(),
            false => [a].into(),
        };
    }
    let start = libm::atan2(b[1] - a[1], b[0] - a[0]);
    let step = 2.0 * libm::acos((1.0 - 0.003 / by).max(0.5));
    let count = libm::ceil(TAU / 2.0 / step).max(6.0) as usize;
    let mut out = Vec::new();
    for (middle, from) in [(b, start - TAU / 4.0), (a, start + TAU / 4.0)] {
        for k in 0..=count {
            let angle = from + TAU / 2.0 * k as f64 / count as f64;
            out.push([
                middle[0] + by * libm::cos(angle),
                middle[1] + by * libm::sin(angle),
            ]);
        }
    }
    out.push(out[0]);
    out
}

/// How steeply a tool may go down: never faster than it may.
fn slope(tool: &Cutter) -> f64 {
    (tool.plunge / tool.feed).clamp(0.01, 0.3)
}

/// Mills a hole that no drill is right for.
fn mill_hole(path: &mut Path, hole: &Hole, tool: &Cutter, bottom: f64) {
    let last = ((hole.wide - tool.width) / 2.0).max(0.0);
    // From the middle outwards, so that no core is left to fly off.
    let apart = 0.45 * tool.width;
    let mut by = Vec::new();
    let count = libm::ceil(last / apart).max(1.0);
    for k in 1..=count as usize {
        by.push(last * k as f64 / count);
    }
    let first = around(hole, by[0]);
    path.over(first[0]);
    let levels = libm::ceil(bottom / tool.depth - 1e-6).max(1.0);
    let mut z = 0.0;
    path.go([first[0][0], first[0][1], z], Way::Down);
    for k in 1..=levels as usize {
        let to = -bottom * k as f64 / levels;
        path.round(&first, [z, to], [slope(tool), tool.depth], &|_| {
            f64::NEG_INFINITY
        });
        for by in &by[1..] {
            for [x, y] in around(hole, *by) {
                path.go([x, y, to], Way::Cut);
            }
        }
        if by.len() > 1 {
            path.go([first[0][0], first[0][1], to], Way::Cut);
        }
        z = to;
    }
    path.up();
}

/// Where a board hangs on what is round it: how far along its edge. Where that is straight, if it
/// is anywhere.
fn hangs(line: &[Point], bridges: &Bridges, half: f64) -> Vec<f64> {
    let mut along = vec![0.0];
    for pair in line.windows(2) {
        along.push(along[along.len() - 1] + far(pair[0], pair[1]));
    }
    let whole = along[along.len() - 1];
    let most = (whole / (4.0 * half)) as usize;
    let count = (libm::round(whole / bridges.apart) as usize)
        .max(2)
        .min(most.max(1));
    let share = whole / count as f64;
    let at = |s: f64| -> Point {
        let s = s.rem_euclid_(whole);
        let k = along.partition_point(|a| *a <= s).clamp(1, line.len() - 1);
        let t = (s - along[k - 1]) / (along[k] - along[k - 1]).max(1e-12);
        [0, 1].map(|i| line[k - 1][i] + t * (line[k][i] - line[k - 1][i]))
    };
    (0..count)
        .map(|n| {
            let middle = (n as f64 + 0.5) * share;
            let score = |s: &f64| {
                let bend = 2.0 * half - far(at(s - half), at(s + half));
                bend + 0.2 * libm::fabs(s - middle) / share * half
            };
            let tries = (-16..=16).map(|k| middle + share / 3.0 * f64::from(k) / 16.0);
            let best = tries.min_by(|a, b| score(a).total_cmp(&score(b)));
            best.unwrap_or(middle)
        })
        .collect()
}

trait Euclid {
    fn rem_euclid_(self, by: Self) -> Self;
}

impl Euclid for f64 {
    /// `f64::rem_euclid` needs the standard library.
    fn rem_euclid_(self, by: Self) -> Self {
        let rest = libm::fmod(self, by);
        if rest < 0.0 { rest + by } else { rest }
    }
}

/// The lines along which the board is cut out: those that go round it last. And whether something
/// is too narrow. Nothing if its edge does not close.
///
/// What is on the other side of a line from outside is the board, and what is on the other side of
/// one from there is cut out of it. So it does not matter in which pieces the edge is drawn, or
/// whether some of it is there twice.
fn outlines(edge: &[[Point; 2]], half: f64) -> Option<(Vec<Ring>, bool)> {
    let [low, high] = room(edge.iter().flatten().copied());
    let more = 2.0 * half + 0.5;
    let size = [0, 1].map(|i| high[i] - low[i] + 2.0 * more);
    let step = (half / 6.0)
        .min(0.08)
        .max(libm::sqrt(size[0] * size[1] / 4e6))
        .max(0.01);
    let grid = Grid {
        from: [0, 1].map(|i| low[i] - more - 0.37 * step),
        step,
        nx: (size[0] / step) as usize + 2,
        ny: (size[1] / step) as usize + 2,
    };
    let lines = edge.iter().map(|line| (true, Thing::Stroke(*line, 0.0)));
    let lines: Vec<(bool, Thing)> = lines.collect();
    let away = field(&grid, &lines, half + 3.0 * step);
    let is_line = |n: usize| f64::from(away[n]) < 0.75 * step;
    // From outside, over how many lines it is to each place.
    let mut deep = vec![u8::MAX; grid.len()];
    let mut front = vec![0];
    deep[0] = 0;
    let mut beyond = Vec::new();
    while !front.is_empty() {
        while let Some(n) = front.pop() {
            let (i, j) = (n % grid.nx, n / grid.nx);
            let sides = [
                (i > 0).then(|| n - 1),
                (i + 1 < grid.nx).then_some(n + 1),
                (j > 0).then(|| n - grid.nx),
                (j + 1 < grid.ny).then_some(n + grid.nx),
            ];
            for m in sides.into_iter().flatten() {
                if deep[m] != u8::MAX {
                    continue;
                }
                if is_line(n) && !is_line(m) {
                    // It goes on there once all of this is done.
                    beyond.push((m, deep[n] + 1));
                } else {
                    deep[m] = deep[n];
                    front.push(m);
                }
            }
        }
        for (m, by) in core::mem::take(&mut beyond) {
            if deep[m] == u8::MAX {
                deep[m] = by;
                front.push(m);
            }
        }
    }
    let is_out = |n: usize| deep[n].is_multiple_of(2) && !is_line(n);
    if !(0..grid.len()).any(|n| deep[n] == 1 && !is_line(n)) {
        return None;
    }
    let mut all = rings(&grid, &away, half, is_out);
    all.retain(|ring| ring.closed && long(&ring.points) > step);
    // Each piece that is not the board has to have such a line in it.
    let (of, count) = patches(&grid, is_out);
    let mut has = vec![false; count + 1];
    for (n, d) in away.iter().enumerate() {
        has[of[n] as usize] |= f64::from(*d) >= half;
    }
    let narrow = has[1..].contains(&false);
    all.sort_by_key(|ring| (deep[grid.near(ring.points[0])] == 0, ring.points.len()));
    Some((all, narrow))
}

fn cut_out(path: &mut Path, ring: &Ring, tool: &Cutter, how: &How) {
    let line = simple(&from_there(ring.clone(), 0));
    let bottom = how.thick + how.under;
    let half = how.bridges.map_or(0.0, |b| b.wide / 2.0 + tool.width / 2.0);
    let top = how
        .bridges
        .map_or(0.0, |b| -(how.thick - b.high.min(how.thick)));
    let whole = long(&line);
    let at = match &how.bridges {
        // Something so small falls out whole, or is only dust.
        Some(bridges) if whole > 8.0 * tool.width => hangs(&line, bridges, half),
        _ => Vec::new(),
    };
    let raised = |along: f64| -> f64 {
        let near = |s: &f64| {
            let off = libm::fabs(along - s).rem_euclid_(whole);
            off.min(whole - off)
        };
        let near = at.iter().map(near).fold(f64::INFINITY, f64::min);
        top - (near - half).max(0.0)
    };
    // With places in between where bridges are, so that it can go up and down there.
    let mut dense = vec![line[0]];
    let mut along = 0.0;
    for pair in line.windows(2) {
        let part = far(pair[0], pair[1]);
        let count = match at.is_empty() {
            true => 1,
            false => libm::ceil(part / 0.25).max(1.0) as usize,
        };
        for k in 1..=count {
            let t = k as f64 / count as f64;
            let near = raised(along + t * part) > -bottom - 0.5;
            if k == count || near {
                dense.push([0, 1].map(|i| pair[0][i] + t * (pair[1][i] - pair[0][i])));
            }
        }
        along += part;
    }
    path.over(dense[0]);
    path.go([dense[0][0], dense[0][1], 0.0], Way::Down);
    let levels = libm::ceil(bottom / tool.depth - 1e-6).max(1.0);
    let mut z = 0.0;
    for k in 1..=levels as usize {
        let to = -bottom * k as f64 / levels;
        path.round(&dense, [z, to], [slope(tool), tool.depth], &raised);
        z = to;
    }
    path.up();
}

/// Works out how a mill makes a board. What cannot be done at all is said in a sentence.
///
/// Zero is at the front left corner of the stock, on top. A board with copper on both sides has its
/// front worked on first and is drilled from there; then it is turned over like a page, on two
/// pins, and its back is cut, and then it is cut out.
pub fn mill(
    board: &Board,
    copper: Option<&Copper>,
    drills: &[Drill],
    cutter: Option<&Cutter>,
    how: &How,
    said: &mut dyn FnMut(f64),
) -> Result<Made, String> {
    let sides: Vec<usize> = match copper {
        Some(_) => (0..2)
            .filter(|side| board.copper[*side].is_some())
            .collect(),
        None => Vec::new(),
    };
    let both = sides.len() == 2;
    // Seen from the side that is worked on last, or only.
    let mut size = room(board.edge.iter().flatten().copied());
    if size[0][0] > size[1][0] {
        let things = board.copper.iter().flatten().flatten();
        let things = things
            .filter(|(dark, _)| *dark)
            .flat_map(|(_, thing)| thing.room());
        let holes = board
            .holes
            .iter()
            .flat_map(|hole| Thing::Stroke([hole.from, hole.to], hole.wide / 2.0).room());
        size = room(things.chain(holes));
    }
    let [low, high] = size;
    if low[0] > high[0] {
        return Err("There is nothing in these files that a mill could cut.".into());
    }
    let one = [0, 1].map(|i| high[i] - low[i]);
    let round = cutter
        .map_or(0.0, |c| c.width)
        .max(copper.map_or(0.0, |c| c.wide.clamp(c.tool.wide(c.tool.depth), 3.0)));
    let edge = round + 1.0;
    let pins = how.pins.filter(|_| both);
    if both && pins.is_none() {
        return Err("A board with copper on both sides takes pins to be turned over on, or a camera on the mill.".into());
    }
    let beside = pins.map_or(0.0, |pins| pins.width + 4.0);
    let margin = [edge, edge + beside];
    let gap = round + 2.0;
    let copies = how.copies.map(|n| n.max(1));
    let stock =
        [0, 1].map(|i| 2.0 * margin[i] + copies[i] as f64 * one[i] + (copies[i] - 1) as f64 * gap);
    let shifts: Vec<Point> = (0..copies[0] * copies[1])
        .map(|k| {
            let (i, j) = (k % copies[0], k / copies[0]);
            [i as f64 * (one[0] + gap), j as f64 * (one[1] + gap)]
        })
        .collect();
    let mut made = Made {
        stock,
        board: one,
        ..Made::default()
    };
    // Every copy of what one tool does, one after the other.
    let times = |path: Path| -> Vec<Move> {
        let safe = path.safe;
        let mut out = Vec::with_capacity(path.moves.len() * shifts.len());
        for [dx, dy] in &shifts {
            for m in &path.moves {
                let [x, y, z] = m.to;
                out.push(Move {
                    to: [x + dx, y + dy, z.min(safe)],
                    way: m.way,
                });
            }
        }
        out
    };
    let faces: Vec<usize> = if sides.is_empty() { vec![0] } else { sides };
    let count = faces.len();
    let bottom = how.thick + how.under;
    let mut left: Vec<(i64, usize)> = Vec::new();
    for (n, side) in faces.iter().copied().enumerate() {
        let is_first = n == 0;
        let is_last = n + 1 == count;
        let mut turned = !is_first;
        let put = Put {
            low,
            margin,
            over: (side == 1).then_some(one[0] + 2.0 * margin[0]),
        };
        let to = |p: Point| put.to(p);
        let lines = board.edge.iter().map(|line| line.map(to));
        let lines: Vec<[Point; 2]> = lines.collect();
        let holes = board.holes.iter().map(|hole| Hole {
            from: to(hole.from),
            to: to(hole.to),
            ..*hole
        });
        let holes: Vec<Hole> = holes.collect();
        let mut push = |made: &mut Made, name: String, turns, feed, moves: Vec<Move>, deep| {
            let [most, _]: [f64; 2] = deep;
            match made.work.last_mut() {
                _ if moves.is_empty() => {}
                // The same tool goes on.
                Some(last) if !turned && last.name == name => {
                    last.moves.extend(moves);
                    last.deep[0] = last.deep[0].max(most);
                }
                _ => made.work.push(Work {
                    name,
                    turned: core::mem::take(&mut turned),
                    turns,
                    feed,
                    moves,
                    deep,
                }),
            }
        };
        let mut face = None;
        if let (Some(copper), Some(things)) = (copper, &board.copper[side]) {
            let things = things
                .iter()
                .map(|(dark, thing)| (*dark, thing.moved(&to, 1.0)));
            let things: Vec<(bool, Thing)> = things.collect();
            let share = |part: f64| (n as f64 + 0.9 * part) / count as f64;
            let some = isolate(&things, &lines, copper, how.safe, &mut |part| {
                said(share(part))
            });
            if let Some((path, grid, dots, joined)) = some {
                let tool = &copper.tool;
                let feed = [tool.feed, tool.plunge];
                push(
                    &mut made,
                    called(tool),
                    tool.turns,
                    feed,
                    times(path),
                    [tool.depth, tool.reach],
                );
                made.joined.extend(joined.into_iter().map(|p| (side, p)));
                face = Some(Face { side, grid, dots });
            }
        }
        let mut gone: Vec<([Point; 2], f64)> = holes
            .iter()
            .map(|hole| ([hole.from, hole.to], hole.wide / 2.0))
            .collect();
        if is_first {
            let mut milled = Vec::new();
            let mut with: Vec<Vec<Point>> = vec![Vec::new(); drills.len()];
            for hole in &holes {
                let off = |d: &Drill| libm::fabs(d.width - hole.wide);
                let fits = drills
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| off(d) <= how.near + 1e-9);
                let best = fits.min_by(|a, b| off(a.1).total_cmp(&off(b.1)));
                match (best, cutter) {
                    (Some((k, _)), _) if !hole.is_slot() => with[k].push(hole.from),
                    (_, Some(cutter)) if cutter.width <= hole.wide + 0.02 => milled.push(*hole),
                    _ => {
                        let wide = libm::round(hole.wide * 1000.0) as i64;
                        match left.iter_mut().find(|(w, _)| *w == wide) {
                            Some((_, count)) => *count += 1,
                            None => left.push((wide, 1)),
                        }
                    }
                }
            }
            let mut order: Vec<usize> = (0..drills.len()).collect();
            order.sort_by(|a, b| drills[*a].width.total_cmp(&drills[*b].width));
            // The pins are not there once for each copy, but once.
            let pin = pins.map(|pins| (pins, pins.places(stock)));
            let peck = |path: &mut Path, at: Point, drill: &Drill, deep: f64| {
                path.over(at);
                let mut z: f64 = 0.0;
                while z < deep - 1e-9 {
                    if z > 0.0 {
                        path.go([at[0], at[1], 0.5], Way::Fast);
                        path.go([at[0], at[1], 0.2 - z], Way::Fast);
                    }
                    z = (z + drill.depth).min(deep);
                    path.go([at[0], at[1], -z], Way::Down);
                }
                path.up();
            };
            let mut pinned = false;
            for k in order {
                let drill = &drills[k];
                // Its tip is a cone, which has to be through as well.
                let deep = bottom + 0.3 * drill.width;
                let mut path = Path::new(how.safe);
                let mut todo = core::mem::take(&mut with[k]);
                while !todo.is_empty() {
                    let at = path.at();
                    let by = |p: &Point| far(*p, at);
                    let next =
                        (0..todo.len()).min_by(|a, b| by(&todo[*a]).total_cmp(&by(&todo[*b])));
                    let next = todo.swap_remove(next.unwrap_or(0));
                    peck(&mut path, next, drill, deep);
                }
                let mut moves = times(path);
                let mut most = if moves.is_empty() { 0.0 } else { deep };
                if let Some((pins, places)) = &pin
                    && !pinned
                    && libm::fabs(pins.width - drill.width) < 0.01
                {
                    pinned = true;
                    most = if pins.seen {
                        deep
                    } else {
                        how.thick + pins.deep
                    };
                    let mut path = Path::new(how.safe);
                    places
                        .iter()
                        .for_each(|at| peck(&mut path, *at, drill, most));
                    moves.extend(path.moves);
                }
                let name = format!("drill, {} mm", number(drill.width));
                let feed = [drill.plunge; 2];
                push(
                    &mut made,
                    name,
                    drill.turns,
                    feed,
                    moves,
                    [most, drill.reach],
                );
            }
            if let Some((pins, _)) = pin
                && !pinned
            {
                return Err(format!(
                    "{} take a drill of {} mm.",
                    if pins.seen {
                        "The holes that the camera looks for"
                    } else {
                        "The pins"
                    },
                    number(pins.width)
                ));
            }
            if let (Some(tool), false) = (cutter, milled.is_empty()) {
                let mut path = Path::new(how.safe);
                while !milled.is_empty() {
                    let at = path.at();
                    let by = |hole: &Hole| far(hole.from, at);
                    let next = (0..milled.len())
                        .min_by(|a, b| by(&milled[*a]).total_cmp(&by(&milled[*b])));
                    let hole = milled.swap_remove(next.unwrap_or(0));
                    mill_hole(&mut path, &hole, tool, bottom);
                }
                let feed = [tool.feed, tool.plunge];
                push(
                    &mut made,
                    called(tool),
                    tool.turns,
                    feed,
                    times(path),
                    [bottom, tool.reach],
                );
            }
        }
        if let (true, Some(tool), false) = (is_last, cutter, lines.is_empty()) {
            let (all, narrow) = outlines(&lines, tool.width / 2.0).ok_or(
                "The lines of the board's edge do not close, so there is no telling what is inside.",
            )?;
            made.narrow = narrow;
            let mut path = Path::new(how.safe);
            for ring in &all {
                cut_out(&mut path, ring, tool, how);
                let points = from_there(ring.clone(), 0);
                gone.extend(points.windows(2).map(|p| ([p[0], p[1]], tool.width / 2.0)));
            }
            let feed = [tool.feed, tool.plunge];
            push(
                &mut made,
                called(tool),
                tool.turns,
                feed,
                times(path),
                [bottom, tool.reach],
            );
        }
        if let Some(mut face) = face {
            for ([a, b], half) in gone {
                sweep(&face.grid, a, b, half, |n| {
                    if face.dots[n] != 5 {
                        face.dots[n] = 4;
                    }
                });
            }
            made.pictures[face.side] = Some(picture(&face));
        }
    }
    left.sort_unstable();
    made.left = left.iter().map(|(w, n)| (*w as f64 / 1000.0, *n)).collect();
    said(1.0);
    if made.work.is_empty() {
        return Err("There is nothing here that these tools could do.".into());
    }
    Ok(made)
}

/// As wide a picture as anybody looks at.
const PICTURE: usize = 1000;

fn picture(face: &Face) -> Picture {
    let Grid { nx, ny, step, .. } = face.grid;
    let by = nx.max(ny).div_ceil(PICTURE);
    let size = [nx / by, ny / by];
    // What counts more is seen, however small.
    let rank = |dot: u8| [0, 2, 1, 3, 4, 5][usize::from(dot)];
    let dots = (0..size[0] * size[1]).map(|k| {
        let (i, j) = (k % size[0] * by, k / size[0] * by);
        let all = (0..by * by).map(|m| face.dots[(j + m / by) * nx + i + m % by]);
        // Of copper and what is cut what there is in the middle, or thin cuts would look wide.
        let middle = face.dots[(j + by / 2) * nx + i + by / 2];
        let most = all.max_by_key(|dot| rank(*dot)).unwrap_or(0);
        if most == 5 { 5 } else { middle }
    });
    Picture {
        step: step * by as f64,
        size,
        dots: dots.collect(),
    }
}
