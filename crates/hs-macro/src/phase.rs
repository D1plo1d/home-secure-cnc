// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2021  Kevin O'Connor <kevin@koconnor.net>
//
// Where in a round of their magnets motors are when their switches close, counted, from Klipper's
// klippy/extras/endstop_phase.py (https://www.klipper3d.org), rewritten in Rust.

//! `ENDSTOP_PHASE_CALIBRATE`, and what a template sees of all that.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Config, Stands};

use crate::value::Value;
use crate::{Error, Macros, fail, told};

/// Of the motors of X, Y and Z: what they are called, and how often each was where.
#[derive(Clone, Debug, Default)]
pub(crate) struct Phases {
    names: [String; 3],
    /// Which time was the last that is among those, and how often it was at each step of a round.
    seen: [(u8, Vec<u32>); 3],
}

impl Phases {
    /// Nothing if nobody wants to know.
    pub(crate) fn of(config: &Config<'_>) -> Option<Self> {
        let mut all = config.sections();
        let is_one = |section: &str| section.split(' ').next() == Some("endstop_phase");
        all.any(is_one).then(|| Self {
            names: hs_cnc::firsts_of(config).map(String::from),
            seen: Default::default(),
        })
    }

    /// Goes on with what another has counted.
    pub(crate) fn go_on(&mut self, old: Self) {
        if self.names == old.names {
            self.seen = old.seen;
        }
    }

    /// Where the switches closed the last time.
    pub(crate) fn count(&mut self, stands: &Stands) {
        for (now, (no, all)) in stands.turned.iter().zip(&mut self.seen) {
            let Some(now) = now.filter(|now| now.no != *no) else {
                continue;
            };
            *no = now.no;
            if all.len() != usize::from(now.of) {
                *all = alloc::vec![0; now.of.into()];
            }
            if let Some(times) = all.get_mut(usize::from(now.at)) {
                *times += 1;
            }
        }
    }

    /// `printer.endstop_phase`.
    pub(crate) fn value(&self, stands: &Stands) -> Value {
        let last = stands.turned.iter().zip(&self.names);
        let last = last.filter_map(|(turned, name)| {
            let turned = (*turned)?;
            let is = Value::named([
                ("phase", Value::Int(turned.at.into())),
                ("phases", Value::Int(turned.of.into())),
                ("mcu_position", Value::Int(turned.steps.into())),
            ]);
            Some((Value::text(&**name), is))
        });
        Value::named([("last_home", Value::dict(last.collect()))])
    }
}

/// The place that all others are nearest to, and the first and the last of those round it: of a round, with how often a
/// motor was at each step of it.
pub fn middle(all: &[u32]) -> Option<[usize; 3]> {
    let of = all.len();
    let twice = |at: usize| u64::from(all[at % of]);
    let cost = |from: usize| {
        let middle = from + of / 2;
        let far = (from..from + of).map(|at| twice(at) * at.abs_diff(middle) as u64);
        (far.sum::<u64>(), middle)
    };
    let (_, best) = (0..of).map(cost).min()?;
    let mut there = (best - of / 2..best + of / 2).filter(|at| twice(*at) > 0);
    let first = there.next()?;
    let last = there.next_back().unwrap_or(first);
    Some([best, first, last].map(|at| at % of))
}

impl Macros {
    /// `ENDSTOP_PHASE_CALIBRATE`: says where the switches of all, or of one, have closed so far. That of one is then
    /// what counts.
    pub(crate) fn calibrates_phase(&mut self, line: &str) -> Result<(), Error> {
        let Some(phases) = &self.phases else {
            return fail("Unknown command:\"ENDSTOP_PHASE_CALIBRATE\"");
        };
        let found = phases.names.iter().zip(&phases.seen);
        let found: Vec<(String, [usize; 3], usize)> = found
            .filter_map(|(name, (_, all))| Some((name.clone(), middle(all)?, all.len())))
            .collect();
        let one = told(line, "STEPPER").ok();
        if let Some(one) = &one {
            if !found.iter().any(|(name, ..)| name == one) {
                return fail(format!("Stats not available for stepper {one}"));
            }
        } else if found.is_empty() {
            self.says
                .say("No steppers found. (Be sure to home at least once.)");
        }
        let mut found: Vec<_> = found
            .into_iter()
            .filter(|(name, ..)| one.as_ref().is_none_or(|one| one == name))
            .collect();
        found.sort();
        for (name, [best, low, high], of) in found {
            self.says.say(&format!(
                "{name}: trigger_phase={best}/{of} (range {low} to {high})"
            ));
            if one.is_some() {
                self.finds(
                    &format!("endstop_phase {name}"),
                    "trigger_phase",
                    format!("{best}/{of}"),
                );
                self.says.say(
                    "The SAVE_CONFIG command will update the printer config\n\
                     file with these parameters and restart the printer.",
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_middle_round_the_end_of_a_round() {
        let mut all = [0; 64];
        for at in [62, 63, 63, 0, 1] {
            all[at] += 1;
        }
        assert_eq!(middle(&all), Some([63, 62, 1]));
        assert_eq!(middle(&[0; 64]), None);
        let mut all = [0; 64];
        all[7] = 3;
        assert_eq!(middle(&all), Some([7, 7, 7]));
    }
}
