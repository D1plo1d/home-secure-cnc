// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Bambu Lab's printers let others say with "LAN Only" and "Developer Mode" on, as
//! <https://github.com/Doridian/OpenBambuAPI> has written it down: MQTT for how it stands and
//! what to do, and FTP for the files.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_cnc::{Command, Feeds};
use hs_shop::{Holds, Reach, SpotPlace};
use serde_json::{Value, json};

use crate::ftp::Upload;
use crate::link::Link;
use crate::mqtt::{self, Packet};
use crate::pack::PLATE;
use crate::tls::{Random, Trust};
use crate::{Doing, Language, Told, Wires};

const PORT: u16 = 8883;
const SAYS: usize = 0;
/// How long to wait before connecting again, in milliseconds.
const AGAIN: u64 = 5000;
/// How long connecting may take.
const CONNECTS: u64 = 20_000;
/// How often something is said, so that the printer stays.
const PINGS: u64 = 20_000;
/// It has not said anything for so long. A printer that is on says something every few
/// seconds, or at least that it heard the ping.
const SILENT: u64 = 65_000;
/// How often it is asked for everything. The makers of the P1 ask not to do so often: its
/// computer is small.
const EVERYTHING: u64 = 5 * 60_000;
/// Its error when a person has pressed Stop on it.
const PRESSED_STOP: u64 = 0x0300_400c;
/// Its error while a person is to look whether what is on the holder comes out.
const WATCH: u64 = 0x07ff_8007;
/// What it calls the holder at its back.
const HOLDER: u8 = 254;
/// How many slots an AMS has.
const SLOTS: u8 = 4;
/// The first AMS HT. Those have one slot, which is called as they are.
const HT: u8 = 128;
/// How many of those there may be.
const HTS: u8 = 8;
/// How fast it is at each of its four speeds.
const SPEEDS: [f32; 4] = [0.5, 1.0, 1.24, 1.66];

pub(crate) struct Bambu {
    host: String,
    serial: String,
    code: String,
    feeds: Option<Feeds>,
    on_card: bool,
    /// One for what is said, and one for files: each server only knows its own sessions.
    trust: Option<[Trust; 2]>,
    client: String,
    link: Link,
    /// When this connection began, or when the next one is due.
    since: u64,
    trying: bool,
    welcome: bool,
    pinged: u64,
    heard: u64,
    asked: u64,
    said: u32,
    out: Vec<Value>,
    /// It wants to know whether filament comes out.
    watched: bool,
    upload: Option<Box<Upload>>,
    /// To be given up.
    gone: Option<Box<Upload>>,
}

impl Bambu {
    pub(crate) fn new(reach: &Reach, makers: &'static [u8], random: Random) -> Self {
        let trust = || Trust::new(&reach.serial, makers, random);
        let mut own = [0; 6];
        random(&mut own);
        Self {
            host: reach.host.clone(),
            serial: reach.serial.clone(),
            code: reach.code.clone(),
            feeds: None,
            on_card: reach.on_card,
            trust: trust().zip(trust()).map(|(a, b)| [a, b]),
            client: format!("printspool-{:02x}{:02x}{:02x}", own[0], own[1], own[2]),
            link: Link::new(SAYS),
            since: 0,
            trying: false,
            welcome: false,
            pinged: 0,
            heard: 0,
            asked: 0,
            said: 0,
            out: Vec::new(),
            watched: false,
            upload: None,
            gone: None,
        }
    }

    fn lost(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told, why: String) {
        self.link.hang_up(wires);
        (self.trying, self.welcome, self.since) = (false, false, now + AGAIN);
        self.out.clear();
        told.there = false;
        told.problem = why;
    }

    fn talk(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) -> Result<(), String> {
        let Some([trust, _]) = &self.trust else {
            return Err("No serial number looks like that.".into());
        };
        if !self.trying {
            if now < self.since {
                return Ok(());
            }
            self.link.open(wires, &self.host, PORT);
            (self.trying, self.since, self.heard) = (true, now, now);
        }
        self.link.pump(wires)?;
        if self.link.connected && !self.link.is_open() {
            self.link.seal(trust)?;
        }
        if self.link.is_open() && self.pinged == 0 {
            let hello = mqtt::connect(&self.client, "bblp", &self.code);
            self.link.say(&hello)?;
            self.pinged = now.max(1);
        }
        while let Some(heard) = self.link.heard() {
            let odd = |_| "Something answers there, and it is no printer.".to_string();
            match mqtt::next(heard).map_err(odd)? {
                None => break,
                Some(Packet::Welcome(0)) => {
                    let topic = format!("device/{}/report", self.serial);
                    self.link.say(&mqtt::subscribe(&topic))?;
                    (self.welcome, self.asked) = (true, 0);
                }
                Some(Packet::Welcome(_)) => {
                    return Err("It does not accept the access code.".into());
                }
                Some(Packet::Message(message)) => {
                    hear(&crate::json(&message)["print"], told);
                    self.watched = told.seen.error == WATCH;
                }
                Some(Packet::Other) => {}
            }
            self.heard = now;
        }
        if self.link.closed {
            return Err(match self.welcome {
                true => "It has hung up.".into(),
                false => "Nothing answers at its address.".into(),
            });
        }
        if !self.welcome {
            return match now.saturating_sub(self.since) > CONNECTS {
                true => Err("Nothing answers at its address.".into()),
                false => Ok(()),
            };
        }
        if now.saturating_sub(self.heard) > SILENT {
            return Err("It does not answer any more.".into());
        }
        if self.asked == 0 || now.saturating_sub(self.asked) > EVERYTHING {
            self.asked = now.max(1);
            self.publish(
                json!({"pushing": {"command": "pushall", "version": 1, "push_target": 1}}),
            )?;
        }
        for message in core::mem::take(&mut self.out) {
            self.publish(message)?;
        }
        if now.saturating_sub(self.pinged) > PINGS {
            self.pinged = now;
            self.link.say(&mqtt::PING)?;
        }
        self.link.pump(wires)
    }

    /// Says something, with the next number in it.
    fn publish(&mut self, mut message: Value) -> Result<(), String> {
        self.said += 1;
        if let Some(object) = message.as_object_mut() {
            for part in object.values_mut() {
                part["sequence_id"] = self.said.to_string().into();
            }
        }
        let topic = format!("device/{}/request", self.serial);
        let message = message.to_string();
        self.link.say(&mqtt::publish(&topic, message.as_bytes()))
    }

    fn print(&mut self, command: &str, param: String) {
        self.out
            .push(json!({"print": {"command": command, "param": param}}));
    }

    fn send(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        if let Some(mut gone) = self.gone.take() {
            gone.hang_up(wires);
        }
        let Some(mut upload) = self.upload.take() else {
            return;
        };
        match upload.tick(now, &self.host, &self.code, wires) {
            Ok(false) => self.upload = Some(upload),
            Ok(true) => {
                upload.hang_up(wires);
                if !self.welcome {
                    let why = "The connection was lost before it was told to print.";
                    told.taken = Some(Err(why.into()));
                    return;
                }
                // For each of the file's filaments up to the last that it uses where it comes
                // from, in both of the ways that Bambu Studio says it: the newer ones go by the
                // second, in which the holder has a number too.
                let mut from: Vec<i32> = Vec::new();
                let mut pairs: Vec<Value> = Vec::new();
                let of = |no: u8| {
                    self.feeds
                        .map_or(HOLDER, |feeds| feeds.from[usize::from(no)])
                };
                let mut use_ams = false;
                for no in upload.pack.which.all() {
                    from.resize(usize::from(no), -1);
                    pairs.resize(usize::from(no), json!({"ams_id": 255, "slot_id": 255}));
                    let at = Some(of(no)).filter(|at| *at != HOLDER);
                    use_ams |= at.is_some();
                    from.push(at.map_or(-1, i32::from));
                    let (unit, slot) = match at {
                        None => (255, 0),
                        Some(at) if at >= HT => (at, 0),
                        Some(at) => (at / SLOTS, at % SLOTS),
                    };
                    pairs.push(json!({"ams_id": unit, "slot_id": slot}));
                }
                let name = &upload.name;
                let place = match self.on_card {
                    true => "file:///sdcard/",
                    false => "ftp:///",
                };
                self.out.push(json!({"print": {
                    "command": "project_file",
                    "param": PLATE,
                    "project_id": "0", "profile_id": "0", "task_id": "0", "subtask_id": "0",
                    "subtask_name": name,
                    "file": "",
                    "url": format!("{place}{name}.gcode.3mf"),
                    "md5": "",
                    "timelapse": false,
                    "bed_type": "auto",
                    // The newer ones go by the numbers.
                    "bed_leveling": true,
                    "auto_bed_leveling": 1,
                    "flow_cali": false,
                    "extrude_cali_flag": 0,
                    "vibration_cali": true,
                    "layer_inspect": false,
                    "use_ams": use_ams,
                    "ams_mapping": from,
                    "ams_mapping2": pairs,
                }}));
                told.taken = Some(Ok(()));
            }
            Err(why) => {
                upload.hang_up(wires);
                told.taken = Some(Err(why));
            }
        }
    }
}

/// Which filament is where: `ams` is all that it says of its AMSs, of which it may say less than
/// there is, and `holder` what is at its back.
fn hear_places(ams: &Value, holder: &Value, places: &mut Vec<SpotPlace>) {
    let text = |of: &Value, key: &str| of[key].as_str().unwrap_or("").trim().to_string();
    if places.is_empty() {
        places.push(SpotPlace {
            name: String::new(),
            at: HOLDER,
            alone: true,
            maps: true,
            holds: Holds::Unsaid,
        });
    }
    let units = ams["ams"].as_array();
    // As bits: which slots have something in them, whether it knows what or not.
    let there = u32::from_str_radix(&text(ams, "tray_exist_bits"), 16).ok();
    for unit in units.into_iter().flatten() {
        // How many slots it has, what they are called from which on, and which bit is the first's.
        let (slots, first, bit) = match text(unit, "id").parse::<u8>() {
            Ok(no) if no < 4 => (SLOTS, SLOTS * no, SLOTS * no),
            Ok(no) if (HT..HT + HTS).contains(&no) => (1, no, 16 + no - HT),
            _ => continue,
        };
        for slot in 0..slots {
            let at = first + slot;
            let place = match places.iter().position(|place| place.at == at) {
                Some(place) => place,
                None => {
                    let next = places.iter().position(|place| place.at > at);
                    let next = next.unwrap_or(places.len());
                    let name = match at {
                        HT.. => format!("AMS HT {}", char::from(b'A' + at - HT)),
                        _ => format!("AMS {}{}", char::from(b'A' + at / SLOTS), slot + 1),
                    };
                    let new = SpotPlace {
                        name,
                        at,
                        maps: true,
                        ..SpotPlace::default()
                    };
                    places.insert(next, new);
                    next
                }
            };
            let trays = unit["tray"].as_array();
            let id = slot.to_string();
            let Some(tray) = trays.and_then(|all| all.iter().find(|t| text(t, "id") == id)) else {
                continue;
            };
            let kind = text(tray, "tray_type");
            places[place].holds = match there {
                Some(there) if there >> (bit + slot) & 1 == 0 => Holds::Nothing,
                None if kind.is_empty() => Holds::Nothing,
                _ => crate::holds(&kind, &text(tray, "tray_color")),
            };
        }
    }
    let several = places.len() > 1;
    if let Some(back) = places.iter_mut().find(|place| place.at == HOLDER) {
        back.name = if several {
            "Holder".into()
        } else {
            String::new()
        };
        let kind = text(holder, "tray_type");
        // It does not feel whether anything is on it.
        if !kind.is_empty() {
            back.holds = crate::holds(&kind, &text(holder, "tray_color"));
        }
    }
}

/// Takes in what it says of itself. Some of them only say what has changed.
fn hear(print: &Value, told: &mut Told) {
    let command = print["command"].as_str().unwrap_or("");
    if command != "push_status" {
        // An answer to something that it was told.
        let result = print["result"].as_str().unwrap_or("");
        if !result.is_empty() && !result.eq_ignore_ascii_case("success") {
            let reason = print["reason"].as_str().unwrap_or("").trim();
            let why = match reason {
                r if r.to_ascii_lowercase().contains("verif") => {
                    "It does not do as it is told: switch on Developer Mode in its settings.".into()
                }
                "" => "It does not do as it is told.".to_string(),
                r => format!("It does not do as it is told: {r}"),
            };
            if command == "project_file" {
                told.refused = Some(why);
            } else {
                told.seen.says = why;
            }
        }
        return;
    }
    let seen = &mut told.seen;
    let number = |key: &str| {
        let value = &print[key];
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .map(|n| n as f32)
    };
    let set = |key: &str, into: &mut f32| {
        if let Some(value) = number(key) {
            *into = value;
        }
    };
    set("nozzle_temper", &mut seen.heat[0]);
    set("bed_temper", &mut seen.heat[1]);
    set("nozzle_target_temper", &mut seen.want[0]);
    set("bed_target_temper", &mut seen.want[1]);
    if let Some(percent) = number("mc_percent") {
        seen.share = (percent / 100.0).clamp(0.0, 1.0);
    }
    if let Some(layer) = number("layer_num") {
        seen.layer = layer as u32;
    }
    if let Some(minutes) = number("mc_remaining_time") {
        seen.minutes_left = Some(minutes as u16);
    }
    if let Some(speed) = number("spd_mag") {
        seen.speed = speed / 100.0;
    }
    // The newer ones have a list of holders, of which these have one.
    let holder = match &print["vir_slot"][0] {
        Value::Null => &print["vt_tray"],
        holder => holder,
    };
    hear_places(&print["ams"], holder, &mut told.places);
    let now = print["ams"]["tray_now"].as_str();
    // 255 for none, which it is in between.
    if let Some(now) = now
        .and_then(|now| now.parse().ok())
        .filter(|now| *now < 255)
    {
        seen.feed = match now {
            16..24 => HT + now - 16,
            now => now,
        };
    }
    if let Some(name) = print["subtask_name"].as_str() {
        seen.name = name.into();
    }
    if let Some(error) = print["print_error"].as_u64() {
        seen.error = error;
        seen.says = match error {
            0 | PRESSED_STOP => String::new(),
            0x07ff_8003 | 0x07ff_c003 | 0x07ff_c008 => {
                "Pull the filament that is on its holder out of the tube.".into()
            }
            0x07ff_8006 | 0x07ff_c006 | 0x07ff_c009 => {
                "Push the filament of its holder into the tube, until it stops.".into()
            }
            WATCH | 0x07ff_c00a => "Look whether filament comes out of the nozzle. If none does, push it a little further and choose Retry on its screen.".into(),
            0x07ff_8011 => "There is no filament left on its holder.".into(),
            error => format!(
                "It shows error {:04X}-{:04X}: its screen says more.",
                error >> 16 & 0xffff,
                error & 0xffff
            ),
        };
    }
    if let Some(state) = print["gcode_state"].as_str() {
        seen.doing = match state {
            "PREPARE" | "SLICING" | "RUNNING" => Doing::Prints,
            "PAUSE" => Doing::Waits,
            "FINISH" => Doing::Done,
            "FAILED" => Doing::GaveUp,
            _ => Doing::Nothing,
        };
        told.known = true;
    }
    if seen.error == PRESSED_STOP && seen.doing == Doing::GaveUp {
        seen.doing = Doing::Cancelled;
    }
    if told.known {
        (told.there, told.is_new) = (true, true);
        told.problem.clear();
    }
}

impl Language for Bambu {
    fn tick(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        self.send(now, wires, told);
        if let Err(why) = self.talk(now, wires, told) {
            self.pinged = 0;
            told.known = false;
            self.lost(now, wires, told, why);
        }
    }

    fn begin(&mut self, name: &str, len: u32, feeds: Option<Feeds>) {
        self.feeds = feeds;
        let trust = self.trust.as_ref().map(|[_, files]| files.clone());
        self.upload = Some(Box::new(Upload::new(name, len, trust)));
    }

    fn room(&self) -> usize {
        self.upload.as_ref().map_or(0, |upload| upload.room())
    }

    fn feed(&mut self, _: u32, bytes: &[u8]) {
        if let Some(upload) = &mut self.upload {
            upload.pack.feed(bytes);
        }
    }

    fn abandon(&mut self) {
        self.gone = self.upload.take();
    }

    fn say(&mut self, what: Command) -> bool {
        match what {
            Command::Pause => self.print("pause", String::new()),
            // For it, going on there would be to try again.
            Command::Resume if self.watched => {
                self.out
                    .push(json!({"print": {"command": "ams_control", "param": "done"}}));
            }
            Command::Resume => self.print("resume", String::new()),
            Command::Cancel | Command::Stop => self.print("stop", String::new()),
            Command::Heat(which, to) => {
                let code = ["M104", "M140"][which.min(1)];
                self.print("gcode_line", format!("{code} S{to:.0}\n"));
            }
            Command::Speed(share) => {
                let far = |i: &usize| (SPEEDS[*i] - share).abs();
                let level = (0..4).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(1);
                self.print("print_speed", (level + 1).to_string());
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(messages: &[Value]) -> Told {
        let mut told = Told::default();
        messages.iter().for_each(|print| hear(print, &mut told));
        told
    }

    /// As a P2S and an H2S have it: no `vt_tray`, and an AMS HT beside an AMS.
    #[test]
    fn the_newer_ones_are_understood() {
        let tray = |id: &str, kind: &str, colour: &str| json!({"id": id, "tray_type": kind, "tray_color": colour});
        let told = heard(&[
            json!({
                "command": "push_status", "gcode_state": "RUNNING",
                "vir_slot": [tray("255", "TPU", "101010FF")],
                "ams": {"tray_now": "3", "tray_exist_bits": "20008", "ams": [
                    {"id": "0", "tray": [tray("3", "PLA", "FFFFFFFF")]},
                    {"id": "128", "tray": [tray("0", "PETG", "00FF00FF")]},
                    {"id": "129", "tray": [tray("0", "ABS", "FF0000FF")]},
                ]},
            }),
            json!({"command": "push_status", "ams": {"tray_now": "17"}}),
        ]);
        let has = |place: &SpotPlace| match &place.holds {
            Holds::This(material) => material.kind.clone(),
            _ => String::new(),
        };
        let places: Vec<_> = { told.places.iter() }
            .map(|place| (place.at, &place.name[..], has(place)))
            .collect();
        let expected = [
            (0, "AMS A1", ""),
            (1, "AMS A2", ""),
            (2, "AMS A3", ""),
            (3, "AMS A4", "PLA"),
            (128, "AMS HT A", ""),
            (129, "AMS HT B", "ABS"),
            (254, "Holder", "TPU"),
        ];
        assert_eq!(
            places,
            expected.map(|(at, name, kind)| (at, name, kind.into()))
        );
        assert_eq!(told.seen.feed, 129);
    }

    #[test]
    fn what_it_wants_of_a_person_is_said() {
        let says = |error: u64| {
            let print = json!({"command": "push_status", "print_error": error});
            heard(&[print]).seen.says
        };
        assert!(says(0x07ff_8003).starts_with("Pull"));
        assert!(says(0x07ff_c006).starts_with("Push"));
        assert!(says(0x07ff_8013).contains("07FF-8013"));
        assert!(says(PRESSED_STOP).is_empty());
    }
}
