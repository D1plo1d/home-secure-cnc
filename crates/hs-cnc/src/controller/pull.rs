// SPDX-License-Identifier: AGPL-3.0-or-later

//! A nozzle that is empty between two prints: with nothing in it nothing drips while it warms up and feels the bed.
//!
//! A macro of the name [`EMPTIES`] pulls the filament out of the nozzle once a print is over, or has been given up. How
//! far each filament is back is remembered, also over a restart, and it is pushed in again before the first that comes out
//! next, wherever that is. The idea is Prusa's (`src/feature/auto_retract` of Prusa-Firmware-Buddy).
//!
//! Without such a macro none of this happens.

use super::{Controller, Ended, FRESH, Kind, Modes, Pending, State, Trouble};
use hs_motion::Beam;

/// Runs after each print.
pub(super) const EMPTIES: &[u8] = b"EMPTY_NOZZLE";

/// Of how many tools that is known.
pub const NOZZLES: usize = 8;

/// How far it has to be back to be out of what gets hot, in millimetres: Prusa's `full_retract_distance`.
pub const OUT: f32 = 20.0;
/// How fast it goes in again, in mm/s.
pub(super) const BACK: f32 = 25.0;
/// How fast that shuts the lock of a tool, and goes back: `E_LOCK_FEEDRATE` and `E_FULL_OPEN_FEEDRATE`.
const LOCKS: f32 = 40.0;

/// How far the filaments are back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulled {
    /// Another number whenever there is something to remember. Nothing was said yet if zero.
    pub count: u32,
    /// In millimetres, of each tool. Less than nothing if nobody knows.
    pub by: [f32; NOZZLES],
}

impl Pulled {
    /// Nobody knows anything.
    pub const NONE: Self = Self {
        count: 0,
        by: [-1.0; NOZZLES],
    };
}

/// See [`self`].
#[derive(Clone, Copy, Debug)]
pub(super) struct Pull {
    /// What is to be remembered.
    pub kept: Pulled,
    /// How far each is back as moves are read, if that is known.
    by: [Option<f32>; NOZZLES],
    /// Which are pushed in before something is to come out: bits.
    waits: u8,
    /// Which one is in the print head.
    tool: Option<u8>,
    /// How hot the nozzle was to be as something came out last, in this job.
    pub hot: f32,
    /// How much has to be pushed before anything is pulled, so that the lock of a tool is shut for good, and how much of
    /// that is to go back.
    lock: [f32; 2],
    /// The move that comes once it is in.
    pub then: Option<Pending>,
    /// The macro has run in this job, and what came before that.
    ends: Option<Option<Ended>>,
}

impl Pull {
    pub const NONE: Self = Self {
        kept: Pulled::NONE,
        by: [None; NOZZLES],
        waits: 0,
        tool: Some(0),
        hot: 0.0,
        lock: [0.0; 2],
        then: None,
        ends: None,
    };

    fn at(&self) -> Option<usize> {
        self.tool.map(usize::from).filter(|at| *at < NOZZLES)
    }

    fn waits(&self) -> Option<(usize, f32)> {
        let at = self.at().filter(|at| self.waits & 1 << at != 0)?;
        Some((at, self.by[at]?))
    }

    /// How far the filament in the print head is back, if that is known.
    pub fn now(&self) -> Option<f32> {
        self.by[self.at()?]
    }

    /// So much goes in, or out again.
    pub fn went(&mut self, by: f32) {
        let Some(at) = self.at() else { return };
        match &mut self.by[at] {
            Some(back) => *back = (*back - by).max(0.0),
            // It is in the nozzle now.
            it @ None if by > 0.0 => {
                *it = Some(0.0);
                self.keep();
            }
            None => {}
        }
    }

    fn keep(&mut self) {
        let mut by = [-1.0; NOZZLES];
        for (at, by) in by.iter_mut().enumerate() {
            *by = match (self.by[at], self.waits & 1 << at != 0) {
                (Some(back), true) => back,
                (Some(_), false) => 0.0,
                (None, _) => -1.0,
            };
        }
        if by != self.kept.by {
            self.kept = Pulled {
                count: self.kept.count.wrapping_add(1).max(1),
                by,
            };
        }
    }

    /// Those that are back are pushed in before anything comes out.
    fn settle(&mut self) {
        for (at, by) in self.by.iter().enumerate() {
            self.waits |= u8::from(by.is_some_and(|by| by > 0.0)) << at;
        }
        self.keep();
    }

    /// Nobody knows where the one in the print head is any more.
    fn lose(&mut self) {
        if let Some((at, _)) = self.waits() {
            self.by[at] = None;
            self.waits &= !(1 << at);
            self.keep();
        }
    }

    /// What was remembered. Nothing if something has happened since.
    pub fn know(&mut self, by: &[f32; NOZZLES]) {
        if self.kept.count == 0 {
            self.by = by.map(|by| Some(by).filter(|by| (0.0..=1000.0).contains(by)));
            self.settle();
            self.kept.count = self.kept.count.max(1);
        }
    }
}

impl<const N: usize> Controller<N> {
    /// Whether a nozzle is emptied after a print.
    fn empties(&self) -> bool {
        self.tool == Kind::Printer && self.names.has(EMPTIES)
    }

    /// Before so much is pushed or pulled: how much goes in first, and how much of it is left.
    pub(super) fn pushes_back(&mut self, extrude: f32) -> (f32, f32) {
        let Some((at, by)) = self.empty.waits().filter(|_| self.empties()) else {
            return (0.0, extrude);
        };
        if extrude > 0.0 {
            (self.empty.by[at], self.empty.waits) = (Some(0.0), self.empty.waits & !(1 << at));
            self.empty.keep();
            (by, extrude)
        } else if extrude < 0.0 && self.job {
            // It is further back than that already, and might come out of the gears.
            (0.0, 0.0)
        } else {
            if extrude < 0.0 {
                self.empty.lose();
            }
            (0.0, extrude)
        }
    }

    /// A tool that was just taken comes off if the filament is pulled before some was pushed: Prusa's `INDXToolLockHack`.
    /// What is to be done first, if so much is pushed or pulled: how much, and how fast.
    fn locks(&mut self, extrude: f32) -> Option<(f32, f32)> {
        let [shut, back] = &mut self.empty.lock;
        if *back > 0.0 {
            return Some((-core::mem::take(back), LOCKS));
        }
        if extrude < 0.0 && *shut > 0.0 {
            *back = core::mem::take(shut);
            return Some((*back, LOCKS));
        }
        *shut = (*shut - extrude.max(0.0)).max(0.0);
        None
    }

    /// The same for a move of a job. `true` if it waits for that.
    pub(super) fn pushes_first(&mut self, pending: Pending) -> Result<bool, Trouble> {
        while let Some((by, speed)) = self.locks(pending.extrude) {
            let before = self.empty.by;
            let at = self.exact_end();
            self.push_exactly(at, by, speed, Beam::Off)?;
            self.empty.by = before;
            if !self.is_beside() {
                self.empty.then = Some(pending);
                return Ok(true);
            }
        }
        let (by, _) = self.pushes_back(pending.extrude);
        if by <= 0.0 {
            return Ok(false);
        }
        let at = self.exact_end();
        let speed = BACK;
        self.push_exactly(at, by, speed, Beam::Off)?;
        match self.is_beside() {
            true => Ok(false),
            false => {
                self.empty.then = Some(pending);
                Ok(true)
            }
        }
    }

    /// The same before the app pushes or pulls so much.
    pub(super) fn locks_first(&mut self, by: f32) -> [Option<(f32, f32)>; 2] {
        let shut = self.locks(by);
        [shut, shut.and_then(|_| self.locks(by))]
    }

    /// `FILAMENT_PULLED [TOOL=] [LENGTH=]`: which filament is in the print head from now on, or none if less than zero, and
    /// how far it is back; by what it has moved if nobody says that.
    /// `LOCK`: how much is to be pushed before any is pulled.
    pub(super) fn is_pulled(&mut self, tool: Option<f32>, length: Option<f32>, lock: Option<f32>) {
        if let Some(lock) = lock {
            self.empty.lock = [lock, 0.0];
        }
        if let Some(tool) = tool {
            self.empty.tool = (0.0..NOZZLES as f32).contains(&tool).then_some(tool as u8);
        }
        if let (Some(at), Some(length)) = (self.empty.at(), length) {
            self.empty.by[at] = Some(length).filter(|length| *length >= 0.0);
            self.empty.waits &= !(1 << at);
        }
        if tool.is_none() && lock.is_none() || length.is_some() {
            self.empty.settle();
        }
    }

    /// A new job.
    pub(super) fn pull_begins(&mut self) {
        (self.empty.hot, self.empty.ends) = (0.0, None);
    }

    /// Something of the job is pushed out, or back.
    pub(super) fn notes_pull(&mut self, extrude: f32) {
        self.empty.went(extrude);
        if extrude > 0.0 && self.job {
            let nozzle = self.nozzle();
            let to = self.heaters[nozzle].map_or(0.0, |heater| heater.target());
            if to > 0.0 {
                self.empty.hot = to;
            }
        }
    }

    /// A print is over, or was given up. `true` if the nozzle is emptied first.
    pub(super) fn empties_first(&mut self, ended: Option<Ended>) -> bool {
        if !self.empties() || !self.job {
            return false;
        }
        self.empty.settle();
        if self.empty.ends.is_some() || self.is_reading() {
            return false;
        }
        self.empty.ends = Some(ended);
        self.modes = Modes {
            idle: self.modes.idle,
            smooth: self.modes.smooth,
            shaping: self.modes.shaping,
            ..FRESH
        };
        self.fed_from = self.fed_to;
        self.len = self.fed_to;
        self.line_len = 0;
        self.state = State::Running;
        self.speed = 1.0;
        self.call(EMPTIES);
        true
    }

    /// How a job ends that has its nozzle emptied by now.
    pub(super) fn ended_before(&self) -> Option<Ended> {
        self.empty.ends.flatten()
    }
}
