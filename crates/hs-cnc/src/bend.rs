// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2019  Eric Callahan <arksine.code@gmail.com>
// Copyright (C) 2021  Troy Jacobson <troy.d.jacobson@gmail.com>
// Copyright (C) 2019-2021  Kevin O'Connor <kevin@koconnor.net>
//
// What these do is Klipper's, from klippy/extras/skew_correction.py, exclude_object.py and
// tuning_tower.py (https://www.klipper3d.org), rewritten in Rust.

//! What is done to a move between how a job says it and how the machine makes it: objects that
//! are left out, stock that does not lie as the job has it, and axes that are not square to each
//! other. And a tower for finding out a
//! setting, which changes with the height.

use crate::Words;
use crate::gcode::Unreadable;

/// The most objects that can be left out.
pub const OUT: usize = 16;
/// The most skews with a name.
pub const SKEWS: usize = 4;
/// The longest command and parameter of a tower together, with its number.
const COMMAND: usize = 96;
/// So many moves with filament are made after the first object is left out: until then nobody
/// knows how far back the filament is.
const FIRST: u8 = 5;

/// How far X is off for each millimetre of Y and of Z, and Y for each of Z.
pub type Skew = [f64; 3];

/// Which object, by its name: [`Words::mark`] of it in capitals, and what of that fits.
pub type Object = u32;

/// See [`Object`].
pub fn object(name: &[u8]) -> Object {
    object_of(name.iter().copied())
}

pub(crate) fn object_of(name: impl Iterator<Item = u8>) -> Object {
    let mark = crate::gcode::mark(name.map(|byte| byte.to_ascii_uppercase()));
    ((mark >> 32) ^ mark) as u32
}

/// `TUNING_TOWER`.
#[derive(Clone, Copy, Debug)]
struct Tower {
    /// The command and what is between it and the number.
    text: [u8; COMMAND],
    len: usize,
    start: f64,
    factor: f64,
    band: f64,
    step: [f64; 2],
    skip: f64,
    last_z: f64,
    last: Option<f64>,
}

/// If it goes so much down, it is another print.
const CANCEL_Z_DELTA: f64 = 2.0;

impl Tower {
    fn value(&self, z: f64) -> f64 {
        let mut z = z;
        if self.skip != 0.0 {
            z = (z - self.skip).max(0.0);
        }
        let [delta, height] = self.step;
        if height != 0.0 {
            return self.start + delta * libm::floor(z / height);
        }
        if self.band != 0.0 {
            z = (libm::floor(z / self.band) + 0.5) * self.band;
        }
        self.start + z * self.factor
    }
}

/// A line of G-code.
pub(crate) struct Says {
    text: [u8; COMMAND],
    len: usize,
}

impl Says {
    pub(crate) fn text(&self) -> &[u8] {
        &self.text[..self.len]
    }
}

impl core::fmt::Write for Says {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let room = self.text.get_mut(self.len..self.len + s.len());
        room.ok_or(core::fmt::Error)?.copy_from_slice(s.as_bytes());
        self.len += s.len();
        Ok(())
    }
}

/// How the stock lies that a job is for: turned by an angle about where the machine is at zero,
/// of which this is the cosine and the sine, and then moved by so much.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lies {
    turn: [f64; 2],
    by: [f64; 2],
}

impl Lies {
    const STRAIGHT: Self = Self {
        turn: [1.0, 0.0],
        by: [0.0; 2],
    };
}

/// All of that. Places are X, Y and Z in the machine, and how much filament has gone in since
/// the job began, as the job has it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bend {
    lies: Lies,
    skew: Skew,
    /// How much higher the bed is for each millimetre of X and of Y, and at zero.
    tilt: [f64; 3],
    /// How much higher the head goes, as the frame is warmer than when it homed.
    lifts: f64,
    /// The object that the job is at, and those that are left out, each with where in the job
    /// that was said.
    here: Option<Object>,
    out: [Option<(Object, u32)>; OUT],
    /// Whether any was ever left out, whether it is in one, and how many moves are still made.
    active: bool,
    inside: bool,
    first: u8,
    /// How much further the job is than the machine.
    offset: [f64; 4],
    /// Where the job is, was when it last did something, and was when it last left something
    /// out; the most filament there was at each; and what that leaves to make up for.
    last: [f64; 4],
    /// Where the machine went for that. As long as it is there the job is exactly where it said:
    /// working it out again would be off by a hair, which is a move.
    went: [f64; 3],
    did: [f64; 4],
    left: [f64; 4],
    most: [f64; 2],
    owes: f64,
    /// Filament as the machine was told.
    told: f64,
    tower: Option<Tower>,
}

impl Bend {
    pub(crate) const NONE: Self = Self {
        lies: Lies::STRAIGHT,
        skew: [0.0; 3],
        tilt: [0.0; 3],
        lifts: 0.0,
        here: None,
        out: [None; OUT],
        active: false,
        inside: false,
        first: 0,
        offset: [0.0; 4],
        last: [0.0; 4],
        went: [f64::NAN; 3],
        did: [0.0; 4],
        left: [0.0; 4],
        most: [0.0; 2],
        owes: 0.0,
        told: 0.0,
        tower: None,
    };

    // ---- Where it is ----

    /// Where the machine is if the job is there.
    fn forth(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let Lies {
            turn: [cos, sin],
            by,
        } = self.lies;
        let [x, y] = match self.lies == Lies::STRAIGHT {
            true => [x, y],
            false => [x * cos - y * sin + by[0], x * sin + y * cos + by[1]],
        };
        let [xy, xz, yz] = self.skew;
        let [x, y] = match self.skew == [0.0; 3] {
            true => [x, y],
            false => [x - y * xy - z * (xz - xy * yz), y - z * yz],
        };
        [x, y, z + self.rises(x, y)]
    }

    /// How much higher the bed is there.
    fn rises(&self, x: f64, y: f64) -> f64 {
        let [by_x, by_y, at_zero] = self.tilt;
        x * by_x + y * by_y + at_zero + self.lifts
    }

    /// The other way round.
    fn back(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let [xy, xz, yz] = self.skew;
        let z = z - self.rises(x, y);
        let [x, y] = match self.skew == [0.0; 3] {
            true => [x, y],
            false => [x + y * xy + z * xz, y + z * yz],
        };
        let Lies {
            turn: [cos, sin],
            by,
        } = self.lies;
        match self.lies == Lies::STRAIGHT {
            true => [x, y, z],
            false => {
                let [x, y] = [x - by[0], y - by[1]];
                [x * cos + y * sin, y * cos - x * sin, z]
            }
        }
    }

    /// Where the job is if the machine is there.
    pub(crate) fn said(&self, machine: [f64; 3]) -> [f64; 3] {
        if machine == self.went {
            let [x, y, z, _] = self.last;
            return [x, y, z];
        }
        let mut at = self.back(machine);
        if self.active {
            at.iter_mut()
                .zip(self.offset)
                .for_each(|(at, by)| *at += by);
        }
        at
    }

    /// Where the machine goes if the job goes there, but for what is left out.
    pub(crate) fn goes(&self, to: [f64; 3]) -> [f64; 3] {
        self.forth(to)
    }

    /// The other way round.
    pub(crate) fn unbent(&self, machine: [f64; 3]) -> [f64; 3] {
        self.back(machine)
    }

    /// The machine is somewhere else, not by a move of the job. What was left out before that
    /// has no say in where it is any more.
    pub(crate) fn moved(&mut self) {
        self.offset[..3].fill(0.0);
        self.went = [f64::NAN; 3];
    }

    /// The machine goes there for the last move of the job.
    pub(crate) fn went(&mut self, machine: [f64; 3]) {
        self.went = machine;
    }

    // ---- What a move comes to ----

    /// Where the machine goes, and how much filament goes in, for a move of the job. Nothing if
    /// it is left out.
    pub(crate) fn take(&mut self, to: [f64; 3], extrude: f64) -> Option<([f64; 3], f64)> {
        let e = self.last[3] + extrude;
        let new = [to[0], to[1], to[2], e];
        if !self.active {
            (self.last, self.told) = (new, self.told + extrude);
            return Some((self.forth(to), extrude));
        }
        let is_out = self.first == 0 && self.here.is_some_and(|here| self.is_out(here));
        if is_out {
            self.inside = true;
            for i in 0..3 {
                self.offset[i] = new[i] - self.did[i];
            }
            self.offset[3] += extrude;
            (self.last, self.left) = (new, new);
            self.most[1] = self.most[1].max(e);
            return None;
        }
        if core::mem::take(&mut self.inside) {
            // Whatever is different between how far back the filament is in the one and in the
            // other.
            self.owes = self.most[1] - self.left[3] - (self.most[0] - self.did[3]);
        }
        if self.first > 0 && self.last[3] != e {
            self.first -= 1;
        }
        (self.last, self.did) = (new, new);
        self.most[0] = self.most[0].max(e);
        // Right after an object that was left out: up and down and filament first if the job
        // does so, and the rest with the first move across.
        if (self.offset[0] != 0.0 || self.offset[1] != 0.0) && new[..2] != self.left[..2] {
            self.offset[..3].fill(0.0);
            self.offset[3] += core::mem::take(&mut self.owes);
        }
        if self.offset[2] != 0.0 && new[2] != self.left[2] {
            self.offset[2] = 0.0;
        }
        if self.owes != 0.0 && e != self.left[3] {
            self.offset[3] += core::mem::take(&mut self.owes);
        }
        let goes: [f64; 3] = core::array::from_fn(|i| new[i] - self.offset[i]);
        let told = e - self.offset[3];
        let extrude = told - self.told;
        self.told = told;
        Some((self.forth(goes), extrude))
    }

    /// Whether the job is in an object that is left out.
    pub(crate) fn is_inside(&self) -> bool {
        self.inside
    }

    // ---- Objects ----

    fn is_out(&self, object: Object) -> bool {
        self.out.iter().flatten().any(|(out, _)| *out == object)
    }

    pub(crate) fn here(&self) -> Option<Object> {
        self.here
    }

    /// Those that are left out, each with where in the job that was said.
    pub(crate) fn out(&self) -> [Option<(Object, u32)>; OUT] {
        self.out
    }

    pub(crate) fn enter(&mut self, object: Option<Object>) {
        self.here = object;
    }

    /// Leaves an object out from here on: `at` is where in the job that is, and `machine`
    /// where the machine is. `false` if there is no room to remember it.
    pub(crate) fn leave_out(&mut self, object: Object, at: u32, machine: [f64; 3]) -> bool {
        if self.is_out(object) {
            return true;
        }
        let Some(free) = self.out.iter_mut().find(|out| out.is_none()) else {
            return false;
        };
        *free = Some((object, at));
        if !self.active {
            let [x, y, z] = self.said(machine);
            let at = [x, y, z, self.last[3]];
            (self.active, self.first) = (true, FIRST);
            (self.offset, self.most, self.owes) = ([0.0; 4], [0.0; 2], 0.0);
            (self.last, self.did, self.left) = (at, at, at);
            self.told = self.last[3];
        }
        true
    }

    /// Makes one again, or all of them.
    pub(crate) fn let_in(&mut self, object: Option<Object>) {
        for out in &mut self.out {
            if object.is_none_or(|object| out.is_some_and(|(out, _)| out == object)) {
                *out = None;
            }
        }
    }

    // ---- Heat ----

    /// How much higher the head goes from the next move on.
    pub(crate) fn set_lifts(&mut self, lifts: f64) {
        if self.lifts != lifts {
            self.lifts = lifts;
            self.went = [f64::NAN; 3];
        }
    }

    // ---- Skew ----

    pub(crate) fn skew(&self) -> Skew {
        self.skew
    }

    pub(crate) fn set_skew(&mut self, skew: Skew) {
        self.skew = skew;
        self.went = [f64::NAN; 3];
    }

    /// The stock lies so far from where the job has it, and turned by so many degrees against the
    /// clock about `zero`, the job's.
    pub(crate) fn lay(&mut self, zero: [f64; 2], by: [f64; 2], turn: f64) {
        let turn = turn.to_radians();
        let (sin, cos) = (libm::sin(turn), libm::cos(turn));
        let [x, y] = zero;
        self.lies = Lies {
            turn: [cos, sin],
            by: [
                x + by[0] - (x * cos - y * sin),
                y + by[1] - (x * sin + y * cos),
            ],
        };
        self.went = [f64::NAN; 3];
    }

    pub(crate) fn set_tilt(&mut self, tilt: [f64; 3]) {
        self.tilt = tilt;
        self.went = [f64::NAN; 3];
    }

    // ---- A tower ----

    /// `TUNING_TOWER`. `None` if it makes no sense.
    pub(crate) fn build(&mut self, words: &Words<'_>) -> Result<Option<()>, Unreadable> {
        self.tower = None;
        let or = |key| words.number(key).map(|number| number.unwrap_or(0.0));
        let mut text = Says {
            text: [0; COMMAND],
            len: 0,
        };
        let (Some(command), Some(parameter)) = (words.value("COMMAND"), words.value("PARAMETER"))
        else {
            return Ok(None);
        };
        let mut push = |byte: u8| -> Result<(), Unreadable> {
            *text.text.get_mut(text.len).ok_or(Unreadable)? = byte;
            text.len += 1;
            Ok(())
        };
        command.bytes().try_for_each(&mut push)?;
        push(b' ')?;
        parameter.bytes().try_for_each(&mut push)?;
        // A letter with a number is what other machines have as well: `M204 S1000`.
        let mut letters = command.bytes();
        let is_letter = letters.next().is_some_and(|b| b.is_ascii_alphabetic());
        if !(is_letter && letters.all(|b| b.is_ascii_digit() || b == b'.')) {
            push(b'=')?;
        }
        let tower = Tower {
            text: text.text,
            len: text.len,
            start: or("START")?,
            factor: or("FACTOR")?,
            band: or("BAND")?,
            step: [or("STEP_DELTA")?, or("STEP_HEIGHT")?],
            skip: or("SKIP")?,
            last_z: f64::NEG_INFINITY,
            last: None,
        };
        let [delta, height] = tower.step;
        let sound = tower.band >= 0.0
            && height >= 0.0
            && tower.skip >= 0.0
            && !(tower.factor != 0.0 && (height != 0.0 || delta != 0.0))
            && (delta != 0.0) == (height != 0.0);
        if !sound {
            return Ok(None);
        }
        self.tower = Some(tower);
        Ok(Some(()))
    }

    /// What a tower has the machine told before a move from `from` to `to`, which is so high as
    /// the job counts.
    pub(crate) fn tower_says(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        height: f64,
        extrude: f32,
    ) -> Option<Says> {
        let tower = self.tower.as_mut()?;
        if extrude <= 0.0 || to[2] == tower.last_z || to == from {
            return None;
        }
        if to[2] < tower.last_z - CANCEL_Z_DELTA {
            self.tower = None;
            return None;
        }
        tower.last_z = to[2];
        let value = tower.value(height);
        if tower.last == Some(value) {
            return None;
        }
        tower.last = Some(value);
        let mut says = Says {
            text: tower.text,
            len: tower.len,
        };
        use core::fmt::Write;
        write!(says, "{value:.9}").ok()?;
        Some(says)
    }
}

/// How far a square that was printed is off: the lengths of its diagonals and of a side.
/// `None` if there is no such square.
pub(crate) fn skew_of([ac, bd, ad]: [f64; 3]) -> Option<f64> {
    let side = libm::sqrt(2.0 * ac * ac + 2.0 * bd * bd - 4.0 * ad * ad) / 2.0;
    let angle = libm::acos((ac * ac - side * side - ad * ad) / (2.0 * side * ad));
    let skew = libm::tan(core::f64::consts::FRAC_PI_2 - angle);
    skew.is_finite().then_some(skew)
}

/// The plane that is closest to places on a bed: how much it rises for each millimetre of X
/// and of Y, and how high it is at zero. `None` if they are on one line.
pub(crate) fn plane(places: impl Iterator<Item = [f32; 3]>) -> Option<[f64; 3]> {
    let mut all = [[0.0; 4]; 3];
    for [x, y, z] in places {
        let [x, y, z] = [x, y, z].map(f64::from);
        for (row, by) in all.iter_mut().zip([x, y, 1.0]) {
            for (sum, of) in row.iter_mut().zip([x, y, 1.0, z]) {
                *sum += by * of;
            }
        }
    }
    for i in 0..3 {
        let most = (i..3).max_by(|a, b| all[*a][i].abs().total_cmp(&all[*b][i].abs()))?;
        all.swap(i, most);
        let row = all[i];
        if row[i].abs() < 1e-6 {
            return None;
        }
        for (k, other) in all.iter_mut().enumerate() {
            if k != i {
                let share = other[i] / row[i];
                other.iter_mut().zip(row).for_each(|(a, b)| *a -= share * b);
            }
        }
    }
    Some([0, 1, 2].map(|i| all[i][3] / all[i][i]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skewed_square_is_square_again() {
        let mut bend = Bend::NONE;
        assert!(
            skew_of([100.0, 100.0, 70.710_678_118_654_76])
                .unwrap()
                .abs()
                < 1e-9
        );
        let skew = skew_of([140.4, 142.8, 99.8]).unwrap();
        bend.set_skew([skew, 0.01, -0.02]);
        let at = [10.0, 20.0, 30.0];
        let back = bend.said(bend.goes(at));
        assert!(back.iter().zip(at).all(|(a, b)| (a - b).abs() < 1e-9));
    }

    #[test]
    fn a_plane_is_found() {
        let high = |x: f32, y: f32| [x, y, 0.01 * x - 0.02 * y + 0.5];
        let places = [
            high(0.0, 0.0),
            high(100.0, 10.0),
            high(20.0, 200.0),
            high(90.0, 90.0),
        ];
        let found = plane(places.into_iter()).unwrap();
        assert!(
            found
                .iter()
                .zip([0.01, -0.02, 0.5])
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
        assert!(plane([high(0.0, 0.0), high(1.0, 1.0), high(2.0, 2.0)].into_iter()).is_none());
        let mut bend = Bend::NONE;
        bend.set_tilt(found);
        let at = [30.0, 40.0, 1.0];
        assert!((bend.goes(at)[2] - 1.0 - 0.0).abs() < 1e-4);
        assert!((bend.said(bend.goes(at))[2] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_tower_changes_with_the_height() {
        let mut bend = Bend::NONE;
        let words = Words::read(
            b"TUNING_TOWER COMMAND=SET_PRESSURE_ADVANCE PARAMETER=ADVANCE START=0 FACTOR=.005",
        )
        .unwrap();
        assert_eq!(bend.build(&words), Ok(Some(())));
        let from = [0.0, 0.0, 1.0];
        let to = [1.0, 0.0, 2.0];
        assert!(bend.tower_says(from, to, 2.0, 0.0).is_none());
        let says = bend.tower_says(from, to, 2.0, 1.0).unwrap();
        assert_eq!(says.text(), b"SET_PRESSURE_ADVANCE ADVANCE=0.010000000");
        assert!(bend.tower_says(to, [2.0, 0.0, 2.0], 2.0, 1.0).is_none());
        // Another print begins.
        assert!(bend.tower_says(to, [2.0, 0.0, -0.1], 0.0, 1.0).is_none());
        assert!(bend.tower.is_none());
        let words = Words::read(b"TUNING_TOWER COMMAND=M204 PARAMETER=S STEP_DELTA=1").unwrap();
        assert_eq!(bend.build(&words), Ok(None));
    }
}
