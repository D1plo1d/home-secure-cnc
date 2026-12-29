// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moonraker's HTTP interface (<https://moonraker.readthedocs.io>), as the Snapmaker U1 has it
//! and most printers with Klipper. One connection to ask things on, and one for each file.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_cnc::{Command, FEEDS, Feeds, Status, renumbered};
use hs_shop::{Holds, Reach, SpotPlace, Way};
use serde_json::Value;

use crate::http::{Reader, Response};
use crate::pack::Which;
use crate::{Doing, Language, News, PIECE, Seen, Told, Wires};

const PORT: u16 = 7125;
/// The connections.
const ASKS: usize = 0;
const FILE: usize = 1;
/// How often it is asked how it stands, in milliseconds.
const OFTEN: u64 = 1000;
/// How long an answer may take. Some things it only answers once they are done.
const ANSWERS: u64 = 10_000;
const DOES: u64 = 120_000;
/// How long to wait before connecting again.
const AGAIN: u64 = 3000;
/// As much of a file as waits here.
const WAITING: usize = 2 * PIECE;
/// What parts of the form that a file goes in are kept apart by.
const EDGE: &str = "printspool-7d1b0c4e9a";

/// Something to ask.
struct Ask {
    is: Is,
    line: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    /// How it stands.
    Look,
    /// What it has.
    List,
    /// To print whatever comes next with one of its heads.
    Head,
    /// To print a file.
    Print,
    /// To switch everything off.
    Stop,
    /// Anything else.
    Else,
}

/// A file on its way.
struct Sending {
    name: String,
    /// The last of the form, once all of the file has been taken in.
    left: usize,
    out: Vec<u8>,
    /// Its numbers are changed on the way, and it goes in chunks: how long it is then nobody
    /// knows before.
    renames: Option<Renames>,
    connected: bool,
    reader: Reader,
    since: u64,
    which: Which,
}

/// A line of a file that is longer is no command that names a filament.
const LINE: usize = 200;
/// The most changes of filament that are remembered of a file.
const TAKES: usize = 4096;

/// Has the lines of a file call its filaments as the printer does.
struct Renames {
    feeds: Feeds,
    /// Of a line that is not all there yet, unless it is too long.
    line: Vec<u8>,
    is_long: bool,
    /// How much has gone on.
    sent: u32,
    /// From where on which filament is in use, by the printer's number.
    takes: Vec<(u32, u8)>,
}

impl Renames {
    fn new(feeds: Feeds) -> Self {
        Self {
            feeds,
            line: Vec::new(),
            is_long: false,
            sent: 0,
            takes: Vec::new(),
        }
    }

    /// The next of the file. `is_last`: there is no more. What of it goes on is put behind
    /// what is in `out`.
    fn go_on(&mut self, bytes: &[u8], is_last: bool, out: &mut Vec<u8>) {
        let before = out.len();
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let ends = piece.ends_with(b"\n");
            if self.is_long {
                out.extend_from_slice(piece);
                self.is_long = !ends;
                continue;
            }
            self.line.extend_from_slice(piece);
            if ends {
                self.end_line(out, before);
            } else if self.line.len() > LINE {
                out.append(&mut self.line);
                self.is_long = true;
            }
        }
        if is_last {
            self.end_line(out, before);
        }
        self.sent += (out.len() - before) as u32;
    }

    fn end_line(&mut self, out: &mut Vec<u8>, before: usize) {
        let len = self.line.len();
        // As much longer as two numbers can be.
        self.line.resize(len + 8, 0);
        let (len, takes) = renumbered(&mut self.line, len, &mut self.feeds).unwrap_or((len, None));
        out.extend_from_slice(&self.line[..len]);
        self.line.clear();
        if let Some(takes) = takes.filter(|_| self.takes.len() < TAKES) {
            let at = self.sent + (out.len() - before) as u32;
            self.takes.push((at, takes));
        }
    }
}

pub(crate) struct Moonraker {
    way: Way,
    host: String,
    key: String,
    /// Where the next file's filaments come from, on Snapmaker's with several heads.
    feeds: Option<Feeds>,
    connected: bool,
    /// When to connect, if there is no connection.
    next: u64,
    asks: VecDeque<Ask>,
    /// What it is thinking about, and since when.
    asked: Option<(Is, u64)>,
    looked: u64,
    reader: Reader,
    /// The nozzle that is in use, as Klipper calls it.
    extruder: String,
    /// Its print heads, or the places of its changer, and whether it has said which there are.
    places: Vec<SpotPlace>,
    knows: bool,
    /// Whether it sends filaments elsewhere itself, as Snapmaker's U1.
    maps: bool,
    /// Of the file that it prints: see [`Renames::takes`].
    takes: Vec<(u32, u8)>,
    sending: Option<Sending>,
    /// The connection for a file is to be made, or given up.
    begins: bool,
    ends: bool,
    /// What it did not do, until somebody hears of it.
    refused: String,
}

/// `a b` as it goes into an address.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte.into()),
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What Moonraker says is wrong.
fn complaint(response: &Response) -> String {
    let body: Value = crate::json(&response.body);
    let message = body["error"]["message"].as_str().unwrap_or("");
    let message = message.trim();
    match response.status {
        401 | 403 => "It wants an API key: say it in its settings.".into(),
        _ if message.is_empty() => format!("It answered with error {}.", response.status),
        _ => message.chars().take(200).collect(),
    }
}

/// What a printer has more than one of, by all that there is of its Klipper: print heads, or
/// places of a changer, for each of which there is a macro `T0`, `T1` and so on.
fn places(objects: &Value) -> Vec<SpotPlace> {
    let all = objects.as_array().map_or(&[][..], Vec::as_slice);
    let has = |name: &str| {
        let mut names = all.iter().filter_map(Value::as_str);
        names.any(|there| there.eq_ignore_ascii_case(name))
    };
    let count = |name: &dyn Fn(usize) -> String| (0..FEEDS).take_while(|i| has(&name(*i))).count();
    let heads = count(&|i| match i {
        0 => "extruder".into(),
        i => format!("extruder{i}"),
    });
    match heads {
        0 | 1 => SpotPlace::several("Slot", count(&|i| format!("gcode_macro T{i}")) as u8),
        heads => SpotPlace::several("Head", heads as u8),
    }
}

/// The print heads of Snapmaker's U1, and what it says is in them. Another printer says nothing.
fn heads(config: &Value) -> Vec<SpotPlace> {
    let all = |key: &str| config[key].as_array().map_or(&[][..], Vec::as_slice);
    let (kinds, colours) = (all("filament_type"), all("filament_color_rgba"));
    let mut heads = SpotPlace::several("Head", kinds.len().min(8) as u8);
    if kinds.len() < 2 {
        return Vec::new();
    }
    let text = |of: &[Value], i: usize| -> String {
        let text = of.get(i).and_then(Value::as_str);
        text.unwrap_or("").into()
    };
    for (i, head) in heads.iter_mut().enumerate() {
        head.maps = true;
        head.holds = match all("filament_exist").get(i).and_then(Value::as_bool) {
            Some(false) => Holds::Nothing,
            _ => crate::holds(&text(kinds, i), &text(colours, i)),
        };
    }
    heads
}

impl Moonraker {
    pub(crate) fn new(reach: &Reach) -> Self {
        Self {
            way: reach.way,
            host: reach.host.clone(),
            key: reach.code.clone(),
            feeds: None,
            connected: false,
            next: 0,
            asks: VecDeque::new(),
            asked: None,
            looked: 0,
            reader: Reader::default(),
            extruder: "extruder".into(),
            places: Vec::new(),
            knows: false,
            maps: false,
            takes: Vec::new(),
            sending: None,
            begins: false,
            ends: false,
            refused: String::new(),
        }
    }

    fn head(&self, line: &str, more: &str) -> Vec<u8> {
        let host = match self.way {
            Way::Cable => "printer",
            Way::Network => &self.host,
        };
        let key = match self.key.as_str() {
            "" => String::new(),
            key => format!("X-Api-Key: {key}\r\n"),
        };
        format!("{line} HTTP/1.1\r\nHost: {host}\r\n{key}{more}\r\n").into_bytes()
    }

    fn look(&self) -> String {
        let nozzle = &self.extruder;
        format!(
            "GET /printer/objects/query?webhooks&print_stats&virtual_sdcard=progress,file_position,file_size\
             &heater_bed=temperature,target&gcode_move=speed_factor&toolhead=extruder&{nozzle}=temperature,target\
             &print_task_config=filament_exist,filament_type,filament_color_rgba"
        )
    }

    fn ask(&mut self, is: Is, line: String) {
        self.asks.push_back(Ask { is, line });
    }

    fn script(&mut self, lines: &str) {
        let line = format!("POST /printer/gcode/script?script={}", escaped(lines));
        self.ask(Is::Else, line);
    }

    fn lost(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told, why: &str) {
        wires.drop(ASKS);
        self.reader.clear();
        // It may well have heard that. If not, it does not begin, and that is seen.
        if let Some((Is::Print, _)) = self.asked {
            told.taken = Some(Ok(()));
        }
        (self.connected, self.asked, self.next) = (false, None, now + AGAIN);
        // Of what else was still to be said nobody knows whether it is right then.
        self.asks
            .retain(|ask| matches!(ask.is, Is::Head | Is::Print));
        told.there = false;
        told.problem = why.into();
        self.knows = false;
    }

    fn talk(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        while let Some(news) = wires.news(ASKS) {
            match news {
                News::Listening(_) => {}
                News::Connected => self.connected = true,
                News::Data(bytes) => self.reader.feed(&bytes),
                // Also after a while without a question; then it is there again at once.
                News::Closed if self.connected && self.asked.is_none() => {
                    self.connected = false;
                    self.next = now;
                }
                News::Closed => {
                    let why = match self.way {
                        Way::Cable => "Nothing answers on the USB cable.",
                        Way::Network => "Nothing answers at its address.",
                    };
                    return self.lost(now, wires, told, why);
                }
            }
        }
        loop {
            match self.reader.next() {
                Ok(Some(response)) => {
                    if let Some((is, _)) = self.asked.take() {
                        self.answered(is, &response, told);
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    let why = "Something answers there, and it is not Moonraker.";
                    return self.lost(now, wires, told, why);
                }
            }
        }
        if let Some((is, since)) = self.asked {
            let most = if is == Is::Look { ANSWERS } else { DOES };
            if now.saturating_sub(since) > most {
                self.lost(now, wires, told, "It does not answer any more.");
            }
            return;
        }
        if !self.connected {
            if now >= self.next {
                // Until there is news of it.
                self.next = u64::MAX;
                wires.open(ASKS, self.way, &self.host, PORT);
            }
            return;
        }
        if self.asks.is_empty() && now.saturating_sub(self.looked) >= OFTEN {
            if !self.knows {
                self.ask(Is::List, "GET /printer/objects/list".into());
            }
            let line = self.look();
            self.ask(Is::Look, line);
        }
        if let Some(ask) = self.asks.front()
            && wires.has_room(ASKS)
        {
            let more = match ask.line.starts_with("POST") {
                true => "Content-Length: 0\r\n",
                false => "",
            };
            let bytes = self.head(&ask.line, more);
            if wires.send(ASKS, bytes) {
                self.asked = Some((ask.is, now));
                self.asks.pop_front();
                self.looked = now;
            }
        }
    }

    fn answered(&mut self, is: Is, response: &Response, told: &mut Told) {
        let good = response.status == 200;
        match is {
            Is::Head if good => {}
            Is::Head => {
                self.asks.retain(|ask| ask.is != Is::Print);
                told.taken = Some(Err(complaint(response)));
            }
            Is::Print => {
                // Snapmaker's says that it went well even if it did not.
                let body: Value = crate::json(&response.body);
                let result = &body["result"];
                told.taken = Some(match (good, result["state"].as_str()) {
                    (true, Some("error")) => {
                        let why = result["message"].as_str().unwrap_or("It cannot print now.");
                        Err(why.chars().take(200).collect())
                    }
                    (true, _) => Ok(()),
                    (false, _) => Err(complaint(response)),
                });
            }
            // Snapmaker's does not let anybody say so like this. Klipper has a word for it too,
            // which it only hears between two lines.
            Is::Stop if !good => {
                self.script("M112");
                self.asks.rotate_right(1);
            }
            Is::Else if !good => self.refused = complaint(response),
            Is::Else | Is::Stop => self.refused.clear(),
            // If it is not ready yet, it is asked again.
            Is::List => {
                let body: Value = crate::json(&response.body);
                let objects = &body["result"]["objects"];
                self.knows = good && objects.is_array();
                if self.knows {
                    self.places = places(objects);
                }
            }
            Is::Look => {
                let body: Value = crate::json(&response.body);
                let status = &body["result"]["status"];
                if good && status.is_object() {
                    told.seen = self.see(status);
                    let own = heads(&status["print_task_config"]);
                    self.maps = !own.is_empty();
                    if !self.maps && !self.knows {
                        // It is not to be used before that is known.
                        return;
                    }
                    told.places = if self.maps { own } else { self.places.clone() };
                    (told.there, told.is_new) = (true, true);
                    told.problem.clear();
                    return;
                }
                // Klipper itself is not there, or this device is not let in.
                self.knows = false;
                told.there = false;
                told.problem = complaint(response);
            }
        }
    }

    /// Reads how it stands.
    fn see(&mut self, status: &Value) -> Seen {
        let number = |object: &str, key: &str| status[object][key].as_f64().map(|n| n as f32);
        let text = |object: &str, key: &str| status[object][key].as_str().unwrap_or("");
        let stats = &status["print_stats"];
        let klipper = text("webhooks", "state");
        let doing = match (klipper, text("print_stats", "state")) {
            ("shutdown" | "error", _) => Doing::Stopped,
            (_, "printing") => Doing::Prints,
            (_, "paused") => Doing::Waits,
            (_, "complete") => Doing::Done,
            (_, "cancelled") => Doing::Cancelled,
            (_, "error") => Doing::GaveUp,
            _ => Doing::Nothing,
        };
        let says = match doing {
            Doing::Stopped => text("webhooks", "state_message"),
            _ => text("print_stats", "message"),
        };
        let says = match says.trim() {
            "" => self.refused.as_str(),
            says => says,
        };
        let size = number("virtual_sdcard", "file_size").unwrap_or(0.0);
        let at = number("virtual_sdcard", "file_position").unwrap_or(0.0);
        let share = match size > 0.0 {
            true => at / size,
            false => number("virtual_sdcard", "progress").unwrap_or(0.0),
        };
        let nozzle = self.extruder.as_str();
        let of =
            |key: &str| [nozzle, "heater_bed"].map(|heater| number(heater, key).unwrap_or(0.0));
        let seen = Seen {
            doing,
            name: text("print_stats", "filename")
                .trim_end_matches(".gcode")
                .into(),
            share: share.clamp(0.0, 1.0),
            layer: stats["info"]["current_layer"].as_u64().unwrap_or(0) as u32,
            minutes_left: None,
            heat: of("temperature"),
            want: of("target"),
            used: number("print_stats", "filament_used"),
            error: 0,
            feed: match text("toolhead", "extruder").strip_prefix("extruder") {
                Some(no) if !no.is_empty() => no.parse().unwrap_or(0),
                // Which place of its changer is in use not every one says, so that goes by how far
                // it is in the file.
                _ if self
                    .places
                    .first()
                    .is_some_and(|p| p.name.starts_with("Slot")) =>
                {
                    let mut takes = self.takes.iter().rev();
                    let now = takes.find(|(from, _)| *from as f32 <= at);
                    now.map_or(Status::NOBODY_KNOWS, |(_, takes)| *takes)
                }
                _ => 0,
            },
            speed: number("gcode_move", "speed_factor").unwrap_or(1.0),
            // Klipper's words go on for lines.
            says: says
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(200)
                .collect(),
        };
        // The next look is at the one that is in use now.
        let in_use = text("toolhead", "extruder");
        let known = in_use.strip_prefix("extruder");
        if known.is_some_and(|n| n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit())) {
            self.extruder = in_use.into();
        }
        seen
    }

    fn send(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        if core::mem::take(&mut self.ends) {
            wires.drop(FILE);
        }
        if core::mem::take(&mut self.begins) {
            wires.open(FILE, self.way, &self.host, PORT);
        }
        let Some(sending) = &mut self.sending else {
            return;
        };
        if sending.since == 0 {
            sending.since = now;
        }
        let mut over = None;
        while let Some(news) = wires.news(FILE) {
            sending.since = now;
            match news {
                News::Listening(_) => {}
                News::Connected => sending.connected = true,
                News::Data(bytes) => sending.reader.feed(&bytes),
                News::Closed => {
                    over = Some(Err(
                        "The connection was lost while the file was sent.".to_string()
                    ));
                }
            }
        }
        // It may have said why before it hung up.
        match sending.reader.next() {
            Ok(Some(response)) => {
                over = Some(match response.status {
                    200 | 201 => Ok(()),
                    _ => Err(complaint(&response)),
                });
            }
            Ok(None) => {}
            Err(_) => over = Some(Err("It answered with something odd.".into())),
        }
        while over.is_none() && sending.connected && !sending.out.is_empty() && wires.has_room(FILE)
        {
            let len = sending.out.len().min(PIECE);
            if !wires.send(FILE, sending.out[..len].to_vec()) {
                break;
            }
            sending.out.drain(..len);
            sending.since = now;
        }
        if over.is_none() && now.saturating_sub(sending.since) > DOES {
            over = Some(Err("The file did not get there.".into()));
        }
        let Some(over) = over else {
            return;
        };
        let name = core::mem::take(&mut sending.name);
        let which = core::mem::take(&mut sending.which);
        let renames = sending.renames.take();
        self.takes = renames.map_or(Vec::new(), |renames| renames.takes);
        self.sending = None;
        wires.drop(FILE);
        match over {
            Ok(()) => {
                if let Some(feeds) = self.feeds.take().filter(|_| self.maps) {
                    // The printer forgets that after it.
                    let mut used: Vec<u8> =
                        which.all().map(|no| feeds.from[usize::from(no)]).collect();
                    used.sort_unstable();
                    used.dedup();
                    let used: Vec<String> = used.iter().map(u8::to_string).collect();
                    let used = used.join(",");
                    let mut lines = format!("SET_PRINT_USED_EXTRUDERS EXTRUDERS={used}");
                    for (of, head) in feeds.from.iter().enumerate() {
                        let line = "SET_PRINT_EXTRUDER_MAP CONFIG_EXTRUDER";
                        lines.push_str(&format!("\n{line}={of} MAP_EXTRUDER={head}"));
                    }
                    let line = format!("POST /printer/gcode/script?script={}", escaped(&lines));
                    self.ask(Is::Head, line);
                }
                let line = format!("POST /printer/print/start?filename={name}.gcode");
                self.ask(Is::Print, line);
            }
            Err(why) => told.taken = Some(Err(why)),
        }
    }
}

impl Language for Moonraker {
    fn tick(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        self.send(now, wires, told);
        self.talk(now, wires, told);
    }

    fn begin(&mut self, name: &str, len: u32, feeds: Option<Feeds>) {
        self.feeds = feeds;
        let first = format!(
            "--{EDGE}\r\nContent-Disposition: form-data; name=\"root\"\r\n\r\ngcodes\r\n\
             --{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}.gcode\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        );
        let renames = feeds.filter(|_| !self.maps).map(Renames::new);
        let whole = first.len() as u64 + u64::from(len) + last().len() as u64;
        let long = match renames {
            Some(_) => "Transfer-Encoding: chunked".into(),
            None => format!("Content-Length: {whole}"),
        };
        let more = format!(
            "Content-Type: multipart/form-data; boundary={EDGE}\r\n{long}\r\nConnection: close\r\n"
        );
        let mut out = self.head("POST /server/files/upload", &more);
        match renames {
            Some(_) => put_chunk(&mut out, first.as_bytes()),
            None => out.extend_from_slice(first.as_bytes()),
        }
        self.sending = Some(Sending {
            name: name.into(),
            left: len as usize,
            out,
            renames,
            connected: false,
            reader: Reader::default(),
            since: 0,
            which: Which::default(),
        });
        self.begins = true;
    }

    fn room(&self) -> usize {
        self.sending.as_ref().map_or(0, |sending| {
            WAITING.saturating_sub(sending.out.len()).min(sending.left)
        })
    }

    fn feed(&mut self, _: u32, bytes: &[u8]) {
        if let Some(sending) = &mut self.sending {
            sending.left -= bytes.len();
            sending.which.look(bytes);
            let is_last = sending.left == 0;
            match &mut sending.renames {
                Some(renames) => {
                    let mut chunk = Vec::with_capacity(bytes.len() + LINE);
                    renames.go_on(bytes, is_last, &mut chunk);
                    put_chunk(&mut sending.out, &chunk);
                    if is_last {
                        put_chunk(&mut sending.out, last().as_bytes());
                        // One of no length is the end.
                        sending.out.extend_from_slice(b"0\r\n\r\n");
                    }
                }
                None => {
                    sending.out.extend_from_slice(bytes);
                    if is_last {
                        sending.out.extend_from_slice(last().as_bytes());
                    }
                }
            }
        }
    }

    fn abandon(&mut self) {
        (self.ends, self.begins) = (self.sending.is_some(), false);
        self.sending = None;
        self.asks
            .retain(|ask| !matches!(ask.is, Is::Head | Is::Print));
    }

    fn say(&mut self, what: Command) -> bool {
        let line = match what {
            Command::Pause => "POST /printer/print/pause",
            Command::Resume => "POST /printer/print/resume",
            Command::Cancel => "POST /printer/print/cancel",
            Command::Stop => "POST /printer/emergency_stop",
            Command::Clear => "POST /printer/firmware_restart",
            Command::Heat(which, to) => {
                let heater = [self.extruder.as_str(), "heater_bed"][which.min(1)];
                let line = format!("SET_HEATER_TEMPERATURE HEATER={heater} TARGET={to:.0}");
                self.script(&line);
                return true;
            }
            Command::Speed(share) => {
                self.script(&format!("M220 S{:.0}", share * 100.0));
                return true;
            }
            _ => return false,
        };
        let is = match what {
            Command::Stop => Is::Stop,
            _ => Is::Else,
        };
        let ask = Ask {
            is,
            line: line.into(),
        };
        if what == Command::Stop {
            // Before everything else.
            self.asks.push_front(ask);
        } else {
            self.asks.push_back(ask);
        }
        true
    }
}

/// A piece of something in chunks, if there is anything of it.
fn put_chunk(out: &mut Vec<u8>, bytes: &[u8]) {
    if !bytes.is_empty() {
        out.extend_from_slice(format!("{:x}\r\n", bytes.len()).as_bytes());
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
}

/// The last of the form that a file goes in.
fn last() -> String {
    format!("\r\n--{EDGE}--\r\n")
}
