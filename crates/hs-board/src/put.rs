// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a needle takes parts from their tapes and puts them on boards.
//!
//! After PopCAM (<https://github.com/retropopulator/PopCAM>), by D1plo1d for the RetroPopulator:
//! tapes and boards have their places on a jig, and each part goes from the next place of its tape
//! to its place on each board. What is new here: a needle that turns, and one whose vacuum can be
//! switched; the lowest parts first; tapes that run out; and going to look at every place first.

use crate::mill::number;
use crate::write::plain;
use crate::{Place, Point};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// One kind of part, whatever number of it there is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    /// How thick it is: from what it stands on to where the needle holds it, in millimetres.
    pub thick: f64,
    /// It is the same after half a turn, as a resistor is.
    pub even: bool,
}

/// A piece of tape with parts in it, its cover off, or parts laid out in a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tape {
    /// Which [`Sort`] is in it.
    pub sort: usize,
    /// Where the needle touches the next part: its middle, on top.
    pub at: Place,
    /// Where the one after that is, seen from there: in which direction, in degrees against the
    /// clock from X, and how far.
    pub way: f64,
    /// See [`Self::way`].
    pub apart: f64,
    /// How the parts lie in it: turned by so many degrees against the clock from how the list of
    /// parts has them at 0.
    pub lies: f64,
    /// How many are left.
    pub count: usize,
    /// Where the hole beside the next part is, from the middle of that: how far the way that the
    /// parts go, how far to the left of it, and how wide it is. For a camera that looks down.
    pub hole: Option<[f64; 3]>,
}

/// Where a board lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Base {
    /// Its front left corner, on top of it.
    pub at: Place,
    /// By how much it is turned about that, in degrees against the clock.
    pub turn: f64,
    /// Round marks or holes on it, for a camera that looks down: X and Y from its corner, and how
    /// wide.
    pub marks: [Option<[f64; 3]>; 4],
}

/// A part on the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Which [`Sort`] it is.
    pub sort: usize,
    /// Where its middle is, from the board's front left corner, seen from the side that is up.
    pub at: Point,
    /// By how much it is turned.
    pub turn: f64,
}

/// The machine, and how it is to go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jig {
    /// The needle can turn.
    pub turns: bool,
    /// Its vacuum can be switched. If not it is always on, and a part stays where it was put as
    /// the paste holds it better than the needle does.
    pub switched: bool,
    /// How high above everything it goes across, from zero.
    pub safe: f64,
    /// How fast it goes across, and how fast the last bit down and the first bit up, in
    /// millimetres a minute.
    pub speed: [f64; 2],
    /// How fast it speeds up, in mm/s².
    pub accel: f64,
    /// How long it stays on a part before it takes it, and after it has let go, in milliseconds.
    pub waits: [f64; 2],
    /// How much further down than the part is thick it goes to put it down, into the paste.
    pub press: f64,
    /// A camera looks up at the needle: every part is looked at, and turned and moved until it
    /// hangs right.
    pub up: bool,
    /// A camera beside the needle looks down: boards and tapes are where it sees them.
    pub down: bool,
    /// Where a part goes that the camera finds nothing good about.
    pub waste: Option<Place>,
    /// It first goes to the corner of each board and to the next part of each tape, for somebody to
    /// see whether they are where they should be, and waits.
    pub shows: bool,
}

/// Why a part is not put on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It is in none of the tapes.
    NoTape,
    /// There are not enough of it.
    Empty,
    /// It lies the wrong way round in all of them, and the needle does not turn.
    Turned,
}

/// One that is not put on: on which board, which part, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Left {
    /// Which board.
    pub base: usize,
    /// Which part.
    pub part: usize,
    /// Why.
    pub why: Why,
}

/// What comes out.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    /// The G-code.
    pub text: String,
    /// How long it takes, about.
    pub seconds: f64,
    /// How many are put on.
    pub count: usize,
    /// How many are taken from each tape.
    pub used: Vec<usize>,
    /// What is not put on.
    pub left: Vec<Left>,
    /// The lowest and the highest X and Y it goes to.
    pub room: [Point; 2],
}

/// Between so many degrees and the same below zero.
fn within(angle: f64, half: f64) -> f64 {
    let whole = 2.0 * half;
    let rest = libm::fmod(angle, whole);
    let rest = if rest < 0.0 { rest + whole } else { rest };
    // Nearly nothing is nothing, on either side.
    let rest = if whole - rest < 1e-6 { 0.0 } else { rest };
    if rest > half + 1e-9 {
        rest - whole
    } else {
        rest
    }
}

/// How far above what it is about to touch it slows down.
const NEAR: f64 = 2.0;
/// How exactly a part has to lie as it should if the needle does not turn, in degrees.
const EXACT: f64 = 1.0;

/// How long a camera takes for a look, with the way there, in seconds.
const LOOK: f64 = 1.5;
/// How far the holes in a tape are from each other, in millimetres: always the same.
const HOLES: f64 = 4.0;

struct Writer<'a> {
    jig: &'a Jig,
    text: String,
    seconds: f64,
    at: Place,
    angle: f64,
    room: [Point; 2],
}

impl Writer<'_> {
    fn go(&mut self, to: Place, angle: f64, speed: f64) {
        let mut line = String::new();
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            if self.at[i].is_nan() || number(to[i]) != number(self.at[i]) {
                line += &format!(" {axis}{}", number(to[i]));
            }
        }
        if self.jig.turns && number(angle) != number(self.angle) {
            line += &format!(" E{}", number(angle));
        }
        if line.is_empty() {
            return;
        }
        // Where it comes from at first nobody knows.
        let known = (0..3).filter(|i| self.at[*i].is_finite());
        let long = known.map(|i| (to[i] - self.at[i]) * (to[i] - self.at[i]));
        let long: f64 = libm::sqrt(long.sum());
        // It has to speed up first, and slow down again.
        let v = speed / 60.0;
        self.seconds += match long > v * v / self.jig.accel {
            true => long / v + v / self.jig.accel,
            false => 2.0 * libm::sqrt(long / self.jig.accel),
        };
        self.text += &format!("G1{line} F{}\n", number(speed));
        (self.at, self.angle) = (to, angle);
        for i in 0..2 {
            self.room[0][i] = self.room[0][i].min(to[i]);
            self.room[1][i] = self.room[1][i].max(to[i]);
        }
    }

    fn wait(&mut self, ms: f64) {
        if ms > 0.0 {
            self.text += &format!("G4 P{}\n", number(ms));
            self.seconds += ms / 1000.0;
        }
    }

    fn vacuum(&mut self, on: bool) {
        if self.jig.switched {
            self.text += &format!("SET_PIN PIN=vacuum VALUE={}\n", u8::from(on));
        }
    }

    /// Down on something, and up again.
    fn touch(&mut self, [x, y, z]: Place, angle: f64, takes: bool) {
        let [fast, slow] = self.jig.speed;
        let safe = self.jig.safe;
        self.go([x, y, safe], angle, fast);
        if takes {
            self.vacuum(true);
        }
        self.go([x, y, (z + NEAR).min(safe)], angle, fast);
        self.go([x, y, z], angle, slow);
        if !takes {
            self.vacuum(false);
        }
        self.wait(self.jig.waits[usize::from(!takes)]);
        self.go([x, y, (z + NEAR).min(safe)], angle, slow);
        self.go([x, y, safe], angle, fast);
    }
}

/// A part on its way.
struct Way {
    tape: usize,
    /// The how manieth of the tape.
    number: usize,
    base: usize,
    part: Part,
    from: Place,
    to: Place,
    angle: f64,
}

impl Way {
    /// The same for a machine with cameras, which works out itself where it goes: `docs/board.md`.
    fn line(&self, sort: &Sort, top: f64) -> String {
        let [x, y] = self.part.at.map(number);
        format!(
            "SEE_PART TAPE={} PART={} BOARD={} X={x} Y={y} Z={} TURN={} THICK={} EVEN={}\n",
            self.tape + 1,
            self.number,
            self.base + 1,
            number(top),
            number(self.part.turn),
            number(sort.thick),
            u8::from(sort.even),
        )
    }
}

impl Writer<'_> {
    /// Says how it goes, and has the cameras look where everything is.
    fn look_first(&mut self, sorts: &[Sort], tapes: &[Tape], bases: &[Base], used: &[usize]) {
        let jig = self.jig;
        let list = |all: [f64; 3]| all.map(number).join(",");
        let mut thick: Vec<f64> = sorts.iter().map(|sort| sort.thick).collect();
        thick.sort_by(f64::total_cmp);
        self.text += &format!(
            "SEE_BEGIN UP={} PUMP={} TURNS={} SAFE={} FAST={} SLOW={} HOLD={} SETTLE={} PRESS={} THICK={}{}\n",
            u8::from(jig.up),
            u8::from(jig.switched),
            u8::from(jig.turns),
            number(jig.safe),
            number(jig.speed[0]),
            number(jig.speed[1]),
            number(jig.waits[0]),
            number(jig.waits[1]),
            number(jig.press),
            number(thick.get(thick.len() / 2).copied().unwrap_or(0.5)),
            jig.waste
                .map_or(String::new(), |at| format!(" WASTE={}", list(at))),
        );
        self.seconds += if jig.up { LOOK } else { 0.0 };
        for (i, base) in bases.iter().enumerate() {
            self.text += &format!("SEE_BOARD BOARD={}", i + 1);
            let marks = base.marks.iter().flatten().filter(|_| jig.down);
            for (n, mark) in marks.enumerate() {
                self.text += &format!(" MARK{}={}", n + 1, list(*mark));
                self.seconds += 2.0 * LOOK;
            }
            let [x, y, z] = base.at.map(number);
            self.text += &format!(" X={x} Y={y} Z={z} TURN={}\n", number(base.turn));
        }
        for (k, tape) in tapes.iter().enumerate().filter(|(k, _)| used[*k] > 0) {
            self.text += &format!("SEE_TAPE TAPE={}", k + 1);
            if let Some([along, left, wide]) = tape.hole.filter(|_| jig.down) {
                let (sin, cos) = (
                    libm::sin(tape.way.to_radians()),
                    libm::cos(tape.way.to_radians()),
                );
                let hole = [along * cos - left * sin, along * sin + left * cos, wide];
                // There is one beside every part, or beside every other one.
                let is_beside = |n: &usize| {
                    let holes = *n as f64 * tape.apart / HOLES;
                    libm::fabs(holes - libm::round(holes)) < 1e-3
                };
                // The further off, the better it is known how the tape lies.
                let far = 40.0f64.max((used[k] as f64 - 1.0) * tape.apart) + 1e-6;
                let is_near = |n: &usize| *n as f64 * tape.apart <= far;
                let last = (0..tape.count).rev().find(|n| is_near(n) && is_beside(n));
                let last = last.unwrap_or(0);
                self.text += &format!(" HOLE={} LAST={last}", list(hole));
                self.seconds += 2.0 * LOOK;
            }
            let [x, y, z] = tape.at.map(number);
            self.text += &format!(
                " X={x} Y={y} Z={z} WAY={} APART={} LIES={} COUNT={}\n",
                number(tape.way),
                number(tape.apart),
                number(tape.lies),
                tape.count,
            );
        }
    }

    /// The lowest and the highest place that it goes to, by what the job knows.
    fn goes_to(&self, tapes: &[Tape], bases: &[Base]) -> [Place; 2] {
        let tapes = tapes.iter().map(|tape| tape.at);
        let all = tapes.chain(bases.iter().map(|base| base.at));
        let low = all.map(|at| at[2]).fold(self.jig.safe, f64::min);
        let [[x, y], [to_x, to_y]] = self.room;
        [[x, y, low], [to_x, to_y, self.jig.safe]]
    }
}

/// Works out where the needle goes. `names`: what each sort is called, for whoever reads the
/// file. What makes no sense is said in a sentence.
pub fn put(
    name: &str,
    names: &[String],
    sorts: &[Sort],
    tapes: &[Tape],
    bases: &[Base],
    parts: &[Part],
    jig: &Jig,
) -> Result<Done, String> {
    let called = |sort: usize| names.get(sort).map_or("a part", String::as_str);
    for tape in tapes {
        let sort = sorts.get(tape.sort).ok_or("A tape has nothing in it.")?;
        if tape.at[2] + sort.thick > jig.safe {
            return Err(format!(
                "The needle has to go across higher: what hangs on it would touch the tape with {}.",
                called(tape.sort)
            ));
        }
    }
    let highest = sorts.iter().map(|sort| sort.thick).fold(0.0, f64::max);
    for base in bases {
        // What is on the board already, and what hangs on the needle above that.
        if base.at[2] + 2.0 * highest > jig.safe {
            return Err("The needle has to go across higher: what hangs on it would touch parts that are on a board.".into());
        }
    }
    let mut out = Writer {
        jig,
        text: String::new(),
        seconds: 0.0,
        at: [f64::NAN; 3],
        angle: 0.0,
        room: [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
    };
    out.text += "G21\nG90\nM82\nG92 E0\n";
    out.text += &format!("M204 S{}\n", number(jig.accel));
    out.vacuum(!jig.switched);
    // Up, before anything else.
    let [fast, slow] = jig.speed;
    out.text += &format!("G1 Z{} F{}\n", number(jig.safe), number(fast));
    out.at = [f64::NAN, f64::NAN, jig.safe];
    let mut used = vec![0; tapes.len()];
    let mut left = Vec::new();
    // The lowest first, so that nothing is knocked over; then one kind after the other.
    let mut order: Vec<(usize, usize)> = (0..bases.len())
        .flat_map(|base| (0..parts.len()).map(move |part| (base, part)))
        .collect();
    let thick = |part: usize| sorts.get(parts[part].sort).map_or(0.0, |sort| sort.thick);
    order.sort_by(|a, b| {
        let by = thick(a.1).total_cmp(&thick(b.1));
        by.then(parts[a.1].sort.cmp(&parts[b.1].sort))
            .then(a.0.cmp(&b.0))
    });
    // What goes from where to where, before anything is written down.
    let mut ways: Vec<Way> = Vec::new();
    for (base_number, part_number) in order {
        let (base, part) = (&bases[base_number], &parts[part_number]);
        let mut no = |why| {
            left.push(Left {
                base: base_number,
                part: part_number,
                why,
            });
        };
        let mine = || {
            tapes
                .iter()
                .enumerate()
                .filter(|(_, tape)| tape.sort == part.sort)
        };
        let Some(sort) = sorts.get(part.sort).filter(|_| mine().next().is_some()) else {
            no(Why::NoTape);
            continue;
        };
        let half = if sort.even { 90.0 } else { 180.0 };
        let turn = |tape: &Tape| within(base.turn + part.turn - tape.lies, half);
        let suits = |tape: &Tape| jig.turns || libm::fabs(turn(tape)) <= EXACT;
        if !mine().any(|(_, tape)| suits(tape)) {
            no(Why::Turned);
            continue;
        }
        let Some((k, tape)) = mine().find(|(k, tape)| suits(tape) && used[*k] < tape.count) else {
            no(Why::Empty);
            continue;
        };
        let number = used[k];
        let along = number as f64 * tape.apart;
        used[k] += 1;
        let (sin, cos) = (
            libm::sin(tape.way.to_radians()),
            libm::cos(tape.way.to_radians()),
        );
        let from = [
            tape.at[0] + along * cos,
            tape.at[1] + along * sin,
            tape.at[2],
        ];
        let (sin, cos) = (
            libm::sin(base.turn.to_radians()),
            libm::cos(base.turn.to_radians()),
        );
        let [x, y] = part.at;
        let to = [
            base.at[0] + x * cos - y * sin,
            base.at[1] + x * sin + y * cos,
            base.at[2] + sort.thick - jig.press,
        ];
        let angle = if jig.turns { turn(tape) } else { 0.0 };
        ways.push(Way {
            tape: k,
            number,
            base: base_number,
            part: *part,
            from,
            to,
            angle,
        });
    }
    if jig.shows && !ways.is_empty() {
        out.text += "; first every place, for somebody to look\n";
        let corners = bases.iter().map(|base| base.at);
        let next = tapes.iter().enumerate().filter(|(k, _)| used[*k] > 0);
        for [x, y, z] in corners.chain(next.map(|(_, tape)| tape.at)) {
            out.go([x, y, jig.safe], 0.0, fast);
            out.go([x, y, (z + 1.0).min(jig.safe)], 0.0, slow);
            out.wait(1500.0);
            out.go([x, y, jig.safe], 0.0, fast);
        }
        out.text += "M0\n";
    }
    let count = ways.len();
    let mut was = None;
    let looks = jig.up || jig.down;
    if looks && count > 0 {
        out.look_first(sorts, tapes, bases, &used);
    }
    for way in ways {
        let sort = way.part.sort;
        if was != Some(sort) {
            out.text += &format!("; {}\n", plain(called(sort)));
            was = Some(sort);
        }
        // It turns back on its way to the tape, so its hose is never wound up. If there are
        // cameras this only says how long it takes: they say where it goes.
        let before = out.text.len();
        out.touch(way.from, 0.0, true);
        out.touch(way.to, way.angle, false);
        if looks {
            out.text.truncate(before);
            out.text += &way.line(&sorts[sort], bases[way.base].at[2]);
            out.seconds += if jig.up { LOOK } else { 0.0 };
        }
    }
    out.text += "M2\n";
    if out.room.iter().flatten().any(|v| !v.is_finite()) {
        out.room = [[0.0; 2]; 2];
    }
    let is_used = |k: &usize| used[*k] > 0;
    let bits = (0..tapes.len()).filter(is_used).map(|k| {
        let count = used[k];
        format!(
            "; tool {} = {} × {}\n",
            k + 1,
            count,
            plain(called(tapes[k].sort))
        )
    });
    let mut text = format!(
        "; for a needle\n;TIME:{}\n; {}\n",
        libm::ceil(out.seconds),
        plain(name)
    );
    text += &format!(
        "; sheet = {} board{} and {} tape{}\n",
        bases.len(),
        if bases.len() == 1 { "" } else { "s" },
        used.iter().filter(|n| **n > 0).count(),
        if used.iter().filter(|n| **n > 0).count() == 1 {
            ""
        } else {
            "s"
        },
    );
    bits.for_each(|bit| text += &bit);
    if looks {
        let ends = out.goes_to(tapes, bases);
        let ends = ends.map(|end| end.map(number).join(" "));
        text += &format!("; room = {}\n", ends.join(" "));
    }
    text += &out.text;
    Ok(Done {
        text,
        seconds: out.seconds,
        count,
        used,
        left,
        room: out.room,
    })
}
