// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lights and pins that go by a template, `[display_template]`: worked out again twice a second.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_cnc::{Command, Stands, Status, Words};

use crate::config::Section;
use crate::eval::Sees;
use crate::printer::Printer;
use crate::value::{Error, Value, fail, put};
use crate::{Macros, eval, parse};

/// Milliseconds between two looks.
const EVERY: u32 = 500;
/// The most things that go by one.
const SHOWN: usize = 32;

/// What goes by a template.
#[derive(Clone, Debug)]
pub(crate) struct Shown {
    /// Its place among `hs_cnc::extra_sections`, and which light of a chain, or zero for all.
    what: (u8, u16),
    /// What of the pin is all. Nothing for a light.
    scale: Option<f64>,
    template: String,
    /// What it is told, as Python writes it.
    told: Vec<(String, String)>,
    /// What it was told last.
    last: Option<[f32; 4]>,
}

/// Looks at those there are: a wrong one is found when the machine is set up.
pub(crate) fn check(sections: &[Section]) -> Result<(), Error> {
    for section in sections {
        if !section.name.starts_with("display_template ") {
            continue;
        }
        let wrong = |why: &str| Error(format!("[{}]: {why}", section.name));
        let text = section.get("text").ok_or_else(|| wrong("it has no text"))?;
        parse::template(text).map_err(|why| wrong(&why.0))?;
        for (key, value) in &section.all {
            if key.starts_with("param_") {
                parse::literal(value).map_err(|_| wrong(&format!("{key} is no value")))?;
            }
        }
    }
    Ok(())
}

impl Macros {
    fn template(&self, name: &str) -> Option<&Section> {
        let mut all = self.sections.iter();
        all.find(|section| section.name.strip_prefix("display_template ") == Some(name))
    }

    /// Has a light or a pin go by a template, or no longer: `SET_LED_TEMPLATE`, and `SET_PIN` with
    /// `TEMPLATE`. `false` if the line is not about that.
    pub(crate) fn go_by(&mut self, line: &str) -> Result<bool, Error> {
        let Some(words) = Words::read(line.as_bytes()).filter(|words| words.check().is_ok()) else {
            return fail(format!("Malformed command '{line}'"));
        };
        let text = |key: &str| -> Option<String> {
            let value: Vec<u8> = words.value(key)?.bytes().collect();
            Some(String::from_utf8_lossy(&value).into_owned())
        };
        let Some(name) = text("TEMPLATE") else {
            return Ok(false);
        };
        let (of, light) = match (text("LED"), text("PIN")) {
            (Some(led), _) => (led, true),
            (_, Some(pin)) => (pin, false),
            _ => return fail("TEMPLATE: for what?"),
        };
        let extras = self
            .sections
            .iter()
            .filter(|s| hs_cnc::is_extra(&s.name).is_some());
        let found = extras.enumerate().find(|(_, section)| {
            hs_cnc::is_extra(&section.name).is_some_and(|(kind, name)| {
                let is_light =
                    matches!(kind, "led" | "neopixel" | "dotstar" | "pca9533" | "pca9632");
                let is_pin = matches!(kind, "output_pin" | "pwm_tool" | "pwm_cycle_time");
                name == of && if light { is_light } else { is_pin }
            })
        });
        let Some((at, section)) = found else {
            return fail(format!("there is no '{of}'"));
        };
        let index = match text("INDEX") {
            None => 0,
            Some(index) => match index.trim().parse::<u16>() {
                Ok(index) if index > 0 => index,
                _ => return fail("INDEX is no light"),
            },
        };
        // One alone is all there is.
        let index = if section.name.starts_with("led ") {
            0
        } else {
            index
        };
        let scale = section.get("scale").and_then(|scale| scale.parse().ok());
        let scale = (!light).then_some(scale.unwrap_or(1.0));
        let what = (at as u8, index);
        // One for all of a chain is in place of those for some of it.
        self.shown
            .retain(|shown| shown.what != what && (shown.what.0 != what.0 || index != 0));
        if name.is_empty() {
            return Ok(true);
        }
        let Some(template) = self.template(&name) else {
            return fail(format!("Unknown display_template '{name}'"));
        };
        let mut told = Vec::new();
        for (key, value) in words.told().filter_map(Result::ok) {
            let key = String::from_utf8_lossy(key).to_lowercase();
            if !key.starts_with("param_") {
                continue;
            }
            if template.get(&key).is_none() {
                return fail(format!("Invalid display_template parameter: {key}"));
            }
            let value: Vec<u8> = value.bytes().collect();
            let value = parse::literal(&String::from_utf8_lossy(&value))?;
            told.push((key, value.repr()));
        }
        if self.shown.len() == SHOWN {
            return fail("too many things go by a template");
        }
        self.shown.push(Shown {
            what,
            scale,
            template: name,
            told,
            last: None,
        });
        // At once.
        self.showed = self.now.wrapping_sub(EVERY);
        Ok(true)
    }

    /// What the lights and pins that go by a template are to be told now: only what is not as it
    /// was. To be asked now and then, after [`Self::tick`].
    pub fn shows(&mut self, status: &Status) -> Vec<Command> {
        if self.shown.is_empty() || self.now.wrapping_sub(self.showed) < EVERY {
            return Vec::new();
        }
        self.showed = self.now;
        let mut stands = self.seen.unwrap_or_else(Stands::at_first);
        stands.follow(status);
        let mut out = Vec::new();
        for i in 0..self.shown.len() {
            let shown = &self.shown[i];
            let told = shown.told.iter().map(|(key, value)| {
                let value = parse::literal(value).unwrap_or(Value::None);
                (Rc::from(&**key), value)
            });
            let sees = Printer {
                macros: self,
                stands: &stands,
                said: Default::default(),
            };
            // As with Klipper one that goes wrong is dark.
            let text = sees.shown(&shown.template, told.collect());
            let text = text.unwrap_or_default();
            let share = |text: &str| -> Option<f32> {
                let value: f32 = text.trim().parse().ok()?;
                value.is_finite().then(|| value.clamp(0.0, 1.0))
            };
            let all: Option<Vec<f32>> = text.split(',').take(4).map(share).collect();
            let all = all.unwrap_or_default();
            let mut now = [0, 1, 2, 3].map(|i| all.get(i).copied().unwrap_or(0.0));
            if let Some(scale) = shown.scale {
                now = [now[0] * scale as f32, 0.0, 0.0, 0.0];
            }
            if shown.last != Some(now) {
                out.push(match shown.what {
                    (at, 0) => Command::Set(at, now),
                    (at, light) => Command::Light(at, light, now),
                });
                self.shown[i].last = Some(now);
            }
        }
        out
    }
}

impl Printer<'_> {
    /// What a `[display_template]` comes to.
    pub(crate) fn shown(&self, name: &str, told: Vec<(Rc<str>, Value)>) -> Result<String, Error> {
        let Some(section) = self.macros.template(name) else {
            return fail(format!("Unknown display_template '{name}'"));
        };
        let mut takes = Vec::new();
        for (key, value) in &section.all {
            if key.starts_with("param_") {
                let value = parse::literal(value)?;
                put(&mut takes, Value::text(&**key), value);
            }
        }
        for (key, value) in told {
            if !takes.iter().any(|(k, _)| *k.shown() == *key) {
                return fail(format!("Invalid parameter to display_template {name}"));
            }
            put(&mut takes, Value::text(&*key), value);
        }
        let mut names: Vec<(Rc<str>, Value)> = Vec::from([("printer".into(), Value::Printer)]);
        names.extend(
            takes
                .into_iter()
                .map(|(key, value)| (key.shown().into(), value)),
        );
        let nodes = parse::template(section.get("text").unwrap_or(""))?;
        let (text, _) = eval::render(&nodes, names, self as &dyn Sees)?;
        Ok(text.trim().to_string())
    }
}
