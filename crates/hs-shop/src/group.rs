// SPDX-License-Identifier: AGPL-3.0-or-later

//! The other devices of a group: what machines they have, and how each stands.
//!
//! The queue itself is agreed on (`share.rs`). Here is what need not be: devices say
//! hello to each other every few seconds, with what their machines are and have
//! loaded, so that only one asks for other material, and so that the app reaches all of
//! them through any one. `docs/shop.md`, "Printers with a device each".
//!
//! Devices talk through `hs_device`, which sees to who is of the group, seals what
//! they say, and may lose it.

use crate::access::Caller;
use crate::agree::Board;
use crate::api::not_understood;
use crate::farm::Farm;
use crate::lend::Lending;
use crate::line::{Line, Order};
use crate::queue::{HERE, Job, Key, Member, Which};
use crate::share::Coming;
use crate::shop::{Drive, Files, Shop, Station, View};
use crate::slicer::{Release, Role};
use crate::sure::{Sure, To};
use crate::talk::{Heard, Talk};
use crate::{Can, Material, On, Ons, Shared, wire};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use hs_wire::{self as w, Message};

/// The version of what devices say to each other and agree on, and the oldest one that this
/// device can still do with. `docs/wire.md` says when it goes up: hardly ever.
///
/// 2: of a part's filament there can be several kinds to choose from, colours that are only
/// near, and nobody who is asked for it. 3: there are machines with a needle. 4: there are
/// machines that look through cameras. 5: a file can print with several filaments.
pub(crate) const VERSION: u32 = 5;
const LOWEST: u32 = 1;

/// Milliseconds between looking whether there is anything to say.
const LOOK_EVERY: u32 = 20;
/// Milliseconds between hellos: when nothing changes, and at the least.
const HELLO_EVERY: (u32, u32) = (5000, 300);
/// A device not heard from for this long is not there.
const GONE: u32 = 16_000;
/// How long the app's look at another device lasts.
const WATCH_FOR: u32 = 60_000;
/// Between two packages in the order: room for sixteen more between any two.
pub(crate) const RANK: i32 = 1 << 16;

/// What something is called that is made for the group, which may take it out meanwhile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// The package.
    pub package: String,
    /// The part.
    pub part: String,
    /// How long it takes.
    pub seconds: u32,
    /// Which one of the package it is for, counted from 0, and of how many.
    pub set: u16,
    /// See [`Self::set`].
    pub sets: u16,
}

/// What a machine has to do with the group's queue.
#[derive(Clone, Debug, Default)]
pub(crate) struct Seat {
    /// It has asked for this and waits for the answer.
    pub(crate) taking: Option<Job>,
    /// Parts it could not have, and until when to leave them alone.
    pub(crate) shy: Vec<(Key, u32, u32)>,
    /// Whether something in the line came before what there was for it, when that was looked
    /// at last, and how everything was then.
    #[allow(clippy::type_complexity)]
    pub(crate) behind: Option<(u32, (u32, u32, Option<Order>), bool)>,
    /// What comes before it, when to ask how that stands, and how often that was asked.
    pub(crate) waits: Option<(Key, u32, u32)>,
}

/// A machine of another device, as that one describes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OtherStation {
    i: u8,
    pub(crate) name: String,
    can: Can,
    /// Of each of its places: what is loaded, how much of it there is, and whether nothing goes
    /// into a print together with it.
    on: Vec<(Option<Material>, Option<f32>, bool)>,
    /// Whether that matters.
    swaps: bool,
    by_hand: bool,
    resting: bool,
    /// The material being put on, and in which place.
    changing: Option<(usize, Material)>,
    /// It asks for material for this part.
    asks: Option<(Key, u32)>,
    /// It has nothing to do.
    idle: bool,
}

/// Why two devices do not understand each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Apart {
    /// The other one speaks only what is too new for this one.
    Newer,
    /// Or only what is too old.
    Older,
}

/// How a device stands to one that speaks the versions from `lowest` to `highest`.
fn apart(lowest: u32, highest: u32) -> Option<Apart> {
    if lowest > VERSION {
        Some(Apart::Newer)
    } else if highest < LOWEST {
        Some(Apart::Older)
    } else {
        None
    }
}

/// Another device of the group.
#[derive(Clone, Debug)]
pub(crate) struct Other {
    pub(crate) id: Member,
    /// Whether the device core can reach it.
    pub(crate) up: bool,
    heard: Option<u32>,
    /// Nothing is said to it but hello, if so, and nothing else taken from it.
    pub(crate) apart: Option<Apart>,
    pub(crate) revision: u32,
    pub(crate) stations: Vec<OtherStation>,
    /// What the machines are called of one that is [`Self::apart`].
    pub(crate) called: Vec<String>,
}

/// The answers to requests passed on.
type Tickets = Vec<(u32, u32, Option<Vec<u8>>)>;

#[derive(Clone, Debug)]
pub(crate) struct Group {
    /// This device.
    pub(crate) me: Member,
    pub(crate) others: Vec<Other>,
    /// What the group has agreed on.
    pub(crate) board: Board,
    /// The file on its way here.
    pub(crate) coming: Option<Coming>,
    /// One that somebody wants to look at.
    pub(crate) looks_for: Option<u32>,
    /// Files that nobody had who could be reached, and until when to do without.
    pub(crate) missing: Vec<(Shared, u32)>,
    /// The group has no room for more, and is asked again then.
    pub(crate) full: Option<u32>,
    /// Since when this device has been on, and in no group.
    pub(crate) since: Option<u32>,
    pub(crate) alone: Option<u32>,
    /// When it last looked after what it has claimed.
    pub(crate) agreed: u32,
    /// Its questions are requests of the app, each with a number.
    talk: Talk<u32>,
    pub(crate) now: u32,
    looked: u32,
    /// Goes up when something about the others changes that the app shows. Not part of
    /// this device's own revision, or devices would keep telling each other of it.
    pub(crate) view: u32,
    /// When this device said hello last, and what it was at.
    hello: Option<(u32, u32)>,
    /// Devices whose app looks at this one, and until when.
    watched: Vec<(Member, u32)>,
    /// What others' machines say, for the app.
    events: VecDeque<Vec<u8>>,
    tickets: Tickets,
    next: u32,
    /// What it has to do with other groups.
    pub(crate) lending: Box<Lending>,
    pub(crate) line: Box<Line>,
    pub(crate) farm: Box<Farm>,
    pub(crate) sure: Sure,
    /// What devices of other groups have asked for their apps: they are answered once the
    /// machines are at hand.
    pub(crate) asked: Vec<(Member, u32, Vec<u8>)>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            me: HERE,
            others: Vec::new(),
            board: Board::default(),
            coming: None,
            looks_for: None,
            missing: Vec::new(),
            full: None,
            since: None,
            alone: None,
            agreed: 0,
            talk: Talk::new(0),
            now: 0,
            looked: 0,
            view: 0,
            hello: None,
            watched: Vec::new(),
            events: VecDeque::new(),
            tickets: Vec::new(),
            next: 0,
            lending: Box::default(),
            line: Box::default(),
            farm: Box::default(),
            sure: Sure::default(),
            asked: Vec::new(),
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
        other.apart.is_none() && self.is_heard(other)
    }

    /// Whether it says anything, if only that it does not understand.
    pub(crate) fn is_heard(&self, other: &Other) -> bool {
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
            .flat_map(|other| other.stations.iter().map(|s| s.view(other.id)))
    }

    /// Says something to another device of the group, that may be lost.
    pub(crate) fn tell(&mut self, to: Member, what: w::PacketWhat) {
        let packet = self.sure.packet(To::Mate(to), what);
        self.talk.tell(to, &packet);
    }

    /// Says again what nobody has heard.
    pub(crate) fn tell_again(&mut self) {
        while let Some((to, packet)) = self.sure.again(self.now) {
            match to {
                To::Mate(id) => self.talk.tell(id, &packet),
                To::Far(to) => self.lending.tell_packet(to, packet),
            }
        }
    }

    /// Says hello at the next look, and not when it is time.
    pub(crate) fn greet(&mut self) {
        self.hello = None;
    }

    /// A number for a request.
    fn number(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1);
        self.next
    }
}

/// What is in a machine's places, for others.
pub(crate) fn from_ons(on: &Ons<'_>, of: w::Station) -> w::Station {
    let more = on.more.iter().map(|on| w::Spot {
        loaded: on.loaded.map(wire::from_material),
        left: on.left,
        alone: on.alone,
    });
    w::Station {
        loaded: on.first.loaded.map(wire::from_material),
        left: on.first.left,
        more: more.collect(),
        ..of
    }
}

fn from_station(station: &Station, on: &Ons<'_>) -> w::Station {
    let guide = station.guide.as_ref();
    let changing = guide.and_then(|guide| guide.to.as_ref());
    // What only its own device knows of means nothing to others.
    let asks = station.wants.as_ref().map(|want| &want.job);
    let asks = asks.filter(|job| job.home != HERE);
    let of = w::Station {
        number: station.no.into(),
        resting: station.resting || station.config.unchecked,
        changing: changing.map(wire::from_material),
        changing_at: guide.map_or(0, |guide| guide.spot as u32),
        asks: asks.map(|job| wire::from_part((crate::share::key_of(job), job.part))),
        swaps: station.swaps || station.is_alone(),
        by_hand: station.by_hand,
        idle: station.idle,
        ..wire::from_can(&station.config.can)
    };
    from_ons(on, of)
}

pub(crate) fn read_station(name: String, from: w::Station) -> Option<OtherStation> {
    let material = |material: Option<w::Material>| match material {
        None => Some(None),
        Some(material) => wire::material(material).map(Some),
    };
    Some(OtherStation {
        i: u8::try_from(from.number).ok()?,
        name: wire::short(name)?,
        can: wire::can(&from)?,
        on: {
            let mut on = vec![(material(from.loaded)?, from.left, false)];
            for spot in from.more {
                on.push((material(spot.loaded)?, spot.left, spot.alone));
            }
            on
        },
        swaps: from.swaps,
        by_hand: from.by_hand,
        resting: from.resting,
        changing: material(from.changing)?.map(|to| (from.changing_at as usize, to)),
        asks: match from.asks {
            None => None,
            Some(asks) => Some(wire::part(&asks)?),
        },
        idle: from.idle,
    })
}

fn on_of((loaded, left, alone): &(Option<Material>, Option<f32>, bool)) -> On<'_> {
    On {
        loaded: loaded.as_ref(),
        left: *left,
        alone: *alone,
        // Its own device knows.
        at: None,
    }
}

impl OtherStation {
    /// The machine, as far as it matters for who makes what.
    pub(crate) fn view(&self, device: Member) -> View<'_> {
        View {
            which: Which { device, i: self.i },
            can: &self.can,
            on: Ons {
                first: on_of(&self.on[0]),
                more: self.on[1..].iter().map(on_of).collect(),
            },
            swaps: self.swaps,
            by_hand: self.by_hand,
            anyway: None,
            resting: self.resting,
            changing: self.changing.as_ref().map(|(spot, to)| (*spot, to)),
            asks: self.asks,
            idle: self.idle,
        }
    }
}

impl<F: Files> Shop<F> {
    /// Says who shares the queue: this device, the others, and whether each can
    /// be reached. `random` is different after every start.
    pub fn set_group(&mut self, me: Member, others: &[(Member, bool)], random: u64) {
        let group = &mut self.group;
        if group.me == HERE {
            group.talk = Talk::new(random as u32);
            group.next = (random >> 32) as u32;
            group.farm.start(random.rotate_left(17) as u32);
            group.sure.start(random.rotate_left(41) as u32);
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
                    apart: None,
                    revision: 0,
                    stations: Vec::new(),
                    called: Vec::new(),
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
        if now.wrapping_sub(group.looked) < LOOK_EVERY {
            return None;
        }
        (group.now, group.looked) = (now, now);
        if group.others.is_empty() {
            return None;
        }
        while let Some(heard) = self.group.talk.tick(now) {
            if let Heard::Answer(ticket, answer) = heard {
                self.answered(ticket, answer);
            }
        }
        self.say_hello();
        self.group.talk.poll()
    }

    /// Takes in what another device said.
    pub fn hear(&mut self, now: u32, from: Member, packet: &[u8], drives: &mut [&mut dyn Drive]) {
        self.group.now = now;
        if !self.group.others.iter().any(|other| other.id == from) {
            return;
        }
        let Some(packet) = w::Packet::decode(packet) else {
            return;
        };
        let wants = packet.wants;
        let Some(what) = packet.what else {
            return;
        };
        if let w::PacketWhat::Hello(hello) = what {
            self.greeted(from, hello);
            return;
        }
        let known = self.group.others.iter().find(|other| other.id == from);
        if known.is_none_or(|other| other.apart.is_some()) {
            return;
        }
        if wants != 0 {
            let got = w::PacketWhat::Got(w::Got { number: wants });
            self.group.tell(from, got);
            if !self.group.sure.is_new(from, wants) {
                return;
            }
        }
        let heard = match what {
            w::PacketWhat::Question(said) => self.group.talk.hear_question(now, from, said),
            w::PacketWhat::Answer(said) => self.group.talk.hear_answer(now, from, said),
            w::PacketWhat::Event(event) => {
                if let Some(event) = event.strip_prefix('{') {
                    let from = hex(&from);
                    let said = alloc::format!("{{\"from\":\"{from}\",{event}");
                    if self.group.events.len() >= 16 {
                        self.group.events.pop_front();
                    }
                    self.group.events.push_back(said.into_bytes());
                }
                None
            }
            // The rest has to do with other groups.
            what => {
                self.hear_mate(from, what);
                None
            }
        };
        match heard {
            Some(Heard::Question(number, question)) => {
                let answer = self.answer_other(from, &question, drives);
                self.group.talk.answer(now, from, number, answer);
            }
            Some(Heard::Answer(ticket, answer)) => self.answered(ticket, answer),
            None => {}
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
        // A packet has no room for all of them.
        let others: Vec<&Release> = self
            .releases_here()
            .filter(|r| r.role != Role::Prints)
            .collect();
        let turn = (now / HELLO_EVERY.1) as usize % others.len().max(1);
        let another = others.get(turn).copied();
        let hello = |station: Option<&Station>| w::Hello {
            lowest: LOWEST,
            highest: VERSION,
            name: station
                .map(|s| wire::cut(&s.config.name))
                .unwrap_or_default(),
            revision,
            // Which machines there are, so that one that was taken away goes.
            machines: self.stations.iter().map(|s| s.no.into()).collect(),
            // And which slicer is here, for those that have none.
            release: self.release_here(Role::Prints).map(Release::to_wire),
            another: another.map(Release::to_wire),
            station: station.map(|station| from_station(station, &self.ons(station))),
        };
        let mut hellos: Vec<w::Hello> = self.stations.iter().map(|s| hello(Some(s))).collect();
        if hellos.is_empty() {
            hellos.push(hello(None));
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
                let hello = w::PacketWhat::Hello(hello.clone());
                self.group.tell(id, hello);
            }
        }
    }

    fn greeted(&mut self, from: Member, hello: w::Hello) {
        let now = self.group.now;
        let others = &mut self.group.others;
        let Some(other) = others.iter_mut().find(|other| other.id == from) else {
            return;
        };
        let mut news = !other.up || other.heard.is_none_or(|at| now.wrapping_sub(at) >= GONE);
        (other.up, other.heard) = (true, Some(now));
        let apart = apart(hello.lowest, hello.highest);
        news |= core::mem::replace(&mut other.apart, apart) != apart;
        if apart.is_some() {
            // Nothing else is sure to mean what it does here.
            other.stations.clear();
            if let Some(name) = wire::short(hello.name)
                && !other.called.contains(&name)
                && other.called.len() < 32
            {
                other.called.push(name);
                news = true;
            }
        } else {
            other.called.clear();
            news |= other.revision != hello.revision;
            other.revision = hello.revision;
            let there = |i: u8| hello.machines.contains(&i.into());
            other.stations.retain(|s| there(s.i));
            let station = hello.station.and_then(|it| read_station(hello.name, it));
            if let Some(station) = station {
                match other.stations.iter_mut().find(|s| s.i == station.i) {
                    Some(known) => *known = station,
                    None => other.stations.push(station),
                }
            }
            for release in [&hello.release, &hello.another].into_iter().flatten() {
                if let Some(release) = Release::from_wire(release) {
                    self.hear_of(release);
                }
            }
        }
        if news {
            // The app shows who is there, and whether anybody can make a part.
            self.group.view = self.group.view.wrapping_add(1);
        }
    }

    // ---- Questions of others ----

    pub(crate) fn answer_other(
        &mut self,
        from: Member,
        question: &[u8],
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        use w::RequestWhat as What;
        let Some(question) = w::Question::decode(question) else {
            return not_understood();
        };
        let Some(w::QuestionWhat::PassedOn(request)) = question.what else {
            return not_understood();
        };
        let Some(what) = w::Request::decode(&request[..]).and_then(|r| r.what) else {
            return not_understood();
        };
        match what {
            // Not further than that.
            What::PassOn(_) | What::AnswerOf(_) => return not_understood(),
            What::Look if self.group.others.iter().any(|other| other.id == from) => {
                let until = self.group.now.wrapping_add(WATCH_FOR);
                self.group.watched.retain(|(who, _)| *who != from);
                self.group.watched.push((from, until));
            }
            _ => {}
        }
        // The other device says for whom it asks, and not what they may: this one knows that
        // itself.
        match self.people.take() {
            // Not known to be the owner of this one.
            None => self.answer(&Caller::Someone, what, drives),
            Some(people) => {
                let who = hs_access::Who::from_bytes(&question.by);
                let seconds = self.group.lending.today(self.group.now);
                let unix_ms = (seconds > 0).then(|| u64::from(seconds) * 1000);
                let asker = who.and_then(|who| people.asker(who, unix_ms));
                let by = asker.as_ref().map_or(Caller::Nobody, Caller::Asker);
                let answer = self.answer(&by, what, drives);
                self.people = Some(people);
                answer
            }
        }
    }

    pub(crate) fn answered(&mut self, ticket: u32, answer: Option<Vec<u8>>) {
        if let Some(one) = self.group.tickets.iter_mut().find(|t| t.0 == ticket) {
            // Empty for one that will not come.
            one.2 = Some(answer.unwrap_or_default());
        }
    }

    // ---- For the app ----

    /// Passes a request of the app on to another device. Its number, to ask for the
    /// answer with. `group`: that of one that is not of this one.
    pub(crate) fn pass_on(
        &mut self,
        to: Member,
        group: Option<u16>,
        request: Vec<u8>,
        by: Vec<u8>,
    ) -> Option<u32> {
        let near = self.group.is_there(to);
        if !near && group.is_none_or(|group| Some(group) == self.group.lending.number()) {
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
        let question = w::Question {
            what: Some(w::QuestionWhat::PassedOn(request)),
            by,
        };
        let question = question.to_bytes();
        match group.filter(|_| !near) {
            None => self.group.talk.ask(now, to, ticket, question),
            Some(group) => self.ask_far(to, group, ticket, question),
        }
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
            self.group.tell(who, w::PacketWhat::Event(event.into()));
        }
    }

    /// The app is to look again, but there is nothing new to keep.
    pub(crate) fn news(&mut self) {
        self.group.view = self.group.view.wrapping_add(1);
    }
}

/// Bytes in letters, for the app.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let digit = |n: u8| char::from_digit(n.into(), 16).unwrap_or('0');
    bytes
        .iter()
        .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hs_cnc::{Kind, Tools};

    #[test]
    fn devices_know_when_they_do_not_understand_each_other() {
        assert_eq!(apart(LOWEST, VERSION), None);
        assert_eq!(apart(VERSION, VERSION + 3), None);
        assert_eq!(apart(VERSION + 1, VERSION + 3), Some(Apart::Newer));
        // One from before there were versions says none.
        assert_eq!(apart(0, LOWEST - 1), Some(Apart::Older));
    }

    #[test]
    fn devices_hear_of_every_tool() {
        let hear = |station| read_station("One".into(), station).unwrap().can;
        // From one of before machines had several.
        let laser = hear(w::Station {
            kind: w::Kind::LASER,
            spindle: 1000.0,
            ..w::Station::default()
        });
        assert_eq!(
            (laser.tools, laser.scale),
            (Tools::only(Kind::Laser), 1000.0)
        );
        // From one that knows of a tool that nobody here has thought of.
        let both = hear(w::Station {
            tools: [0, 2, 9].into(),
            scale: 255.0,
            ..w::Station::default()
        });
        let tools = Tools::only(Kind::Printer).with(Kind::Laser);
        assert_eq!((both.tools, both.scale, both.spindle), (tools, 255.0, 0.0));
    }
}
