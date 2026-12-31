// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2023  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2020-2024  Dmitry Butyugin <dmbutyugin@google.com>
//
// What is recorded when, and what that is called, is as in Klipper's klippy/extras/adxl345.py and
// resonance_tester.py (https://www.klipper3d.org), rewritten in Rust.

//! `ACCELEROMETER_MEASURE`, and the samples of `TEST_RESONANCES`. Klipper writes them to files on its computer, and
//! here whoever has the shop keeps them, until somebody has fetched them with the app. `ANGLE_MEASURE` is the same for
//! what says how far a motor has turned, which with Klipper only another program can ask for.

use alloc::format;
use alloc::string::{String, ToString};
use hs_cnc::{ANGLE_TAPE, Shaking, TAPES};

use crate::{Error, Macros, fail, told};

/// What is recorded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tapes {
    /// Which are, as bits, and what those that are over are to be called.
    on: u16,
    names: [Option<String>; TAPES],
    /// How many there were, for those that nobody has given a name.
    count: u32,
    /// What the samples of a test are to be called, and whether somebody has asked for them.
    test: (String, bool),
}

/// What there is to know of something that can be recorded.
#[derive(Clone, Debug, PartialEq)]
pub struct Records {
    /// Its section.
    pub section: String,
    /// What it says of X, Y and Z, and how much one of its steps is, in mm/s². Nothing of the kind for an angle.
    pub map: Option<[(u8, f64); 3]>,
    /// What `ANGLE_CALIBRATE` has found out about it.
    pub calibrate: Option<String>,
}

/// Whether Klipper would take that for the end of a file's name.
pub(crate) fn is_name(name: &str) -> bool {
    let mut all = name.chars().filter(|c| !matches!(c, '-' | '_')).peekable();
    all.peek().is_some() && all.all(char::is_alphanumeric)
}

impl Macros {
    /// What is said in a line, or a number.
    fn name_of(&mut self, line: &str) -> Result<String, Error> {
        match told(line, "NAME") {
            Err(_) => {
                self.tapes.count += 1;
                Ok(self.tapes.count.to_string())
            }
            Ok(name) if is_name(&name) => Ok(name),
            Ok(_) => fail("Invalid NAME parameter"),
        }
    }

    /// Whether this is being recorded.
    pub fn is_taped(&self, which: u8) -> bool {
        self.tapes.on >> which & 1 != 0
    }

    /// `ACCELEROMETER_MEASURE`: begins, and with the next one it is over.
    pub(crate) fn records(&mut self, which: u8, section: &str, line: &str) -> Result<(), Error> {
        let what = match which < ANGLE_TAPE {
            true => "accelerometer",
            false => "angle",
        };
        let on = !self.is_taped(which);
        if on {
            self.says.say(&format!("{what} measurements started"));
        } else {
            let name = format!("{}-{}", section.replace(' ', "-"), self.name_of(line)?);
            self.says.say(&format!(
                "Writing raw {what} data to {name}.csv, under Recordings in the app"
            ));
            self.tapes.names[usize::from(which)] = Some(name);
        }
        self.tapes.on ^= 1 << which;
        self.then(format!("RECORD SOURCE={which} ON={}", u8::from(on)));
        Ok(())
    }

    /// The samples of a test are to be called that. `asked`: somebody wants to have them.
    pub(crate) fn tapes_test(&mut self, line: &str, asked: bool) -> Result<(), Error> {
        self.tapes.test = (self.name_of(line)?, asked);
        Ok(())
    }

    /// What something that was recorded is to be called, now that it is over.
    pub fn taped(&mut self, which: u8) -> Option<String> {
        self.tapes.names.get_mut(usize::from(which))?.take()
    }

    /// The same of what is measured in a test, and whether somebody has asked for it: `raw_data_x_1`.
    pub fn taped_test(&self, how: &Shaking) -> (String, bool) {
        let axis = how.along.iter().position(|part| *part == 1.0);
        let mut name = match axis {
            Some(axis) => format!("raw_data_{}", ["x", "y", "z"][axis]),
            None => {
                let [x, y, z] = how.along;
                format!("raw_data_axis={x:.3},{y:.3},{z:.3}")
            }
        };
        let chip = self.known.shakers.get(usize::from(how.chip));
        if let Some(chip) = chip.filter(|_| how.is_named) {
            name += &format!("_{}", chip.section.replace(' ', "_"));
        }
        if let Some([x, y, z]) = how.at {
            name += &format!("_{x:.3}_{y:.3}_{z:.3}");
        }
        let (named, asked) = &self.tapes.test;
        (format!("{name}_{named}"), *asked)
    }

    /// Something that can be recorded.
    pub fn records_of(&self, which: u8) -> Option<Records> {
        if let Some(which) = which.checked_sub(ANGLE_TAPE) {
            let section = self.known.angles.get(usize::from(which))?.section.clone();
            let its = self.sections.iter().find(|it| it.name == section);
            return Some(Records {
                calibrate: its.and_then(|it| it.get("calibrate")).map(String::from),
                section,
                map: None,
            });
        }
        let shaker = self.known.shakers.get(usize::from(which))?;
        Some(Records {
            section: shaker.section.clone(),
            map: Some(shaker.map.map(|(at, step)| (at as u8, step))),
            calibrate: None,
        })
    }
}
