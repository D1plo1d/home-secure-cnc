// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a macro sees of the printer: `printer.toolhead` and the like, with Klipper's names.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use hs_cnc::{BED, Ended, NOZZLE, Stands, Told, Words};

use crate::Macros;
use crate::config::typed;
use crate::eval::Sees;
use crate::value::{Error, Value};

pub(crate) struct Printer<'a> {
    pub(crate) macros: &'a Macros,
    pub(crate) stands: &'a Stands,
    /// What it says to people.
    pub(crate) said: RefCell<Vec<String>>,
}

/// Those that are always there.
const ALWAYS: [&str; 19] = [
    "manual_probe",
    "phase_stepping",
    "query_endstops",
    "configfile",
    "extruder",
    "fan",
    "gcode",
    "gcode_move",
    "heaters",
    "idle_timeout",
    "pause_resume",
    "print_stats",
    "system_stats",
    "toolhead",
    "virtual_sdcard",
    "home_secure",
    "webhooks",
    "heater_bed",
    "firmware_retraction",
];

/// What a print head is called.
fn head(which: usize) -> String {
    match which {
        0 => "extruder".into(),
        _ => format!("extruder{which}"),
    }
}

fn float(value: impl Into<f64>) -> Value {
    Value::Float(value.into())
}

/// A number in single precision that was one with a few digits is that again.
fn short(value: f32) -> Value {
    Value::Float(value.to_string().parse().unwrap_or(value.into()))
}

fn place(at: [f64; 4]) -> Value {
    Value::Place(Rc::new(at.map(float).into()))
}

/// The same, with those of motors that are axes besides.
fn whole_place(at: [f64; 4], now: &Stands) -> Value {
    let more = now.axes.iter().flatten().map(|(_, _, at)| *at);
    Value::Place(Rc::new(at.into_iter().chain(more).map(float).collect()))
}

impl Printer<'_> {
    fn heater(&self, which: usize) -> Option<Vec<(Value, Value)>> {
        let [now, target, power] = self.stands.heat[which]?;
        let now = libm::round(f64::from(now) * 100.0) / 100.0;
        Some(vec![
            (Value::text("temperature"), float(now)),
            (Value::text("target"), short(target)),
            (Value::text("power"), short(power)),
        ])
    }

    /// What there is to say of a print head besides its heater, if that is so hot.
    fn pushes(&self, which: usize, is: f32) -> [(Value, Value); 4] {
        let now = self.stands;
        // That of the one in use is what the moves go by.
        let [advance, smooth] = match which == usize::from(now.extruder) {
            true => [now.pace.advance, now.smooth],
            false => now.press.get(which).copied().unwrap_or_default(),
        };
        [
            (Value::text("can_extrude"), Value::Bool(is >= now.coldest)),
            (Value::text("pressure_advance"), short(advance)),
            (Value::text("smooth_time"), short(smooth)),
            (Value::text("motion_queue"), Value::text(head(which))),
        ]
    }

    fn settings(&self, typed_too: bool) -> Value {
        let section = |section: &crate::config::Section| {
            let all = section.all.iter().map(|(key, value)| {
                let value = match typed_too {
                    true => typed(key, value),
                    false => Value::text(&**value),
                };
                (Value::text(&**key), value)
            });
            (Value::text(&*section.name), Value::dict(all.collect()))
        };
        Value::dict(self.macros.sections.iter().map(section).collect())
    }

    fn known(&self, name: &str) -> Option<Value> {
        let now = self.stands;
        let made = f64::from(now.byte) / f64::from(now.len.max(1));
        Some(match name {
            "phase_stepping" => Value::named([
                ("can", Value::Bool(now.phased.is_some())),
                ("enabled", Value::Bool(now.phased == Some(true))),
            ]),
            "manual_probe" => self.macros.probes_by_hand(),
            "toolhead" => {
                let homed = "xyz".chars().zip(now.homed).filter(|(_, homed)| *homed);
                let reach = |end: usize| {
                    let [x, y, z] = now.reach[end];
                    let whole = [x, y, z].map(f64::from);
                    place([whole[0], whole[1], whole[2], 0.0])
                };
                Value::named([
                    (
                        "homed_axes",
                        Value::text(homed.map(|(axis, _)| axis).collect::<String>()),
                    ),
                    ("axis_minimum", reach(0)),
                    ("axis_maximum", reach(1)),
                    ("print_time", float(now.seconds)),
                    ("stalls", Value::Int(0)),
                    ("estimated_print_time", float(now.seconds)),
                    ("extruder", Value::text(head(now.extruder.into()))),
                    ("position", whole_place(now.at, now)),
                    ("extra_axes", {
                        let named = |mark| {
                            let mut all = self.macros.sections.iter().map(|one| &*one.name);
                            all.find(|name| Words::mark(name.as_bytes()) == mark)
                        };
                        let more = now.axes.iter().flatten();
                        let more = more.map(|(_, mark, _)| named(*mark).unwrap_or("").to_string());
                        let all = core::iter::once(head(now.extruder.into())).chain(more);
                        let all = all.zip(3..);
                        Value::dict(
                            all.map(|(name, at)| (Value::text(name), Value::Int(at)))
                                .collect(),
                        )
                    }),
                    ("max_velocity", short(now.pace.speed)),
                    ("max_accel", short(now.pace.accel)),
                    ("minimum_cruise_ratio", short(now.pace.cruise_ratio)),
                    ("square_corner_velocity", short(now.pace.corner_speed)),
                ])
            }
            "gcode_move" => Value::named([
                ("speed_factor", short(now.speed)),
                ("speed", short(now.feed * 60.0)),
                ("extrude_factor", Value::Float(now.flow)),
                ("absolute_coordinates", Value::Bool(!now.relative[0])),
                ("absolute_extrude", Value::Bool(!now.relative[1])),
                (
                    "homing_origin",
                    Value::Place(Rc::new(now.offset.map(short).into())),
                ),
                ("position", whole_place(now.at, now)),
                ("gcode_position", whole_place(now.said, now)),
                ("axis_map", {
                    let more = now.axes.iter().flatten().map(|(letter, _, _)| *letter);
                    let all = b"XYZE".iter().copied().chain(more).zip(0..);
                    let named = |(letter, at)| (Value::text(char::from(letter)), Value::Int(at));
                    Value::dict(all.map(named).collect())
                }),
            ]),
            "extruder" => {
                let mut all = self.heater(NOZZLE)?;
                all.extend(self.pushes(0, now.heat[NOZZLE]?[0]));
                Value::dict(all)
            }
            "heater_bed" => Value::dict(self.heater(BED)?),
            "heaters" => {
                let names = ["extruder", "heater_bed"].into_iter().zip(now.heat);
                let names = names.filter(|(_, heat)| heat.is_some());
                let mut heaters: Vec<Value> = names.map(|(name, _)| Value::text(name)).collect();
                let mut sensors = heaters.clone();
                for section in &self.macros.sections {
                    let name = &*section.name;
                    let kind = hs_cnc::is_extra(name).map(|(kind, _)| kind);
                    if let Some("heater_generic" | "extruder") = kind {
                        heaters.push(Value::text(name));
                    }
                    if let Some(
                        "heater_generic" | "extruder" | "temperature_sensor" | "temperature_fan"
                        | "temperature_probe",
                    ) = kind
                    {
                        sensors.push(Value::text(name));
                    }
                }
                Value::named([
                    ("available_heaters", Value::list(heaters)),
                    ("available_sensors", Value::list(sensors)),
                    ("available_monitors", Value::list(Vec::new())),
                ])
            }
            "fan" => Value::named([("speed", short(now.fan)), ("rpm", self.rpm(0))]),
            "configfile" => Value::named([
                ("config", self.settings(false)),
                ("settings", self.settings(true)),
                ("warnings", Value::list(Vec::new())),
                ("save_config_pending", Value::Bool(self.macros.has_found())),
                ("save_config_pending_items", Value::dict(Vec::new())),
            ]),
            "gcode" => {
                let own = self.macros.all.iter().map(|one| &*one.command);
                let all = own.chain(COMMANDS);
                let all = all.map(|name| (Value::text(name), Value::dict(Vec::new())));
                Value::named([("commands", Value::dict(all.collect()))])
            }
            "idle_timeout" => Value::named([
                (
                    "state",
                    Value::text(match (now.makes, now.tired) {
                        (true, _) => "Printing",
                        (_, true) => "Idle",
                        _ => "Ready",
                    }),
                ),
                ("printing_time", float(now.seconds)),
                ("idle_timeout", Value::Float(600.0)),
            ]),
            "pause_resume" => Value::named([("is_paused", Value::Bool(now.paused))]),
            "print_stats" => Value::named([
                ("filename", Value::text("")),
                ("total_duration", float(now.seconds)),
                ("print_duration", float(now.seconds)),
                ("filament_used", short(now.used)),
                (
                    "state",
                    Value::text(match now.ended {
                        _ if now.paused => "paused",
                        _ if now.makes => "printing",
                        None => "standby",
                        Some(Ended::Done) => "complete",
                        Some(Ended::Cancelled) => "cancelled",
                        Some(Ended::Failed(..)) => "error",
                    }),
                ),
                ("message", Value::text("")),
                ("info", {
                    let [total, current] = self
                        .macros
                        .layers(now.job)
                        .map(|layer| layer.map_or(Value::None, |layer| Value::Int(layer.into())));
                    Value::named([("total_layer", total), ("current_layer", current)])
                }),
            ]),
            "virtual_sdcard" => Value::named([
                ("file_path", Value::None),
                ("progress", Value::Float(made)),
                ("is_active", Value::Bool(now.makes && !now.paused)),
                ("file_position", Value::Int(now.byte.into())),
                ("file_size", Value::Int(now.len.into())),
            ]),
            "query_endstops" => {
                let all = self.macros.asked.iter();
                let all = all.map(|(name, is)| (Value::text(&**name), Value::Int((*is).into())));
                Value::named([("last_query", Value::dict(all.collect()))])
            }
            // Whether the job is only read again, after the power went or the head was held up.
            "home_secure" => Value::named([
                ("reads_again", Value::Bool(now.reads)),
                ("stopped", now.stopped.map_or(Value::None, Value::Bool)),
                ("pulled", now.pulled.map_or(Value::None, short)),
                ("hot", short(now.hot)),
                ("materials", self.loaded(|(kind, _)| Value::text(&**kind))),
                ("heats", self.loaded(|(_, heat)| short(*heat))),
            ]),
            // What an MMU3 has said last. Its letters are its own.
            "stock_mmu" => {
                let mut all = self.macros.sections.iter();
                all.find(|section| section.name == "stock_mmu")?;
                let mmu = now.mmu;
                let letter = |it: u8| Value::text(char::from(it).to_string().trim_matches('\0'));
                Value::named([
                    ("is_there", Value::Bool(mmu.is_there)),
                    ("state", letter(mmu.is)),
                    ("code", Value::Int(mmu.code.into())),
                    ("command", letter(mmu.does[0])),
                    ("slot", Value::Int(mmu.does[1].into())),
                    ("finda", Value::Bool(mmu.finda)),
                    (
                        "version",
                        Value::text(format!(
                            "{}.{}.{}",
                            mmu.version[0], mmu.version[1], mmu.version[2]
                        )),
                    ),
                ])
            }
            "webhooks" => Value::named([
                ("state", Value::text("ready")),
                ("state_message", Value::text("Printer is ready")),
            ]),
            "system_stats" => Value::named([
                ("sysload", Value::Float(0.0)),
                ("cputime", Value::Float(0.0)),
                ("memavail", Value::Int(0)),
            ]),
            "firmware_retraction" => {
                let all = now.retraction?;
                Value::named([
                    ("retract_length", short(all.length)),
                    ("retract_speed", short(all.speed)),
                    ("unretract_extra_length", short(all.extra)),
                    ("unretract_speed", short(all.back_speed)),
                ])
            }
            _ => return None,
        })
    }

    /// A chip that says how the air is, as Klipper calls it: `bme280 chamber` for the one of the
    /// `[temperature_sensor chamber]`.
    fn air(&self, name: &str) -> Option<Value> {
        let (kind, of) = name.split_once(' ')?;
        let kinds: &[&str] = match kind {
            "bme280" => &["BME280"],
            "htu21d" => &["HTU21D", "SI7013", "SI7020", "SI7021", "SHT21"],
            "sht3x" => &["SHT3X"],
            "lm75" => &["LM75"],
            "aht10" => &["AHT10", "AHT1X", "AHT2X", "AHT3X"],
            "sgp40" => &["SGP40"],
            _ => return None,
        };
        let mut things = self.macros.sections.iter();
        let section = things.find(|section| {
            let is = section.get("sensor_type");
            section.name.split_ascii_whitespace().last() == Some(of)
                && is.is_some_and(|is| kinds.contains(&is.trim()))
        })?;
        let mut all = self.macros.sections.iter();
        let mut all = all
            .by_ref()
            .filter(|one| hs_cnc::is_extra(&one.name).is_some());
        let at = all.position(|one| one.name == section.name)?;
        let [now, ..] = *self.stands.extras.get(at)?;
        let mut airs = self.stands.airs.iter();
        let air = airs.find(|(which, air)| usize::from(*which) == at && air.is_known());
        let [damp, press, gas, quality] = air.map_or([None; 4], |(_, air)| air.all());
        let known = |is: Option<f32>, digits: f64| {
            let is = f64::from(is.unwrap_or(0.0));
            float(libm::round(is * digits) / digits)
        };
        let mut out = vec![("temperature", known(Some(now), 100.0))];
        match kind {
            "lm75" => {}
            "sgp40" => out.extend([
                ("humidity", known(damp, 10.0)),
                ("volatile_organic_compounds", known(quality, 1.0)),
                ("raw_signal", known(gas, 1.0)),
            ]),
            _ => {
                if kind == "bme280" {
                    out.push(("pressure", known(press, 1e4)));
                }
                if kind != "bme280" || damp.is_some() {
                    out.push(("humidity", known(damp, 1e4)));
                }
                out.extend(gas.map(|gas| ("gas", known(Some(gas), 1e2))));
            }
        }
        let out = out
            .into_iter()
            .map(|(name, value)| (Value::text(name), value));
        Some(Value::dict(out.collect()))
    }

    /// Something of each filament that is loaded.
    fn loaded(&self, what: impl Fn(&(alloc::string::String, f32)) -> Value) -> Value {
        Value::list(self.macros.materials.iter().map(what).collect())
    }

    /// How fast this one of `hs_cnc::FANS` turns, if it says so.
    fn rpm(&self, fan: usize) -> Value {
        match self.stands.turns.get(fan) {
            None | Some(&hs_cnc::UNKNOWN) => Value::None,
            Some(turns) => Value::Float((turns - hs_cnc::STILL).into()),
        }
    }

    /// A fan, a pin and the like: `hs_cnc::Extras`.
    fn thing(&self, name: &str) -> Option<Value> {
        let sections = self.macros.sections.iter().map(|section| &*section.name);
        let things = sections.filter(|name| hs_cnc::is_extra(name).is_some());
        let at = things.into_iter().position(|thing| thing == name)?;
        let [now, to, power] = *self.stands.extras.get(at)?;
        let (kind, _) = hs_cnc::is_extra(name)?;
        let is_nozzles = self.macros.nozzle_fan.as_deref() == Some(name);
        let rpm = self.rpm(if is_nozzles { 1 } else { at + 2 });
        let warm = || float(libm::round(f64::from(now) * 100.0) / 100.0);
        Some(match kind {
            "extruder" => {
                let which = name.strip_prefix("extruder").and_then(|n| n.parse().ok());
                let mut all = vec![
                    (Value::text("temperature"), warm()),
                    (Value::text("target"), short(to)),
                    (Value::text("power"), short(power)),
                ];
                all.extend(self.pushes(which?, now));
                Value::dict(all)
            }
            "heater_generic" => Value::named([
                ("temperature", warm()),
                ("target", short(to)),
                ("power", short(power)),
            ]),
            "temperature_probe" => Value::named([
                ("temperature", warm()),
                ("measured_min_temp", warm()),
                ("measured_max_temp", warm()),
                ("in_calibration", Value::Bool(self.macros.drifts())),
                ("estimated_expansion", Value::Float(0.0)),
                ("compensation_enabled", Value::Bool(true)),
            ]),
            "temperature_sensor" => Value::named([
                ("temperature", warm()),
                ("measured_min_temp", warm()),
                ("measured_max_temp", warm()),
            ]),
            "temperature_fan" => Value::named([
                ("speed", short(power)),
                ("rpm", rpm),
                ("temperature", warm()),
                ("target", short(to)),
            ]),
            "output_pin" | "pwm_tool" | "pwm_cycle_time" | "servo" => {
                Value::named([("value", short(now))])
            }
            "led" => {
                let all = now as u32;
                let [_, red, green, blue] = all.to_be_bytes().map(|v| f64::from(v) / 255.0);
                let colour = [red, green, blue].map(Value::Float).into_iter();
                let colour: Vec<Value> = colour.chain([short(to)]).collect();
                Value::named([("color_data", Value::list(vec![Value::list(colour)]))])
            }
            "neopixel" | "dotstar" | "pca9533" | "pca9632" => return None,
            _ => Value::named([("speed", short(now)), ("rpm", rpm)]),
        })
    }

    /// What is there if `printer.cfg` has a section of that name.
    fn section(&self, name: &str) -> Option<Value> {
        // The app has a name of its own for the first sensor for filament.
        let watches = |name: &str| self.macros.sensor_of(name).is_some();
        let has = |name: &str| {
            let mut sections = self.macros.sections.iter();
            sections.any(|s| s.name == name) || watches(name)
        };
        if let Some(of) = name.strip_prefix("gcode_macro ") {
            let one = self.macros.all.iter().find(|one| one.name == of)?;
            return Some(Value::dict(one.names()));
        }
        // Every probe is that as well.
        let named = name == "probe" && self.macros.probe().is_some()
            || name == "dual_carriage" && !self.macros.carriages.is_empty();
        if !has(name) && !named {
            return self.air(name);
        }
        if name == "z_thermal_adjust" {
            let ([now, from, lifts], is_on) = self.stands.swells;
            return Some(Value::named([
                ("temperature", short(now)),
                ("measured_min_temp", short(now)),
                ("measured_max_temp", short(now)),
                ("current_z_adjust", short(lifts)),
                ("z_adjust_ref_temperature", short(from)),
                ("enabled", Value::Bool(is_on)),
            ]));
        }
        if name != hs_cnc::LOAD_CELL
            && let Some(all) = self.macros.scale_shown(name)
        {
            return Some(Value::dict(all));
        }
        if let Some(thing) = self.thing(name) {
            return Some(thing);
        }
        let name = match self.macros.coil() {
            Some((coil, _)) if coil == name => "probe",
            _ if name == hs_cnc::LOAD_CELL => "probe",
            _ => name,
        };
        Some(match name {
            "save_variables" => Value::named([("variables", self.macros.saved())]),
            "palette2" => self.macros.palette.as_ref()?.value(),
            _ if name.starts_with("angle ") => {
                let mut all = self.macros.known.angles.iter();
                let warm = all.find(|it| it.section == name)?.warm;
                Value::named([("temperature", warm.map_or(Value::None, short))])
            }
            "endstop_phase" => self.macros.phases.as_ref()?.value(self.stands),
            "bed_mesh" => self.macros.meshes.value(self.stands.follows),
            "bed_screws" => self.macros.screws_by_hand(),
            "stock_tool_offset_sensor" => self.macros.offset_shown(),
            "corexy_home_refine" => self.macros.precise_shown(),
            "probe" | "bltouch" => {
                let is = [
                    (
                        "name",
                        Value::text(match self.macros.coil() {
                            Some((section, _)) => section,
                            None => self.macros.probe().map_or("probe", |(name, _)| name),
                        }),
                    ),
                    ("last_query", Value::Bool(self.macros.touched)),
                    (
                        "last_probe_position",
                        match self.stands.told {
                            Told::Probe([x, y, z]) => {
                                place([f64::from(x), f64::from(y), f64::from(z), 0.0])
                            }
                            _ => place([0.0; 4]),
                        },
                    ),
                    (
                        "last_z_result",
                        match self.stands.told {
                            Told::Probe([.., z]) => {
                                let off = self.macros.probe().map_or(0.0, |(_, [.., off])| off);
                                short(z + off as f32)
                            }
                            _ => Value::Float(0.0),
                        },
                    ),
                ];
                let is = is
                    .map(|(name, value)| (Value::text(name), value))
                    .into_iter();
                // It may be a load cell too.
                let scale = self.macros.scale_shown(hs_cnc::LOAD_CELL);
                Value::dict(is.chain(scale.into_iter().flatten()).collect())
            }
            "z_tilt" | "quad_gantry_level" => {
                Value::named([("applied", Value::Bool(self.stands.straight))])
            }
            "dual_carriage" => {
                let modes = self.stands.rides.iter().flatten();
                let modes = modes.map(|mode| Value::text(hs_cnc::RIDES[usize::from(*mode)]));
                let names = self
                    .macros
                    .carriages
                    .iter()
                    .map(|name| Value::text(&**name));
                let named: Vec<_> = names.zip(modes).collect();
                let mut all = Vec::new();
                // They have numbers only if there are two.
                if let [(_, first), (_, second)] = &named[..] {
                    all.push((Value::text("carriage_0"), first.clone()));
                    all.push((Value::text("carriage_1"), second.clone()));
                }
                all.insert(0, (Value::text("carriages"), Value::dict(named)));
                Value::dict(all)
            }
            _ if name.starts_with("gcode_button ") => {
                let is = self.macros.is_down(name.split_once(' ')?.1.trim())?;
                Value::named([("state", Value::text(crate::stands_for(is)))])
            }
            "screws_tilt_adjust" => {
                let failed = Value::Bool(false);
                Value::named([("error", failed), ("max_deviation", Value::None)])
            }
            "skew_correction" => Value::named([("current_profile_name", Value::text(""))]),
            "display_status" => {
                let done = f64::from(self.stands.byte) / f64::from(self.stands.len.max(1));
                let shows = match &*self.macros.says().shows {
                    "" => Value::None,
                    text => Value::text(text),
                };
                Value::named([("progress", Value::Float(done)), ("message", shows)])
            }
            "exclude_object" => Value::named([
                ("objects", self.macros.objects()),
                ("excluded_objects", self.macros.named(&self.stands.left_out)),
                ("current_object", {
                    let named = self.macros.named(&[self.stands.object]);
                    let named = named.items().unwrap_or_default();
                    named.first().cloned().unwrap_or(Value::None)
                }),
            ]),
            _ if watches(name) => {
                let which = self.macros.sensor_of(name)?;
                let has = |bits: u8| Value::Bool(bits >> which & 1 != 0);
                let mut all = Vec::from([
                    ("filament_detected", has(self.stands.feels)),
                    ("enabled", has(!self.stands.unwatched)),
                ]);
                if !name.contains(' ') {
                    all.extend(self.macros.thickness(self.stands.thick));
                }
                Value::dict(
                    all.into_iter()
                        .map(|(key, is)| (Value::text(key), is))
                        .collect(),
                )
            }
            _ => return None,
        })
    }
}

impl Sees for Printer<'_> {
    fn renders(&self, name: &str, told: Vec<(Rc<str>, Value)>) -> Result<String, Error> {
        self.shown(name, told)
    }

    fn say(&self, text: &str) {
        self.said.borrow_mut().push(text.into());
    }

    fn object(&self, name: &str) -> Option<Value> {
        self.known(name).or_else(|| self.section(name))
    }

    fn objects(&self) -> Vec<String> {
        let sections = self.macros.sections.iter().map(|section| &*section.name);
        let all = ALWAYS.into_iter().chain(sections);
        let mut names: Vec<String> = Vec::new();
        for name in all {
            if !names.iter().any(|n| n == name) && self.object(name).is_some() {
                names.push(name.into());
            }
        }
        names
    }
}

/// The commands that are there without any macro, for `printer.gcode.commands`.
const COMMANDS: [&str; 47] = [
    "BED_MESH_CALIBRATE",
    "BED_MESH_CLEAR",
    "BED_MESH_PROFILE",
    "CANCEL_PRINT",
    "G0",
    "G1",
    "G10",
    "G11",
    "G2",
    "G28",
    "G3",
    "G4",
    "G90",
    "G91",
    "G92",
    "M104",
    "M106",
    "M107",
    "M109",
    "M112",
    "M114",
    "M140",
    "M18",
    "M190",
    "M204",
    "M220",
    "M221",
    "M400",
    "M82",
    "M83",
    "M84",
    "PAUSE",
    "RESTORE_GCODE_STATE",
    "RESUME",
    "SAVE_GCODE_STATE",
    "SET_FAN_SPEED",
    "SET_GCODE_OFFSET",
    "SET_HEATER_TEMPERATURE",
    "SET_INPUT_SHAPER",
    "SET_LED",
    "SET_PIN",
    "SET_PRESSURE_ADVANCE",
    "SET_SERVO",
    "SET_TEMPERATURE_FAN_TARGET",
    "SET_VELOCITY_LIMIT",
    "TEMPERATURE_WAIT",
    "TURN_OFF_HEATERS",
];
