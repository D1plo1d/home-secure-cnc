// SPDX-License-Identifier: AGPL-3.0-or-later

//! The line: all jobs of all groups in the order that they are made in, as every device has
//! them. `docs/fleet.md`, "The line".
//!
//! A job is a package that somebody added. The group that it was added in has it in its
//! records, and tells of it (`Listed`); whoever hears something new passes it on, so within
//! a second or so all have it. What got lost on the way is made good a little later, as
//! devices compare what they have (`Digest`).
//!
//! A machine that is free begins nothing while there is something before it in the line that
//! it could make, and that nobody has begun. That is all that the order hangs on: how many are
//! made and by whom the groups settle among themselves (`lend.rs`), and nothing is made twice
//! whatever the line says.

use crate::agree::What;
use crate::lend::{COMES, Far};
use crate::queue::{File, HERE, Key, Member, Package, Part, Share};
use crate::shop::{Files, Shop, View};
use crate::{Fit, wire};
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message, PacketWhat};

/// Where a job is in the line: the lowest is made first.
pub(crate) type Order = (i32, Member, u32);

/// Milliseconds between looking whether there is anything to tell.
const LOOK: u32 = 250;
/// How long it takes at least until how far a job is gets told again.
const PROGRESS: u32 = 20_000;
/// Between comparing with others.
const COMPARE: u32 = 5_000;
/// Every which time also with those of other groups.
const FAR: u32 = 4;
/// Into how many heaps the jobs are put for that.
const HEAPS: usize = 32;
/// How long after something new this device does not compare: more of it may be on its way.
const FRESH: u32 = 2_500;
/// How long a machine waits for something to be made somewhere else until its device asks whether
/// there still is any. After that twice as long each time.
const ASK_AFTER: u32 = 1_500;
/// Seconds after which a job is told of again whatever has become of it, and how many times
/// that it is known without being heard of.
const BEAT: u32 = 1_800;
const BEATS: u32 = 4;
/// The most jobs, those that were taken out a moment ago among them.
const MOST: usize = 1_000;
/// The most parts of a job that other groups make.
const PARTS: usize = 64;
/// Bytes that a packet may have.
const ROOM: usize = 960;
/// The longest name of a part that is told.
const NAME: usize = 24;
/// How many jobs are named, asked for and told of at a time.
const NAMED: usize = 26;
const AT_ONCE: usize = 24;
/// How long a change to another group's job is asked for, and how often.
const CHANGE: (u32, u32) = (20_000, 1_000);

/// How new something about a job is: whether it was taken out, which is newer than everything,
/// the newest of its records, which half hour it is, and how often it was told since then.
type Stamp = (bool, u64, u32, u32, u32);

/// One way to make a part, as far as it matters for who can.
#[derive(Clone, Debug)]
struct Way {
    number: u32,
    part: usize,
    file: File,
    of: Part,
}

/// A job in the line.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub(crate) key: Key,
    pub(crate) group: u16,
    stamp: Stamp,
    pub(crate) rank: i32,
    pub(crate) copies: u16,
    pub(crate) held: bool,
    pub(crate) name: String,
    pub(crate) added: u32,
    pub(crate) parts: Vec<w::Stands>,
    /// What all ways to make it are together, how many there are, and those that are known.
    ways_are: u32,
    ways_count: u32,
    ways: Vec<Way>,
    /// When this was heard, or told.
    since: u32,
}

impl Listed {
    pub(crate) fn order(&self) -> Order {
        (self.rank, self.key.home, self.key.no)
    }

    /// Another number whenever something has happened to it.
    fn sum(&self) -> u64 {
        let (gone, term, count, beat, turn) = self.stamp;
        let when = mix(mix(mix(term, count.into()), beat.into()), turn.into());
        mix(mix(hash_key(self.key), when), gone.into())
    }

    pub(crate) fn is_gone(&self) -> bool {
        self.stamp.0
    }

    /// Whether there is nothing more to make of it.
    pub(crate) fn is_made(&self) -> bool {
        let copies = u32::from(self.copies);
        self.parts
            .iter()
            .all(|part| part.made >= part.copies * copies)
    }

    /// What decides whether and when it is begun.
    fn place(&self) -> (Order, bool, bool) {
        (self.order(), self.held, self.is_gone())
    }

    /// Whether something of it may be begun.
    fn is_open(&self) -> bool {
        !self.is_gone() && !self.held && self.parts.iter().any(|part| part.left > 0)
    }

    /// What it is made of, if anybody has said.
    pub(crate) fn materials(&self) -> impl Iterator<Item = &str> {
        let ways = self.ways.iter().map(|way| {
            let wish = &way.of.wish;
            let any = wish.any.first().map(|material| material.kind.as_str());
            let kind = Some(wish.kind.as_str()).filter(|kind| !kind.is_empty());
            let file = way.file.needs.material.kind.as_str();
            any.or(kind).unwrap_or(file)
        });
        ways.filter(|kind| !kind.is_empty())
    }

    /// Whether a machine could make some of it that nobody has begun: as it is, or with other
    /// filament on.
    fn suits(&self, view: &View<'_>, loads: bool, left: impl Fn(usize) -> u32) -> bool {
        self.ways.iter().any(|way| {
            left(way.part) > 0
                && match view.fit_now(&way.file, &way.of) {
                    Fit::Ready => !loads,
                    Fit::Load(_) => loads,
                    _ => false,
                }
        })
    }

    fn is_whole(&self) -> bool {
        self.ways.len() >= self.ways_count as usize
    }
}

/// Something that somebody wants of another group's job.
#[derive(Clone, Debug)]
struct Change {
    number: u32,
    job: Key,
    what: w::JobChangeWhat,
    since: u32,
    next: u32,
}

/// Where something has come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum From {
    Here,
    /// Another device of the group.
    Mate(Member),
    Far(Member),
}

/// The jobs, in order, and what has to be said about them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Line {
    jobs: Vec<Listed>,
    /// Goes up whenever anything about them changes.
    pub(crate) rev: u32,
    /// When it last did.
    changed: u32,
    looked: u32,
    /// The lots that are on their way to this group, and since when.
    coming: Vec<(Key, u32)>,
    compare: u32,
    /// How often it has.
    compared: u32,
    answered: u32,
    /// Each of this group's jobs as it was looked at last, how many of it others had left, and
    /// whether it has to be looked at again.
    known: Vec<(Key, Stamp, u32, bool)>,
    changes: Vec<Change>,
    /// When a device of another group that works with this one was last heard.
    pub(crate) heard: Option<u32>,
    /// What machines of a sort (`sort_of`) do not wait for now, until when.
    passed: Vec<(Key, u32, u32)>,
}

/// Mixes something into a number, so that another one comes of anything else.
fn mix(into: u64, what: u64) -> u64 {
    let mixed = (into ^ what).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 32)
}

fn hash(bytes: &[u8]) -> u32 {
    let start = 0x9e37_79b9_7f4a_7c15;
    let mixed = bytes
        .chunks(8)
        .fold(start ^ bytes.len() as u64, |sum, chunk| {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            mix(sum, u64::from_le_bytes(word))
        });
    mixed as u32
}

fn hash_key(key: Key) -> u64 {
    mix(mix(1, u64::from_be_bytes(key.home)), key.no.into())
}

fn heap_of(key: Key) -> usize {
    hash_key(key) as usize % HEAPS
}

/// Whether a job is in one of these heaps. 0: all of them.
fn is_among(heaps: u32, key: Key) -> bool {
    heaps == 0 || heaps & 1 << heap_of(key) != 0
}

/// The same for all machines that can make the same now, but for how much filament they have.
pub(crate) fn sort_of(view: &View<'_>) -> u32 {
    let sort = w::Station {
        swaps: view.swaps,
        ..wire::from_can(view.can)
    };
    let mut on = view.on.clone();
    let more = on.more.iter_mut();
    more.chain([&mut on.first]).for_each(|on| on.left = None);
    hash(&crate::group::from_ons(&on, sort).to_bytes())
}

fn is_due(at: u32, now: u32) -> bool {
    at.wrapping_sub(now) as i32 <= 0
}

impl Line {
    pub(crate) fn get(&self, key: Key) -> Option<&Listed> {
        self.jobs.iter().find(|job| job.key == key)
    }

    /// Those that nobody has taken out, in order.
    pub(crate) fn jobs(&self) -> impl Iterator<Item = &Listed> {
        self.jobs.iter().filter(|job| !job.is_gone())
    }

    fn sum(&self) -> u64 {
        let jobs = self.jobs.iter();
        jobs.fold(0, |sum, job| sum.wrapping_add(job.sum()))
    }

    /// The same for each heap.
    fn heaps(&self) -> Vec<u8> {
        if self.jobs.is_empty() {
            return Vec::new();
        }
        let mut heaps = [0_u32; HEAPS];
        for job in &self.jobs {
            let heap = &mut heaps[heap_of(job.key)];
            *heap = heap.wrapping_add(job.sum() as u32);
        }
        heaps.iter().flat_map(|sum| sum.to_le_bytes()).collect()
    }

    /// The heaps that are not the same with somebody else.
    fn other_heaps(&self, theirs: &[u8]) -> u32 {
        let ours = self.heaps();
        if theirs.len() != ours.len() {
            return 0;
        }
        let pairs = ours
            .as_chunks::<4>()
            .0
            .iter()
            .zip(theirs.as_chunks::<4>().0);
        let differ = pairs
            .enumerate()
            .filter(|(_, (ours, theirs))| ours != theirs);
        differ.fold(0, |heaps, (at, _)| heaps | 1 << at)
    }

    /// Takes in what is newer than what is known. Whether anything was.
    fn learn(&mut self, now: u32, new: Listed) -> bool {
        let at = self.jobs.iter().position(|job| job.key == new.key);
        let Some(at) = at else {
            if self.jobs.len() >= MOST {
                return false;
            }
            self.jobs.push(new);
            self.touch(now);
            return true;
        };
        let known = &mut self.jobs[at];
        let more = new.ways_are == known.ways_are
            && !known.is_whole()
            && new
                .ways
                .iter()
                .any(|way| known.ways.iter().all(|k| k.number != way.number));
        if new.stamp <= known.stamp && !more {
            return false;
        }
        // It has a new place, or there is some of it again: it may be spoken for no more.
        let parts = new.parts.iter().zip(&known.parts);
        if new.rank != known.rank || parts.into_iter().any(|(new, old)| new.left > old.left) {
            self.passed.retain(|(key, ..)| *key != new.key);
        }
        let old = core::mem::take(&mut known.ways);
        let same = new.ways_are == known.ways_are;
        if new.stamp > known.stamp {
            *known = new;
        } else {
            known.ways = new.ways;
        }
        if same {
            let mut old = old;
            old.retain(|way| known.ways.iter().all(|k| k.number != way.number));
            known.ways.extend(old);
        }
        self.touch(now);
        true
    }

    fn touch(&mut self, now: u32) {
        self.jobs.sort_by_key(Listed::order);
        self.rev = self.rev.wrapping_add(1);
        self.changed = now;
    }

    fn is_passed(&self, key: Key, sort: u32) -> bool {
        let mut passed = self.passed.iter();
        passed.any(|(k, s, _)| (*k, *s) == (key, sort))
    }
}

fn read(from: &w::Listed, now: u32) -> Option<Listed> {
    let ways = from.ways.iter().filter_map(|way| {
        let like: Vec<_> = way.like.iter().filter_map(wire::can).collect();
        Some(Way {
            number: way.number,
            part: way.part as usize,
            file: File {
                id: 0,
                name: String::new(),
                len: 0,
                needs: wire::needs(way.needs.clone()?)?,
                only: way.sliced.then(Vec::new),
                like,
                own: false,
                here: false,
                shared: None,
            },
            of: Part {
                wish: wire::wish(way.wish.clone().unwrap_or_default())?,
                ..Part::default()
            },
        })
    });
    let ways: Vec<Way> = ways.filter(|way| way.part < from.parts.len()).collect();
    Some(Listed {
        key: wire::key(from.key.as_ref()?)?,
        group: from.group.try_into().ok()?,
        stamp: (from.gone, from.term, from.count, from.beat, from.turn),
        rank: from.rank,
        copies: wire::u16_of(from.copies),
        held: from.held,
        name: wire::cut(&from.name),
        added: from.added,
        parts: from.parts.iter().take(PARTS).cloned().collect(),
        ways_are: from.ways_are,
        ways_count: from.ways_count,
        ways,
        since: now,
    })
}

/// What is told of a job, but for the ways to make it.
fn write(job: &Listed) -> w::Listed {
    let (gone, term, count, beat, turn) = job.stamp;
    w::Listed {
        turn,
        key: Some(wire::from_key(job.key)),
        group: job.group.into(),
        term,
        count,
        beat,
        rank: job.rank,
        copies: job.copies.into(),
        held: job.held,
        gone,
        name: job.name.clone(),
        added: job.added,
        parts: job.parts.clone(),
        ways_count: job.ways_count,
        ways_are: job.ways_are,
        ways: Vec::new(),
    }
}

fn write_way(way: &Way) -> w::Way {
    w::Way {
        number: way.number,
        part: way.part as u32,
        needs: Some(wire::from_needs(&way.file.needs)),
        wish: Some(wire::from_wish(&way.of.wish)),
        sliced: way.file.only.is_some(),
        like: way.file.like.iter().map(wire::from_can).collect(),
    }
}

/// All there is to tell of a job, in as many packets as it takes.
fn write_all(job: &Listed) -> Vec<w::Listed> {
    let head = write(job);
    let size = head.to_bytes().len();
    let (mut out, mut now, mut used) = (Vec::new(), head.clone(), size);
    for way in &job.ways {
        let way = write_way(way);
        let more = way.to_bytes().len() + 4;
        if used + more > ROOM && !now.ways.is_empty() {
            out.push(core::mem::replace(&mut now, head.clone()));
            used = size;
        }
        used += more;
        now.ways.push(way);
    }
    out.push(now);
    out
}

fn cut(name: &str) -> String {
    name[..name.floor_char_boundary(NAME)].into()
}

impl<F: Files> Shop<F> {
    /// The job that a package is of: itself, unless it is another group's.
    pub(crate) fn job_of(package: &Package) -> Option<Key> {
        match package.origin {
            Some(origin) => Some(origin.job),
            None => package.share.key(),
        }
    }

    /// Where a package is in the line.
    pub(crate) fn order_of(&self, package: &Package) -> Order {
        match Self::job_of(package) {
            Some(job) if package.origin.is_some() => {
                let known = self.group.line.get(job);
                (known.map_or(package.rank, |j| j.rank), job.home, job.no)
            }
            _ => {
                let (home, no) = package.called();
                (package.rank, self.group.absolute(home), no)
            }
        }
    }

    /// Whether whoever added a job has held it back or taken it out, as far as is known here.
    pub(crate) fn is_stopped(&self, package: &Package) -> bool {
        let job = package.origin.and_then(|o| self.group.line.get(o.job));
        job.is_some_and(|job| job.held || job.is_gone())
    }

    /// The place behind everything in the line, or before.
    pub(crate) fn rank_at(&self, last: bool) -> i32 {
        use crate::group::RANK;
        let ours = self.queue.packages.iter().filter(|p| p.origin.is_none());
        let ours = ours.map(|package| package.rank);
        let ranks = self.group.line.jobs().map(|job| job.rank).chain(ours);
        if last {
            ranks.max().unwrap_or(-RANK).saturating_add(RANK)
        } else {
            ranks.min().unwrap_or(RANK).saturating_sub(RANK)
        }
    }

    // ---- What a machine waits for ----

    /// How many of a part nobody has begun, and may.
    fn left_of(&self, job: &Listed, part: usize) -> u32 {
        // Of its own this group knows better than what was told, if this device speaks for it.
        if Some(job.group) == self.group.lending.number()
            && self.is_sure()
            && let Some(sheet) = self.group.board.package(job.key)
            && let Some(tally) = self.group.board.known(job.key, part as u16)
        {
            return tally.left(sheet.copies) + self.left_with_others(job.key, part);
        }
        let stands = job.parts.get(part);
        stands.map_or(0, |part| if part.held { 0 } else { part.left })
    }

    /// The first job in the line before some place that a machine could begin with: as it is,
    /// or, if it `loads`, with other filament on.
    pub(crate) fn ahead(
        &self,
        view: &View<'_>,
        until: Option<Order>,
        loads: bool,
    ) -> Option<&Listed> {
        let line = &self.group.line;
        let sort = sort_of(view);
        let before = |job: &&Listed| until.is_none_or(|until| job.order() < until);
        line.jobs.iter().take_while(before).find(|job| {
            job.is_open()
                && job.suits(view, loads, |part| self.left_of(job, part))
                && !line.is_passed(job.key, sort)
        })
    }

    /// The jobs behind one that such a machine could begin with, in order, and how many there
    /// are of each.
    pub(crate) fn behind(&self, view: &View<'_>, after: Order) -> impl Iterator<Item = (Key, u32)> {
        let jobs = self.group.line.jobs.iter();
        jobs.filter(move |job| job.order() > after && job.is_open())
            .filter_map(|job| {
                let left = |part| self.left_of(job, part);
                let suits = job.suits(view, false, left);
                suits.then(|| (job.key, (0..job.parts.len()).map(left).sum()))
            })
    }

    /// Whether a machine of this device has to leave what it could make next to later, as
    /// something is before it.
    pub(crate) fn is_behind(&mut self, i: usize, until: Option<Order>) -> bool {
        if !self.is_in_line() {
            return false;
        }
        let now = self.group.now;
        let state = (self.group.line.rev, self.seen(), until);
        if let Some((at, known, behind)) = self.stations[i].seat.behind
            && known == state
            && now.wrapping_sub(at) < 500
        {
            return behind;
        }
        let views = self.views(false);
        let view = { views }.nth(i);
        let first = view
            .as_ref()
            .and_then(|view| self.ahead(view, until, false));
        let first = first.map(|job| (job.key, job.group));
        let comes = view.is_some_and(|view| self.comes_first(&view, until));
        self.ask_how_it_stands(i, first);
        let behind = first.is_some() || comes;
        self.stations[i].seat.behind = Some((now, state, behind));
        behind
    }

    /// Whether this device's group is one of several that may work together.
    pub(crate) fn is_in_line(&self) -> bool {
        self.group.lending.number().is_some() && self.group.board.decides()
    }

    /// Whether some of an earlier job is on its way to this group, and a machine could make it.
    /// Until it is here, nobody else has it, so nothing else says that it comes first.
    fn comes_first(&self, view: &View<'_>, until: Option<Order>) -> bool {
        self.group.line.coming.iter().any(|(lot, since)| {
            let origin = self
                .group
                .board
                .package(*lot)
                .and_then(|sheet| sheet.origin);
            let job = origin.and_then(|origin| Some((origin, self.group.line.get(origin.job)?)));
            self.group.now.wrapping_sub(*since) < COMES
                && job.is_some_and(|(origin, job)| {
                    let left = |part| u32::from(part == origin.of.1 as usize);
                    until.is_none_or(|until| job.order() < until)
                        && !job.held
                        && !job.is_gone()
                        && job.suits(view, false, left)
                })
        })
    }

    /// Finds the lots that this group has written down, and of which nothing can be begun yet.
    fn look_what_comes(&mut self) {
        let mut coming = Vec::new();
        for key in self.group.board.keys() {
            let Some(sheet) = self.group.board.package(key) else {
                continue;
            };
            let mut packages = self.queue.packages.iter();
            let here = packages.any(|package| {
                package.share == Share::Shared(key) && package.origin.is_none_or(|o| o.settled)
            });
            if sheet.origin.is_none() || sheet.copies == 0 || here {
                continue;
            }
            let mut known = self.group.line.coming.iter();
            let since = known.find(|(known, _)| *known == key);
            coming.push((key, since.map_or(self.group.now, |(_, since)| *since)));
        }
        if self.group.line.coming != coming {
            self.group.line.coming = coming;
            self.group.line.rev = self.group.line.rev.wrapping_add(1);
        }
    }

    /// A machine waits because something comes before what there is for it. If that goes on, this
    /// device may have missed that there is none of that any more, so it asks.
    fn ask_how_it_stands(&mut self, i: usize, first: Option<(Key, u16)>) {
        let now = self.group.now;
        let waits = &mut self.stations[i].seat.waits;
        let Some((job, group)) = first else {
            *waits = None;
            return;
        };
        let times = match *waits {
            Some((known, due, _)) if known == job && !is_due(due, now) => return,
            Some((known, _, times)) if known == job => times + 1,
            _ => 0,
        };
        *waits = Some((job, now.wrapping_add(ASK_AFTER << times.min(4)), times));
        if times == 0 {
            return;
        }
        let lacks = self.lacks([wire::from_key(job)].into());
        if Some(group) != self.group.lending.number() {
            self.group.lending.tell(Far::Group(group), lacks);
        } else if let Some(first) = self.speaker() {
            self.group.tell(first, lacks);
        }
    }

    /// Has machines of one sort not wait for some jobs for a while: those that they could make,
    /// from one in the line until before another, or that one alone.
    pub(crate) fn pass_over(
        &mut self,
        machine: &w::Station,
        from: Key,
        until: Option<Key>,
        lasts: u32,
    ) {
        let what = w::PassedOver {
            machine: Some(machine.clone()),
            from: Some(wire::from_key(from)),
            until: until.map(wire::from_key),
            lasts,
        };
        self.heard_passed(&what);
        self.tell_mates(&PacketWhat::PassedOver(what), None);
    }

    fn heard_passed(&mut self, what: &w::PassedOver) -> Option<()> {
        let from = wire::key(what.from.as_ref()?)?;
        let until = match &what.until {
            None => None,
            Some(until) => Some(self.group.line.get(wire::key(until)?)?.order()),
        };
        let station = crate::group::read_station(String::new(), what.machine.clone()?)?;
        let view = station.view(HERE);
        let (sort, first) = (sort_of(&view), self.group.line.get(from)?.order());
        let end = self.group.now.wrapping_add(what.lasts);
        let jobs = self.group.line.jobs();
        let between = jobs.filter(|job| match until {
            None => job.key == from,
            Some(until) => first <= job.order() && job.order() < until,
        });
        let keys: Vec<Key> = between.map(|job| job.key).collect();
        let line = &mut self.group.line;
        line.passed
            .retain(|(key, s, _)| *s != sort || !keys.contains(key));
        line.passed
            .extend(keys.into_iter().map(|key| (key, sort, end)));
        line.rev = line.rev.wrapping_add(1);
        Some(())
    }

    // ---- Telling and hearing ----

    /// Says something to all devices of the group but one.
    pub(crate) fn tell_mates(&mut self, what: &PacketWhat, but: Option<Member>) {
        let group = &mut self.group;
        let mates = group.others.iter().filter(|o| o.up && Some(o.id) != but);
        for id in mates.map(|other| other.id).collect::<Vec<_>>() {
            group.tell(id, what.clone());
        }
    }

    /// Passes something on that all devices are to have.
    pub(crate) fn spread(&mut self, what: &PacketWhat, from: From, surely: bool) {
        let but = match from {
            From::Here => None,
            From::Mate(id) | From::Far(id) => Some(id),
        };
        let mate = matches!(from, From::Mate(_));
        if !mate {
            self.tell_mates(what, but);
        }
        // Each is linked with others. If all of a group said it to all of them, there would be
        // sixty for each group that needs one.
        if !mate || surely || self.dice().is_multiple_of(4) {
            self.group.lending.tell(Far::Near, what.clone());
        }
    }

    /// Which half hour it is for a job.
    fn beat(&self, key: Key) -> u32 {
        match self.group.lending.today(self.group.now) {
            0 => 0,
            today => (today + hash_key(key) as u32 % BEAT) / BEAT,
        }
    }

    /// How one of this group's jobs stands, by its records.
    pub(crate) fn stands_now(&self, package: &Package, key: Key) -> Option<Listed> {
        let board = &self.group.board;
        let sheet = board.package(key)?;
        let mut newest = board.version(key)?;
        let mut parts = Vec::new();
        let names = package.parts.len() <= 12;
        for (at, part) in package.parts.iter().enumerate().take(PARTS) {
            let tally = board.known(key, at as u16)?;
            newest = newest.max(board.since(key, at as u16).unwrap_or_default());
            let others = self.left_with_others(key, at);
            let making = tally.claims.len() as u32 + u32::from(tally.away());
            parts.push(w::Stands {
                name: if names {
                    cut(&part.name)
                } else {
                    String::new()
                },
                copies: tally.copies.into(),
                made: tally.made().into(),
                // What another group has, but nobody there has begun, waits like the rest.
                making: making.saturating_sub(others),
                left: tally.left(sheet.copies) + others,
                held: tally.held,
            });
        }
        let mut ways: Vec<Way> = Vec::new();
        for (at, part) in package.parts.iter().enumerate().take(PARTS) {
            // For one machine of this group's there is no use in others knowing.
            if part.wish.station.is_some() {
                continue;
            }
            for file in part.files.iter().filter_map(|id| self.queue.file(*id)) {
                let mut lean = File {
                    id: 0,
                    name: String::new(),
                    only: file.only.is_some().then(Vec::new),
                    shared: None,
                    ..file.clone()
                };
                (lean.own, lean.here, lean.len) = (false, false, 0);
                (lean.needs.sheet, lean.needs.bits) = (String::new(), String::new());
                let of = Part {
                    wish: part.wish.clone(),
                    ..Part::default()
                };
                let mut add = |like: &[crate::Can]| {
                    ways.push(Way {
                        number: ways.len() as u32,
                        part: at,
                        file: File {
                            like: like.into(),
                            ..lean.clone()
                        },
                        of: of.clone(),
                    });
                };
                if file.only.is_none() {
                    add(&[]);
                } else {
                    // A packet has no room for many.
                    let like: Vec<crate::Can> = if file.like.is_empty() {
                        let machines = self.can_do(file.only.as_ref());
                        machines.into_iter().cloned().collect()
                    } else {
                        file.like.clone()
                    };
                    like.chunks(4).for_each(&mut add);
                }
            }
        }
        let are = ways.iter().fold(ways.len() as u32, |sum, way| {
            mix(sum.into(), hash(&write_way(way).to_bytes()).into()) as u32
        });
        let (term, count) = newest;
        Some(Listed {
            key,
            group: self.group.lending.number()?,
            stamp: (false, term, count, self.beat(key), 0),
            rank: sheet.rank,
            copies: sheet.copies,
            held: sheet.held,
            name: wire::cut(&package.name),
            added: sheet.added,
            parts,
            ways_are: are,
            ways_count: ways.len() as u32,
            ways,
            since: self.group.now,
        })
    }

    /// Goes on with everything about the line.
    #[inline(never)]
    pub(crate) fn tend_line(&mut self) {
        let now = self.group.now;
        if self.group.lending.number().is_none() || self.naming.is_none() {
            return;
        }
        let line = &mut self.group.line;
        if now.wrapping_sub(line.looked) < LOOK {
            return;
        }
        line.looked = now;
        let before = line.passed.len();
        line.passed.retain(|(.., until)| !is_due(*until, now));
        if line.passed.len() != before {
            line.rev = line.rev.wrapping_add(1);
        }
        self.forget_old();
        self.look_what_comes();
        if self.group.board.decides() && self.speaks() {
            self.tell_of_ours();
        }
        self.ask_for_changes();
        if is_due(self.group.line.compare, now) {
            let line = &mut self.group.line;
            line.compared = line.compared.wrapping_add(1);
            let far = line.compared.is_multiple_of(FAR);
            self.group.line.compare = now.wrapping_add(self.about(COMPARE));
            self.compare(far);
        }
    }

    fn forget_old(&mut self) {
        let today = self.group.lending.today(self.group.now);
        if today == 0 {
            return;
        }
        let line = &mut self.group.line;
        let old = |job: &Listed| {
            let beat = (today + hash_key(job.key) as u32 % BEAT) / BEAT;
            job.stamp.3 > 0 && beat > job.stamp.3 + BEATS
        };
        let before = line.jobs.len();
        line.jobs.retain(|job| !old(job));
        if line.jobs.len() != before {
            line.rev = line.rev.wrapping_add(1);
        }
    }

    fn tell_of_ours(&mut self) {
        let now = self.group.now;
        let mut news: Vec<Listed> = Vec::new();
        let mut known: Vec<(Key, Stamp, u32, bool)> = Vec::new();
        let sure = self.is_sure();
        for package in &self.queue.packages {
            let (Share::Shared(key), None) = (package.share, package.origin) else {
                continue;
            };
            let Some(stamp) = self.stamp_of(package, key) else {
                continue;
            };
            let mut looked = self.group.line.known.iter();
            // Nothing has happened to it since it was looked at.
            let parts = 0..package.parts.len().min(PARTS);
            let others: u32 = parts.map(|at| self.left_with_others(key, at)).sum();
            let told = self.group.line.get(key);
            if looked.any(|one| *one == (key, stamp, others, false)) && told.is_some() {
                known.push((key, stamp, others, false));
                continue;
            }
            let Some(mut new) = self.stands_now(package, key) else {
                continue;
            };
            if let Some(told) = told {
                let (old, now) = (told.stamp, new.stamp);
                if (old.1, old.2, old.3) == (now.1, now.2, now.3) {
                    new.stamp.4 = old.4 + 1;
                }
                // Whoever has some of it may not have said so to this device yet.
                for (new, old) in new.parts.iter_mut().zip(&told.parts).filter(|_| !sure) {
                    new.left = new.left.max(old.left);
                }
            }
            let (tell, later) = match told {
                None => (true, false),
                Some(old) => is_news(old, &new, now),
            };
            known.push((key, stamp, others, later));
            if tell {
                news.push(new);
            }
        }
        self.group.line.known = known;
        // What somebody has taken out.
        if self.is_settled() {
            let number = self.group.lending.number();
            let gone = self.group.line.jobs().filter(|job| {
                Some(job.group) == number && !self.group.board.keys().contains(&job.key)
            });
            let gone = gone.map(|job| Listed {
                stamp: (true, job.stamp.1, job.stamp.2, self.beat(job.key), 0),
                parts: Vec::new(),
                ways: Vec::new(),
                ways_count: 0,
                ways_are: 0,
                ..job.clone()
            });
            news.extend(gone.collect::<Vec<_>>());
        }
        for job in news {
            let known = self.group.line.get(job.key);
            let ways = known.is_none_or(|known| known.ways_are != job.ways_are);
            let packets = match ways {
                true => write_all(&job),
                false => alloc::vec![write(&job)],
            };
            let surely = known.map(Listed::place) != Some(job.place());
            self.group.line.learn(now, job);
            for packet in packets {
                self.spread(&PacketWhat::Listed(packet), From::Here, surely);
            }
        }
    }

    fn stamp_of(&self, package: &Package, key: Key) -> Option<Stamp> {
        let board = &self.group.board;
        let parts = (0..package.parts.len().min(PARTS)).map(|at| at as u16);
        let newest = parts.filter_map(|at| board.since(key, at)).max();
        let (term, count) = board.version(key)?.max(newest.unwrap_or_default());
        Some((false, term, count, self.beat(key), 0))
    }

    /// Something from a device of another group about the line.
    pub(crate) fn hear_line(&mut self, from: From, what: PacketWhat) {
        let now = self.group.now;
        let answer = |shop: &mut Self, what: PacketWhat| match from {
            From::Mate(id) => shop.group.tell(id, what),
            From::Far(id) => shop.group.lending.tell(Far::Device(id), what),
            From::Here => {}
        };
        match what {
            PacketWhat::Listed(listed) => {
                let Some(job) = read(&listed, now) else {
                    return;
                };
                let (key, was) = (job.key, self.group.line.get(job.key).map(Listed::place));
                if !self.group.line.learn(now, job) {
                    return;
                }
                let known = self.group.line.get(key);
                let lacks = known.is_some_and(|job| !job.is_whole() && listed.ways.is_empty());
                // What a person has changed, all are to have at once.
                let surely = known.map(Listed::place) != was;
                if surely {
                    self.sort();
                }
                self.news();
                self.spread(&PacketWhat::Listed(listed), from, surely);
                if lacks {
                    let lacks = self.lacks([wire::from_key(key)].into());
                    answer(self, lacks);
                }
            }
            PacketWhat::Digest(digest) => {
                let line = &self.group.line;
                let same = digest.sum == line.sum() && digest.count as usize == line.jobs.len();
                let heaps = line.other_heaps(&digest.heaps);
                // One that does not say which: then a lot of it may only be on its way.
                let busy =
                    heaps == 0 && now.wrapping_sub(line.changed) < FRESH && !line.jobs.is_empty()
                        || now.wrapping_sub(line.answered) < 1_000;
                if same || busy {
                    return;
                }
                self.group.line.answered = now;
                for known in self.name_all(heaps) {
                    answer(self, PacketWhat::Known(known));
                }
            }
            PacketWhat::Known(known) => {
                let (tell, lacks) = self.compare_with(&known);
                if !lacks.is_empty() {
                    let lacks = self.lacks(lacks);
                    answer(self, lacks);
                }
                for packet in tell {
                    answer(self, PacketWhat::Listed(packet));
                }
            }
            PacketWhat::Lacks(lacks) => {
                let keys = lacks.jobs.iter().take(NAMED).filter_map(wire::key);
                let known = keys.filter_map(|key| self.group.line.get(key));
                let packets: Vec<w::Listed> = known.flat_map(write_all).collect();
                for packet in packets {
                    answer(self, PacketWhat::Listed(packet));
                }
            }
            PacketWhat::JobChange(change) => {
                self.others_change(&change);
            }
            PacketWhat::PassedOver(what) if matches!(from, From::Mate(_)) => {
                self.heard_passed(&what);
            }
            _ => {}
        }
    }

    fn lacks(&self, jobs: Vec<w::Key>) -> PacketWhat {
        PacketWhat::Lacks(w::Lacks {
            group: self.group.lending.number().unwrap_or_default().into(),
            jobs,
        })
    }

    /// Asks others whether they have the same: one of the group, or also those of other groups.
    fn compare(&mut self, far: bool) {
        let line = &self.group.line;
        let digest = PacketWhat::Digest(w::Digest {
            group: self.group.lending.number().unwrap_or_default().into(),
            count: line.jobs.len() as u32,
            sum: line.sum(),
            devices: self.group.others.len() as u32 + 1,
            heaps: line.heaps(),
        });
        let dice = self.dice() as usize;
        let group = &mut self.group;
        let up: Vec<Member> = group.others.iter().filter(|o| o.up).map(|o| o.id).collect();
        if let Some(mate) = up.get(dice % up.len().max(1)) {
            group.tell(*mate, digest.clone());
        }
        if far {
            group.lending.tell(Far::Near, digest);
        }
    }

    /// All jobs of some heaps that this device knows of, by name.
    fn name_all(&self, heaps: u32) -> Vec<w::Known> {
        let jobs = self.group.line.jobs.iter();
        let mut jobs: Vec<&Listed> = jobs.filter(|job| is_among(heaps, job.key)).collect();
        jobs.sort_by_key(|job| job.key);
        let name = |job: &&Listed| {
            let (gone, term, count, beat, turn) = job.stamp;
            w::KnownJob {
                turn,
                key: Some(wire::from_key(job.key)),
                term,
                count,
                beat,
                gone,
            }
        };
        let group = self.group.lending.number().unwrap_or_default().into();
        let mut out: Vec<w::Known> = Vec::new();
        for jobs in jobs.chunks(NAMED) {
            let behind = out.last().and_then(|known| known.jobs.last());
            let behind = behind.and_then(|job| job.key.clone());
            out.push(w::Known {
                group,
                jobs: jobs.iter().map(name).collect(),
                behind,
                end: false,
                heaps,
            });
        }
        if out.is_empty() {
            out.push(w::Known {
                group,
                heaps,
                ..w::Known::default()
            });
        }
        if let Some(last) = out.last_mut() {
            last.end = true;
        }
        out
    }

    /// What somebody who knows these does not have, and what this device does not.
    fn compare_with(&self, known: &w::Known) -> (Vec<w::Listed>, Vec<w::Key>) {
        let behind = known.behind.as_ref().and_then(wire::key);
        let theirs: Vec<(Key, Stamp)> = known
            .jobs
            .iter()
            .filter_map(|job| {
                let stamp = (job.gone, job.term, job.count, job.beat, job.turn);
                Some((wire::key(job.key.as_ref()?)?, stamp))
            })
            .collect();
        let last = theirs.last().map(|(key, _)| *key);
        let within = |key: Key| {
            is_among(known.heaps, key)
                && behind.is_none_or(|behind| key > behind)
                && (known.end || last.is_some_and(|last| key <= last))
        };
        let ours = self.group.line.jobs.iter().filter(|job| within(job.key));
        let newer = ours.filter(|job| {
            let mut theirs = theirs.iter();
            let has = theirs.find(|(key, _)| *key == job.key);
            has.is_none_or(|(_, stamp)| *stamp < job.stamp)
        });
        let tell = newer.take(AT_ONCE).flat_map(write_all).collect();
        let today = self.group.lending.today(self.group.now) > 0;
        let lacks = theirs.iter().filter(|(key, stamp)| {
            let old = today && stamp.3 > 0 && self.beat(*key) > stamp.3 + BEATS;
            let ours = self.group.line.get(*key);
            !old && ours.is_none_or(|job| job.stamp < *stamp)
        });
        let lacks = lacks.map(|(key, _)| wire::from_key(*key));
        (tell, lacks.take(AT_ONCE).collect())
    }

    // ---- What a person changes ----

    /// Does something about a job, whichever group's it is. False if there is none, or it
    /// cannot be done now.
    pub(crate) fn change_job(&mut self, change: w::ChangeJob) -> Option<bool> {
        use w::ChangeJobWhat as What;
        let job = wire::key(&change.job?)?;
        let place = match change.what? {
            What::Remove => return Some(self.want_change(job, w::JobChangeWhat::Remove)),
            What::Copies(copies) => {
                let copies = w::JobChangeWhat::Copies(copies.max(1));
                return Some(self.want_change(job, copies));
            }
            What::Hold(held) => return Some(self.want_change(job, w::JobChangeWhat::Hold(held))),
            What::First => None,
            What::Before(before) => Some(Some(wire::key(&before)?)),
            What::Last => Some(None),
        };
        let mut order = self.in_order();
        let at = order.iter().position(|(key, _)| *key == job)?;
        order.remove(at);
        let to = match place {
            None => 0,
            Some(None) => order.len(),
            Some(Some(before)) => order.iter().position(|(key, _)| *key == before)?,
        };
        Some(self.put_at(job, to, &order))
    }

    /// All jobs in order, also those that nobody else knows of yet.
    fn in_order(&self) -> Vec<(Key, i32)> {
        let known = self.group.line.jobs().map(|job| (job.order(), job.key));
        let mut all: Vec<(Order, Key)> = known.collect();
        for package in self.queue.packages.iter().filter(|p| p.origin.is_none()) {
            let order = self.order_of(package);
            let key = Key {
                home: order.1,
                no: order.2,
            };
            match all.iter_mut().find(|(_, known)| *known == key) {
                // By the group's records.
                Some((known, _)) => *known = order,
                None => all.push((order, key)),
            }
        }
        all.sort();
        all.into_iter().map(|(order, key)| (key, order.0)).collect()
    }

    /// Puts a job at a place among the others. Whether all that takes could be asked for.
    fn put_at(&mut self, job: Key, to: usize, others: &[(Key, i32)]) -> bool {
        use crate::group::RANK;
        let before = to.checked_sub(1).and_then(|at| others.get(at)).map(|o| o.1);
        let after = others.get(to).map(|other| other.1);
        let mut rank = match (before, after) {
            (None, None) => 0,
            (None, Some(after)) => after.saturating_sub(RANK),
            (Some(before), None) => before.saturating_add(RANK),
            (Some(before), Some(after)) => {
                before.saturating_add((i64::from(after) - i64::from(before)).max(0) as i32 / 2)
            }
        };
        // Where there is no room between two, those behind go on a little.
        let crowded = before.is_some_and(|before| rank <= before);
        if crowded {
            rank = before.unwrap_or_default().saturating_add(RANK / 2);
        }
        let mut done = self.want_change(job, w::JobChangeWhat::Rank(rank));
        if crowded {
            for (key, known) in &others[to..] {
                if *known > rank {
                    break;
                }
                rank = rank.saturating_add(RANK / 2);
                done &= self.want_change(*key, w::JobChangeWhat::Rank(rank));
            }
        }
        done
    }

    /// Changes a job, or asks the group that has it to.
    fn want_change(&mut self, job: Key, what: w::JobChangeWhat) -> bool {
        let mut packages = self.queue.packages.iter();
        let ours = packages.find(|package| {
            let (home, no) = package.called();
            package.origin.is_none() && (self.group.absolute(home), no) == (job.home, job.no)
        });
        if let Some(package) = ours {
            let id = package.id;
            return self.change_ours(id, &what);
        }
        if self.group.line.get(job).is_none_or(Listed::is_gone) {
            return false;
        }
        let (now, number) = (self.group.now, self.dice());
        let changes = &mut self.group.line.changes;
        // What was asked for of the same before is overtaken.
        let sort = core::mem::discriminant(&what);
        changes.retain(|c| c.job != job || core::mem::discriminant(&c.what) != sort);
        changes.push(Change {
            number,
            job,
            what,
            since: now,
            next: now,
        });
        self.ask_for_changes();
        true
    }

    /// Changes a package that was added in this group.
    fn change_ours(&mut self, id: u32, what: &w::JobChangeWhat) -> bool {
        if !self.may_change(id) {
            return false;
        }
        let change = match what {
            w::JobChangeWhat::Remove => return self.remove(id),
            w::JobChangeWhat::Rank(rank) => What::Rank(*rank),
            w::JobChangeWhat::Copies(copies) => What::Copies(wire::u16_of(*copies).max(1)),
            w::JobChangeWhat::Hold(held) => What::Hold(*held),
        };
        if !self.change_package(id, change)
            && let Some(package) = self.queue.package(id)
        {
            match what {
                w::JobChangeWhat::Rank(rank) => package.rank = *rank,
                w::JobChangeWhat::Copies(copies) => package.copies = wire::u16_of(*copies).max(1),
                w::JobChangeWhat::Hold(held) => package.held = *held,
                w::JobChangeWhat::Remove => {}
            }
            self.sort();
        }
        self.changed();
        true
    }

    /// Asks other groups for what is wanted of their jobs, until it is so.
    fn ask_for_changes(&mut self) {
        let now = self.group.now;
        let group = self.group.lending.number().unwrap_or_default().into();
        let line = &mut self.group.line;
        let mut changes = core::mem::take(&mut line.changes);
        changes.retain(|change| {
            let job = line.jobs.iter().find(|job| job.key == change.job);
            let is_so = job.is_none_or(|job| match &change.what {
                _ if job.is_gone() => true,
                w::JobChangeWhat::Remove => false,
                w::JobChangeWhat::Rank(rank) => job.rank == *rank,
                w::JobChangeWhat::Copies(copies) => job.copies == wire::u16_of(*copies),
                w::JobChangeWhat::Hold(held) => job.held == *held,
            });
            !is_so && now.wrapping_sub(change.since) < CHANGE.0
        });
        let mut say = Vec::new();
        for change in changes.iter_mut().filter(|change| is_due(change.next, now)) {
            change.next = now.wrapping_add(CHANGE.1);
            if let Some(job) = line.jobs.iter().find(|job| job.key == change.job) {
                let what = w::JobChange {
                    group,
                    number: change.number,
                    job: Some(wire::from_key(change.job)),
                    what: Some(change.what.clone()),
                };
                say.push((Far::Group(job.group), PacketWhat::JobChange(what)));
            }
        }
        line.changes = changes;
        for (to, what) in say {
            self.group.lending.tell(to, what);
        }
    }

    fn others_change(&mut self, change: &w::JobChange) -> Option<()> {
        let job = wire::key(change.job.as_ref()?)?;
        if !self.group.board.decides() || !self.group.lending.is_new(change.number) {
            return None;
        }
        let mut packages = self.queue.packages.iter();
        let package = packages.find(|p| p.share == Share::Shared(job) && p.origin.is_none());
        let Some(id) = package.map(|package| package.id) else {
            self.group.lending.forget(change.number);
            return None;
        };
        if !self.change_ours(id, change.what.as_ref()?) {
            // Some of it is on a machine here. It is asked for again.
            self.group.lending.forget(change.number);
        }
        Some(())
    }

    /// Whether there is anything to be done to a package that is on its way to the group.
    pub(crate) fn is_changing(&self, job: Key) -> bool {
        self.group.line.changes.iter().any(|c| c.job == job)
    }
}

/// Whether all have to hear of it, and if not, whether it has to be looked at again although
/// nothing more happens to it.
fn is_news(old: &Listed, new: &Listed, now: u32) -> (bool, bool) {
    let sure = (old.group, old.rank, old.copies, old.held, old.ways_are)
        != (new.group, new.rank, new.copies, new.held, new.ways_are)
        || old.stamp.3 != new.stamp.3
        || old.is_gone()
        || old.name != new.name
        || old.parts.len() != new.parts.len();
    let pairs = || old.parts.iter().zip(&new.parts);
    let open = pairs().any(|(old, new)| {
        (old.left == 0) != (new.left == 0)
            || old.held != new.held
            || new.left < old.left / 2
            || new.left > old.left * 2
    });
    let count = |parts: &[w::Stands]| parts.iter().map(|p| p.made + p.making).sum::<u32>();
    let made = |parts: &[w::Stands]| parts.iter().map(|p| p.made).sum::<u32>();
    let all: u32 = new.parts.iter().map(|p| p.copies).sum::<u32>() * u32::from(new.copies);
    let is_made = made(&new.parts) >= all && made(&old.parts) < all;
    if sure || open || is_made {
        return (true, false);
    }
    let far =
        count(&new.parts).abs_diff(count(&old.parts)) + made(&new.parts).abs_diff(made(&old.parts));
    match far {
        0 => (false, false),
        far if far * 20 >= all => {
            let due = now.wrapping_sub(old.since) >= PROGRESS;
            (due, !due)
        }
        _ => (false, false),
    }
}
