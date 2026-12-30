// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018  Maks Zolin <mzolin@vorondesign.com>
// Copyright (C) 2018-2019  Kevin O'Connor <kevin@koconnor.net>
//
// What is made of a gantry that hangs askew is Klipper's, from klippy/extras/z_tilt.py and
// quad_gantry_level.py (https://www.klipper3d.org), rewritten in Rust.

//! More motors than four.
//!
//! The engine makes four *lines* of pulses: X, Y and Z, or what stands for them, and the
//! filament. Any number of motors can go by one of them, and which ones do changes only while
//! everything rests: [`Driven`]. Two motors that lift the same gantry are one line. To put it
//! straight all but one of them are let go of for a moment.

use crate::HomeConfig;
use crate::controller::Trouble;
use hs_motion::{Kinematics, Share};

/// The most motors besides the first of each line.
pub const MORE_MOTORS: usize = 12;
/// All of them. The first four are those of the lines.
pub const MOTORS: usize = LINES + MORE_MOTORS;
/// The most motors that lift the same thing.
pub const LIFTS: usize = 6;
const LINES: usize = hs_motion::AXES;

/// What a motor is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// The same as the first of its line, together with it: `[stepper_z1]`.
    Joins,
    /// Another carriage of an axis: `[dual_carriage]`.
    Carriage,
    /// Another print head's, by its number from one on: `[extruder1]`.
    Extruder(u8),
    /// `[extruder_stepper name]`: it helps this extruder at first, if any.
    Helps(Option<u8>),
    /// `[manual_stepper name]`: how fast it goes, and how hard it accelerates, unless it is
    /// told otherwise, and how far down and up it may go.
    Manual([f32; 2], [f32; 2]),
}

/// The most print heads.
pub const EXTRUDERS: usize = 4;

/// What an extruder pushes filament with, and how it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feeder {
    /// Its heater: one of [`HEATERS`](crate::HEATERS).
    pub heater: u8,
    /// Its motor, one of [`MOTORS`], if it has one of its own.
    pub motor: Option<u8>,
    /// Pressure advance in seconds, and the window to smooth it over.
    pub press: [f32; 2],
    /// Fastest and hardest it goes alone, and fastest while the head goes across: see
    /// [`Limits`](hs_motion::Limits).
    pub speed: f32,
    /// See [`Self::speed`].
    pub accel: f32,
    /// See [`Self::speed`].
    pub feed: f32,
    /// Largest sudden change of its speed.
    pub jump: f32,
    /// Filament is not pushed through a nozzle colder than this, °C.
    pub coldest: f32,
}

/// The most carriages: those of X, Y and Z, and others on the same axes: `[dual_carriage]`.
pub const CARRIAGES: usize = 7;
/// So much for each of them.
pub type ByCarriage<T> = [T; CARRIAGES];

/// A carriage of an axis that has more than one, which go by themselves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Carriage {
    /// What a line calls it: [`Words::mark`](crate::Words).
    pub mark: u64,
    /// The axis: X or Y.
    pub axis: u8,
    /// The motor with whose switch it finds its place, one of [`MOTORS`], if that is not the axis's own.
    pub motor: Option<u8>,
    /// How far down and up it gets.
    pub reach: [f32; 2],
    /// How it finds its place.
    pub home: HomeConfig,
    /// The one that it may run into, and how close it may come to that.
    pub beside: Option<(u8, f32)>,
}

/// The carriages of axes that have more than one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Carriages {
    /// The first three are those of X, Y and Z, if there are others on theirs.
    pub all: ByCarriage<Option<Carriage>>,
    /// In which order Klipper has them, as places in [`Self::all`].
    pub order: ByCarriage<Option<u8>>,
}

impl Carriages {
    /// Those of an axis, in that order.
    pub fn on(&self, axis: usize) -> impl Iterator<Item = (usize, &Carriage)> {
        self.in_order()
            .filter(move |(_, one)| usize::from(one.axis) == axis)
    }

    /// All of them, in that order.
    pub fn in_order(&self) -> impl Iterator<Item = (usize, &Carriage)> {
        let order = self.order.iter().flatten().map(|at| usize::from(*at));
        order.filter_map(|at| Some((at, self.all.get(at)?.as_ref()?)))
    }
}

/// How much of X, Y and Z the motors go by, and of other carriages, on machines whose motors move
/// more than one of these: that changes with which carriage is in use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rows {
    /// The first three lines.
    pub first: [ByCarriage<f32>; 3],
    /// Those of [`MachineConfig::more`](hs_motion::MachineConfig).
    pub more: [Option<ByCarriage<f32>>; hs_motion::LINES],
    /// The axis of each carriage.
    pub axes: ByCarriage<u8>,
}

/// So much of X, Y, Z and the second carriage.
const fn row([x, y, z, second]: [f32; 4]) -> ByCarriage<f32> {
    [x, y, z, second, 0.0, 0.0, 0.0]
}

impl Rows {
    /// Those of a hybrid of CoreXY or CoreXZ with two carriages along X.
    pub(crate) fn of(kinematics: Kinematics) -> Option<Self> {
        let (first, second) = match kinematics {
            Kinematics::HybridCoreXy => ([1.0, -1.0, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0]),
            Kinematics::HybridCoreXz => ([1.0, 0.0, -1.0, 0.0], [0.0, 0.0, 1.0, 1.0]),
            _ => return None,
        };
        let mut more = [None; hs_motion::LINES];
        more[0] = Some(row(second));
        Some(Self {
            first: [
                row(first),
                row([0.0, 1.0, 0.0, 0.0]),
                row([0.0, 0.0, 1.0, 0.0]),
            ],
            more,
            axes: Self::AXES,
        })
    }

    /// The axes of the first three, and all others on X.
    pub(crate) const AXES: ByCarriage<u8> = [0, 1, 2, 0, 0, 0, 0];
    /// Only the first three are in use.
    pub(crate) const FIRST: ByCarriage<f32> = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];

    /// What such a motor goes by if every carriage goes so far for each millimetre that the head does along the axis of
    /// that.
    pub(crate) fn share(&self, by: &ByCarriage<f32>, goes: &ByCarriage<f32>) -> Share {
        let mut of = [0.0; 3];
        for ((by, goes), axis) in by.iter().zip(goes).zip(self.axes) {
            of[usize::from(axis)] += by * goes;
        }
        Share::new(of)
    }
}

/// A motor that is not the first of its line: `[stepper_z1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motor {
    /// Of its section's name, whole, and without what comes before a space:
    /// [`Words::mark`](crate::Words).
    pub marks: [u64; 2],
    /// What it is for.
    pub role: Role,
    /// The line that it goes by: X, Y, Z or the filament, or one of
    /// [`MachineConfig::more`](hs_motion::MachineConfig), and it may be the first of that.
    pub line: u8,
    /// Whether it turns the other way for the same pulses.
    pub turned: bool,
    /// How many steps it makes for a millimetre, and for a turn of what it drives, if it goes by
    /// the line of the filament.
    pub steps: f32,
    /// See [`Self::steps`].
    pub turn: f32,
    /// Its step and its direction pin, of [`SPARE_PINS`](crate::SPARE_PINS), if it is wired to
    /// this chip.
    pub pins: Option<[u8; 2]>,
    /// Its own switch, if it has one: the pin, if that is one of those too, and whether that is
    /// connected to ground when it is pressed.
    pub switch: Option<(Option<u8>, bool)>,
}

/// Which motors go by their lines, as bits: the first four are those of the lines, and then
/// come those of [`Profile::motors`](crate::Profile). The others stand still.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Driven {
    /// Those that do.
    pub on: u16,
    /// Those that do the other way round than they usually would.
    pub turned: u16,
}

impl Driven {
    /// The first of each line, and nobody else.
    pub const FIRST: Self = Self {
        on: (1 << LINES) - 1,
        turned: 0,
    };

    /// Whether this one goes.
    pub fn has(&self, motor: usize) -> bool {
        self.on >> motor & 1 != 0
    }
}

/// How the motors that lift a gantry, or a bed, find out how far each has to go for that to
/// be straight: `[z_tilt]` or `[quad_gantry_level]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gantry {
    /// Where each motor is, in the order of their names, for a bed or a gantry that is stiff;
    /// or two corners of one that can twist, at whose four corners the motors are.
    pub at: [Option<[f32; 2]>; LIFTS],
    /// How much one of them may have to go at most, if it can twist.
    pub twists: Option<f32>,
    /// How high above the bed the nozzle goes between the places, and how fast, in millimetres
    /// and per second.
    pub across: [f32; 2],
    /// How often to feel again whether it is straight now, and how much the places may differ
    /// then, in millimetres.
    pub retries: u8,
    /// See [`Self::retries`].
    pub tolerance: f32,
}

/// How far each motor has to go up for the gantry to be straight. `places` are where the bed
/// was felt, by the probe, and how high it seems to be there. `above` is
/// [`Gantry::across`]'s height.
pub(crate) fn straighten(gantry: &Gantry, places: &[[f32; 3]]) -> Result<[f64; LIFTS], Trouble> {
    let mut out = [0.0; LIFTS];
    let at = |i: usize| gantry.at[i].unwrap_or_default().map(f64::from);
    let Some(most) = gantry.twists else {
        let [across, along, up] = lean(places);
        for (out, at) in out.iter_mut().zip(gantry.at.iter().flatten()) {
            *out = f64::from(at[0]) * across + f64::from(at[1]) * along + up;
        }
        return Ok(out);
    };
    let [a, b, c, d] = *places else {
        return Err(Trouble::CannotDo);
    };
    // As seen from the gantry.
    let seen = |[x, _, z]: [f32; 3]| [f64::from(x), f64::from(gantry.across[0]) - f64::from(z)];
    let line = |p: [f64; 2], q: [f64; 2]| {
        if p[1] == q[1] {
            return [0.0, p[1]];
        }
        let slope = (q[1] - p[1]) / (q[0] - p[0]);
        [slope, p[1] - slope * p[0]]
    };
    let on = |line: [f64; 2], x: f64| line[0] * x + line[1];
    let (front, back) = (line(seen(a), seen(d)), line(seen(b), seen(c)));
    let side = |x: f64| {
        line(
            [f64::from(a[1]), on(front, x)],
            [f64::from(b[1]), on(back, x)],
        )
    };
    let ([x0, y0], [x1, y1]) = (at(0), at(1));
    let (left, right) = (side(x0), side(x1));
    let high = [on(left, y0), on(left, y1), on(right, y1), on(right, y0)];
    let middle = high.iter().sum::<f64>() / 4.0;
    for (out, high) in out.iter_mut().zip(high) {
        *out = middle - high;
        if out.is_nan() || *out > f64::from(most) {
            return Err(Trouble::Askew);
        }
    }
    Ok(out)
}

/// The plane that is closest to these places: how much it rises for each millimetre of X and
/// of Y, and how high it is at zero. What the places say nothing about is zero.
fn lean(places: &[[f32; 3]]) -> [f64; 3] {
    // Klipper's `gaussian_solve`, for 1, X and Y.
    let (mut m, mut ends) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for place in places {
        let [x, y, z] = place.map(f64::from);
        let by = [1.0, x, y];
        for i in 0..3 {
            for k in 0..3 {
                m[i][k] += by[i] * by[k];
            }
            ends[i] += by[i] * z;
        }
    }
    for i in (0..3).rev() {
        let mut most = 0;
        for j in 1..=i {
            if libm::fabs(m[j][i]) > libm::fabs(m[most][i]) {
                most = j;
            }
        }
        m.swap(i, most);
        ends.swap(i, most);
        let share = match libm::fabs(m[i][i]) < 1e-10 {
            true => 0.0,
            false => 1.0 / m[i][i],
        };
        m[i].iter_mut().for_each(|of| *of *= share);
        ends[i] *= share;
        for j in 0..i {
            let by = m[j][i];
            for k in 0..i {
                m[j][k] -= by * m[i][k];
            }
            ends[j] -= by * ends[i];
        }
    }
    for i in 1..3 {
        for k in 0..i {
            ends[i] -= m[i][k] * ends[k];
        }
    }
    [ends[1], ends[2], ends[0]]
}

/// Whether to feel once more if it is straight now: Klipper's `RetryHelper`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tries {
    pub(crate) most: u8,
    pub(crate) tolerance: f32,
    pub(crate) done: u8,
    before: Option<f32>,
    worse: u8,
}

impl Tries {
    pub(crate) fn new(most: u8, tolerance: f32) -> Self {
        Self {
            most,
            tolerance,
            done: 0,
            before: None,
            worse: 0,
        }
    }

    /// `off` is by how much the places differed before it was put straight. Whether that is to
    /// be done again.
    pub(crate) fn again(&mut self, off: f32) -> Result<bool, Trouble> {
        if self.most == 0 {
            return Ok(false);
        }
        let off = libm::roundf(off * 1e6) / 1e6;
        if self.before.is_some_and(|b| b != 0.0 && off > b + 1e-7) {
            self.worse += 1;
        } else {
            self.worse = self.worse.saturating_sub(1);
        }
        self.before = Some(off);
        if self.worse > 1 {
            return Err(Trouble::Askew);
        }
        if off <= self.tolerance {
            return Ok(false);
        }
        self.done += 1;
        match self.done > self.most {
            true => Err(Trouble::Askew),
            false => Ok(true),
        }
    }
}

/// What a job says to what drives a motor: `SET_TMC_CURRENT` and the like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    /// Which motor: those of the four lines first, and then [`Profile::motors`].
    ///
    /// [`Profile::motors`]: crate::Profile
    pub motor: u8,
    /// That.
    pub says: Drives,
}

/// See [`Drive`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drives {
    /// As its settings have it.
    AsSetUp,
    /// All that it knows once more: `INIT_TMC`.
    Again,
    /// So many amperes, and while it holds, if they are to be others.
    Amperes([Option<f32>; 2]),
    /// This field of its registers, by [`Words::mark`](crate::Words::mark) of its name in small
    /// letters.
    Field(u64, i32),
    /// The same, as the time that a step takes at so many mm/s.
    Speed(u64, f32),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gantry(at: &[[f32; 2]], twists: Option<f32>) -> Gantry {
        let mut all = [None; LIFTS];
        for (to, at) in all.iter_mut().zip(at) {
            *to = Some(*at);
        }
        Gantry {
            at: all,
            twists,
            across: [5.0, 50.0],
            retries: 0,
            tolerance: 0.0,
        }
    }

    #[test]
    fn two_motors_need_places_along_one_line_only() {
        let two = gantry(&[[-50.0, 100.0], [250.0, 100.0]], None);
        let high = |x: f32| [x, 100.0, 0.002 * x - 0.1];
        let up = straighten(&two, &[high(30.0), high(170.0)]).unwrap();
        // As Klipper has it: what one line says about Y as well it shares between both.
        assert!((up[0] - (0.002 * -50.0 - 0.1)).abs() < 1e-6, "{up:?}");
        assert!((up[1] - (0.002 * 250.0 - 0.1)).abs() < 1e-6, "{up:?}");
    }

    #[test]
    fn a_gantry_that_twists_has_four_corners() {
        let corners = gantry(&[[-60.0, -10.0], [360.0, 370.0]], Some(4.0));
        let high = |x: f32, y: f32| 0.001 * x - 0.002 * y + 0.000_005 * x * y;
        let places = [[50.0, 25.0], [50.0, 225.0], [250.0, 225.0], [250.0, 25.0]];
        let places = places.map(|[x, y]| [x, y, high(x, y)]);
        let up = straighten(&corners, &places).unwrap();
        let at = [
            [-60.0, -10.0],
            [-60.0, 370.0],
            [360.0, 370.0],
            [360.0, -10.0],
        ];
        let there = at.map(|[x, y]| f64::from(high(x, y)));
        let middle = there.iter().sum::<f64>() / 4.0;
        for (up, there) in up.iter().zip(there) {
            assert!((up - (there - middle)).abs() < 1e-4, "{up} {there}");
        }
        let tight = Gantry {
            twists: Some(0.1),
            ..corners
        };
        assert_eq!(straighten(&tight, &places), Err(Trouble::Askew));
    }

    #[test]
    fn it_gives_up_when_it_gets_worse() {
        let mut tries = Tries::new(5, 0.01);
        assert_eq!(tries.again(0.5), Ok(true));
        assert_eq!(tries.again(0.6), Ok(true));
        assert_eq!(tries.again(0.7), Err(Trouble::Askew));
        let mut tries = Tries::new(1, 0.01);
        assert_eq!(tries.again(0.5), Ok(true));
        assert_eq!(tries.again(0.005), Ok(false));
        assert_eq!(Tries::new(0, 0.0).again(3.0), Ok(false));
    }
}
