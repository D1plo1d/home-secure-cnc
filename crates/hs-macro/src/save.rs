// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `SAVE_CONFIG` writes into a machine's settings: what probing, tuning and the like have
//! found out.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{BED, Evens, NOZZLE, Passed, Rang, Rings, Shaking, Stands, Told};

use crate::{Error, Macros, fail, told};

/// A section, a setting of it, and what that is now.
pub type Finding = (String, String, String);

impl Macros {
    pub(crate) fn finds(&mut self, section: &str, key: &str, value: String) {
        self.found
            .retain(|(s, k, _)| (&**s, &**k) != (section, key));
        self.found.push((section.into(), key.into(), value));
    }

    /// Whether something was found out that is not written down.
    pub(crate) fn has_found(&self) -> bool {
        !self.found.is_empty()
    }

    /// `Z_OFFSET_APPLY_PROBE` and `Z_OFFSET_APPLY_ENDSTOP`: what `SET_GCODE_OFFSET` has the head go
    /// up or down belongs to the machine.
    pub(crate) fn keep_offset(&mut self, probe: bool, stands: &Stands) {
        let offset = stands.offset[2];
        let sections: &[&str] = match probe {
            true => &["probe", "bltouch", "smart_effector", hs_cnc::LOAD_CELL],
            false => &[
                "stepper_z",
                "stepper_a",
                "stepper_b",
                "stepper_c",
                "stepper_left",
                "stepper_right",
                &self.ends[2],
            ],
        };
        let key = if probe {
            "z_offset"
        } else {
            "position_endstop"
        };
        if offset == 0.0 {
            return self.says.say("Nothing to do: Z Offset is 0");
        }
        let all: Vec<(String, f32)> = self
            .sections
            .iter()
            .filter(|section| sections.contains(&&*section.name))
            .filter_map(|s| Some((s.name.clone(), s.get(key)?.parse::<f32>().ok()?)))
            .collect();
        for (section, was) in all {
            let now = format!("{:.3}", was - offset);
            self.says.say(&format!(
                "[{section}] {key}: {now}. SAVE_CONFIG writes that down"
            ));
            self.finds(&section, key, now);
        }
    }

    /// Something was found out that is a number of millimetres.
    pub(crate) fn will_be(&mut self, section: &str, key: &str, now: f64) {
        let now = format!("{now:.3}");
        self.says.say(&format!(
            "{section}: {key}: {now}. SAVE_CONFIG writes that down"
        ));
        self.finds(section, key, now);
    }

    /// `SHAPER_CALIBRATE` has found out what suits an axis, `TEST_RESONANCES` where the head rings that way, or
    /// `PHASE_STEPPING_CALIBRATE` what evens a motor out.
    pub fn keep_found(&mut self, what: &Shaking, found: &Rang) {
        let along = what.along;
        let shaped = match found {
            Rang::Suits(shaped) => shaped,
            Rang::Rings(rings) => return self.says_rings(along, rings),
            Rang::Passed(Passed::Evens(evens, left)) => {
                return self.keep_evens(what.axis, evens, *left);
            }
            Rang::Passed(_) => return,
        };
        let [axis, kind, hertz] = match along {
            [1.0, ..] => ["X", "shaper_type_x", "shaper_freq_x"],
            [_, 1.0, _] => ["Y", "shaper_type_y", "shaper_freq_y"],
            _ => ["Z", "shaper_type_z", "shaper_freq_z"],
        };
        let now = format!("{:.1}", shaped.hertz);
        self.says.say(&format!(
            "{axis}: {} at {now} Hz leaves {:.1}% of the ringing, up to {:.0} mm/s². SAVE_CONFIG \
             writes that down",
            shaped.name,
            100.0 * shaped.left,
            // As Klipper says it.
            (shaped.accel / 100.0 + 0.5) as u32 * 100
        ));
        self.finds("input_shaper", kind, shaped.name.into());
        self.finds("input_shaper", hertz, now);
    }

    fn keep_evens(&mut self, motor: u8, evens: &Evens, left: [f32; 2]) {
        let (name, keys) = match motor {
            0 => ("X", ["x_1", "x_2", "x_3", "x_4"]),
            _ => ("Y", ["y_1", "y_2", "y_3", "y_4"]),
        };
        let [forwards, backwards] = left.map(|left| 100.0 * (1.0 - left));
        self.says.say(&format!(
            "The motor of {name} shakes {forwards:.0}% less forwards and {backwards:.0}% less backwards. SAVE_CONFIG writes \
             that down"
        ));
        for (wave, key) in keys.into_iter().enumerate() {
            let [[a, b], [c, d]] = [evens[0][wave], evens[1][wave]];
            if [a, c] != [0.0; 2] {
                let now = format!("{a:.1}, {b:.0}, {c:.1}, {d:.0}");
                self.finds("phase_stepping", key, now);
            }
        }
    }

    /// `PHASE_STEPPING`: whether it is used. In a job that is so for that job, and otherwise it belongs to the settings.
    pub(crate) fn use_phase(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        let uses = match told(line, "ENABLE")?.trim() {
            "0" => false,
            "1" => true,
            _ => return fail("ENABLE is 0 or 1"),
        };
        if stands.phased.is_none() {
            return fail("What drives the motors of X and Y cannot do that");
        }
        if !stands.makes {
            let now = if uses { "True" } else { "False" };
            self.finds("phase_stepping", "enabled", now.into());
            let is = if uses { "on" } else { "off" };
            self.says.say(&format!(
                "Phase stepping is {is}. SAVE_CONFIG writes that down"
            ));
        }
        self.then(format!("USE_PHASE_STEPPING ENABLE={}", u8::from(uses)));
        Ok(())
    }

    fn says_rings(&mut self, along: [f32; 3], rings: &Rings) {
        let axis = along.iter().position(|part| *part == 1.0);
        let axis = axis.map_or_else(
            || format!("{:.3},{:.3},{:.3}", along[0], along[1], along[2]),
            |axis| ["X", "Y", "Z"][axis].into(),
        );
        self.says
            .say(&format!("Shaken along {axis} it rings most at"));
        for [hertz, share] in rings.iter().filter(|[_, share]| *share > 0.0) {
            self.says
                .say(&format!("{hertz:.1} Hz ({:.0}%)", 100.0 * share));
        }
    }

    /// `FSENSOR_CALIBRATE STATE=NINS` without filament in the print head, `STATE=INS` with some, and `STATE=SAVE`.
    /// What it says then has to be as in github.com/hyiger/coreone-indx-klipper (GPLv3), and so in Prusa's.
    pub(crate) fn keep_hall(&mut self, line: &str, stands: &Stands) -> Result<(), Error> {
        let mut names = self.sections.iter().map(|section| &section.name);
        let name = names.find(|name| name.starts_with("hx71x_filament_sensor "));
        let Some(name) = name.cloned() else {
            return fail("There is no such sensor");
        };
        let state = told(line, "STATE")?.to_ascii_uppercase();
        let key = match &*state {
            "NINS" => "fs_ref_nins",
            "INS" => "fs_ref_ins",
            "SAVE" => {
                self.saves = true;
                return Ok(());
            }
            _ => return fail("STATE is NINS, INS or SAVE"),
        };
        let now = stands.hall.filter(|now| hs_cnc::HALL_SAYS.contains(now));
        let Some(now) = now else {
            return fail("What the sensor says makes no sense: is it wired?");
        };
        let others = self.found.iter().find(|(s, k, _)| *s == name && k != key);
        let other = others.and_then(|(_, _, other)| other.parse::<i32>().ok());
        if other.is_some_and(|other| other.abs_diff(now) < 100) {
            return fail("It says the same with and without filament");
        }
        self.says.say(&format!(
            "[{name}] {key}: {now}. SAVE_CONFIG writes that down"
        ));
        self.finds(&name, key, format!("{now}"));
        Ok(())
    }

    /// `CHOOSE_HOTEND NAME=name`: that one of `[hotends]` is on the printer from now on, as soon as nothing is made.
    pub fn choose_hotend(&mut self, name: &str) -> Result<(), Error> {
        let mut all = self.sections.iter();
        let all = all.find(|section| section.name == "hotends");
        let is = all.and_then(|all| all.get(name)?.rsplit_once(','));
        let Some((sensor, most)) = is.map(|(a, b)| (String::from(a.trim()), b.trim().into()))
        else {
            return fail(format!("There is no hotend {name} in [hotends]"));
        };
        self.finds("extruder", "sensor_type", sensor);
        self.finds("extruder", "max_temp", most);
        self.saves = true;
        Ok(())
    }

    /// `SKEW_PROFILE SAVE=name`.
    pub(crate) fn keep_skew(&mut self, name: &str, stands: &Stands) {
        let section = format!("skew_correction {name}");
        for (key, value) in ["xy_skew", "xz_skew", "yz_skew"]
            .into_iter()
            .zip(stands.skew)
        {
            self.finds(&section, key, format!("{value:.6}"));
        }
        self.says
            .say(&format!("Skew {name}: SAVE_CONFIG writes that down"));
    }

    /// `SAVE_CONFIG`: as soon as nothing is made.
    pub(crate) fn save(&mut self, stands: &Stands) {
        if let Told::Tilt([x, y, z]) = stands.told
            && self.has("bed_tilt")
        {
            self.finds("bed_tilt", "x_adjust", format!("{x:.6}"));
            self.finds("bed_tilt", "y_adjust", format!("{y:.6}"));
            self.finds("bed_tilt", "z_adjust", format!("{z:.6}"));
        }
        self.saves = true;
    }

    /// Goes by other settings from now on, with what it was told to keep and has said.
    pub fn renew(&mut self, new: Self) {
        let old = core::mem::replace(self, new);
        (self.kept, self.says, self.now) = (old.kept, old.says, old.now);
        (self.waiting, self.parts) = (old.waiting, old.parts);
        (self.pulled, self.materials) = (old.pulled, old.materials);
        if let (Some(new), Some(old)) = (&mut self.palette, old.palette) {
            new.go_on(old);
        }
        self.meshes.go_on(old.meshes);
        if let (Some(new), Some(old)) = (&mut self.phases, old.phases) {
            new.go_on(old);
        }
    }

    /// What is to be written down now, if `SAVE_CONFIG` has said so. `tuned`: what every heater
    /// has found out about itself.
    pub fn take_findings(&mut self, tuned: &[Option<[f32; 3]>]) -> Option<Vec<Finding>> {
        // It may be finding out more just now.
        if self.solves.is_some() || !core::mem::take(&mut self.saves) {
            return None;
        }
        let generic = self.sections.iter().map(|section| section.name.clone());
        let generic = generic.filter(|name| {
            matches!(
                hs_cnc::is_extra(name),
                Some(("heater_generic" | "extruder", _))
            )
        });
        let mut names: Vec<String> = Vec::from(["".into(), "".into()]);
        (names[NOZZLE], names[BED]) = ("extruder".into(), "heater_bed".into());
        names.extend(generic);
        for (name, tuned) in names.iter().zip(tuned) {
            if let Some(tuned) = tuned {
                for (key, value) in ["pid_kp", "pid_ki", "pid_kd"].into_iter().zip(tuned) {
                    self.finds(name, key, format!("{value:.3}"));
                }
                self.finds(name, "control", "pid".into());
            }
        }
        self.finds_meshes();
        let found = core::mem::take(&mut self.found);
        (!found.is_empty()).then_some(found)
    }
}

/// Settings with these in them, and all else as it is. A section of which nothing is said goes. Of what is there more than once
/// the last one counts, so that is where it is written.
pub fn edited(text: &str, findings: &[Finding]) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let head = |line: &str| -> Option<String> {
        let (name, _) = line.strip_prefix('[')?.split_once(']')?;
        Some(name.trim().into())
    };
    for (section, key, value) in findings {
        let is_it = |line: &String| {
            let name = line.split([':', '=']).next().unwrap_or("");
            !line.starts_with(char::is_whitespace) && name.trim().eq_ignore_ascii_case(key)
        };
        // Where the section begins that it is in, and where it is.
        let (mut begins, mut there, mut inside) = (None, None, false);
        let mut at = 0;
        while at < lines.len() {
            if let Some(name) = head(&lines[at]) {
                inside = name == *section;
                if inside && !key.is_empty() {
                    begins = Some(at);
                }
            } else if inside && !key.is_empty() && is_it(&lines[at]) {
                there = Some(at);
            }
            match inside && key.is_empty() {
                true => drop(lines.remove(at)),
                false => at += 1,
            }
        }
        if key.is_empty() {
            continue;
        }
        let line = format!("{key}: {value}");
        match (there, begins) {
            (Some(at), _) => {
                // With all of the lines that go on from it.
                let more = lines[at + 1..].iter();
                let more = more
                    .take_while(|line| line.starts_with([' ', '\t']))
                    .count();
                lines.splice(at..=at + more, [line]);
            }
            (None, Some(begins)) => lines.insert(begins + 1, line),
            (None, None) => lines.extend([format!("[{section}]"), line]),
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_down_what_was_found_out() {
        let text = "[extruder]\npid_kp: 20\nnozzle_diameter: 0.4\n[probe]\nZ_Offset = 1.2\n[gcode_macro A]\ngcode:\n  M117 z_offset: 5\n";
        let found = |s: &str, k: &str, v: &str| (s.into(), k.into(), v.into());
        let all = [
            found("extruder", "pid_kp", "21.5"),
            found("extruder", "pid_ki", "1"),
            found("probe", "z_offset", "1.25"),
            found("skew_correction mine", "xy_skew", "0.001"),
            found("gcode_macro A", "gcode", "\n  M118 b"),
        ];
        assert_eq!(
            edited(text, &all),
            "[extruder]\npid_ki: 1\npid_kp: 21.5\nnozzle_diameter: 0.4\n[probe]\nz_offset: 1.25\n[gcode_macro A]\ngcode: \n  M118 b\n[skew_correction mine]\nxy_skew: 0.001\n"
        );
    }
    #[test]
    fn of_what_is_there_twice_the_last_one_is_changed() {
        let text = "[extruder]\nmax_temp: 305\npid_kp: 20\n[fan]\n[extruder]\nmax_temp: 415\n";
        let found = |s: &str, k: &str, v: &str| (s.into(), k.into(), v.into());
        let all = [
            found("extruder", "max_temp", "300"),
            found("extruder", "pid_kp", "21"),
        ];
        let is = edited(text, &all);
        assert_eq!(
            is,
            "[extruder]\nmax_temp: 305\npid_kp: 21\n[fan]\n[extruder]\nmax_temp: 300\n"
        );
        assert_eq!(edited(&is, &[found("extruder", "", "")]), "[fan]\n");
    }
}
