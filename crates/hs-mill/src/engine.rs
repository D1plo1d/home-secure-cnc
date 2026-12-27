// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    Area, Bridges, Job, Kind, Made, Mark, Place, Plan, Point, Solid, Stock, Tool, gcode, plan,
};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cut::{Line, Shape};

/// What [`Engine::call`] is asked. The names are those of the other slicers, as far as they have
/// the same: `web/mill/worker.js` puts what each takes into numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ops {
    /// `printer`: the stock, and how it is cut from.
    Stock = 1,
    /// `add`: a model. Its number comes back.
    Add = 2,
    /// `remove`: one of them, or of the drawings.
    Remove = 3,
    /// `changes`: the tools.
    Tools = 4,
    /// `slice`: what is made of it, and where. What there is to say of it comes back.
    Slice = 5,
    /// `nest`: room and gap, and the sizes of pieces. Where each lies comes back.
    Nest = 6,
    /// `draw`: adds a drawing. Its number comes back.
    Draw = 8,
    /// `look`: what comes out, seen from above.
    Look = 9,
}

/// What somebody wants to have made.
#[derive(Clone, Debug)]
enum Thing {
    Model(Vec<[Place; 3]>),
    Drawing(Drawing),
}

/// A drawing: what is cut out, what is taken away and how deep, and lines.
#[derive(Clone, Debug, Default)]
struct Drawing {
    edge: Shape,
    areas: Vec<(Shape, f64)>,
    lines: Vec<(Line, f64)>,
}

/// Numbers, one after the other.
struct Numbers<'a>(core::slice::Iter<'a, f64>);

impl Numbers<'_> {
    fn next(&mut self) -> Option<f64> {
        self.0.next().copied().filter(|v| v.is_finite())
    }

    /// How many of something follow. No more than there are numbers left.
    fn count(&mut self) -> Option<usize> {
        let n = self.next()?;
        (n >= 0.0 && n <= self.0.len() as f64).then_some(n as usize)
    }

    fn some<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.next()?;
        }
        Some(out)
    }

    /// One in a range.
    fn within(&mut self, low: f64, high: f64) -> Option<f64> {
        self.next().filter(|v| (low..=high).contains(v))
    }
}

/// Everything behind calls like those of the other slicers.
#[derive(Debug, Default)]
pub struct Engine {
    things: Vec<(u32, Thing)>,
    next: u32,
    stock: Option<Stock>,
    tools: Vec<Tool>,
    plan: Option<Plan>,
}

/// As wide a picture as anybody looks at.
const PICTURE: usize = 700;

impl Engine {
    /// One with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Does what is asked. `None` if that makes no sense. `said` hears how far it is.
    pub fn call(&mut self, op: u32, input: &[f64], said: &mut dyn FnMut(f64)) -> Option<Vec<f64>> {
        let mut of = Numbers(input.iter());
        let is = |ops: Ops| ops as u32 == op;
        if is(Ops::Stock) {
            let size = [
                of.within(0.1, 10_000.0)?,
                of.within(0.1, 10_000.0)?,
                of.within(0.1, 1000.0)?,
            ];
            let under = of.within(0.0, 5.0)?;
            let safe = of.within(0.5, 200.0)?;
            let spare = of.within(0.0, 2.0)?;
            let (high, wide, apart) = (
                of.within(0.0, 100.0)?,
                of.within(0.0, 100.0)?,
                of.within(0.0, 10_000.0)?,
            );
            let bridges =
                (high > 0.0 && wide > 0.0 && apart > 0.0).then_some(Bridges { high, wide, apart });
            self.stock = Some(Stock {
                size,
                under,
                safe,
                spare,
                bridges,
            });
            self.plan = None;
        } else if is(Ops::Add) {
            let count = of.count()?;
            let mut triangles = Vec::with_capacity(count);
            for _ in 0..count {
                let [a, b, c, d, e, f, g, h, i] = of.some()?;
                triangles.push([[a, b, c], [d, e, f], [g, h, i]]);
            }
            return Some([self.add(Thing::Model(triangles))].into());
        } else if is(Ops::Draw) {
            let drawing = read(&mut of)?;
            return Some([self.add(Thing::Drawing(drawing))].into());
        } else if is(Ops::Remove) {
            let id = of.next()? as u32;
            self.things.iter().find(|(known, _)| *known == id)?;
            self.things.retain(|(known, _)| *known != id);
        } else if is(Ops::Tools) {
            let count = of.count()?;
            let mut tools = Vec::new();
            for _ in 0..count {
                let kind = match of.next()? as i32 {
                    0 => Kind::Flat,
                    1 => Kind::Ball,
                    2 => Kind::Vee,
                    _ => return None,
                };
                let width = of.within(0.05, 200.0)?;
                tools.push(Tool {
                    kind,
                    width,
                    depth: of.within(0.01, 200.0)?,
                    over: of.within(0.02 * width, 0.7 * width)?,
                    fine: of.within(0.01, width)?,
                    feed: of.within(1.0, 100_000.0)?,
                    plunge: of.within(1.0, 100_000.0)?,
                    turns: of.within(1.0, 100_000.0)?,
                    reach: of.within(0.1, 1000.0)?,
                    angle: of.within(5.0, 175.0)?,
                });
            }
            self.tools = tools;
            self.plan = None;
        } else if is(Ops::Slice) {
            return self.slice(&mut of, said);
        } else if is(Ops::Nest) {
            let ([w, d, gap], count) = (of.some()?, of.count()?);
            let mut pieces = Vec::new();
            for _ in 0..count {
                pieces.push(of.some()?);
            }
            let mut out = Vec::new();
            for put in hs_cut::nest(&pieces, [w, d], gap) {
                out.extend_from_slice(&match put {
                    None => [-1.0, 0.0, 0.0, 0.0],
                    Some(put) => {
                        let turned = f64::from(u8::from(put.turned));
                        [put.sheet as f64, put.at[0], put.at[1], turned]
                    }
                });
            }
            return Some(out);
        } else if is(Ops::Look) {
            return self.look();
        } else {
            return None;
        }
        Some(Vec::new())
    }

    fn add(&mut self, thing: Thing) -> f64 {
        self.next += 1;
        self.things.push((self.next, thing));
        self.next.into()
    }

    /// Puts everything where it belongs, and works out where the tools go.
    fn slice(&mut self, of: &mut Numbers<'_>, said: &mut dyn FnMut(f64)) -> Option<Vec<f64>> {
        self.plan = None;
        let stock = self.stock?;
        let mut solid = Solid::default();
        for _ in 0..of.count()? {
            let id = of.next()? as u32;
            let (turn, at) = (of.some::<9>()?, of.some::<3>()?);
            let (_, thing) = self.things.iter().find(|(known, _)| *known == id)?;
            match thing {
                Thing::Model(triangles) => {
                    let to = |p: &Place| {
                        [0, 1, 2].map(|i| {
                            let along = (0..3).map(|k| turn[3 * i + k] * p[k]);
                            along.sum::<f64>() + at[i]
                        })
                    };
                    let all = triangles.iter().map(|t| [to(&t[0]), to(&t[1]), to(&t[2])]);
                    solid.triangles.extend(all);
                }
                Thing::Drawing(drawing) => {
                    let to = |[x, y]: &Point| {
                        let of = |i: usize| turn[3 * i] * x + turn[3 * i + 1] * y + at[i];
                        [of(0), of(1)]
                    };
                    let line = |line: &Line| Line {
                        points: line.points.iter().map(to).collect(),
                        closed: line.closed,
                    };
                    let shape = |shape: &Shape| Shape {
                        lines: shape.lines.iter().map(line).collect(),
                        evenodd: shape.evenodd,
                    };
                    let thick = stock.size[2];
                    // How deep it is said, and a bit further if that is through.
                    let floor = |deep: f64| match deep >= thick - 1e-6 {
                        true => -stock.under,
                        false => thick - deep,
                    };
                    let areas = drawing.areas.iter().map(|(area, deep)| Area {
                        shape: shape(area),
                        floor: (thick - deep).max(0.0),
                    });
                    if !drawing.edge.lines.is_empty() {
                        solid.add_sheet(shape(&drawing.edge), areas.collect(), thick);
                    }
                    let lines = drawing.lines.iter().map(|(of, deep)| Mark {
                        line: line(of),
                        floor: floor(*deep),
                    });
                    solid.marks.extend(lines);
                }
            }
        }
        let job = Job {
            solid: &solid,
            stock,
            tools: &self.tools,
        };
        let made = plan(job, said)?;
        let Made { seconds, .. } = gcode("", "", &made, &self.tools, &stock);
        let room = solid.room()?;
        let mut out: Vec<f64> = [seconds, made.missed, made.hidden].into();
        out.extend(room.iter().flatten());
        out.extend(&made.deep);
        self.plan = Some(made);
        Some(out)
    }

    /// `gcode`: what was sliced last. `about`: the name, and on a second line what the stock is.
    pub fn text(&self, about: &str) -> Option<String> {
        let (name, sheet) = about.split_once('\n').unwrap_or((about, ""));
        let (plan, stock) = (self.plan.as_ref()?, self.stock.as_ref()?);
        Some(gcode(name, sheet, plan, &self.tools, stock).text)
    }

    /// Where the picture begins and how large its dots are ‖ how many along X and along Y ‖ for
    /// each how high the stock is, and how high it should be.
    fn look(&self) -> Option<Vec<f64>> {
        let Plan {
            grid, left, goal, ..
        } = self.plan.as_ref()?;
        let by = grid.nx.max(grid.ny).div_ceil(PICTURE);
        let (nx, ny) = (grid.nx / by, grid.ny / by);
        let step = grid.step * by as f64;
        let mut out: Vec<f64> = [grid.from[0], grid.from[1], step, nx as f64, ny as f64].into();
        for j in 0..ny {
            for i in 0..nx {
                let n = j * by * grid.nx + i * by;
                out.extend([f64::from(left[n]), f64::from(goal[n]).max(-1.0)]);
            }
        }
        Some(out)
    }
}

/// How many shapes ‖ for each: whether it is cut out (0), taken away (1) or a line (2), how deep,
/// whether it goes by odd and even, how many lines ‖ for each: whether it is closed, how many
/// points ‖ X and Y of each.
fn read(of: &mut Numbers<'_>) -> Option<Drawing> {
    let mut out = Drawing::default();
    out.edge.evenodd = true;
    for _ in 0..of.count()? {
        let (does, deep) = (of.next()? as i32, of.within(0.0, 1000.0)?);
        let evenodd = of.next()? != 0.0;
        let mut lines = Vec::new();
        for _ in 0..of.count()? {
            let closed = of.next()? != 0.0;
            let mut points = Vec::new();
            for _ in 0..of.count()? {
                points.push(of.some()?);
            }
            if points.len() > 1 {
                lines.push(Line { points, closed });
            }
        }
        match does {
            // What is cut out may be drawn as several: what is inside of what decides.
            0 => out.edge.lines.extend(lines),
            1 => out.areas.push((Shape { lines, evenodd }, deep)),
            2 => out.lines.extend(lines.into_iter().map(|line| (line, deep))),
            _ => return None,
        }
    }
    Some(out)
}
