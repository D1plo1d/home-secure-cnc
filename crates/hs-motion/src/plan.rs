// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2025  Kevin O'Connor <kevin@koconnor.net>
//
// How fast a corner may be taken, what limits a move, and how the speeds of the moves
// queued are worked out are Klipper's, from klippy/toolhead.py, klippy/kinematics/cartesian.py
// and klippy/kinematics/extruder.py (https://www.klipper3d.org), rewritten in Rust for single
// precision and for settling one move at a time. `tools/klipper` checks that the steps
// that come out are Klipper's.

use crate::kinds::MIDDLE;
use crate::own::{Along, Plans};
use crate::room::Room;
use crate::{AXES, E, Round, SAMPLE_HZ, Segment, Swing, TICK_HZ, UNITS_PER_MM, units};
use libm::{fabsf, sqrtf};

/// The longest piece a move is cut into, in seconds. It keeps time and
/// distance within a piece exact enough for single-precision arithmetic.
///
/// It is also how long a hold can take to be noticed.
const PIECE: f32 = 0.1;
/// No move is shorter than this, in seconds, so that a sample of the renderer
/// never has more than a few to step over.
const SHORTEST: f32 = 0.25 / SAMPLE_HZ as f32;
/// How hard anything speeds up that nobody has said anything of, in mm/s²: at once.
const HARDEST: f32 = 1e8;
/// Moves shorter than this, in millimetres, are joined to the next one.
const TINY: f32 = 0.01;
/// The furthest that any axis goes, in millimetres: a belt's in one job. Beyond it,
/// a number of single precision is not exact enough.
const LONGEST: f32 = 16_000.0;
/// The fastest a limit may allow, mm/s.
pub const FASTEST: f32 = 2000.0;

/// The largest [`Limits::cruise_ratio`].
const MOST_CRUISE: f32 = 0.95;
/// The most pressure advance, in millimetres for each mm/s.
pub(crate) const MOST_ADVANCE: f32 = 2.0;

/// What a laser does along a move. With the head at rest there is no beam, whatever a move
/// said: there is nothing here to ask for one with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Beam {
    /// Nothing.
    #[default]
    Off,
    /// This share of its full power, from 0 to 1, however fast the head goes.
    Steady(f32),
    /// This share, from 0 to 1, at this speed in mm/s, and in proportion at any other: every
    /// millimetre gets the same, also where the head slows down for a corner.
    Even(f32, f32),
}

impl Beam {
    fn is_sense(self) -> bool {
        let share = |share: f32| (0.0..=1.0).contains(&share);
        match self {
            Self::Off => true,
            Self::Steady(power) => share(power),
            Self::Even(power, at) => share(power) && at > 0.0 && at.is_finite(),
        }
    }

    /// Its power at rest, and how much more for every mm/s.
    fn line(self) -> [f32; 2] {
        match self {
            Self::Off => [0.0; 2],
            Self::Steady(power) => [power, 0.0],
            Self::Even(power, at) => [0.0, power / at],
        }
    }
}

/// A straight move to queue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    /// Where X, Y and Z end up, in millimetres.
    pub to: [f32; 3],
    /// How much filament to push (or pull back, if negative), in millimetres.
    pub extrude: f32,
    /// Speed along the line, mm/s; of the filament if nothing else moves.
    pub speed: f32,
    /// What a laser does on the way.
    pub beam: Beam,
    /// Anything at all, to tell where the machine has got to: see
    /// [`Engine::mark`](crate::Engine::mark).
    pub mark: u32,
}

/// What the machine may do. Nothing a program queues gets past these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Fastest the head may go, mm/s.
    pub speed: f32,
    /// Hardest it may accelerate, mm/s².
    pub accel: f32,
    /// Fastest each axis may go, mm/s. That of the extruder counts where it works alone
    /// or pulls back, as with Klipper; see [`Self::feed`] for the rest.
    pub axis_speed: [f32; AXES],
    /// Hardest each axis may accelerate, mm/s². The extruder's as in
    /// [`Self::axis_speed`].
    pub axis_accel: [f32; AXES],
    /// Fastest filament may go in while the head goes across, mm/s: as fast as its motor
    /// can be stepped.
    pub feed: f32,
    /// Speed at which to take a right-angled corner, mm/s.
    pub corner_speed: f32,
    /// The share of a move that should be spent at an even speed, from 0 to
    /// 0.95. It keeps short zigzags from being all jerking to and fro.
    pub cruise_ratio: f32,
    /// Largest sudden change of the extruder's speed at a corner, mm/s.
    pub extruder_jump: f32,
    /// Lowest X, Y and Z, in millimetres.
    pub min: [f32; 3],
    /// Highest X, Y and Z, in millimetres.
    pub max: [f32; 3],
    /// A machine that gets less far than that in the corners.
    pub round: Option<Round>,
    /// A bed that turns under the head.
    pub swing: Option<Swing>,
}

impl Limits {
    fn inside(&self, to: [f32; 3]) -> bool {
        // Written so that something that is not a number is outside.
        (0..3).all(|i| to[i] >= self.min[i] && to[i] <= self.max[i])
            && self.round.is_none_or(|round| round.reaches(to))
    }

    /// Whether every limit is a number that makes sense.
    pub fn valid(&self) -> bool {
        let speed = |v: f32| v > 0.0 && v <= FASTEST;
        let accel = |a: f32| a > 0.0 && a <= 200_000.0;
        speed(self.speed)
            && accel(self.accel)
            && self.axis_speed.iter().all(|&v| speed(v))
            && self.axis_accel.iter().all(|&a| accel(a))
            && speed(self.feed)
            && (0.0..=FASTEST).contains(&self.corner_speed)
            && (0.0..=MOST_CRUISE).contains(&self.cruise_ratio)
            && (0.0..=FASTEST).contains(&self.extruder_jump)
            && (0..3).all(|i| self.min[i] <= self.max[i])
            && self.min.iter().all(|p| fabsf(*p) <= 2000.0)
            && self.max[..2].iter().all(|p| fabsf(*p) <= 2000.0)
            // A belt goes on and on.
            && fabsf(self.max[2]) <= LONGEST
    }
}

impl Limits {
    /// How moves are planned before a program says otherwise, without pressure advance.
    pub(crate) fn pace(&self) -> Pace {
        Pace {
            speed: self.speed,
            accel: self.accel,
            corner_speed: self.corner_speed,
            cruise_ratio: self.cruise_ratio,
            advance: 0.0,
        }
    }
}

/// What a program may change about how the moves after it are planned, within the
/// [`Limits`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    /// As in [`Limits`], and no more than there.
    pub speed: f32,
    /// As in [`Limits`], and no more than there.
    pub accel: f32,
    /// As in [`Limits`].
    pub corner_speed: f32,
    /// As in [`Limits`].
    pub cruise_ratio: f32,
    /// Pressure advance: how much filament to be ahead by, in millimetres for each mm/s
    /// that it moves.
    pub advance: f32,
}

/// Why a move was not queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The queue is full: offer it again when some of it has been used.
    Full,
    /// A number in it is not one, or is absurd, or the speed is not above zero.
    Nonsense,
    /// It ends outside the machine.
    OutOfBounds,
}

/// Nearer than this to the middle of a bed that turns no line goes, in millimetres.
const CLOSE: f64 = 0.01;
/// How near a line comes to it before it is cut, and where.
const RINGS: [f64; 6] = [5.0, 1.7, 0.6, 0.2, 0.06, 0.02];
/// How many cuts that may be.
const CUTS: usize = 2 * RINGS.len() + 1;

#[doc(hidden)]
/// A queued move. Speeds are kept squared, as `v² = u² + 2as` wants them.
#[derive(Clone, Copy, Debug)]
pub struct Queued {
    mark: u32,
    start: [i64; AXES],
    direction: [f32; AXES],
    length: f32,
    /// As in [`Segment`].
    advance: f32,
    /// As in [`Segment`].
    beam: [f32; 2],
    accel: f32,
    /// The acceleration of the gentler plan (`cruise_ratio`).
    gentle: f32,
    /// Fastest it may go.
    top2: f32,
    /// Fastest it can be entered, by the shape of the corner and what comes before.
    most2: f32,
    /// The same in the gentler plan.
    gentle_most2: f32,
    /// Fastest it may be entered and still stop by the end of the queue.
    entry2: f32,
    /// How fast it is to go. Less than nothing if it only slows down: then as the one
    /// before it.
    cruise2: f32,
}

/// Zeros, so that many of them take no room in a program's file.
pub(crate) const EMPTY: Queued = Queued {
    mark: 0,
    start: [0; AXES],
    direction: [0.0; AXES],
    length: 0.0,
    advance: 0.0,
    beam: [0.0; 2],
    accel: 0.0,
    gentle: 0.0,
    top2: 0.0,
    most2: 0.0,
    gentle_most2: 0.0,
    entry2: 0.0,
    cruise2: 0.0,
};

/// As [`Queued::cruise2`] of a move that only slows down.
const AS_BEFORE: f32 = -1.0;

/// The move being cut into segments.
#[derive(Clone, Copy, Debug)]
struct Active {
    of: Queued,
    /// Speeding up, even speed, slowing down: seconds left and acceleration.
    phases: [(f32, f32); 3],
    phase: usize,
    speed: f32,
    along: f32,
    ends_moving: bool,
    /// Slowing down for a hold already.
    braking: bool,
}

/// Looks ahead over up to `N` queued moves and plans how fast to take them.
///
/// The plan always ends at rest, and only the oldest move is ever settled, as
/// late as the caller can leave it. So the queue may run dry at any moment and
/// the machine still comes to a proper stop.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Planner<const N: usize> {
    limits: Limits,
    /// What counts for the moves that are queued next.
    pace: Pace,
    /// How fast the move queued last could take a right angle at its acceleration, squared.
    square2: f32,
    /// `N` of them.
    queue: Room<Queued>,
    head: usize,
    len: usize,
    /// Whether moves were queued since the last look ahead.
    stale: bool,
    /// Where the queue ends.
    end: [f64; 3],
    end_units: [i64; AXES],
    /// A move too short to queue by itself, and exactly where to.
    leftover: Option<(Move, [f64; 3])>,
    /// Speed at the start of the queue, squared, as settled.
    speed2: f32,
    /// How fast the move settled last goes, squared.
    cruise2: f32,
    active: Option<Active>,
    held: bool,
    /// Motors that go neither by the head nor by the filament.
    pub(crate) own: Room<Plans>,
    /// Whether any move that is queued has something for them.
    carries: bool,
}

impl<const N: usize> Planner<N> {
    /// A planner for a machine at rest at `position`. `None` if the limits
    /// make no sense or the position is outside them.
    #[cfg(not(feature = "lent"))]
    pub fn new(limits: Limits, position: [f32; 3]) -> Option<Self> {
        let room = crate::Rooms::new(N).queue;
        let own = Room::default();
        Self::is_sound(&limits, position).then(|| Self::with(room, own, limits, position))
    }

    /// Whether the limits make sense and the position is inside them.
    pub(crate) fn is_sound(limits: &Limits, position: [f32; 3]) -> bool {
        limits.valid() && limits.inside(position)
    }

    /// The same in `queue`, which has to have room for `N`. What it is told has to be
    /// [sound](Self::is_sound).
    pub(crate) fn with(
        queue: Room<Queued>,
        own: Room<Plans>,
        limits: Limits,
        position: [f32; 3],
    ) -> Self {
        const { assert!(N >= 3, "looking ahead takes at least two moves") };
        assert!(queue.len() == N, "as much room as it takes");
        Self {
            limits,
            pace: limits.pace(),
            square2: 0.0,
            queue,
            head: 0,
            len: 0,
            stale: false,
            end: position.map(f64::from),
            end_units: [
                units(position[0]),
                units(position[1]),
                units(position[2]),
                0,
            ],
            leftover: None,
            speed2: 0.0,
            cruise2: 0.0,
            active: None,
            held: false,
            own,
            carries: false,
        }
    }

    /// Lets go of its room. It is of no use after that.
    pub(crate) fn take_room(&mut self) -> Room<Queued> {
        core::mem::take(&mut self.queue)
    }

    /// The same of what is for motors that go by themselves.
    pub(crate) fn take_own(&mut self) -> Room<Plans> {
        core::mem::take(&mut self.own)
    }

    /// What counts for the moves queued next.
    pub fn pace(&self) -> Pace {
        self.pace
    }

    /// Changes how the moves queued from now on are planned. Nothing gets past the
    /// [`Limits`], and what is not a sensible number stays as it was.
    pub fn set_pace(&mut self, pace: Pace) {
        let limits = &self.limits;
        let now = &mut self.pace;
        if pace.speed > 0.0 {
            now.speed = pace.speed.min(limits.speed);
        }
        if pace.accel > 0.0 {
            now.accel = pace.accel.min(limits.accel);
        }
        if (0.0..=FASTEST).contains(&pace.corner_speed) {
            now.corner_speed = pace.corner_speed;
        }
        if (0.0..1.0).contains(&pace.cruise_ratio) {
            now.cruise_ratio = pace.cruise_ratio.min(MOST_CRUISE);
        }
        if (0.0..=MOST_ADVANCE).contains(&pace.advance) {
            now.advance = pace.advance;
        }
    }

    /// See [`Engine::set_limits`](crate::Engine::set_limits).
    pub(crate) fn set_limits(&mut self, limits: &Limits) -> bool {
        if !limits.valid() {
            return false;
        }
        self.limits = *limits;
        self.set_pace(self.pace);
        true
    }

    /// Where the machine is going to end up, in millimetres.
    pub fn end(&self) -> [f32; 3] {
        self.exact_end().map(|at| at as f32)
    }

    /// The same as it was given to [`Self::push_exactly`]. Far from zero, single precision
    /// is not enough to tell the direction of very short moves as well as a file does.
    pub fn exact_end(&self) -> [f64; 3] {
        self.leftover.map_or(self.end, |(_, to)| to)
    }

    /// How much filament will have gone in by then, in millimetres.
    pub fn end_of_filament(&self) -> f64 {
        self.end_units[E] as f64 / f64::from(UNITS_PER_MM)
    }

    /// Whether everything queued has been handed out.
    pub fn is_empty(&self) -> bool {
        self.len == 0 && self.active.is_none() && self.leftover.is_none()
    }

    /// Whether [`Self::push`] would refuse a move for want of room.
    pub fn is_full(&self) -> bool {
        // One place is kept for what a hold leaves of a move.
        // A line past the middle of a bed that turns becomes several.
        let more = if self.limits.swing.is_some() { CUTS } else { 0 };
        self.len + 1 + more >= N
    }

    /// Whether there is more motion in the queue than that, in seconds. It only looks when there
    /// is a multiple of eight, as it takes about as long as reading a line does.
    pub fn has_enough(&self, seconds: f32) -> bool {
        self.len.is_multiple_of(8) && self.queued_seconds() > seconds
    }

    /// Seconds of motion in the queue, at the least.
    pub fn queued_seconds(&self) -> f32 {
        (0..self.len)
            .map(|i| self.queue[(self.head + i) % N])
            .map(|m| m.length / sqrtf(m.top2))
            .sum()
    }

    fn inside(&self, to: [f32; 3]) -> bool {
        self.limits.inside(to)
    }

    /// The same for the next move. An axis that stays may be a hair past its end, where its switch closed.
    fn may_go(&self, to: [f32; 3]) -> bool {
        let limits = &self.limits;
        let end = self.end();
        let stays = |i: usize| to[i] == end[i];
        let to = [0, 1, 2].map(|i| match stays(i) {
            true => to[i].clamp(limits.min[i], limits.max[i]),
            false => to[i],
        });
        (0..3).all(stays) || self.inside(to)
    }

    /// Whether a move may end there.
    pub(crate) fn reaches(&self, to: [f32; 3]) -> bool {
        self.inside(to)
    }

    /// The place nearest to one that a move may end at.
    pub(crate) fn nearest(&self, to: [f32; 3]) -> [f32; 3] {
        let limits = &self.limits;
        let to = [0, 1, 2].map(|i| to[i].clamp(limits.min[i], limits.max[i]));
        limits.round.map_or(to, |round| round.nearest(to))
    }

    /// Queues a move after the others, to exactly there instead of [`Move::to`].
    pub fn push_exactly(&mut self, wanted: Move, to: [f64; 3]) -> Result<(), Refused> {
        let wanted = Move {
            to: to.map(|to| to as f32),
            ..wanted
        };
        if Self::is_sense(&wanted) && !self.may_go(wanted.to) {
            return Err(Refused::OutOfBounds);
        }
        self.push_there(wanted, to)
    }

    /// Queues a move after the others.
    pub fn push(&mut self, wanted: Move) -> Result<(), Refused> {
        if Self::is_sense(&wanted) && !self.may_go(wanted.to) {
            return Err(Refused::OutOfBounds);
        }
        self.push_anywhere(wanted)
    }

    /// Queues a move that may end outside the machine, for finding out where
    /// the machine is. It has to stay within reason all the same.
    pub fn push_anywhere(&mut self, wanted: Move) -> Result<(), Refused> {
        // An axis that stays where it is does so exactly.
        let end = self.exact_end();
        let to = [0, 1, 2].map(|i| match wanted.to[i] == end[i] as f32 {
            true => end[i],
            false => f64::from(wanted.to[i]),
        });
        self.push_there(wanted, to)
    }

    fn push_there(&mut self, mut wanted: Move, to: [f64; 3]) -> Result<(), Refused> {
        if !Self::is_sense(&wanted) {
            return Err(Refused::Nonsense);
        }
        if self.is_full() {
            return Err(Refused::Full);
        }
        if let Some((short, _)) = self.leftover {
            wanted.extrude += short.extrude;
        }
        if self.is_tiny(to, wanted.extrude) && !self.has_more() {
            self.leftover = Some((wanted, to));
            return Ok(());
        }
        self.leftover = None;
        match self.limits.swing {
            Some(swing) if (0..2).any(|i| to[i] != self.end[i]) => self.pass(swing, wanted, to),
            _ => self.queue(wanted, to, None),
        }
        Ok(())
    }

    /// Queues a line on a bed that turns. Near its middle the bed has to turn fast for how little
    /// the head moves, so a line that comes near it goes slower the nearer it is, piece by piece;
    /// with Klipper all of it is as slow as where it is nearest. In the very middle the bed would
    /// have to be somewhere else at once: a line never goes through that, but past it, by less
    /// than anybody sees.
    #[inline(never)]
    fn pass(&mut self, swing: Swing, wanted: Move, to: [f64; 3]) {
        let from = self.end;
        let far = |at: [f64; 3]| libm::hypot(at[0], at[1]);
        // It begins there only while it looks for its place.
        if far(from) < f64::from(MIDDLE) {
            return self.queue(wanted, to, None);
        }
        // What stands in the middle stops short of it.
        let (mut end, mut rest) = (to, None);
        if far(to) < CLOSE {
            if far(from) < 1.5 * CLOSE {
                self.leftover = Some((wanted, to));
                return;
            }
            let back = CLOSE / far(from);
            (end[0], end[1]) = (from[0] * back, from[1] * back);
            rest = Some((
                Move {
                    extrude: 0.0,
                    ..wanted
                },
                to,
            ));
        }
        let way = [0, 1, 2].map(|i| end[i] - from[i]);
        let flat = libm::hypot(way[0], way[1]);
        let one = [way[0] / flat, way[1] / flat];
        // How far along the line the middle is passed, and by how much.
        let past = -(from[0] * one[0] + from[1] * one[1]);
        let by = from[0] * one[1] - from[1] * one[0];
        let least = libm::fabs(by);
        let mut cuts = [flat; CUTS];
        let mut count = 0;
        let mut cut = |at: f64| {
            if at > 1e-4 && at < flat - 1e-4 {
                cuts[count] = at;
                count += 1;
            }
        };
        if least < RINGS[0] {
            for ring in RINGS {
                if ring > least {
                    let half = libm::sqrt(ring * ring - least * least);
                    cut(past - half);
                    cut(past + half);
                }
            }
            cut(past);
        }
        if count == 0 {
            self.queue(wanted, end, None);
            self.leftover = rest;
            return;
        }
        cuts[..count].sort_unstable_by(f64::total_cmp);
        let mut before = 0.0;
        for i in 0..=count {
            let at = if i == count { flat } else { cuts[i] };
            let share = at / flat;
            let mut piece = [0, 1, 2].map(|i| from[i] + way[i] * share);
            let nearest = libm::hypot(least, (past - past.clamp(before, at)).abs());
            let least = least.max(CLOSE);
            if at == past && nearest < CLOSE {
                // Beside it instead, on the side that it is on already.
                let side = if by < 0.0 { -CLOSE } else { CLOSE };
                (piece[0], piece[1]) = (side * one[1], -side * one[0]);
            }
            let nearest = nearest.max(CLOSE);
            // The bed turns by so much for each millimetre there.
            let top = f64::from(swing.0) * nearest * nearest / least;
            let wanted = Move {
                extrude: wanted.extrude * ((at - before) / flat) as f32,
                ..wanted
            };
            self.queue(
                Move {
                    to: piece.map(|to| to as f32),
                    ..wanted
                },
                if i == count { end } else { piece },
                Some(top as f32),
            );
            before = at;
        }
        self.leftover = rest;
    }

    fn is_sense(wanted: &Move) -> bool {
        wanted.to[..2].iter().all(|&p| fabsf(p) <= 4_000.0)
            && fabsf(wanted.to[2]) <= LONGEST + 1000.0
            && fabsf(wanted.extrude) <= 1000.0
            && wanted.speed > 0.0
            && wanted.speed.is_finite()
            && wanted.beam.is_sense()
    }

    fn is_tiny(&self, to: [f64; 3], extrude: f32) -> bool {
        (0..3).all(|i| fabsf((to[i] - self.end[i]) as f32) < TINY / 2.0)
            && fabsf(extrude) < TINY / 2.0
    }

    /// `turns`: how fast it may go for the bed's sake, if that is known already.
    fn queue(&mut self, wanted: Move, to: [f64; 3], turns: Option<f32>) {
        let mut travel = [0.0; AXES];
        for i in 0..3 {
            travel[i] = (to[i] - self.end[i]) as f32;
        }
        travel[E] = wanted.extrude;
        let head_travel =
            sqrtf(travel[0] * travel[0] + travel[1] * travel[1] + travel[2] * travel[2]);
        let moves_head = head_travel > 0.0;
        // Few machines have others.
        let carries = self.carries || self.has_more();
        if carries && !self.carries {
            self.own[0].stand();
            self.carries = true;
        }
        let length = if moves_head {
            head_travel
        } else if carries {
            fabsf(travel[E]).max(self.own[0].furthest())
        } else {
            fabsf(travel[E])
        };
        if length == 0.0 {
            return;
        }
        let direction = travel.map(|d| d / length);

        let limits = &self.limits;
        let mut top = wanted.speed.min(length / SHORTEST);
        top = top.min(turns.unwrap_or(f32::MAX));
        let mut accel = HARDEST;
        // The gentler plan knows nothing of what holds this move alone back, but that it
        // cannot be harder than the real one.
        let mut gentle = self.pace.accel * (1.0 - self.pace.cruise_ratio);
        if moves_head {
            top = top.min(self.pace.speed);
            accel = self.pace.accel;
            let pace = limits
                .round
                .map_or(1.0, |r| r.pace(self.end.map(|at| at as f32), wanted.to));
            if pace < 1.0 {
                top = top.min(limits.speed * pace);
                accel = accel.min(limits.accel * pace);
            }
            if travel[2] != 0.0 && limits.round.is_some_and(|r| r.is_slow_in_z()) {
                top = top.min(limits.axis_speed[2]);
            }
        }
        for i in 0..AXES {
            if i == E
                && turns.is_none()
                && let Some(swing) = limits.swing
                && (travel[0] != 0.0 || travel[1] != 0.0)
            {
                let from = [self.end[0] as f32, self.end[1] as f32];
                // How short the move is has nothing to do with it.
                let mut whole = wanted.speed.min(self.pace.speed);
                if travel[2] != 0.0 {
                    whole = whole.min(limits.axis_speed[2] / fabsf(direction[2]));
                }
                let pace = swing.pace(from, [wanted.to[0], wanted.to[1]], whole);
                if pace < 1.0 {
                    top = top.min(limits.speed * pace);
                    accel = accel.min(limits.accel * pace);
                }
            }
            let share = fabsf(direction[i]);
            if share <= 1e-6 {
                continue;
            }
            // Filament that is laid down goes in as the head goes: only what the extruder
            // does alone, and what it pulls back, is held to what it can do.
            if i == E && travel[E] > 0.0 && (travel[0] != 0.0 || travel[1] != 0.0) {
                top = top.min(limits.feed / share);
                continue;
            }
            top = top.min(limits.axis_speed[i] / share);
            accel = accel.min(limits.axis_accel[i] / share);
        }
        if carries {
            self.own[0].hold_back(length, moves_head, &mut top, &mut accel);
        }
        gentle = gentle.min(accel);

        let lays = travel[E] > 0.0 && (travel[0] != 0.0 || travel[1] != 0.0);
        let mut queued = Queued {
            mark: wanted.mark,
            start: self.end_units,
            direction,
            length,
            advance: match lays {
                true => self.pace.advance,
                false => 0.0,
            },
            beam: match moves_head {
                true => wanted.beam.line(),
                false => [0.0; 2],
            },
            accel,
            gentle,
            top2: top * top,
            most2: 0.0,
            gentle_most2: 0.0,
            entry2: 0.0,
            cruise2: 0.0,
        };
        const SQRT_2_LESS_1: f32 = core::f32::consts::SQRT_2 - 1.0;
        let square2 = self.pace.corner_speed * self.pace.corner_speed * SQRT_2_LESS_1 * accel
            / self.pace.accel;
        if self.len > 0 {
            let before = &self.queue[(self.head + self.len - 1) % N];
            let most2 = self
                .corner(before, &queued, self.square2.min(square2))
                .min(before.most2 + before.gain())
                .min(match carries {
                    true => self.own[0].corner((self.head + self.len - 1) % N, length),
                    false => f32::MAX,
                });
            queued.gentle_most2 = most2.min(before.gentle_most2 + before.gentle_gain());
            queued.most2 = most2;
        }
        self.square2 = square2;
        self.queue[(self.head + self.len) % N] = queued;
        if carries {
            self.own[0].keep((self.head + self.len) % N, length);
        }
        self.len += 1;
        self.stale = true;
        self.end = to;
        for i in 0..3 {
            self.end_units[i] = libm::round(to[i] * f64::from(UNITS_PER_MM)) as i64;
        }
        self.end_units[E] += units(wanted.extrude);
    }

    /// The fastest, squared, to go from one move into the next.
    ///
    /// The corner is taken as if rounded off by a circle that touches both
    /// lines, held to the same sideways acceleration as any other. The circle
    /// is as large as makes a right angle come out at `corner_speed`, for a move with all
    /// of the machine's acceleration; `square2` is that for the weaker of the two.
    fn corner(&self, before: &Queued, after: &Queued, square2: f32) -> f32 {
        let head = |m: &Queued| m.direction[..3].iter().any(|&d| d != 0.0);
        if !head(before) || !head(after) {
            return 0.0;
        }
        let mut fastest = before.top2.min(after.top2);

        let bend = fabsf(before.direction[E] - after.direction[E]);
        if bend > 1e-6 {
            let speed = self.limits.extruder_jump / bend;
            fastest = fastest.min(speed * speed);
        }

        // Half the angle between the lines: the sine is 1 straight on, and 0 straight
        // back. From the sum and the difference of the two directions, as a cosine near 1
        // says little about an angle in single precision.
        let half = |sign: f32| {
            let parts = [0, 1, 2].map(|i| after.direction[i] + sign * before.direction[i]);
            0.5 * sqrtf(parts[0] * parts[0] + parts[1] * parts[1] + parts[2] * parts[2])
        };
        let (sine, cosine) = (half(1.0), half(-1.0));
        if cosine > 1e-7 {
            // The same as sine / (1 - sine).
            let round = sine * (1.0 + sine) / (cosine * cosine);
            fastest = fastest.min(square2 * round);
            // Short moves along a curve: the circle must fit in half of each.
            let fits = 0.5 * (before.accel * before.length).min(after.accel * after.length);
            fastest = fastest.min(fits * sine / cosine);
        }
        fastest
    }

    /// Works out how fast each queued move may be entered, and how fast it is to go.
    ///
    /// Both go backwards from a standstill at the end of the queue. How fast to go comes
    /// from a gentler plan, with less acceleration, whose only use is the speed that it
    /// peaks at between one slowing down and the next. No move goes faster than that, but
    /// all of them get there with all of the acceleration.
    ///
    /// [`Queued::entry2`] can only go up as moves are added behind, so what was settled
    /// earlier stays possible.
    fn look_ahead(&mut self) {
        let (mut next2, mut gentle_next2, mut peak2) = (0.0f32, 0.0f32, 0.0f32);
        let mut slowing = 0u32;
        for i in (0..self.len).rev() {
            let m = &mut self.queue[(self.head + i) % N];
            let reach2 = next2 + m.gain();
            let entry2 = m.most2.min(reach2);
            let gentle_reach2 = gentle_next2 + m.gentle_gain();
            let gentle2 = m.gentle_most2.min(gentle_reach2);
            m.cruise2 = AS_BEFORE;
            slowing += 1;
            if gentle2 < gentle_reach2 {
                // It can speed up. If it can also slow down, or the next ones do, this is
                // where the gentler plan peaks.
                if gentle2 + m.gentle_gain() > gentle_next2 || slowing > 1 {
                    peak2 = 0.5 * (gentle2 + gentle_reach2);
                }
                m.cruise2 = (0.5 * (entry2 + reach2)).min(m.top2).min(peak2);
                slowing = 0;
            }
            m.entry2 = entry2;
            (next2, gentle_next2) = (entry2, gentle2);
        }
        self.stale = false;
    }

    /// Settles the oldest move and hands out its next piece. `None` when
    /// nothing is queued.
    pub fn next_segment(&mut self) -> Option<Segment> {
        // Every move has at least one piece, so this goes round once or twice.
        for _ in 0..4 {
            if self.active.is_none() {
                if self.held && self.speed2 == 0.0 {
                    return None;
                }
                self.settle();
            }
            if self.held {
                self.brake();
            }
            let active = self.active.as_mut()?;
            let along = active.along;
            if let Some(segment) = active.cut() {
                if self.carries {
                    self.own[0].cut = along;
                }
                return Some(segment);
            }
            let done = self.active.take()?;
            if done.braking && self.speed2 == 0.0 {
                self.put_back(&done);
            }
        }
        None
    }

    /// Slows down along the path to a stop, as soon as the machine can, and
    /// stays there until [`Self::release`]. Moves can still be queued.
    pub fn hold(&mut self) {
        self.held = true;
    }

    /// Carries on after a hold. Only once it [`Self::is_still`].
    pub fn release(&mut self) {
        self.held = false;
    }

    /// What the machine may do.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Whether it is held.
    pub(crate) fn is_held(&self) -> bool {
        self.held
    }

    /// Whether the plan is at rest and will stay so: held, or at its end.
    pub fn is_still(&self) -> bool {
        self.active.is_none() && self.speed2 == 0.0 && (self.held || self.is_empty())
    }

    /// Where a machine brought to rest by a hold is, in units.
    fn still_at(&self) -> [i64; AXES] {
        if self.len > 0 {
            self.queue[self.head].start
        } else {
            self.end_units
        }
    }

    /// Forgets every move and starts again from rest at `at`, in units.
    pub(crate) fn abandon(&mut self, at: [i64; AXES]) {
        self.len = 0;
        self.active = None;
        self.leftover = None;
        self.carries = false;
        self.speed2 = 0.0;
        self.cruise2 = 0.0;
        self.held = false;
        self.end_units = at;
        for i in 0..3 {
            self.end[i] = at[i] as f64 / f64::from(UNITS_PER_MM);
        }
    }

    /// Another planner that starts where this one has come to rest, to do
    /// something in between. It should bring the machine back there.
    pub(crate) fn aside<const M: usize>(&self, room: Room<Queued>) -> Planner<M> {
        let mut aside = Planner {
            limits: self.limits,
            pace: self.pace,
            square2: 0.0,
            queue: room,
            head: 0,
            len: 0,
            stale: false,
            end: self.end,
            end_units: self.end_units,
            leftover: None,
            speed2: 0.0,
            cruise2: 0.0,
            active: None,
            held: false,
            // Nothing but the head and the filament goes aside.
            own: Room::default(),
            carries: false,
        };
        aside.abandon(self.still_at());
        aside
    }

    /// Where that is, in millimetres.
    pub(crate) fn rests_at(&self) -> [f32; 3] {
        let at = self.still_at();
        [0, 1, 2].map(|i| (at[i] as f64 / f64::from(UNITS_PER_MM)) as f32)
    }

    /// Takes the extruder to be where `aside`, made by [`Self::aside`], left it.
    pub(crate) fn follow_extruder<const M: usize>(&mut self, aside: &Planner<M>) {
        let change = aside.end_units[E] - self.still_at()[E];
        for i in 0..self.len {
            self.queue[(self.head + i) % N].start[E] += change;
        }
        self.end_units[E] += change;
    }

    /// Makes the move under way slow down instead.
    fn brake(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.braking {
            return;
        }
        let accel = active.of.accel;
        let left = (active.of.length - active.along).max(0.0);
        let exit2 = (active.speed * active.speed - 2.0 * accel * left).max(0.0);
        let time = (active.speed - sqrtf(exit2)) / accel;
        active.braking = true;
        active.phases = [(0.0, 0.0), (0.0, 0.0), (time, -accel)];
        active.phase = 2;
        active.ends_moving = exit2 > 0.0;
        self.speed2 = exit2;
    }

    /// Queues what a hold left of a move again, in front.
    fn put_back(&mut self, done: &Active) {
        let left = done.of.length - done.along;
        if left < 1e-3 {
            return;
        }
        self.head = (self.head + N - 1) % N;
        self.len += 1;
        self.queue[self.head] = Queued {
            start: done.of.start_at(done.along),
            length: left,
            most2: 0.0,
            gentle_most2: 0.0,
            ..done.of
        };
        if self.carries {
            self.own[0].put_back(self.head, done.along);
        }
        self.stale = true;
    }

    /// What the segment that was handed out last has for motors that go by themselves.
    pub(crate) fn along(&mut self) -> Option<Along> {
        self.carries.then(|| self.own[0].now())
    }

    /// The motors that set off by themselves although there is no move, if there is none.
    pub(crate) fn begins_alone(&mut self) -> Option<Along> {
        let own = self.own.first_mut()?;
        (self.len == 0 && self.active.is_none())
            .then(|| own.alone())
            .flatten()
    }

    /// Whether the next move has something for those.
    fn has_more(&self) -> bool {
        self.own.first().is_some_and(Plans::has_next)
    }

    fn settle(&mut self) {
        if self.len == 0
            && let Some((short, to)) = self.leftover.take()
        {
            self.queue(short, to, None);
        }
        if self.len == 0 {
            return;
        }
        if self.stale {
            self.look_ahead();
        }
        let m = self.queue[self.head];
        let gain = m.gain();
        let cruise2 = match m.cruise2 {
            AS_BEFORE => self.cruise2.min(m.entry2),
            cruise2 => cruise2,
        };
        let exit2 = if self.len > 1 {
            let next = &self.queue[(self.head + 1) % N];
            let most2 = match next.cruise2 {
                AS_BEFORE => next.entry2,
                cruise2 => next.entry2.min(cruise2),
            };
            // No slower than it can get: that is slow enough for the next, or it would
            // not have been entered as fast.
            let least2 = (self.speed2 - gain).min(next.entry2).max(0.0);
            most2.min(cruise2).min(self.speed2 + gain).max(least2)
        } else {
            0.0
        };
        // Rounding may leave the move a hair too short for its change of
        // speed: then it is all one ramp.
        let peak2 = cruise2
            .min(0.5 * (self.speed2 + exit2 + gain))
            .max(self.speed2)
            .max(exit2);
        let enter = sqrtf(self.speed2);
        let peak = sqrtf(peak2);
        let exit = sqrtf(exit2);
        let up = 0.5 * (peak2 - self.speed2) / m.accel;
        let down = 0.5 * (peak2 - exit2) / m.accel;
        let even = (m.length - up - down).max(0.0);
        self.active = Some(Active {
            of: m,
            phases: [
                ((peak - enter) / m.accel, m.accel),
                (if even > 0.0 { even / peak } else { 0.0 }, 0.0),
                ((peak - exit) / m.accel, -m.accel),
            ],
            phase: 0,
            speed: enter,
            along: 0.0,
            ends_moving: exit2 > 0.0,
            braking: false,
        });
        self.speed2 = exit2;
        self.cruise2 = cruise2;
        if self.carries {
            self.own[0].activate(self.head);
        }
        self.head = (self.head + 1) % N;
        self.len -= 1;
    }
}

impl Queued {
    /// How much its speed, squared, can change along it.
    fn gain(&self) -> f32 {
        2.0 * self.accel * self.length
    }

    /// The same in the gentler plan.
    fn gentle_gain(&self) -> f32 {
        2.0 * self.gentle * self.length
    }

    /// Where the axes are `along` millimetres into it.
    fn start_at(&self, along: f32) -> [i64; AXES] {
        let mut start = self.start;
        for (start, direction) in start.iter_mut().zip(self.direction) {
            *start += units(along * direction);
        }
        start
    }
}

impl Active {
    /// The next piece, or `None` at the end of the move.
    fn cut(&mut self) -> Option<Segment> {
        while self.phase < 3 {
            let (left, accel) = self.phases[self.phase];
            let time = left.min(PIECE);
            let ticks = libm::roundf(time * TICK_HZ as f32) as u32;
            if ticks == 0 {
                // Too short to be made, but it may be hard enough to matter.
                self.speed = (self.speed + accel * left).max(0.0);
                self.phase += 1;
                continue;
            }
            self.phases[self.phase].0 = left - time;
            let start = self.of.start_at(self.along);
            let segment = Segment {
                ticks,
                start,
                direction: self.of.direction,
                speed: self.speed,
                half_accel: 0.5 * accel,
                advance: self.of.advance,
                beam: self.of.beam,
                mark: self.of.mark,
                ends_moving: self.ends_moving
                    || self.phases[self.phase..]
                        .iter()
                        .any(|&(left, _)| left * TICK_HZ as f32 >= 0.5),
            };
            self.along += (self.speed + 0.5 * accel * time) * time;
            self.speed = (self.speed + accel * time).max(0.0);
            return Some(segment);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        speed: 300.0,
        accel: 5_000.0,
        axis_speed: [300.0, 300.0, 20.0, 100.0],
        axis_accel: [5_000.0, 5_000.0, 400.0, 5_000.0],
        feed: 500.0,
        corner_speed: 5.0,
        cruise_ratio: 0.5,
        extruder_jump: 1.0,
        min: [0.0; 3],
        max: [250.0; 3],
        round: None,
        swing: None,
    };

    fn to(x: f32, y: f32, speed: f32) -> Move {
        Move {
            to: [x, y, 0.0],
            extrude: 0.0,
            speed,
            beam: Beam::Off,
            mark: 0,
        }
    }

    /// Repeatable noise, from 0 to 1.
    struct Dice(u32);
    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 8) as f32 / (1 << 24) as f32
        }
    }

    fn end_of(s: &Segment) -> ([i64; AXES], f32) {
        (s.at(s.ticks).0, s.speed + 2.0 * s.half_accel * s.seconds())
    }

    #[test]
    fn a_lone_move_takes_as_long_as_it_should() {
        // No gentleness: up to 100 mm/s at 5000 mm/s², along 50 mm, and down.
        let limits = Limits {
            cruise_ratio: 0.0,
            ..LIMITS
        };
        let mut planner = Planner::<4>::new(limits, [0.0; 3]).unwrap();
        planner.push(to(50.0, 0.0, 100.0)).unwrap();
        let mut seconds = 0.0;
        while let Some(s) = planner.next_segment() {
            seconds += s.seconds();
        }
        assert!((seconds - 0.52).abs() < 1e-5, "{seconds}");
    }

    #[test]
    fn half_of_a_short_move_is_at_an_even_speed() {
        let mut planner = Planner::<4>::new(LIMITS, [0.0; 3]).unwrap();
        planner.push(to(1.0, 0.0, 300.0)).unwrap();
        let mut even = 0.0;
        while let Some(s) = planner.next_segment() {
            if s.half_accel == 0.0 {
                even += s.speed * s.seconds();
            }
        }
        assert!((even - 0.5).abs() < 1e-3, "{even}");
    }

    #[test]
    fn a_right_angle_is_taken_at_the_corner_speed() {
        let mut planner = Planner::<4>::new(LIMITS, [0.0; 3]).unwrap();
        planner.push(to(50.0, 0.0, 100.0)).unwrap();
        planner.push(to(50.0, 50.0, 100.0)).unwrap();
        let first: Segment = core::iter::from_fn(|| planner.next_segment())
            .find(|s| s.direction[1] > 0.5)
            .unwrap();
        assert!((first.speed - 5.0).abs() < 1e-3, "{}", first.speed);
    }

    /// How long all that is queued takes.
    fn seconds<const N: usize>(planner: &mut Planner<N>) -> f32 {
        core::iter::from_fn(|| planner.next_segment())
            .map(|s| s.seconds())
            .sum()
    }

    /// The gentler plan is about how fast to go, and not about how hard to get there: cut up
    /// into pieces, a line takes no longer.
    #[test]
    fn a_line_in_pieces_takes_as_long_as_in_one() {
        let mut whole = Planner::<128>::new(LIMITS, [0.0; 3]).unwrap();
        whole.push(to(20.0, 0.0, 200.0)).unwrap();
        let mut pieces = Planner::<128>::new(LIMITS, [0.0; 3]).unwrap();
        for i in 1..=100 {
            pieces.push(to(0.2 * i as f32, 0.0, 200.0)).unwrap();
        }
        let (whole, pieces) = (seconds(&mut whole), seconds(&mut pieces));
        assert!((whole - pieces).abs() < 1e-5, "{whole} {pieces}");
    }

    /// The gentler plan has the head's acceleration, which is harder than this already.
    #[test]
    fn filament_is_pulled_back_with_all_that_the_extruder_has() {
        let mut limits = LIMITS;
        limits.axis_accel[E] = 1000.0;
        let mut planner = Planner::<4>::new(limits, [0.0; 3]).unwrap();
        let pull = Move {
            extrude: -0.8,
            ..to(0.0, 0.0, 100.0)
        };
        planner.push(pull).unwrap();
        let took = seconds(&mut planner);
        assert!((took - 2.0 * sqrtf(0.8 / 1000.0)).abs() < 1e-6, "{took}");
        // That is no limit for what is laid down on the way.
        let laid = Move {
            extrude: 40.0,
            ..to(40.0, 0.0, 100.0)
        };
        planner.push(laid).unwrap();
        let took = seconds(&mut planner);
        assert!((took - (0.4 + 0.02)).abs() < 1e-5, "{took}");
    }

    #[test]
    fn a_corner_with_a_weak_axis_is_taken_slower() {
        let mut planner = Planner::<4>::new(LIMITS, [0.0; 3]).unwrap();
        planner.push(to(50.0, 0.0, 100.0)).unwrap();
        let up = Move {
            to: [50.0, 0.0, 10.0],
            ..to(50.0, 0.0, 20.0)
        };
        planner.push(up).unwrap();
        let first = core::iter::from_fn(|| planner.next_segment())
            .find(|s| s.direction[2] > 0.5)
            .unwrap();
        let should = 5.0 * sqrtf(400.0 / 5000.0);
        assert!((first.speed - should).abs() < 1e-3, "{}", first.speed);
    }

    #[test]
    fn a_program_may_ask_for_less_but_not_for_more() {
        let mut planner = Planner::<4>::new(LIMITS, [0.0; 3]).unwrap();
        let pace = planner.pace();
        planner.set_pace(Pace {
            speed: 1e6,
            accel: 1e6,
            corner_speed: -1.0,
            cruise_ratio: f32::NAN,
            advance: f32::INFINITY,
        });
        assert_eq!(planner.pace(), pace);
        planner.set_pace(Pace {
            accel: 1000.0,
            cruise_ratio: 0.0,
            ..pace
        });
        planner.push(to(50.0, 0.0, 100.0)).unwrap();
        let took = seconds(&mut planner);
        assert!((took - 0.6).abs() < 1e-5, "{took}");
    }

    /// Whatever is queued, and however the queue runs dry and fills again, the
    /// plan is one unbroken motion within the limits that ends at rest.
    #[test]
    fn plans_join_up_and_keep_to_the_limits() {
        let mut dice = Dice(1);
        for round in 0..400 {
            let mut planner = Planner::<16>::new(LIMITS, [100.0, 100.0, 0.0]).unwrap();
            let start = [units(100.0), units(100.0), 0, 0];
            let mut last = (start, 0.0f32, [0.0f32; AXES]);
            let mut wanted = [0i64; AXES];
            let mut left = 200;
            let keen = dice.roll();
            // Some rounds are all tiny moves, some all long, some mixed.
            let size = [0.02, 0.3, 5.0, 100.0][round % 4];
            let mut check = |s: Segment| {
                let (position, speed, direction) = last;
                for (i, position) in position.iter().enumerate() {
                    let gap = (s.start[i] - position).abs();
                    assert!(gap < units(0.0002), "round {round}: gap {gap} on {i}");
                }
                assert!(s.speed <= 300.01 && s.ticks > 0);
                assert!(s.half_accel.abs() <= 2_500.0);
                // Along the line the speed never jumps, only the direction.
                assert!((s.speed - speed).abs() < 0.2, "{speed} to {}", s.speed);
                let same = s.direction == direction;
                if s.speed > 0.5 && !same {
                    let turn: f32 = (0..3).map(|i| s.direction[i] * direction[i]).sum();
                    let jump = s.speed * sqrtf((2.0 - 2.0 * turn).max(0.0));
                    // A right angle jumps by √2 of 5 mm/s; none is much worse.
                    assert!(jump < 11.0, "jump {jump} at {}", s.speed);
                }
                assert!(fabsf(s.speed * s.direction[2]) <= 20.01);
                let (position, speed) = end_of(&s);
                assert!(speed > -0.2);
                last = (position, speed, s.direction);
                if !s.ends_moving {
                    assert!(speed < 0.2, "round {round}: ends at {speed}");
                }
            };
            while left > 0 {
                if dice.roll() < keen && !planner.is_full() {
                    let mut next = planner.end();
                    let whole = dice.roll() < 0.1;
                    for (axis, p) in next.iter_mut().enumerate() {
                        let reach = if axis == 2 { 0.01 } else { size };
                        let there = *p + reach * (dice.roll() - 0.5);
                        *p = if whole { *p } else { there.clamp(0.0, 250.0) };
                    }
                    let extrude = if whole {
                        dice.roll() - 0.5
                    } else {
                        0.04 * size
                    };
                    let speed = 5.0 + 400.0 * dice.roll();
                    planner
                        .push(Move {
                            to: next,
                            extrude,
                            speed,
                            beam: Beam::Off,
                            mark: 0,
                        })
                        .unwrap();
                    wanted[E] += units(extrude);
                    left -= 1;
                } else if let Some(s) = planner.next_segment() {
                    check(s);
                }
            }
            while let Some(s) = planner.next_segment() {
                check(s);
            }
            assert!(planner.is_empty());
            let end = planner.end();
            for i in 0..3 {
                wanted[i] = units(end[i]);
            }
            for (i, wanted) in wanted.iter().enumerate() {
                let off = (last.0[i] - wanted).abs();
                assert!(off < units(0.0005), "round {round}: {off} off on {i}");
            }
            assert!(last.1 < 0.2);
        }
    }

    #[test]
    fn fine_curves_are_taken_at_full_speed() {
        // A circle of 50 mm radius in pieces of 0.05 mm: 150 mm/s needs only
        // 450 mm/s² sideways, so nothing should hold it back.
        let mut planner = Planner::<128>::new(LIMITS, [150.0, 100.0, 0.0]).unwrap();
        let mut fastest = 0.0f32;
        let mut slowest = f32::MAX;
        for i in 1..=6000 {
            let (sin, cos) = libm::sincosf(i as f32 * 0.001);
            while planner.is_full() {
                let s = planner.next_segment().unwrap();
                fastest = fastest.max(s.speed);
                if i > 3000 {
                    slowest = slowest.min(s.speed);
                }
            }
            planner
                .push(to(100.0 + 50.0 * cos, 100.0 + 50.0 * sin, 150.0))
                .unwrap();
        }
        assert!(fastest > 149.9 && slowest > 149.0, "{slowest}..{fastest}");
    }

    #[test]
    fn refuses_what_it_should() {
        let mut planner = Planner::<3>::new(LIMITS, [0.0; 3]).unwrap();
        assert_eq!(
            planner.push(to(f32::NAN, 0.0, 10.0)),
            Err(Refused::Nonsense)
        );
        assert_eq!(planner.push(to(1.0, 0.0, 0.0)), Err(Refused::Nonsense));
        assert_eq!(planner.push(to(1.0, 0.0, f32::NAN)), Err(Refused::Nonsense));
        assert_eq!(
            planner.push(Move {
                extrude: f32::NAN,
                ..to(1.0, 0.0, 10.0)
            }),
            Err(Refused::Nonsense)
        );
        assert_eq!(planner.push(to(-0.1, 0.0, 10.0)), Err(Refused::OutOfBounds));
        assert_eq!(
            planner.push(to(251.0, 0.0, 10.0)),
            Err(Refused::OutOfBounds)
        );
        assert_eq!(planner.push(to(1.0, 0.0, 1e30)), Ok(()));
        assert_eq!(planner.push(to(2.0, 0.0, 10.0)), Ok(()));
        assert_eq!(planner.push(to(3.0, 0.0, 10.0)), Err(Refused::Full));
        let broken = Limits {
            accel: f32::NAN,
            ..LIMITS
        };
        assert!(Planner::<3>::new(broken, [0.0; 3]).is_none());
        assert!(Planner::<3>::new(LIMITS, [-1.0, 0.0, 0.0]).is_none());
    }

    /// Held at any moment, the plan stops along its path without a jolt, and
    /// carries on from there to the same end.
    #[test]
    fn a_hold_stops_on_the_path_and_goes_on_from_there() {
        let mut dice = Dice(7);
        for round in 0..300 {
            let mut planner = Planner::<32>::new(LIMITS, [100.0, 100.0, 0.0]).unwrap();
            let size = [0.2, 3.0, 60.0][round % 3];
            for _ in 0..30 {
                let [x, y, _] = planner.end();
                let near = |p: f32, by: f32| (p + size * (by - 0.5)).clamp(0.0, 250.0);
                let (a, b) = (dice.roll(), dice.roll());
                planner
                    .push(Move {
                        extrude: 0.01,
                        ..to(near(x, a), near(y, b), 200.0)
                    })
                    .unwrap();
            }
            let mut last = ([units(100.0), units(100.0), 0, 0], 0.0f32);
            let check = |last: &mut ([i64; AXES], f32), s: Segment| {
                for i in 0..AXES {
                    let gap = (s.start[i] - last.0[i]).abs();
                    assert!(gap < units(0.0004), "round {round}: gap {gap}");
                }
                assert!(
                    (s.speed - last.1).abs() < 0.3,
                    "{} after {}",
                    s.speed,
                    last.1
                );
                *last = end_of(&s);
            };
            for hold in 0..3 {
                for _ in 0..(dice.roll() * 20.0) as u32 {
                    if let Some(s) = planner.next_segment() {
                        check(&mut last, s);
                    }
                }
                planner.hold();
                while let Some(s) = planner.next_segment() {
                    check(&mut last, s);
                }
                assert!(planner.is_still() && last.1 < 0.3);
                let at = planner.aside::<4>(crate::Rooms::new(4).queue).end_units;
                for i in 0..AXES {
                    assert!((at[i] - last.0[i]).abs() < units(0.0011), "hold {hold}");
                }
                planner.release();
            }
            while let Some(s) = planner.next_segment() {
                check(&mut last, s);
            }
            assert!(planner.is_empty() && last.1 < 0.3);
            for i in 0..3 {
                assert!((last.0[i] - units(planner.end()[i])).abs() < units(0.0011));
            }
        }
    }

    #[test]
    fn crumbs_add_up() {
        let mut planner = Planner::<4>::new(LIMITS, [0.0; 3]).unwrap();
        for i in 1..=10 {
            planner.push(to(i as f32 * 0.001, 0.0, 50.0)).unwrap();
        }
        let mut last = 0;
        while let Some(s) = planner.next_segment() {
            last = end_of(&s).0[0];
        }
        assert!((last - units(0.01)).abs() < 100, "{last}");
        assert!(planner.is_empty());
    }
}
