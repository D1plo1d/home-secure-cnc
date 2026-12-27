// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Burn, Does, Drawing, Line, Made, Placed, Settings, Shape, gcode, nest};
use alloc::string::String;
use alloc::vec::Vec;

/// What [`Engine::call`] is asked. The names are those of the slicer for printers, as far as
/// it has the same: `web/cutter/engine.js` puts what each takes into numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ops {
    /// `printer`: the number behind an `S` that is full power.
    Printer = 1,
    /// `add`: a drawing. Its number comes back.
    Add = 2,
    /// `remove`: one of them.
    Remove = 3,
    /// `changes`: power, speed and how often for cuts and for marks, power, speed and how far
    /// apart for areas, and how wide a cut is.
    Changes = 4,
    /// `slice`: which drawings, and where. How long it takes and where the beam is come back.
    Slice = 5,
    /// `nest`: room and gap, and the sizes of pieces. Where each lies comes back.
    Nest = 6,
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
}

/// Everything behind calls like those of the slicer for printers.
#[derive(Debug, Default)]
pub struct Engine {
    drawings: Vec<(u32, Drawing)>,
    next: u32,
    settings: Settings,
    /// Where each lies: which drawing, how it is turned, and where to.
    placed: Vec<(u32, [f64; 4], [f64; 2])>,
}

impl Engine {
    /// One with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    fn drawing(&self, id: u32) -> Option<&Drawing> {
        let known = self.drawings.iter().find(|(known, _)| *known == id);
        known.map(|(_, drawing)| drawing)
    }

    /// Does what is asked. `None` if that makes no sense.
    pub fn call(&mut self, op: u32, input: &[f64]) -> Option<Vec<f64>> {
        let mut of = Numbers(input.iter());
        let is = |ops: Ops| ops as u32 == op;
        if is(Ops::Printer) {
            self.settings.full = of.next()?;
        } else if is(Ops::Add) {
            let drawing = read(&mut of)?;
            self.next += 1;
            self.drawings.push((self.next, drawing));
            return Some([f64::from(self.next)].into());
        } else if is(Ops::Remove) {
            let id = of.next()? as u32;
            self.drawing(id)?;
            self.drawings.retain(|(known, _)| *known != id);
        } else if is(Ops::Changes) {
            let mut burn = || {
                let [power, speed, count] = of.some()?;
                let sound = (0.0..=100.0).contains(&power) && speed > 0.0 && count > 0.0;
                sound.then_some(Burn {
                    power,
                    speed,
                    count,
                })
            };
            let (cut, mark, area) = (burn()?, burn()?, burn()?);
            self.settings = Settings {
                cut,
                mark,
                area,
                kerf: of.next().filter(|kerf| (0.0..=2.0).contains(kerf))?,
                ..self.settings
            };
        } else if is(Ops::Slice) {
            let count = of.count()?;
            let mut placed = Vec::new();
            for _ in 0..count {
                let id = of.next()? as u32;
                self.drawing(id)?;
                placed.push((id, of.some()?, of.some()?));
            }
            self.placed = placed;
            let Made { seconds, room, .. } = self.gcode("", "");
            let [low, high] = room;
            return Some([seconds, low[0], low[1], high[0], high[1]].into());
        } else if is(Ops::Nest) {
            let ([w, d, gap], count) = (of.some()?, of.count()?);
            let mut pieces = Vec::new();
            for _ in 0..count {
                pieces.push(of.some()?);
            }
            let mut out = Vec::new();
            for put in nest(&pieces, [w, d], gap) {
                out.extend_from_slice(&match put {
                    None => [-1.0, 0.0, 0.0, 0.0],
                    Some(put) => {
                        let turned = f64::from(u8::from(put.turned));
                        [put.sheet as f64, put.at[0], put.at[1], turned]
                    }
                });
            }
            return Some(out);
        } else {
            return None;
        }
        Some(Vec::new())
    }

    /// `gcode`: what was sliced last. `sheet`: what it is cut from, for whoever lays that in.
    pub fn gcode(&self, name: &str, sheet: &str) -> Made {
        let placed = self.placed.iter().filter_map(|(id, turn, at)| {
            Some(Placed {
                drawing: self.drawing(*id)?,
                turn: *turn,
                at: *at,
            })
        });
        gcode(name, sheet, &placed.collect::<Vec<_>>(), &self.settings)
    }

    /// The same as text alone; the first line of `about` is the name, and the second the sheet.
    pub fn text(&self, about: &str) -> String {
        let (name, sheet) = about.split_once('\n').unwrap_or((about, ""));
        self.gcode(name, sheet).text
    }
}

/// How many shapes ‖ for each: what is done with it, whether it goes by odd and even, how many
/// lines ‖ for each: whether it is closed, how many points ‖ X and Y of each.
fn read(of: &mut Numbers<'_>) -> Option<Drawing> {
    let mut shapes = Vec::new();
    for _ in 0..of.count()? {
        let does = match of.next()? as i32 {
            0 => Does::Cut,
            1 => Does::Mark,
            2 => Does::Area,
            _ => return None,
        };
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
        shapes.push((does, Shape { lines, evenodd }));
    }
    Some(Drawing { shapes })
}
