// SPDX-License-Identifier: GPL-3.0-or-later

use crate::plan::{Limits, Move, Planner, Refused};
use crate::render::{Faults, MachineConfig, Renderer};
use crate::{AXES, SLOTS_PER_SAMPLE, Segment};

/// Settings of an [`Engine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineConfig {
    /// The machine.
    pub machine: MachineConfig,
    /// What it may do.
    pub limits: Limits,
    /// Seconds of motion to have queued before setting off, so that the first
    /// moves are not taken as if they were the last.
    pub start: f32,
    /// Set off anyway after this many seconds.
    pub patience: f32,
}

/// Planner and renderer together, with room for `N` queued moves.
///
/// Moves are settled only as the renderer comes to them, so each has all the
/// look-ahead there is by then. That puts the planner's work inside
/// [`Self::render`]; a device whose rendering must never wait keeps the two
/// apart, with a short ring of [`Segment`]s between them (`docs/motion.md`).
#[derive(Clone, Debug)]
pub struct Engine<const N: usize> {
    planner: Planner<N>,
    renderer: Renderer,
    start: f32,
    patience: u32,
    waited: u32,
    running: bool,
}

impl<const N: usize> Engine<N> {
    /// An engine for a machine at rest at `position`, in millimetres. `None`
    /// if the settings make no sense.
    pub fn new(config: &EngineConfig, position: [f32; 3]) -> Option<Self> {
        if !(config.start >= 0.0 && config.patience >= 0.0) {
            return None;
        }
        let planner = Planner::new(config.limits, position)?;
        let renderer = Renderer::new(&config.machine, position)?;
        Some(Self {
            planner,
            renderer,
            start: config.start,
            patience: (config.patience * crate::SAMPLE_HZ as f32) as u32,
            waited: 0,
            running: false,
        })
    }

    /// Queues a move after the others.
    pub fn push(&mut self, wanted: Move) -> Result<(), Refused> {
        self.planner.push(wanted)
    }

    /// Whether [`Self::push`] would refuse a move for want of room.
    pub fn is_full(&self) -> bool {
        self.planner.is_full()
    }

    /// Where the machine is going to end up, in millimetres.
    pub fn end(&self) -> [f32; 3] {
        self.planner.end()
    }

    /// Sets off without waiting for more moves.
    pub fn go(&mut self) {
        self.running = true;
    }

    /// Whether everything queued has been done and the machine is at rest.
    pub fn is_done(&self) -> bool {
        self.planner.is_empty() && self.renderer.is_settled()
    }

    /// What has gone wrong so far.
    pub fn faults(&self) -> Faults {
        self.renderer.faults()
    }

    /// Steps each motor has taken, forwards less backwards.
    pub fn steps(&self) -> [i64; AXES] {
        self.renderer.steps()
    }

    /// Fills `out` with pulses, one word for each microsecond, a multiple of
    /// [`SLOTS_PER_SAMPLE`] at a time.
    pub fn render(&mut self, out: &mut [u16]) {
        if self.planner.is_empty() {
            // At rest, or about to be: gather moves again before setting off.
            self.running = false;
            self.waited = 0;
        } else if !self.running {
            self.waited += (out.len() / SLOTS_PER_SAMPLE) as u32;
            self.running = self.planner.is_full()
                || self.waited >= self.patience
                || self.planner.queued_seconds() >= self.start;
        }
        let (planner, running) = (&mut self.planner, self.running);
        self.renderer.render(out, || -> Option<Segment> {
            if running {
                planner.next_segment()
            } else {
                None
            }
        });
    }
}
