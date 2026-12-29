// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::gerber::{Layer, Side, What};
use crate::write::mill as written;
use crate::{
    Base, Board, Bridges, Copper, Cutter, Drill, Hole, How, Jig, Made, Part, Pins, Sort, Tape, Why,
    drill, field, mill, put,
};
use alloc::string::String;
use alloc::vec::Vec;
use hs_mill::{Grid, Kind};

/// What the engine is asked, by its number. `web/board/worker.js` puts what each takes into bytes:
/// numbers are eight of them, the lowest first.
///
/// - 1, `read`: a file. Its number ‖ 0 for Gerber, 1 for a drill file ‖ what it says it is ‖ the
///   lowest and the highest X and Y ‖ how many things it draws ‖ for each hole: from, to, how wide.
/// - 2, `remove`: the number of one.
/// - 3, `mill`: what is made of them, and how. What there is to say of it.
/// - 4, `gcode`: the name, and on a second line what the stock is. The G-code of that.
/// - 5, `look`: a side. How it looks.
/// - 6, `put`: names, and what goes where. What there is to say of it, and the G-code.
/// - 7, `seen`: the number of a file, and how many dots wide at most. How it looks: where that
///   begins, how large a dot is, how many there are along X and Y, and 1 for each that is drawn.
#[derive(Debug, Default)]
pub struct Engine {
    files: Vec<(u32, File)>,
    next: u32,
    made: Option<(Made, How, Option<[usize; 2]>)>,
}

#[derive(Debug)]
struct File {
    layer: Layer,
    holes: Vec<Hole>,
}

/// Numbers, one after the other.
struct Numbers<'a>(core::slice::Iter<'a, [u8; 8]>);

type Asked<T> = Result<T, String>;

impl<'a> Numbers<'a> {
    fn of(bytes: &'a [u8]) -> Self {
        Self(bytes.as_chunks::<8>().0.iter())
    }

    fn next(&mut self) -> Asked<f64> {
        let next = self.0.next().map(|v| f64::from_le_bytes(*v));
        next.filter(|v| v.is_finite()).ok_or_else(nonsense)
    }

    fn within(&mut self, low: f64, high: f64) -> Asked<f64> {
        let v = self.next()?;
        (low..=high).contains(&v).then_some(v).ok_or_else(nonsense)
    }

    fn is(&mut self) -> Asked<bool> {
        Ok(self.next()? != 0.0)
    }

    /// How many of something follow: no more than there are numbers left.
    fn count(&mut self) -> Asked<usize> {
        let left = self.0.len() as f64;
        Ok(self.within(0.0, left)? as usize)
    }

    fn some<const N: usize>(&mut self) -> Asked<[f64; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.next()?;
        }
        Ok(out)
    }

    fn cutter(&mut self) -> Asked<Cutter> {
        let kind = if self.is()? { Kind::Vee } else { Kind::Flat };
        Ok(Cutter {
            kind,
            width: self.within(if kind == Kind::Vee { 0.0 } else { 0.05 }, 20.0)?,
            angle: self.within(5.0, 175.0)?,
            depth: self.within(0.005, 50.0)?,
            feed: self.within(1.0, 100_000.0)?,
            plunge: self.within(1.0, 100_000.0)?,
            turns: self.within(1.0, 200_000.0)?,
            reach: self.within(0.01, 300.0)?,
        })
    }
}

fn nonsense() -> String {
    "There is a number that cannot be.".into()
}

fn bytes(numbers: &[f64]) -> Vec<u8> {
    numbers.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Engine {
    /// One with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Does what is asked. What goes wrong is said in a sentence. `said` hears how far it is.
    pub fn call(&mut self, op: u32, input: &[u8], said: &mut dyn FnMut(f64)) -> Asked<Vec<u8>> {
        match op {
            1 => self.read(input),
            2 => {
                let id = Numbers::of(input).next()? as u32;
                self.files.retain(|(known, _)| *known != id);
                Ok(Vec::new())
            }
            3 => self.mill(&mut Numbers::of(input), said),
            4 => {
                let about = core::str::from_utf8(input).map_err(|_| nonsense())?;
                let (name, sheet) = about.split_once('\n').unwrap_or((about, ""));
                let (made, how, feels) = self.made.as_ref().ok_or("There is nothing yet.")?;
                Ok(written(name, sheet, made, how, *feels).0.into_bytes())
            }
            5 => {
                let side = Numbers::of(input).within(0.0, 1.0)? as usize;
                let (made, _, _) = self.made.as_ref().ok_or("There is nothing yet.")?;
                let Some(picture) = &made.pictures[side] else {
                    return Ok(Vec::new());
                };
                let [nx, ny] = picture.size.map(|n| n as f64);
                let mut out = bytes(&[picture.step, nx, ny]);
                out.extend(&picture.dots);
                Ok(out)
            }
            6 => put_on(input),
            7 => self.seen(&mut Numbers::of(input)),
            _ => Err(nonsense()),
        }
    }

    fn read(&mut self, input: &[u8]) -> Asked<Vec<u8>> {
        // Older programs write letters of other languages in ways of their own, in comments.
        let text = String::from_utf8_lossy(input);
        let (layer, holes, kind) = if Layer::is(&text) {
            let layer = Layer::read(&text)?;
            let holes = match layer.what {
                What::Holes(_) => layer.holes(),
                _ => Vec::new(),
            };
            (layer, holes, 0.0)
        } else if drill::is(&text) {
            let (holes, what) = drill::holes(&text)?;
            let layer = Layer {
                what: match what {
                    What::Unsaid => What::Holes(true),
                    what => what,
                },
                ..Layer::default()
            };
            (layer, holes, 1.0)
        } else {
            return Err("It is neither a Gerber file nor a drill file.".into());
        };
        let what = match layer.what {
            What::Unsaid => 0.0,
            What::Copper(Side::Front) => 1.0,
            What::Copper(Side::Back) => 2.0,
            What::Edge => 3.0,
            What::Holes(true) => 4.0,
            What::Holes(false) => 5.0,
            What::Copper(Side::Inner) => 6.0,
            What::Other => 7.0,
        };
        let ends = holes.iter().flat_map(|h| [h.from, h.to]);
        let holes_room = crate::gerber::room(ends);
        let none = if holes.is_empty() {
            [[0.0; 2]; 2]
        } else {
            holes_room
        };
        let [low, high] = layer.room().unwrap_or(none);
        self.next += 1;
        let mut out: Vec<f64> = [self.next.into(), kind, what].into();
        out.extend(low.iter().chain(&high));
        // Where the board ends is the middle of the line that says so.
        let ends = layer.lines();
        let [low, high] = match ends.is_empty() {
            false => crate::gerber::room(ends.into_iter().flatten()),
            true => [low, high],
        };
        out.extend(low.iter().chain(&high));
        out.push(layer.things.len() as f64);
        for hole in &holes {
            out.extend(hole.from.iter().chain(&hole.to));
            out.push(hole.wide);
        }
        self.files.push((self.next, File { layer, holes }));
        Ok(bytes(&out))
    }

    fn seen(&self, of: &mut Numbers<'_>) -> Asked<Vec<u8>> {
        let (id, most) = (of.next()?, of.within(10.0, 2000.0)?);
        let file = self.files.iter().find(|(known, _)| f64::from(*known) == id);
        let (_, file) = file.ok_or("There is no such file.")?;
        let Some([low, high]) = file.layer.room() else {
            return Ok(Vec::new());
        };
        let size = [0, 1].map(|i| high[i] - low[i]);
        let step = (size[0].max(size[1]) / most).max(0.01);
        let grid = Grid {
            from: low,
            step,
            nx: (size[0] / step) as usize + 1,
            ny: (size[1] / step) as usize + 1,
        };
        let away = field(&grid, &file.layer.things, step);
        let mut out = bytes(&[low[0], low[1], step, grid.nx as f64, grid.ny as f64]);
        // What is thinner than a dot is one wide.
        out.extend(away.iter().map(|d| u8::from(f64::from(*d) < step / 2.0)));
        Ok(out)
    }

    /// The numbers of the files for the copper in front and at the back, and for the edge, 0 for
    /// none ‖ how many drill files, and their numbers ‖ how thick, below it, above it, how near a
    /// drill has to be, copies along X and Y ‖ bridges: how high (0: none), wide, apart ‖ pins: how
    /// wide (0: none), how deep, and whether a camera looks for their holes ‖ places to feel along X and Y (0: none) ‖ whether there is a tool
    /// for the copper, it, how wide it goes round, how far its lines are apart ‖ the same for one
    /// that cuts out ‖ how many drills, and each.
    fn mill(&mut self, of: &mut Numbers<'_>, said: &mut dyn FnMut(f64)) -> Asked<Vec<u8>> {
        self.made = None;
        let file = |id: f64| self.files.iter().find(|(known, _)| f64::from(*known) == id);
        let mut board = Board::default();
        for side in &mut board.copper {
            let id = of.next()?;
            *side = file(id).map(|(_, file)| file.layer.things.clone());
        }
        let edge = of.next()?;
        if let Some((_, file)) = file(edge) {
            board.edge = file.layer.lines();
        }
        for _ in 0..of.count()? {
            let id = of.next()?;
            if let Some((_, file)) = file(id) {
                board.holes.extend(&file.holes);
            }
        }
        let thick = of.within(0.05, 50.0)?;
        let under = of.within(0.0, 10.0)?;
        let safe = of.within(0.5, 200.0)?;
        let near = of.within(0.0, 1.0)?;
        let copies = [
            of.within(1.0, 50.0)? as usize,
            of.within(1.0, 50.0)? as usize,
        ];
        let (high, wide, apart) = (
            of.within(0.0, 50.0)?,
            of.within(0.0, 50.0)?,
            of.within(0.0, 10_000.0)?,
        );
        let bridges =
            (high > 0.0 && wide > 0.0 && apart > 0.0).then_some(Bridges { high, wide, apart });
        let (width, deep) = (of.within(0.0, 20.0)?, of.within(0.0, 50.0)?);
        let seen = of.is()?;
        let pins = (width > 0.0).then_some(Pins { width, deep, seen });
        let feels = [of.within(0.0, 9.0)? as usize, of.within(0.0, 9.0)? as usize];
        let feels = (feels[0] > 2 && feels[1] > 2).then_some(feels);
        let how = How {
            thick,
            under,
            safe,
            near,
            copies,
            bridges,
            pins,
        };
        let copper = match of.is()? {
            true => Some(Copper {
                tool: of.cutter()?,
                wide: of.within(0.0, 1e6)?,
                over: of.within(0.05, 1.0)?,
            }),
            false => None,
        };
        let cutter = if of.is()? { Some(of.cutter()?) } else { None };
        let mut drills = Vec::new();
        for _ in 0..of.count()? {
            drills.push(Drill {
                width: of.within(0.05, 20.0)?,
                depth: of.within(0.05, 50.0)?,
                plunge: of.within(1.0, 100_000.0)?,
                turns: of.within(1.0, 200_000.0)?,
                reach: of.within(0.1, 300.0)?,
            });
        }
        let made = mill(
            &board,
            copper.as_ref(),
            &drills,
            cutter.as_ref(),
            &how,
            said,
        )?;
        let (_, seconds) = written("", "", &made, &how, feels);
        let mut out: Vec<f64> = [seconds].into();
        out.extend(made.stock.iter().chain(&made.board));
        out.push(f64::from(u8::from(made.narrow)));
        out.push(made.work.len() as f64);
        for work in &made.work {
            out.push(f64::from(u8::from(work.turned)));
            out.extend(work.deep);
        }
        out.push(made.left.len() as f64);
        for (wide, count) in &made.left {
            out.extend([*wide, *count as f64]);
        }
        out.push(made.joined.len() as f64);
        for (side, [x, y]) in &made.joined {
            out.extend([*side as f64, *x, *y]);
        }
        self.made = Some((made, how, feels));
        Ok(bytes(&out))
    }
}

/// How long the names are ‖ the names, one on each line: what it is all called, and each kind of
/// part ‖ whether the needle turns, and is switched; how high it goes across, how fast across and
/// down, how fast it speeds up, how long it waits to take and to let go, how far it presses, and
/// whether it shows every place first; whether a camera looks up, and one down; whether there is a
/// place for waste, and where ‖ how many kinds: how thick, whether they are even ‖ how many
/// tapes: which kind, where, the way, how far apart, how they lie, how many, whether there is a
/// hole, and where and how wide ‖ how many boards: where, turned by how much, and how many marks:
/// where and how wide ‖ how many parts: which kind, where, and turned by how much.
///
/// Comes back: how long the numbers are ‖ how long it takes, how many are put on, the lowest and
/// the highest X and Y ‖ for each tape how many are used ‖ for each that is left: which board, which
/// part, and why ‖ the G-code.
fn put_on(input: &[u8]) -> Asked<Vec<u8>> {
    let mut of = Numbers::of(input);
    let long = of.count()? * 8;
    let rest = &input[8..];
    // Filled up with zeros to a whole number of numbers.
    let (names, rest) = rest.split_at_checked(long).ok_or_else(nonsense)?;
    let names = core::str::from_utf8(names).map_err(|_| nonsense())?;
    let mut names = names.trim_end_matches('\0').split('\n').map(String::from);
    let name = names.next().unwrap_or_default();
    let names: Vec<String> = names.collect();
    let mut of = Numbers::of(rest);
    let jig = Jig {
        turns: of.is()?,
        switched: of.is()?,
        safe: of.within(0.5, 300.0)?,
        speed: [of.within(1.0, 200_000.0)?, of.within(1.0, 200_000.0)?],
        accel: of.within(1.0, 100_000.0)?,
        waits: [of.within(0.0, 10_000.0)?, of.within(0.0, 10_000.0)?],
        press: of.within(0.0, 2.0)?,
        shows: of.is()?,
        up: of.is()?,
        down: of.is()?,
        waste: if of.is()? { Some(of.some()?) } else { None },
    };
    let mut sorts = Vec::new();
    for _ in 0..of.count()? {
        sorts.push(Sort {
            thick: of.within(0.0, 100.0)?,
            even: of.is()?,
        });
    }
    let mut tapes = Vec::new();
    for _ in 0..of.count()? {
        tapes.push(Tape {
            sort: of.within(0.0, 1e6)? as usize,
            at: of.some()?,
            way: of.next()?,
            apart: of.within(0.0, 1000.0)?,
            lies: of.next()?,
            count: of.within(0.0, 1e6)? as usize,
            hole: if of.is()? { Some(of.some()?) } else { None },
        });
    }
    let mut bases = Vec::new();
    for _ in 0..of.count()? {
        let (at, turn) = (of.some()?, of.next()?);
        let mut marks = [None; 4];
        for i in 0..of.count()? {
            *marks.get_mut(i).ok_or_else(nonsense)? = Some(of.some()?);
        }
        bases.push(Base { at, turn, marks });
    }
    let mut parts = Vec::new();
    for _ in 0..of.count()? {
        parts.push(Part {
            sort: of.within(0.0, 1e6)? as usize,
            at: of.some()?,
            turn: of.next()?,
        });
    }
    let done = put(&name, &names, &sorts, &tapes, &bases, &parts, &jig)?;
    let mut out: Vec<f64> = [done.seconds, done.count as f64].into();
    out.extend(done.room.iter().flatten());
    out.extend(done.used.iter().map(|n| *n as f64));
    for left in &done.left {
        let why = match left.why {
            Why::NoTape => 0.0,
            Why::Empty => 1.0,
            Why::Turned => 2.0,
        };
        out.extend([left.base as f64, left.part as f64, why]);
    }
    let mut all = bytes(&[out.len() as f64]);
    all.extend(bytes(&out));
    all.extend(done.text.as_bytes());
    Ok(all)
}
