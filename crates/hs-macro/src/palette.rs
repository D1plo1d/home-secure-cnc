// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021  Clifford Roche <clifford.roche@gmail.com>
//
// What a Mosaic Palette 2 is told and what it says, from Klipper's klippy/extras/palette2.py
// (https://www.klipper3d.org), rewritten in Rust.

//! A Palette 2 splices several filaments into one, and says when the printer is to wait for it: `[palette2]`. It is a
//! serial port on USB. A file for it has lines that begin with `O`, which go there.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::config::Section;
use crate::errand::Errand;
use crate::value::Value;
use crate::{Error, Macros, fail};

const BEAT: &str = "O99";
const CUT: &str = "O10 D5";
const CLEAR: [&str; 6] = [
    CUT,
    "O10 D0 D0 D0 DFFE1",
    "O10 D1 D0 D0 DFFE1",
    "O10 D2 D0 D0 DFFE1",
    "O10 D3 D0 D0 DFFE1",
    "O10 D4 D0 D0 D0069",
];
/// Milliseconds between two lines to it, between two beats, how long it may be without one before it is taken to be
/// gone, and how long it may take to answer at first.
const APART: u32 = 100;
const BEATS: u32 = 10_000;
const QUIET: u32 = 11_000;
const ANSWERS: u32 = 10_000;
/// How long after it is asked to load filament for the next time that is looked at.
const LOADS: u32 = 5000;
const NOT_THERE: &str = "Palette 2 is not connected, connect first";

/// What it wants of the printer that no line of G-code says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteWants {
    /// The print is to wait, or to go on.
    Pause,
    /// See [`Self::Pause`].
    Resume,
    /// The print is to end.
    Cancel,
    /// This file is to be printed: somebody has chosen it on its screen.
    Print(String),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Palette {
    /// Bits a second.
    baud: u32,
    /// How fast it prints while filament is spliced, and after that, in hundredths.
    speeds: [u32; 2],
    load_speed: f64,
    /// By how much what it measures may be off before the print ends.
    most: Option<f64>,

    connected: bool,
    now: u32,
    /// When it said for the last time that it is there, and when it is asked for that next.
    beat: Option<u32>,
    beats: u32,
    /// What came of a line that is not over.
    half: Vec<u8>,
    says: VecDeque<String>,
    said: u32,
    last: String,
    wants: VecDeque<PaletteWants>,
    /// The files that are for it, and those that it was told of.
    there: Vec<String>,
    files: Vec<String>,

    prints: bool,
    is_set_up: bool,
    splices: bool,
    loads: bool,
    remaining: Option<i64>,
    /// When it is looked at next whether filament is to be loaded.
    load: Option<u32>,
    rules: (Vec<String>, usize),
    cuts: (Vec<String>, usize),
    pings: (u32, f64),
    pong: Option<(u32, f64)>,
    ping: Option<String>,
    head: ([Option<String>; 9], usize),
    /// A line that begins a print and waits for it to answer, or nothing if it is only to be connected, and since when.
    waits: Option<(Option<String>, u32)>,
    /// Since when the printer has not moved.
    rests: Option<u32>,
    /// How warm the nozzle has to be to push filament, °C, and whether it is.
    coldest: f32,
    warm: bool,
}

impl Palette {
    pub(crate) fn of(sections: &[Section]) -> Result<Option<Self>, Error> {
        let Some(section) = sections.iter().find(|one| one.name == "palette2") else {
            return Ok(None);
        };
        let number = |key: &str, usual: f64, low: f64, high: f64| match section.get(key) {
            None => Ok(usual),
            Some(text) => {
                let is = text.trim().parse::<f64>().ok();
                is.filter(|is| (low..=high).contains(is))
                    .ok_or_else(|| Error(format!("[palette2]: {key} cannot be that")))
            }
        };
        if section.get("serial").is_none_or(|is| is.trim().is_empty()) {
            return fail("[palette2]: serial is missing");
        }
        let speed = |key, usual| number(key, usual, 0.0, 1.0).map(|is| (is * 100.0) as u32);
        Ok(Some(Self {
            baud: number("baud", 115_200.0, 300.0, 3e6)? as u32,
            speeds: [
                speed("feedrate_splice", 0.8)?,
                speed("feedrate_normal", 1.0)?,
            ],
            load_speed: number("auto_load_speed", 2.0, 0.0, 100.0)?,
            coldest: {
                let head = sections.iter().find(|one| one.name == "extruder");
                let own = head.and_then(|one| one.get("min_extrude_temp")?.trim().parse().ok());
                own.unwrap_or(170.0)
            },
            most: match section.get("auto_cancel_variation") {
                None => None,
                Some(_) => Some(number("auto_cancel_variation", 0.0, 0.01, 0.2)?),
            },
            ..Self::default()
        }))
    }

    /// Goes by these settings from where another was.
    pub(crate) fn go_on(&mut self, old: Self) {
        *self = Self {
            baud: self.baud,
            speeds: self.speeds,
            load_speed: self.load_speed,
            most: self.most,
            coldest: self.coldest,
            ..old
        };
    }

    fn reset(&mut self) {
        (self.is_set_up, self.splices, self.loads) = (false, false, false);
        self.remaining = None;
        (self.rules, self.cuts) = Default::default();
        (self.pings, self.pong, self.ping) = Default::default();
        self.head = Default::default();
        self.last.clear();
        self.files.clear();
    }

    fn say(&mut self, line: impl Into<String>) {
        self.says.push_back(line.into());
    }

    fn connect(&mut self) {
        self.connected = true;
        self.says.clear();
        self.half.clear();
        self.beat = None;
        self.beats = self.now;
        // It is told that somebody is there.
        self.say("\n");
        self.say("O50");
    }

    fn leave(&mut self) {
        (self.connected, self.beat, self.prints) = (false, None, false);
        self.says.clear();
    }

    fn since(&self, then: u32) -> u32 {
        self.now.wrapping_sub(then)
    }

    /// `printer.palette2`.
    pub(crate) fn value(&self) -> Value {
        let ping = match self.pings {
            (0, _) => Value::None,
            (number, percent) => Value::named([
                ("number", Value::Int(number.into())),
                ("percent", Value::Float(percent)),
            ]),
        };
        Value::named([
            ("ping", ping),
            (
                "remaining_load_length",
                self.remaining.map_or(Value::None, Value::Int),
            ),
            ("is_splicing", Value::Bool(self.splices)),
        ])
    }
}

/// Whether a line's name is one of those that go to a Palette: `O0` to `O32`.
pub(crate) fn is_omega(name: &str) -> bool {
    let number = name.strip_prefix(['O', 'o']);
    number.is_some_and(|it| it.parse::<u8>().is_ok_and(|it| it <= 32))
}

impl Macros {
    /// How fast the port of a Palette is, if there is one.
    pub fn palette(&self) -> Option<u32> {
        self.palette.as_ref().map(|it| it.baud)
    }

    /// What it wants. To be asked again until it is nothing.
    pub fn palette_wants(&mut self) -> Option<PaletteWants> {
        self.palette.as_mut()?.wants.pop_front()
    }

    /// Whether it asks for the names of the files that there are: [`Self::palette_files`].
    pub fn palette_files(&mut self, names: impl Iterator<Item = String>) {
        let Some(it) = &mut self.palette else { return };
        it.there = names.filter(|name| name.contains(".mcf.gcode")).collect();
    }

    /// The next line that it is told, at the time that [`Self::tick`] was told last. `is_still`: the printer does not
    /// move, and nothing waits for it. `nozzle`: how warm that is, °C.
    pub fn palette_says(&mut self, is_still: bool, nozzle: f32) -> Option<String> {
        let now = self.now;
        let it = self.palette.as_mut()?;
        it.now = now;
        it.warm = nozzle >= it.coldest;
        it.rests = is_still.then(|| it.rests.unwrap_or(now));
        if !it.connected {
            return None;
        }
        if it.since(it.beats) < u32::MAX / 2 {
            it.beats = now.wrapping_add(BEATS);
            let is_quiet = it.beat.is_some_and(|beat| it.since(beat) > QUIET);
            if is_quiet && (!it.prints || it.is_set_up) {
                it.leave();
                self.says.say("Disconnecting from Palette 2");
                return None;
            }
            it.say(BEAT);
        }
        self.load_on();
        let it = self.palette.as_mut()?;
        if it.since(it.said) < APART {
            return None;
        }
        let next = it.says.pop_front()?;
        (it.said, it.last) = (now, next.clone());
        Some(format!("{}\n", next.trim()))
    }

    /// What it says.
    pub fn palette_hears(&mut self, bytes: &[u8]) {
        for byte in bytes {
            let Some(it) = self.palette.as_mut().filter(|it| it.connected) else {
                return;
            };
            if *byte != b'\n' {
                if it.half.len() < 256 {
                    it.half.push(*byte);
                }
                continue;
            }
            it.now = self.now;
            let line = core::mem::take(&mut it.half);
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if line == BEAT {
                it.beat = Some(it.now);
            } else if line.starts_with('O') {
                self.palette_said(line);
            }
        }
    }

    fn palette_said(&mut self, line: &str) {
        let mut words = line.split_whitespace();
        let name = words.next().unwrap_or("");
        let told: Vec<&str> = words.collect();
        // Everything that it says begins with one of these two.
        if !told.iter().all(|one| one.starts_with(['D', 'U'])) {
            return;
        }
        let Some(it) = &mut self.palette else { return };
        let first = told.first().copied().unwrap_or("");
        match name {
            "O20" if it.prints && first != "D5" => match first.get(1..).unwrap_or("") {
                "0" => {
                    let next = it.head.0.get(it.head.1).cloned().flatten();
                    it.head.1 += 1;
                    next.into_iter().for_each(|next| it.say(next));
                }
                "1" => {
                    if let Some(next) = it.cuts.0.get(it.cuts.1).cloned() {
                        it.cuts.1 += 1;
                        it.say(next);
                    }
                }
                "2" => {
                    let ping = it.ping.clone();
                    ping.into_iter().for_each(|ping| it.say(ping));
                }
                "4" => {
                    if let Some(next) = it.rules.0.get(it.rules.1).cloned() {
                        it.rules.1 += 1;
                        it.say(next);
                    }
                }
                "8" => {
                    let last = it.last.clone();
                    it.say(last);
                }
                _ => {}
            },
            "O34" if it.prints && told.len() > 2 => {
                let Some(percent) = told[1].get(1..).and_then(|is| is.parse::<f64>().ok()) else {
                    return;
                };
                match first {
                    "D1" => {
                        it.pings = (it.pings.0 + 1, percent);
                        let off = libm::fabs(percent - 100.0);
                        if it.most.is_some_and(|most| off > most * 100.0) {
                            it.wants.push_back(PaletteWants::Cancel);
                            self.says
                                .say("Palette 2: too much or too little filament goes in");
                        }
                    }
                    "D2" => it.pong = Some((it.pong.map_or(0, |(n, _)| n) + 1, percent)),
                    _ => {}
                }
            }
            "O40" => it.wants.push_back(PaletteWants::Resume),
            "O50" if told.len() > 1 => {
                let version = first.get(1..).unwrap_or("").split('.');
                let version: Vec<u32> = version.map(|one| one.parse().unwrap_or(0)).collect();
                if version < [9, 0, 9].to_vec() {
                    it.leave();
                    self.says
                        .say("!! Palette 2 firmware version is too old, update to at least 9.0.9");
                }
            }
            "O50" => {
                it.files.clone_from(&it.there);
                for name in it.files.clone() {
                    it.say(format!("O51 D{name}"));
                }
                it.say("O52");
            }
            "O53" if first == "D1" && told.len() > 1 => {
                let at = told[1]
                    .get(1..)
                    .and_then(|at| usize::from_str_radix(at, 16).ok());
                let name = at.and_then(|at| it.files.iter().rev().nth(at));
                if let Some(name) = name.cloned() {
                    it.wants.push_back(PaletteWants::Print(name));
                }
            }
            "O88" => {
                let code = first
                    .get(1..)
                    .and_then(|is| u32::from_str_radix(is, 16).ok());
                let code = code.map_or(String::new(), |code| format!(" {code}"));
                self.says.say(&format!("Palette 2: error{code}"));
            }
            "O97" => self.palette_stands(&told),
            "O100" => {
                it.is_set_up = true;
                it.wants.push_back(PaletteWants::Pause);
            }
            "O102" => self.palette_loads(),
            _ => {}
        }
    }

    /// How it is: `O97`.
    fn palette_stands(&mut self, told: &[&str]) {
        let Some(it) = &mut self.palette else { return };
        let speed = match told {
            ["U0", "D2", ..] if it.prints => return it.wants.push_back(PaletteWants::Cancel),
            ["U0", "D3", ..] if it.prints => return it.reset(),
            ["U39", length, ..] if it.prints => {
                it.remaining = length.get(1..).and_then(|is| is.parse().ok());
                if it.remaining.is_some_and(|left| left >= 0) && it.load.is_some() {
                    (it.load, it.loads) = (None, false);
                }
                return;
            }
            ["U39"] if it.prints => {
                it.loads = true;
                return;
            }
            ["U25", "D0", _, ..] => {
                it.splices = true;
                it.speeds[0]
            }
            ["U25", "D1", _, ..] => {
                it.splices = false;
                it.speeds[1]
            }
            _ => return,
        };
        self.wait_for(Errand::Lines(format!("M220 S{speed}")));
    }

    /// Loads filament through the print head by itself, if that is warm: a piece now and then.
    fn palette_loads(&mut self) {
        let Some(it) = &mut self.palette else { return };
        if !it.warm {
            it.say("O102 D1");
            return self
                .says
                .say("Unable to auto load filament, extruder is below minimum temp");
        }
        it.load.get_or_insert(it.now);
    }

    fn load_on(&mut self) {
        let Some(it) = &mut self.palette else { return };
        if !it.load.is_some_and(|due| it.since(due) < u32::MAX / 2) {
            return;
        }
        let left = it.remaining.filter(|left| *left < 0 && !it.splices);
        let Some(left) = left.map(i64::unsigned_abs) else {
            it.load = Some(it.now.wrapping_add(LOADS));
            return;
        };
        if !it.rests.is_some_and(|since| it.since(since) >= 500) || !self.waiting.is_empty() {
            it.load = Some(it.now.wrapping_add(APART));
            return;
        }
        let piece = (left / 2).min(50);
        let piece = if piece <= 10 { 1 } else { piece };
        it.load = Some(it.now.wrapping_add(APART));
        let speed = (it.load_speed * 60.0) as u32;
        let lines = format!("G92 E0\nG1 E{piece} F{speed}");
        self.wait_for(Errand::Lines(lines));
    }

    /// A line of G-code that is about it: `PALETTE_CONNECT` and the like, and those that go there. What the controller
    /// is told then, if that is anything.
    pub(crate) fn palette_does(
        &mut self,
        name: &str,
        line: &str,
    ) -> Result<Option<&'static str>, Error> {
        let now = self.now;
        let Some(it) = &mut self.palette else {
            return fail(format!("Unknown command:\"{name}\""));
        };
        it.now = now;
        match name {
            "PALETTE_CONNECT" if it.connected => self
                .says
                .say("Palette 2 serial port is already active, disconnect first"),
            "PALETTE_CONNECT" => {
                it.connect();
                it.waits = Some((None, now));
                self.then("PALETTE_WAIT".into());
            }
            "PALETTE_DISCONNECT" => {
                it.leave();
                self.says.say("Disconnecting from Palette 2");
            }
            "PALETTE_WAIT" => {
                let Some((begins, since)) = it.waits.take() else {
                    return Ok(None);
                };
                if it.beat.is_none_or(|beat| it.since(beat) > ANSWERS) {
                    if it.since(since) > ANSWERS || !it.connected {
                        it.leave();
                        return fail("No response from Palette 2");
                    }
                    it.waits = Some((begins, since));
                    self.then("G4 P200\nPALETTE_WAIT".into());
                    return Ok(None);
                }
                if let Some(line) = begins {
                    it.say(line);
                    self.says.say("Palette 2 waiting on user to complete setup");
                    return Ok(Some("PAUSE"));
                }
            }
            "O1" if !it.connected => {
                self.says.say(NOT_THERE);
                return fail("Cannot initialize print, palette 2 is not connected");
            }
            "O1" => {
                it.beats = now;
                it.waits = Some((Some(line.to_string()), now));
                self.then("PALETTE_WAIT".into());
            }
            // What a file says of itself is asked for one after the other.
            "O21" => {
                it.reset();
                it.head.0[0] = Some(line.to_string());
                it.prints = true;
            }
            "O22" | "O23" | "O24" | "O25" | "O26" | "O27" | "O28" | "O29" => {
                let at = usize::from(name.as_bytes()[2] - b'1');
                it.head.0[at] = Some(line.to_string());
            }
            "O30" => {
                let drive = line.get(5..6).and_then(|it| it.parse::<u32>().ok());
                match (drive, line.get(8..)) {
                    (Some(drive), Some(far)) => it.cuts.0.push(format!("O30 D{drive} D{far}")),
                    _ => self.says.say("Incorrectly formatted splice command"),
                }
            }
            "O32" => it.rules.0.push(line.to_string()),
            "PALETTE_SMART_LOAD" if it.connected && !it.loads => self
                .says
                .say("Cannot auto load when the Palette 2 is not ready"),
            "PALETTE_SMART_LOAD" if it.connected => self.palette_loads(),
            "O9" => {
                if it.connected {
                    it.say(line);
                } else {
                    self.says.say(NOT_THERE);
                }
                it.prints = false;
            }
            _ if !it.connected => self.says.say(NOT_THERE),
            "PALETTE_CLEAR" => CLEAR.into_iter().for_each(|line| it.say(line)),
            "PALETTE_CUT" => it.say(CUT),
            "O31" => {
                it.ping = Some(line.to_string());
                it.say("O31");
            }
            _ => it.say(line),
        }
        Ok(None)
    }
}
