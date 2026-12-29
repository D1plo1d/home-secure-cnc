// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the pulses made: every bit of plastic laid down, or of a cut.

use hs_cnc::{Kind, Status};
use hs_shop::Can;
use motion_sim::machine::Machine;
use std::fmt::Write;

/// The most lines kept; then every other one is dropped.
const LINES: usize = 60_000;

#[derive(Default)]
pub struct Bed {
    /// From, to, and how high, in the machine, in millimetres.
    lines: Vec<[f32; 5]>,
    from: Option<[f64; 4]>,
    /// Goes up whenever lines are taken away, and not only added.
    pub begun: u32,
    /// Where a needle was at its lowest since its vacuum went on, if it is.
    took: Option<[f64; 4]>,
}

impl Bed {
    /// What was on it when the power went.
    pub fn with(lines: Vec<[f32; 5]>) -> Self {
        Self {
            lines,
            ..Self::default()
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.begun += 1;
    }

    /// What there is of it after so many lines.
    pub fn since(&self, count: usize) -> &[[f32; 5]] {
        self.lines.get(count..).unwrap_or_default()
    }

    /// `belt`: whether it is one, whose head goes up a frame that leans back by half a
    /// right angle over what is made already. What is kept is then as it lies on the
    /// belt.
    pub fn watch(&mut self, machine: &Machine, belt: bool) {
        let mut at = machine.position();
        at[3] = machine.pushed();
        if belt {
            let up = at[1] * std::f64::consts::FRAC_1_SQRT_2;
            (at[1], at[2]) = (at[2] - up, up);
        }
        let live = machine.controller.status();
        if live.tool == Kind::Needle {
            self.watch_needle(machine);
            return;
        }
        let from = *self.from.get_or_insert(at);
        let gone = (at[0] - from[0]).hypot(at[1] - from[1]);
        let making = live.tool == Kind::Mill && at[2] < machine.zero()
            || at[3] > from[3] + 1e-4
            || machine.lit;
        if gone < 0.4 && making {
            return;
        }
        if making && gone > 0.0 {
            if self.lines.len() >= LINES {
                self.begun += 1;
                let mut keep = false;
                self.lines.retain(|_| {
                    keep = !keep;
                    keep
                });
            }
            self.lines
                .push([from[0], from[1], at[0], at[1], at[2]].map(|v| v as f32));
        }
        self.from = Some(at);
    }

    /// Of a needle there are two entries for each part: where it was taken and where it was put
    /// down, each as how the needle was turned, whether it is the second, X, Y and Z.
    fn watch_needle(&mut self, machine: &Machine) {
        let at = machine.position();
        let on = machine.outputs.slots.iter().any(|slot| slot.share > 0.5);
        match (&mut self.took, on) {
            (None, true) => self.took = Some(at),
            (Some(took), true) if at[2] < took[2] => *took = at,
            (Some(took), false) => {
                let entry = |[x, y, z, turn]: [f64; 4], put| [turn, put, x, y, z].map(|v| v as f32);
                self.lines.extend([entry(*took, 0.0), entry(at, 1.0)]);
                self.took = None;
            }
            _ => {}
        }
    }

    pub fn json(
        &self,
        name: &str,
        can: &Can,
        machine: &Machine,
        live: &Status,
        count: usize,
    ) -> String {
        let at = machine.position();
        let mut out = format!(
            r#"{{"name":"{name}","mill":{},"laser":{},"open":{},"uncooled":{},"lit":{},"count":{count},"state":"{}","min":[{},{}],"max":[{},{}],"at":[{:.3},{:.3},{:.3}],"fed":{:.3},"second":{:.3},"carriages":{:.3?},"steps":{:?},"bad":{},"filament":{},"sensor":{},"lines":["#,
            can.tools.has(Kind::Mill),
            can.tools.has(Kind::Laser),
            machine.open,
            machine.uncooled,
            machine.lit,
            crate::state(live),
            can.min[0],
            can.min[1],
            can.max[0],
            can.max[1],
            at[0],
            at[1],
            at[2],
            at[3],
            // By the second print head, if it has one.
            match machine.motors.more.is_empty() {
                true => 0.0,
                false => machine.motors.height(4),
            },
            machine.motors.carriages(),
            machine.motors.steps(),
            machine.motors.bad_pulses,
            !machine.no_filament,
            machine.sensor,
        );
        for (i, [a, b, c, d, z]) in self.lines.iter().enumerate() {
            let comma = if i == 0 { "" } else { "," };
            let _ = write!(out, "{comma}{a:.2},{b:.2},{c:.2},{d:.2},{z:.2}");
        }
        out.push_str("]}");
        out
    }
}
