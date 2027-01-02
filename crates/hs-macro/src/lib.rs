// SPDX-License-Identifier: AGPL-3.0-or-later

//! The macros of a `printer.cfg`: `[gcode_macro START_PRINT]` and the like.
//!
//! [`Macros`] works out what one comes to when a job calls it, in lines that the controller
//! obeys (`hs_cnc::Ask`). They are written in Jinja's language, of which `parse.rs` and
//! `eval.rs` have what makes sense for a printer; `tools/klipper/templates.py` compares that
//! with Jinja itself. `docs/macros.md` says what is the same as with Klipper and what is not.
//!
//! No I/O, no `unsafe`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod angle;
mod ask;
mod bed;
mod coil;
mod config;
mod delta;
mod errand;
mod eval;
mod feel;
mod filters;
mod hand;
mod look;
mod mesh;
mod number;
mod offset;
mod palette;
mod parse;
mod phase;
mod precise;
mod printer;
mod save;
mod scale;
mod show;
mod tape;
mod value;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use hs_cnc::{Command, LINES, Pulled, Stands, Status, Words, command};

pub use angle::settle;
use bed::Parts;
use config::{Lines, Section};
pub use errand::{Button, Prompt, Says};
use errand::{Errand, Later};
pub use feel::While;
use filters::Given;
use hand::Guide;
pub use palette::PaletteWants;
pub use phase::middle;
use printer::Printer;
pub use save::{Finding, edited};
use show::Shown;
pub use tape::Records;
pub use value::Error;
use value::{Value, fail, put};

/// One of them.
#[derive(Clone, Debug)]
struct Macro {
    /// As in its section.
    name: String,
    /// What it is called by: the same in capitals.
    command: String,
    /// Where what it does is in [`Macros::text`].
    gcode: Lines,
    /// Its variables as Python writes them: as they are, and as they were set up. Most never change.
    variables: Arc<[(String, String)]>,
    before: Arc<[(String, String)]>,
}

impl Macro {
    fn names(&self) -> Vec<(Value, Value)> {
        let value = |text: &str| parse::literal(text).unwrap_or(Value::None);
        let all = self.variables.iter();
        all.map(|(name, text)| (Value::text(&**name), value(text)))
            .collect()
    }
}

/// A macro that a job is in, and the lines that it came to.
#[derive(Clone, Debug)]
struct Level {
    /// [`ERRAND`] if it is none of them.
    which: usize,
    lines: String,
    at: usize,
}

/// All the macros of a machine, and how far a job is in them.
#[derive(Clone, Debug, Default)]
pub struct Macros {
    /// All of the settings, which have the macros in them.
    text: Arc<str>,
    sections: Vec<Section>,
    /// The sections with the switches of X, Y and Z, and of all motors after the first of each
    /// line that and the one with its switch: `hs_cnc::motors_of`.
    ends: [String; 3],
    motors: Vec<[String; 2]>,
    all: Vec<Macro>,
    /// What was called something before a macro took its name: the new name, and the old one.
    renamed: Vec<(String, String)>,
    /// `SAVE_VARIABLE`'s, as Python writes them.
    kept: Vec<(String, String)>,
    /// What of [`hs_cnc::Status::pulled`] is among that, and what is loaded in each place.
    pulled: u32,
    materials: Vec<(String, f32)>,
    levels: Vec<Level>,
    /// What it said last, all of it.
    gave: Vec<u8>,
    /// The job that variables are of.
    job: u32,
    /// What is to be run that no job calls, and what will have to be.
    waiting: VecDeque<Errand>,
    later: Vec<Later>,
    /// Whether the head has been said to be where `[homing_override]` has it.
    placed: bool,
    /// The time, in milliseconds.
    now: u32,
    says: Says,
    /// What goes by a template, and when that was looked at last.
    shown: Vec<Shown>,
    showed: u32,
    /// How the machine stood last.
    seen: Option<Stands>,
    /// Which of its buttons are pressed, as bits, and what was asked of its switches last:
    /// whether they were.
    presses: u8,
    /// Since when each of them is another than that.
    presses_since: [Option<u32>; 8],
    asked: Vec<(String, bool)>,
    /// Of which job it was said how many layers it has, and which one it is at.
    layers: (u32, [Option<u32>; 2]),
    touched: bool,
    /// Whether the machine stands still since something was asked of it.
    rests: bool,
    /// What somebody is in the middle of.
    guide: Option<Guide>,
    /// What a coil that feels the bed does as it gets warm is being found out. And by how much it is
    /// to slow down as the nozzle touches, as was found out last, or is being now.
    drift: Option<coil::Drift>,
    refined: Option<f64>,
    refines: bool,
    /// Z has been taken to be known for that.
    lent: bool,
    /// Works out how a delta's settings have to be, and what somebody has measured for that.
    solves: Option<Box<delta::Solve>>,
    object: delta::Object,
    /// What was found out about the machine, and whether that is to be written down.
    found: Vec<Finding>,
    saves: bool,
    /// What is on the bed.
    parts: Parts,
    /// Its load cells, and what somebody is finding out about one of them.
    scales: Vec<scale::Scale>,
    weighing: Option<scale::Weighing>,
    /// What a board has been asked.
    asks: Option<ask::Asks>,
    /// What feels filament.
    felt: feel::Felt,
    /// What can be looked into, and how hard and how long after a rest a Smart Effector feels the bed, if that is
    /// another than its settings have.
    known: look::Known,
    /// How uneven its bed is.
    meshes: mesh::Meshes,
    /// Where in a round of their magnets its motors are when their switches close.
    phases: Option<phase::Phases>,
    /// What splices its filaments.
    palette: Option<palette::Palette>,
    /// What the carriages of axes with several are called, as Klipper has them.
    carriages: Vec<String>,
    effector: [Option<f64>; 2],
    /// What is recorded.
    tapes: tape::Tapes,
    /// Where a nozzle was found.
    offset: offset::Offset,
    /// The section of the fan that cools the nozzle's own cold end.
    nozzle_fan: Option<String>,
    /// What is known of the ends of X and Y.
    homed: precise::Homed,
}

/// Whether a line goes by how the printer stands when it comes to that.
fn looks(line: &str) -> bool {
    const LOOK: [&str; 53] = [
        "COREXY_HOME",
        "COREXY_HOME_CALIBRATE",
        "COREXY_HOME_MEASURE",
        "HOME_FAILS",
        "ENDSTOP_PHASE_CALIBRATE",
        "PALETTE_WAIT",
        "O1",
        "BED_MESH_PROFILE",
        "BED_MESH_OUTPUT",
        "BED_MESH_MAP",
        "TOOL_OFFSET_SENSOR_START",
        "TOOL_OFFSET_SENSOR_FIND",
        "DUMP_TMC",
        "QUERY_ADC",
        "ASKED",
        "QUERY_FILAMENT_WIDTH",
        "QUERY_RAW_FILAMENT_WIDTH",
        "ENABLE_FILAMENT_WIDTH_SENSOR",
        "DISABLE_FILAMENT_WIDTH_SENSOR",
        "QUERY_FILAMENT_SENSOR",
        "FSENSOR_READ",
        "FSENSOR_CALIBRATE",
        "GET_RETRACTION",
        "QUERY_ENDSTOPS",
        "M119",
        "QUERY_PROBE",
        "QUERY_BUTTON",
        "Z_OFFSET_APPLY_PROBE",
        "Z_OFFSET_APPLY_ENDSTOP",
        "SKEW_PROFILE",
        "SAVE_CONFIG",
        "CHOOSE_HOTEND",
        "M105",
        "M114",
        "GET_POSITION",
        "MANUAL_PROBE",
        "Z_ENDSTOP_CALIBRATE",
        "PROBE_CALIBRATE",
        "AXIS_TWIST_COMPENSATION_CALIBRATE",
        "BED_SCREWS_ADJUST",
        "DELTA_CALIBRATE",
        "DELTA_ANALYZE",
        "BED_MESH_CALIBRATE",
        "TESTZ",
        "ACCEPT",
        "ADJUSTED",
        "ABORT",
        "GUIDE_ON",
        "PROBE_EDDY_CURRENT_CALIBRATE",
        "PROBE_EDDY_CURRENT_TAP_CALIBRATE",
        "TEMPERATURE_PROBE_CALIBRATE",
        "TEMPERATURE_PROBE_NEXT",
        "TEMPERATURE_PROBE_COMPLETE",
    ];
    let name = command(line.as_bytes());
    LOOK.iter()
        .any(|look| name.eq_ignore_ascii_case(look.as_bytes()))
}

/// Whether a line is something for people to see.
fn is_said(line: &str) -> bool {
    let name = command(line.as_bytes());
    ["M117", "M118", "RESPOND", "SET_DISPLAY_TEXT"]
        .iter()
        .any(|say| name.eq_ignore_ascii_case(say.as_bytes()))
}

/// Whether nothing goes on until what a line says is done: only then is what comes next said.
fn blocks(line: &str) -> bool {
    const BLOCK: [&str; 21] = [
        "ASK_BOARD",
        "PROBE_READY",
        "G28",
        "G29",
        "M109",
        "M190",
        "M400",
        "TEMPERATURE_WAIT",
        "PROBE",
        "PROBE_ACCURACY",
        "BED_MESH_CALIBRATE",
        "BED_TILT_CALIBRATE",
        "SCREWS_TILT_CALCULATE",
        "Z_TILT_ADJUST",
        "QUAD_GANTRY_LEVEL",
        "PID_CALIBRATE",
        "SHAPER_CALIBRATE",
        "PHASE_STEPPING_CALIBRATE",
        "Z_OFFSET_CALIBRATION",
        "HEAR_COIL",
        "TELL_TAP",
    ];
    let name = command(line.as_bytes());
    BLOCK
        .iter()
        .any(|block| name.eq_ignore_ascii_case(block.as_bytes()))
}

const ERRAND: usize = usize::MAX;
/// What `[homing_override]` is called among the macros: nothing else can be.
const HOMING: &str = "[homing_override]";

/// The most that is kept with `SAVE_VARIABLE`, in bytes.
const KEPT: usize = 1000;

impl Macros {
    /// Those of a `printer.cfg`. If something is wrong with one, that says what.
    pub fn read(text: &str) -> Result<Self, Error> {
        Self::of(&text.into())
    }

    /// The same of a text that somebody else has as well: what macros do stays in that, and is not there
    /// twice.
    pub fn of(text: &Arc<str>) -> Result<Self, Error> {
        let whole = text;
        let text = &**whole;
        let sections = config::read(whole);
        let mut new = Self {
            text: whole.clone(),
            ..Self::default()
        };
        let settings = hs_cnc::Config::new(text);
        new.ends = hs_cnc::ends_of(&settings).map(String::from);
        let motors = hs_cnc::motors_of(&settings).into_iter().flatten();
        new.motors = motors.map(|names| names.map(String::from)).collect();
        new.nozzle_fan = hs_cnc::nozzle_fan_of(&settings).map(String::from);
        for section in &sections {
            let name = match section.name.strip_prefix("gcode_macro ") {
                Some(name) => name.trim(),
                None if section.name == "homing_override" => HOMING,
                None => continue,
            };
            let wrong = |why: Error| Error(format!("[gcode_macro {name}]: {}", why.0));
            let Some(gcode) = section.gcode else {
                return Err(wrong(Error("it has no gcode".into())));
            };
            parse::template(&gcode.of(text)).map_err(wrong)?;
            let mut variables = Vec::new();
            for (key, value) in section.all() {
                if let Some(key) = key.strip_prefix("variable_") {
                    let literal = parse::literal(value);
                    let literal = literal.map_err(|why| {
                        wrong(Error(format!("variable_{key} is no value: {}", why.0)))
                    })?;
                    variables.push((key.into(), literal.repr()));
                }
            }
            let command = match name {
                HOMING => "G28".into(),
                _ => name.to_uppercase(),
            };
            if let Some(old) = section.get("rename_existing") {
                new.renamed.push((old.to_uppercase(), command.clone()));
            }
            let variables: Arc<[_]> = variables.into();
            new.all.push(Macro {
                name: name.into(),
                command,
                gcode,
                before: variables.clone(),
                variables,
            });
        }
        new.scales = scale::scales(text);
        new.known = look::known(text)?;
        new.meshes = mesh::Meshes::of(text, &sections);
        new.phases = phase::Phases::of(&settings);
        let names = hs_cnc::carriages_of(&settings);
        new.carriages = names.into_iter().flatten().map(String::from).collect();
        new.later = errand::laters(&sections)?;
        show::check(&sections)?;
        new.palette = palette::Palette::of(&sections)?;
        new.sections = sections;
        new.reads_precise();
        new.all.shrink_to_fit();
        Ok(new)
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Whether there is a section of that name.
    fn has(&self, name: &str) -> bool {
        self.sections.iter().any(|section| section.name == name)
    }

    /// Whether finding out where the axes are takes a macro: `[homing_override]`.
    pub fn homes(&self) -> bool {
        self.has("homing_override")
    }

    /// A job begins: variables are again as they were set up. What a job changes counts for
    /// that job.
    fn begin(&mut self) {
        for one in &mut self.all {
            one.variables = one.before.clone();
        }
    }

    /// What was kept with `SAVE_VARIABLE`, to keep it for good.
    pub fn kept(&self) -> String {
        self.saved().repr()
    }

    /// Takes that back.
    pub fn restore(&mut self, kept: &str) {
        self.kept.clear();
        if let Ok(Value::Dict(pairs)) = parse::literal(kept) {
            let all = pairs.borrow();
            let all = all.iter().map(|(key, value)| (key.shown(), value.repr()));
            self.kept = all.collect();
        }
    }

    /// What is loaded in each place, and how hot the nozzle is for it: `printer.home_secure.materials` and `.heats`.
    pub fn loads<'a>(&mut self, all: impl Iterator<Item = (&'a str, f32)> + Clone) {
        let mut old = self.materials.iter();
        let is_same = |(kind, heat): (&str, f32)| {
            old.next().is_some_and(|old| old.0 == kind && old.1 == heat)
        };
        if !(all.clone().all(is_same) && old.len() == 0) {
            self.materials = all.map(|(kind, heat)| (kind.into(), heat)).collect();
        }
    }

    fn can_empty(&self) -> bool {
        self.all.iter().any(|one| one.command == "EMPTY_NOZZLE")
    }

    /// Has the nozzle emptied that filament was just pushed through, so hot.
    pub fn empties(&mut self, hot: f32) {
        if self.can_empty() {
            self.tell(&format!("EMPTY_NOZZLE S={hot}"));
        }
    }

    /// Remembers how far the filaments are back, or says so to a printer that has just begun. The first is whether
    /// something is different now.
    pub fn pulls(&mut self, status: &Status) -> (bool, Option<Command>) {
        const NAME: &str = "filament_pulled";
        if !self.can_empty() {
            return (false, None);
        }
        let Pulled { count, by } = status.pulled;
        let at = self.kept.iter().position(|(key, _)| key == NAME);
        if count == 0 {
            let kept = at.map(|at| parse::literal(&self.kept[at].1));
            let Some(Ok(Value::List(kept))) = kept else {
                return (false, None);
            };
            let mut by = Pulled::NONE.by;
            for (by, kept) in by.iter_mut().zip(kept.borrow().iter()) {
                *by = match kept {
                    Value::Int(kept) => *kept as f32,
                    Value::Float(kept) => *kept as f32,
                    _ => -1.0,
                };
            }
            return (false, Some(Command::Pulled(by)));
        }
        if core::mem::replace(&mut self.pulled, count) == count {
            return (false, None);
        }
        let list = by.map(|by| Value::Float(libm::round(f64::from(by) * 100.0) / 100.0));
        let value = Value::list(list.to_vec()).repr();
        match at {
            Some(at) if self.kept[at].1 == value => return (false, None),
            Some(at) => self.kept[at].1 = value,
            None => self.kept.push((NAME.into(), value)),
        }
        (true, None)
    }

    fn saved(&self) -> Value {
        let mut out = Vec::new();
        for (key, value) in &self.kept {
            let value = parse::literal(value).unwrap_or(Value::None);
            put(&mut out, Value::text(&**key), value);
        }
        Value::dict(out)
    }

    /// Goes on with a job: `call` is the line of it that calls a macro, or nothing for what
    /// comes after the lines that were given last. Adds the next lines to `out`, no more than
    /// fit an `hs_cnc::Answer`, and says whether they are the last.
    ///
    /// It gives the lines up to the next macro that is called, so that this one sees how the
    /// printer stands when it comes to that.
    pub fn go_on(
        &mut self,
        call: Option<&[u8]>,
        stands: &Stands,
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        out.clear();
        self.seen = Some(*stands);
        self.hear_scales(stands);
        if let Some(phases) = &mut self.phases {
            phases.count(stands);
        }
        if self.job != stands.job {
            self.job = stands.job;
            self.begin();
        }
        if let Some(line) = call.filter(|line| line.starts_with(b"PROBE_PREPARE ")) {
            self.prepare(&String::from_utf8_lossy(line), stands)?;
        } else if let Some(line) = call {
            self.levels.clear();
            self.placed = false;
            if line.is_empty() {
                self.run_errand(stands)?;
            } else {
                let line = String::from_utf8_lossy(line);
                self.obey(&line, stands, out)?;
            }
        }
        let mut waits = false;
        while let Some(level) = self.levels.last_mut() {
            let rest = &level.lines[level.at..];
            if rest.is_empty() {
                self.levels.pop();
                continue;
            }
            let end = rest.find('\n').unwrap_or(rest.len());
            let line = rest[..end].trim().to_string();
            // Each time that it homes is counted.
            let counts =
                self.phases.is_some() && command(line.as_bytes()).eq_ignore_ascii_case(b"G28");
            let calls = self.is_called(&line).is_some()
                || looks(&line)
                || counts
                || waits && is_said(&line);
            if !out.is_empty() && (calls || out.len() + line.len() + 1 > LINES) {
                self.gave.clone_from(out);
                return Ok(false);
            }
            if let Some(level) = self.levels.last_mut() {
                level.at = (level.at + end + 1).min(level.lines.len());
            }
            waits |= blocks(&line);
            self.obey(&line, stands, out)?;
        }
        self.gave.clone_from(out);
        Ok(true)
    }

    /// The probe is about to feel something, or has: its `activate_gcode` or `deactivate_gcode`
    /// comes next, and then what was said last and not read yet.
    fn prepare(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        let number = |key| {
            told(line, key)?
                .parse::<usize>()
                .map_err(|_| Error(line.into()))
        };
        let (out, inside, left) = (number("OUT")?, number("INSIDE")?, number("LEFT")?);
        if inside == 0 {
            self.levels.clear();
        } else {
            let from = self.gave.len().saturating_sub(left);
            let rest = String::from_utf8_lossy(&self.gave[from..]).into_owned();
            self.then(rest);
        }
        let key = ["deactivate_gcode", "activate_gcode"][out.min(1)];
        let probe = self.sections.iter().find(|section| section.name == "probe");
        let gcode = probe.and_then(|probe| probe.get(key)).unwrap_or("");
        let wrong = |why: Error| Error(format!("[probe] {key}: {}", why.0));
        let nodes = parse::template(gcode).map_err(wrong)?;
        let names = Vec::from([
            ("params".into(), Value::dict(Vec::new())),
            ("rawparams".into(), Value::text("")),
            ("printer".into(), Value::Printer),
        ]);
        let (lines, stops) = self.render(&nodes, names, stands).map_err(wrong)?;
        self.then(match stops {
            true => "M112".into(),
            false => lines + "\nPROBE_READY",
        });
        Ok(())
    }

    fn which(&self, line: &str) -> Option<usize> {
        let name = String::from_utf8_lossy(command(line.as_bytes())).to_uppercase();
        self.all.iter().position(|one| one.command == name)
    }

    /// The macro that a line calls. Homing in what homes is the machine's own, and so is homing
    /// axes that this is not for.
    fn is_called(&self, line: &str) -> Option<usize> {
        let which = self.which(line)?;
        let one = &self.all[which];
        if one.name == HOMING {
            let axes = self.sections.iter().find(|s| s.name == "homing_override");
            let axes = axes
                .and_then(|section| section.get("axes"))
                .unwrap_or("XYZ");
            let told = params(&one.command, line).map_or(Vec::new(), |(told, _)| told);
            let says = |axis: char| {
                let axis = axis.to_ascii_uppercase().to_string();
                told.iter().any(|(key, _)| *key.shown() == *axis)
            };
            let all = !"XYZ".chars().any(says);
            let inside = self.levels.iter().any(|level| level.which == which);
            if inside || !(all || axes.chars().any(says)) {
                return None;
            }
        }
        Some(which)
    }

    /// Begins with what waits longest, if anything does.
    fn run_errand(&mut self, stands: &Stands) -> Result<(), Error> {
        let lines = match self.waiting.pop_front() {
            None => return Ok(()),
            Some(Errand::Lines(lines)) => lines,
            Some(Errand::Template(name, gcode)) => {
                let wrong = |why: Error| Error(format!("[{name}]: {}", why.0));
                let nodes = parse::template(&gcode).map_err(wrong)?;
                let names = Vec::from([
                    ("params".into(), Value::dict(Vec::new())),
                    ("rawparams".into(), Value::text("")),
                    ("printer".into(), Value::Printer),
                ]);
                let (lines, stops) = self.render(&nodes, names, stands).map_err(wrong)?;
                match stops {
                    true => "M112".into(),
                    false => lines,
                }
            }
        };
        self.levels.push(Level {
            which: ERRAND,
            lines,
            at: 0,
        });
        Ok(())
    }

    /// Works a template out, and has people know what it says to them.
    fn render(
        &mut self,
        nodes: &[parse::Node],
        names: Vec<(Rc<str>, Value)>,
        stands: &Stands,
    ) -> Result<(String, bool), Error> {
        let sees = Printer {
            macros: self,
            stands,
            said: Default::default(),
        };
        let done = eval::render(nodes, names, &sees);
        let said = sees.said.take();
        said.iter().for_each(|text| self.says.say(text));
        done
    }

    /// Does what a line says that is about macros, and gives any other to the controller.
    fn obey(&mut self, line: &str, stands: &Stands, out: &mut Vec<u8>) -> Result<(), Error> {
        if let Some(which) = self.is_called(line) {
            return self.call(which, line, stands, out);
        }
        let name = String::from_utf8_lossy(command(line.as_bytes())).to_uppercase();
        if self.looks_into(&name, line.trim(), stands)? {
            return Ok(());
        }
        let mut give = |line: &str| {
            let line = line.split(';').next().unwrap_or("").trim();
            if line.len() > LINES - 1 {
                return fail("a line is too long");
            }
            if !line.is_empty() {
                out.extend_from_slice(line.as_bytes());
                out.push(b'\n');
            }
            Ok(())
        };
        // What a letter and a number are told is all that is behind them.
        let rest = || {
            let at = line.to_ascii_uppercase().find(&*name).unwrap_or(0);
            line[at + name.len()..].trim()
        };
        match &*name {
            "M117" => self.says.show(rest()),
            "M118" => {
                let text = self.prefixed(rest(), None);
                self.says.say(&text);
            }
            "SET_DISPLAY_TEXT" => {
                let text = told(line, "MSG").unwrap_or_default();
                self.says.show(&text);
            }
            "RESPOND" => {
                let text = told(line, "MSG").unwrap_or_default();
                let kind = told(line, "TYPE").map_or("echo".into(), |kind| kind.to_lowercase());
                match &*kind {
                    "echo" | "echo_no_space" | "command" => {
                        let own = told(line, "PREFIX").ok();
                        let text = match told(line, "TYPE") {
                            Ok(_) if own.is_none() => text,
                            _ => self.prefixed(&text, own.as_deref()),
                        };
                        self.says.say(&text);
                    }
                    "error" => self.says.say(&format!("!! {text}")),
                    _ => return fail(format!("RESPOND TYPE '{kind}' is invalid")),
                }
            }
            "UPDATE_DELAYED_GCODE" => {
                let (id, seconds) = (told(line, "ID")?, told(line, "DURATION")?);
                let seconds = seconds.trim().parse::<f32>().ok().filter(|s| *s >= 0.0);
                let Some(seconds) = seconds else {
                    return fail("UPDATE_DELAYED_GCODE: DURATION is no time");
                };
                if !self.delay(&id, seconds) {
                    return fail(format!("The value '{id}' is not valid for ID"));
                }
            }
            "SET_LED_TEMPLATE" => {
                self.go_by(line)?;
            }
            "SET_PIN" => {
                if !self.go_by(line)? {
                    give(line)?;
                }
            }
            "Z_OFFSET_APPLY_PROBE" if self.coil().is_some() && stands.offset[2] != 0.0 => {
                self.keep_coil(line, stands.offset[2].into());
            }
            "PROBE_EDDY_CURRENT_CALIBRATE"
            | "PROBE_EDDY_CURRENT_TAP_CALIBRATE"
            | "TEMPERATURE_PROBE_CALIBRATE"
            | "TEMPERATURE_PROBE_NEXT"
            | "TEMPERATURE_PROBE_COMPLETE" => self.see_to_coil(&name, line.trim(), stands)?,
            _ if self.palette.is_some()
                && (name.starts_with("PALETTE_") || palette::is_omega(&name)) =>
            {
                if let Some(line) = self.palette_does(&name, line.trim())? {
                    give(line)?;
                }
            }
            "SET_STEPPER_CARRIAGES" => give(&self.regears(line.trim())?)?,
            "ENDSTOP_PHASE_CALIBRATE" => self.calibrates_phase(line.trim())?,
            // To a step, if it is known how.
            "G28" if self.homed.origin.is_some() && !self.homes() => {
                let axes = ["X", "Y", "Z"].map(|axis| rest().to_ascii_uppercase().contains(axis));
                match axes {
                    [true, true, z] | [false, false, z @ false] => {
                        let z = z || axes == [false; 3];
                        self.then(format!(
                            "COREXY_HOME\n{}",
                            if z { "HOME_RAW Z0" } else { "" }
                        ));
                    }
                    _ => give(line)?,
                }
            }
            "HOME_RAW" => give(&format!("G28 {}", rest()))?,
            "HOME_FAILS" => {
                return fail(format!("Precise homing failed: {}", told(line, "MSG")?));
            }
            "Z_OFFSET_APPLY_PROBE" => self.keep_offset(true, stands),
            "Z_OFFSET_APPLY_ENDSTOP" => self.keep_offset(false, stands),
            "SAVE_CONFIG" => self.save(stands),
            "PHASE_STEPPING" => self.use_phase(line, stands)?,
            "CHOOSE_HOTEND" => self.choose_hotend(&told(line, "NAME")?)?,
            "FSENSOR_READ" => match stands.hall {
                Some(now) => self.says.say(&format!("filament sensor: {now}")),
                None => return fail("The filament sensor in the print head says nothing"),
            },
            "FSENSOR_CALIBRATE" => self.keep_hall(line, stands)?,
            "QUERY_ENDSTOPS" | "M119" | "QUERY_PROBE" => {
                // Once it is where it goes.
                if core::mem::replace(&mut self.rests, true) {
                    self.rests = false;
                    self.query(&name, stands);
                } else {
                    self.then(format!("M400\n{line}"));
                }
            }
            "SET_FILAMENT_SENSOR" | "QUERY_FILAMENT_SENSOR" => {
                let sensor = told(line, "SENSOR")?;
                let Some(which) = self.sensor(&sensor) else {
                    return fail(format!("The value '{sensor}' is not valid for SENSOR"));
                };
                if name.starts_with("SET") {
                    let is = told(line, "ENABLE").unwrap_or("1".into());
                    return give(&format!("{name} WHICH={which} ENABLE={is}"));
                }
                let there = match stands.feels >> which & 1 {
                    0 => "not detected",
                    _ => "detected",
                };
                self.says
                    .say(&format!("Filament Sensor {sensor}: filament {there}"));
            }
            "QUERY_FILAMENT_WIDTH"
            | "QUERY_RAW_FILAMENT_WIDTH"
            | "RESET_FILAMENT_WIDTH_SENSOR"
            | "ENABLE_FILAMENT_WIDTH_SENSOR"
            | "DISABLE_FILAMENT_WIDTH_SENSOR"
            | "ENABLE_FILAMENT_WIDTH_LOG"
            | "DISABLE_FILAMENT_WIDTH_LOG" => {
                if let Some(line) = self.see_to_thickness(&name, line.trim(), stands)? {
                    give(&line)?;
                }
            }
            "SET_PRINT_STATS_INFO" => self.count_layers(line, stands.job)?,
            "QUERY_BUTTON" => {
                let button = told(line, "BUTTON")?;
                let Some(is) = self.is_down(&button) else {
                    return fail(format!("The value '{button}' is not valid for BUTTON"));
                };
                self.says.say(&format!("{button}: {}", stands_for(is)));
            }
            "SKEW_PROFILE" => match told(line, "SAVE") {
                Ok(name) => self.keep_skew(&name, stands),
                Err(_) => give(line)?,
            },
            "ASKED" => self.has_heard(stands)?,
            "LOAD_CELL_TARE"
            | "LOAD_CELL_READ"
            | "LOAD_CELL_CALIBRATE"
            | "LOAD_CELL_DIAGNOSTIC"
                if !self.scales.is_empty() =>
            {
                self.see_to_scale(&name, line.trim(), stands)?;
            }
            "LOAD_CELL_TEST_TAP" => self.see_to_scale(&name, line.trim(), stands)?,
            "TARE" | "CALIBRATE" | "ACCEPT" | "ABORT" if self.weighing.is_some() => {
                self.see_to_scale(&name, line.trim(), stands)?;
            }
            "MANUAL_PROBE"
            | "Z_ENDSTOP_CALIBRATE"
            | "PROBE_CALIBRATE"
            | "AXIS_TWIST_COMPENSATION_CALIBRATE"
            | "DELTA_CALIBRATE"
            | "BED_SCREWS_ADJUST"
            | "TESTZ"
            | "ACCEPT"
            | "NEXT"
            | "ADJUSTED"
            | "ABORT"
            | "GUIDE_ON" => {
                let line = line.trim();
                if !self.by_hand(&name, line, stands)? {
                    return fail(format!("Unknown command:\"{name}\""));
                }
            }
            "DELTA_ANALYZE" => {
                if core::mem::replace(&mut self.rests, true) {
                    self.rests = false;
                    self.analyze(line, stands)?;
                } else {
                    self.then(format!("M400\n{line}"));
                }
            }
            "M105" | "M114" | "M115" | "GET_POSITION" | "GET_GCODE_OFFSET" | "GET_RETRACTION"
            | "HELP" | "STATUS" => {
                self.answer(&name, stands);
            }
            // By how much somebody wants it to be off is kept, as with Sovol's own.
            "Z_OFFSET_CALIBRATION" => {
                let kept = self.kept.iter().find(|(name, _)| name == "offsetadjust");
                let adjust = kept.and_then(|(_, value)| {
                    value.trim_matches(['\'', '"']).trim().parse::<f32>().ok()
                });
                give(&format!(
                    "Z_OFFSET_CALIBRATION ADJUST={:.4}",
                    adjust.unwrap_or(0.0)
                ))?;
            }
            "BED_MESH_CALIBRATE" => {
                let adapted = self.adapted(line);
                self.names_mesh(line, adapted.is_some())?;
                let line = adapted.as_deref().unwrap_or(line);
                match self.is_by_hand(line) {
                    true => self.mesh_by_hand(line)?,
                    false => give(line)?,
                }
            }
            "BED_MESH_PROFILE" if self.has("bed_mesh") => {
                if !self.mesh_profile(line.trim(), stands)? {
                    give(line)?;
                }
            }
            "BED_MESH_OUTPUT" | "BED_MESH_MAP" if self.has("bed_mesh") => {
                self.shows_mesh(&name, line, stands);
            }
            "SET_GCODE_VARIABLE" => {
                let [of, variable, value] =
                    ["MACRO", "VARIABLE", "VALUE"].map(|key| told(line, key));
                let (of, variable, value) = (of?, variable?, value?);
                let one = self.all.iter_mut().find(|one| one.name == of);
                let Some(one) = one else {
                    return fail(format!("SET_GCODE_VARIABLE: there is no macro {of}"));
                };
                let Some(at) = one.variables.iter().position(|(n, _)| *n == variable) else {
                    return fail(format!("{of} has no variable '{variable}'"));
                };
                // They were those that it was set up with until now.
                Arc::make_mut(&mut one.variables)[at].1 = parse::literal(&value)?.repr();
            }
            "SAVE_VARIABLE" => {
                if !self.sections.iter().any(|s| s.name == "save_variables") {
                    return Ok(());
                }
                let (variable, value) = (told(line, "VARIABLE")?, told(line, "VALUE")?);
                if variable.to_lowercase() != variable {
                    return fail("VARIABLE must not contain upper case");
                }
                let value = parse::literal(&value)?.repr();
                let others = self.kept.iter().filter(|(n, _)| *n != variable);
                let others: usize = others.map(|(n, v)| n.len() + v.len() + 6).sum();
                if others + variable.len() + value.len() > KEPT {
                    return fail("there is no room to save more variables");
                }
                match self.kept.iter_mut().find(|(n, _)| *n == variable) {
                    Some((_, old)) => *old = value,
                    None => self.kept.push((variable, value)),
                }
            }
            _ => match self.renamed.iter().find(|(new, _)| *new == name) {
                Some((new, old)) => {
                    let upper = line.to_ascii_uppercase();
                    let at = upper.find(&**new).unwrap_or(0);
                    let line = format!("{old}{}", &line[at + new.len()..]);
                    match &**old {
                        "BED_MESH_CALIBRATE" => give(&self.adapted(&line).unwrap_or(line))?,
                        _ => give(&line)?,
                    }
                }
                None => give(line)?,
            },
        }
        Ok(())
    }

    /// What is said with what comes before it: what a line says, or `[respond]`. What a console shows to
    /// tell such lines from others is left out.
    fn prefixed(&self, text: &str, own: Option<&str>) -> String {
        let section = self
            .sections
            .iter()
            .find(|section| section.name == "respond");
        let usual = section.and_then(|section| {
            let error = section.get("default_type").map(str::trim) == Some("error");
            section.get("default_prefix").or(error.then_some("!!"))
        });
        match own.or(usual).map(str::trim) {
            None | Some("" | "echo:" | "//") => text.into(),
            Some(prefix) => format!("{prefix} {text}"),
        }
    }

    /// These lines come next.
    fn then(&mut self, lines: String) {
        self.levels.push(Level {
            which: ERRAND,
            lines,
            at: 0,
        });
    }

    /// Works a macro out. Its lines come next.
    fn call(
        &mut self,
        which: usize,
        line: &str,
        stands: &Stands,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        // Where the head is taken to be before it homes: that comes first, for this to see.
        if self.all[which].name == HOMING
            && !core::mem::replace(&mut self.placed, false)
            && let Some(section) = self.sections.iter().find(|s| s.name == "homing_override")
        {
            let (mut first, mut axes) = (String::new(), String::new());
            for axis in ["x", "y", "z"] {
                if let Some(at) = section.get(&format!("set_position_{axis}")) {
                    first += &format!(" {}={at}", axis.to_uppercase());
                    axes += axis;
                }
            }
            if !axes.is_empty() {
                self.placed = true;
                self.levels.push(Level {
                    which: ERRAND,
                    lines: format!("SET_KINEMATIC_POSITION{first} SET_HOMED={axes}\n{line}"),
                    at: 0,
                });
                return Ok(());
            }
        }
        let one = &self.all[which];
        let wrong = |why: Error| Error(format!("{}: {}", one.command, why.0));
        if self.levels.iter().any(|level| level.which == which) {
            return Err(wrong(Error("it calls itself".into())));
        }
        let mut names: Vec<(Rc<str>, Value)> = Vec::new();
        let (told, rest) = params(&one.command, line).map_err(wrong)?;
        names.push(("params".into(), Value::dict(told)));
        names.push(("rawparams".into(), Value::text(rest)));
        names.push(("printer".into(), Value::Printer));
        for (name, value) in one.names() {
            let name = name.shown();
            if !names.iter().any(|(n, _)| **n == *name) {
                names.push((name.into(), value));
            }
        }
        let nodes = parse::template(&one.gcode.of(&self.text)).map_err(wrong)?;
        let command = one.command.clone();
        let wrong = |why: Error| Error(format!("{command}: {}", why.0));
        let (lines, stops) = self.render(&nodes, names, stands).map_err(wrong)?;
        if stops {
            // At once, whatever else it says.
            out.extend_from_slice(b"M112\n");
            return Ok(());
        }
        self.levels.push(Level {
            which,
            lines,
            at: 0,
        });
        Ok(())
    }
}

/// What a line says of `key`.
fn told(line: &str, key: &str) -> Result<String, Error> {
    let words = Words::read(line.as_bytes()).filter(|words| words.check().is_ok());
    let Some(words) = words else {
        return fail(format!("Malformed command '{line}'"));
    };
    match words.value(key) {
        Some(value) => {
            Ok(String::from_utf8_lossy(&value.bytes().collect::<Vec<u8>>()).into_owned())
        }
        None => fail(format!("Error on '{line}': missing {key}")),
    }
}

/// Whether a command is a letter with a number, as with Klipper: what it is told is read in
/// another way then.
fn is_traditional(name: &str) -> bool {
    let mut letters = name.chars();
    letters.next().is_some_and(|c| c.is_ascii_uppercase())
        && letters.next().is_some_and(|c| c.is_ascii_digit())
        && name[1..].parse::<f64>().is_ok()
}

/// What a macro is told: `params`, and `rawparams`.
fn params(name: &str, line: &str) -> Result<(Vec<(Value, Value)>, String), Error> {
    let line = line.trim();
    let upper = line.to_ascii_uppercase();
    let at = upper.find(name).unwrap_or(0);
    let mut rest = &line[at + name.len()..];
    if at > 0
        && let Some((before, sum)) = rest.rsplit_once('*')
        && !sum.is_empty()
        && sum.bytes().all(|b| b.is_ascii_digit())
    {
        rest = before;
    }
    let rest = rest.strip_prefix(char::is_whitespace).unwrap_or(rest);
    let mut out = Vec::new();
    if is_traditional(name) {
        // Letters, each with all that comes until the next.
        let is_letter = |c: char| c.is_ascii_uppercase() || c == '_';
        let mut left = upper.split(';').next().unwrap_or("");
        left = &left[left
            .find(|c| is_letter(c) || c == '*')
            .unwrap_or(left.len())..];
        while !left.is_empty() {
            let letters = left.find(|c| !is_letter(c)).unwrap_or(left.len()).max(1);
            let (key, after) = left.split_at(letters);
            let end = after.find(|c| is_letter(c) || c == '*');
            let (value, after) = after.split_at(end.unwrap_or(after.len()));
            put(&mut out, Value::text(key), Value::text(value.trim()));
            left = after;
        }
        return Ok((out, rest.into()));
    }
    // Read as if it were a command of Klipper's own.
    let line = format!("AA {rest}");
    let words = Words::read(line.as_bytes()).filter(|words| words.check().is_ok());
    let Some(words) = words else {
        return fail(format!("Malformed command '{line}'"));
    };
    for (key, value) in words.told().filter_map(Result::ok) {
        let key = String::from_utf8_lossy(key).to_uppercase();
        let value = value.bytes().collect::<Vec<u8>>();
        let value = String::from_utf8_lossy(&value).into_owned();
        put(&mut out, Value::text(key), Value::text(value));
    }
    Ok((out, rest.into()))
}

/// How Klipper calls a button that is pressed, or not.
fn stands_for(pressed: bool) -> &'static str {
    match pressed {
        true => "PRESSED",
        false => "RELEASED",
    }
}

/// Without a printer.
struct Nothing;

impl eval::Sees for Nothing {
    fn object(&self, _: &str) -> Option<Value> {
        None
    }

    fn objects(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Works out a template by itself, with the names of a dictionary written as in Python: to
/// compare that with Jinja (`tools/klipper/templates.py`).
pub fn render(template: &str, names: &str) -> Result<String, Error> {
    let names = parse::literal(names)?;
    let nodes = parse::template(template)?;
    let mut all = Vec::new();
    for pair in filters::method(&names, "items", &Given::default())?.items()? {
        let pair = pair.items()?;
        all.push((pair[0].shown().into(), pair[1].clone()));
    }
    eval::render(&nodes, all, &Nothing).map(|(out, _)| out)
}
