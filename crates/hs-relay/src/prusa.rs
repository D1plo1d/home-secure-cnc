// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Prusa's printers say to a server that their owner has in place of Prusa Connect, and
//! what they do for it. This is that server, for one printer. It was written after the
//! printers' side of it, which is public: `src/connect` in
//! <https://github.com/prusa3d/Prusa-Firmware-Buddy>, as of 9.2.0.
//!
//! The printer connects, not this device: it got this device's address, a certificate to know
//! it by and something to say so that it is known itself, all on a USB stick. So whoever else
//! on the network connects gets nowhere, and there is always a connection to spare for the
//! printer.
//!
//! A file goes to it in the pieces that it asks for. Of G-code it wants the end first.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_cnc::{Command, Feeds};
use hs_shop::{Holds, Reach, SpotPlace};
use serde_json::{Value, json};

use crate::pack::Which;
use crate::tls::{Random, Shown, Tls};
use crate::ws::{As, Message, Reader, Request, message};
use crate::{Doing, Language, News, PIECE, Told, WIRES, Wires};

/// How long somebody has to say who it is, in milliseconds. Older printers take 11 seconds for
/// the cryptography.
const INTRODUCES: u64 = 40_000;
/// The printer says something every 15 seconds. After that long without it is gone.
const SILENT: u64 = 60_000;
/// How often it is asked whether it is there.
const ASKS: u64 = 20_000;
/// How long it may take to answer.
const ANSWERS: u64 = 60_000;
/// How long it may take until it asks for the next piece of a file, or is done with it.
const MOVES: u64 = 120_000;
/// How long until somebody else may come where somebody has gone.
const AGAIN: u64 = 1000;
/// As much as waits to go out.
const WAITING: usize = 3 * PIECE;
/// The start of what comes last in a file, in case a line begins before it.
const EDGE: usize = 200;

/// Somebody who has connected.
struct Guest {
    tls: Tls,
    since: u64,
}

/// What each connection is there for.
enum Door {
    /// Nothing until then.
    Shut(u64),
    /// It waits.
    Open,
    /// Somebody came through it, and has not said who it is.
    Guest(Guest),
    /// The printer.
    Printer(Guest, Reader),
}

/// What the printer is told.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    /// To say what it is.
    Info,
    /// To say what one of its prints is.
    Job(u32),
    /// To throw a file away that has the name of the next.
    Delete,
    /// To fetch a file.
    Fetch,
    /// To print it.
    Print,
    /// Anything else.
    Else,
}

struct Order {
    is: Is,
    /// `J` for JSON, or `G` for G-code.
    kind: char,
    body: String,
}

/// A file on its way.
struct Sending {
    name: String,
    len: u32,
    /// The printer has been told to fetch it.
    told: bool,
    /// One of that name was there, and has been thrown away.
    again: bool,
    /// What the printer waits for: under which number, from where, and up to where.
    asked: Option<(u32, u32, u32)>,
    /// The last time that something happened.
    since: u64,
    which: Which,
    /// Where the last bytes ended.
    ended: u32,
    /// Where the end of the file began, which came first, and its first bytes.
    edge: Option<(u32, Vec<u8>)>,
}

/// One of its prints.
#[derive(Clone, Default)]
struct Job {
    id: u32,
    name: String,
}

pub(crate) struct Prusa {
    host: String,
    port: u16,
    code: String,
    /// Where the next file's filaments come from, of one with several tools.
    feeds: Option<Feeds>,
    /// It has several, and so knows how to take another than the file says.
    maps: bool,
    shown: Option<Shown>,
    doors: [Door; WIRES],
    heard: u64,
    pinged: u64,
    number: u32,
    orders: VecDeque<Order>,
    /// What it has not answered yet.
    asked: Option<(u32, Is, u64)>,
    /// Where it keeps files, once it has said so.
    storage: Option<String>,
    informed: bool,
    job: Option<Job>,
    /// Its newest state, and the print that is about.
    state: String,
    state_job: Option<u32>,
    /// What it asks on its screen.
    dialog: String,
    refused: String,
    sending: Option<Sending>,
}

fn guest(door: &mut Door) -> Option<&mut Guest> {
    match door {
        Door::Guest(guest) | Door::Printer(guest, _) => Some(guest),
        Door::Shut(_) | Door::Open => None,
    }
}

/// Whether they are the same, in the same time whatever they are.
fn same(a: &str, b: &str) -> bool {
    let differs = a
        .bytes()
        .zip(b.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && differs == 0
}

/// `/usb/name.gcode` or `name.gcode` as it is called here.
fn stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or("");
    name.trim_end_matches(".gcode").into()
}

impl Prusa {
    pub(crate) fn new(reach: &Reach, random: Random) -> Self {
        let mut number = [0; 4];
        random(&mut number);
        Self {
            host: reach.host.clone(),
            port: reach.port,
            code: reach.code.clone(),
            feeds: None,
            maps: false,
            shown: Shown::new(&reach.key, &reach.certificate, random),
            doors: [const { Door::Shut(0) }; WIRES],
            heard: 0,
            pinged: 0,
            // Not those of before, which it might still know.
            number: u32::from_be_bytes(number) >> 1,
            orders: VecDeque::new(),
            asked: None,
            storage: None,
            informed: false,
            job: None,
            state: String::new(),
            state_job: None,
            dialog: String::new(),
            refused: String::new(),
            sending: None,
        }
    }

    fn printer(&mut self) -> Option<&mut Guest> {
        self.doors.iter_mut().find_map(|door| match door {
            Door::Printer(guest, _) => Some(guest),
            _ => None,
        })
    }

    fn order(&mut self, is: Is, command: &str, kwargs: Value) {
        let mut body = json!({"command": command});
        if !kwargs.is_null() {
            body["kwargs"] = kwargs;
        }
        self.orders.push_back(Order {
            is,
            kind: 'J',
            body: body.to_string(),
        });
    }

    fn gcode(&mut self, line: String) {
        self.orders.push_back(Order {
            is: Is::Else,
            kind: 'G',
            body: line,
        });
    }

    fn path(&self, name: &str) -> String {
        let storage = self.storage.as_deref().unwrap_or("/usb");
        format!("{storage}/{name}.gcode")
    }

    /// Nobody is there any more.
    fn lost(&mut self, told: &mut Told, why: &str) {
        self.orders.clear();
        // It may well have heard that. If not, it does not begin, and that is seen.
        if let Some((_, Is::Print, _)) = self.asked.take() {
            told.taken = Some(Ok(()));
        }
        if self.sending.as_ref().is_some_and(|sending| sending.told) {
            self.fails(
                told,
                "The connection was lost while the file was sent.".into(),
            );
        }
        (self.informed, told.there) = (false, false);
        told.problem = why.into();
    }

    fn fails(&mut self, told: &mut Told, why: String) {
        if self.sending.take().is_some() {
            told.taken = Some(Err(why));
        }
    }

    // ------------------------------------------------------ who comes

    fn attend(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        for wire in 0..WIRES {
            match self.doors[wire] {
                Door::Shut(until) if now < until => continue,
                Door::Shut(_) => {
                    // That also gives up what was there.
                    wires.listen(wire, self.port);
                    self.doors[wire] = Door::Open;
                }
                _ => {}
            }
            let mut good = true;
            while let Some(news) = wires.news(wire) {
                match news {
                    News::Listening(at) => {
                        let [a, b, c, d] = at;
                        told.here = format!("{a}.{b}.{c}.{d}");
                        self.misses(told);
                    }
                    News::Connected => {
                        let tls = self.shown.as_ref().and_then(|s| Tls::taken(s).ok());
                        match tls {
                            Some(tls) => self.doors[wire] = Door::Guest(Guest { tls, since: now }),
                            None => good = false,
                        }
                    }
                    News::Data(bytes) => {
                        let guest = guest(&mut self.doors[wire]);
                        good &= guest.is_some_and(|guest| guest.tls.take(&bytes).is_ok());
                    }
                    News::Closed => good = false,
                }
            }
            good = good
                && match &mut self.doors[wire] {
                    Door::Shut(_) | Door::Open => true,
                    Door::Guest(_) => self.introduces(wire, now, told),
                    Door::Printer(..) => self.listens(wire, now, told),
                };
            if let Some(guest) = guest(&mut self.doors[wire]) {
                while good && !guest.tls.out.is_empty() && wires.has_room(wire) {
                    let len = guest.tls.out.len().min(PIECE);
                    if !wires.send(wire, guest.tls.out[..len].to_vec()) {
                        break;
                    }
                    guest.tls.out.drain(..len);
                }
            }
            if !good {
                let gone = core::mem::replace(&mut self.doors[wire], Door::Shut(now + AGAIN));
                wires.drop(wire);
                if let Door::Printer(..) = gone {
                    self.lost(told, "The printer is not connected any more.");
                    self.misses(told);
                }
            }
        }
    }

    /// Why there is no printer yet, as far as that can be known here.
    fn misses(&self, told: &mut Told) {
        if told.there {
            return;
        }
        if self.shown.is_none() {
            told.problem = "The printer does not know this device yet: that takes a USB stick with two files on it.".into();
        } else if self.host != told.here {
            told.problem = format!(
                "This device has another address now, {}. The printer looks for it at {}, so it needs a new USB stick.",
                told.here, self.host
            );
        } else if told.problem.is_empty() {
            told.problem = "The printer has not come yet.".into();
        }
    }

    /// Finds out who that is. `false` if it can go.
    fn introduces(&mut self, wire: usize, now: u64, told: &mut Told) -> bool {
        let Door::Guest(guest) = &mut self.doors[wire] else {
            return true;
        };
        if now.saturating_sub(guest.since) > INTRODUCES || guest.tls.is_over {
            return false;
        }
        let request = match Request::next(&mut guest.tls.heard) {
            Ok(Some(request)) => request,
            Ok(None) => return true,
            Err(_) => return false,
        };
        if request.what != "GET /p/ws"
            || request.key.is_empty()
            || !same(&request.token, &self.code)
        {
            // It knows this device, so somebody pressed something else on its screen.
            told.problem = "A printer came that does not say what it should. Load the settings from the USB stick on it once more, and do not add it to Connect there.".into();
            return false;
        }
        if guest.tls.say(request.accepted().as_bytes()).is_err() {
            return false;
        }
        // One that is still there from before is so only for this device.
        for door in &mut self.doors {
            if let Door::Printer(..) = door {
                *door = Door::Shut(0);
            }
        }
        let guest = core::mem::replace(&mut self.doors[wire], Door::Shut(0));
        if let Door::Guest(guest) = guest {
            if told.there {
                self.lost(told, "");
            }
            self.doors[wire] = Door::Printer(guest, Reader::default());
        }
        (self.heard, self.pinged) = (now, now);
        told.problem.clear();
        self.order(Is::Info, "SEND_INFO", Value::Null);
        true
    }

    /// Hears what the printer says. `false` if it is gone.
    fn listens(&mut self, wire: usize, now: u64, told: &mut Told) -> bool {
        loop {
            let Door::Printer(guest, reader) = &mut self.doors[wire] else {
                return true;
            };
            // What is new is looked at before the next: a print may be over only for a moment.
            if told.is_new {
                break;
            }
            let said = match reader.next(&mut guest.tls.heard) {
                Ok(Some(said)) => said,
                Ok(None) => break,
                Err(_) => return false,
            };
            self.heard = now;
            match said {
                Message::Said(text) => self.said(&crate::json(&text), now, told),
                Message::Ping(body) => {
                    if guest.tls.say(&message(As::Pong, &[&body])).is_err() {
                        return false;
                    }
                }
                Message::Pong => {}
                Message::Close => return false,
            }
        }
        if now.saturating_sub(self.heard) > SILENT {
            return false;
        }
        let is_quiet = now.saturating_sub(self.pinged) > ASKS;
        if is_quiet {
            self.pinged = now;
        }
        let printer = self.printer();
        printer.is_none_or(|p| !is_quiet || p.tls.say(&message(As::Ping, &[])).is_ok())
    }

    // ------------------------------------------------- what it says

    fn said(&mut self, said: &Value, now: u64, told: &mut Told) {
        if said["transfer"] == "inline" {
            let number = |key: &str| said[key].as_u64().and_then(|n| u32::try_from(n).ok());
            if let Some(sending) = &mut self.sending
                && let (Some(id), Some(from), Some(to)) =
                    (number("file_id"), number("start"), number("end"))
                && from <= to
                && to < sending.len
            {
                (sending.asked, sending.since) = (Some((id, from, to)), now);
            }
            return;
        }
        self.see(said, told);
        let Some(event) = said["event"].as_str() else {
            self.settle(told);
            return;
        };
        let data = &said["data"];
        // Whatever else it says, these are about it all.
        match event {
            "INFO" => {
                self.is_informed(data);
                told.places = tools(&data["tools"]);
                self.maps = told.places.len() > 1;
            }
            "STATE_CHANGED" => {
                let text = |key: &str| data[key].as_str().unwrap_or("").trim();
                let words = [text("title"), text("text")].join(" ");
                self.dialog = words.trim().chars().take(200).collect();
            }
            "TRANSFER_FINISHED" if self.sending.as_ref().is_some_and(|s| s.told) => {
                self.is_there();
            }
            "TRANSFER_ABORTED" | "TRANSFER_STOPPED"
                if self.sending.as_ref().is_some_and(|s| s.told) =>
            {
                let why = match said["machine_reason"].as_str() {
                    Some("STORAGE_FAILURE") => {
                        "The printer cannot write the file. Look at its USB stick: is it full?"
                    }
                    _ => "The printer did not take the file.",
                };
                self.fails(told, why.into());
            }
            _ => {}
        }
        let about = said["command_id"].as_u64();
        if let Some((id, is, _)) = self.asked
            && about == Some(id.into())
            // The rest of that comes when it is done.
            && event != "ACCEPTED"
        {
            self.asked = None;
            let why = said["reason"].as_str().unwrap_or("");
            let failed = matches!(event, "REJECTED" | "FAILED").then(|| match why {
                "" => "The printer does not do that now.".to_string(),
                why => format!("The printer says: {why}."),
            });
            self.answered(is, failed, said, now, told);
        }
        self.settle(told);
    }

    fn is_informed(&mut self, data: &Value) {
        let places = data["storages"].as_array().map_or(&[][..], Vec::as_slice);
        let writes = |place: &&Value| place["read_only"] != true;
        let of = |kind: &str| places.iter().filter(writes).find(|p| p["type"] == kind);
        // The stick is the larger one, and goes from printer to printer.
        let place = of("USB").or_else(|| of("LOCAL"));
        let place = place.and_then(|place| place["mountpoint"].as_str());
        self.storage = place.map(Into::into);
        self.informed = true;
    }

    fn answered(
        &mut self,
        is: Is,
        failed: Option<String>,
        said: &Value,
        now: u64,
        told: &mut Told,
    ) {
        match (is, failed) {
            (Is::Job(id), None) => {
                let data = &said["data"];
                // Of one that is over it only says how it ended.
                match data["state"].as_str() {
                    Some(how @ ("FIN_OK" | "FIN_STOPPED")) => {
                        let how = if how == "FIN_OK" {
                            "FINISHED"
                        } else {
                            "STOPPED"
                        };
                        (self.state, self.state_job) = (how.into(), Some(id));
                    }
                    _ => self.is_called(id, data),
                }
            }
            // It has forgotten that one.
            (Is::Job(id), Some(_)) => {
                if self.job.as_ref().is_none_or(|job| job.id == id) {
                    self.job = Some(Job {
                        id,
                        name: String::new(),
                    });
                    self.state_job = Some(id);
                }
            }
            (Is::Fetch, None) => {}
            (Is::Fetch, Some(why)) => {
                let name = match &mut self.sending {
                    Some(sending) if said["machine_reason"] == "FILE_EXISTS" && !sending.again => {
                        (sending.again, sending.told, sending.since) = (true, false, now);
                        sending.name.clone()
                    }
                    _ => return self.fails(told, why),
                };
                let path = self.path(&name);
                self.order(Is::Delete, "DELETE_FILE", json!({"path": path}));
            }
            // If it is not gone, that shows when the next is to be fetched.
            (Is::Delete | Is::Info, _) => {}
            (Is::Print, None) => {
                told.taken = Some(Ok(()));
                if let Some(id) = job_id(said) {
                    self.is_called(id, &said["data"]);
                }
            }
            (Is::Print, Some(why)) => told.taken = Some(Err(why)),
            (Is::Else, failed) => self.refused = failed.unwrap_or_default(),
        }
    }

    fn is_called(&mut self, id: u32, data: &Value) {
        let text = |key: &str| data[key].as_str().filter(|text| !text.is_empty());
        let name = stem(text("display_name").or(text("path")).unwrap_or(""));
        self.job = Some(Job { id, name });
    }

    /// The file is there. It is to be printed, with the tools that have its filaments.
    fn is_there(&mut self) {
        let Some(sending) = self.sending.take() else {
            return;
        };
        let mut kwargs = json!({"path": self.path(&sending.name)});
        if let Some(feeds) = self.feeds.take().filter(|_| self.maps) {
            // Both are counted from 1.
            let tool = |no: u8| {
                let place = feeds.from[usize::from(no)] + 1;
                ((no + 1).to_string(), json!([place]))
            };
            let tools: serde_json::Map<_, _> = sending.which.all().map(tool).collect();
            kwargs["tool_mapping"] = Value::Object(tools);
        }
        self.order(Is::Print, "START_PRINT", kwargs);
    }

    /// Reads whatever it says about how it stands.
    fn see(&mut self, said: &Value, told: &mut Told) {
        if let Some(state) = said["state"].as_str() {
            // What it asks is over with the state that it asked in.
            if state != self.state && said["event"].is_null() && state != "ATTENTION" {
                self.dialog.clear();
            }
            self.state = state.into();
            self.state_job = job_id(said);
        }
        let seen = &mut told.seen;
        let number = |of: &Value, key: &str| of[key].as_f64().map(|n| n as f32);
        let set = |to: &mut f32, value: Option<f32>| *to = value.unwrap_or(*to);
        set(&mut seen.heat[1], number(said, "temp_bed"));
        set(&mut seen.want[1], number(said, "target_bed"));
        set(&mut seen.heat[0], number(said, "temp_nozzle"));
        set(&mut seen.want[0], number(said, "target_nozzle"));
        // The one that is in use, or the first if there is none.
        if said["event"].is_null()
            && let Some(tools) = said["tools"].as_object()
        {
            let mut active = tools.iter().filter(|(_, tool)| tool["active"] == true);
            // Behind the only head there may be a changer with several.
            let last = active.next_back().and_then(|(id, _)| id.bytes().last());
            seen.feed = last.map_or(seen.feed, |digit| digit.wrapping_sub(b'0') % 10);
        }
        if said["event"].is_null()
            && let Some(tools) = said["tools"].as_object()
            && let Some(tool) = tools
                .values()
                .find(|tool| tool["active"] == true)
                .or_else(|| tools.values().find(|tool| tool.is_object()))
        {
            set(&mut seen.heat[0], number(tool, "nozzle_temp"));
            // Off is nothing here.
            seen.want[0] = number(tool, "nozzle_target_temp").unwrap_or(0.0);
        }
        if let Some(speed) = number(said, "speed") {
            seen.speed = speed / 100.0;
        }
        if let Some(progress) = number(said, "progress") {
            seen.share = (progress / 100.0).clamp(0.0, 1.0);
            let left = number(said, "time_remaining");
            seen.minutes_left = left.map(|seconds| (seconds / 60.0 + 0.5) as u16);
        }
    }

    /// Makes of its state what that means for a job, once it is known which one that is.
    fn settle(&mut self, told: &mut Told) {
        if !self.informed || self.state.is_empty() {
            return;
        }
        let at_work = |told: &Told| told.known && told.seen.doing.is_at_work();
        let asks = |this: &Self| {
            let waits = this.orders.iter().map(|order| order.is);
            let all = waits.chain(this.asked.map(|(_, is, _)| is));
            all.into_iter().any(|is| matches!(is, Is::Job(_)))
        };
        let known = self.job.clone().unwrap_or_default();
        let doing = match (self.state.as_str(), self.state_job) {
            (_, Some(id)) if self.job.is_none() || known.id != id => {
                if !asks(self) {
                    self.order(Is::Job(id), "SEND_JOB_INFO", json!({"job_id": id}));
                }
                return;
            }
            ("PRINTING", _) => Doing::Prints,
            ("PAUSED", _) | ("ATTENTION", Some(_)) => Doing::Waits,
            // It parks its head, or takes the bed down.
            ("BUSY", Some(_)) => Doing::Prints,
            ("FINISHED", _) => Doing::Done,
            ("STOPPED", _) => Doing::Cancelled,
            ("ERROR", _) => Doing::Stopped,
            // It is not said there which print is over, but it knows how the last ones ended.
            ("IDLE" | "READY" | "BUSY" | "ATTENTION", None)
                if at_work(told) && !told.seen.name.is_empty() && !known.name.is_empty() =>
            {
                if !asks(self) {
                    let id = known.id;
                    self.order(Is::Job(id), "SEND_JOB_INFO", json!({"job_id": id}));
                }
                return;
            }
            // It does something of its own, and takes no job meanwhile.
            ("BUSY" | "ATTENTION", None) => Doing::Waits,
            _ => Doing::Nothing,
        };
        let seen = &mut told.seen;
        seen.doing = doing;
        seen.name = match self.state.as_str() {
            "BUSY" | "ATTENTION" if self.state_job.is_none() => String::new(),
            _ => known.name,
        };
        seen.says = match (doing, self.dialog.as_str()) {
            (_, "") => self.refused.clone(),
            (_, dialog) => dialog.into(),
        };
        (told.there, told.is_new, told.known) = (true, true, true);
        told.problem.clear();
    }

    // -------------------------------------------- what it is told

    fn speak(&mut self, now: u64, told: &mut Told) {
        if self.printer().is_none() {
            return;
        }
        if let Some((_, is, since)) = self.asked {
            if now.saturating_sub(since) < ANSWERS {
                return;
            }
            self.asked = None;
            let why = "The printer does not answer to that.".to_string();
            match is {
                Is::Fetch => self.fails(told, why),
                Is::Print => told.taken = Some(Err(why)),
                _ => {}
            }
        }
        if self.orders.is_empty()
            && self.informed
            && self.sending.as_ref().is_some_and(|sending| !sending.told)
        {
            self.fetch(now, told);
        }
        let Some(order) = self.orders.pop_front() else {
            return;
        };
        self.number = self.number.wrapping_add(1);
        let head = format!("{}{:08X}", order.kind, self.number);
        self.asked = Some((self.number, order.is, now));
        let bytes = message(As::Text, &[head.as_bytes(), order.body.as_bytes()]);
        if let Some(printer) = self.printer() {
            // If that does not go, the connection is over, and that is seen.
            let _ = printer.tls.say(&bytes);
        }
    }

    fn fetch(&mut self, now: u64, told: &mut Told) {
        if self.storage.is_none() {
            let why = "The printer has no place for the file. Put a USB stick into it.";
            return self.fails(told, why.into());
        }
        let Some(sending) = &mut self.sending else {
            return;
        };
        (sending.told, sending.since) = (true, now);
        let (name, len) = (sending.name.clone(), sending.len);
        let kwargs = json!({
            "path": self.path(&name), "orig_size": len, "team_id": 1, "hash": "printspool",
        });
        self.order(Is::Fetch, "START_INLINE_DOWNLOAD", kwargs);
    }
}

/// Its tools, or the places in the changer behind its only one, and what it says is in them. They
/// are called `0` to `7`, or `0.0` to `0.4`.
fn tools(said: &Value) -> Vec<SpotPlace> {
    let all = said.as_object().into_iter().flatten();
    let all: Vec<_> = all.filter(|(_, tool)| tool.is_object()).collect();
    let changes = all.iter().any(|(id, _)| id.contains('.'));
    let its = all.iter().filter(|(id, _)| id.contains('.') == changes);
    let its: Vec<_> = its
        .filter_map(|(id, tool)| Some((id.bytes().last()?.checked_sub(b'0')?, *tool)))
        .filter(|(at, _)| *at < 10)
        .collect();
    let count = its.iter().map(|(at, _)| at + 1).max().unwrap_or(1);
    let mut places = SpotPlace::several(if changes { "MMU slot" } else { "Tool" }, count);
    for (at, tool) in &its {
        // An older one says nothing of that.
        let is = &tool["material_package_instance"];
        let known = tool.get("material_package_instance").is_some();
        let Some(place) = places.get_mut(usize::from(*at)).filter(|_| known) else {
            continue;
        };
        let of = &is["package"]["material"];
        let colour = of["primary_color"]["color_rgba"].as_str().unwrap_or("");
        place.holds = match is.is_object() {
            true => crate::holds(
                of["abbreviation"].as_str().unwrap_or(""),
                colour.trim_start_matches('#'),
            ),
            false => Holds::Nothing,
        };
    }
    // One that is not there now may be again.
    if count > 1 {
        places.retain(|place| its.iter().any(|(at, _)| *at == place.at));
    }
    places
}

/// Which print that is about.
fn job_id(said: &Value) -> Option<u32> {
    said["job_id"]
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
}

impl Language for Prusa {
    fn tick(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told) {
        self.attend(now, wires, told);
        self.speak(now, told);
        if let Some(sending) = &mut self.sending {
            sending.since = sending.since.max(1);
            if sending.told && now.saturating_sub(sending.since) > MOVES {
                self.fails(told, "The file did not get there.".into());
            }
        }
    }

    fn begin(&mut self, name: &str, len: u32, feeds: Option<Feeds>) {
        self.feeds = feeds;
        self.sending = Some(Sending {
            name: name.into(),
            len,
            told: false,
            again: false,
            asked: None,
            since: 0,
            which: Which::default(),
            ended: 0,
            edge: None,
        });
    }

    fn wants(&self, _: u32) -> (u32, usize) {
        match self.sending.as_ref().and_then(|sending| sending.asked) {
            Some((_, from, to)) => (from, self.room().min((to - from) as usize + 1)),
            None => (0, 0),
        }
    }

    fn room(&self) -> usize {
        let waits = self.doors.iter().find_map(|door| match door {
            Door::Printer(guest, _) => Some(guest.tls.out.len()),
            _ => None,
        });
        waits.map_or(0, |waits| WAITING.saturating_sub(waits).min(PIECE))
    }

    fn feed(&mut self, at: u32, bytes: &[u8]) {
        let Some(sending) = &mut self.sending else {
            return;
        };
        let Some((id, from, to)) = sending.asked.filter(|(_, from, _)| *from == at) else {
            return;
        };
        let next = from + bytes.len() as u32;
        sending.asked = (next <= to).then_some((id, next, to));
        // Its end came first: that may begin in the middle of a line.
        if at != sending.ended {
            if at > sending.ended {
                let first = &bytes[..bytes.len().min(EDGE)];
                sending.edge = Some((at, first.to_vec()));
            }
            sending.which.forget();
        }
        sending.which.look(bytes);
        sending.ended = next;
        if let Some((_, first)) = sending.edge.take_if(|(edge, _)| *edge == next) {
            sending.which.look(&first);
        }
        let head = format!("T{id:08X}");
        let piece = message(As::Bytes, &[head.as_bytes(), bytes]);
        if let Some(printer) = self.printer() {
            // If that does not go, the connection is over, and that is seen.
            let _ = printer.tls.say(&piece);
        }
    }

    fn abandon(&mut self) {
        if self.sending.take().is_some_and(|sending| sending.told) {
            self.order(Is::Else, "STOP_TRANSFER", Value::Null);
        }
        self.orders
            .retain(|order| !matches!(order.is, Is::Fetch | Is::Print | Is::Delete));
    }

    fn say(&mut self, what: Command) -> bool {
        match what {
            Command::Pause => self.order(Is::Else, "PAUSE_PRINT", Value::Null),
            Command::Resume => self.order(Is::Else, "RESUME_PRINT", Value::Null),
            Command::Cancel | Command::Stop => self.order(Is::Else, "STOP_PRINT", Value::Null),
            Command::Clear => self.order(Is::Else, "RESET_PRINTER", Value::Null),
            Command::Heat(which, to) => {
                self.gcode(format!("{} S{to:.0}", ["M104", "M140"][which.min(1)]));
            }
            Command::Speed(share) => self.gcode(format!("M220 S{:.0}", share * 100.0)),
            _ => return false,
        }
        true
    }
}
