// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Point;
use alloc::vec::Vec;

/// Where one piece lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Put {
    /// On which sheet, counted from 0.
    pub sheet: usize,
    /// Which of the pieces it is.
    pub piece: usize,
    /// Its front left corner.
    pub at: Point,
    /// Whether it is turned by a quarter, so that its depth goes along X.
    pub turned: bool,
}

/// How high the pieces on a sheet reach: from X on, so far, up to Y.
struct Step {
    x: f64,
    wide: f64,
    y: f64,
}

struct Sheet {
    steps: Vec<Step>,
}

impl Sheet {
    /// The lowest place for something of this size, and there the one furthest to the left.
    fn place(&self, size: Point, room: Point) -> Option<Point> {
        let mut best: Option<Point> = None;
        for (k, step) in self.steps.iter().enumerate() {
            if step.x + size[0] > room[0] + 1e-6 {
                break;
            }
            let (mut y, mut covered) = (0.0f64, 0.0);
            for step in &self.steps[k..] {
                y = y.max(step.y);
                covered += step.wide;
                if covered >= size[0] - 1e-6 {
                    break;
                }
            }
            let fits = y + size[1] <= room[1] + 1e-6;
            if fits && best.is_none_or(|b| y < b[1] - 1e-6) {
                best = Some([step.x, y]);
            }
        }
        best
    }

    fn put(&mut self, at: Point, size: Point) {
        let (from, to) = (at[0], at[0] + size[0]);
        let mut steps = Vec::with_capacity(self.steps.len() + 2);
        let mut is_in = false;
        for step in self.steps.drain(..) {
            let end = step.x + step.wide;
            if step.x < from - 1e-9 {
                steps.push(Step {
                    wide: step.wide.min(from - step.x),
                    ..step
                });
            }
            if !is_in && end > from + 1e-9 {
                is_in = true;
                steps.push(Step {
                    x: from,
                    wide: size[0],
                    y: at[1] + size[1],
                });
            }
            if end > to + 1e-9 {
                let x = step.x.max(to);
                steps.push(Step {
                    x,
                    wide: end - x,
                    y: step.y,
                });
            }
        }
        self.steps = steps;
    }
}

/// Lays pieces out on sheets, `gap` apart and from the sheet's edge, as low as they go, the
/// largest first. Pieces may be turned by a quarter. `None` for any that does not fit at all.
///
/// What each takes up is a rectangle, whatever its shape.
pub fn nest(pieces: &[Point], room: Point, gap: f64) -> Vec<Option<Put>> {
    // Each has its gap behind it, and the sheet's edge the first.
    let room = room.map(|v| v - gap);
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    let long = |k: &usize| pieces[*k][0].max(pieces[*k][1]);
    order.sort_unstable_by(|a, b| long(b).total_cmp(&long(a)).then(a.cmp(b)));
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut out = alloc::vec![None; pieces.len()];
    for piece in order {
        let [w, d] = pieces[piece].map(|v| v + gap);
        let ways = [([w, d], false), ([d, w], true)];
        let best = |sheet: &Sheet| {
            let places = ways
                .iter()
                .filter_map(|(size, turned)| Some((sheet.place(*size, room)?, *size, *turned)));
            // The lower its far edge, the more room there is behind it.
            places.min_by(|(a, s, _), (b, t, _)| (a[1] + s[1]).total_cmp(&(b[1] + t[1])))
        };
        let there = sheets.iter().enumerate();
        let mut found = there.clone().find_map(|(k, sheet)| Some((k, best(sheet)?)));
        if found.is_none() {
            let steps = [Step {
                x: 0.0,
                wide: room[0],
                y: 0.0,
            }];
            let fresh = Sheet {
                steps: steps.into(),
            };
            found = best(&fresh).map(|place| (sheets.len(), place));
            if found.is_some() {
                sheets.push(fresh);
            }
        }
        if let Some((sheet, (at, size, turned))) = found {
            sheets[sheet].put(at, size);
            out[piece] = Some(Put {
                sheet,
                piece,
                at: at.map(|v| v + gap),
                turned,
            });
        }
    }
    out
}
