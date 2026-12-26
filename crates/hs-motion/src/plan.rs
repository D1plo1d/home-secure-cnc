// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{AXES, E, Round, SAMPLE_HZ, Segment, TICK_HZ, millimetres, units};
use libm::{fabsf, sqrtf};

/// The longest piece a move is cut into, in seconds. It keeps time and
/// distance within a piece exact enough for single-precision arithmetic.
///
/// It is also how long a hold can take to be noticed.
const PIECE: f32 = 0.1;
/// No move is shorter than this, in seconds, so that a sample of the renderer
/// never has more than a few to step over.
const SHORTEST: f32 = 0.25 / SAMPLE_HZ as f32;
/// Moves shorter than this, in millimetres, are joined to the next one.
const TINY: f32 = 0.01;
/// The furthest that any axis goes, in millimetres: a belt's in one job. Beyond it,
/// a number of single precision is not exact enough.
const LONGEST: f32 = 16_000.0;
/// The fastest a limit may allow, mm/s.
const FASTEST: f32 = 1000.0;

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
    /// Fastest each axis may go, mm/s.
    pub axis_speed: [f32; AXES],
    /// Hardest each axis may accelerate, mm/s².
    pub axis_accel: [f32; AXES],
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
}

impl Limits {
    /// Whether every limit is a number that makes sense.
    pub fn valid(&self) -> bool {
        let speed = |v: f32| v > 0.0 && v <= FASTEST;
        let accel = |a: f32| a > 0.0 && a <= 200_000.0;
        speed(self.speed)
            && accel(self.accel)
            && self.axis_speed.iter().all(|&v| speed(v))
            && self.axis_accel.iter().all(|&a| accel(a))
            && (0.0..=FASTEST).contains(&self.corner_speed)
            && (0.0..=0.95).contains(&self.cruise_ratio)
            && (0.0..=FASTEST).contains(&self.extruder_jump)
            && (0..3).all(|i| self.min[i] <= self.max[i])
            && self.min.iter().all(|p| fabsf(*p) <= 1000.0)
            && self.max[..2].iter().all(|p| fabsf(*p) <= 1000.0)
            // A belt goes on and on.
            && fabsf(self.max[2]) <= LONGEST
    }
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

/// A queued move. Speeds are kept squared, as `v² = u² + 2as` wants them.
#[derive(Clone, Copy, Debug)]
struct Queued {
    mark: u32,
    start: [i64; AXES],
    direction: [f32; AXES],
    length: f32,
    laying: bool,
    /// As in [`Segment`].
    beam: [f32; 2],
    accel: f32,
    /// Fastest it may go.
    top2: f32,
    /// Fastest it may be entered, by the shape of the corner.
    corner2: f32,
    /// Fastest it may go without breaking up into jerks (`cruise_ratio`).
    smooth2: f32,
    /// How fast that gentler plan leaves it.
    gentle_exit2: f32,
    /// Fastest it may be entered and still stop by the end of the queue.
    entry2: f32,
}

const EMPTY: Queued = Queued {
    mark: 0,
    start: [0; AXES],
    direction: [0.0; AXES],
    length: 0.0,
    laying: false,
    beam: [0.0; 2],
    accel: 1.0,
    top2: 0.0,
    corner2: 0.0,
    smooth2: 0.0,
    gentle_exit2: 0.0,
    entry2: 0.0,
};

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
#[derive(Clone, Debug)]
pub struct Planner<const N: usize> {
    limits: Limits,
    queue: [Queued; N],
    head: usize,
    len: usize,
    /// Whether moves were queued since the last look ahead.
    stale: bool,
    /// Where the queue ends.
    end: [f32; 3],
    end_units: [i64; AXES],
    /// A move too short to queue by itself: where to, how much, how fast.
    leftover: Option<Move>,
    /// Speed at the start of the queue, squared, as settled.
    speed2: f32,
    /// The same in the gentler plan behind `cruise_ratio`.
    gentle2: f32,
    active: Option<Active>,
    held: bool,
}

impl<const N: usize> Planner<N> {
    /// A planner for a machine at rest at `position`. `None` if the limits
    /// make no sense or the position is outside them.
    pub fn new(limits: Limits, position: [f32; 3]) -> Option<Self> {
        const { assert!(N >= 3, "looking ahead takes at least two moves") };
        let mut planner = Self {
            limits,
            queue: [EMPTY; N],
            head: 0,
            len: 0,
            stale: false,
            end: position,
            end_units: [
                units(position[0]),
                units(position[1]),
                units(position[2]),
                0,
            ],
            leftover: None,
            speed2: 0.0,
            gentle2: 0.0,
            active: None,
            held: false,
        };
        (limits.valid() && planner.inside(position)).then(|| {
            planner.end = position;
            planner
        })
    }

    /// Where the machine is going to end up, in millimetres.
    pub fn end(&self) -> [f32; 3] {
        self.leftover.map_or(self.end, |m| m.to)
    }

    /// Whether everything queued has been handed out.
    pub fn is_empty(&self) -> bool {
        self.len == 0 && self.active.is_none() && self.leftover.is_none()
    }

    /// Whether [`Self::push`] would refuse a move for want of room.
    pub fn is_full(&self) -> bool {
        // One place is kept for what a hold leaves of a move.
        self.len + 1 >= N
    }

    /// Seconds of motion in the queue, at the least.
    pub fn queued_seconds(&self) -> f32 {
        (0..self.len)
            .map(|i| self.queue[(self.head + i) % N])
            .map(|m| m.length / sqrtf(m.top2))
            .sum()
    }

    fn inside(&self, to: [f32; 3]) -> bool {
        // Written so that something that is not a number is outside.
        (0..3).all(|i| to[i] >= self.limits.min[i] && to[i] <= self.limits.max[i])
            && self.limits.round.is_none_or(|round| round.reaches(to))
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

    /// Queues a move after the others.
    pub fn push(&mut self, wanted: Move) -> Result<(), Refused> {
        if Self::is_sense(&wanted) && !self.inside(wanted.to) {
            return Err(Refused::OutOfBounds);
        }
        self.push_anywhere(wanted)
    }

    /// Queues a move that may end outside the machine, for finding out where
    /// the machine is. It has to stay within reason all the same.
    pub fn push_anywhere(&mut self, mut wanted: Move) -> Result<(), Refused> {
        if !Self::is_sense(&wanted) {
            return Err(Refused::Nonsense);
        }
        if self.is_full() {
            return Err(Refused::Full);
        }
        if let Some(short) = self.leftover {
            wanted.extrude += short.extrude;
        }
        if self.is_tiny(&wanted) {
            self.leftover = Some(wanted);
        } else {
            self.leftover = None;
            self.queue(wanted);
        }
        Ok(())
    }

    fn is_sense(wanted: &Move) -> bool {
        wanted.to[..2].iter().all(|&p| fabsf(p) <= 2_000.0)
            && fabsf(wanted.to[2]) <= LONGEST + 1000.0
            && fabsf(wanted.extrude) <= 1000.0
            && wanted.speed > 0.0
            && wanted.speed.is_finite()
            && wanted.beam.is_sense()
    }

    fn is_tiny(&self, wanted: &Move) -> bool {
        (0..3).all(|i| fabsf(wanted.to[i] - self.end[i]) < TINY / 2.0)
            && fabsf(wanted.extrude) < TINY / 2.0
    }

    fn queue(&mut self, wanted: Move) {
        let mut travel = [0.0; AXES];
        for i in 0..3 {
            travel[i] = wanted.to[i] - self.end[i];
        }
        travel[E] = wanted.extrude;
        let head_travel =
            sqrtf(travel[0] * travel[0] + travel[1] * travel[1] + travel[2] * travel[2]);
        let moves_head = head_travel > 0.0;
        let length = if moves_head {
            head_travel
        } else {
            fabsf(travel[E])
        };
        if length == 0.0 {
            return;
        }
        let direction = travel.map(|d| d / length);

        let limits = &self.limits;
        let mut top = wanted.speed.min(length / SHORTEST);
        let mut accel = f32::MAX;
        if moves_head {
            let pace = limits.round.map_or(1.0, |r| r.pace(self.end, wanted.to));
            top = top.min(limits.speed * pace);
            accel = limits.accel * pace;
        }
        for i in 0..AXES {
            let share = fabsf(direction[i]);
            if share > 1e-6 {
                top = top.min(limits.axis_speed[i] / share);
                accel = accel.min(limits.axis_accel[i] / share);
            }
        }

        let mut queued = Queued {
            mark: wanted.mark,
            start: self.end_units,
            direction,
            length,
            laying: moves_head && direction[E] > 0.0 && (travel[0] != 0.0 || travel[1] != 0.0),
            beam: match moves_head {
                true => wanted.beam.line(),
                false => [0.0; 2],
            },
            accel,
            top2: top * top,
            corner2: 0.0,
            smooth2: 0.0,
            gentle_exit2: 0.0,
            entry2: 0.0,
        };
        if self.len > 0 {
            let before = &self.queue[(self.head + self.len - 1) % N];
            queued.corner2 = self.corner(before, &queued);
        }
        self.queue[(self.head + self.len) % N] = queued;
        self.len += 1;
        self.stale = true;
        self.end = wanted.to;
        for i in 0..3 {
            self.end_units[i] = units(wanted.to[i]);
        }
        self.end_units[E] += units(wanted.extrude);
    }

    /// The fastest, squared, to go from one move into the next.
    ///
    /// The corner is taken as if rounded off by a circle that touches both
    /// lines, held to the same sideways acceleration as any other. The circle
    /// is as large as makes a right angle come out at `corner_speed`.
    fn corner(&self, before: &Queued, after: &Queued) -> f32 {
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

        let along: f32 = (0..3)
            .map(|i| before.direction[i] * after.direction[i])
            .sum();
        // Half the angle between the lines: 1 is straight on, 0 straight back.
        let sine = sqrtf((0.5 * (1.0 + along)).clamp(0.0, 1.0));
        let cosine = sqrtf((0.5 * (1.0 - along)).clamp(0.0, 1.0));
        if cosine > 1e-3 {
            const SQRT_2_LESS_1: f32 = core::f32::consts::SQRT_2 - 1.0;
            let square = self.limits.corner_speed * self.limits.corner_speed;
            fastest = fastest.min(square * SQRT_2_LESS_1 * sine / (1.0 - sine));
            // Short moves along a curve: the circle must fit in half of each.
            let radius = 0.5 * before.length.min(after.length) * sine / cosine;
            fastest = fastest.min(before.accel.min(after.accel) * radius);
        }
        fastest
    }

    /// Works out how fast each queued move may be entered.
    ///
    /// Everything here can only go up as moves are added behind, so what was
    /// settled earlier stays possible.
    fn look_ahead(&mut self) {
        let at = |head: usize, i: usize| (head + i) % N;
        let gentle = 1.0 - self.limits.cruise_ratio;

        // First a gentler plan, with less acceleration, whose only use is the
        // peak speed it reaches in each move. Moves too short to get up to
        // speed in it are held to that peak.
        let mut entry2 = 0.0;
        for i in (0..self.len).rev() {
            let m = &mut self.queue[at(self.head, i)];
            m.gentle_exit2 = entry2;
            entry2 = m.corner2.min(entry2 + 2.0 * m.accel * gentle * m.length);
        }
        let mut speed2 = self.gentle2;
        for i in 0..self.len {
            let m = &mut self.queue[at(self.head, i)];
            let gain = 2.0 * m.accel * gentle * m.length;
            m.gentle_exit2 = m.gentle_exit2.min(speed2 + gain);
            m.smooth2 = m.top2.min(0.5 * (speed2 + m.gentle_exit2 + gain));
            speed2 = m.gentle_exit2;
        }

        // Then the real one, backwards from a standstill at the end.
        let mut entry2 = 0.0;
        for i in (0..self.len).rev() {
            let before2 = if i > 0 {
                self.queue[at(self.head, i - 1)].smooth2
            } else {
                f32::MAX
            };
            let m = &mut self.queue[at(self.head, i)];
            entry2 = m
                .corner2
                .min(m.smooth2)
                .min(before2)
                .min(entry2 + 2.0 * m.accel * m.length);
            m.entry2 = entry2;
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
            if let Some(segment) = self.active.as_mut()?.cut() {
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
        self.speed2 = 0.0;
        self.gentle2 = 0.0;
        self.held = false;
        self.end_units = at;
        for i in 0..3 {
            self.end[i] = millimetres(at[i]);
        }
    }

    /// Another planner that starts where this one has come to rest, to do
    /// something in between. It should bring the machine back there.
    pub(crate) fn aside<const M: usize>(&self) -> Planner<M> {
        let mut aside = Planner {
            limits: self.limits,
            queue: [EMPTY; M],
            head: 0,
            len: 0,
            stale: false,
            end: self.end,
            end_units: self.end_units,
            leftover: None,
            speed2: 0.0,
            gentle2: 0.0,
            active: None,
            held: false,
        };
        aside.abandon(self.still_at());
        aside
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
        self.gentle2 = self.gentle2.min(exit2);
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
            corner2: 0.0,
            ..done.of
        };
        self.stale = true;
    }

    fn settle(&mut self) {
        if self.len == 0
            && let Some(short) = self.leftover.take()
        {
            self.queue(short);
        }
        if self.len == 0 {
            return;
        }
        if self.stale {
            self.look_ahead();
        }
        let m = self.queue[self.head];
        let gain = 2.0 * m.accel * m.length;
        let exit2 = if self.len > 1 {
            let next = &self.queue[(self.head + 1) % N];
            next.entry2.min(self.speed2 + gain)
        } else {
            0.0
        };
        // Rounding may leave the move a hair too short for its change of
        // speed: then it is all one ramp.
        let peak2 = m
            .smooth2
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
        self.gentle2 = m.gentle_exit2;
        self.head = (self.head + 1) % N;
        self.len -= 1;
    }
}

impl Queued {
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
                laying: self.of.laying,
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
        corner_speed: 5.0,
        cruise_ratio: 0.5,
        extruder_jump: 1.0,
        min: [0.0; 3],
        max: [250.0; 3],
        round: None,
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
                let at = planner.aside::<4>().end_units;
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
