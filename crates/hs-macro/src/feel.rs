// SPDX-License-Identifier: AGPL-3.0-or-later

//! What feels filament: which is which, what is run once there is none any more or some again, and
//! what measures how thick it is.

use alloc::format;
use alloc::string::String;

use hs_cnc::{FEELERS, Stands, Status, Thickness};

use crate::errand::Errand;
use crate::value::{Error, Value, fail};
use crate::{Macros, told};

/// The section of what measures how thick filament is, and says whether there is any.
const HALL: &str = "hall_filament_width_sensor";
/// The one that only measures it.
const LINE: &str = "tsl1401cl_filament_width_sensor";
/// How long nothing is run after something was, in seconds, if its section does not say: Klipper's.
const DELAY: f32 = 3.0;

/// What they have said.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Felt {
    /// Which of them felt filament last, as bits, and of which it is to be run that they do not once
    /// the print has come to its pause.
    was: u8,
    due: u8,
    /// Until when nothing more is run for each of them.
    until: [Option<u32>; FEELERS + 1],
    /// How often it was measured how thick filament is.
    count: u16,
}

impl Default for Felt {
    fn default() -> Self {
        Self {
            was: u8::MAX,
            due: 0,
            until: [None; FEELERS + 1],
            count: 0,
        }
    }
}

/// What a machine does while filament is felt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum While {
    /// It prints.
    Prints,
    /// It has just come to a pause because there is none, or because it is stuck.
    Pauses,
    /// It does nothing of its own.
    Rests,
    /// Somebody is seeing to it, and wants nothing else to be done.
    Busy,
}

/// Whether that is a section of something that feels filament.
pub(crate) fn is_sensor(name: &str) -> bool {
    name.starts_with("filament_switch_sensor ")
        || name.starts_with("filament_motion_sensor ")
        || name.starts_with("hx71x_filament_sensor ")
        || name == HALL
}

impl Macros {
    /// The sections of what feels filament, each with its number in [`Status::feels`]. What is in the
    /// print head goes with the first.
    fn sensors(&self) -> impl Iterator<Item = (usize, &crate::config::Section)> {
        let of = |kind: fn(&str) -> bool| {
            let all = self.sections.iter();
            all.filter(move |section| kind(&section.name))
        };
        let own = of(|name| {
            name.starts_with("filament_switch_sensor ")
                || name.starts_with("filament_motion_sensor ")
        });
        let head = of(|name| name.starts_with("hx71x_filament_sensor "));
        let all = own.chain(of(|name| name == HALL)).enumerate();
        all.take(FEELERS + 1)
            .chain(head.map(|section| (0, section)))
    }

    /// Which of them is called that. The app calls the first `filament`, whatever it was called before,
    /// and macros go on with that name.
    pub(crate) fn sensor(&self, called: &str) -> Option<usize> {
        let own = |name: &str| {
            let whole = name.split_once(' ').map(|(_, own)| own.trim());
            name.split_whitespace().last() == Some(called) || whole == Some(called)
        };
        let first = |name: &str| name.split_once(' ').is_some_and(|(_, is)| is == "filament");
        let mut all = self.sensors();
        all.find(|(_, section)| own(&section.name))
            .or_else(|| self.sensors().find(|(_, section)| first(&section.name)))
            .map(|(i, _)| i)
    }

    /// The same of its section, for `printer['filament_switch_sensor x']`.
    pub(crate) fn sensor_of(&self, section: &str) -> Option<usize> {
        is_sensor(section).then_some(())?;
        let mut all = self.sensors();
        if let Some((i, _)) = all.find(|(_, it)| it.name == section) {
            return Some(i);
        }
        self.sensor("filament")
    }

    /// Has it run what the settings have for when there is no filament any more, or some again.
    pub fn feels(&mut self, status: &Status, now: While) {
        self.logs(&status.thick);
        let felt = self.felt;
        let changed = felt.was ^ status.feels;
        self.felt.was = status.feels;
        if changed == 0 && now != While::Pauses {
            if now == While::Rests {
                self.felt.due = 0;
            }
            return;
        }
        let mut runs = alloc::vec::Vec::new();
        for (i, section) in self.sensors() {
            let bit = 1u8 << i;
            let quiet = felt.until[i].is_some_and(|until| {
                let over = self.now.wrapping_sub(until) < u32::MAX / 2;
                !over
            });
            let is = status.feels & bit != 0;
            let watched = status.unwatched & bit == 0;
            let pauses = section.get("pause_on_runout").is_none_or(|is| {
                let is = is.trim().to_lowercase();
                !["0", "no", "false", "off"].contains(&&*is)
            });
            let key = match (is, now) {
                _ if changed & bit == 0 || quiet || !watched => continue,
                (true, While::Rests | While::Pauses) => "insert_gcode",
                (false, While::Prints) if !pauses => "runout_gcode",
                (false, While::Prints | While::Pauses) => {
                    runs.push((i, None));
                    continue;
                }
                _ => continue,
            };
            if let Some(gcode) = section.get(key) {
                runs.push((i, Some((section, gcode))));
            }
        }
        let mut errands = alloc::vec::Vec::new();
        let mut due = felt.due;
        for (i, what) in runs {
            match what {
                None => due |= 1 << i,
                Some((section, gcode)) => errands.push((i, section, gcode)),
            }
        }
        match now {
            // One that says it later than the print was paused is the one that it was paused for.
            While::Pauses => {
                let due = if due == 0 { 1 } else { due };
                let all = self.sensors().filter(|(i, _)| due >> i & 1 != 0);
                let all = all.filter_map(|(i, it)| Some((i, it, it.get("runout_gcode")?)));
                errands.extend(all);
            }
            While::Rests => due = 0,
            While::Prints | While::Busy => {}
        }
        let errands: alloc::vec::Vec<_> = errands
            .into_iter()
            .map(|(i, section, gcode)| {
                let delay = section.get("event_delay").and_then(|is| is.parse().ok());
                let errand = Errand::Template(section.name.clone(), gcode.into());
                (i, delay.unwrap_or(DELAY), errand)
            })
            .collect();
        self.felt.due = if now == While::Pauses { 0 } else { due };
        for (i, delay, errand) in errands {
            let until = self.now.wrapping_add(crate::errand::milliseconds(delay));
            self.felt.until[i] = Some(until);
            self.wait_for(errand);
        }
    }

    /// Says how thick filament is each time that this is measured, if somebody wants that.
    fn logs(&mut self, thick: &Thickness) {
        let before = core::mem::replace(&mut self.felt.count, thick.count);
        if thick.tells && before != thick.count {
            self.says.say(&format!("Filament width:{:.3}", thick.is));
        }
    }

    /// `QUERY_FILAMENT_WIDTH` and what goes with it. The line that the machine is to have, if there is
    /// one.
    pub(crate) fn see_to_thickness(
        &mut self,
        name: &str,
        line: &str,
        stands: &Stands,
    ) -> Result<Option<String>, Error> {
        let has = |kind: &str| self.sections.iter().any(|section| section.name == kind);
        let is_hall = has(HALL);
        if !is_hall && !has(LINE) || !is_hall && (name.contains("_LOG") || name.contains("_RAW_")) {
            return fail(format!("Unknown command:\"{name}\""));
        }
        let thick = stands.thick;
        let on = |is: bool| if is { "ON" } else { "OFF" };
        let text = match (name, is_hall) {
            ("QUERY_FILAMENT_WIDTH", true) => {
                let there = self.sensors().find(|(_, section)| section.name == HALL);
                let there = there.is_some_and(|(i, _)| stands.feels >> i & 1 != 0);
                let is = match thick.is_on {
                    true => format!("{:.3} mm", thick.is),
                    false => "sensor disabled".into(),
                };
                let state = match (thick.is_on, there) {
                    (false, _) => "sensor disabled",
                    (_, true) => "present",
                    _ => "not present",
                };
                format!(
                    "Filament diameter: {is}\nFilament state: {state}\nWidth sensor: {}\n\
                     Flow compensation: {}",
                    on(thick.is_on),
                    on(thick.pushes)
                )
            }
            ("QUERY_FILAMENT_WIDTH", false) if thick.is > 0.0 => {
                format!(
                    "Filament dia (measured mm): {}",
                    Value::Float(short(thick.is)).shown()
                )
            }
            ("QUERY_FILAMENT_WIDTH", false) => "Filament NOT present".into(),
            ("QUERY_RAW_FILAMENT_WIDTH", _) => {
                let [a, b] = thick.raw;
                format!("ADC1={a} ADC2={b} RAW={}", u32::from(a) + u32::from(b))
            }
            ("RESET_FILAMENT_WIDTH_SENSOR", _) => "Filament width measurements cleared!".into(),
            ("ENABLE_FILAMENT_WIDTH_SENSOR", true) => {
                let pushes = match told(line, "FLOW_COMPENSATION") {
                    Err(_) => thick.pushes,
                    Ok(is) => is.trim() != "0",
                };
                let pushes = on(pushes);
                format!("Filament width sensor: ON\nFlow compensation: {pushes}")
            }
            ("DISABLE_FILAMENT_WIDTH_SENSOR", true) => "Filament width sensor: OFF".into(),
            ("ENABLE_FILAMENT_WIDTH_SENSOR", false) if thick.is_on => {
                "Filament width sensor is already On".into()
            }
            ("ENABLE_FILAMENT_WIDTH_SENSOR", false) => "Filament width sensor Turned On".into(),
            ("DISABLE_FILAMENT_WIDTH_SENSOR", false) if !thick.is_on => {
                "Filament width sensor is already Off".into()
            }
            ("DISABLE_FILAMENT_WIDTH_SENSOR", false) => "Filament width sensor Turned Off".into(),
            _ => format!("Filament width logging: {}", on(name.starts_with("ENABLE"))),
        };
        self.says.say(&text);
        Ok((!name.starts_with("QUERY")).then(|| line.into()))
    }

    /// `printer.hall_filament_width_sensor` besides what every sensor says.
    pub(crate) fn thickness(&self, thick: Thickness) -> [(&'static str, Value); 4] {
        let raw = thick.raw.map(i64::from);
        [
            ("Diameter", Value::Float(short(thick.is))),
            ("Raw", Value::Int(raw[0] + raw[1])),
            ("is_active", Value::Bool(thick.is_on)),
            ("flow_compensation_enabled", Value::Bool(thick.pushes)),
        ]
    }
}

/// What has been rounded to thousandths.
fn short(is: f32) -> f64 {
    libm::rint(f64::from(is) * 1000.0) / 1000.0
}
