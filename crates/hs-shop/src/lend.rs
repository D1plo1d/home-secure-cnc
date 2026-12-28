// SPDX-License-Identifier: AGPL-3.0-or-later

//! One queue over many groups: `docs/fleet.md`.
//!
//! A group is as many devices as can agree on something quickly, sixteen at most. A fleet has
//! any number of groups, and what is added on any device is made by all of them: a group whose
//! machines have nothing to do asks others for work, and gets a *lot*, some of one part. It
//! puts that into its own queue, and may give some of it on to the next one that asks. So work
//! spreads by doubling, and no device has to know of more than what its own group makes.
//!
//! **Nothing is made twice**, as both groups agree on each lot among themselves, one after
//! the other. The one that takes it writes it down first, and begins nothing of it. Then
//! the one that gives it writes down who has it, in the same record that says how many are
//! left; and only once it has said so does the other one begin. Every step can be said again
//! any number of times, by any device of the two groups.
//!
//! Nothing runs out: a lot is the other group's until that says how it came out, or a person
//! takes it back.

use crate::agree::{Lot, Origin, Place, Sheet, What};
use crate::group::{OtherStation, read_station};
use crate::queue::{File, HERE, Key, Member, Part, Share};
use crate::shop::{Files, Shop, View};
use crate::{Fit, wire};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message, PacketWhat};

/// To whom something is said outside of the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Far {
    /// Any device of another group, another one each time.
    Anyone,
    /// The devices of other groups that this one is linked with.
    Near,
    /// Any device of that group.
    Group(u16),
    /// This one, with which there was something to say a moment ago.
    Device(Member),
}

/// Milliseconds that a machine has to be without work before others are asked.
const IDLE_FOR: u32 = 3_000;
/// Between asking: at first, and at most.
const ASK: (u32, u32) = (2_000, 60_000);
/// How many are asked at a time. The oldest work of what they have is taken.
const ASKED: usize = 3;
/// How long they have to answer.
const ANSWER: u32 = 1_500;
/// After so many times for nothing a machine is offered what it needs other filament for.
const DRY: u32 = 4;
/// Between looking for somebody to give work to: at first, and at most.
const GIVE: (u32, u32) = (2_000, 60_000);
/// Between asking everybody, for what no machine here can make: at first, and at most.
const SEARCH: (u32, u32) = (60_000, 1_800_000);
/// Between saying how a lot stands: until it is heard at first and at most, and while nothing
/// changes.
const REPORT: (u32, u32, u32) = (1_000, 60_000, 300_000);
/// How often a group is asked whether a lot is this one's before that is given up.
const PATIENCE: u32 = 8;
/// After how long a group that has a lot is asked about it.
const QUIET: u32 = 900_000;
/// How long a device has to be on before it can say that there is no such thing.
const SETTLED: u32 = 60_000;
/// How many sorts of machines are told of, and how many things are remembered.
const SORTS: usize = 4;
const REMEMBERED: usize = 64;

/// How a lot that this group has stands with the one that gave it.
#[derive(Clone, Debug)]
struct Report {
    token: u64,
    /// A device of the other group's.
    with: Option<Member>,
    due: u32,
    tries: u32,
    /// What the other group knows.
    known: Option<(u16, bool)>,
    said: (u16, bool),
}

#[derive(Clone, Debug)]
struct Round {
    number: u32,
    until: u32,
    answers: usize,
    offers: Vec<(Member, w::Offer)>,
}

/// What a device remembers of other groups. None of it is missed after a restart.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lending {
    /// The number of this device's group in the fleet, if it is in one.
    number: Option<u16>,
    /// The time of day at some moment: seconds since 1970, and milliseconds here.
    clock: Option<(u32, u32)>,
    out: VecDeque<(Far, PacketWhat)>,
    round: Option<Round>,
    /// Since when machines have been without work.
    idle: Option<u32>,
    next_ask: u32,
    ask_wait: u32,
    dry: u32,
    next_give: u32,
    give_wait: u32,
    next_search: u32,
    search_wait: u32,
    /// What there was to give when that was last looked at.
    surplus: Option<(Key, u32)>,
    reports: Vec<Report>,
    /// Lots that there was nothing left for, and those that are over.
    refused: VecDeque<u64>,
    over: VecDeque<u64>,
    /// Who waits to hear whether they have one.
    asking: Vec<(u64, Member, w::OfPart)>,
    /// When somebody last said something about a lot of this group's.
    heard: Vec<(u64, u32)>,
    /// Searches heard of already.
    searches: VecDeque<u32>,
}

fn remember<T: PartialEq>(list: &mut VecDeque<T>, what: T) -> bool {
    if list.contains(&what) {
        return false;
    }
    if list.len() >= REMEMBERED {
        list.pop_front();
    }
    list.push_back(what);
    true
}

/// Whether two groups share their work: those whose numbers have the same upper six bits do.
/// (`home-safe/docs/protocols/cluster.md`, "Teams".)
fn is_team(a: u16, b: u32) -> bool {
    u32::from(a) != b && u32::from(a >> 10) == b >> 10
}

/// Whether a moment has come.
fn is_due(at: u32, now: u32) -> bool {
    at.wrapping_sub(now) as i32 <= 0
}

/// What a group calls a package that it has from another.
fn key_of(token: u64) -> Key {
    Key {
        home: token.to_be_bytes(),
        no: 0,
    }
}

fn token_of(key: Key) -> u64 {
    u64::from_be_bytes(key.home)
}

impl Lending {
    /// The next thing to say.
    fn tell(&mut self, to: Far, what: PacketWhat) {
        if self.out.len() < REMEMBERED {
            self.out.push_back((to, what));
        }
    }

    /// Seconds since 1970, or 0 if nobody has said.
    pub(crate) fn today(&self, now: u32) -> u32 {
        let since = |(then, at): (u32, u32)| then.wrapping_add(now.wrapping_sub(at) / 1000);
        self.clock.map_or(0, since)
    }

    /// Something was added here.
    pub(crate) fn news(&mut self, now: u32) {
        (self.next_give, self.give_wait) = (now, GIVE.0);
        (self.next_search, self.search_wait) = (now, SEARCH.0);
    }
}

impl<F: Files> Shop<F> {
    // ---- What `hs_device` asks and tells ----

    /// The number of this device's group in its fleet, or `None` if it is in none.
    pub fn set_number(&mut self, number: Option<u16>) {
        self.group.lending.number = number;
    }

    /// The time of day, in milliseconds since 1970. For `hs_device::Machine::clock`.
    pub fn set_clock(&mut self, unix_ms: u64) {
        let seconds = (unix_ms / 1000).try_into().unwrap_or(0);
        self.group.lending.clock = Some((seconds, self.group.now));
    }

    /// The next thing to say to a device of another group.
    pub fn say_far(&mut self) -> Option<(Far, Vec<u8>)> {
        let (to, what) = self.group.lending.out.pop_front()?;
        let packet = w::Packet { what: Some(what) };
        Some((to, packet.to_bytes()))
    }

    /// Something a device of another group said.
    pub fn hear_far(&mut self, from: Member, packet: &[u8]) {
        let Some(what) = w::Packet::decode(packet).and_then(|packet| packet.what) else {
            return;
        };
        let Some(number) = self.group.lending.number else {
            return;
        };
        let team = |group: u32| is_team(number, group);
        match what {
            // Somebody else's printers, and the owner has not said that they work together.
            PacketWhat::Idle(w::Idle { group, .. })
            | PacketWhat::Offer(w::Offer { group, .. })
            | PacketWhat::Take(w::Take { group, .. })
                if !team(group) => {}
            PacketWhat::Idle(idle) => self.others_idle(from, idle),
            PacketWhat::Offer(offer) => {
                if let Some(round) = &mut self.group.lending.round
                    && round.number == offer.number
                {
                    round.answers += 1;
                    if offer.count > 0 {
                        round.offers.push((from, offer));
                    }
                }
            }
            PacketWhat::Take(take) => _ = self.others_take(from, &take),
            PacketWhat::Taken(taken) => _ = self.others_took(from, &taken),
            PacketWhat::Search(search) => self.others_search(search),
            _ => {}
        }
    }

    // ---- Both sides ----

    /// Whether this is the device of its group that speaks for it. If two think so, some
    /// things are said twice.
    fn speaks(&self) -> bool {
        let group = &self.group;
        let mut others = group.others.iter().filter(|other| group.is_present(other));
        others.all(|other| other.id > group.me)
    }

    fn is_settled(&self) -> bool {
        let since = self.group.since;
        since.is_some_and(|since| self.group.now.wrapping_sub(since) >= SETTLED)
    }

    fn dice(&self) -> u32 {
        let mut bytes = [0; 4];
        if let Some((_, random)) = self.naming {
            random(&mut bytes);
        }
        u32::from_be_bytes(bytes)
    }

    /// Some of a time, so that not all groups do the same at once.
    fn about(&self, time: u32) -> u32 {
        time / 2 + self.dice() % time.max(1)
    }

    /// Goes on with everything that has to do with other groups.
    pub(crate) fn lend(&mut self) {
        let lending = &self.group.lending;
        if lending.number.is_none() || self.naming.is_none() || !self.group.board.decides() {
            return;
        }
        self.answer_asked();
        if !self.speaks() {
            self.group.lending.round = None;
            self.group.lending.reports.clear();
            return;
        }
        self.report();
        self.look_for_work();
        self.look_for_hands();
        self.look_after_lots();
    }

    // ---- The side that takes ----

    /// The machines that have nothing to do, and how many there are of each sort.
    fn idle(&self) -> Vec<(w::Station, u32)> {
        let mut sorts: Vec<(w::Station, u32)> = Vec::new();
        for view in self.views(true).filter(|view| view.idle && !view.resting) {
            let sort = w::Station {
                loaded: view.loaded.map(wire::from_material),
                left: view.left,
                swaps: view.swaps,
                by_hand: view.by_hand,
                ..wire::from_can(view.can)
            };
            // How much is left on each roll differs nearly always: the fullest counts.
            let same = |known: &w::Station| {
                let left = known.left;
                *known
                    == w::Station {
                        left,
                        ..sort.clone()
                    }
            };
            match sorts.iter().position(|(known, _)| same(known)) {
                Some(at) => {
                    let (known, count) = &mut sorts[at];
                    known.left = known.left.zip(sort.left).map(|(a, b)| a.max(b));
                    *count += 1;
                }
                None if sorts.len() < SORTS => sorts.push((sort, 1)),
                None => {}
            }
        }
        sorts
    }

    fn look_for_work(&mut self) {
        let now = self.group.now;
        let over = |round: &Round| is_due(round.until, now) || round.answers >= ASKED;
        if let Some(round) = self.group.lending.round.take_if(|round| over(round)) {
            let empty = round.offers.is_empty();
            // What was added first is made first.
            let first = |(_, offer): &(Member, w::Offer)| offer.added.wrapping_sub(1);
            if let Some((from, offer)) = round.offers.into_iter().min_by_key(first) {
                self.accept(from, &offer);
            }
            let wait = self.group.lending.ask_wait.max(ASK.0);
            let wait = if empty {
                (wait * 3 / 2).min(ASK.1)
            } else {
                ASK.0
            };
            let next = now.wrapping_add(self.about(wait));
            let lending = &mut self.group.lending;
            lending.dry = if empty { lending.dry + 1 } else { 0 };
            (lending.ask_wait, lending.next_ask) = (wait, next);
        }
        if self.group.lending.round.is_some() {
            return;
        }
        let machines = self.idle();
        if machines.is_empty() {
            let lending = &mut self.group.lending;
            (lending.idle, lending.dry, lending.ask_wait) = (None, 0, 0);
            return;
        }
        let since = *self.group.lending.idle.get_or_insert(now);
        // What is on its way may be enough.
        let coming = !self.group.board.given.is_empty() || self.is_waiting_for_lot();
        if now.wrapping_sub(since) < IDLE_FOR
            || coming
            || !is_due(self.group.lending.next_ask, now)
            || !self.group_has_room()
        {
            return;
        }
        self.ask_for_work(machines, &[Far::Anyone; ASKED]);
    }

    /// Whether there is a lot here of which nothing may be begun yet.
    fn is_waiting_for_lot(&self) -> bool {
        let mut packages = self.queue.packages.iter();
        let waits = |origin: Origin| !origin.settled;
        packages.any(|package| package.origin.is_some_and(waits))
    }

    fn ask_for_work(&mut self, machines: Vec<(w::Station, u32)>, whom: &[Far]) {
        let number = self.dice();
        let Some(group) = self.group.lending.number else {
            return;
        };
        let (machines, count) = machines.into_iter().unzip();
        let lending = &mut self.group.lending;
        let idle = w::Idle {
            group: group.into(),
            number,
            machines,
            count,
            loads: lending.dry >= DRY,
        };
        for to in whom {
            lending.tell(*to, PacketWhat::Idle(idle.clone()));
        }
        lending.round = Some(Round {
            number,
            until: self.group.now.wrapping_add(ANSWER),
            answers: ASKED - whom.len(),
            offers: Vec::new(),
        });
    }

    /// Writes down what somebody has offered. They hear of it once the group has it.
    fn accept(&mut self, from: Member, offer: &w::Offer) -> Option<()> {
        let mut token = [0; 8];
        (self.naming?.1)(&mut token);
        let key = key_of(u64::from_be_bytes(token));
        if key.home == HERE || self.group.board.knows(key) {
            return None;
        }
        let origin = Origin {
            group: offer.group.try_into().ok()?,
            of: wire::part(offer.of.as_ref()?)?,
            settled: false,
            since: (0, 0),
            first: None,
            each: 1,
            copies: 1,
        };
        let sheet = Sheet {
            rank: self.rank_at(true),
            copies: wire::u16_of(offer.count),
            held: false,
            list: wire::shared(&offer.list)?,
            origin: Some(origin),
            added: offer.added,
            rest: Vec::new(),
        };
        self.group.board.given.insert(key, sheet);
        self.group.lending.reports.push(Report {
            token: token_of(key),
            with: Some(from),
            due: self.group.now,
            tries: 0,
            known: None,
            said: (0, false),
        });
        Some(())
    }

    /// Tells the groups that this one has something from how it stands.
    fn report(&mut self) {
        let (now, me) = (self.group.now, self.group.me);
        let lots: Vec<(Key, Sheet)> = self
            .group
            .board
            .keys()
            .into_iter()
            .filter_map(|key| Some((key, self.group.board.package(key)?)))
            .filter(|(_, sheet)| sheet.origin.is_some())
            .collect();
        let known = |token| lots.iter().any(|(key, _)| token_of(*key) == token);
        self.group.lending.reports.retain(|r| known(r.token));
        for (key, sheet) in lots {
            // Until the group has it, it may still come to nothing.
            if !self.group.board.knows(key) {
                continue;
            }
            let (Some(origin), Some(group)) = (sheet.origin, self.group.lending.number) else {
                continue;
            };
            let part = origin.of.1 as u16;
            let tally = self.group.board.part(me, key, part);
            let made = tally.as_ref().map_or(0, |tally| tally.made());
            let busy = tally.is_some_and(|t| !t.claims.is_empty() || !t.lots.is_empty());
            let over = made >= sheet.copies && !busy && (origin.settled || sheet.copies == 0);
            let stands = (made, over);
            let token = token_of(key);
            let reports = &mut self.group.lending.reports;
            let at = match reports.iter().position(|r| r.token == token) {
                Some(at) => at,
                None => {
                    reports.push(Report {
                        token,
                        with: None,
                        due: now,
                        tries: 0,
                        known: None,
                        said: stands,
                    });
                    reports.len() - 1
                }
            };
            let report = &mut reports[at];
            if !origin.settled && report.tries >= PATIENCE {
                // Nothing is begun of it, so nothing is lost.
                self.group.board.add(Place::Package(key), What::Drop);
                self.refresh(key);
                continue;
            }
            if report.said != stands {
                (report.said, report.due, report.tries) = (stands, now, 0);
            }
            if !is_due(report.due, now) {
                continue;
            }
            // One that does not answer may be off: then it is any of its group.
            let to = match report.with {
                Some(with) if report.tries < 3 => Far::Device(with),
                _ => Far::Group(origin.group),
            };
            let wait = match report.known == Some(stands) && origin.settled {
                true => REPORT.2,
                false => (REPORT.0 << report.tries.min(6)).min(REPORT.1),
            };
            report.tries += 1;
            let due = now.wrapping_add(self.about(wait).max(wait.min(REPORT.0)));
            let lending = &mut self.group.lending;
            lending.reports[at].due = due;
            let take = w::Take {
                group: group.into(),
                token,
                of: Some(wire::from_part(origin.of)),
                count: sheet.copies.max(1).into(),
                made: made.into(),
                over,
                term: origin.since.0,
                since: origin.since.1,
            };
            lending.tell(to, PacketWhat::Take(take));
        }
    }

    /// How a lot stands with the group that it is from.
    fn others_took(&mut self, from: Member, taken: &w::Taken) -> Option<()> {
        let (now, me) = (self.group.now, self.group.me);
        let key = key_of(taken.token);
        let of = taken.of.as_ref()?;
        let board = &self.group.board;
        if !board.decides() {
            return None;
        }
        if !board.knows(key) {
            // They ask about one that is not here: it was never written down, or somebody has
            // taken it out.
            if taken.count > 0
                && !taken.over
                && self.is_settled()
                && !board.given.contains_key(&key)
            {
                let no = w::Take {
                    group: self.group.lending.number?.into(),
                    token: taken.token,
                    of: Some(of.clone()),
                    term: taken.term,
                    since: taken.since,
                    ..w::Take::default()
                };
                let lending = &mut self.group.lending;
                lending.tell(Far::Device(from), PacketWhat::Take(no));
            }
            return None;
        }
        let sheet = board.package(key)?;
        let origin = sheet.origin?;
        // An answer to what was asked before it was settled is not about that any more.
        if taken.count == 0 && origin.settled && (taken.term, taken.since) != origin.since {
            return None;
        }
        let part = origin.of.1 as u16;
        let tally = board.part(me, key, part);
        let is_making = tally.as_ref().is_some_and(|tally| !tally.claims.is_empty());
        let lots = tally.map_or_else(Vec::new, |tally| tally.lots);
        if taken.over || (taken.count == 0 && !is_making && lots.is_empty()) {
            let what = match origin.settled || taken.over {
                true => What::Remove,
                // Another device may have said yes meanwhile.
                false => What::Drop,
            };
            self.group.board.add(Place::Package(key), what);
            self.refresh(key);
            return None;
        }
        if taken.count == 0 {
            // It is not this group's to make any more. What is being made is finished.
            if sheet.copies > 0 {
                self.group.board.add(Place::Package(key), What::Copies(0));
            }
            if !lots.is_empty() {
                let tokens = lots.iter().map(|lot| lot.token).collect();
                let back = What::TakeBack(tokens);
                self.group.board.add(Place::Part(key, part), back);
            }
            self.refresh(key);
            return None;
        }
        if !origin.settled {
            let first = wire::first(taken.first);
            let (each, copies) = (wire::u16_of(taken.each), wire::u16_of(taken.copies));
            let settle = What::Settle {
                since: (taken.term, taken.since),
                count: wire::u16_of(taken.count),
                place: first.map(|first| (first, each, copies)),
            };
            self.group.board.add(Place::Package(key), settle);
            self.refresh(key);
        }
        let mut reports = self.group.lending.reports.iter_mut();
        if let Some(report) = reports.find(|r| r.token == taken.token) {
            (report.with, report.tries) = (Some(from), 0);
            report.known = Some((wire::u16_of(taken.made), false));
            if report.known == Some(report.said) && origin.settled {
                report.due = now.wrapping_add(REPORT.2);
            } else if origin.settled {
                report.due = now;
            }
        }
        None
    }

    // ---- The side that gives ----

    /// What there is for other groups, if one of these machines could make it as it is, or with
    /// other filament on: which part, and how many.
    fn spare(&self, views: &[(View<'_>, u16)], loads: bool) -> Option<(Key, u32, u16)> {
        if !self.group.board.decides() {
            return None;
        }
        self.queue.open().find_map(|(package, at, part)| {
            let Share::Shared(key) = package.share else {
                return None;
            };
            let settled = package.origin.is_none_or(|origin| origin.settled);
            let tally = self.group.board.known(key, at as u16)?;
            if !settled || part.wish.station.is_some() || !tally.has_room_for_lot() {
                return None;
            }
            let is_ready = |view: &View<'_>| self.fit_part(view, part).0 == Fit::Ready;
            // Whoever is free here makes it.
            let mut ours = self.views(true).filter(|view| view.idle && !view.resting);
            if ours.any(|view| is_ready(&view)) {
                return None;
            }
            let count = |fits: &dyn Fn(&View<'_>) -> bool| {
                let fit = views.iter().filter(|(view, _)| fits(view));
                fit.fold(0, |sum: u16, (_, count)| sum.saturating_add(*count))
            };
            let mut hands = count(&is_ready);
            // Nobody is asked to change filament for what goes on here as it is.
            if hands == 0 && loads && !self.views(false).any(|view| is_ready(&view)) {
                hands = count(&|view| matches!(self.fit_part(view, part).0, Fit::Load(_)));
            }
            if hands == 0 {
                return None;
            }
            let wanted = part.copies.saturating_mul(package.copies);
            let left = wanted.saturating_sub(part.made).saturating_sub(part.making);
            // Half of it: whoever gets it gives half of that on to the next.
            let count = hands.max(left.div_ceil(2)).min(left);
            (count > 0).then_some((key, at as u32, count))
        })
    }

    /// Somebody has machines without work.
    fn others_idle(&mut self, from: Member, idle: w::Idle) {
        let (Some(group), true) = (self.group.lending.number, self.group.board.decides()) else {
            return;
        };
        let counts = idle.count.into_iter().chain(core::iter::repeat(1));
        let stations: Vec<(OtherStation, u16)> = idle
            .machines
            .into_iter()
            .take(SORTS)
            .zip(counts)
            .filter_map(|(it, count)| Some((read_station(String::new(), it)?, wire::u16_of(count))))
            .collect();
        let views: Vec<(View<'_>, u16)> = stations
            .iter()
            .map(|(station, count)| (station.view(from), *count))
            .collect();
        let mut offer = w::Offer {
            group: group.into(),
            number: idle.number,
            ..w::Offer::default()
        };
        if let Some((key, at, count)) = self.spare(&views, idle.loads)
            && let Some(sheet) = self.group.board.package(key)
        {
            offer.count = count.into();
            offer.of = Some(wire::from_part((key, at)));
            offer.list = sheet.list.into();
            offer.added = sheet.added;
        }
        let lending = &mut self.group.lending;
        lending.tell(Far::Device(from), PacketWhat::Offer(offer));
    }

    /// How a lot is, for the group that has it.
    fn stands(&self, key: Key, at: u16, lot: &Lot) -> Option<w::Taken> {
        let board = &self.group.board;
        let (sheet, tally) = (board.package(key)?, board.known(key, at)?);
        let (term, since) = board.since(key, at)?;
        // What this group has from another itself counts as that one counts it.
        let (first, each, copies) = match sheet.origin {
            None => (lot.first, tally.copies, sheet.copies),
            Some(origin) => {
                let first = origin.first.zip(lot.first);
                let first = first.and_then(|(a, b)| a.checked_add(b));
                (first, origin.each, origin.copies)
            }
        };
        Some(w::Taken {
            group: self.group.lending.number?.into(),
            token: lot.token,
            count: lot.count.into(),
            made: lot.made.into(),
            over: false,
            term,
            since,
            first: wire::from_first(first),
            each: each.into(),
            copies: copies.into(),
            of: Some(wire::from_part((key, at.into()))),
        })
    }

    /// Somebody has a lot of this group's, or would like to.
    fn others_take(&mut self, from: Member, take: &w::Take) -> Option<()> {
        let of = take.of.as_ref()?;
        let (key, at) = wire::part(of)?;
        let at: u16 = at.try_into().ok()?;
        let (now, token) = (self.group.now, take.token);
        if !self.group.board.decides() {
            return None;
        }
        // It is not theirs, or it is over and this group knows.
        let answer = |over| {
            PacketWhat::Taken(w::Taken {
                token,
                over,
                made: take.made,
                term: take.term,
                since: take.since,
                of: Some(of.clone()),
                ..w::Taken::default()
            })
        };
        let to = Far::Device(from);
        if !self.group.board.knows(key) {
            if self.is_settled() && take.count > 0 {
                self.group.lending.tell(to, answer(false));
            }
            return None;
        }
        let tally = self.group.board.known(key, at)?;
        if let Some(lot) = tally.lots.iter().find(|lot| lot.token == token).copied() {
            let place = Place::Part(key, at);
            if take.count == 0 {
                self.group.board.add(place, What::TakeBack([token].into()));
                self.refresh(key);
                return None;
            }
            let heard = &mut self.group.lending.heard;
            heard.retain(|(known, _)| *known != token);
            heard.push((token, now));
            let made = wire::u16_of(take.made);
            if made > lot.made || take.over {
                self.group
                    .board
                    .add(place, What::Lent(token, made, take.over));
                self.refresh(key);
            } else if let Some(stands) = self.stands(key, at, &lot) {
                self.group.lending.tell(to, PacketWhat::Taken(stands));
            }
            return None;
        }
        if take.count == 0 {
            return None;
        }
        if take.term > 0 || take.since > 0 {
            // This device may not have heard yet that they have it.
            if self.group.board.since(key, at)? >= (take.term, take.since) {
                self.group.lending.tell(to, answer(take.over));
            }
            return None;
        }
        let lending = &mut self.group.lending;
        if lending.refused.contains(&token) {
            lending.tell(to, answer(false));
        } else if !lending.over.contains(&token)
            && !lending.asking.iter().any(|(known, ..)| *known == token)
        {
            lending.asking.push((token, from, of.clone()));
            let what = What::Lend(token, take.group.try_into().ok()?, wire::u16_of(take.count));
            self.group.board.add(Place::Part(key, at), what);
        }
        None
    }

    /// The group has said whether another one gets a lot.
    pub(crate) fn lent(&mut self, token: u64, done: bool) {
        if !done {
            remember(&mut self.group.lending.refused, token);
        }
    }

    /// Tells those who wait whether they have it, once this device knows.
    fn answer_asked(&mut self) {
        for (token, to, of) in core::mem::take(&mut self.group.lending.asking) {
            let Some((key, at)) = wire::part(&of) else {
                continue;
            };
            let tally = self.group.board.known(key, at as u16);
            let lot = tally.and_then(|t| t.lots.iter().find(|lot| lot.token == token));
            let stands = lot.and_then(|lot| self.stands(key, at as u16, lot));
            let lending = &mut self.group.lending;
            if let Some(stands) = stands {
                lending.heard.push((token, self.group.now));
                lending.tell(Far::Device(to), PacketWhat::Taken(stands));
            } else if lending.refused.contains(&token) {
                let no = w::Taken {
                    token,
                    of: Some(of),
                    ..w::Taken::default()
                };
                lending.tell(Far::Device(to), PacketWhat::Taken(no));
            } else {
                lending.asking.push((token, to, of));
            }
        }
    }

    /// Asks about lots that nobody has said anything about for long.
    fn look_after_lots(&mut self) {
        let now = self.group.now;
        let mut lots: Vec<(Key, u16, Lot)> = Vec::new();
        for package in &self.queue.packages {
            let Share::Shared(key) = package.share else {
                continue;
            };
            for at in 0..package.parts.len() as u16 {
                let tally = self.group.board.known(key, at);
                let given = tally.map_or(&[][..], |tally| &tally.lots);
                lots.extend(given.iter().map(|lot| (key, at, *lot)));
            }
        }
        let heard = &mut self.group.lending.heard;
        for (token, _) in heard.extract_if(.., |(token, _)| {
            !lots.iter().any(|(_, _, lot)| lot.token == *token)
        }) {
            remember(&mut self.group.lending.over, token);
        }
        for (key, at, lot) in lots {
            let heard = &mut self.group.lending.heard;
            let since = match heard.iter_mut().find(|(token, _)| *token == lot.token) {
                Some((_, since)) => since,
                None => {
                    heard.push((lot.token, now));
                    continue;
                }
            };
            if now.wrapping_sub(*since) < QUIET {
                continue;
            }
            *since = now;
            if let Some(stands) = self.stands(key, at, &lot) {
                let to = Far::Group(lot.group);
                self.group.lending.tell(to, PacketWhat::Taken(stands));
            }
        }
    }

    /// Looks for machines for what this group cannot begin now.
    fn look_for_hands(&mut self) {
        let now = self.group.now;
        let is_free = |view: &View<'_>| view.idle && !view.resting;
        let ready = |view: &View<'_>, part: &Part| self.fit_part(view, part).0 == Fit::Ready;
        let open = self.queue.open().find_map(|(package, at, part)| {
            let Share::Shared(key) = package.share else {
                return None;
            };
            let settled = package.origin.is_none_or(|origin| origin.settled);
            let tally = self.group.board.known(key, at as u16)?;
            let may = settled && part.wish.station.is_none() && tally.has_room_for_lot();
            let busy = !self.views(true).any(|v| is_free(&v) && ready(&v, part));
            (may && busy).then(|| (key, at as u32, part.clone()))
        });
        let Some((key, at, part)) = open else {
            self.group.lending.surplus = None;
            return;
        };
        let lending = &self.group.lending;
        // Something else than before: whoever had enough then may not have now.
        let is_new = lending.surplus != Some((key, at));
        let give = is_new || is_due(lending.next_give, now);
        // Everybody is asked only for what has no machine here at all.
        let has_machine = || {
            let mut all = self.views(true).filter(|view| !view.resting);
            all.any(|view| ready(&view, &part))
        };
        let search = (is_new || is_due(lending.next_search, now)) && !has_machine();
        if !give && !search {
            return;
        }
        let file = part.files.iter().find_map(|id| self.queue.file(*id));
        let (Some(file), Some(group)) = (file, lending.number) else {
            return;
        };
        let what = w::Search {
            group: group.into(),
            device: self.group.me.into(),
            number: self.dice(),
            needs: Some(wire::from_needs(&file.needs)),
            wish: Some(wire::from_wish(&part.wish)),
            like: file.like.iter().take(SORTS).map(wire::from_can).collect(),
            pass_on: search,
        };
        if is_new {
            let lending = &mut self.group.lending;
            lending.surplus = Some((key, at));
            (lending.give_wait, lending.search_wait) = (GIVE.0, SEARCH.0);
        }
        let lending = &self.group.lending;
        let (due, again) = (
            self.about(lending.give_wait),
            self.about(lending.search_wait),
        );
        let lending = &mut self.group.lending;
        if give {
            lending.next_give = now.wrapping_add(due);
            lending.give_wait = (lending.give_wait.max(GIVE.0) * 2).min(GIVE.1);
        }
        if search {
            lending.next_search = now.wrapping_add(again.max(SEARCH.0 / 2));
            lending.search_wait = (lending.search_wait.max(SEARCH.0) * 2).min(SEARCH.1);
            remember(&mut lending.searches, what.number);
        }
        let to = if search { Far::Near } else { Far::Anyone };
        lending.tell(to, PacketWhat::Search(what));
    }

    /// Somebody looks for a machine.
    fn others_search(&mut self, search: w::Search) {
        let speaks = self.speaks();
        let lending = &mut self.group.lending;
        if !remember(&mut lending.searches, search.number) {
            return;
        }
        let theirs = lending
            .number
            .is_some_and(|ours| is_team(ours, search.group));
        if search.pass_on {
            lending.tell(Far::Near, PacketWhat::Search(search.clone()));
        } else if !speaks {
            let others = self.group.others.iter();
            let present = others.filter(|other| self.group.is_present(other));
            if let Some(first) = present.map(|other| other.id).min() {
                let lending = &mut self.group.lending;
                lending.tell(Far::Device(first), PacketWhat::Search(search));
            }
            return;
        }
        if !theirs || !speaks || !self.group.board.decides() || !self.group_has_room() {
            return;
        }
        let busy = self.group.lending.round.is_some() || self.is_waiting_for_lot();
        let (Some(needs), Ok(group)) =
            (search.needs.and_then(wire::needs), search.group.try_into())
        else {
            return;
        };
        let Some(wish) = wire::wish(search.wish.unwrap_or_default()) else {
            return;
        };
        let like: Vec<_> = search.like.iter().filter_map(wire::can).collect();
        let file = File {
            id: 0,
            name: String::new(),
            len: 0,
            needs,
            only: (!like.is_empty()).then(Vec::new),
            like,
            own: false,
            here: false,
            shared: None,
        };
        let part = Part {
            wish,
            ..Part::default()
        };
        let mut free = self.views(true).filter(|view| view.idle && !view.resting);
        let fits = free.any(|view| view.fit_now(&file, &part) == Fit::Ready);
        drop(free);
        if fits && !busy {
            let machines = self.idle();
            self.ask_for_work(machines, &[Far::Group(group)]);
        }
    }

    /// A person takes back what other groups were to make of a part. Whether there was any.
    pub(crate) fn take_back(&mut self, id: u32, at: usize) -> bool {
        let mut packages = self.queue.packages.iter();
        let key = packages.find(|p| p.id == id).and_then(|p| p.share.key());
        let tally = key.and_then(|key| self.group.board.known(key, at as u16));
        let lots = tally.map_or(&[][..], |tally| &tally.lots);
        let tokens: Vec<u64> = lots.iter().map(|lot| lot.token).collect();
        !tokens.is_empty() && self.change_part(id, at, What::TakeBack(tokens))
    }
}
