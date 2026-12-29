// SPDX-License-Identifier: AGPL-3.0-or-later

//! Printers that keep their maker's firmware, as machines of the queue: a [`Relay`] is the
//! [`Drive`] of one. It sends a job's file to the printer the way the printer's maker lets
//! others do that, says when to print it, and says how that goes. Everything else is the
//! printer's: how it moves, how it heats, and what it does when something is wrong.
//!
//! There are three languages: `moonraker`, what Bambu Lab's printers let others say in
//! Developer Mode (`bambu`), and what Prusa's say to a server of their owner's (`prusa`). No I/O: whoever has a network gives it [`Wires`].
//! `docs/relay.md` says what this is for, and what it does not protect from.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod bambu;
mod ftp;
mod http;
mod link;
mod moonraker;
mod mqtt;
mod pack;
mod prusa;
#[cfg(feature = "std")]
pub mod sockets;
pub mod tls;
mod ws;

use alloc::string::String;
use alloc::vec::Vec;

use hs_cnc::{Command, Ended, Fault, Feeds, Kind, Reason, Refusal, State, Status, Trouble};
use hs_shop::{Beyond, Drive, Holds, Material, Reach, Speaks, SpotPlace, Way};
pub use tls::Random;

/// How many connections a printer takes at most. They are numbered from 0.
pub const WIRES: usize = 3;
/// The most that is sent on one at once.
pub const PIECE: usize = 4096;

/// What has come of a connection.
#[derive(Debug, PartialEq, Eq)]
pub enum News {
    /// It waits for somebody, at this address: also when that changes.
    Listening([u8; 4]),
    /// It is there.
    Connected,
    /// This came.
    Data(Vec<u8>),
    /// It is over, or never came about.
    Closed,
}

/// The connections to one printer.
pub trait Wires {
    /// Connects, giving up what there was by that number. `host`: an address or a name.
    fn open(&mut self, wire: usize, way: Way, host: &str, port: u16);
    /// Waits for one connection that a printer makes, giving up what there was by that number.
    /// Several may wait at the same port. Whoever is on the network can make it.
    fn listen(&mut self, wire: usize, port: u16);
    /// Whether there is room for another piece to send.
    fn has_room(&self, wire: usize) -> bool;
    /// Sends up to [`PIECE`] bytes. `false` if there was no room.
    fn send(&mut self, wire: usize, bytes: Vec<u8>) -> bool;
    /// Says that that was all. What the other side still says comes. `false` if there was no
    /// room to say so.
    fn end(&mut self, wire: usize) -> bool;
    /// Gives it up at once.
    fn drop(&mut self, wire: usize);
    /// The next thing that has come of it.
    fn news(&mut self, wire: usize) -> Option<News>;
}

/// What a printer says, or nothing. One in another goes only so deep: whoever is on the network
/// may say anything, and reading it takes stack for each.
fn json(bytes: &[u8]) -> serde_json::Value {
    let (mut deep, mut in_text, mut escaped) = (0, false, false);
    for byte in bytes {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            b'[' | b'{' if !in_text => deep += 1,
            b']' | b'}' if !in_text => deep -= 1,
            _ => {}
        }
        if deep > DEEPEST {
            return serde_json::Value::Null;
        }
    }
    serde_json::from_slice(bytes).unwrap_or_default()
}
const DEEPEST: i32 = 16;

/// What a printer says is in one of its places: `kind` as its maker calls it, and the colour with
/// how much shines through behind it, as `RRGGBBAA`.
fn holds(kind: &str, colour: &str) -> Holds {
    let kind = kind.trim().to_ascii_uppercase();
    if kind.is_empty() || kind == "NONE" {
        return Holds::This(Material::default());
    }
    let is_colour = colour.len() >= 6 && colour.bytes().all(|b| b.is_ascii_hexdigit());
    // Nothing of it can be seen.
    let is_clear = colour.get(6..8) == Some("00");
    let colour = match is_colour && !is_clear {
        true => alloc::format!("#{}", colour[..6].to_ascii_lowercase()),
        false => String::new(),
    };
    Holds::This(Material {
        kind,
        colour,
        finish: String::new(),
    })
}

/// What a printer does, by what it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Doing {
    #[default]
    Nothing,
    Prints,
    /// In the middle of one.
    Waits,
    Done,
    Cancelled,
    GaveUp,
    /// It has switched everything off.
    Stopped,
}

impl Doing {
    fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled | Self::GaveUp)
    }
    fn is_at_work(self) -> bool {
        matches!(self, Self::Prints | Self::Waits)
    }
}

/// What a printer says of itself.
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    doing: Doing,
    /// What the print is called that this is about.
    name: String,
    /// How far it is, from 0 to 1.
    share: f32,
    layer: u32,
    minutes_left: Option<u16>,
    heat: [f32; 2],
    want: [f32; 2],
    /// Filament that the print has taken, in millimetres, if it counts that.
    used: Option<f32>,
    speed: f32,
    /// Which of its places the filament comes from now.
    feed: u8,
    /// The number of its error, if it has numbers for them.
    error: u64,
    says: String,
}

/// What a language has to tell the rest.
#[derive(Default)]
struct Told {
    /// Of itself: the newest.
    seen: Seen,
    /// It has said so since this was last looked at.
    is_new: bool,
    there: bool,
    /// Why it cannot be reached, or what it has against this device, in words.
    problem: String,
    /// The file is there, and it is told to print it: or why not.
    taken: Option<Result<(), String>>,
    /// It was told to print the file, and does not want to.
    refused: Option<String>,
    /// It has said at least what it does.
    known: bool,
    /// This device's address, where the printer has to come to it.
    here: String,
    /// Where its filament comes from, as far as it says.
    places: Vec<SpotPlace>,
}

/// One of the languages.
trait Language: Send {
    /// Goes on with everything. `now` in milliseconds.
    fn tick(&mut self, now: u64, wires: &mut dyn Wires, told: &mut Told);
    /// A file of that name and length is about to come. When it is there, it is to be printed,
    /// with its filaments from there: without a word about it, from the only place.
    fn begin(&mut self, name: &str, len: u32, feeds: Option<Feeds>);
    /// Which bytes of it there is room for now: from where on, and how many. `sent`: how many
    /// it has been given.
    fn wants(&self, sent: u32) -> (u32, usize) {
        (sent, self.room())
    }
    /// How many there is room for, if it takes them one after the other.
    fn room(&self) -> usize;
    /// Those bytes, or the first of them.
    fn feed(&mut self, at: u32, bytes: &[u8]);
    /// It is not to come after all.
    fn abandon(&mut self);
    /// Something else: `false` if there is no way to say that.
    fn say(&mut self, what: Command) -> bool;
}

/// Where the job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// There is none.
    None,
    /// So many bytes of its file are on their way.
    Sending(u32),
    /// The printer has been told to print it, or soon will be: since then, and whether it said
    /// already that one of that name is over. That is from another time.
    Asked(u64, bool),
    /// It prints.
    Begun,
    /// Nobody knows: this device was off.
    Lost,
}

/// How long a printer has to begin with what it is told to print, in milliseconds.
const BEGINS: u64 = 5 * 60_000;
/// How long it has to do as it is told otherwise.
const OBEYS: u64 = 60_000;

/// A printer that keeps its own firmware.
pub struct Relay {
    language: Option<alloc::boxed::Box<dyn Language>>,
    reach: Option<Reach>,
    makers: &'static [u8],
    random: Random,
    told: Told,
    now: u64,
    name: String,
    filament: f32,
    feeds: Option<Feeds>,
    len: u32,
    /// How far the last one got.
    got: u32,
    phase: Phase,
    ended: Option<Ended>,
    /// What it was told and has not done yet: to pause, to go on or to give up.
    asked: Option<(State, u64)>,
    /// Filament of the jobs before.
    fed: f32,
    beyond: Beyond,
}

impl Relay {
    /// One of which nobody has said yet where it is.
    pub fn new(random: Random) -> Self {
        Self {
            language: None,
            reach: None,
            makers: tls::BAMBU,
            random,
            told: Told::default(),
            now: 0,
            name: String::new(),
            filament: 0.0,
            feeds: None,
            len: 0,
            got: 0,
            phase: Phase::None,
            ended: None,
            asked: None,
            fed: 0.0,
            beyond: Beyond {
                never: true,
                ..Beyond::default()
            },
        }
    }

    /// Whom to believe in place of Bambu Lab, for tests.
    #[must_use]
    pub fn believing(mut self, makers: &'static [u8]) -> Self {
        self.makers = makers;
        self
    }

    /// Goes on with everything. Call it often, before and after the shop has had its turn.
    pub fn tick(&mut self, now: u64, wires: &mut dyn Wires) {
        self.now = now;
        let Some(language) = &mut self.language else {
            return;
        };
        language.tick(now, wires, &mut self.told);
        self.judge();
        let told = &self.told;
        let ours = self.is_ours();
        self.beyond.there = told.there;
        self.beyond.never &= !told.there;
        self.beyond.sent = match self.phase {
            Phase::Sending(at) => Some(at),
            _ => None,
        };
        self.beyond.busy = told.seen.doing.is_at_work() && !(ours && self.phase != Phase::None);
        let says = match told.there {
            true => &told.seen.says,
            false => &told.problem,
        };
        if self.beyond.places != told.places {
            self.beyond.places.clone_from(&told.places);
        }
        if self.beyond.says != *says {
            self.beyond.says.clone_from(says);
        }
        // Once the printer has found it, nobody needs that any more.
        let here = if told.there { "" } else { &told.here };
        if self.beyond.here != here {
            self.beyond.here = here.into();
        }
    }

    /// Whether what the printer says is about this job.
    fn is_ours(&self) -> bool {
        !self.name.is_empty() && self.told.seen.name == self.name
    }

    fn judge(&mut self) {
        if let Some(taken) = self.told.taken.take()
            && let Phase::Sending(_) = self.phase
        {
            match taken {
                Ok(()) => {
                    let old = self.is_ours() && self.told.seen.doing.is_over();
                    self.phase = Phase::Asked(self.now, old);
                }
                Err(why) => return self.over(Ended::Failed(Trouble::Itself, 0), &why),
            }
        }
        if let Some(why) = self.told.refused.take()
            && let Phase::Asked(..) = self.phase
        {
            return self.over(Ended::Failed(Trouble::Itself, 0), &why);
        }
        if self.asked.is_some_and(|(_, at)| self.now - at > OBEYS) {
            self.asked = None;
        }
        if !core::mem::take(&mut self.told.is_new) {
            if let Phase::Asked(since, _) = self.phase
                && self.now.saturating_sub(since) > BEGINS
            {
                self.over(
                    Ended::Failed(Trouble::Itself, 0),
                    "It did not begin with it.",
                );
            }
            return;
        }
        let (doing, ours) = (self.told.seen.doing, self.is_ours());
        match self.phase {
            Phase::None | Phase::Sending(_) => return,
            Phase::Asked(since, old) => {
                if ours && doing.is_at_work() || ours && doing.is_over() && !old {
                    self.phase = Phase::Begun;
                } else if doing == Doing::Stopped {
                    return self.gave_up();
                } else {
                    if self.now.saturating_sub(since) > BEGINS {
                        self.over(
                            Ended::Failed(Trouble::Itself, 0),
                            "It did not begin with it.",
                        );
                    }
                    return;
                }
            }
            Phase::Lost if ours => self.phase = Phase::Begun,
            Phase::Lost => {
                return self.over(
                    Ended::Failed(Trouble::Itself, 0),
                    "The relay was off meanwhile, and the printer does not say how it came out.",
                );
            }
            Phase::Begun => {}
        }
        if !ours {
            // Somebody has started something else on its own screen, or it was switched off.
            let why = "It was given up at the printer.";
            return self.over(Ended::Failed(Trouble::Itself, 0), why);
        }
        match (doing, &self.asked) {
            (Doing::Done, _) => {
                self.told.seen.share = 1.0;
                self.over(Ended::Done, "");
            }
            (Doing::Cancelled, _) | (Doing::GaveUp, Some((State::Cancelling, _))) => {
                self.over(Ended::Cancelled, "");
            }
            (Doing::GaveUp | Doing::Stopped, _) => self.gave_up(),
            (Doing::Nothing, _) => {
                let why = "It was given up at the printer.";
                self.over(Ended::Failed(Trouble::Itself, 0), why);
            }
            (Doing::Waits, Some((State::Pausing, _)))
            | (Doing::Prints, Some((State::Resuming, _))) => self.asked = None,
            _ => {}
        }
    }

    fn gave_up(&mut self) {
        let says = core::mem::take(&mut self.told.seen.says);
        self.over(Ended::Failed(Trouble::Itself, 0), &says);
        self.told.seen.says = says;
    }

    fn over(&mut self, ended: Ended, says: &str) {
        self.fed += self.used();
        self.got = self.at();
        (self.phase, self.asked, self.ended) = (Phase::None, None, Some(ended));
        self.beyond.why = says.into();
    }

    /// How far in its file the job is, or got.
    fn at(&self) -> u32 {
        match self.phase {
            Phase::Begun => (f64::from(self.told.seen.share) * f64::from(self.len)) as u32,
            Phase::None => self.got,
            _ => 0,
        }
    }

    /// Filament that the job has taken.
    fn used(&self) -> f32 {
        match self.phase {
            Phase::Begun => {
                let seen = &self.told.seen;
                seen.used.unwrap_or(seen.share * self.filament)
            }
            _ => 0.0,
        }
    }

    fn state(&self) -> State {
        if let Some((state, _)) = self.asked {
            return state;
        }
        match (self.told.seen.doing, self.phase) {
            (Doing::Stopped, _) => State::Stopped(Fault::Pressed),
            (_, Phase::None) => State::Idle,
            (Doing::Waits, Phase::Begun) => State::Waiting(Reason::Asked),
            _ => State::Running,
        }
    }
}

impl Drive for Relay {
    fn status(&self) -> Status {
        let seen = &self.told.seen;
        let begun = self.phase == Phase::Begun;
        let used = self.used();
        Status {
            state: self.state(),
            job: self.phase != Phase::None,
            ended: self.ended,
            at: self.at(),
            len: self.len,
            layer: if begun { seen.layer } else { 0 },
            laying: if begun { seen.layer } else { 0 },
            minutes_left: seen.minutes_left.filter(|_| begun),
            heat: seen.heat,
            heat_target: seen.want,
            heating: self.phase != Phase::None && !begun
                || begun && (0..2).any(|i| seen.heat[i] < seen.want[i] - 5.0),
            speed: if seen.speed > 0.0 { seen.speed } else { 1.0 },
            used,
            feed: seen.feed,
            fed: self.fed + used,
            ..Status::at_rest(Kind::Printer)
        }
    }

    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        let there = self.told.there;
        let state = self.state();
        let Some(language) = &mut self.language else {
            return Err(Refusal::Busy);
        };
        let mut say = |what| match there && language.say(what) {
            true => Ok(()),
            false => Err(Refusal::CannotDo),
        };
        match command {
            Command::Take(Kind::Printer) => Ok(()),
            Command::Feeds(feeds) => {
                self.feeds = Some(feeds);
                Ok(())
            }
            Command::Start(len) => {
                let feeds = self.feeds.take();
                let free = there && state == State::Idle && !self.told.seen.doing.is_at_work();
                if !free || self.name.is_empty() {
                    return Err(Refusal::Busy);
                }
                language.begin(&self.name, len, feeds);
                (self.len, self.phase, self.ended) = (len, Phase::Sending(0), None);
                (self.told.taken, self.told.refused) = (None, None);
                Ok(())
            }
            Command::Pause if state == State::Running && self.phase == Phase::Begun => {
                say(Command::Pause)?;
                self.asked = Some((State::Pausing, self.now));
                Ok(())
            }
            Command::Resume if matches!(state, State::Waiting(_)) => {
                say(Command::Resume)?;
                self.asked = Some((State::Resuming, self.now));
                Ok(())
            }
            Command::Cancel => match self.phase {
                Phase::None => Err(Refusal::Nothing),
                Phase::Sending(_) => {
                    language.abandon();
                    self.over(Ended::Cancelled, "");
                    Ok(())
                }
                // Whoever says so has given it up, whatever the printer does.
                _ if !there => {
                    self.over(Ended::Cancelled, "");
                    Ok(())
                }
                _ => {
                    say(Command::Cancel)?;
                    self.asked = Some((State::Cancelling, self.now));
                    Ok(())
                }
            },
            Command::Stop => {
                if let Phase::Sending(_) = self.phase {
                    language.abandon();
                    self.over(Ended::Cancelled, "");
                    return Ok(());
                }
                say(Command::Stop)?;
                if self.phase != Phase::None {
                    self.asked = Some((State::Cancelling, self.now));
                }
                Ok(())
            }
            Command::Clear if matches!(state, State::Stopped(_)) => say(Command::Clear),
            Command::Heat(..) if self.phase == Phase::None && !self.beyond.busy => say(command),
            Command::Speed(_) if self.phase == Phase::Begun => say(command),
            Command::Pause | Command::Resume | Command::Heat(..) | Command::Speed(_) => {
                Err(Refusal::Busy)
            }
            _ => Err(Refusal::CannotDo),
        }
    }

    fn wants(&self) -> Option<(u32, usize)> {
        let Phase::Sending(sent) = self.phase else {
            return None;
        };
        let (at, room) = self.language.as_ref()?.wants(sent);
        let room = room.min(self.len.saturating_sub(at) as usize);
        (room > 0).then_some((at, room))
    }

    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        match (self.phase, &mut self.language) {
            (Phase::Sending(sent), Some(language)) if language.wants(sent).0 == at => {
                language.feed(at, bytes);
                // One that lost its place wants some of it twice.
                let sent = sent + bytes.len() as u32;
                self.phase = Phase::Sending(sent.min(self.len));
                bytes.len()
            }
            _ => 0,
        }
    }

    fn reach(&mut self, to: &Reach) -> bool {
        if self.reach.as_ref() == Some(to) {
            return true;
        }
        self.language = Some(match to.speaks {
            Speaks::Moonraker => alloc::boxed::Box::new(moonraker::Moonraker::new(to)),
            Speaks::Bambu => {
                alloc::boxed::Box::new(bambu::Bambu::new(to, self.makers, self.random))
            }
            Speaks::Prusa => alloc::boxed::Box::new(prusa::Prusa::new(to, self.random)),
        });
        self.reach = Some(to.clone());
        self.told = Told::default();
        self.beyond.there = false;
        // The file has to go to where the printer is now.
        if let Phase::Sending(_) = self.phase {
            self.over(Ended::Cancelled, "");
        }
        true
    }

    fn called(&mut self, name: &str, filament: f32) {
        (self.name, self.filament) = (name.into(), filament);
    }

    fn find_again(&mut self, len: u32) {
        (self.len, self.phase, self.ended) = (len, Phase::Lost, None);
        // What it has said already is as good as what it says next.
        self.told.is_new = self.told.there;
    }

    fn beyond(&self) -> Option<&Beyond> {
        self.reach.is_some().then_some(&self.beyond)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_goes_only_so_deep() {
        let nested = |deep: usize| ["[".repeat(deep), "]".repeat(deep)].concat();
        assert!(json(nested(16).as_bytes()).is_array());
        assert!(json(nested(17).as_bytes()).is_null());
        assert!(json(nested(100_000).as_bytes()).is_null());
        let text = format!(r#"{{"a": "\\\"{}"}}"#, "[".repeat(40));
        assert_eq!(json(text.as_bytes())["a"].as_str().map(str::len), Some(42));
        assert!(json(b"nonsense").is_null());
    }
    use alloc::format;
}
