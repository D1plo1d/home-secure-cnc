// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::shop::Drive;
use crate::{Material, RollId};
use hs_cnc::{Command, NOZZLE, Reason, State, Status};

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
    /// Where in the machine, counted from 0.
    pub spot: usize,
    /// The roll that is on.
    pub roll: Option<RollId>,
    /// The roll that comes off, from when it is out until a person has taken it away.
    pub old: Option<RollId>,
    /// Hardly anything is left on that one, as far as the machine can tell.
    pub spent: bool,
    /// How hot to be for this step, °C.
    pub hot: f32,
    /// How hot for the new, if its tag says so, or 0.
    new: f32,
    /// How hot the nozzle was asked to be before.
    before: f32,
    /// Whether this step's moves are on their way.
    moving: bool,
    /// Millimetres to push through on [`Step::Load`].
    push: f32,
}

/// How much to push through to get rid of the last colour, in millimetres.
const PURGE: f32 = 60.0;

/// The heater of the print head in use, how hot that is, how hot it should be, and how hot when the
/// job goes on.
fn nozzle(status: &Status) -> (usize, [f32; 3]) {
    match status.nozzle {
        (0, _) => {
            let all = [status.heat, status.heat_target, status.heat_again];
            (NOZZLE, all.map(|heat| heat[NOZZLE]))
        }
        (which, heat) => (which.into(), heat),
    }
}

/// Whether the filament in a place is back from the nozzle, out of what gets hot.
fn is_out(status: &Status, spot: usize) -> bool {
    let by = status.pulled.by.get(spot);
    by.is_some_and(|by| *by >= hs_cnc::OUT_OF_HEAT)
}

impl Guide {
    /// `spot`: where in the machine. `head`: which print head that is, if it has several. `hots`: how hot for the old
    /// and the new, if somebody has said, or 0.
    pub(crate) fn new(
        (spot, head): (usize, Option<u8>),
        from: Option<&Material>,
        to: Option<(Material, RollId)>,
        hots: [f32; 2],
        way: f32,
        drive: &mut dyn Drive,
    ) -> Option<Self> {
        if from.is_none() && to.is_none() {
            return None;
        }
        let state = drive.status().state;
        if !matches!(state, State::Idle | State::Waiting(_))
            || state == State::Waiting(Reason::Height)
        {
            return None;
        }
        if let Some(head) = head.filter(|head| *head != drive.status().feed) {
            // In the middle of a job the one in use has to stay that.
            drive.command(Command::Head(head)).ok()?;
        }
        let status = drive.status();
        let (heater, [_, target, again]) = nozzle(&status);
        let (to, roll) = to.unzip();
        let mut guide = Self {
            step: Step::HeatNew,
            hot: 0.0,
            before: match state {
                // It may be off by now, as it has waited for long.
                State::Waiting(_) => target.max(again),
                _ => 0.0,
            },
            spot,
            roll,
            old: None,
            spent: false,
            moving: false,
            push: way + PURGE,
            new: hots[1],
            to,
        };
        // Also of one that has run out there is a piece in the machine.
        if let Some(from) = from {
            guide.step = Step::HeatOld;
            // What is out of the nozzle already needs no heat.
            let is_out = state == State::Idle && is_out(&status, spot);
            guide.hot = match hots[0] {
                _ if is_out => 0.0,
                0.0 => from.heat()[NOZZLE],
                hot => hot,
            };
        } else {
            guide.hot = guide.new_heat();
        }
        drive.command(Command::Heat(heater, guide.hot)).ok()?;
        Some(guide)
    }

    fn new_heat(&self) -> f32 {
        match &self.to {
            Some(_) if self.new > 0.0 => self.new,
            to => to.as_ref().map_or(0.0, |m| m.heat()[NOZZLE]),
        }
    }

    /// Whether it waits for a person.
    pub fn waits(&self) -> bool {
        matches!(self.step, Step::TakeAway | Step::PushIn | Step::Look)
    }

    /// Goes on with what the machine does by itself. Returns whether it has
    /// come to a new step.
    pub(crate) fn go_on(&mut self, way: f32, drive: &mut dyn Drive) -> bool {
        let status = drive.status();
        let (heater, [now, target, _]) = nozzle(&status);
        let hot = now >= self.hot - 3.0;
        let next = match self.step {
            Step::HeatOld if hot => Step::Unload,
            Step::HeatNew if hot => Step::PushIn,
            Step::Unload if !self.moving && hot => {
                // A little forwards first, so that the tip is not a blob.
                if self.hot > 0.0 {
                    let _ = drive.command(Command::Extrude(8.0, 3.0));
                }
                let _ = drive.command(Command::Extrude(-(way + 20.0), 40.0));
                self.moving = true;
                return false;
            }
            // It may have gone cold while nobody was there.
            Step::Load | Step::Unload if target < self.hot => {
                let _ = drive.command(Command::Heat(heater, self.hot));
                return false;
            }
            Step::Load if !self.moving && !hot => return false,
            Step::Load if !self.moving => {
                let quick = (self.push - PURGE).max(0.0);
                if quick > 0.0 {
                    let _ = drive.command(Command::Extrude(quick, 25.0));
                }
                let _ = drive.command(Command::Extrude(self.push - quick, 4.0));
                self.moving = true;
                return false;
            }
            Step::Unload if self.moving && !status.moving => Step::TakeAway,
            Step::Load if !status.moving => {
                // So that nothing drips on the print on the way back.
                let _ = drive.command(Command::PullBack);
                Step::Look
            }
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
                let (heater, _) = nozzle(&drive.status());
                let _ = drive.command(Command::Heat(heater, self.hot));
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
        let (heater, _) = nozzle(&drive.status());
        let _ = drive.command(Command::Heat(heater, self.before));
    }

    /// Whether the old is out by now.
    pub(crate) fn is_out(&self) -> bool {
        !matches!(self.step, Step::HeatOld | Step::Unload)
    }

    /// Whether the machine has hold of the new.
    pub(crate) fn is_new_in(&self) -> bool {
        matches!(self.step, Step::Load | Step::Look)
    }
}
