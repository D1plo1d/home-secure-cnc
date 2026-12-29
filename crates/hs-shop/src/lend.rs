// SPDX-License-Identifier: AGPL-3.0-or-later

//! One queue over many groups: `docs/fleet.md`.
//!
//! A group is as many devices as can agree on something quickly, sixteen at most. A fleet has
//! any number of groups, and what is added on any device is made by all of them. All know the
//! jobs that there are and their order (`line.rs`). A group with a machine that is free asks for
//! the first job that it could make, where that was added, and gets a *lot*, some of one part.
//! It puts that into its own queue, and may give some of it on to the next one that asks. So work
//! spreads by doubling, and no group has to count more than what it makes and gives itself.
//!
//! If a hundred ask for a job of which there is one, whoever was asked says to the second which
//! job is next, and to the third which one is after that. So what is first in the line is begun
//! first, and all of them have something to do at once.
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
use crate::line::{From, Order};
use crate::queue::{HERE, Key, Member, Share, Which};
use crate::shop::{Files, Shop, View};
use crate::sure::To;
use crate::{Fit, wire};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message, PacketWhat};

/// Something on its way out.
#[derive(Clone, Debug)]
enum Say {
    New(PacketWhat),
    Again(w::Packet),
}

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

/// Milliseconds that a machine is free before others are asked: more may be in that moment.
const IDLE_FOR: u32 = 300;
/// How long there has to be nothing for a machine until it is offered what it needs other
/// filament for.
const DRY: u32 = 20_000;
/// How long to wait for an answer, and how often to ask the same again: a link may have to be
/// made first.
const ANSWER: u32 = 2_500;
const TRIES: u32 = 4;
/// How long to wait for what has been offered, before something else is looked for.
pub(crate) const COMES: u32 = 15_000;
/// Until asking again while it is being settled who has what.
const AGAIN: u32 = 600;
/// Through how many groups to follow a job.
const HOPS: u32 = 16;
/// How long a job is passed over that is spoken for, and one whose group does not answer: at
/// first and at most.
const SPOKEN_FOR: u32 = 4_000;
const AWAY: (u32, u32) = (30_000, 600_000);
/// Between telling a job's group what there is of it here: at first, and while there is some that
/// nobody has begun, and how long that holds. The rest is said ten times as seldom, and holds as
/// long. A device that has just begun to speak for its group waits so long until it is sure that
/// there is none.
const HOLDS: (u32, u32, u32) = (300, 12_000, 30_000);
const SURE: u32 = 15_000;
/// How long to wait for what no group says it has. After that it is with one that is off.
const ON_ITS_WAY: u32 = 10_000;
/// How long what was offered is kept, and what somebody was sent to another group for.
const KEPT: u32 = 4_000;
/// The same for another group's job: that one knows more about it, and may send them on.
const SENT_ON: u32 = 1_500;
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
/// The most that waits to be said.
const WAITING: usize = 400;

/// How a lot that this group has stands with the one that gave it.
#[derive(Clone, Debug)]
struct Report {
    token: u64,
    /// When this device first knew of it.
    since: u32,
    /// A device of the other group's.
    with: Option<Member>,
    due: u32,
    tries: u32,
    /// What the other group knows.
    known: Option<(u16, bool)>,
    said: (u16, bool),
}

/// Looking for something to make.
#[derive(Clone, Debug)]
struct Round {
    number: u32,
    until: u32,
    /// The first job that these machines could make.
    job: Key,
    /// The group that is asked for it.
    group: u16,
    machines: Vec<(w::Station, u32)>,
    loads: bool,
    tries: u32,
    hops: u32,
}

/// Something that is as good as somebody's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    /// Of a part of a package that this group has.
    Here(Key, u16),
    /// Of a job of this group's, and another group has it now.
    At(Key, u16),
    /// Of another group's job.
    Next(Key),
}

/// For whom, and until when.
#[derive(Clone, Debug)]
struct Kept {
    whom: Member,
    what: Thing,
    count: u16,
    /// How many of it they begin with at once. The others are for the next to ask.
    hands: u16,
    until: u32,
    /// Their group, and the lots that there were then: once there is another one of theirs, it
    /// is that.
    group: u16,
    lots: Vec<u64>,
    /// How many of that job they had.
    had: u32,
}

/// How many of each part of a job a group has that nobody has begun, and with those that it is
/// making or has made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Has {
    left: Vec<u32>,
    all: Vec<u32>,
}

/// A group that has some of a job.
#[derive(Clone, Debug)]
struct Holder {
    job: Key,
    group: u16,
    /// Which device said so, and which time that was.
    said: (Vec<u8>, u32),
    has: Has,
    heard: u32,
}

impl Holder {
    /// Whether what they have said still holds.
    fn is_there(&self, now: u32) -> bool {
        let lasts = HOLDS.2
            * if self.has.left.iter().any(|left| *left > 0) {
                1
            } else {
                10
            };
        now.wrapping_sub(self.heard) < lasts
    }
}

/// What there is of a job that no group says it has, of each part, and since when.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Between {
    job: Key,
    parts: Vec<u32>,
    since: u32,
    /// Whether that is so long ago that nobody waits for it any more.
    lost: bool,
}

/// Somebody who has asked for a lot, and waits to hear whether they have it.
#[derive(Clone, Debug)]
struct Asking {
    token: u64,
    whom: Member,
    of: w::OfPart,
    count: u16,
}

/// What a device remembers of other groups. None of it is missed after a restart.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lending {
    /// The number of this device's group in the fleet, if it is in one.
    number: Option<u16>,
    /// The time of day at some moment: seconds since 1970, and milliseconds here.
    clock: Option<(u32, u32)>,
    out: VecDeque<(Far, Say)>,
    round: Option<Round>,
    /// Since when machines have been without work, and since when there has been nothing for
    /// them.
    idle: Option<u32>,
    dry: Option<u32>,
    next_ask: u32,
    /// What there was when that was looked at last, if there was nothing to ask for.
    nothing: Option<(u32, u32, u32)>,
    kept: Vec<Kept>,
    /// Who has some of this group's jobs, and what is on its way.
    holders: Vec<Holder>,
    between: Vec<Between>,
    /// Since when this device speaks for its group, and whether that is long enough.
    speaks: Option<u32>,
    sure: bool,
    /// What this group has of others', as it was told last, and when.
    told: Vec<(Key, Has, u32)>,
    /// How often it was told.
    turn: u32,
    /// Jobs whose groups did not answer, and how often.
    away: Vec<(Key, u32)>,
    /// How often in a row a job was sent for in vain.
    vain: Option<(Key, u32)>,
    reports: Vec<Report>,
    /// Lots that there was nothing left for, and those that are over.
    refused: VecDeque<u64>,
    over: VecDeque<u64>,
    /// Who waits to hear whether they have one.
    asking: Vec<Asking>,
    /// When somebody last said something about a lot of this group's.
    heard: Vec<(u64, u32)>,
    /// What has been done once and is not to be done again.
    done: VecDeque<u32>,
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
    u32::from(a >> 10) == b >> 10
}

/// Whether a moment has come.
fn is_due(at: u32, now: u32) -> bool {
    at.wrapping_sub(now) as i32 <= 0
}

/// Whether two machines are the same but for how much filament is left.
fn is_alike(a: &w::Station, b: &w::Station) -> bool {
    let mut b = b.clone();
    b.left = a.left;
    for (b, a) in b.more.iter_mut().zip(&a.more) {
        b.left = a.left;
    }
    *a == b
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
    pub(crate) fn tell(&mut self, to: Far, what: PacketWhat) {
        if self.out.len() < WAITING {
            self.out.push_back((to, Say::New(what)));
        }
    }

    /// Something that was said before.
    pub(crate) fn tell_packet(&mut self, to: Far, packet: w::Packet) {
        if self.out.len() < WAITING {
            self.out.push_back((to, Say::Again(packet)));
        }
    }

    pub(crate) fn number(&self) -> Option<u16> {
        self.number
    }

    /// Whether a number has not come before.
    pub(crate) fn is_new(&mut self, number: u32) -> bool {
        remember(&mut self.done, number)
    }

    pub(crate) fn forget(&mut self, number: u32) {
        self.done.retain(|known| *known != number);
    }

    /// Seconds since 1970, or 0 if nobody has said.
    pub(crate) fn today(&self, now: u32) -> u32 {
        let since = |(then, at): (u32, u32)| then.wrapping_add(now.wrapping_sub(at) / 1000);
        self.clock.map_or(0, since)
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
        let (to, say) = self.group.lending.out.pop_front()?;
        let packet = match say {
            Say::New(what) => self.group.sure.packet(To::Far(to), what),
            Say::Again(packet) => packet,
        };
        Some((to, packet.to_bytes()))
    }

    /// Something a device of another group said.
    pub fn hear_far(&mut self, from_id: Member, packet: &[u8]) {
        let Some(packet) = w::Packet::decode(packet) else {
            return;
        };
        let wants = packet.wants;
        let Some(what) = packet.what else {
            return;
        };
        let Some(number) = self.group.lending.number else {
            return;
        };
        let from = From::Far(from_id);
        let group = match &what {
            PacketWhat::Idle(w::Idle { group, .. })
            | PacketWhat::Offer(w::Offer { group, .. })
            | PacketWhat::Take(w::Take { group, .. })
            | PacketWhat::Listed(w::Listed { group, .. })
            | PacketWhat::Digest(w::Digest { group, .. })
            | PacketWhat::Known(w::Known { group, .. })
            | PacketWhat::Lacks(w::Lacks { group, .. })
            | PacketWhat::JobChange(w::JobChange { group, .. })
            | PacketWhat::Survey(w::Survey { group, .. })
            | PacketWhat::Holds(w::Holds { group, .. })
            | PacketWhat::Relay(w::Relay { group, .. }) => Some(*group),
            // Answers to something that this one has said.
            _ => None,
        };
        // Somebody else's printers, and the owner has not said that they work together.
        if group.is_some_and(|group| !is_team(number, group)) {
            return;
        }
        if let PacketWhat::Digest(digest) = &what
            && let Ok(group) = digest.group.try_into()
        {
            let now = self.group.now;
            self.group.farm.remember(now, group, digest.devices);
        }
        if group.is_some_and(|group| group != number.into()) {
            let is_first = !self.has_others();
            self.group.line.heard = Some(self.group.now);
            if is_first {
                self.news();
            }
        }
        if wants != 0 {
            let got = PacketWhat::Got(w::Got { number: wants });
            self.group.lending.tell(Far::Device(from_id), got);
            if !self.group.sure.is_new(from_id, wants) {
                return;
            }
        }
        match what {
            PacketWhat::Got(got) => self.group.sure.got(got.number),
            PacketWhat::Idle(idle) => self.others_idle(from_id, None, idle),
            PacketWhat::Offer(offer) => self.offered(from_id, &offer),
            PacketWhat::Take(take) => _ = self.others_take(from_id, &take),
            PacketWhat::Taken(taken) => _ = self.others_took(from_id, &taken),
            PacketWhat::Holds(holds) => self.others_hold(false, holds),
            PacketWhat::Survey(survey) => self.hear_survey(from, survey),
            PacketWhat::Surveyed(surveyed) => self.hear_surveyed(from_id, surveyed),
            PacketWhat::Relay(relay) => self.relay(from, relay),
            PacketWhat::PassedOver(_) => {}
            what => self.hear_line(from, what),
        }
    }

    /// Something of all this that another device of the group said.
    pub(crate) fn hear_mate(&mut self, from: Member, what: PacketWhat) {
        match what {
            PacketWhat::Got(got) => self.group.sure.got(got.number),
            PacketWhat::Idle(idle) => {
                if let Some(whom) = wire::member(&idle.device) {
                    self.others_idle(whom, Some(from), idle);
                }
            }
            // For somebody who had asked this one.
            PacketWhat::Offer(offer) => {
                if let Some(whom) = wire::member(&offer.device) {
                    let offer = w::Offer {
                        device: Vec::new(),
                        ..offer
                    };
                    let lending = &mut self.group.lending;
                    lending.tell(Far::Device(whom), PacketWhat::Offer(offer));
                }
            }
            PacketWhat::Holds(holds) => self.others_hold(true, holds),
            PacketWhat::Survey(survey) => self.hear_survey(From::Mate(from), survey),
            PacketWhat::Surveyed(surveyed) => self.hear_surveyed(from, surveyed),
            PacketWhat::Relay(relay) => self.relay(From::Mate(from), relay),
            what => self.hear_line(From::Mate(from), what),
        }
    }

    // ---- Both sides ----

    /// Whether this is the device of its group that speaks for it. If two think so, some
    /// things are said twice.
    pub(crate) fn speaks(&self) -> bool {
        let group = &self.group;
        let mut others = group.others.iter().filter(|other| group.is_present(other));
        others.all(|other| other.id > group.me)
    }

    pub(crate) fn is_settled(&self) -> bool {
        let since = self.group.since;
        since.is_some_and(|since| self.group.now.wrapping_sub(since) >= SETTLED)
    }

    pub(crate) fn dice(&self) -> u32 {
        let mut bytes = [0; 4];
        if let Some((_, random)) = self.naming {
            random(&mut bytes);
        }
        u32::from_be_bytes(bytes)
    }

    /// Some of a time, so that not all groups do the same at once.
    pub(crate) fn about(&self, time: u32) -> u32 {
        time / 2 + self.dice() % time.max(1)
    }

    /// Goes on with everything that has to do with other groups.
    #[inline(never)]
    pub(crate) fn lend(&mut self) {
        let lending = &self.group.lending;
        if lending.number.is_none() || self.naming.is_none() || !self.group.board.decides() {
            return;
        }
        self.answer_asked();
        if !self.speaks() {
            let lending = &mut self.group.lending;
            lending.round = None;
            lending.reports.clear();
            lending.told.clear();
            lending.holders.clear();
            lending.between.clear();
            lending.speaks = None;
            return;
        }
        let now = self.group.now;
        self.group.lending.speaks.get_or_insert(now);
        let sure = self.is_sure();
        if core::mem::replace(&mut self.group.lending.sure, sure) != sure {
            // From now on it is what the others say that is shown.
            self.group.line.rev = self.group.line.rev.wrapping_add(1);
            self.news();
        }
        self.report();
        self.tell_holds();
        self.count_between();
        self.look_for_work();
        self.look_after_lots();
    }

    // ---- The side that takes ----

    /// The machines of the group that have nothing to do. One that has just got something may
    /// not have said so yet, but the records do.
    fn without_work(&self) -> impl Iterator<Item = View<'_>> {
        let board = &self.group.board;
        let mut busy: Vec<Which> = Vec::new();
        for package in &self.queue.packages {
            let Share::Shared(key) = package.share else {
                continue;
            };
            let tallies = (0..package.parts.len()).filter_map(|at| board.known(key, at as u16));
            busy.extend(tallies.flat_map(|tally| tally.claims.iter().map(|claim| claim.by)));
        }
        self.views(true).filter(move |view| {
            let which = Which {
                device: self.group.absolute(view.which.device),
                ..view.which
            };
            view.idle && !view.resting && !busy.contains(&which)
        })
    }

    /// The machines that have nothing to do, and how many there are of each sort.
    fn idle(&self) -> Vec<(w::Station, u32)> {
        let mut sorts: Vec<(w::Station, u32)> = Vec::new();
        for view in self.without_work() {
            let sort = w::Station {
                swaps: view.swaps,
                by_hand: view.by_hand,
                ..wire::from_can(view.can)
            };
            let sort = crate::group::from_ons(&view.on, sort);
            // How much is left on each roll differs nearly always: the fullest counts.
            match sorts.iter().position(|(known, _)| is_alike(known, &sort)) {
                Some(at) => {
                    let (known, count) = &mut sorts[at];
                    let most = |a: Option<f32>, b| a.zip(b).map(|(a, b): (f32, _)| a.max(b));
                    known.left = most(known.left, sort.left);
                    for (known, spot) in known.more.iter_mut().zip(&sort.more) {
                        known.left = most(known.left, spot.left);
                    }
                    *count += 1;
                }
                None if sorts.len() < SORTS => sorts.push((sort, 1)),
                None => {}
            }
        }
        sorts
    }

    /// Asks for the first job in the line that a machine without work could make.
    fn look_for_work(&mut self) {
        let now = self.group.now;
        if let Some(round) = self.group.lending.round.take_if(|r| is_due(r.until, now)) {
            // Nobody has answered.
            return self.ask_again(round);
        }
        if self.group.lending.round.is_some() || !is_due(self.group.lending.next_ask, now) {
            return;
        }
        let state = (self.group.line.rev, self.seen());
        let known = self.group.lending.nothing;
        if known.is_some_and(|(at, rev, seen)| (rev, seen) == state && now.wrapping_sub(at) < 1_000)
        {
            return;
        }
        let mut machines = self.idle();
        if machines.is_empty() {
            let lending = &mut self.group.lending;
            (lending.idle, lending.dry) = (None, None);
            return;
        }
        // Some of them have something on its way already.
        let mut coming = self.coming();
        for (_, count) in &mut machines {
            let less = coming.min(*count);
            (*count, coming) = (*count - less, coming - less);
        }
        machines.retain(|(_, count)| *count > 0);
        if machines.is_empty() {
            return;
        }
        let since = *self.group.lending.idle.get_or_insert(now);
        if now.wrapping_sub(since) < IDLE_FOR || !self.group_has_room() {
            return;
        }
        let found = self.first_for(&machines, false);
        let dry = &mut self.group.lending.dry;
        let found = match found {
            Some(found) => {
                *dry = None;
                Some((found, false))
            }
            None if now.wrapping_sub(*dry.get_or_insert(now)) >= DRY => {
                self.first_for(&machines, true).map(|found| (found, true))
            }
            None => None,
        };
        let Some(((job, sorts), loads)) = found else {
            self.group.lending.nothing = Some((now, state.0, state.1));
            return;
        };
        let machines = machines.into_iter().zip(sorts);
        let round = Round {
            number: self.dice(),
            until: now,
            job,
            group: 0,
            machines: machines.filter_map(|(m, fits)| fits.then_some(m)).collect(),
            loads,
            tries: 0,
            hops: 0,
        };
        self.ask_where_it_is(round);
    }

    /// The first job in the line that one of these machines could begin with, if that comes
    /// before what there is for it here, and which of them could.
    fn first_for(&self, machines: &[(w::Station, u32)], loads: bool) -> Option<(Key, Vec<bool>)> {
        let mut found: Vec<Option<(Order, Key)>> = Vec::new();
        for (machine, _) in machines {
            let Some(station) = read_station(String::new(), machine.clone()) else {
                found.push(None);
                continue;
            };
            let view = station.view(HERE);
            // What there is here somebody will begin with.
            let ours = self.queue.open().find(|(package, _, part)| {
                let is_free = matches!(package.share, Share::Shared(_))
                    && package.origin.is_none_or(|origin| origin.settled)
                    && !self.is_stopped(package);
                let fit = is_free.then(|| self.fit_part(&view, part).0);
                match fit {
                    Some(Fit::Ready) => true,
                    Some(Fit::Load(_)) => loads,
                    _ => false,
                }
            });
            let until = ours.map(|(package, ..)| self.order_of(package));
            let ahead = self.ahead(&view, until, loads);
            found.push(ahead.map(|job| (job.order(), job.key)));
        }
        let (_, first) = found.iter().flatten().min()?;
        let fits = found
            .iter()
            .map(|one| one.is_some_and(|(_, job)| job == *first));
        Some((*first, fits.collect()))
    }

    /// How many copies there are in lots of which nothing can be begun yet: it is not settled,
    /// or what it consists of has not come.
    fn coming(&self) -> u32 {
        let now = self.group.now;
        let lots = self.group.lending.reports.iter();
        let lots = lots.filter(|report| now.wrapping_sub(report.since) < COMES);
        let coming = lots.filter_map(|report| {
            let key = key_of(report.token);
            let sheet = self.group.board.package(key)?;
            let mut packages = self.queue.packages.iter();
            let here = packages.any(|package| {
                package.share == Share::Shared(key) && package.origin.is_some_and(|o| o.settled)
            });
            (!here).then_some(u32::from(sheet.copies))
        });
        coming.sum()
    }

    // ---- Who has some that nobody has begun ----

    /// What this group has of a job, but for what there is of its own jobs where they were added.
    fn held_of(&self, job: Key) -> Has {
        let mut has = Has::default();
        for package in &self.queue.packages {
            let (Share::Shared(key), Some(origin)) = (package.share, package.origin) else {
                continue;
            };
            // Before it is settled it is still the other group's.
            if origin.job != job || !origin.settled {
                continue;
            }
            let at = origin.of.1 as usize;
            let (Some(part), Some(tally)) = (
                package.parts.get(at),
                self.group.board.known(key, at as u16),
            ) else {
                continue;
            };
            if has.left.len() <= at {
                has.left.resize(at + 1, 0);
                has.all.resize(at + 1, 0);
            }
            // For those that machines here are about to begin, nobody else has to come.
            has.left[at] += match tally.left(package.copies) {
                0 => 0,
                left => left.saturating_sub(self.hands_for(part)),
            };
            let given: u32 = tally.lots.iter().map(|lot| u32::from(lot.count)).sum();
            has.all[at] += u32::from(package.copies).saturating_sub(given);
        }
        if has.all.iter().all(|all| *all == 0) {
            has = Has::default();
        }
        has
    }

    fn tell_holds(&mut self) {
        let now = self.group.now;
        let Some(group) = self.group.lending.number else {
            return;
        };
        let mut jobs: Vec<Key> = Vec::new();
        let guests = self.queue.packages.iter().filter_map(|p| p.origin);
        let told = self.group.lending.told.iter().map(|(job, ..)| *job);
        for job in guests.map(|origin| origin.job).chain(told) {
            if !jobs.contains(&job) {
                jobs.push(job);
            }
        }
        for job in jobs {
            let mut known = self.group.lending.told.iter();
            let known = known.rfind(|(known, ..)| *known == job);
            let since = known.map(|(.., at)| now.wrapping_sub(*at));
            if since.is_some_and(|since| since < HOLDS.0) {
                continue;
            }
            let has = self.held_of(job);
            let sum = |of: &[u32]| of.iter().sum::<u32>();
            // While there are many that are not begun it does not matter how many exactly.
            let near = |a: u32, b: u32| a.abs_diff(b) * 8 <= a.min(b);
            let same = match known {
                None => has.all.is_empty(),
                Some((_, was, _)) => was.all == has.all && near(sum(&was.left), sum(&has.left)),
            };
            let lasts = HOLDS.1 * if sum(&has.left) > 0 { 1 } else { 10 };
            if same && (has.all.is_empty() || since.is_some_and(|since| since < lasts)) {
                continue;
            }
            let lending = &mut self.group.lending;
            lending.told.retain(|(known, ..)| *known != job);
            if !has.all.is_empty() {
                lending.told.push((job, has.clone(), now));
            }
            lending.turn = lending.turn.wrapping_add(1);
            let holds = w::Holds {
                device: self.group.me.into(),
                turn: self.group.lending.turn,
                group: group.into(),
                job: Some(wire::from_key(job)),
                left: has.left,
                all: has.all,
            };
            self.send_holds(job, holds);
        }
    }

    fn send_holds(&mut self, job: Key, holds: w::Holds) {
        match self.group.line.get(job).map(|job| job.group) {
            Some(home) if Some(home) == self.group.lending.number => {
                self.others_hold(false, holds);
            }
            Some(home) => {
                let lending = &mut self.group.lending;
                lending.tell(Far::Group(home), PacketWhat::Holds(holds));
            }
            None => {}
        }
    }

    fn others_hold(&mut self, from_mate: bool, holds: w::Holds) {
        if self.speaks() {
            self.learn_holder(holds);
        } else if !from_mate && let Some(first) = self.speaker() {
            self.group.tell(first, PacketWhat::Holds(holds));
        }
    }

    /// The device that speaks for the group, if it is another one.
    pub(crate) fn speaker(&self) -> Option<Member> {
        let others = self.group.others.iter();
        let present = others.filter(|other| self.group.is_present(other));
        present.map(|other| other.id).min()
    }

    fn learn_holder(&mut self, holds: w::Holds) {
        let now = self.group.now;
        let Some(job) = holds.job.as_ref().and_then(wire::key) else {
            return;
        };
        let holders = &mut self.group.lending.holders;
        let known = holders
            .iter()
            .find(|known| (known.job, u32::from(known.group)) == (job, holds.group));
        let late = |known: &Holder| {
            known.said.0 == holds.device && (holds.turn.wrapping_sub(known.said.1) as i32) < 0
        };
        // What it said since has come before this.
        if known.is_some_and(late) {
            return;
        }
        let same = known.map_or(holds.all.is_empty(), |known| {
            (&known.has.left, &known.has.all) == (&holds.left, &holds.all)
        });
        holders.retain(|known| {
            (known.job, u32::from(known.group)) != (job, holds.group) && known.is_there(now)
        });
        if let Ok(group) = holds.group.try_into() {
            // One that has nothing any more is known too, until what it said before cannot come.
            let has = Has {
                left: holds.left,
                all: holds.all,
            };
            holders.push(Holder {
                job,
                group,
                said: (holds.device, holds.turn),
                has,
                heard: now,
            });
        }
        self.count_between();
        if !same {
            self.group.line.rev = self.group.line.rev.wrapping_add(1);
            self.news();
        }
    }

    /// Works out what there is of this group's jobs that is on its way from one group to
    /// another.
    fn count_between(&mut self) {
        let now = self.group.now;
        let mut between = Vec::new();
        for package in &self.queue.packages {
            let (Share::Shared(job), None) = (package.share, package.origin) else {
                continue;
            };
            let holders = self.group.lending.holders.iter();
            let holders = holders.filter(|holder| holder.job == job && holder.is_there(now));
            let mut parts: Vec<u32> = Vec::with_capacity(package.parts.len());
            for at in 0..package.parts.len() {
                let tally = self.group.board.known(job, at as u16);
                let lots = tally.iter().flat_map(|tally| &tally.lots);
                let given: u32 = lots.map(|lot| u32::from(lot.count)).sum();
                let has = holders.clone().filter_map(|holder| holder.has.all.get(at));
                parts.push(given.saturating_sub(has.sum()));
            }
            if parts.iter().all(|count| *count == 0) {
                continue;
            }
            let known = self.group.lending.between.iter();
            let mut known = known.filter(|known| known.job == job && known.parts == parts);
            let since = known.next().map_or(now, |known| known.since);
            between.push(Between {
                job,
                parts,
                since,
                lost: now.wrapping_sub(since) >= ON_ITS_WAY,
            });
        }
        if self.group.lending.between != between {
            self.group.lending.between = between;
            self.group.line.rev = self.group.line.rev.wrapping_add(1);
            self.news();
        }
    }

    /// Of how many of a part of this group's job it will be known in a moment who has them.
    fn between(&self, job: Key, part: usize) -> u32 {
        let mut known = self.group.lending.between.iter();
        let known = known.find(|known| known.job == job && !known.lost);
        known.map_or(0, |known| known.parts.get(part).copied().unwrap_or(0))
    }

    fn is_between(&self, job: Key, fits: impl Fn(usize) -> bool) -> bool {
        let known = self.group.lending.between.iter();
        let mut known = known.filter(|known| known.job == job);
        known.any(|b| (0..b.parts.len()).any(|at| fits(at) && self.between(job, at) > 0))
    }

    /// How many of a part of this group's job others have that nobody has begun.
    pub(crate) fn left_with_others(&self, job: Key, part: usize) -> u32 {
        let now = self.group.now;
        let holders = self.group.lending.holders.iter();
        let holders = holders.filter(|holder| holder.job == job && holder.is_there(now));
        let left = holders.filter_map(|holder| holder.has.left.get(part));
        left.sum::<u32>() + self.between(job, part)
    }

    /// Whether this device would have heard by now if anybody had some of this group's jobs.
    pub(crate) fn is_sure(&self) -> bool {
        let since = self.group.lending.speaks;
        since.is_some_and(|since| self.group.now.wrapping_sub(since) >= SURE)
    }

    /// A group that has some of a job of this one's that somebody could make, and that nobody
    /// else was sent for.
    fn holder_for(&self, job: Key, whom: Member, fits: impl Fn(usize) -> bool) -> Option<u16> {
        let now = self.group.now;
        let mut with: Vec<(u16, u32)> = Vec::new();
        for holder in &self.group.lending.holders {
            if holder.job != job || !holder.is_there(now) {
                continue;
            }
            let left = holder.has.left.iter().enumerate();
            let left: u32 = left.filter(|(at, _)| fits(*at)).map(|(_, left)| left).sum();
            let kept = self.group.lending.kept.iter();
            let kept = kept.filter(|kept| {
                kept.whom != whom
                    && kept.what == Thing::At(job, holder.group)
                    && self.had(kept.group, job) <= kept.had
            });
            let left = left.saturating_sub(kept.map(|kept| u32::from(kept.count)).sum());
            if left > 0 {
                with.push((holder.group, left));
            }
        }
        // More go to where there is more.
        let all: u32 = with.iter().map(|(_, left)| *left).sum();
        let mut pick = self.dice().checked_rem(all)?;
        let picked = with.iter().find(|(_, left)| {
            let is_it = pick < *left;
            pick = pick.saturating_sub(*left);
            is_it
        });
        picked.map(|(group, _)| *group)
    }

    /// How many of this group's job another one has, begun or not.
    fn had(&self, group: u16, job: Key) -> u32 {
        let mut holders = self.group.lending.holders.iter();
        let known = holders.find(|holder| (holder.job, holder.group) == (job, group));
        known.map_or(0, |holder| holder.has.all.iter().sum())
    }

    /// Whether some of this group's job was promised to somebody who will not begin with all of
    /// it.
    fn is_promised(&self, job: Key) -> bool {
        let kept = self.group.lending.kept.iter();
        let mut here = kept.filter_map(|kept| match kept.what {
            Thing::Here(key, at) if kept.count > kept.hands => Some((kept, key, at)),
            _ => None,
        });
        here.any(|(kept, key, at)| key == job && !self.has_come(key, at, kept))
    }

    /// Asks the group that a job was added in, or, if that is this one, whoever has some of it.
    fn ask_where_it_is(&mut self, mut round: Round) {
        let Some(home) = self.group.line.get(round.job).map(|job| job.group) else {
            return self.pass(&round, None, SPOKEN_FOR);
        };
        round.group = home;
        if Some(home) == self.group.lending.number {
            let me = self.group.me;
            match self.holder_for(round.job, me, |_| true) {
                Some(group) => round.group = group,
                None if self.is_between(round.job, |_| true) || self.is_promised(round.job) => {
                    self.group.lending.next_ask = self.group.now.wrapping_add(self.about(AGAIN));
                    return;
                }
                None => return self.pass(&round, None, SPOKEN_FOR / 4),
            }
        }
        self.ask_group(round);
    }

    fn ask_group(&mut self, mut round: Round) {
        let Some(group) = self.group.lending.number else {
            return;
        };
        if round.group == group {
            // It is what is left here, and that is for others.
            return self.pass(&round, None, SPOKEN_FOR);
        }
        let (machines, count) = round.machines.iter().cloned().unzip();
        let idle = w::Idle {
            group: group.into(),
            number: round.number,
            machines,
            count,
            loads: round.loads,
            job: Some(wire::from_key(round.job)),
            device: Vec::new(),
        };
        round.until = self.group.now.wrapping_add(ANSWER);
        let lending = &mut self.group.lending;
        lending.tell(Far::Group(round.group), PacketWhat::Idle(idle));
        lending.round = Some(round);
    }

    /// These machines go on with what comes behind a job, or from another one on.
    fn pass(&mut self, round: &Round, until: Option<Key>, lasts: u32) {
        for (machine, _) in &round.machines {
            self.pass_over(machine, round.job, until, lasts);
        }
    }

    fn ask_again(&mut self, mut round: Round) {
        round.tries += 1;
        if round.tries < TRIES {
            return self.ask_group(round);
        }
        let home = self.group.line.get(round.job).map(|job| job.group);
        if home.is_some_and(|home| home != round.group) {
            // Somebody had sent this one there.
            return self.in_vain(round);
        }
        let away = &mut self.group.lending.away;
        let known = away.iter().position(|(job, _)| *job == round.job);
        let times = known.map_or(0, |at| away.swap_remove(at).1);
        if away.len() >= REMEMBERED {
            away.remove(0);
        }
        away.push((round.job, times + 1));
        self.pass(&round, None, (AWAY.0 << times.min(6)).min(AWAY.1));
    }

    /// Nothing has come of it, though there should be some.
    fn in_vain(&mut self, round: Round) {
        let now = self.group.now;
        let vain = match self.group.lending.vain {
            Some((job, times)) if job == round.job => times + 1,
            _ => 1,
        };
        self.group.lending.vain = Some((round.job, vain));
        if vain >= 6 {
            self.group.lending.vain = None;
            return self.pass(&round, None, AWAY.0 / 2);
        }
        self.group.lending.next_ask = now.wrapping_add(self.about(AGAIN * 2));
    }

    /// What somebody says who was asked.
    fn offered(&mut self, from: Member, offer: &w::Offer) {
        let number = offer.number;
        let Some(mut round) = self.group.lending.round.take_if(|r| r.number == number) else {
            return;
        };
        self.group.lending.away.retain(|(job, _)| *job != round.job);
        round.tries = 0;
        // Those that have begun with something else meanwhile need nothing any more.
        let free = self.idle();
        round.machines.retain_mut(|(machine, count)| {
            let mut free = free.iter().filter(|(other, _)| is_alike(other, machine));
            *count = free.next().map_or(0, |(_, free)| *free).min(*count);
            *count > 0
        });
        if round.machines.is_empty() {
            return;
        }
        if offer.count > 0 {
            self.group.lending.vain = None;
            self.accept(from, offer);
        } else if offer.wait {
            self.group.lending.next_ask = self.group.now.wrapping_add(self.about(AGAIN));
        } else if round.hops >= HOPS {
            self.in_vain(round);
        } else if let Some(group) = offer.go_to.and_then(|group| group.try_into().ok()) {
            (round.group, round.hops) = (group, round.hops + 1);
            // An answer to the last question is not one to this.
            round.number = self.dice();
            self.ask_group(round);
        } else if let Some(next) = offer.go_for.as_ref().and_then(wire::key)
            && self.group.line.get(next).is_some()
        {
            self.pass(&round, Some(next), SPOKEN_FOR);
            (round.job, round.hops) = (next, round.hops + 1);
            round.number = self.dice();
            self.ask_where_it_is(round);
        } else if round.hops > 0
            && self
                .group
                .line
                .get(round.job)
                .is_some_and(|job| job.group != round.group)
        {
            self.in_vain(round);
        } else {
            self.pass(&round, None, SPOKEN_FOR);
        }
    }

    /// Writes down what somebody has offered. They hear of it once the group has it.
    fn accept(&mut self, from: Member, offer: &w::Offer) -> Option<()> {
        let mut token = [0; 8];
        (self.naming?.1)(&mut token);
        let key = key_of(u64::from_be_bytes(token));
        if key.home == HERE || self.group.board.knows(key) {
            return None;
        }
        let of = wire::part(offer.of.as_ref()?)?;
        let origin = Origin {
            group: offer.group.try_into().ok()?,
            of,
            settled: false,
            since: (0, 0),
            first: None,
            each: 1,
            copies: 1,
            job: offer.job.as_ref().map_or(Some(of.0), wire::key)?,
        };
        let sheet = Sheet {
            rank: offer.rank,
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
            since: self.group.now,
            with: Some(from),
            due: self.group.now,
            tries: 0,
            known: None,
            said: (0, false),
        });
        Some(())
    }

    /// How many machines here would begin with a part at once.
    fn hands_for(&self, part: &crate::Part) -> u32 {
        let free = self.without_work();
        let ready = free.filter(|view| self.fit_part(view, part).0 == Fit::Ready);
        ready.count() as u32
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
                        since: now,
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

    /// Whether what was kept for somebody is in the records by now. Another device of this group
    /// may have been asked for it.
    fn has_come(&self, key: Key, at: u16, kept: &Kept) -> bool {
        let tally = self.group.board.known(key, at);
        tally.is_some_and(|tally| {
            let mut theirs = tally.lots.iter().filter(|lot| lot.group == kept.group);
            theirs.any(|lot| !kept.lots.contains(&lot.token))
        })
    }

    /// How many of a part are as good as somebody's.
    fn kept_of(&self, key: Key, at: u16, but: Member) -> u16 {
        let lending = &self.group.lending;
        let kept = lending.kept.iter();
        let kept = kept.filter(|kept| {
            kept.whom != but && kept.what == Thing::Here(key, at) && !self.has_come(key, at, kept)
        });
        let asking = lending.asking.iter().filter(|asking| {
            let of = wire::part(&asking.of);
            of == Some((key, at.into()))
        });
        let kept = kept.map(|kept| kept.count);
        kept.chain(asking.map(|asking| asking.count))
            .fold(0, u16::saturating_add)
    }

    /// What there is for another group up to some place in the line, if one of these machines
    /// could make it as it is, or with other filament on: which part, and how many. Or whether
    /// there may be something in a moment.
    fn spare(
        &self,
        whom: Member,
        views: &[(View<'_>, u16)],
        until: Order,
        loads: bool,
    ) -> Result<(Key, u32, u16), bool> {
        let mut wait = false;
        for (package, at, part) in self.queue.open() {
            let (Share::Shared(key), at) = (package.share, at as u16) else {
                continue;
            };
            if self.order_of(package) > until {
                break;
            }
            let Some(tally) = self.group.board.known(key, at) else {
                continue;
            };
            if part.wish.station.is_some() || self.is_stopped(package) {
                continue;
            }
            let is_ready = |view: &View<'_>| self.fit_part(view, part).0 == Fit::Ready;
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
                continue;
            }
            if package.origin.is_some_and(|origin| !origin.settled) {
                wait = true;
                continue;
            }
            let wanted = part.copies.saturating_mul(package.copies);
            let left = wanted.saturating_sub(part.made).saturating_sub(part.making);
            // Whoever is free here makes it.
            let left = left.saturating_sub(self.hands_for(part) as u16);
            let left = left.saturating_sub(self.kept_of(key, at, whom));
            if left == 0 {
                continue;
            }
            let lending = &self.group.lending;
            let asking = lending
                .asking
                .iter()
                .filter(|asking| wire::part(&asking.of).is_some_and(|of| of == (key, at.into())));
            let kept = lending.kept.iter();
            let kept = kept.filter(|kept| {
                kept.whom != whom
                    && kept.what == Thing::Here(key, at)
                    && !self.has_come(key, at, kept)
            });
            let room = tally.room_for_lots();
            let room = room.saturating_sub(asking.count() + kept.count());
            if room == 0 {
                wait = true;
                continue;
            }
            // As much for each as there is room for more lots, and all if there can be no next
            // one: whoever gets it gives it on in the same way.
            let count = hands.max(left.div_ceil(room as u16)).min(left);
            return Ok((key, at.into(), count));
        }
        Err(wait)
    }

    /// Somebody has machines without work: `whom`, who asked this device, or `via` another one of
    /// the group.
    fn others_idle(&mut self, whom: Member, via: Option<Member>, idle: w::Idle) {
        let now = self.group.now;
        let (Some(group), true) = (self.group.lending.number, self.group.board.decides()) else {
            return;
        };
        if !self.speaks() {
            // One device has to know what everybody was told.
            if let (Some(first), None) = (self.speaker(), via) {
                let idle = w::Idle {
                    device: whom.into(),
                    ..idle
                };
                self.group.tell(first, PacketWhat::Idle(idle));
            }
            return;
        }
        let Some(job) = idle.job.as_ref().and_then(wire::key) else {
            return;
        };
        self.group
            .lending
            .kept
            .retain(|kept| !is_due(kept.until, now) && kept.whom != whom);
        let their_group = idle.group.try_into().unwrap_or(0);
        let counts = idle.count.iter().copied().chain(core::iter::repeat(1));
        let stations: Vec<(OtherStation, u16)> = idle
            .machines
            .into_iter()
            .take(SORTS)
            .zip(counts)
            .filter_map(|(it, count)| Some((read_station(String::new(), it)?, wire::u16_of(count))))
            .collect();
        let views: Vec<(View<'_>, u16)> = stations
            .iter()
            .map(|(station, count)| (station.view(whom), *count))
            .collect();
        let mut offer = w::Offer {
            group: group.into(),
            number: idle.number,
            ..w::Offer::default()
        };
        // Its place, as this group's records have it.
        let mut packages = self.queue.packages.iter();
        let ours = packages.find(|package| Self::job_of(package) == Some(job));
        let ours = ours.map(|package| self.order_of(package));
        let order = ours.or_else(|| self.group.line.get(job).map(|job| job.order()));
        let hands = views.iter().map(|(_, count)| *count);
        let hands = hands.fold(0, u16::saturating_add);
        let mut keep = None;
        if let Some(order) = order {
            match self.spare(whom, &views, order, idle.loads) {
                Ok((key, at, count)) => {
                    if let Some(sheet) = self.group.board.package(key) {
                        let job = sheet.origin.map_or(key, |origin| origin.job);
                        let known = self.group.line.get(job);
                        offer.count = count.into();
                        offer.of = Some(wire::from_part((key, at)));
                        offer.list = sheet.list.into();
                        offer.added = sheet.added;
                        offer.job = Some(wire::from_key(job));
                        offer.rank = known.map_or(sheet.rank, |job| job.rank);
                        keep = Some((Thing::Here(key, at as u16), count));
                    }
                }
                Err(wait) => {
                    // Only where it was added is it known who has some, and that nobody has.
                    let mut ours = self.queue.packages.iter();
                    let ours = ours.find(|p| p.share == Share::Shared(job) && p.origin.is_none());
                    let fits = |at: usize| {
                        let part = ours.and_then(|package| package.parts.get(at));
                        part.is_some_and(|part| {
                            views
                                .iter()
                                .any(|(view, _)| match self.fit_part(view, part).0 {
                                    Fit::Ready => true,
                                    Fit::Load(_) => idle.loads,
                                    _ => false,
                                })
                        })
                    };
                    let holder = self.holder_for(job, whom, fits);
                    if wait {
                        offer.wait = true;
                    } else if let Some(holder) = holder.filter(|holder| *holder != group) {
                        offer.go_to = Some(holder.into());
                        keep = Some((Thing::At(job, holder), hands));
                    } else if ours.is_some()
                        && (!self.is_sure() || self.is_between(job, fits) || self.is_promised(job))
                    {
                        offer.wait = true;
                    } else if ours.is_some() && !idle.loads {
                        // The next one that is not spoken for.
                        let next = views.iter().find_map(|(view, _)| {
                            let mut behind = self.behind(view, order);
                            behind.find(|(key, left)| {
                                let kept = self.group.lending.kept.iter();
                                let kept = kept.filter(|kept| kept.what == Thing::Next(*key));
                                kept.map(|kept| u32::from(kept.count)).sum::<u32>() < *left
                            })
                        });
                        if let Some((next, _)) = next {
                            offer.go_for = Some(wire::from_key(next));
                            keep = Some((Thing::Next(next), hands));
                        }
                    }
                }
            }
        }
        drop(views);
        if let Some((what, count)) = keep {
            let lasts = match what {
                Thing::Next(_) => SENT_ON,
                _ => KEPT,
            };
            let tally = match what {
                Thing::Here(key, at) => self.group.board.known(key, at),
                _ => None,
            };
            let lots = tally.map_or_else(Vec::new, |tally| {
                tally.lots.iter().map(|lot| lot.token).collect()
            });
            self.group.lending.kept.push(Kept {
                whom,
                what,
                count,
                hands,
                until: now.wrapping_add(lasts),
                group: their_group,
                lots,
                had: self.had(their_group, job),
            });
        }
        match via {
            Some(mate) => {
                offer.device = whom.into();
                self.group.tell(mate, PacketWhat::Offer(offer));
            }
            None => {
                let lending = &mut self.group.lending;
                lending.tell(Far::Device(whom), PacketWhat::Offer(offer));
            }
        }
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
            && !lending.asking.iter().any(|asking| asking.token == token)
        {
            let count = wire::u16_of(take.count);
            let group = take.group.try_into().ok()?;
            lending.kept.retain(|kept| kept.whom != from);
            lending.asking.push(Asking {
                token,
                whom: from,
                of: of.clone(),
                count,
            });
            let what = What::Lend(token, group, count);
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
        for asking in core::mem::take(&mut self.group.lending.asking) {
            let (token, to, of) = (asking.token, asking.whom, asking.of.clone());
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
                lending.asking.push(asking);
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
