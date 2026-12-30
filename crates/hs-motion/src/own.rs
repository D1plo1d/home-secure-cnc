// SPDX-License-Identifier: AGPL-3.0-or-later

//! Motors that go neither by the head nor by the filament: by themselves, while everything else
//! goes on, or along with a move as another axis of it. Klipper's `[manual_stepper]`.
//!
//! What they need is more than a machine without them has room for beside its motion, so it is
//! memory of its own ([`Owns`]), which may be slower.

use crate::filter::KEPT;
use crate::render::LINES;
use crate::room::Room;
use crate::{TICK_HZ, UNITS_PER_MM, units};
use libm::{fabsf, sqrtf};

/// What a move has for these motors.
#[derive(Clone, Copy, Debug)]
pub struct Along {
    /// Where each is when it begins, in units.
    start: [i64; LINES],
    /// How far each goes for a millimetre of the move.
    way: [f32; LINES],
    /// Those that set off by themselves when it begins, as bits.
    begins: u8,
}

impl Along {
    /// Nothing at all.
    pub const NONE: Self = Self {
        start: [0; LINES],
        way: [0.0; LINES],
        begins: 0,
    };

    fn at(&self, along: f32) -> [i64; LINES] {
        core::array::from_fn(|i| self.start[i] + units(along * self.way[i]))
    }

    /// What is left of it after so many millimetres.
    pub(crate) fn after(&self, along: f32) -> Self {
        Self {
            start: self.at(along),
            way: self.way,
            begins: if along > 0.0 { 0 } else { self.begins },
        }
    }
}

/// What such a motor may do as an axis of the moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisLimits {
    /// Fastest it may go, mm/s.
    pub speed: f32,
    /// Hardest it may accelerate, mm/s².
    pub accel: f32,
    /// The same if the head does not move. Zero if there is no such limit.
    pub alone: f32,
    /// Largest sudden change of its speed at a corner, mm/s.
    pub jump: f32,
}

/// Memory for these motors: one of each, or none. And for how high a bed is that is not flat, which may be as slow.
#[derive(Debug, Default)]
pub struct Owns {
    pub(crate) plans: Room<Plans>,
    pub(crate) motors: Room<Motors>,
    pub(crate) bed: Room<f32>,
}

impl Owns {
    /// How many numbers [`Motors::new`] wants for each of [`LINES`].
    pub const PAST: usize = KEPT;

    /// With one of each, and [`FOLLOWED`](crate::FOLLOWED) numbers for the bed.
    pub fn new(plans: Room<Plans>, motors: Room<Motors>, bed: Room<f32>) -> Self {
        Self { plans, motors, bed }
    }

    /// The same on the heap, for as many moves as there is room for in the queue.
    #[cfg(not(feature = "lent"))]
    pub fn on_heap(moves: usize) -> Self {
        let past = core::array::from_fn(|_| alloc::vec![0; KEPT].into());
        Self {
            plans: alloc::vec![Plans::new(alloc::vec![Along::NONE; moves].into())].into(),
            motors: alloc::vec![Motors::new(past)].into(),
            bed: alloc::vec![0.0; crate::FOLLOWED].into(),
        }
    }
}

/// The planner's side of them.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Plans {
    /// As many as there are moves in the queue.
    along: Room<Along>,
    axes: [Option<AxisLimits>; LINES],
    /// Where each ends up, in units.
    end: [i64; LINES],
    /// How far each goes with the next move.
    next: [f32; LINES],
    /// Those that set off with it.
    begins: u8,
    /// What the move being made has, and how far into it the piece begins that was handed out last.
    active: Along,
    pub(crate) cut: f32,
}

impl Plans {
    /// With room for as many moves as the queue has.
    pub fn new(along: Room<Along>) -> Self {
        Self {
            along,
            axes: [None; LINES],
            end: [0; LINES],
            next: [0.0; LINES],
            begins: 0,
            active: Along::NONE,
            cut: 0.0,
        }
    }

    /// Whether the next move has something for them.
    pub(crate) fn has_next(&self) -> bool {
        self.begins != 0 || self.next.iter().any(|by| *by != 0.0)
    }

    pub(crate) fn set_axis(&mut self, line: usize, limits: Option<AxisLimits>) {
        self.axes[line] = limits;
    }

    pub(crate) fn set_next(&mut self, by: [f32; LINES]) {
        self.next = core::array::from_fn(|i| match self.axes[i] {
            Some(_) => by[i],
            None => 0.0,
        });
    }

    /// Has one set off with the next move.
    pub(crate) fn begin(&mut self, line: usize) {
        self.begins |= 1 << line;
    }

    pub(crate) fn takes_begins(&mut self) -> u8 {
        core::mem::take(&mut self.begins)
    }

    /// They are there now, and none is on its way.
    pub(crate) fn abandon(&mut self, at: [i64; LINES]) {
        self.end = at;
        self.next = [0.0; LINES];
        self.begins = 0;
    }

    /// The furthest that one of them goes with the next move.
    pub(crate) fn furthest(&self) -> f32 {
        self.next.iter().fold(0.0, |most, by| most.max(fabsf(*by)))
    }

    /// Holds a move of that length to what they can do.
    pub(crate) fn hold_back(&self, length: f32, moves_head: bool, top: &mut f32, accel: &mut f32) {
        for (by, limits) in self.next.iter().zip(&self.axes) {
            let share = fabsf(by / length);
            let Some(limits) = limits.as_ref().filter(|_| share > 1e-6) else {
                continue;
            };
            *top = top.min(limits.speed / share);
            *accel = accel.min(limits.accel / share);
            if !moves_head && limits.alone > 0.0 {
                *accel = accel.min(limits.alone / share);
            }
        }
    }

    /// The fastest, squared, to go into the next move, of that length, from the one that is
    /// kept at `before`.
    pub(crate) fn corner(&self, before: usize, length: f32) -> f32 {
        let mut fastest = f32::MAX;
        if self.begins != 0 {
            // It sets off from rest.
            return 0.0;
        }
        for i in 0..LINES {
            let Some(limits) = &self.axes[i] else {
                continue;
            };
            let bend = fabsf(self.along[before].way[i] - self.next[i] / length);
            if bend > 1e-6 {
                fastest = fastest.min(limits.jump / bend);
            }
        }
        fastest.min(1e6) * fastest.min(1e6)
    }

    /// The moves so far, for which nothing was kept, have nothing for them.
    pub(crate) fn stand(&mut self) {
        let here = Along {
            start: self.end,
            ..Along::NONE
        };
        self.along.fill(here);
        (self.active, self.cut) = (here, 0.0);
    }

    /// Keeps what the move has that is queued at `at` and is that long.
    pub(crate) fn keep(&mut self, at: usize, length: f32) {
        self.along[at] = Along {
            start: self.end,
            way: self.next.map(|by| by / length),
            begins: self.takes_begins(),
        };
        for (end, by) in self.end.iter_mut().zip(self.next) {
            *end += units(by);
        }
        self.next = [0.0; LINES];
    }

    /// The move at `at` is the one being made now.
    pub(crate) fn activate(&mut self, at: usize) {
        // One that was too short to be made may have had some set off.
        let left = self.active.begins;
        self.active = self.along[at];
        self.active.begins |= left;
    }

    /// What is left of it from the piece on that was handed out last.
    pub(crate) fn now(&mut self) -> Along {
        let begins = self.active.begins;
        let now = Along {
            begins,
            ..self.active.after(self.cut)
        };
        // They set off once.
        self.active.begins = 0;
        now
    }

    /// What there is to do for them although there is no move.
    pub(crate) fn alone(&mut self) -> Option<Along> {
        (self.begins != 0).then(|| Along {
            begins: self.takes_begins(),
            ..Along::NONE
        })
    }

    /// The rest of the move being made is queued again at `at`.
    pub(crate) fn put_back(&mut self, at: usize, along: f32) {
        self.along[at] = self.active.after(along);
    }
}

/// A way that a motor goes by itself: Klipper's `calc_move_time`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Free {
    from: i64,
    /// Whether forwards, 1 or -1.
    way: f32,
    /// How fast at first, mm/s, how hard it accelerates, and for how long, in seconds.
    speed: f32,
    accel: f32,
    up: f32,
    /// How long it goes evenly after that, and how hard and long it slows down.
    even: f32,
    slows: f32,
    down: f32,
    /// How long it has been on its way.
    ticks: u32,
}

impl Free {
    /// So far, that fast and that hard, or at once at that speed without an acceleration.
    pub fn new(by: f32, speed: f32, accel: f32) -> Self {
        let (way, far) = (if by < 0.0 { -1.0 } else { 1.0 }, fabsf(by));
        let mut new = Self {
            from: 0,
            way,
            speed: 0.0,
            accel,
            up: 0.0,
            even: 0.0,
            slows: accel,
            down: 0.0,
            ticks: 0,
        };
        if accel <= 0.0 {
            (new.speed, new.even) = (speed, far / speed);
            return new;
        }
        let most = speed.min(sqrtf(far * accel));
        new.up = most / accel;
        new.down = new.up;
        new.even = if most > 0.0 { far / most - new.up } else { 0.0 };
        new.even = new.even.max(0.0);
        new
    }

    /// How far it is after so many seconds, in millimetres, and how fast it goes then.
    fn after(&self, seconds: f32) -> (f32, f32) {
        let up = seconds.min(self.up);
        let mut far = (self.speed + 0.5 * self.accel * up) * up;
        let mut speed = self.speed + if self.up > 0.0 { self.accel * up } else { 0.0 };
        let left = seconds - up;
        if left > 0.0 {
            let even = left.min(self.even);
            far += speed * even;
            let down = (left - even).min(self.down);
            far += (speed - 0.5 * self.slows * down) * down;
            speed -= self.slows * down;
        }
        (far, speed.max(0.0))
    }

    fn seconds(&self) -> f32 {
        self.ticks as f32 / TICK_HZ as f32
    }

    fn at(&self) -> i64 {
        let (far, _) = self.after(self.seconds());
        self.from + (f64::from(self.way * far) * f64::from(UNITS_PER_MM)) as i64
    }

    fn is_over(&self) -> bool {
        self.seconds() >= self.up + self.even + self.down
    }

    /// Comes to rest from where it is, that hard, or at once.
    fn brake(&mut self, accel: f32) {
        let (_, speed) = self.after(self.seconds());
        let down = if accel > 0.0 { speed / accel } else { 0.0 };
        *self = Self {
            from: self.at(),
            way: self.way,
            speed,
            accel: 0.0,
            up: 0.0,
            even: 0.0,
            slows: accel,
            down,
            ticks: 0,
        };
    }
}

/// One of them, as the renderer has it.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
struct Motor {
    /// Where it is meant to be, in units, and where it was up to a tenth of a second ago: what is
    /// shaped is late, and everything else is as late.
    at: i64,
    past: Room<i32>,
    /// On its way by itself, or about to.
    free: Option<Free>,
    waits: Option<Free>,
    /// It is to be where it is meant to be at once, and not as late as the rest.
    hurries: bool,
    /// Samples since it has stood still.
    still: u32,
}

/// All of them.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Motors {
    all: [Motor; LINES],
    now: usize,
    /// What the segment being made has, if anything.
    along: Option<Along>,
}

impl Motors {
    /// With [`Owns::PAST`] numbers for each.
    pub fn new(past: [Room<i32>; LINES]) -> Self {
        assert!(
            past.iter().all(|past| past.len() == KEPT),
            "as much room as it takes"
        );
        Self {
            all: past.map(|past| Motor {
                at: 0,
                past,
                free: None,
                waits: None,
                hurries: false,
                still: u32::MAX,
            }),
            now: 0,
            along: None,
        }
    }

    /// A segment begins, `ticks` ago.
    pub(crate) fn begins(&mut self, along: Option<Along>, ticks: u32) {
        self.along = along;
        let begins = along.map_or(0, |along| along.begins);
        for (i, motor) in self.all.iter_mut().enumerate() {
            if begins >> i & 1 != 0 {
                motor.set_off(ticks);
            }
        }
    }

    /// There is no segment after all, only those that set off.
    pub(crate) fn rests(&mut self, rests: bool) {
        if rests {
            self.along = None;
        }
    }

    /// The segment being made is over after so many millimetres.
    pub(crate) fn ends(&mut self, travel: f32) {
        self.go(travel);
        self.along = None;
    }

    /// So many millimetres of the segment are made.
    pub(crate) fn go(&mut self, travel: f32) {
        if let Some(along) = self.along {
            for (i, (motor, at)) in self.all.iter_mut().zip(along.at(travel)).enumerate() {
                if along.way[i] != 0.0 {
                    motor.at = at;
                }
            }
        }
    }

    /// The next sample, of so many ticks.
    pub(crate) fn next(&mut self, ticks: u32) {
        self.now = (self.now + 1) % KEPT;
        let moves = self.along.is_some();
        for motor in &mut self.all {
            let busy = moves || motor.free.is_some();
            motor.still = if busy {
                0
            } else {
                motor.still.saturating_add(1)
            };
            if let Some(free) = &mut motor.free {
                motor.at = free.at();
                if free.is_over() {
                    motor.free = None;
                    if core::mem::take(&mut motor.hurries) {
                        motor.past.fill(motor.at as i32);
                    }
                } else {
                    free.ticks += ticks;
                }
            }
            motor.past[self.now] = motor.at as i32;
        }
    }

    /// Where one is to be now that everything is that many samples late.
    pub(crate) fn at(&self, line: usize, lag: u32) -> i64 {
        let motor = &self.all[line];
        if motor.hurries {
            return motor.at;
        }
        let ago = (self.now + KEPT - lag as usize) % KEPT;
        // Only differences between them are used: none goes 2 m in 100 ms.
        let low = motor.past[ago];
        motor.at + i64::from(low.wrapping_sub(motor.at as i32))
    }

    /// Where all of them are meant to be.
    pub(crate) fn all(&self) -> [i64; LINES] {
        self.all.each_ref().map(|motor| motor.at)
    }

    /// Calls the place where one rests that.
    pub(crate) fn set(&mut self, line: usize, at: i64) {
        let motor = &mut self.all[line];
        motor.at = at;
        (motor.free, motor.waits) = (None, None);
        motor.hurries = false;
        motor.past.fill(at as i32);
    }

    /// Has one go by itself, once [`Self::begins`] or [`Self::set_off`] says so.
    pub(crate) fn free(&mut self, line: usize, free: Free) {
        self.all[line].waits = Some(free);
    }

    /// Those that wait set off now.
    pub(crate) fn set_off(&mut self) {
        self.all.iter_mut().for_each(|motor| motor.set_off(0));
    }

    /// Whether any waits.
    pub(crate) fn wait(&self) -> bool {
        self.all.iter().any(|motor| motor.waits.is_some())
    }

    /// Whether one is there, and has been for so many samples.
    pub(crate) fn is_there(&self, line: usize, tail: u32) -> bool {
        let motor = &self.all[line];
        motor.free.is_none() && motor.waits.is_none() && motor.still >= tail
    }

    /// Has one come to rest from where it really is, which is so many samples, of so many ticks,
    /// behind.
    pub(crate) fn brake(&mut self, line: usize, accel: f32, [lag, ticks]: [u32; 2]) {
        let motor = &mut self.all[line];
        motor.waits = None;
        if let Some(free) = &mut motor.free
            && !motor.hurries
        {
            free.ticks = free.ticks.saturating_sub(lag * ticks);
            free.brake(accel);
            motor.at = free.at();
            motor.hurries = true;
        }
    }

    /// All stop where they are, at once.
    pub(crate) fn halt(&mut self) {
        self.along = None;
        for line in 0..LINES {
            self.set(line, self.all[line].at);
        }
    }

    /// What the segment has goes on from here on, whatever is left of it.
    pub(crate) fn goes_on(&mut self, travel: f32) {
        self.along = self.along.map(|along| along.after(travel));
    }
}

impl Motor {
    fn set_off(&mut self, ticks: u32) {
        if let Some(free) = self.waits.take() {
            self.free = Some(Free {
                from: self.at,
                ticks,
                ..free
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_as_far_as_it_is_told() {
        for (by, speed, accel) in [
            (30.0, 20.0, 100.0),
            (-30.0, 20.0, 100.0),
            (0.5, 200.0, 1000.0),
            (12.5, 5.0, 0.0),
            (0.0, 5.0, 10.0),
        ] {
            let mut free = Free::new(by, speed, accel);
            let mut fastest = 0.0_f32;
            while !free.is_over() {
                fastest = fastest.max(free.after(free.seconds()).1);
                free.ticks += TICK_HZ / 10_000;
            }
            assert!(fabsf(crate::millimetres(free.at()) - by) < 1e-3, "{by}");
            assert!(fastest <= speed * 1.0001, "{fastest}");
        }
        // It slows down from wherever it is.
        let mut free = Free::new(100.0, 20.0, 100.0);
        free.ticks = TICK_HZ;
        let before = crate::millimetres(free.at());
        free.brake(400.0);
        free.ticks = TICK_HZ;
        let went = crate::millimetres(free.at()) - before;
        assert!(free.is_over() && fabsf(went - 0.5) < 1e-3, "{went}");
    }
}
