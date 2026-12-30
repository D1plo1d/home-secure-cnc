// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is run without a job calling it: a line that a person has typed, `[delayed_gcode]`, what
//! is to happen when the filament is gone or nobody is there. One at a time, whenever the machine
//! has time for it (`hs_cnc::Command::Errand`). And what macros say to people.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_cnc::{Config, Stands};

use crate::config::Section;
use crate::value::{Error, fail};
use crate::{Macros, parse, told};

/// The most that wait.
const WAITING: usize = 8;
/// The most messages that are kept, and the longest, in bytes.
const SAID: usize = 8;
const LONGEST: usize = 240;
const LONGEST_TABLE: usize = 6000;

/// Something to run.
#[derive(Clone, Debug)]
pub(crate) enum Errand {
    /// Lines as they are.
    Lines(String),
    /// A template, and what it is called.
    Template(String, String),
}

/// A `[delayed_gcode]`.
#[derive(Clone, Debug)]
pub(crate) struct Later {
    name: String,
    gcode: String,
    /// When it is due, in milliseconds, which may wrap round.
    due: Option<u32>,
    /// Seconds until then from when the machine is switched on, if that has not begun.
    first: Option<f32>,
}

/// What has been said to people.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Says {
    /// How many there were since it was switched on.
    pub count: u32,
    /// The last of them, the oldest first.
    pub lines: VecDeque<String>,
    /// What `M117` has a display show.
    pub shows: String,
    /// What a macro asks somebody: Klipper's `action:prompt_begin` and the like.
    pub asks: Option<Prompt>,
}

/// Something that a macro asks, with an answer to each that is a line of G-code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    /// What it is about.
    pub title: String,
    /// What it says, one after the other.
    pub texts: Vec<String>,
    /// The answers.
    pub buttons: Vec<Button>,
    /// Whether all of it is there: before that nobody sees any of it.
    pub is_shown: bool,
}

/// An answer to a [`Prompt`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Button {
    /// What is on it.
    pub label: String,
    /// What the printer does then.
    pub does: String,
    /// `primary`, `secondary`, `info`, `warning` or `error`, if it says so.
    pub style: String,
}

/// No more texts and answers than that.
const ASKED: usize = 16;

impl Says {
    pub(crate) fn say(&mut self, text: &str) {
        // As a macro of its own says it, or `RESPOND TYPE=command`.
        let bare = text.trim().trim_start_matches("// ");
        if let Some(asks) = bare.strip_prefix("action:prompt_") {
            return self.ask(asks);
        }
        self.say_all(short(text));
    }

    /// Klipper's `action:prompt_begin`, `_text`, `_button`, `_footer_button`, `_show` and `_end`. That some go side by
    /// side does not matter here.
    fn ask(&mut self, line: &str) {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = short(rest);
        match what.trim() {
            "begin" => {
                self.asks = Some(Prompt {
                    title: rest.into(),
                    ..Prompt::default()
                });
            }
            "end" => self.asks = None,
            _ => {}
        }
        let Some(asks) = &mut self.asks else { return };
        match what.trim() {
            "text" if asks.texts.len() < ASKED => asks.texts.push(rest.into()),
            "button" | "footer_button" if asks.buttons.len() < ASKED => {
                let mut parts = rest.split('|').map(str::trim);
                let label = parts.next().unwrap_or("");
                let does = parts.next().filter(|does| !does.is_empty());
                asks.buttons.push(Button {
                    label: label.into(),
                    does: does.unwrap_or(label).into(),
                    style: parts.next().unwrap_or("").into(),
                });
            }
            "show" => asks.is_shown = true,
            _ => {}
        }
    }

    /// The same of what is long, as a table is.
    pub(crate) fn say_all(&mut self, text: &str) {
        let text = text.trim();
        let text = &text[..text.floor_char_boundary(LONGEST_TABLE)];
        if text.is_empty() {
            return;
        }
        self.count = self.count.wrapping_add(1);
        if self.lines.len() == SAID {
            self.lines.pop_front();
        }
        self.lines.push_back(text.into());
    }

    pub(crate) fn show(&mut self, text: &str) {
        self.shows = short(text).into();
    }
}

fn short(text: &str) -> &str {
    let text = text.trim();
    &text[..text.floor_char_boundary(LONGEST)]
}

/// The templates of a machine that no job calls.
pub(crate) fn laters(sections: &[Section]) -> Result<alloc::vec::Vec<Later>, Error> {
    let mut out = alloc::vec::Vec::new();
    for section in sections {
        let Some(name) = section.name.strip_prefix("delayed_gcode ") else {
            continue;
        };
        let wrong = |why: &str| Error(format!("[{}]: {why}", section.name));
        let gcode = section
            .get("gcode")
            .ok_or_else(|| wrong("it has no gcode"))?;
        parse::template(gcode).map_err(|why| wrong(&why.0))?;
        let first = match section.get("initial_duration") {
            None => None,
            Some(value) => {
                let seconds = value.parse::<f32>().ok();
                let seconds = seconds.filter(|s| (0.0..=1e6).contains(s));
                let seconds = seconds.ok_or_else(|| wrong("initial_duration is no time"))?;
                (seconds > 0.0).then_some(seconds)
            }
        };
        out.push(Later {
            name: name.trim().into(),
            gcode: gcode.into(),
            due: None,
            first,
        });
    }
    // Those that an event runs are looked at now, too.
    for section in sections {
        for key in [
            "gcode",
            "runout_gcode",
            "insert_gcode",
            "press_gcode",
            "release_gcode",
            "activate_gcode",
            "deactivate_gcode",
        ] {
            let is_it = match key {
                "gcode" => section.name == "idle_timeout",
                "activate_gcode" | "deactivate_gcode" => section.name == "probe",
                "press_gcode" | "release_gcode" => section.name.starts_with("gcode_button "),
                _ => crate::feel::is_sensor(&section.name),
            };
            if let Some(gcode) = section.get(key).filter(|_| is_it) {
                parse::template(gcode)
                    .map_err(|why| Error(format!("[{}]: {key}: {}", section.name, why.0)))?;
            }
        }
    }
    Ok(out)
}

pub(crate) fn milliseconds(seconds: f32) -> u32 {
    (seconds * 1000.0).min(1e9) as u32
}

impl Macros {
    /// Has it run a line that a person has typed. `false` if too many wait already.
    pub fn tell(&mut self, line: &str) -> bool {
        self.wait_for(Errand::Lines(line.to_string()))
    }

    pub(crate) fn wait_for(&mut self, errand: Errand) -> bool {
        let fits = self.waiting.len() < WAITING;
        if fits {
            self.waiting.push_back(errand);
        }
        fits
    }

    /// Whether there is something to run that no job calls.
    pub fn wants(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Says what somebody has asked for.
    pub(crate) fn answer(&mut self, what: &str, stands: &Stands) {
        let place = |[x, y, z]: [f64; 3], e: f64| format!("X:{x:.3} Y:{y:.3} Z:{z:.3} E:{e:.3}");
        let [x, y, z, e] = stands.at;
        let text = match what {
            "M105" => {
                let heat = |[now, to, _]: [f32; 3]| format!("{now:.1} /{to:.1}");
                let [nozzle, bed] = stands.heat.map(|h| h.map(heat));
                let bed = bed.map(|bed| format!("B:{bed}"));
                let nozzle = nozzle.map(|nozzle| format!("T0:{nozzle}"));
                let mut all: alloc::vec::Vec<String> =
                    [bed, nozzle].into_iter().flatten().collect();
                all.extend(self.called(stands));
                all.sort();
                all.join(" ")
            }
            "M114" => {
                let [x, y, z, e] = stands.said;
                place([x, y, z], e)
            }
            "GET_POSITION" => {
                self.says.say(&format!("machine: {}", place([x, y, z], e)));
                let [x, y, z, e] = stands.said;
                format!("gcode: {}", place([x, y, z], e))
            }
            "GET_GCODE_OFFSET" => {
                let [x, y, z, _] = stands.offset;
                format!("offset: X:{x:.3} Y:{y:.3} Z:{z:.3}")
            }
            "GET_RETRACTION" => match stands.retraction {
                Some(now) => format!(
                    "RETRACT_LENGTH={:.5} RETRACT_SPEED={:.5} UNRETRACT_EXTRA_LENGTH={:.5} \
                     UNRETRACT_SPEED={:.5}",
                    now.length, now.speed, now.extra, now.back_speed
                ),
                None => return,
            },
            "STATUS" => "Printer is ready".into(),
            "M115" => "FIRMWARE_VERSION:1 FIRMWARE_NAME:PrintSpool".into(),
            _ => "All that there is: docs/machine.md, G-code".into(),
        };
        self.says.say(&text);
    }

    /// `SET_PRINT_STATS_INFO`.
    pub(crate) fn count_layers(&mut self, line: &str, job: u32) -> Result<(), Error> {
        let number = |key: &str| match told(line, key) {
            Err(_) => Ok(None),
            Ok(said) => match said.trim().parse::<u32>() {
                Ok(layer) => Ok(Some(layer)),
                Err(_) => fail(format!("{key} is no number")),
            },
        };
        let [mut total, mut current] = self.layers(job);
        match number("TOTAL_LAYER")? {
            None => {}
            Some(0) => (total, current) = (None, None),
            Some(all) => {
                total = Some(all);
                current = Some(current.unwrap_or(0).min(all));
            }
        }
        if let (Some(all), Some(layer)) = (total, number("CURRENT_LAYER")?) {
            current = Some(layer.min(all));
        }
        self.layers = (job, [total, current]);
        Ok(())
    }

    /// How many layers the job has said that it has, and which it is at.
    pub(crate) fn layers(&self, job: u32) -> [Option<u32>; 2] {
        let (of, layers) = self.layers;
        if of == job { layers } else { [None; 2] }
    }

    /// Forgets what waits.
    pub fn forget_errands(&mut self) {
        self.waiting.clear();
    }

    /// To be told the time now and then, in milliseconds.
    pub fn tick(&mut self, now: u32) {
        self.now = now;
        self.solve_on();
        for i in 0..self.later.len() {
            let later = &mut self.later[i];
            if let Some(first) = later.first.take() {
                later.due = Some(now.wrapping_add(milliseconds(first)));
            }
            let is_due = |due: u32| now.wrapping_sub(due) < u32::MAX / 2;
            if later.due.is_some_and(is_due) {
                let name = format!("delayed_gcode {}", later.name);
                let errand = Errand::Template(name, later.gcode.clone());
                if self.waiting.len() < WAITING {
                    self.later[i].due = None;
                    self.waiting.push_back(errand);
                }
            }
        }
    }

    /// `UPDATE_DELAYED_GCODE`. Whether there is one of that name.
    pub(crate) fn delay(&mut self, name: &str, seconds: f32) -> bool {
        let now = self.now;
        let later = self.later.iter_mut().find(|later| later.name == name);
        let Some(later) = later else { return false };
        later.due = (seconds > 0.0).then(|| now.wrapping_add(milliseconds(seconds)));
        true
    }

    /// Nobody has used it for a while: `[idle_timeout]`.
    pub fn tires(&mut self) {
        let mut all = self.sections.iter();
        let section = all.find(|section| section.name == "idle_timeout");
        if let Some(gcode) = section.and_then(|section| section.get("gcode")) {
            let errand = Errand::Template("idle_timeout".into(), gcode.into());
            self.wait_for(errand);
        }
    }

    /// Buttons, in the order of the settings.
    fn buttons(&self) -> impl Iterator<Item = (usize, &Section)> {
        let all = self.sections.iter();
        all.filter(|section| section.name.starts_with("gcode_button "))
            .enumerate()
    }

    /// What `M105` says of everything that has a `gcode_id`.
    fn called(&self, stands: &Stands) -> alloc::vec::Vec<String> {
        let sees = crate::printer::Printer {
            macros: self,
            stands,
            said: Default::default(),
        };
        let all = self.sections.iter().filter_map(|section| {
            let id = section.get("gcode_id")?.trim();
            let now = sees.number(&section.name, "temperature")?;
            let to = sees.number(&section.name, "target").unwrap_or(0.0);
            Some(format!("{id}:{now:.1} /{to:.1}"))
        });
        all.collect()
    }

    /// Whether the button of this name is pressed, if there is one.
    pub(crate) fn is_down(&self, name: &str) -> Option<bool> {
        let mut all = self.buttons();
        let (at, _) = all.find(|(_, section)| {
            section
                .name
                .split_once(' ')
                .is_some_and(|(_, is)| is.trim() == name)
        })?;
        Some(self.presses >> at & 1 != 0)
    }

    /// Has it run what buttons are for: which of them are pressed now, as bits
    /// (`hs_cnc::Status::buttons`).
    pub fn press(&mut self, now: u8) {
        // One that is to stay as it is for a while before it counts has not changed until then.
        let differs = now ^ self.presses;
        if differs == 0 {
            self.presses_since = [None; 8];
            return;
        }
        let mut now = now;
        let mut since = self.presses_since;
        for (at, section) in self.buttons() {
            let bit = 1u8 << (at & 7);
            let long = section
                .get("debounce_delay")
                .and_then(|is| is.trim().parse().ok());
            let long = milliseconds(long.unwrap_or(0.0));
            since[at & 7] = (differs & bit != 0).then(|| since[at & 7].unwrap_or(self.now));
            if since[at & 7].is_some_and(|since| self.now.wrapping_sub(since) < long) {
                now ^= bit;
            }
        }
        self.presses_since = since;
        let changed = core::mem::replace(&mut self.presses, now) ^ now;
        if changed == 0 {
            return;
        }
        let errands = self.buttons().filter(|(at, _)| changed >> at & 1 != 0);
        let errands: alloc::vec::Vec<Errand> = errands
            .filter_map(|(at, section)| {
                let key = match now >> at & 1 != 0 {
                    true => "press_gcode",
                    false => "release_gcode",
                };
                let gcode = section.get(key).filter(|gcode| !gcode.trim().is_empty())?;
                Some(Errand::Template(section.name.clone(), gcode.into()))
            })
            .collect();
        for errand in errands {
            self.wait_for(errand);
        }
    }

    /// `SET_STEPPER_CARRIAGES`, as the machine itself understands it.
    pub(crate) fn regears(&self, line: &str) -> Result<String, Error> {
        let (name, text) = (
            told(line, "STEPPER")?,
            told(line, "CARRIAGES")?.to_lowercase(),
        );
        let is = |section: &&Section| {
            section.name == name
                || section.name.strip_prefix("stepper ").map(str::trim) == Some(&*name)
        };
        let mut all = self
            .sections
            .iter()
            .filter(|one| one.name.starts_with("stepper "));
        let Some(section) = all.find(is) else {
            return fail(format!("Invalid STEPPER '{name}' specified"));
        };
        let settings = self
            .sections
            .iter()
            .filter(|one| one.name.contains("carriage "));
        let settings: String = settings
            .map(|one| {
                let own = ["axis", "primary_carriage"];
                let own = own.map(|key| {
                    let value = one.get(key);
                    value.map_or(String::new(), |value| format!("{key}: {value}\n"))
                });
                format!("[{}]\n{}", one.name, own.concat())
            })
            .collect();
        let by = hs_cnc::shares_of(&Config::new(&settings), &text);
        let Some(by) = by.filter(|by| by.iter().any(|by| *by != 0.0)) else {
            return fail(format!(
                "A valid string that references at least one carriage must be provided for '{name}'"
            ));
        };
        let names = |text: &str| {
            let all = text.split(['+', '-']).filter(|one| !one.trim().is_empty());
            let all = all.map(|one| one.rsplit('*').next().unwrap_or("").trim().to_string());
            all.collect::<alloc::vec::Vec<_>>()
        };
        if names(&text) != names(section.get("carriages").unwrap_or("")) {
            return fail(
                "SET_STEPPER_CARRIAGES cannot add or remove carriages that the stepper controls",
            );
        }
        let by = by.map(|by| format!("{by}")).join(",");
        let unchecked = told(line, "DISABLE_CHECKS").unwrap_or("0".into());
        Ok(format!(
            "SET_STEPPER_CARRIAGES STEPPER=\"{}\" BY={by} DISABLE_CHECKS={unchecked}",
            section.name
        ))
    }

    /// Says which switches are pressed, or whether the probe feels something.
    pub(crate) fn query(&mut self, what: &str, stands: &Stands) {
        let is = |pressed: bool| if pressed { "TRIGGERED" } else { "open" };
        if what == "QUERY_PROBE" {
            self.touched = stands.felt;
            return self.says.say(&format!("probe: {}", is(stands.felt)));
        }
        let pin = |section: &str| {
            let mut sections = self.sections.iter();
            sections.find(|s| s.name == section)?.get("endstop_pin")
        };
        let mut all = alloc::vec::Vec::new();
        // What comes after the kind, or `stepper_`, is what Klipper calls it.
        let short = |section: &str| {
            let bare = match section.split_once(' ') {
                Some(("carriage" | "extra_carriage" | "dual_carriage" | "stepper", name)) => name,
                _ => section.strip_prefix("stepper_").unwrap_or(section),
            };
            String::from(bare.trim())
        };
        for (at, section) in self.ends.iter().enumerate() {
            if pin(section).is_some() {
                all.push((short(section), stands.pressed[at]));
            }
        }
        for (at, [motor, ends]) in self.motors.iter().enumerate() {
            // Those that share a switch have one between them.
            let first = pin(motor.trim_end_matches(|c: char| c.is_ascii_digit()));
            let own = ends != motor || *motor == "dual_carriage";
            if pin(ends).is_some_and(|pin| Some(pin) != first || own) {
                all.push((short(ends), stands.pressed_too >> at & 1 != 0));
            }
        }
        let text = all
            .iter()
            .map(|(name, pressed)| format!("{name}:{}", is(*pressed)));
        let text = text.collect::<alloc::vec::Vec<_>>().join(" ");
        self.asked = all;
        self.says.say(&text);
    }

    /// What has been said to people.
    pub fn says(&self) -> &Says {
        &self.says
    }

    /// Has people know something, as a macro would.
    pub fn say(&mut self, text: &str) {
        self.says.say(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_macro_asks_somebody() {
        let mut says = Says::default();
        says.say("// action:prompt_begin The docks");
        says.say("action:prompt_text Push the head into dock 1");
        says.say("action:prompt_button_group_start");
        says.say("action:prompt_button It is in it|INDX_DOCK_HERE|primary");
        says.say("action:prompt_button INDX_DOCK_QUIT");
        says.say("action:prompt_button_group_end");
        assert!(!says.asks.as_ref().unwrap().is_shown);
        says.say("action:prompt_show");
        let asks = says.asks.clone().unwrap();
        assert_eq!((&*asks.title, asks.is_shown), ("The docks", true));
        assert_eq!(asks.texts, ["Push the head into dock 1"]);
        let does: Vec<_> = asks.buttons.iter().map(|b| (&*b.label, &*b.does)).collect();
        assert_eq!(
            does,
            [
                ("It is in it", "INDX_DOCK_HERE"),
                ("INDX_DOCK_QUIT", "INDX_DOCK_QUIT")
            ]
        );
        // None of that is a message.
        assert_eq!(says.count, 0);
        says.say("action:prompt_end");
        assert_eq!(says.asks, None);
    }
}
