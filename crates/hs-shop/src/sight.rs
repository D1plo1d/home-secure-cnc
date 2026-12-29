// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cameras that a machine finds its way by: one that looks up at what hangs on the needle, and
//! one that looks down beside the needle or the spindle, at boards, tapes and drilled holes.
//!
//! A job says what is to be looked at (`SEE_BOARD`, `SEE_PART` and so on, `docs/board.md`). The
//! motors' core asks what such a line comes to, as it does for a macro, and gets the moves from
//! here, with looks in between ([`Look`]). So all of this runs on the core with the network,
//! nobody has to have the app open, and the machine stands still while somebody thinks.
//!
//! Who finds something in a picture is not said here: [`Shop::seeks`] is what is wanted, and
//! [`Shop::sought`] takes what came of it (`hs-see`, `docs/protocols/look.md` in Home Secure).

use crate::queue::Member;
use crate::shop::{Drive, Files, Shop, Work};
use crate::{Camera, Sees, wire};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Answer, Command, Refusal, Stands, State, Words};
use hs_see::{For, Found, Map, Place, Seek, Sought};
use hs_wire as w;

/// Which of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eye {
    /// It stands on the jig and looks up.
    Up,
    /// It hangs beside the needle or the spindle, and looks down.
    Down,
}

/// Which camera it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum By {
    /// The webcam that is plugged into this device.
    Usb,
    /// Another device of the group's, and what its owner calls it.
    Device(Member, String),
}

/// How a camera sees its machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Learned {
    /// Millimetres on the machine for dots in the picture, when the machine moves: what is seen
    /// goes with the needle for the one that looks up, and stands still for the other.
    pub map: Map,
    /// How large the pictures were that it looked at. With others all of this is of no use.
    pub size: [u16; 2],
    /// Of the one that looks up: where the needle is when it looks at a part, in the machine. Of
    /// the one that looks down: how far it is from the needle, and how much higher the needle is
    /// than what it looks at.
    pub at: [f32; 3],
    /// The dot at which the needle turns, or the middle of the picture of the one that looks down.
    pub dot: [f32; 2],
    /// By how much what it saw while it learned was off, in millimetres.
    pub off: f32,
    /// Of the one that looks up: whether the needle turns, and that about `dot`.
    pub turns: bool,
    /// Where it does not, nobody knows at which dot the needle is before it has put something
    /// down and that was looked at from above.
    pub rough: bool,
}

impl Learned {
    /// How far something is from the needle, or from the middle of what the camera that looks down
    /// sees, in millimetres.
    fn beside(&self, eye: Eye, at: [f32; 2]) -> [f64; 2] {
        let dots = [at[0] - self.dot[0], at[1] - self.dot[1]];
        let sign = if eye == Eye::Up { 1.0 } else { -1.0 };
        self.map.go(dots).map(|mm| f64::from(sign * mm))
    }

    fn dots(&self, mm: f32) -> f32 {
        mm / self.map.dot()
    }

    /// Something so many millimetres wide, as far off as said, but within the picture.
    fn round(&self, wide: f64, reach: f32) -> Seek {
        let most = f32::from(self.size[0].min(self.size[1])) * 0.45;
        Seek {
            what: For::Round(self.dots(wide as f32)),
            near: Some(Place {
                at: self.dot,
                reach: self.dots(reach).min(most),
            }),
        }
    }
}

/// A camera of a machine's.
#[derive(Clone, Debug, PartialEq)]
pub struct Sight {
    /// Which.
    pub by: By,
    /// What is known of it.
    pub learned: Option<Learned>,
    /// How it stands.
    pub sees: Sees,
}

impl Sight {
    /// If it works, and has learned.
    fn ready(&self) -> Option<Learned> {
        self.knows().filter(|_| self.works())
    }

    /// If it has learned all of it.
    fn knows(&self) -> Option<Learned> {
        self.learned.filter(|learned| !learned.rough)
    }

    fn works(&self) -> bool {
        matches!(self.sees, Sees::Well(_))
    }
}

/// Something that a camera is to look for.
#[derive(Clone, Debug, PartialEq)]
pub struct Seeks {
    /// Which camera.
    pub by: By,
    /// Another number each time.
    pub number: u32,
    /// What.
    pub seek: Seek,
}

/// What a line comes to next.
#[derive(Debug, PartialEq)]
enum Next {
    /// The machine does this, and then it goes on here.
    Go(String),
    /// A camera looks.
    See(Eye, Seek),
    /// The machine does this, and that is all.
    Over(String),
    /// It waits for somebody, who gets to read this. Then it tries again.
    Ask(String),
    /// It cannot be done.
    Fail(String),
}

type Spot = [f64; 2];

fn far(a: Spot, b: Spot) -> f64 {
    let (x, y) = (a[0] - b[0], a[1] - b[1]);
    libm::hypot(x, y)
}

/// An angle between -180 and 180 degrees, or by quarters of a turn between -45 and 45.
fn within(angle: f64, half: f64) -> f64 {
    let whole = 2.0 * half;
    let mut angle = angle % whole;
    if angle > half {
        angle -= whole;
    } else if angle <= -half {
        angle += whole;
    }
    angle
}

fn turned([x, y]: Spot, angle: f64) -> Spot {
    let (sin, cos) = libm::sincos(angle.to_radians());
    [x * cos - y * sin, x * sin + y * cos]
}

/// Where something lies: where its corner is, and how it is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pose {
    at: Spot,
    turn: f64,
}

impl Pose {
    fn of(&self, spot: Spot) -> Spot {
        let [x, y] = turned(spot, self.turn);
        [self.at[0] + x, self.at[1] + y]
    }

    /// Where it really lies, by where some of its places were seen. And by how much the worst of
    /// them is off.
    fn fit(&self, marks: &[Spot], seen: &[Spot]) -> (Self, f64) {
        let count = marks.len().max(1) as f64;
        let mean = |all: &[Spot]| -> Spot {
            [0, 1].map(|i| all.iter().map(|spot| spot[i]).sum::<f64>() / count)
        };
        let (a, b) = (mean(marks), mean(seen));
        let (mut along, mut beside) = (0.0, 0.0);
        for (mark, seen) in marks.iter().zip(seen) {
            let p = [mark[0] - a[0], mark[1] - a[1]];
            let q = [seen[0] - b[0], seen[1] - b[1]];
            along += p[0] * q[0] + p[1] * q[1];
            beside += p[0] * q[1] - p[1] * q[0];
        }
        let turn = match marks.len() {
            0 | 1 => self.turn,
            _ => libm::atan2(beside, along).to_degrees(),
        };
        let off = turned(a, turn);
        let pose = Self {
            at: [b[0] - off[0], b[1] - off[1]],
            turn,
        };
        let worst = marks.iter().zip(seen);
        let worst = worst.map(|(mark, seen)| far(pose.of(*mark), *seen));
        (pose, worst.fold(0.0, f64::max))
    }
}

/// How a job goes about it: `SEE_BEGIN`.
#[derive(Clone, Copy, Debug, Default)]
struct Ways {
    /// How high it goes across, from the job's zero.
    safe: f64,
    fast: f64,
    slow: f64,
    hold: f64,
    settle: f64,
    press: f64,
    /// Where what cannot be used is dropped, from the job's zero.
    waste: Option<[f64; 3]>,
    /// How thick parts are about.
    thick: f64,
    /// The vacuum can be switched, and the needle turned.
    pump: bool,
    turns: bool,
    /// Every part is looked at from below.
    up: bool,
}

/// A tape as the job has said it, and as it was seen.
#[derive(Clone, Copy, Debug)]
struct Tape {
    /// The middle of its first part, on top.
    at: [f64; 3],
    /// How the next one is reached from there.
    step: Spot,
    /// How its parts lie.
    lies: f64,
    /// How many there are.
    count: u32,
    /// How many could not be used.
    thrown: u32,
    /// How large its parts are, as they were seen, and the last that was another size.
    size: Option<[f32; 2]>,
    other: Option<[f32; 2]>,
}

/// What a job has found out so far.
#[derive(Clone, Debug, Default)]
struct Known {
    job: u32,
    ways: Ways,
    boards: Vec<Pose>,
    tapes: Vec<Tape>,
}

/// What is looked at.
#[derive(Clone, Debug)]
enum Does {
    Begin,
    Board {
        which: usize,
        lies: Pose,
        z: f64,
    },
    /// The holes beside parts of a tape, by the number of the part.
    Tape {
        which: usize,
        tape: Tape,
        hole: Spot,
        parts: Vec<u32>,
    },
    Stock,
    Part(Part),
    Learn(Learns),
    /// The needle takes a part, has it looked at, and puts it down again.
    Exact {
        thick: f64,
        spot: [f64; 3],
        hangs: Spot,
    },
}

/// Finding out how a camera sees the machine.
#[derive(Clone, Debug)]
struct Learns {
    eye: Eye,
    /// Of the one that looks down: where the needle was on the mark.
    touched: [f64; 3],
    /// How wide the mark is, and how many dots that are.
    wide: f64,
    dots: f32,
    best: Option<Found>,
    seen: Vec<hs_see::Seen>,
    /// How far it goes.
    far: f64,
    /// Whether the needle turns.
    turns: bool,
}

/// One part from its tape to its board.
#[derive(Clone, Copy, Debug)]
struct Part {
    tape: usize,
    number: u32,
    thick: f64,
    even: bool,
    /// Where it goes, and how it is turned there, all of it on the machine.
    to: [f64; 3],
    turn: f64,
    /// How the needle is turned, and how often this one was looked at.
    needle: f64,
    looks: u8,
    /// How many in a row were no good.
    bad: u8,
}

/// Something that is under way.
#[derive(Clone, Debug)]
struct Look {
    does: Does,
    step: u16,
    /// For marks and holes: where they should be from what they are on, how wide they are, and where
    /// they were seen.
    marks: Vec<[f64; 3]>,
    seen: Vec<Spot>,
    /// Where the camera is, or the needle, on the machine, and whether it looks for the second time.
    at: [f64; 3],
    again: bool,
    /// What is being looked for, whether somebody has been told, and what came of it.
    seeks: Option<(u32, Eye, Seek)>,
    sought: Option<(Sought, [u16; 2])>,
    /// How large the last picture was that was looked at.
    size: [u16; 2],
    /// It goes on once the machine has done what it was told, or somebody has pressed something.
    waits: bool,
}

/// What a machine has of all this.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sights {
    pub(crate) all: [Option<Sight>; 2],
    look: Option<Look>,
    /// The last thing that the machine has asked for because of that.
    asked: Option<u32>,
    /// Since when it does nothing although something is under way.
    idle: Option<u32>,
    known: Known,
    /// Where the needle was on a mark, on the machine.
    touched: Option<[f64; 3]>,
    /// Counts what was looked for.
    number: u32,
    /// What is the matter, for people.
    pub(crate) says: Option<String>,
    /// Something was learned.
    news: bool,
}

/// What a line of a job, or a wish of somebody's, comes to now.
#[derive(Debug, PartialEq)]
enum Comes {
    /// These lines, and whether they are the last.
    Lines(String, bool),
    /// Nothing yet: a camera looks.
    Waits,
    /// It cannot be done.
    Wrong(String),
}

/// How long a camera and what hangs on the needle take to come to rest, in milliseconds, when
/// nobody has said anything.
const RESTS: f64 = 400.0;
/// How far off a mark may be, in millimetres.
const REACH: f32 = 3.0;
/// The holes of a tape are four millimetres from each other: another one is no good.
const HOLE_REACH: f32 = 1.6;
/// How far a part may hang beside the needle.
const HANGS: f32 = 2.5;
/// By how much two marks may be further apart than they should be, in millimetres.
const STRETCH: f64 = 0.4;
/// How many parts in a row may be no good before somebody is asked.
const BAD: u8 = 3;

/// What is done with a part, one after the other: it is taken, looked at, and turned until it is
/// right.
const TAKE: u16 = 0;
const SEE: u16 = 1;
const SEEN: u16 = 2;
/// It was no good, and is gone. The camera looks at the empty needle.
const REMEMBER: u16 = 3;
const REMEMBERED: u16 = 4;

impl Sights {
    pub(crate) fn eye(&self, eye: Eye) -> Option<Learned> {
        self.all[eye as usize].as_ref()?.ready()
    }

    /// Whether something is under way.
    pub(crate) fn is_at_it(&self) -> bool {
        self.look.is_some()
    }

    /// Which of them know how they see the machine: 1 for the one that looks up, and 2 for the other.
    pub(crate) fn eyes(&self) -> u8 {
        let is = |eye: Eye| {
            let sight = self.all[eye as usize].as_ref();
            sight.is_some_and(|sight| sight.knows().is_some())
        };
        u8::from(is(Eye::Up)) + 2 * u8::from(is(Eye::Down))
    }

    /// Begins with a line of a job. The reason in words if it makes no sense.
    fn call(&mut self, line: &[u8], stands: &Stands) -> Result<(), String> {
        if self.known.job != stands.job {
            self.known = Known {
                job: stands.job,
                ..Known::default()
            };
        }
        let words = Words::read(line).ok_or("It cannot be read")?;
        let number = |key: &str| words.number(key).ok().flatten();
        let must = |key: &str| number(key).ok_or_else(|| format!("{key} is missing"));
        let zero = zero(stands);
        let on = |x: f64, y: f64| [x + zero[0], y + zero[1]];
        let which = |key: &str| -> Result<usize, String> {
            let number = must(key)?;
            let sound = (1.0..=64.0).contains(&number);
            sound
                .then_some(number as usize - 1)
                .ok_or_else(|| format!("{key} makes no sense"))
        };
        let mut marks = Vec::new();
        for n in 1..=4 {
            match words.value(&format!("MARK{n}")) {
                Some(mark) => marks.push(mark.numbers::<3>().ok_or("A mark is X, Y and how wide")?),
                None => break,
            }
        }
        let name = hs_cnc::command(line).to_ascii_uppercase();
        let does = match &name[..] {
            b"SEE_BEGIN" => {
                self.known.ways = Ways {
                    safe: must("SAFE")?,
                    fast: must("FAST")?,
                    slow: must("SLOW")?,
                    hold: number("HOLD").unwrap_or(0.0),
                    settle: number("SETTLE").unwrap_or(0.0),
                    press: number("PRESS").unwrap_or(0.0),
                    waste: words.value("WASTE").and_then(|waste| waste.numbers::<3>()),
                    thick: number("THICK").unwrap_or(0.5),
                    pump: number("PUMP").is_some_and(|pump| pump != 0.0),
                    turns: number("TURNS").is_some_and(|turns| turns != 0.0),
                    up: number("UP").is_some_and(|up| up != 0.0),
                };
                Does::Begin
            }
            b"SEE_BOARD" => {
                let which = which("BOARD")?;
                let lies = Pose {
                    at: on(must("X")?, must("Y")?),
                    turn: number("TURN").unwrap_or(0.0),
                };
                self.known
                    .boards
                    .resize(self.known.boards.len().max(which + 1), lies);
                self.known.boards[which] = lies;
                Does::Board {
                    which,
                    lies,
                    z: must("Z")? + zero[2],
                }
            }
            b"SEE_TAPE" => {
                let which = which("TAPE")?;
                let (way, apart) = (must("WAY")?, must("APART")?);
                let [x, y] = on(must("X")?, must("Y")?);
                let tape = Tape {
                    at: [x, y, must("Z")? + zero[2]],
                    step: turned([apart, 0.0], way),
                    lies: must("LIES")?,
                    count: must("COUNT")? as u32,
                    thrown: 0,
                    size: None,
                    other: None,
                };
                self.known
                    .tapes
                    .resize(self.known.tapes.len().max(which + 1), tape);
                self.known.tapes[which] = tape;
                let hole = words.value("HOLE").and_then(|hole| hole.numbers::<3>());
                let last = number("LAST").unwrap_or(0.0).min(f64::from(tape.count)) as u32;
                // The first and one further on say how the tape runs. Close to each other they would
                // only say how well a hole is seen.
                let there = |n: u32| {
                    let at = |i: usize| tape.at[i] + f64::from(n) * tape.step[i];
                    let [x, y, _] = hole.unwrap_or_default();
                    [at(0) + x, at(1) + y]
                };
                let far = f64::from(last) * apart.abs() >= 8.0;
                let parts = match far && self.gets_over(there(last), stands) {
                    true => [0, last].to_vec(),
                    false => [0].to_vec(),
                };
                marks = hole
                    .iter()
                    .flat_map(|[x, y, wide]| {
                        parts.iter().map(move |n| {
                            let at = |i: usize| tape.at[i] + f64::from(*n) * tape.step[i];
                            [at(0) + x, at(1) + y, *wide]
                        })
                    })
                    .collect();
                Does::Tape {
                    which,
                    tape,
                    hole: hole.map_or([0.0; 2], |[x, y, _]| [x, y]),
                    parts,
                }
            }
            b"SEE_PART" => {
                let (tape, board) = (which("TAPE")?, which("BOARD")?);
                let board = self
                    .known
                    .boards
                    .get(board)
                    .ok_or("There is no such board")?;
                self.known.tapes.get(tape).ok_or("There is no such tape")?;
                let [x, y] = board.of([must("X")?, must("Y")?]);
                Does::Part(Part {
                    tape,
                    number: must("PART")? as u32,
                    thick: must("THICK")?,
                    even: number("EVEN").is_some_and(|even| even != 0.0),
                    to: [x, y, must("Z")? + zero[2]],
                    turn: must("TURN")? + board.turn,
                    needle: 0.0,
                    looks: 0,
                    bad: 0,
                })
            }
            b"SEE_STOCK" => {
                self.known.ways.safe = must("SAFE")?;
                self.known.ways.fast = number("FAST").unwrap_or(1800.0);
                if marks.len() < 2 {
                    return Err("It takes two holes".into());
                }
                Does::Stock
            }
            _ => return Err("It is not known".into()),
        };
        self.begin(does, marks);
        Ok(())
    }

    fn begin(&mut self, does: Does, marks: Vec<[f64; 3]>) {
        self.says = None;
        self.look = Some(Look {
            does,
            step: 0,
            marks,
            seen: Vec::new(),
            at: [0.0; 3],
            again: false,
            seeks: None,
            sought: None,
            size: [0; 2],
            waits: false,
        });
    }

    /// Finds out how a camera sees the machine, by a round mark that is so wide. For the one that
    /// looks up that hangs on the needle, about over the middle of the picture and sharp. For the
    /// other it lies on the jig, the needle was on it, and it is about in the middle now.
    fn learn_by(&mut self, eye: Eye, wide: f64, turns: bool) -> bool {
        let touched = match (eye, self.touched) {
            (Eye::Down, None) => return false,
            (_, touched) => touched.unwrap_or_default(),
        };
        let learns = Learns {
            eye,
            touched,
            wide,
            dots: 0.0,
            best: None,
            seen: Vec::new(),
            far: 0.0,
            turns: turns && eye == Eye::Up,
        };
        self.begin(Does::Learn(learns), Vec::new());
        true
    }

    /// Finds out how far the two are from each other better than somebody sees it: the needle is on a
    /// part so thick that lies on something flat. It takes that, has it looked at from below, puts
    /// it down again, and looks at it from above.
    fn learn_exact(&mut self, thick: f64) -> bool {
        let learned = |eye: Eye| {
            let sight = self.all[eye as usize].as_ref();
            sight.is_some_and(|sight| sight.works() && sight.learned.is_some())
        };
        let both = learned(Eye::Up) && learned(Eye::Down);
        if both {
            let does = Does::Exact {
                thick,
                spot: [0.0; 3],
                hangs: [0.0; 2],
            };
            self.begin(does, Vec::new());
        }
        both
    }

    pub(crate) fn is_learning(&self) -> bool {
        let does = self.look.as_ref().map(|look| &look.does);
        matches!(does, Some(Does::Learn(_) | Does::Exact { .. }))
    }

    /// What came of a look.
    fn sought(&mut self, number: u32, sought: Sought, size: [u16; 2]) -> bool {
        let Some(look) = &mut self.look else {
            return false;
        };
        let this = look.seeks.is_some_and(|(this, ..)| this == number);
        if this {
            (look.seeks, look.sought) = (None, Some((sought, size)));
        }
        this
    }

    /// Goes on: the machine has done what it was told and wants more.
    fn go_on(&mut self, stands: &Stands) -> Comes {
        for _ in 0..8 {
            let Some(mut look) = self.look.take() else {
                return Comes::Wrong("There is nothing to look at".into());
            };
            if look.seeks.is_some() {
                self.look = Some(look);
                return Comes::Waits;
            }
            let sought = look.sought.take().map(|(sought, size)| {
                if size != [0; 2] {
                    look.size = size;
                }
                sought
            });
            let next = self.turn(&mut look, sought, stands);
            match next {
                Next::Go(lines) if lines.is_empty() => self.look = Some(look),
                Next::Go(lines) => {
                    self.look = Some(look);
                    return Comes::Lines(lines, false);
                }
                Next::See(eye, seek) => {
                    self.number = self.number.wrapping_add(1);
                    look.seeks = Some((self.number, eye, seek));
                    self.look = Some(look);
                }
                Next::Over(lines) => return Comes::Lines(lines, true),
                Next::Ask(says) => {
                    self.says = Some(says);
                    self.look = Some(look);
                    return Comes::Lines("M0\n".into(), false);
                }
                Next::Fail(why) => {
                    self.says = Some(why.clone());
                    return Comes::Wrong(why);
                }
            }
        }
        Comes::Waits
    }

    fn turn(&mut self, look: &mut Look, sought: Option<Sought>, stands: &Stands) -> Next {
        // Nobody has to be told any more that it could not see.
        if sought.is_none() {
            self.says = None;
        }
        let step = look.step;
        look.step += 1;
        match look.does.clone() {
            Does::Begin => self.begins(step, sought, stands),
            Does::Board { which, lies, z } => {
                match self.marks(look, sought, stands, |mark| lies.of(mark), z, REACH) {
                    Marks::Next(next) => next,
                    // It is where the job has it.
                    Marks::All if look.marks.is_empty() => Next::Over(String::new()),
                    Marks::All => {
                        let marks: Vec<Spot> =
                            look.marks.iter().map(|[x, y, _]| [*x, *y]).collect();
                        let (pose, off) = lies.fit(&marks, &look.seen);
                        if off > STRETCH {
                            look.anew();
                            return Next::Ask(format!(
                                "The marks of board {} are not as far apart as in the file: {off:.1} mm off. Is it the right board, and are those its marks?",
                                which + 1
                            ));
                        }
                        self.known.boards[which] = pose;
                        Next::Over(String::new())
                    }
                    Marks::Lost(n) => {
                        look.anew();
                        Next::Ask(format!(
                            "It does not see mark {} of board {}. Look whether the board lies where it should, and whether the camera is clean.",
                            n + 1,
                            which + 1
                        ))
                    }
                }
            }
            Does::Tape {
                which,
                tape,
                hole,
                parts,
            } => match self.marks(look, sought, stands, |hole| hole, tape.at[2], HOLE_REACH) {
                Marks::Next(next) => next,
                Marks::All => {
                    let known = &mut self.known.tapes[which];
                    let spots: Vec<Spot> = parts
                        .iter()
                        .map(|n| tape.step.map(|step| step * f64::from(*n)))
                        .collect();
                    if spots.is_empty() || look.seen.is_empty() {
                        return Next::Over(String::new());
                    }
                    let (pose, _) = Pose::default().fit(&spots, &look.seen);
                    let [x, y] = turned(hole, pose.turn);
                    known.at[0] = pose.at[0] - x;
                    known.at[1] = pose.at[1] - y;
                    known.step = turned(tape.step, pose.turn);
                    known.lies = tape.lies + pose.turn;
                    Next::Over(String::new())
                }
                Marks::Lost(n) => {
                    look.anew();
                    Next::Ask(format!(
                        "It does not see the hole of tape {} beside part {}. Look whether the tape lies where it should.",
                        which + 1,
                        parts.get(n).map_or(1, |n| n + 1)
                    ))
                }
            },
            Does::Stock => {
                if step == 0 {
                    return Next::Go("LAY_STOCK\n".into());
                }
                let zero = zero(stands);
                let place = |[x, y]: Spot| [x + zero[0], y + zero[1]];
                match self.marks(look, sought, stands, place, zero[2], REACH) {
                    Marks::Next(next) => next,
                    Marks::All => {
                        let marks: Vec<Spot> =
                            look.marks.iter().map(|[x, y, _]| [*x, *y]).collect();
                        let lies = Pose {
                            at: [zero[0], zero[1]],
                            turn: 0.0,
                        };
                        let (pose, off) = lies.fit(&marks, &look.seen);
                        if off > STRETCH {
                            look.anew();
                            return Next::Ask(format!(
                                "The holes are not as far apart as they were drilled: {off:.1} mm off. Is there something in one of them?"
                            ));
                        }
                        Next::Over(format!(
                            "LAY_STOCK X={:.4} Y={:.4} TURN={:.5}\n",
                            pose.at[0] - zero[0],
                            pose.at[1] - zero[1],
                            pose.turn
                        ))
                    }
                    Marks::Lost(n) => {
                        look.anew();
                        Next::Ask(format!(
                            "It does not see hole {}. Look whether it is free of dust, and whether something light is behind it.",
                            n + 1
                        ))
                    }
                }
            }
            Does::Part(mut part) => {
                let next = self.part(&mut part, look, sought, stands);
                look.does = Does::Part(part);
                next
            }
            Does::Learn(mut learns) => {
                let next = self.learns(step, &mut learns, look, sought, stands);
                look.does = Does::Learn(learns);
                next
            }
            Does::Exact {
                thick,
                mut spot,
                mut hangs,
            } => {
                let next = self.learns_exact(step, thick, &mut spot, &mut hangs, sought, stands);
                look.does = Does::Exact { thick, spot, hangs };
                next
            }
        }
    }

    /// Goes across, up first.
    fn over(&self, stands: &Stands, [x, y, z]: [f64; 3], turn: Option<f64>) -> String {
        let (zero, ways) = (zero(stands), &self.known.ways);
        let turn = turn.map(|turn| self.turned_to(turn)).unwrap_or_default();
        format!(
            "G0 Z{:.3} F{fast:.0}\nG0 X{:.4} Y{:.4}{turn} F{fast:.0}\nG0 Z{:.3}\n",
            ways.safe,
            x - zero[0],
            y - zero[1],
            z - zero[2],
            fast = ways.fast,
        )
    }

    /// Over the camera with nothing on the needle, which it remembers.
    fn begins(&mut self, step: u16, sought: Option<Sought>, stands: &Stands) -> Next {
        if !self.known.ways.up {
            return Next::Over(String::new());
        }
        let Some(up) = self.eye(Eye::Up) else {
            return Next::Ask(self.blind(Eye::Up, &Sought::Late));
        };
        match (step, sought) {
            (0, _) => Next::Go(format!(
                "{}{}{}",
                self.pump(false),
                self.over(stands, over_camera(&up, self.known.ways.thick), Some(0.0)),
                rest(RESTS)
            )),
            (_, None) => Next::See(
                Eye::Up,
                Seek {
                    what: For::Nothing,
                    near: None,
                },
            ),
            (_, Some(Sought::Remembered)) => {
                Next::Over(format!("G0 Z{:.3}\n", self.known.ways.safe))
            }
            (_, Some(other)) => Next::Ask(self.blind(Eye::Up, &other)),
        }
    }

    fn turned_to(&self, angle: f64) -> String {
        match self.known.ways.turns {
            true => format!(" E{angle:.3}"),
            false => String::new(),
        }
    }

    fn pump(&self, on: bool) -> String {
        match self.known.ways.pump {
            true => format!("SET_PIN PIN=vacuum VALUE={}\n", u8::from(on)),
            false => String::new(),
        }
    }

    /// Why a camera is of no use now.
    fn blind(&self, eye: Eye, sought: &Sought) -> String {
        let which = match eye {
            Eye::Up => "that looks up",
            Eye::Down => "that looks down",
        };
        match sought {
            Sought::Cannot => format!(
                "The camera {which} makes only H.264, and nothing can be looked for in that. It takes one that makes JPEGs too."
            ),
            Sought::Late => format!("The camera {which} does not answer. Is it on?"),
            _ => format!("The camera {which} sees nothing of it."),
        }
    }

    /// Whether the camera that looks down can be over a place on the machine.
    fn gets_over(&self, at: Spot, stands: &Stands) -> bool {
        let Some(down) = self.eye(Eye::Down) else {
            return true;
        };
        let [low, high] = stands.reach;
        (0..2).all(|i| {
            let to = at[i] - f64::from(down.at[i]);
            to >= f64::from(low[i]) && to <= f64::from(high[i])
        })
    }

    /// Goes from mark to mark, and looks at each twice if it is far from the middle.
    fn marks(
        &self,
        look: &mut Look,
        sought: Option<Sought>,
        stands: &Stands,
        place: impl Fn(Spot) -> Spot,
        z: f64,
        reach: f32,
    ) -> Marks {
        let Some(&[x, y, wide]) = look.marks.get(look.seen.len()) else {
            return Marks::All;
        };
        let Some(down) = self.eye(Eye::Down) else {
            return Marks::Next(Next::Ask(self.blind(Eye::Down, &Sought::Late)));
        };
        let [beside_x, beside_y, above] = down.at.map(f64::from);
        let go = |look: &mut Look, [x, y]: Spot| {
            look.at = [x - beside_x, y - beside_y, z + above];
            look.waits = true;
            let settle = self.known.ways.settle.max(RESTS);
            let over = self.over(stands, look.at, None);
            Marks::Next(Next::Go(over + &rest(settle)))
        };
        // They are all off by about as much.
        let by = match (look.seen.last(), look.seen.len().checked_sub(1)) {
            (Some(seen), Some(n)) => {
                let [x, y, _] = look.marks[n];
                let there = place([x, y]);
                [seen[0] - there[0], seen[1] - there[1]]
            }
            _ => [0.0; 2],
        };
        match sought {
            None if core::mem::take(&mut look.waits) => {
                Marks::Next(Next::See(Eye::Down, down.round(wide, reach)))
            }
            None => {
                look.again = false;
                let [x, y] = place([x, y]);
                let to = [x + by[0], y + by[1]];
                match self.gets_over(to, stands) {
                    true => go(look, to),
                    false => Marks::Next(Next::Fail(format!(
                        "The camera that looks down does not get over a mark: that would be at X{:.0} Y{:.0} of the machine.",
                        to[0] - beside_x,
                        to[1] - beside_y
                    ))),
                }
            }
            Some(Sought::There(found)) => {
                let off = down.beside(Eye::Down, found.at);
                let is = [
                    look.at[0] + beside_x + off[0],
                    look.at[1] + beside_y + off[1],
                ];
                // From the middle a lens bends the least.
                if far(off, [0.0; 2]) > 0.25
                    && self.gets_over(is, stands)
                    && !core::mem::replace(&mut look.again, true)
                {
                    return go(look, is);
                }
                look.seen.push(is);
                // The next one is off by as much, more or less, but that is within reach.
                self.marks(look, None, stands, place, z, reach)
            }
            Some(Sought::NotThere) => Marks::Lost(look.seen.len()),
            Some(other) => {
                look.anew();
                Marks::Next(Next::Ask(self.blind(Eye::Down, &other)))
            }
        }
    }

    /// How a needle has to be turned for a part that lies so to be turned so.
    fn needle(part: &Part, tape: &Tape) -> f64 {
        let half = if part.even { 90.0 } else { 180.0 };
        within(part.turn - tape.lies, half)
    }

    fn part(
        &mut self,
        part: &mut Part,
        look: &mut Look,
        sought: Option<Sought>,
        stands: &Stands,
    ) -> Next {
        let (zero, ways) = (zero(stands), self.known.ways);
        let tape = self.known.tapes[part.tape];
        let up = self.eye(Eye::Up).filter(|_| ways.up);
        let step = look.step - 1;
        if ways.up && up.is_none() && step == TAKE {
            look.step = TAKE;
            return Next::Ask(self.blind(Eye::Up, &Sought::Late));
        }
        match (step, sought) {
            (TAKE, _) => {
                let n = part.number + tape.thrown;
                if n >= tape.count {
                    look.step = TAKE;
                    // Whoever carries on has put more in.
                    self.known.tapes[part.tape].thrown = 0;
                    return Next::Ask(format!(
                        "Tape {} is empty, as {} of its parts could not be used. Fill it up again. It goes on with part {}.",
                        part.tape + 1,
                        tape.thrown,
                        part.number + 1
                    ));
                }
                // It is taken with the needle turned the other way. So over the camera that is always
                // as it was when it was looked at empty, however little round it is.
                let takes = -Self::needle(part, &tape);
                part.needle = 0.0;
                part.looks = 0;
                let [x, y] = [0, 1].map(|i| tape.at[i] + f64::from(n) * tape.step[i]);
                let z = tape.at[2] - zero[2];
                let mut lines = format!(
                    "G0 Z{safe:.3} F{fast:.0}\nG0 X{:.4} Y{:.4}{} F{fast:.0}\n{}G0 Z{:.3}\nG1 Z{z:.3} F{slow:.0}\n{}G1 Z{:.3} F{slow:.0}\n",
                    x - zero[0],
                    y - zero[1],
                    self.turned_to(takes),
                    self.pump(true),
                    (z + 1.0).min(ways.safe),
                    rest(ways.hold),
                    (z + 1.0).min(ways.safe),
                    safe = ways.safe,
                    fast = ways.fast,
                    slow = ways.slow,
                );
                let Some(up) = up else {
                    lines += &self.put(part, [0.0; 2], stands);
                    return Next::Over(lines);
                };
                lines += &self.over(stands, over_camera(&up, part.thick), Some(part.needle));
                lines += &rest(ways.settle.max(RESTS));
                Next::Go(lines)
            }
            (SEE, _) => {
                let Some(up) = up else {
                    look.step = TAKE;
                    return Next::Ask(self.blind(Eye::Up, &Sought::Late));
                };
                let most = f32::from(up.size[0].min(up.size[1])) * 0.9;
                let large = match tape.size {
                    // A little more than those before it.
                    Some([a, b]) => (up.dots(libm::hypotf(a, b)) * 1.35).min(most),
                    None => most,
                };
                Next::See(
                    Eye::Up,
                    Seek {
                        what: For::Thing(large),
                        near: Some(Place {
                            at: up.dot,
                            reach: up.dots(HANGS),
                        }),
                    },
                )
            }
            (SEEN, Some(Sought::There(found))) => {
                let Some(up) = up else {
                    look.step = TAKE;
                    return Next::Ask(self.blind(Eye::Up, &Sought::Late));
                };
                // How much further it should be turned.
                let is = f64::from(up.map.turn(found.turn));
                let more = within(part.turn - is, 45.0);
                let size = up.sizes(&found, is - part.turn);
                if !self.is_as_before(part.tape, size) || more.abs() > 30.0 {
                    return self.throw(part, look, stands);
                }
                let hangs = up.beside(Eye::Up, found.at);
                part.looks += 1;
                // The fewer dots there are of it, the less is known of how it is turned.
                let exact = 0.3 + 12.0 / f64::from(found.size[0].max(found.size[1]));
                if ways.turns && more.abs() > exact && part.looks < 4 {
                    // Turned, and looked at once more: it hangs beside the middle that it turns
                    // about, and nothing is quite round.
                    part.needle += more;
                    look.step = SEE;
                    return Next::Go(format!(
                        "G0 E{:.3} F{:.0}\n{}",
                        part.needle,
                        ways.fast,
                        rest(ways.settle.max(RESTS))
                    ));
                }
                Next::Over(self.put(part, hangs, stands))
            }
            // Nothing hangs there, or too much.
            (SEEN, Some(Sought::NotThere)) => self.throw(part, look, stands),
            // The camera was off. What an empty needle looks like it has to see again.
            (SEEN, Some(Sought::Forgotten)) => self.throw(part, look, stands),
            (SEEN, other) => {
                look.step = SEE;
                Next::Ask(self.blind(Eye::Up, &other.unwrap_or(Sought::Late)))
            }
            // It has been let go of, and the camera looks at the empty needle before the next try:
            // the light may have changed.
            (REMEMBER, _) => {
                let Some(up) = up else {
                    look.step = TAKE;
                    return Next::Ask(self.blind(Eye::Up, &Sought::Late));
                };
                Next::Go(format!(
                    "{}{}{}",
                    self.pump(false),
                    self.over(stands, over_camera(&up, ways.thick), Some(0.0)),
                    rest(RESTS)
                ))
            }
            (REMEMBERED, None) => {
                look.step = REMEMBERED;
                Next::See(
                    Eye::Up,
                    Seek {
                        what: For::Nothing,
                        near: None,
                    },
                )
            }
            (REMEMBERED, Some(Sought::Remembered)) => {
                look.step = TAKE;
                match part.bad >= BAD {
                    true => {
                        part.bad = 0;
                        Next::Ask(format!(
                            "{BAD} parts from tape {} in a row did not hang on the needle as they should. Look at the tape, the needle and its vacuum.",
                            part.tape + 1
                        ))
                    }
                    false => Next::Go(String::new()),
                }
            }
            (REMEMBERED, Some(other)) => {
                look.step = REMEMBERED;
                Next::Ask(self.blind(Eye::Up, &other))
            }
            _ => Next::Fail("It has lost its place".into()),
        }
    }

    /// Whether a part is as large as those before it from the same tape.
    fn is_as_before(&mut self, tape: usize, size: [f32; 2]) -> bool {
        let tape = &mut self.known.tapes[tape];
        let same = |a: [f32; 2]| {
            (0..2).all(|i| (a[i] - size[i]).abs() <= (0.2 * a[i].max(size[i])).max(0.15))
        };
        match tape.size {
            Some(known) if !same(known) => {
                // Two that are the same are right, and the first was not.
                if tape.other.is_some_and(same) {
                    (tape.size, tape.other) = (Some(size), None);
                    return true;
                }
                tape.other = Some(size);
                false
            }
            Some(_) => true,
            None => {
                tape.size = Some(size);
                true
            }
        }
    }

    /// Lets go of what cannot be used.
    fn throw(&mut self, part: &mut Part, look: &mut Look, stands: &Stands) -> Next {
        self.known.tapes[part.tape].thrown += 1;
        part.bad += 1;
        look.step = REMEMBER;
        if self.known.ways.waste.is_none() {
            return Next::Ask(format!(
                "What hangs on the needle is not as it should be, or nothing does. Take it off. Then the next one of tape {} is tried.",
                part.tape + 1
            ));
        }
        Next::Go(self.drop_it(stands))
    }

    fn drop_it(&self, stands: &Stands) -> String {
        let (zero, ways) = (zero(stands), &self.known.ways);
        let Some([x, y, z]) = ways.waste else {
            return self.pump(false);
        };
        let place = [x + zero[0], y + zero[1], z + zero[2]];
        let over = self.over(stands, place, None);
        let off = self.pump(false);
        over + &off + &rest(ways.settle.max(RESTS))
    }

    /// Puts it on. `hangs`: how far its middle is from the needle's.
    fn put(&self, part: &Part, hangs: Spot, stands: &Stands) -> String {
        let (zero, ways) = (zero(stands), &self.known.ways);
        let z = part.to[2] - zero[2] + part.thick - ways.press;
        format!(
            "G0 Z{safe:.3} F{fast:.0}\nG0 X{:.4} Y{:.4}{} F{fast:.0}\nG0 Z{:.3}\nG1 Z{z:.3} F{slow:.0}\n{}{}G1 Z{:.3} F{slow:.0}\nG0 Z{safe:.3} F{fast:.0}\n",
            part.to[0] - hangs[0] - zero[0],
            part.to[1] - hangs[1] - zero[1],
            self.turned_to(part.needle),
            (z + 1.0).min(ways.safe),
            self.pump(false),
            rest(ways.settle),
            (z + 1.0).min(ways.safe),
            safe = ways.safe,
            fast = ways.fast,
            slow = ways.slow,
        )
    }
}

/// Waits for so many milliseconds. In seconds, as mills count `P` in those and printers do not.
fn rest(ms: f64) -> String {
    format!("G4 S{:.3}\n", ms / 1000.0)
}

/// Where the needle is when the camera that looks up sees something sharp that is so thick.
fn over_camera(up: &Learned, thick: f64) -> [f64; 3] {
    let [x, y, z] = up.at.map(f64::from);
    [x, y, z + thick]
}

enum Marks {
    Next(Next),
    All,
    /// This one is not to be seen.
    Lost(usize),
}

impl Look {
    /// Begins with the marks once more.
    fn anew(&mut self) {
        self.seen.clear();
        (self.again, self.waits, self.step) = (false, false, 0);
    }
}

impl Learned {
    /// How large something is: first along the way that it is turned, as the board has it, and then
    /// across. `lean`: by how much it is off from that.
    fn sizes(&self, found: &Found, lean: f64) -> [f32; 2] {
        let [a, b] = found.size.map(|dots| dots * self.map.dot());
        // By how many quarters of a turn the side that was seen first is off.
        let quarters = (lean / 90.0 + if lean < 0.0 { -0.5 } else { 0.5 }) as i32;
        match quarters % 2 == 0 {
            true => [a, b],
            false => [b, a],
        }
    }
}

/// Where the job's zero is on the machine.
fn zero(stands: &Stands) -> [f64; 3] {
    [0, 1, 2].map(|i| stands.at[i] - stands.said[i])
}

// ---- Learning ----

/// How far to go first to see which way is which, in millimetres.
const LITTLE: f64 = 0.8;
/// How fast it goes meanwhile, in millimetres a minute.
const SLOWLY: f64 = 1200.0;
/// By how much it may be off for a camera to be of use, in millimetres.
const GOOD: f32 = 0.1;

/// The places to go to, one after the other, in shares of how far.
const ROUND: [Spot; 5] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];

impl Sights {
    fn at(stands: &Stands) -> [f64; 3] {
        [stands.at[0], stands.at[1], stands.at[2]]
    }

    /// Goes there in a straight line, and comes to rest.
    fn slowly(stands: &Stands, to: Spot, more: &str) -> String {
        let zero = zero(stands);
        format!(
            "G0 X{:.4} Y{:.4}{more} F{SLOWLY:.0}\n{}",
            to[0] - zero[0],
            to[1] - zero[1],
            rest(RESTS)
        )
    }

    fn whole(size: [u16; 2]) -> Seek {
        let [w, h] = size.map(f32::from);
        Seek {
            what: For::Thing(h.min(w) * 0.9),
            near: Some(Place {
                at: [(w - 1.0) / 2.0, (h - 1.0) / 2.0],
                reach: h.min(w) * 0.45,
            }),
        }
    }

    const REMEMBER: Seek = Seek {
        what: For::Nothing,
        near: None,
    };

    fn learn(&mut self, eye: Eye, learned: Learned) {
        if let Some(sight) = &mut self.all[eye as usize] {
            sight.learned = Some(learned);
            self.news = true;
        }
    }

    fn learns(
        &mut self,
        step: u16,
        learns: &mut Learns,
        look: &mut Look,
        sought: Option<Sought>,
        stands: &Stands,
    ) -> Next {
        /// How many sizes are tried, each by so much larger than the one before.
        const SIZES: u16 = 14;
        const MORE: f32 = 1.28;
        /// The places: three close to each other, five that are further apart. Then it turns.
        const PLACES: usize = 8;
        let (here, size, eye) = (Self::at(stands), look.size, learns.eye);
        let least = f32::from(size[0].min(size[1]));
        let middle = size.map(|n| f32::from(n.max(1) - 1) / 2.0);
        let nothing = "It sees no round mark near the middle of the picture. It has to be sharp, all of it to be seen, and darker or lighter than what is round it.";
        let found = match sought {
            Some(Sought::There(found)) => Some(found),
            Some(Sought::NotThere | Sought::Remembered) | None => None,
            Some(other) => return Next::Fail(self.blind(eye, &other)),
        };
        let see = |dots: f32, reach: f32| {
            let what = For::Round(dots);
            let near = Some(Place { at: middle, reach });
            Next::See(eye, Seek { what, near })
        };
        match step {
            0 => {
                look.at = here;
                let turn = if learns.turns { "G92 E0\n" } else { "" };
                return Next::Go(format!("G21\nG90\nM82\n{turn}{}", rest(RESTS)));
            }
            // How large its pictures are nobody knows before there is one.
            1 => return Next::See(eye, Self::REMEMBER),
            _ => {}
        }
        let step = step - 2;
        if step <= SIZES {
            // Nobody knows yet how many dots a millimetre is.
            let surer = |a: &Found| learns.best.is_none_or(|b| a.sure > b.sure);
            if let Some(found) = found.filter(surer) {
                learns.best = Some(found);
            }
            let wanted = (0..step).fold(12.0, |dots, _| dots * MORE);
            if step < SIZES && wanted < least * 0.7 {
                return see(wanted, least * 0.35);
            }
            let Some(best) = &learns.best else {
                return Next::Fail(nothing.into());
            };
            learns.dots = best.size[0];
            // On to the first place, once this is called again.
            look.step = SIZES + 4;
            return Next::Go(String::new());
        }
        let n = usize::from(step - SIZES - 2);
        if n % 2 == 1 {
            return see(learns.dots, least * 0.45);
        }
        let n = n / 2;
        if n > 0 {
            let Some(found) = found else {
                return Next::Fail(nothing.into());
            };
            match n <= PLACES {
                true => {
                    let at = [here[0] as f32, here[1] as f32];
                    learns.seen.push((at, found.at));
                }
                false => look.seen.push(found.at.map(f64::from)),
            }
        }
        let fit = |seen: &[hs_see::Seen]| Map::fit(seen).filter(|(map, ..)| map.is_sound());
        if n == 3 {
            // Now it is known which way is which, and how large everything is.
            let Some((map, zero, _)) = fit(&learns.seen) else {
                return Next::Fail(match eye {
                    Eye::Up => "What it sees does not go with the needle as it should. Does the mark hang on that, and does the camera look straight up?".into(),
                    Eye::Down => "What it sees does not move as a mark on the jig should. Does the camera look straight down?".into(),
                });
            };
            learns.dots = learns.wide as f32 / map.dot();
            learns.far = f64::from((least * 0.42 - learns.dots * 0.7) * map.dot()).min(8.0);
            if learns.far < 0.5 {
                return Next::Fail(
                    "The mark is too large for this camera, or the camera is too near.".into(),
                );
            }
            let [x, y] = map.go([middle[0] - zero[0], middle[1] - zero[1]]);
            look.at = [x.into(), y.into(), here[2]];
            learns.seen.clear();
        }
        let to = |[x, y]: Spot, far: f64| [look.at[0] + far * x, look.at[1] + far * y];
        match n {
            0..3 => {
                let by = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]][n];
                return Next::Go(Self::slowly(stands, to(by, LITTLE), ""));
            }
            3..PLACES => {
                return Next::Go(Self::slowly(stands, to(ROUND[n - 3], learns.far), ""));
            }
            _ => {}
        }
        let Some((map, zero, off)) = fit(&learns.seen) else {
            return Next::Fail("The camera does not look straight at it: things are not as large one way as the other.".into());
        };
        if off > GOOD {
            return Next::Fail(format!(
                "What it saw was up to {off:.2} mm off. Is everything fixed, and in focus?"
            ));
        }
        // Where the machine is when the mark is in the middle.
        let [x, y] = map.go([middle[0] - zero[0], middle[1] - zero[1]]);
        let place = [x.into(), y.into()];
        if learns.turns && n < PLACES + 4 {
            let turn = format!(" E{}", 90 * (n - PLACES));
            return Next::Go(Self::slowly(stands, place, &turn));
        }
        let mut learned = Learned {
            map,
            size,
            at: [x, y, here[2] as f32],
            dot: middle,
            off,
            turns: learns.turns,
            rough: eye == Eye::Up,
        };
        if learns.turns {
            // What it turns about is in the middle of where the mark was after each quarter.
            let axis = [0, 1].map(|i| look.seen.iter().map(|at| at[i]).sum::<f64>() / 4.0);
            let from = |at: &Spot| {
                map.go([0, 1].map(|i| (at[i] - axis[i]) as f32))
                    .map(f64::from)
            };
            let all: Vec<Spot> = look.seen.iter().map(from).collect();
            let (mut along, mut beside, mut out) = (0.0, 0.0, 0.0);
            for (a, b) in all.iter().zip(all.iter().skip(1)) {
                along += a[0] * b[0] + a[1] * b[1];
                beside += a[0] * b[1] - a[1] * b[0];
                out += far(*a, [0.0; 2]) / 3.0;
            }
            if out < 0.3 {
                return Next::Fail("The mark hangs too exactly in the middle to see which way the needle turns. Hang it a millimetre beside that.".into());
            }
            let turn = libm::atan2(beside, along).to_degrees();
            if libm::fabs(turn - 90.0) > 4.0 {
                return Next::Fail(format!(
                    "The needle should have turned by 90° against the clock, as seen from above, and turned by {turn:.0}°. Look at its motor in the settings."
                ));
            }
            learned.dot = axis.map(|v| v as f32);
            learned.rough = false;
        }
        if eye == Eye::Down {
            let at = learns.touched;
            learned.at = [at[0] as f32 - x, at[1] as f32 - y, (here[2] - at[2]) as f32];
            // That one goes by this one.
            let up = self.all[Eye::Up as usize].as_mut();
            if let Some(up) = up.and_then(|sight| sight.learned.as_mut()) {
                up.rough |= !up.turns;
            }
        }
        self.learn(eye, learned);
        let turn = if learns.turns { " E0" } else { "" };
        Next::Over(Self::slowly(stands, place, turn))
    }

    fn learns_exact(
        &mut self,
        step: u16,
        thick: f64,
        spot: &mut [f64; 3],
        hangs: &mut Spot,
        sought: Option<Sought>,
        stands: &Stands,
    ) -> Next {
        let learned = |eye: Eye| self.all[eye as usize].as_ref()?.learned;
        let (Some(up), Some(down)) = (learned(Eye::Up), learned(Eye::Down)) else {
            return Next::Fail("Both cameras have to know the machine first.".into());
        };
        let zero = zero(stands);
        let found = match sought {
            Some(Sought::There(found)) => Some(found),
            Some(Sought::Remembered) | None => None,
            Some(Sought::NotThere) if step < 7 => {
                return Next::Fail("It did not see a part on the needle. Does the needle touch it, and does its vacuum work?".into());
            }
            Some(Sought::NotThere) => {
                return Next::Fail("It did not see the part that it has put down.".into());
            }
            Some(other) => {
                let eye = if step < 7 { Eye::Up } else { Eye::Down };
                return Next::Fail(self.blind(eye, &other));
            }
        };
        // From one place to the other high enough that nothing is in the way.
        let over = |[x, y, z]: [f64; 3]| {
            let high = (spot[2] + 15.0)
                .max(f64::from(up.at[2]) + thick)
                .max(spot[2] + f64::from(down.at[2]))
                .min(f64::from(stands.reach[1][2]));
            format!(
                "G0 Z{:.3} F{SLOWLY:.0}\nG0 X{:.4} Y{:.4} F{:.0}\nG0 Z{:.3} F{SLOWLY:.0}\n{}",
                high - zero[2],
                x - zero[0],
                y - zero[1],
                2.0 * SLOWLY,
                z - zero[2],
                rest(2.0 * RESTS),
            )
        };
        let looks = [
            spot[0] - f64::from(down.at[0]),
            spot[1] - f64::from(down.at[1]),
            spot[2] + f64::from(down.at[2]),
        ];
        let above = over_camera(&up, thick);
        match step {
            0 => {
                *spot = Self::at(stands);
                Next::Go("G21\nG90\nM82\nSET_PIN PIN=vacuum VALUE=0\n".into())
            }
            1 => Next::Go(over(above)),
            2 => Next::See(Eye::Up, Self::REMEMBER),
            3 => Next::Go(format!(
                "SET_PIN PIN=vacuum VALUE=1\n{}{}",
                over(*spot),
                over(above)
            )),
            4 => Next::See(Eye::Up, Self::whole(up.size)),
            5 => {
                let Some(found) = found else {
                    return Next::Fail("It did not see a part on the needle.".into());
                };
                *hangs = up.beside(Eye::Up, found.at);
                Next::Go(over(looks))
            }
            6 => Next::See(Eye::Down, Self::REMEMBER),
            7 => Next::Go(format!(
                "{}SET_PIN PIN=vacuum VALUE=0\nG4 S0.8\n{}",
                over(*spot),
                over(looks)
            )),
            8 => Next::See(Eye::Down, Self::whole(down.size)),
            _ => {
                let Some(found) = found else {
                    return Next::Fail("It did not see the part that it has put down.".into());
                };
                let off = down.beside(Eye::Down, found.at);
                // Where it lies, and where the camera thinks that it does.
                let by = [0, 1].map(|i| (hangs[i] - off[i]) as f32);
                if up.turns && libm::hypotf(by[0], by[1]) > 2.0 {
                    return Next::Fail(format!(
                        "It lies {:.1} mm beside where it should. Did it slip, or stick to the needle?",
                        libm::hypotf(by[0], by[1])
                    ));
                }
                if up.turns {
                    let at = [down.at[0] + by[0], down.at[1] + by[1], down.at[2]];
                    self.learn(Eye::Down, Learned { at, ..down });
                } else if let Some(by) = up.map.back(by) {
                    let dot = [up.dot[0] + by[0], up.dot[1] + by[1]];
                    let rough = false;
                    self.learn(Eye::Up, Learned { dot, rough, ..up });
                }
                Next::Over(String::new())
            }
        }
    }
}

/// What cannot be right, for whoever reads it from what was kept.
pub(crate) fn sound(learned: &Learned) -> bool {
    let all = learned.at.iter().chain(&learned.dot).chain([&learned.off]);
    let sound = all.copied().all(|v| v.is_finite() && v.abs() < 1e5);
    sound && learned.map.is_sound() && learned.size.iter().all(|n| (100..=8000).contains(n))
}

// ---- In the shop ----

/// Which of a machine's looks a number is of: the machine's own number is in front of it.
const EACH: u32 = 1 << 24;

impl<F: Files> Shop<F> {
    /// What a camera is to look for now, if anything: in a picture that it takes from now on.
    pub fn seeks(&self) -> Option<Seeks> {
        self.stations.iter().find_map(|station| {
            let (number, eye, seek) = station.sights.look.as_ref()?.seeks?;
            let sight = station.sights.all[eye as usize].as_ref()?;
            Some(Seeks {
                by: sight.by.clone(),
                number: u32::from(station.no) * EACH + number,
                seek,
            })
        })
    }

    /// What came of that, by its number, and how large the picture was.
    pub fn sought(&mut self, number: u32, sought: Sought, size: [u16; 2]) {
        let mut stations = self.stations.iter_mut();
        if let Some(station) = stations.find(|s| u32::from(s.no) == number / EACH) {
            station.sights.sought(number % EACH, sought, size);
        }
    }

    /// The other devices that are cameras of this one.
    pub fn looks_at(&self) -> Vec<Member> {
        let sights = self
            .stations
            .iter()
            .flat_map(|s| s.sights.all.iter().flatten());
        let mut all: Vec<Member> = sights
            .filter_map(|sight| match &sight.by {
                By::Device(camera, _) => Some(*camera),
                By::Usb => None,
            })
            .chain(self.looks_through())
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// A machine's cameras: the one that looks up, and the one that looks down.
    pub fn sights(&self, i: usize) -> Option<&[Option<Sight>; 2]> {
        Some(&self.stations.get(i)?.sights.all)
    }

    /// What a machine's cameras do not see that they should, in words for people.
    pub fn blind(&self, i: usize) -> Option<&str> {
        self.stations.get(i)?.sights.says.as_deref()
    }

    /// Whether a machine finds its way by the webcam that is plugged in here.
    pub fn looks_at_usb(&self) -> bool {
        let mut sights = self
            .stations
            .iter()
            .flat_map(|s| s.sights.all.iter().flatten());
        sights.any(|sight| sight.by == By::Usb)
    }

    /// The webcam that is plugged in here, if the app is to show what that sees: of another device
    /// that shows itself.
    pub fn shows(&self) -> Option<Camera> {
        let own = self.looks_through().is_none() || self.looks_at_usb();
        self.usb.filter(|_| own)
    }

    /// Says how the webcam stands that is plugged in here, or can be.
    pub fn set_usb(&mut self, camera: Option<Camera>) {
        self.usb = camera;
        self.set_sight(
            &|by| *by == By::Usb,
            camera.map_or(Sees::Nothing, Sees::Well),
        );
    }

    pub(crate) fn set_sight(&mut self, is: &dyn Fn(&By) -> bool, sees: Sees) {
        let mut changed = false;
        for station in &mut self.stations {
            for sight in station.sights.all.iter_mut().flatten() {
                if is(&sight.by) {
                    changed |= core::mem::replace(&mut sight.sees, sees) != sees;
                }
            }
        }
        if changed {
            self.news();
        }
    }

    /// Something about one of a machine's cameras: `Sight` in `proto/shop.proto`. `None` if it
    /// makes no sense.
    pub(crate) fn sight(
        &mut self,
        sight: w::Sight,
        drives: &mut [&mut dyn Drive],
    ) -> Option<Result<(), &'static str>> {
        use w::SightWhat as What;
        let i = sight.machine as usize;
        let eye = match sight.eye {
            0 => Eye::Up,
            1 => Eye::Down,
            _ => return None,
        };
        let station = self.stations.get_mut(i)?;
        let drive = &mut **drives.get_mut(i)?;
        let status = drive.status();
        let sights = &mut station.sights;
        if sights.is_at_it() || matches!(station.work, Work::Making(_)) {
            return Some(Err("busy"));
        }
        let sound = |mm: f32, most: f32| (0.01..=most).contains(&mm).then_some(f64::from(mm));
        sights.says = None;
        let begins = match sight.what? {
            What::Is(through) => {
                let by = match through.camera.is_empty() {
                    true => By::Usb,
                    false => {
                        let (camera, name) = wire::through(through)?;
                        By::Device(camera, name)
                    }
                };
                let sees = match by {
                    By::Usb => self.usb.map_or(Sees::Nothing, Sees::Well),
                    By::Device(..) => Sees::Begins,
                };
                sights.all[eye as usize] = Some(Sight {
                    by,
                    learned: None,
                    sees,
                });
                false
            }
            What::None => {
                sights.all[eye as usize] = None;
                false
            }
            What::Touches => {
                if status.homed != [true; 3] || status.state != State::Idle {
                    return Some(Err("not homed"));
                }
                sights.touched = Some(status.position.map(f64::from));
                false
            }
            What::Learn(_) | What::Exact(_) if status.homed != [true; 3] => {
                return Some(Err("not homed"));
            }
            What::Learn(size) => {
                if !sights.all[eye as usize].as_ref().is_some_and(Sight::works) {
                    return Some(Err("no picture"));
                }
                if !sights.learn_by(eye, sound(size, 20.0)?, station.config.turns) {
                    return Some(Err("not touched"));
                }
                true
            }
            What::Exact(thick) => {
                let mut things = station.config.things.iter();
                let pump = things.any(|thing| thing.name == "output_pin vacuum");
                if !pump || !sights.learn_exact(sound(thick, 20.0)?) {
                    return Some(Err("cannot"));
                }
                true
            }
        };
        if begins && let Err(why) = drive.command(Command::Look) {
            sights.look = None;
            return Some(Err(match why {
                Refusal::Busy => "busy",
                Refusal::Unmeasured => "not measured",
                _ => "cannot",
            }));
        }
        station.config.can.eyes = station.sights.eyes();
        self.changed();
        Some(Ok(()))
    }

    /// Works out what a line of a job comes to that has to do with a camera.
    pub(crate) fn see_to_sights(&mut self, i: usize, drive: &mut dyn Drive) {
        /// It may be a moment until it asks.
        const PATIENCE: u32 = 2000;
        let now = self.now;
        let sights = &mut self.stations[i].sights;
        let (stood, said) = (sights.is_at_it(), sights.says.clone());
        for _ in 0..8 {
            let Some(ask) = drive.asks() else {
                // Somebody has stopped it.
                let rests = matches!(drive.status().state, State::Idle | State::Stopped(_));
                match rests && sights.is_at_it() {
                    true => {
                        let since = *sights.idle.get_or_insert(now);
                        if now.wrapping_sub(since) > PATIENCE {
                            sights.look = None;
                        }
                    }
                    false => sights.idle = None,
                }
                break;
            };
            sights.idle = None;
            let comes = match ask.call().filter(|_| sights.asked != Some(ask.id)) {
                Some(line)
                    if hs_cnc::command(line)
                        .get(..4)
                        .is_some_and(|name| name.eq_ignore_ascii_case(b"SEE_")) =>
                {
                    match sights.call(line, &ask.stands) {
                        Ok(()) => sights.go_on(&ask.stands),
                        Err(why) => {
                            sights.says = Some(why.clone());
                            Comes::Wrong(why)
                        }
                    }
                }
                // A macro of the machine's.
                Some(line) if !line.is_empty() => {
                    sights.look = None;
                    break;
                }
                _ if !sights.is_at_it() => break,
                _ => sights.go_on(&ask.stands),
            };
            sights.asked = Some(ask.id);
            match comes {
                Comes::Waits => break,
                Comes::Lines(lines, is_last) => {
                    drive.answer(ask.id, Answer::Lines(lines.as_bytes(), is_last));
                }
                Comes::Wrong(why) => {
                    drive.answer(ask.id, Answer::Wrong);
                    self.stations[i].said = Some(why);
                    break;
                }
            }
        }
        let station = &mut self.stations[i];
        let sights = &mut station.sights;
        let news = core::mem::take(&mut sights.news);
        if news || stood != sights.is_at_it() || said != sights.says {
            station.config.can.eyes = sights.eyes();
            self.changed();
        }
    }
}
