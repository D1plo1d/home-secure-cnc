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

mod config;
mod eval;
mod filters;
mod number;
mod parse;
mod printer;
mod value;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{LINES, Stands, Words, command};

use config::Section;
use filters::Given;
use printer::Printer;
pub use value::Error;
use value::{Value, fail, put};

/// One of them.
#[derive(Clone, Debug)]
struct Macro {
    /// As in its section.
    name: String,
    /// What it is called by: the same in capitals.
    command: String,
    gcode: String,
    /// Its variables as Python writes them: as they are, and as they were set up.
    variables: Vec<(String, String)>,
    before: Vec<(String, String)>,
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
    which: usize,
    lines: String,
    at: usize,
}

/// All the macros of a machine, and how far a job is in them.
#[derive(Clone, Debug, Default)]
pub struct Macros {
    sections: Vec<Section>,
    all: Vec<Macro>,
    /// What was called something before a macro took its name: the new name, and the old one.
    renamed: Vec<(String, String)>,
    /// `SAVE_VARIABLE`'s, as Python writes them.
    kept: Vec<(String, String)>,
    levels: Vec<Level>,
    /// The job that variables are of.
    job: u32,
}

/// The most that is kept with `SAVE_VARIABLE`, in bytes.
const KEPT: usize = 1000;

impl Macros {
    /// Those of a `printer.cfg`. If something is wrong with one, that says what.
    pub fn read(text: &str) -> Result<Self, Error> {
        let sections = config::read(text);
        let mut new = Self::default();
        for section in &sections {
            let Some(name) = section.name.strip_prefix("gcode_macro ") else {
                continue;
            };
            let name = name.trim();
            let wrong = |why: Error| Error(format!("[gcode_macro {name}]: {}", why.0));
            let Some(gcode) = section.get("gcode") else {
                return Err(wrong(Error("it has no gcode".into())));
            };
            parse::template(gcode).map_err(wrong)?;
            let mut variables = Vec::new();
            for (key, value) in &section.all {
                if let Some(key) = key.strip_prefix("variable_") {
                    let literal = parse::literal(value);
                    let literal = literal.map_err(|why| {
                        wrong(Error(format!("variable_{key} is no value: {}", why.0)))
                    })?;
                    variables.push((key.to_string(), literal.repr()));
                }
            }
            let command = name.to_uppercase();
            if let Some(old) = section.get("rename_existing") {
                new.renamed.push((old.to_uppercase(), command.clone()));
            }
            new.all.push(Macro {
                name: name.into(),
                command,
                gcode: gcode.into(),
                before: variables.clone(),
                variables,
            });
        }
        new.sections = sections;
        // What they look like themselves is in `all`.
        for section in &mut new.sections {
            if section.name.starts_with("gcode_macro ") {
                section.all.retain(|(key, _)| key != "gcode");
            }
        }
        Ok(new)
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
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
        if self.job != stands.job {
            self.job = stands.job;
            self.begin();
        }
        if let Some(line) = call {
            self.levels.clear();
            let line = String::from_utf8_lossy(line);
            self.obey(&line, stands, out)?;
        }
        while let Some(level) = self.levels.last_mut() {
            let rest = &level.lines[level.at..];
            if rest.is_empty() {
                self.levels.pop();
                continue;
            }
            let end = rest.find('\n').unwrap_or(rest.len());
            let line = rest[..end].trim().to_string();
            let calls = self.which(&line).is_some();
            if !out.is_empty() && (calls || out.len() + line.len() + 1 > LINES) {
                return Ok(false);
            }
            if let Some(level) = self.levels.last_mut() {
                level.at = (level.at + end + 1).min(level.lines.len());
            }
            self.obey(&line, stands, out)?;
        }
        Ok(true)
    }

    fn which(&self, line: &str) -> Option<usize> {
        let name = String::from_utf8_lossy(command(line.as_bytes())).to_uppercase();
        self.all.iter().position(|one| one.command == name)
    }

    /// Does what a line says that is about macros, and gives any other to the controller.
    fn obey(&mut self, line: &str, stands: &Stands, out: &mut Vec<u8>) -> Result<(), Error> {
        if let Some(which) = self.which(line) {
            return self.call(which, line, stands, out);
        }
        let name = String::from_utf8_lossy(command(line.as_bytes())).to_uppercase();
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
        match &*name {
            "SET_GCODE_VARIABLE" => {
                let [of, variable, value] =
                    ["MACRO", "VARIABLE", "VALUE"].map(|key| told(line, key));
                let (of, variable, value) = (of?, variable?, value?);
                let one = self.all.iter_mut().find(|one| one.name == of);
                let Some(one) = one else {
                    return fail(format!("SET_GCODE_VARIABLE: there is no macro {of}"));
                };
                let place = one.variables.iter_mut().find(|(n, _)| *n == variable);
                let Some((_, old)) = place else {
                    return fail(format!("{of} has no variable '{variable}'"));
                };
                *old = parse::literal(&value)?.repr();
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
                    give(&format!("{old}{}", &line[at + new.len()..]))?;
                }
                None => give(line)?,
            },
        }
        Ok(())
    }

    /// Works a macro out. Its lines come next.
    fn call(
        &mut self,
        which: usize,
        line: &str,
        stands: &Stands,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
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
        let nodes = parse::template(&one.gcode).map_err(wrong)?;
        let sees = Printer {
            macros: self,
            stands,
        };
        let (lines, stops) = eval::render(&nodes, names, &sees).map_err(wrong)?;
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
