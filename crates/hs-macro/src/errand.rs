// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is run without a job calling it: a line that a person has typed, `[delayed_gcode]`, what
//! is to happen when the filament is gone or nobody is there. One at a time, whenever the machine
//! has time for it (`hs_cnc::Command::Errand`). And what macros say to people.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};

use hs_cnc::Stands;

use crate::config::Section;
use crate::value::Error;
use crate::{Macros, parse};

/// The most that wait.
const WAITING: usize = 8;
/// The most messages that are kept, and the longest, in bytes.
const SAID: usize = 8;
const LONGEST: usize = 240;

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
}

impl Says {
    pub(crate) fn say(&mut self, text: &str) {
        let text = short(text);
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

/// What happens to a machine that its settings may have something to say about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Nobody has used it for a while: `[idle_timeout]`.
    Idle,
    /// A print has run out of filament.
    RanOut,
    /// There is filament again, while it is not printing.
    Inserted,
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
        for key in ["gcode", "runout_gcode", "insert_gcode"] {
            let is_it = match key {
                "gcode" => section.name == "idle_timeout",
                _ => is_sensor(&section.name),
            };
            if let Some(gcode) = section.get(key).filter(|_| is_it) {
                parse::template(gcode)
                    .map_err(|why| Error(format!("[{}]: {key}: {}", section.name, why.0)))?;
            }
        }
    }
    Ok(out)
}

fn is_sensor(name: &str) -> bool {
    name.starts_with("filament_switch_sensor ") || name.starts_with("filament_motion_sensor ")
}

fn milliseconds(seconds: f32) -> u32 {
    (seconds * 1000.0).min(1e9) as u32
}

impl Macros {
    /// Has it run a line that a person has typed. `false` if too many wait already.
    pub fn tell(&mut self, line: &str) -> bool {
        self.wait_for(Errand::Lines(line.to_string()))
    }

    fn wait_for(&mut self, errand: Errand) -> bool {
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
                [bed, nozzle]
                    .into_iter()
                    .flatten()
                    .collect::<alloc::vec::Vec<_>>()
                    .join(" ")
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
            "STATUS" => "Printer is ready".into(),
            _ => "All that there is: docs/machine.md, G-code".into(),
        };
        self.says.say(&text);
    }

    /// Forgets what waits.
    pub fn forget_errands(&mut self) {
        self.waiting.clear();
    }

    /// To be told the time now and then, in milliseconds.
    pub fn tick(&mut self, now: u32) {
        self.now = now;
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

    /// Runs what the settings have for that, if anything.
    pub fn happens(&mut self, event: Event) {
        let key = match event {
            Event::Idle => "gcode",
            Event::RanOut => "runout_gcode",
            Event::Inserted => "insert_gcode",
        };
        let is_it = |name: &str| match event {
            Event::Idle => name == "idle_timeout",
            _ => is_sensor(name),
        };
        let mut found = self.sections.iter().filter(|section| is_it(&section.name));
        let found = found.find_map(|section| Some((section.name.as_str(), section.get(key)?)));
        if let Some((name, gcode)) = found {
            let errand = Errand::Template(name.into(), gcode.into());
            self.wait_for(errand);
        }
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
