// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several devices, one queue.
//!
//! Every package stays with the device it was added on, its *home*, with its
//! files. That one alone hands out its parts and counts what is made, so a part is
//! never begun twice, however devices come and go, and there is nothing to vote
//! on. What makes it one queue is that a machine with nothing to do asks every
//! device of the group what there is for it, and takes the first in the order of
//! all of them. `docs/shop.md`, "Printers with a device each".
//!
//! Devices talk through `hs_device`, which sees to who is of the group, seals what
//! they say, and may lose it.

use crate::keep::{In, Out};
use crate::queue::{HERE, Job, Member, Which};
use crate::shop::{Drive, Files, Keeps, Shop, Station, View, Work};
use crate::talk::{Heard, Talk};
use crate::{Can, Fit, Material, Shape};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::Kind;

/// Kinds of packets besides questions and answers.
const HELLO: u8 = 3;
const EVENT: u8 = 4;

/// Kinds of questions.
const PASSED_ON: u8 = 0;
const WHAT_FOR: u8 = 1;
const TAKE: u8 = 2;
const READ: u8 = 3;
const ENDED: u8 = 4;

/// Milliseconds between looking whether there is anything to say.
const LOOK_EVERY: u32 = 20;
/// Milliseconds between hellos: when nothing changes, and at the least.
const HELLO_EVERY: (u32, u32) = (5000, 300);
/// A device not heard from for this long is not there.
const GONE: u32 = 16_000;
/// How long what a device has for a machine holds, if nothing says otherwise.
const OFFER_FOR: u32 = 15_000;
/// How long a part may be out with a device that does not know of it.
const UNKNOWN_FOR: u32 = 20_000;
/// How long a file may not come on before it is given up.
const FETCH_FOR: u32 = 30_000;
/// How long to leave a device alone whose file did not work out.
const AVOID_FOR: u32 = 60_000;
/// Bytes of a file asked for at once, and how many such questions at a time.
const BLOCK: (u32, usize) = (4096, 4);
/// How long the app's look at another device lasts.
const WATCH_FOR: u32 = 60_000;
/// Between two packages in the order.
pub(crate) const RANK: i32 = 1024;

/// What something is called, for a machine that makes it for another device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// The package.
    pub package: String,
    /// The part.
    pub part: String,
    /// How long it takes.
    pub seconds: u32,
}

/// Something in a queue that a machine could make.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub(crate) rank: i32,
    /// [`Fit::Ready`], or what it would have to have loaded.
    pub(crate) fit: Fit,
    /// `file` is the number its home has for it.
    pub(crate) job: Job,
    pub(crate) len: u32,
    pub(crate) file_name: String,
    pub(crate) names: Names,
}

/// What another device has for a machine of this one.
#[derive(Clone, Debug)]
pub(crate) struct Offer {
    home: Member,
    /// What the home was at when it was asked.
    revision: u32,
    at: u32,
    /// `None`: nothing.
    pub(crate) what: Option<Candidate>,
}

/// A file on its way here from another device.
#[derive(Clone, Debug)]
struct Fetch {
    /// Its number at its home.
    file: u32,
    /// Up to where it has been asked for.
    asked: u32,
    /// Pieces that came before those in front of them.
    early: Vec<(u32, Vec<u8>)>,
    /// When it last came on.
    since: u32,
}

/// What a machine has to do with other devices' queues.
#[derive(Clone, Debug, Default)]
pub(crate) struct Seat {
    /// Its own number, which stays when others go.
    no: u32,
    /// Whether it could take something: see `Shop::tick`.
    pub(crate) free: bool,
    /// How it described itself when it last asked.
    described: Vec<u8>,
    pub(crate) offers: Vec<Offer>,
    /// It has asked for this and waits for the answer.
    pub(crate) taking: Option<Candidate>,
    /// The file it waits for.
    fetch: Option<Fetch>,
    /// Devices to leave alone until then.
    avoid: Vec<(Member, u32)>,
}

impl Seat {
    /// Whether the file is still on its way.
    pub(crate) fn is_fetching(&self) -> bool {
        self.fetch.is_some()
    }
}

/// What a question was about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum About {
    /// A request of the app, under this number.
    PassedOn(u32),
    /// What there is for a machine.
    WhatFor(u32),
    /// Taking it.
    Take(u32, u32),
    /// A piece of a file for a machine.
    Read(u32, u32, u32),
    /// Saying how something came out.
    Ended(u32),
}

/// A machine of another device, as that one describes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OtherStation {
    i: u8,
    pub(crate) name: String,
    can: Can,
    loaded: Option<Material>,
    resting: bool,
    /// The material being put on.
    changing: Option<Material>,
    /// It asks for material for this part of this device's queue.
    asks: Option<(Member, u32)>,
}

/// Another device of the group.
#[derive(Clone, Debug)]
pub(crate) struct Other {
    pub(crate) id: Member,
    /// Whether the device core can reach it.
    up: bool,
    heard: Option<u32>,
    pub(crate) revision: u32,
    ranks: (i32, i32),
    /// Whether anything is open in its queue.
    open: bool,
    pub(crate) stations: Vec<OtherStation>,
}

/// A part that a machine of another device makes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lent {
    pub(crate) to: Which,
    pub(crate) token: u32,
    pub(crate) job: Job,
    /// The machine's name.
    pub(crate) name: String,
    since: u32,
}

/// How something came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Well.
    Made,
    /// It has to be made again.
    Again,
    /// Something went wrong: a person has to say that it may be made again.
    Held,
}

impl Outcome {
    pub(crate) fn read(byte: u8) -> Self {
        match byte {
            0 => Self::Made,
            1 => Self::Again,
            _ => Self::Held,
        }
    }
}

impl Lent {
    /// One that was kept, with its token in the job.
    pub(crate) fn new(to: Which, kept: Job, name: String) -> Self {
        Self {
            to,
            token: kept.token,
            job: Job { token: 0, ..kept },
            name,
            since: 0,
        }
    }
}

/// Something another device has yet to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owed {
    pub(crate) home: Member,
    pub(crate) token: u32,
    pub(crate) outcome: Outcome,
}

/// The answers to requests passed on.
type Tickets = Vec<(u32, u32, Option<Vec<u8>>)>;

#[derive(Clone, Debug)]
pub(crate) struct Group {
    /// This device.
    pub(crate) me: Member,
    pub(crate) others: Vec<Other>,
    talk: Talk<About>,
    pub(crate) now: u32,
    looked: u32,
    /// Goes up when something about the others changes that the app shows. Not part of
    /// this device's own revision, or devices would keep telling each other of it.
    pub(crate) view: u32,
    /// When this device said hello last, and what it was at.
    hello: Option<(u32, u32)>,
    pub(crate) lent: Vec<Lent>,
    pub(crate) owed: Vec<Owed>,
    /// Devices whose app looks at this one, and until when.
    watched: Vec<(Member, u32)>,
    /// What others' machines say, for the app.
    events: VecDeque<Vec<u8>>,
    tickets: Tickets,
    next: u32,
    /// Machines told that they would have to load something for a part.
    prompted: Vec<(Which, u32, u32)>,
    /// The last file copied here, kept in case the next is the same.
    pub(crate) copy: Option<u32>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            me: HERE,
            others: Vec::new(),
            talk: Talk::new(0),
            now: 0,
            looked: 0,
            view: 0,
            hello: None,
            lent: Vec::new(),
            owed: Vec::new(),
            watched: Vec::new(),
            events: VecDeque::new(),
            tickets: Vec::new(),
            next: 0,
            prompted: Vec::new(),
            copy: None,
        }
    }
}

impl Group {
    /// Whether a device has been heard from lately.
    pub(crate) fn is_there(&self, id: Member) -> bool {
        self.others
            .iter()
            .any(|other| other.id == id && self.is_present(other))
    }

    pub(crate) fn is_present(&self, other: &Other) -> bool {
        other.up
            && other
                .heard
                .is_some_and(|at| self.now.wrapping_sub(at) < GONE)
    }

    /// The device as others name it.
    pub(crate) fn absolute(&self, id: Member) -> Member {
        if id == HERE { self.me } else { id }
    }

    /// The device as this one names it.
    pub(crate) fn relative(&self, id: Member) -> Member {
        if id == self.me { HERE } else { id }
    }

    /// The other devices' machines that count for this queue.
    pub(crate) fn views(&self, present: bool) -> impl Iterator<Item = View<'_>> {
        self.others
            .iter()
            .filter(move |other| !present || self.is_present(other))
            .flat_map(|other| {
                other.stations.iter().map(|s| View {
                    which: Which {
                        device: other.id,
                        i: s.i,
                    },
                    can: &s.can,
                    loaded: s.loaded.as_ref(),
                    resting: s.resting,
                    changing: s.changing.as_ref(),
                    asks: s
                        .asks
                        .filter(|(home, _)| *home == self.me)
                        .map(|(_, part)| part)
                        .or_else(|| self.prompted_for(other.id, s.i)),
                })
            })
    }

    fn prompted_for(&self, device: Member, i: u8) -> Option<u32> {
        let which = Which { device, i };
        self.prompted
            .iter()
            .find(|(to, _, at)| *to == which && self.now.wrapping_sub(*at) < OFFER_FOR)
            .map(|(_, part, _)| *part)
    }

    /// A number for a seat or a ticket.
    fn number(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1);
        self.next
    }
}

/// `asks`: with what it asks for, which means nothing to whom it asks.
fn write_station(out: &mut Out, i: usize, station: &Station, group: &Group, asks: bool) {
    let can = &station.config.can;
    out.u8(i as u8);
    out.text(&station.config.name);
    out.u8(u8::from(can.kind == Kind::Mill));
    out.text(&can.model);
    for value in can.min.iter().chain(&can.max).chain(&can.heat) {
        out.f32(*value);
    }
    let (shape, size) = match can.shape {
        Shape::Square => (0, 0.0),
        Shape::Round(reach) => (1, reach),
        Shape::Belt(clear) => (2, clear),
    };
    out.u8(shape);
    out.f32(size);
    out.u16(can.finest);
    out.u16(can.nozzle);
    out.f32(can.spindle);
    out.u8(u8::from(station.resting));
    for material in [
        station.loaded.as_ref(),
        station.guide.as_ref().and_then(|guide| guide.to.as_ref()),
    ] {
        out.u8(u8::from(material.is_some()));
        if let Some(material) = material {
            out.material(material);
        }
    }
    let asks = station.wants.as_ref().map(|(job, _)| job).filter(|_| asks);
    out.u8(u8::from(asks.is_some()));
    if let Some(job) = asks {
        out.member(group.absolute(job.home));
        out.u32(job.part);
    }
}

fn read_station(r: &mut In<'_>) -> Option<OtherStation> {
    let (i, name) = (r.u8()?, r.text()?);
    let kind = match r.u8()? {
        0 => Kind::Printer,
        _ => Kind::Mill,
    };
    let model = r.text()?;
    let mut numbers = [0.0; 8];
    for number in &mut numbers {
        *number = r.f32()?;
    }
    let [a, b, c, d, e, f, g, h] = numbers;
    let can = Can {
        kind,
        model,
        min: [a, b, c],
        max: [d, e, f],
        heat: [g, h],
        shape: match (r.u8()?, r.f32()?) {
            (0, _) => Shape::Square,
            (1, reach) => Shape::Round(reach),
            (_, clear) => Shape::Belt(clear),
        },
        finest: r.u16()?,
        nozzle: r.u16()?,
        spindle: r.f32()?,
    };
    let resting = r.u8()? != 0;
    let mut material = || {
        Some(match r.u8()? {
            0 => None,
            _ => Some(r.material()?),
        })
    };
    let (loaded, changing) = (material()?, material()?);
    let asks = match r.u8()? {
        0 => None,
        _ => Some((r.member()?, r.u32()?)),
    };
    Some(OtherStation {
        i,
        name,
        can,
        loaded,
        resting,
        changing,
        asks,
    })
}

impl<F: Files> Shop<F> {
    /// Says who shares the queue: this device, the others, and whether each can
    /// be reached. `random` is different after every start.
    pub fn set_group(&mut self, me: Member, others: &[(Member, bool)], random: u64) {
        let group = &mut self.group;
        if group.me == HERE {
            group.talk = Talk::new(random as u32);
            group.next = (random >> 32) as u32;
        }
        group.me = me;
        group
            .others
            .retain(|known| others.iter().any(|(id, _)| *id == known.id));
        for (id, up) in others {
            match group.others.iter_mut().find(|known| known.id == *id) {
                Some(known) => known.up = *up,
                None => group.others.push(Other {
                    id: *id,
                    up: *up,
                    heard: None,
                    revision: 0,
                    ranks: (i32::MAX, i32::MIN),
                    open: false,
                    stations: Vec::new(),
                }),
            }
        }
        group.hello = None;
        group.view = group.view.wrapping_add(1);
    }

    /// The next thing to say to another device, if anything. Call it often, with
    /// the time in milliseconds, whatever clock [`Self::tick`] goes by.
    pub fn say(&mut self, now: u32) -> Option<(Member, Vec<u8>)> {
        if let Some(said) = self.group.talk.poll() {
            return Some(said);
        }
        let group = &mut self.group;
        if group.others.is_empty() || now.wrapping_sub(group.looked) < LOOK_EVERY {
            return None;
        }
        (group.now, group.looked) = (now, now);
        while let Some(heard) = self.group.talk.tick(now) {
            if let Heard::Answer(from, about, answer) = heard {
                self.answered(from, about, answer);
            }
        }
        self.say_hello();
        self.report();
        for i in 0..self.stations.len() {
            self.look_round(i);
            self.fetch_on(i);
        }
        self.group.talk.poll()
    }

    /// Takes in what another device said.
    pub fn hear(&mut self, now: u32, from: Member, packet: &[u8], drives: &mut [&mut dyn Drive]) {
        self.group.now = now;
        if !self.group.others.iter().any(|other| other.id == from) {
            return;
        }
        match packet.split_first() {
            Some((&HELLO, hello)) => {
                self.greeted(from, &mut In(hello));
            }
            Some((&EVENT, event)) if event.first() == Some(&b'{') => {
                let mut said = Vec::from(&b"{\"from\":\""[..]);
                said.extend_from_slice(hex(from).as_bytes());
                said.extend_from_slice(b"\",");
                said.extend_from_slice(&event[1..]);
                if self.group.events.len() >= 16 {
                    self.group.events.pop_front();
                }
                self.group.events.push_back(said);
            }
            _ => match self.group.talk.hear(now, from, packet) {
                Some(Heard::Question(number, question)) => {
                    let answer = self.answer_other(from, &question, drives);
                    self.group.talk.answer(now, from, number, answer);
                }
                Some(Heard::Answer(from, about, answer)) => self.answered(from, about, answer),
                None => {}
            },
        }
    }

    // ---- Saying how this device stands ----

    fn say_hello(&mut self) {
        let (now, revision) = (self.group.now, self.revision);
        let due = self.group.hello.is_none_or(|(at, was)| {
            let since = now.wrapping_sub(at);
            since >= HELLO_EVERY.0 || (was != revision && since >= HELLO_EVERY.1)
        });
        if !due {
            return;
        }
        self.group.hello = Some((now, revision));
        let mut head = Out(alloc::vec![HELLO]);
        head.u32(revision);
        let ranks = self.queue.packages.iter().map(|package| package.rank);
        head.u32(ranks.clone().min().unwrap_or(i32::MAX) as u32);
        head.u32(ranks.max().unwrap_or(i32::MIN) as u32);
        let open = self.keeps != Keeps::Lost && self.queue.open().next().is_some();
        head.u8(u8::from(open));
        head.u8(self.stations.len() as u8);
        // What it has of others', so that they do not wait for ever for
        // something that was forgotten in a power cut.
        let held = self.stations.iter().filter_map(|s| match s.work {
            Work::Fetching(job) | Work::SetUp(job) | Work::Making(job) | Work::Done(job, _) => {
                Some((job.home, job.token))
            }
            Work::Unknown | Work::Clear => None,
        });
        let owed = self.group.owed.iter().map(|owed| (owed.home, owed.token));
        let held: Vec<_> = held
            .chain(owed)
            .filter(|(home, _)| *home != HERE)
            .take(40)
            .collect();
        head.u8(held.len() as u8);
        for (home, token) in held {
            head.member(home);
            head.u32(token);
        }
        let mut hellos: Vec<Vec<u8>> = Vec::new();
        for (i, station) in self.stations.iter().enumerate() {
            let mut out = Out(head.0.clone());
            write_station(&mut out, i, station, &self.group, true);
            hellos.push(out.0);
        }
        if hellos.is_empty() {
            hellos.push(head.0);
        }
        let to: Vec<Member> = self
            .group
            .others
            .iter()
            .filter(|o| o.up)
            .map(|o| o.id)
            .collect();
        for id in to {
            for hello in &hellos {
                self.group.talk.tell(id, hello.clone());
            }
        }
    }

    fn greeted(&mut self, from: Member, r: &mut In<'_>) -> Option<()> {
        let revision = r.u32()?;
        let ranks = (r.u32()? as i32, r.u32()? as i32);
        let (open, count) = (r.u8()? != 0, r.u8()?);
        let held: Vec<(Member, u32)> = (0..r.u8()?)
            .map(|_| Some((r.member()?, r.u32()?)))
            .collect::<Option<_>>()?;
        let station = if r.0.is_empty() {
            None
        } else {
            Some(read_station(r)?)
        };
        let (now, me) = (self.group.now, self.group.me);
        let other = self
            .group
            .others
            .iter_mut()
            .find(|other| other.id == from)?;
        let mut news = !other.up || other.heard.is_none_or(|at| now.wrapping_sub(at) >= GONE);
        (other.up, other.heard) = (true, Some(now));
        news |= other.revision != revision;
        (other.revision, other.ranks, other.open) = (revision, ranks, open);
        other.stations.retain(|s| s.i < count);
        if let Some(station) = station {
            match other.stations.iter_mut().find(|s| s.i == station.i) {
                Some(known) => *known = station,
                None => other.stations.push(station),
            }
        }
        // Something that it took, and does not know of any more.
        let mut lost = Vec::new();
        self.group.lent.retain(|lent| {
            let known = lent.to.device != from
                || held.contains(&(me, lent.token))
                || now.wrapping_sub(lent.since) < UNKNOWN_FOR;
            if !known {
                lost.push(lent.job);
            }
            known
        });
        for job in lost {
            self.count(&job, Outcome::Again);
        }
        if news {
            // The app shows who is there, and whether anybody can make a part.
            self.group.view = self.group.view.wrapping_add(1);
        }
        Some(())
    }

    // ---- Questions of others ----

    fn answer_other(
        &mut self,
        from: Member,
        question: &[u8],
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        let mut r = In(question);
        let answer = match r.u8() {
            Some(PASSED_ON) => {
                // Not further than that.
                if matches!(r.0.first(), Some(&(0x11 | 0x12)) | None) {
                    None
                } else {
                    if r.0[0] == 0 {
                        let until = self.group.now.wrapping_add(WATCH_FOR);
                        self.group.watched.retain(|(who, _)| *who != from);
                        self.group.watched.push((from, until));
                    }
                    Some(self.request(r.0, drives))
                }
            }
            Some(WHAT_FOR) => self.what_for(from, &mut r),
            Some(TAKE) => self.lend(from, &mut r),
            Some(READ) => (|| {
                let (file, at, len) = (r.u32()?, r.u32()?, r.u16()?);
                let mut bytes = alloc::vec![0; usize::from(len).min(BLOCK.0 as usize)];
                let count = self.files.read(file, at, &mut bytes);
                bytes.truncate(count);
                Some(bytes)
            })(),
            Some(ENDED) => (|| {
                let token = r.u32()?;
                let outcome = Outcome::read(r.u8()?);
                let lent = &mut self.group.lent;
                if let Some(at) = lent
                    .iter()
                    .position(|lent| lent.to.device == from && lent.token == token)
                {
                    let job = lent.remove(at).job;
                    self.count(&job, outcome);
                    self.tidy();
                }
                Some(Vec::new())
            })(),
            _ => None,
        };
        answer.unwrap_or_default()
    }

    /// What there is for another device's machine.
    fn what_for(&mut self, from: Member, r: &mut In<'_>) -> Option<Vec<u8>> {
        let station = read_station(r)?;
        let which = Which {
            device: from,
            i: station.i,
        };
        let view = View {
            which,
            can: &station.can,
            loaded: station.loaded.as_ref(),
            resting: false,
            changing: None,
            asks: None,
        };
        let found = match self.keeps {
            Keeps::Lost => None,
            _ => self.candidate(&view),
        };
        self.group.prompted.retain(|(to, _, _)| *to != which);
        let mut out = Out(Vec::new());
        let Some(found) = found else {
            out.u8(0);
            return Some(out.0);
        };
        out.u8(1);
        out.u32(found.rank as u32);
        for number in [found.job.package, found.job.part, found.job.file, found.len] {
            out.u32(number);
        }
        out.text(&found.file_name);
        out.text(&found.names.package);
        out.text(&found.names.part);
        out.u32(found.names.seconds);
        if let Fit::Load(material) = &found.fit {
            out.material(material);
            let now = self.group.now;
            self.group.prompted.push((which, found.job.part, now));
        }
        Some(out.0)
    }

    /// Lets another device's machine have a part.
    fn lend(&mut self, from: Member, r: &mut In<'_>) -> Option<Vec<u8>> {
        let (token, i) = (r.u32()?, r.u8()?);
        let job = Job {
            home: HERE,
            token: 0,
            package: r.u32()?,
            part: r.u32()?,
            file: r.u32()?,
        };
        let name = r.text()?;
        let to = Which { device: from, i };
        // Asked again because the answer was lost.
        let lent = &self.group.lent;
        if lent
            .iter()
            .any(|l| l.to == to && l.token == token && l.job == job)
        {
            return Some(alloc::vec![1]);
        }
        let open = self.keeps != Keeps::Lost
            && self
                .queue
                .open()
                .any(|(_, part)| part.id == job.part && part.files.contains(&job.file));
        if !open || !self.has_room(60) {
            return Some(alloc::vec![0]);
        }
        self.queue.part(&job)?.making += 1;
        self.group.lent.push(Lent {
            to,
            token,
            job,
            name,
            since: self.group.now,
        });
        self.changed();
        Some(alloc::vec![1])
    }

    /// Takes in how a part of this queue came out.
    fn count(&mut self, job: &Job, outcome: Outcome) {
        if let Some(part) = self.queue.part(job) {
            part.making = part.making.saturating_sub(1);
            match outcome {
                Outcome::Made => part.made += 1,
                Outcome::Again => {}
                Outcome::Held => part.held = true,
            }
        }
        self.changed();
    }

    /// Something is not on a machine of this device any more: whoever's queue it
    /// is in hears how it came out.
    pub(crate) fn settle(&mut self, job: &Job, outcome: Outcome) {
        if job.home == HERE {
            return self.count(job, outcome);
        }
        self.group.owed.push(Owed {
            home: job.home,
            token: job.token,
            outcome,
        });
        self.changed();
    }

    /// A person says that a part is not being made on devices that are gone.
    /// Whether any was.
    pub(crate) fn forget_lent(&mut self, part: u32) -> bool {
        let (gone, rest): (Vec<_>, Vec<_>) = core::mem::take(&mut self.group.lent)
            .into_iter()
            .partition(|lent| lent.job.part == part && !self.group.is_there(lent.to.device));
        self.group.lent = rest;
        for lent in &gone {
            self.count(&lent.job, Outcome::Again);
        }
        !gone.is_empty()
    }

    // ---- Answers ----

    fn answered(&mut self, from: Member, about: About, answer: Option<Vec<u8>>) {
        match about {
            About::PassedOn(ticket) => {
                if let Some(one) = self.group.tickets.iter_mut().find(|t| t.0 == ticket) {
                    // Empty for one that will not come.
                    one.2 = Some(answer.unwrap_or_default());
                }
            }
            About::WhatFor(seat) => {
                let (now, revision) = (self.group.now, self.revision_of(from));
                let Some(i) = self.seat(seat) else { return };
                let what = answer.as_deref().and_then(|a| read_candidate(from, a));
                let offers = &mut self.stations[i].seat.offers;
                offers.retain(|offer| offer.home != from);
                offers.push(Offer {
                    home: from,
                    revision,
                    at: now,
                    what,
                });
            }
            About::Take(seat, token) => {
                let Some(i) = self.seat(seat) else { return };
                let Some(taken) = self.stations[i].seat.taking.take() else {
                    return;
                };
                self.stations[i].seat.offers.retain(|o| o.home != from);
                let job = Job { token, ..taken.job };
                match answer.as_deref() {
                    Some([1]) => self.fetch(i, job, taken),
                    Some(_) => {}
                    // It may have it down as taken.
                    None => self.settle(&job, Outcome::Again),
                }
            }
            About::Read(seat, token, at) => {
                if let Some(i) = self.seat(seat)
                    && let Work::Fetching(job) = self.stations[i].work
                    && job.token == token
                {
                    match answer {
                        Some(bytes) if !bytes.is_empty() => self.fetched(i, job, at, bytes),
                        _ => self.give_back(i, job),
                    }
                }
            }
            About::Ended(token) => {
                if answer.is_some() {
                    self.group
                        .owed
                        .retain(|owed| (owed.home, owed.token) != (from, token));
                    self.changed();
                }
            }
        }
    }

    fn seat(&self, no: u32) -> Option<usize> {
        self.stations.iter().position(|s| s.seat.no == no)
    }

    fn revision_of(&self, id: Member) -> u32 {
        let other = self.group.others.iter().find(|other| other.id == id);
        other.map_or(0, |other| other.revision)
    }

    /// Tells other devices how what they lent came out, until they know.
    fn report(&mut self) {
        let group = &mut self.group;
        for owed in group.owed.clone() {
            if group.is_there(owed.home)
                && !group
                    .talk
                    .is_asking(Some(owed.home), &About::Ended(owed.token))
            {
                let mut out = Out(alloc::vec![ENDED]);
                out.u32(owed.token);
                out.u8(owed.outcome as u8);
                group
                    .talk
                    .ask(group.now, owed.home, About::Ended(owed.token), out.0);
            }
        }
    }

    // ---- Finding work elsewhere ----

    /// Asks the others what they have for a machine that has nothing to do.
    fn look_round(&mut self, i: usize) {
        let now = self.group.now;
        if self.stations[i].seat.no == 0 {
            self.stations[i].seat.no = self.group.number().max(1);
        }
        let station = &self.stations[i];
        if !station.seat.free {
            self.stations[i].seat.offers.clear();
            return;
        }
        let mut out = Out(alloc::vec![WHAT_FOR]);
        write_station(&mut out, i, station, &self.group, false);
        let seat = &mut self.stations[i].seat;
        if seat.described != out.0 {
            seat.offers.clear();
            seat.described.clone_from(&out.0);
        }
        seat.avoid
            .retain(|(_, until)| (until.wrapping_sub(now) as i32) > 0);
        let no = seat.no;
        let ask: Vec<Member> = self
            .group
            .others
            .iter()
            .filter(|other| {
                let there = other.open && self.group.is_present(other);
                let avoided = seat.avoid.iter().any(|(id, _)| *id == other.id);
                if !there || avoided {
                    seat.offers.retain(|offer| offer.home != other.id);
                    return false;
                }
                seat.offers
                    .iter()
                    .find(|offer| offer.home == other.id)
                    .is_none_or(|offer| {
                        let age = now.wrapping_sub(offer.at);
                        age >= OFFER_FOR || (offer.revision != other.revision && age >= 300)
                    })
            })
            .map(|other| other.id)
            .collect();
        let known: Vec<Member> = self.group.others.iter().map(|other| other.id).collect();
        seat.offers.retain(|offer| known.contains(&offer.home));
        for id in ask {
            let about = About::WhatFor(no);
            if !self.group.talk.is_asking(Some(id), &about) {
                self.group.talk.ask(now, id, about, out.0.clone());
            }
        }
    }

    /// Whether some device that has something open has not said yet what it has for
    /// a machine.
    pub(crate) fn is_waiting_for_offers(&self, i: usize) -> bool {
        let seat = &self.stations[i].seat;
        self.group.others.iter().any(|other| {
            other.open
                && self.group.is_present(other)
                && !seat.avoid.iter().any(|(id, _)| *id == other.id)
                && !seat.offers.iter().any(|offer| offer.home == other.id)
        })
    }

    /// Asks another device for something it offered.
    pub(crate) fn take(&mut self, i: usize, what: Candidate) {
        let token = self.queue.new_id();
        let mut out = Out(alloc::vec![TAKE]);
        out.u32(token);
        out.u8(i as u8);
        for number in [what.job.package, what.job.part, what.job.file] {
            out.u32(number);
        }
        out.text(&self.stations[i].config.name);
        let about = About::Take(self.stations[i].seat.no, token);
        let now = self.group.now;
        self.group.talk.ask(now, what.job.home, about, out.0);
        self.stations[i].seat.taking = Some(what);
    }

    // ---- Getting the file ----

    fn fetch(&mut self, i: usize, job: Job, taken: Candidate) {
        let from = Some((job.home, job.file));
        let known = self
            .queue
            .files
            .iter()
            .find(|file| file.from == from && file.len == taken.len)
            .map(|file| file.id);
        let station = &mut self.stations[i];
        station.guest = Some(taken.names);
        if let Some(id) = known {
            station.work = Work::Fetching(Job { file: id, ..job });
            self.changed();
            return;
        }
        // Its number here, once there is one.
        station.work = Work::Fetching(job);
        let id = match self.begin_file(&taken.file_name, taken.len, None) {
            Ok(id) => id,
            Err(_) => return self.give_back(i, job),
        };
        let station = &mut self.stations[i];
        station.work = Work::Fetching(Job { file: id, ..job });
        station.seat.fetch = Some(Fetch {
            file: job.file,
            asked: 0,
            early: Vec::new(),
            since: self.group.now,
        });
        self.changed();
    }

    /// Asks for the next pieces of a file.
    fn fetch_on(&mut self, i: usize) {
        let (now, no) = (self.group.now, self.stations[i].seat.no);
        let Work::Fetching(job) = self.stations[i].work else {
            return;
        };
        let Some((got, len)) = self.fetch_stands(i) else {
            return;
        };
        let Some(fetch) = &mut self.stations[i].seat.fetch else {
            return;
        };
        if now.wrapping_sub(fetch.since) >= FETCH_FOR {
            return self.give_back(i, job);
        }
        while fetch.asked < len
            && fetch.asked - got < BLOCK.0 * BLOCK.1 as u32
            && self.group.talk.is_quiet()
        {
            let mut out = Out(alloc::vec![READ]);
            out.u32(fetch.file);
            out.u32(fetch.asked);
            out.u16(BLOCK.0.min(len - fetch.asked) as u16);
            let about = About::Read(no, job.token, fetch.asked);
            self.group.talk.ask(now, job.home, about, out.0);
            fetch.asked += BLOCK.0.min(len - fetch.asked);
        }
    }

    /// How much of a machine's file is here, and how much there is.
    pub(crate) fn fetch_stands(&self, i: usize) -> Option<(u32, u32)> {
        let Work::Fetching(job) = self.stations[i].work else {
            return None;
        };
        let upload = self.uploads.iter().find(|upload| upload.id == job.file)?;
        Some((upload.got, upload.len))
    }

    fn fetched(&mut self, i: usize, job: Job, at: u32, bytes: Vec<u8>) {
        let now = self.group.now;
        let Some(fetch) = &mut self.stations[i].seat.fetch else {
            return;
        };
        fetch.since = now;
        let from = fetch.file;
        fetch.early.push((at, bytes));
        // Those that are next, in order.
        while let Some((got, _)) = self.fetch_stands(i) {
            let Some(fetch) = &mut self.stations[i].seat.fetch else {
                return;
            };
            let Some(next) = fetch.early.iter().position(|(at, _)| *at == got) else {
                break;
            };
            let (at, bytes) = fetch.early.swap_remove(next);
            if self.piece(job.file, at, &bytes).is_err() {
                return self.give_back(i, job);
            }
        }
        if self.fetch_stands(i).is_some_and(|(got, len)| got < len) {
            return;
        }
        self.stations[i].seat.fetch = None;
        if self.end_file(job.file).is_none() {
            return self.give_back(i, job);
        }
        self.loose.retain(|id| *id != job.file);
        if let Some(file) = self.queue.files.iter_mut().find(|file| file.id == job.file) {
            file.from = Some((job.home, from));
        }
        self.group.copy = Some(job.file);
        self.changed();
    }

    /// Gives a part back that did not get as far as being begun.
    pub(crate) fn give_back(&mut self, i: usize, job: Job) {
        let until = self.group.now.wrapping_add(AVOID_FOR);
        if let Some(at) = self.uploads.iter().position(|u| u.id == job.file) {
            self.uploads.remove(at);
            self.files.remove(job.file);
        }
        let station = &mut self.stations[i];
        station.seat.fetch = None;
        station.seat.avoid.push((job.home, until));
        (station.work, station.guest) = (Work::Clear, None);
        self.settle(&job, Outcome::Again);
        self.tidy();
    }

    // ---- For the app ----

    /// Passes a request of the app on to another device. Its number, to ask for the
    /// answer with.
    pub(crate) fn pass_on(&mut self, to: Member, request: &[u8]) -> Option<u32> {
        if !self.group.is_there(to) {
            return None;
        }
        let ticket = self.group.number();
        let now = self.group.now;
        self.group
            .tickets
            .retain(|(_, at, _)| now.wrapping_sub(*at) < 30_000);
        if self.group.tickets.len() >= 32 {
            self.group.tickets.remove(0);
        }
        self.group.tickets.push((ticket, now, None));
        let mut question = alloc::vec![PASSED_ON];
        question.extend_from_slice(request);
        self.group
            .talk
            .ask(now, to, About::PassedOn(ticket), question);
        Some(ticket)
    }

    /// The answer to a request passed on: `Some(None)` if there is none yet, and an
    /// empty one if there will be none.
    pub(crate) fn passed_on(&mut self, ticket: u32) -> Option<Option<Vec<u8>>> {
        let tickets = &mut self.group.tickets;
        let at = tickets.iter().position(|one| one.0 == ticket)?;
        if tickets[at].2.is_none() {
            return Some(None);
        }
        Some(tickets.remove(at).2)
    }

    /// What another device's machine says, for the app of this one.
    pub(crate) fn others_event(&mut self) -> Option<Vec<u8>> {
        self.group.events.pop_front()
    }

    /// Passes this device's events on to those whose app looks at it.
    pub(crate) fn show_others(&mut self, event: &str) {
        let now = self.group.now;
        self.group
            .watched
            .retain(|(_, until)| (until.wrapping_sub(now) as i32) > 0);
        for (who, _) in self.group.watched.clone() {
            let mut packet = alloc::vec![EVENT];
            packet.extend_from_slice(event.as_bytes());
            self.group.talk.tell(who, packet);
        }
    }

    /// The place behind everything in the queues of the group, or before.
    pub(crate) fn rank_at(&self, last: bool) -> i32 {
        let ours = self.queue.packages.iter().map(|package| package.rank);
        let others = self.group.others.iter().map(|other| other.ranks);
        if last {
            let highest = ours
                .chain(others.map(|r| r.1))
                .max()
                .unwrap_or(0)
                .max(-RANK);
            highest.saturating_add(RANK)
        } else {
            let lowest = ours.chain(others.map(|r| r.0)).min().unwrap_or(0).min(RANK);
            lowest.saturating_sub(RANK)
        }
    }
}

fn read_candidate(home: Member, answer: &[u8]) -> Option<Candidate> {
    let mut r = In(answer);
    if r.u8()? == 0 {
        return None;
    }
    let rank = r.u32()? as i32;
    let job = Job {
        home,
        token: 0,
        package: r.u32()?,
        part: r.u32()?,
        file: r.u32()?,
    };
    Some(Candidate {
        rank,
        job,
        len: r.u32()?,
        file_name: r.text()?,
        names: Names {
            package: r.text()?,
            part: r.text()?,
            seconds: r.u32()?,
        },
        fit: if r.0.is_empty() {
            Fit::Ready
        } else {
            Fit::Load(r.material()?)
        },
    })
}

/// A device's name in letters, for the app.
pub(crate) fn hex(id: Member) -> String {
    let digit = |n: u8| char::from_digit(n.into(), 16).unwrap_or('0');
    id.iter()
        .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)])
        .collect()
}
