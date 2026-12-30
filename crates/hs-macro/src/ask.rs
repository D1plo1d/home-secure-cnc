// SPDX-License-Identifier: AGPL-3.0-or-later

//! Commands that want to know something that only one of the machine's boards can say. The job
//! waits for that (`hs_cnc::Want`), and then it is said to people.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use hs_cnc::{Stands, Want};

use crate::Macros;
use crate::angle::Angling;
use crate::look::Dump;
use crate::scale::Weighs;
use crate::value::Error;

/// What becomes of the answer.
#[derive(Clone, Debug)]
pub(crate) enum Asks {
    /// What this load cell weighs.
    Weighs(usize, Weighs),
    /// Somebody taps it so many times more, of so many, within so many seconds each.
    Taps(u8, u8, f32),
    /// `DUMP_TMC`.
    Dumps(Box<Dump>),
    /// This is said once it is done.
    Does(String),
    /// `QUERY_ADC`: the name of that, and the resistor to its supply.
    Reads(String, Option<f64>),
    /// How hard the coil of this section is best driven.
    Current(String),
    /// What this accelerometer says, or how much noise that is, in so many seconds.
    Shakes(usize, Option<f32>),
    /// What is in one of its registers, or should be from now on.
    Shaker(Option<u8>),
    /// That the coil measures which finds out where a nozzle is.
    Listens,
    /// Where one is that went so.
    Finds(hs_boards::sweep::Sweep),
    /// Where a motor stands that X and Y home by.
    Homes(Box<crate::precise::Precise>),
    /// What says how far a motor has turned.
    Angle(Angling),
    /// What was told is so, or else that is what is wrong.
    Tells(&'static str),
}

impl Macros {
    /// Has a board find out something next. [`Self::has_heard`] goes on from there.
    pub(crate) fn asks(&mut self, want: Want, then: Asks) {
        let [kind, a, b, c] = want.numbers();
        self.asks = Some(then);
        self.then(format!("ASK_BOARD KIND={kind} A={a} B={b} C={c}\nASKED"));
    }

    /// The same about a motor, whose name this is.
    pub(crate) fn asks_of(&mut self, want: Want, then: Asks, motor: &str) {
        let [kind, _, b, c] = want.numbers();
        self.asks = Some(then);
        self.then(format!(
            "ASK_BOARD KIND={kind} STEPPER=\"{motor}\" B={b} C={c}\nASKED"
        ));
    }

    /// The same, once the lines are over that come next now.
    pub(crate) fn asks_after(&mut self, want: Want, then: Asks) {
        let last = self.levels.pop();
        self.asks(want, then);
        self.levels.extend(last);
    }

    /// The board has answered, or nobody has.
    pub(crate) fn has_heard(&mut self, stands: &Stands) -> Result<(), Error> {
        match self.asks.take() {
            None => Ok(()),
            Some(Asks::Weighs(which, what)) => self.has_weighed(which, what, stands),
            Some(Asks::Taps(left, all, long)) => self.has_tapped([left, all], long, stands),
            Some(asked) => self.has_looked(asked, stands),
        }
    }
}
