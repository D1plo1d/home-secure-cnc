// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Material;
use crate::shop::Drive;
use hs_cnc::{Command, NOZZLE, Reason, State};

/// Where a change of material has got to. Some steps the machine takes, some a
/// person does and says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Getting hot enough to let go of the old.
    HeatOld,
    /// Pushing the old out.
    Unload,
    /// A person takes the old spool away.
    TakeAway,
    /// Getting hot enough for the new.
    HeatNew,
    /// A person pushes the new in until it stops.
    PushIn,
    /// Pulling it down to the nozzle and through.
    Load,
    /// A person looks whether the new comes out clean.
    Look,
}

/// Walks a person through changing the material of a printer.
#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    /// Where it has got to.
    pub step: Step,
    /// What to load; nothing to only unload.
    pub to: Option<Material>,
    /// How hot to be for this step, °C.
    pub hot: f32,
    /// How hot the nozzle was asked to be before.
    before: f32,
    /// Whether this step's moves are on their way.
    moving: bool,
    /// Millimetres to push through on [`Step::Load`].
    push: f32,
}

/// How much to push through to get rid of the last colour, in millimetres.
const PURGE: f32 = 60.0;

impl Guide {
    pub(crate) fn new(
        from: Option<&Material>,
        to: Option<Material>,
        way: f32,
        drive: &mut dyn Drive,
    ) -> Option<Self> {
        if from.is_none() && to.is_none() {
            return None;
        }
        let state = drive.status().state;
        if !matches!(state, State::Idle | State::Waiting(_)) {
            return None;
        }
        let mut guide = Self {
            step: Step::HeatNew,
            hot: 0.0,
            before: match state {
                State::Waiting(_) => drive.status().heat_target[NOZZLE],
                _ => 0.0,
            },
            moving: false,
            push: way + PURGE,
            to,
        };
        // Filament that has run out has nothing left to pull back.
        let ran_out = state == State::Waiting(Reason::RanOut);
        if let Some(from) = from.filter(|_| !ran_out) {
            guide.step = Step::HeatOld;
            guide.hot = from.heat()[NOZZLE];
        } else {
            guide.hot = guide.new_heat();
        }
        drive.command(Command::Heat(NOZZLE, guide.hot)).ok()?;
        Some(guide)
    }

    fn new_heat(&self) -> f32 {
        self.to.as_ref().map_or(0.0, |m| m.heat()[NOZZLE])
    }

    /// Whether it waits for a person.
    pub fn waits(&self) -> bool {
        matches!(self.step, Step::TakeAway | Step::PushIn | Step::Look)
    }

    /// Goes on with what the machine does by itself. Returns whether it has
    /// come to a new step.
    pub(crate) fn go_on(&mut self, way: f32, drive: &mut dyn Drive) -> bool {
        let status = drive.status();
        let hot = status.heat[NOZZLE] >= self.hot - 3.0;
        let next = match self.step {
            Step::HeatOld if hot => Step::Unload,
            Step::HeatNew if hot => Step::PushIn,
            Step::Unload if !self.moving => {
                // A little forwards first, so that the tip is not a blob.
                let _ = drive.command(Command::Extrude(8.0, 3.0));
                let _ = drive.command(Command::Extrude(-(way + 20.0), 40.0));
                self.moving = true;
                return false;
            }
            Step::Load if !self.moving => {
                let quick = (self.push - PURGE).max(0.0);
                if quick > 0.0 {
                    let _ = drive.command(Command::Extrude(quick, 25.0));
                }
                let _ = drive.command(Command::Extrude(self.push - quick, 4.0));
                self.moving = true;
                return false;
            }
            Step::Unload if !status.moving => Step::TakeAway,
            Step::Load if !status.moving => Step::Look,
            _ => return false,
        };
        self.moving = false;
        self.step = next;
        true
    }

    /// A person has done their part. Returns whether that was the last step.
    pub(crate) fn done(&mut self, drive: &mut dyn Drive) -> bool {
        match self.step {
            Step::TakeAway if self.to.is_some() => {
                self.step = Step::HeatNew;
                self.hot = self.new_heat();
                let _ = drive.command(Command::Heat(NOZZLE, self.hot));
                false
            }
            Step::TakeAway | Step::Look => {
                self.leave(drive);
                true
            }
            Step::PushIn => {
                self.step = Step::Load;
                false
            }
            _ => false,
        }
    }

    /// Not clean yet: pushes some more through.
    pub(crate) fn more(&mut self) {
        if self.step == Step::Look {
            self.push = 0.5 * PURGE;
            self.step = Step::Load;
        }
    }

    /// Puts the heat back as it was.
    pub(crate) fn leave(&self, drive: &mut dyn Drive) {
        let _ = drive.command(Command::Heat(NOZZLE, self.before));
    }

    /// Whether the old is out by now.
    pub(crate) fn is_out(&self) -> bool {
        !matches!(self.step, Step::HeatOld | Step::Unload)
    }
}
