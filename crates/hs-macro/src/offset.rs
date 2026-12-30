// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a nozzle is that is one of several: `TOOL_OFFSET_SENSOR_START`, then the head goes across the coil there and
//! back, and there and back again faster, and `TOOL_OFFSET_SENSOR_FIND` makes out where the nozzle was right over it.
//! What that comes to is `printer.stock_tool_offset_sensor`: `position`, in millimetres from where the head began, and
//! `confidence`, from 0 to 1. How the head goes is up to macros.

use alloc::vec::Vec;
use hs_boards::sweep::{self, Sweep};
use hs_cnc::{Got, Want};

use crate::Macros;
use crate::ask::Asks;
use crate::told;
use crate::value::{Error, Value, fail};

/// What it knows of that.
#[derive(Clone, Debug, Default)]
pub(crate) struct Offset {
    /// What the coil has said.
    heard: Vec<i32>,
    /// What that came to last.
    found: (f32, f32),
}

/// The coil says the last of it so many seconds after the head has stopped.
const TAIL: f32 = 0.15;

impl Macros {
    /// What the coil has said that somebody has asked for ([`hs_boards::Boards::coil`]).
    pub fn hears_coil(&mut self, samples: Vec<i32>) {
        self.offset.heard = samples;
    }

    /// Whether that is one of these commands. If so, it is seen to.
    pub(crate) fn finds_nozzle(&mut self, name: &str, line: &str) -> Result<bool, Error> {
        let number = |key: &str, usual: f32| match told(line, key) {
            Err(_) => Ok(usual),
            Ok(said) => match said.trim().parse::<f32>() {
                Ok(is) if is > 0.0 && is <= 1e5 => Ok(is),
                _ => fail(alloc::format!("Error on '{line}': unable to parse {said}")),
            },
        };
        match name {
            "TOOL_OFFSET_SENSOR_START" => {
                self.asks(Want::Coil(number("SECONDS", 20.0)?), Asks::Listens);
            }
            "TOOL_OFFSET_SENSOR_FIND" => {
                // As Prusa's.
                let sweep = Sweep {
                    long: number("LENGTH", 6.0)?,
                    speeds: [number("SPEED", 20.0)?, number("SPEED2", 30.0)?],
                    accel: number("ACCEL", 2000.0)?,
                    rest: number("REST", 0.35)?,
                };
                self.offset = Offset::default();
                self.asks(Want::Nozzle(TAIL), Asks::Finds(sweep));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn has_found_nozzle(&mut self, sweep: &Sweep, got: Got) -> Result<(), Error> {
        let heard = core::mem::take(&mut self.offset.heard);
        let Got::Heard(every, before) = got else {
            // Something of it got lost. It is as good as nothing.
            return Ok(());
        };
        // The head stood where it began for as long as all of that takes.
        let found = sweep::find(&heard, every, sweep.all() - before, sweep);
        self.offset.found = found.unwrap_or_default();
        Ok(())
    }

    pub(crate) fn offset_shown(&self) -> Value {
        let (position, confidence) = self.offset.found;
        Value::named([
            ("position", Value::Float(position.into())),
            ("confidence", Value::Float(confidence.into())),
        ])
    }
}
