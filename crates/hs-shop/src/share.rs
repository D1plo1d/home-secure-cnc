// SPDX-License-Identifier: AGPL-3.0-or-later

//! The queue that is a whole group's.
//!
//! What is added on one device is given to the group at once: a file that says what
//! the package is made of, its *list*, which every device gets for itself, and a
//! record that names it (`agree.rs`). From then on every device has the package in its
//! queue like its own, the one that it was added on is not needed any more, and a
//! machine that is free claims a copy, and begins once the group has said that it is
//! the only one to. **While the group cannot decide, nothing that it knows of is
//! begun, or may know of.** What a device has not given to it yet it makes by itself.
//!
//! The list is a `List` of `proto/shop.proto`.

use crate::agree::Outcome;
use crate::agree::{
    Change, Claim, Decision, Origin, Place, ROOM, Settled, Sheet, Tally, Version, What,
};
use crate::group::Group;
use crate::queue::{
    File, HERE, Job, Key, Member, Package, Part, Piece, Share, Shared, Which, add_to,
};
use crate::shop::{Drive, Files, Keeps, Shop, Station, Work};
use crate::{Can, Names, Wish, wire};
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message};

/// How long to do without a file that nobody has who can be reached.
const MISSING_FOR: u32 = 60_000;
/// How long to wait before asking the others for the slicer again.
const LOOK_AGAIN: u32 = 300_000;
/// How long to leave a part alone that could not be claimed.
const SHY_FOR: u32 = 2_000;
/// How long to wait before more is given to a group that has no room.
const FULL_FOR: u32 = 60_000;
/// How long a device has to be without a group, or on, before what it kept for one
/// is of no use.
const SETTLED: u32 = 60_000;
/// Milliseconds between looking through claims and files.
const LOOK_EVERY: u32 = 500;
/// Bytes of records kept free for what happens to what is there.
const SPARE: usize = 1200;
/// The most sorts of machines that a list tells of for one file.
const SORTS: usize = 16;
/// The longest list.
const LONGEST: u32 = 64 * 1024;

/// A file on its way here from other devices, which `hs_device` sees to.
#[derive(Clone, Debug)]
pub(crate) struct Coming {
    shared: Shared,
    pub(crate) id: u32,
    from: Member,
    pub(crate) got: u32,
    what: Kind,
}

/// What a file on its way is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Something to make.
    Job,
    /// The list of this package.
    List(Key),
    Slicer,
    /// A time lapse, or the list of a device's.
    Lapse,
    /// What somebody wants to look at: an assembly's instructions.
    Look,
}

impl Coming {
    pub(crate) fn len(&self) -> u32 {
        length(&self.shared)
    }
}

pub(crate) fn length(shared: &Shared) -> u32 {
    u32::from_be_bytes(shared[64..].try_into().expect("4 bytes"))
}

/// The number that a copy of a file has here: so nobody has to keep what is what.
/// Those that were added here have lower ones.
pub(crate) fn number_of(shared: &Shared) -> u32 {
    u32::from_be_bytes(shared[..4].try_into().expect("4 bytes")) | COPY
}

pub(crate) const COPY: u32 = 1 << 31;

/// What a list says.
struct List {
    name: String,
    files: Vec<File>,
    parts: Vec<(String, Vec<u16>, Tally, Vec<Piece>)>,
    /// Which of the files is an assembly's.
    book: Option<usize>,
}

impl List {
    fn read(bytes: &[u8]) -> Option<Self> {
        let list = w::List::decode(bytes)?;
        let files = wire::all(list.files, |file| {
            let shared = wire::shared(&file.shared)?;
            Some(File {
                like: file.like.iter().filter_map(wire::can).collect(),
                id: number_of(&shared),
                len: length(&shared),
                name: wire::short(file.name)?,
                needs: wire::needs(file.needs?)?,
                only: wire::only(file.only.as_ref())?,
                own: false,
                here: false,
                shared: Some(shared),
            })
        })?;
        let parts = wire::all(list.parts, |part| {
            let of: Vec<u16> = part.files.iter().map(|at| wire::u16_of(*at)).collect();
            let known = of.iter().all(|at| usize::from(*at) < files.len());
            let name = wire::short(part.name)?;
            let pieces = wire::pieces(part.pieces)?;
            known.then_some((name, of, Tally::read(&part.first)?, pieces))
        })?;
        Some(Self {
            name: wire::short(list.name)?,
            files,
            parts,
            book: (list.book as usize).checked_sub(1),
        })
    }
}

impl<F: Files> Shop<F> {
    // ---- What `hs_device` asks and tells ----

    /// How the group stands: whether it can decide anything now, or `None` in no
    /// group. For `hs_device::Machine::standing`.
    pub fn set_standing(&mut self, decides: Option<bool>) {
        if core::mem::replace(&mut self.group.board.standing, decides) != decides {
            self.news();
        }
    }

    /// The next thing for the group to agree on. For `hs_device::Machine::propose`.
    pub fn propose(&mut self) -> Option<Change> {
        let (now, me) = (self.group.now, self.group.me);
        let (change, settled) = self.group.board.ask(now, me);
        self.settled(settled);
        change.or_else(|| self.propose_lapses())
    }

    /// What [`Self::to_bytes`] gives now is safe, or nothing is to be. Has to be said for
    /// anything to be shared: what is on its way to the group has to be known to be, also
    /// if the power goes.
    pub fn kept(&mut self) {
        self.group.board.unkept.clear();
    }

    /// What came of that. For `hs_device::Machine::decided`.
    pub fn decided(&mut self, change: &Change, how: Decision) {
        if self.decided_lapses(&change.key, how) {
            return;
        }
        let Some(place) = Place::read(&change.key) else {
            return;
        };
        let now = self.group.now;
        let settled = self.group.board.decided(now, place, how);
        let key = place.key();
        let board = &mut self.group.board;
        if matches!(place, Place::Package(_)) && board.given.contains_key(&key) {
            match how {
                // It stays with the other group.
                Decision::Full if board.given[&key].origin.is_some() => board.take_back(key),
                // Nobody has it, so it is this device's again.
                Decision::Full => {
                    self.take_home(key);
                    self.group.full = Some(now.wrapping_add(FULL_FOR));
                }
                // It was there, and somebody has taken it out before this one knew.
                Decision::Changed if !board.knows(key) => board.take_back(key),
                _ => {}
            }
        }
        self.settled(settled);
        self.refresh(key);
    }

    /// What a record is now. For `hs_device::Machine::record`.
    pub fn record(&mut self, key: &[u8], now: Option<(&[u8], Version)>) {
        if self.record_lapses(key, now) {
            return;
        }
        let Some(place) = Place::read(key) else {
            return;
        };
        let key = place.key();
        let board = &mut self.group.board;
        board.learn(place, now);
        if board.knows(key)
            && let Some(sheet) = board.given.get(&key)
        {
            if board
                .lists()
                .any(|(known, list)| known == key && *list != sheet.list)
            {
                // Another has that number, from before this device forgot everything.
                self.renumber(key);
            } else {
                board.given.remove(&key);
                self.changed();
            }
        }
        self.refresh(key);
    }

    fn settled(&mut self, settled: Vec<Settled>) {
        for one in settled {
            match one {
                Settled::Claim(token, granted) => self.claimed(token, granted),
                // It is not kept any more.
                Settled::End => self.changed(),
                Settled::Lent(token, done) => self.lent(token, done),
                Settled::Other => {}
            }
        }
    }

    // ---- What this device gives to the group ----

    /// Goes on with everything that has to do with the group.
    pub(crate) fn agree(&mut self) {
        let now = self.group.now;
        if self.group.board.decides() {
            self.give_all();
        }
        if now.wrapping_sub(self.group.agreed) < LOOK_EVERY {
            return;
        }
        self.group.agreed = now;
        if self.group.others.is_empty() && self.group.board.standing.is_none() {
            let since = *self.group.alone.get_or_insert(now);
            if now.wrapping_sub(since) >= SETTLED {
                // It is in no group any more, so there is nobody who could have it.
                let given: Vec<Key> = self.group.board.given.keys().copied().collect();
                given.into_iter().for_each(|key| self.take_home(key));
            }
        } else {
            self.group.alone = None;
        }
        self.look_after_claims();
        self.look_for_packages();
        self.look_for_files();
        let since = *self.group.since.get_or_insert(now);
        if now.wrapping_sub(since) >= SETTLED {
            self.clear_out();
        }
    }

    fn give_all(&mut self) {
        let now = self.group.now;
        if self.naming.is_none() || self.group.full.is_some_and(|until| !is_over(until, now)) {
            return;
        }
        self.group.full = None;
        while let Some(at) = self.queue.packages.iter().position(|package| {
            // One that was added before files had names is this device's alone.
            let mut files = package.files();
            package.share == Share::Own
                && files.all(|id| self.queue.file(id).is_some_and(|f| f.shared.is_some()))
        }) {
            if !self.group_has_room() || !self.give_to_group(at) {
                self.group.full = Some(now.wrapping_add(FULL_FOR));
                self.news();
                return;
            }
        }
    }

    /// Whether another package may be given to the group.
    pub(crate) fn group_has_room(&self) -> bool {
        self.group.board.size() + self.lapse_records() + SPARE <= ROOM
    }

    /// Whether it took it. If it did not, it does not know of it.
    fn give_to_group(&mut self, at: usize) -> bool {
        let Some((naming, random)) = self.naming else {
            return false;
        };
        let me = self.group.me;
        let id = self.queue.packages[at].id;
        let mut key = Key { home: me, no: id };
        while self.group.board.knows(key) {
            key.no = self.queue.new_id();
        }
        // What is being made of it goes on, and is claimed from the start.
        let mut claims: Vec<(usize, Job, Claim)> = Vec::new();
        for i in 0..self.stations.len() {
            let station = &self.stations[i];
            let Some(job) = station
                .work
                .job()
                .filter(|j| (j.home, j.package) == (HERE, id))
            else {
                continue;
            };
            let by = Which {
                device: me,
                i: station.no,
            };
            let token = self.queue.new_id();
            let claim = Claim::new(by, token, &self.stations[i].config.name);
            let job = Job {
                home: me,
                token,
                package: key.no,
                ..job
            };
            claims.push((i, job, claim));
        }
        let package = &self.queue.packages[at];
        let first: Vec<Tally> = (0u32..)
            .zip(&package.parts)
            .map(|(at, part)| {
                let claims = claims.iter().filter(|(_, job, _)| job.part == at);
                let claims = claims.map(|(_, job, claim)| Claim {
                    set: Some(job.set),
                    ..claim.clone()
                });
                Tally::new(
                    part.copies,
                    part.held,
                    self.absolute_wish(&part.wish),
                    (me, part.made, &part.sets),
                    claims.collect(),
                )
            })
            .collect();
        let bytes = self.write_list(package, &first);
        let added = self.group.lending.today(self.group.now);
        let sheet = |list| Sheet {
            rank: package.rank,
            copies: package.copies,
            held: package.held,
            list,
            origin: None,
            added,
            rest: Vec::new(),
        };
        let mut secret = [0; 32];
        random(&mut secret);
        let mut name = naming(secret, bytes.len() as u32);
        name.feed(&bytes);
        let list = name.finish();
        let sheet = sheet(list);
        let number = number_of(&list);
        if bytes.len() as u32 > LONGEST
            || !self.create(number, bytes.len() as u32)
            || !self.write(number, 0, &bytes)
        {
            self.files.remove(number);
            return false;
        }
        self.copies.push(number);
        for (i, job, _) in claims {
            let names = self.names(&self.stations[i].work.job().unwrap_or(job));
            let station = &mut self.stations[i];
            station.guest = Some(names);
            station.work.set_job(job);
        }
        self.queue.packages[at].share = Share::Given(key);
        self.group.board.given.insert(key, sheet);
        self.group.board.unkept.push(key);
        self.group.board.first.insert(key, first);
        self.changed();
        true
    }

    /// A package that was on its way to the group, and that nobody has, is this
    /// device's alone again.
    fn take_home(&mut self, key: Key) {
        let me = self.group.me;
        let Some(at) = self.at(key) else {
            return self.group.board.take_back(key);
        };
        let id = self.queue.packages[at].id;
        for (i, part) in self.queue.packages[at].parts.iter_mut().enumerate() {
            if let Some(tally) = self.group.board.part(me, key, i as u16) {
                (part.made, part.sets) = (tally.made(), tally.sets());
            }
            part.making = 0;
            part.taking.clear();
        }
        self.queue.packages[at].share = Share::Own;
        for i in 0..self.stations.len() {
            if let Some(job) = self.stations[i].work.job()
                && (job.home, job.package) == (key.home, key.no)
            {
                let job = Job {
                    home: HERE,
                    token: 0,
                    package: id,
                    ..job
                };
                let station = &mut self.stations[i];
                station.work.set_job(job);
                station.guest = None;
                if let Some(part) = self.queue.part(&job) {
                    part.take(job.set);
                }
            }
        }
        self.group.board.take_back(key);
        self.changed();
    }

    /// Gives a package that is on its way another number.
    fn renumber(&mut self, old: Key) {
        let mut new = old;
        while self.group.board.knows(new) {
            new.no = self.queue.new_id();
        }
        if let Some(at) = self.at(old) {
            self.queue.packages[at].share = Share::Given(new);
        }
        for station in &mut self.stations {
            if let Some(job) = station.work.job()
                && (job.home, job.package) == (old.home, old.no)
            {
                station.work.set_job(Job {
                    package: new.no,
                    ..job
                });
            }
        }
        self.group.board.rename(old, new);
        self.group.board.unkept.push(new);
        self.changed();
    }

    // ---- What the group has ----

    fn at(&self, key: Key) -> Option<usize> {
        let mut packages = self.queue.packages.iter();
        packages.position(|package| package.share.key() == Some(key))
    }

    /// Has the queue show what is known of a package.
    pub(crate) fn refresh(&mut self, key: Key) {
        let me = self.group.me;
        let Some(sheet) = self.group.board.package(key) else {
            if let Some(at) = self.at(key) {
                self.queue.packages.remove(at);
            }
            if !self.group.board.lists().any(|(known, _)| known == key) {
                self.group.board.first.remove(&key);
            }
            self.tidy();
            return self.news();
        };
        let Some(at) = self.at(key).or_else(|| self.open(key, &sheet)) else {
            // Its list has yet to come.
            return self.news();
        };
        let board = &self.group.board;
        let package = &mut self.queue.packages[at];
        (package.rank, package.copies, package.held) = (sheet.rank, sheet.copies, sheet.held);
        // What this device would like it to be is not enough to begin.
        package.origin = board.origin(key).or(sheet.origin.map(Origin::unsettled));
        package.share = match board.knows(key) {
            true => Share::Shared(key),
            false => Share::Given(key),
        };
        for (i, part) in package.parts.iter_mut().enumerate() {
            let Some(tally) = board.part(me, key, i as u16) else {
                continue;
            };
            (part.copies, part.held) = (tally.copies, tally.held);
            (part.made, part.making) = (tally.made(), tally.claims.len() as u16);
            (part.sets, part.taking) = (tally.sets(), tally.taking(sheet.copies));
            part.away = tally.away();
            part.making = part.making.saturating_add(part.away);
            part.wish = tally.wish;
            if let Some(which) = &mut part.wish.station {
                which.device = self.group.relative(which.device);
            }
        }
        self.sort();
        self.news();
    }

    /// Puts the packages in the order that all devices have them in.
    pub(crate) fn sort(&mut self) {
        let me = self.group.me;
        self.queue.packages.sort_by_key(|package| {
            let (home, no) = package.called();
            (package.rank, if home == HERE { me } else { home }, no)
        });
    }

    /// Takes a package into the queue, if its list is here.
    fn open(&mut self, key: Key, sheet: &Sheet) -> Option<usize> {
        let number = number_of(&sheet.list);
        if !self.copies.contains(&number) {
            return None;
        }
        let mut bytes = alloc::vec![0; length(&sheet.list) as usize];
        let count = self.files.read(number, 0, &mut bytes);
        let Some(list) = Some(count)
            .filter(|n| *n == bytes.len())
            .and_then(|_| List::read(&bytes))
        else {
            self.forget_copy(number);
            let until = self.group.now.wrapping_add(MISSING_FOR);
            self.group.missing.push((sheet.list, until));
            return None;
        };
        let mut ids = Vec::new();
        for file in list.files {
            ids.push(self.know(file));
        }
        let mut package = Package {
            id: self.queue.new_id(),
            name: list.name,
            copies: sheet.copies,
            parts: Vec::new(),
            held: sheet.held,
            rank: sheet.rank,
            share: Share::Given(key),
            book: list.book.and_then(|at| ids.get(at).copied()),
            origin: sheet.origin,
        };
        let mut first = Vec::new();
        for (at, (name, files, tally, pieces)) in (0u32..).zip(list.parts) {
            // Of what another group has added only some of one part.
            let tally = match sheet.origin {
                None => tally,
                Some(origin) => tally.for_others(origin.of.1 == at),
            };
            package.parts.push(Part {
                id: self.queue.new_id(),
                name,
                copies: tally.copies,
                files: files.iter().map(|at| ids[usize::from(*at)]).collect(),
                pieces,
                ..Part::default()
            });
            first.push(tally);
        }
        self.group.board.first.insert(key, first);
        self.queue.packages.push(package);
        Some(self.queue.packages.len() - 1)
    }

    /// The number of a file that a list tells of.
    fn know(&mut self, mut file: File) -> u32 {
        if let Some(known) = self.queue.files.iter().find(|f| f.shared == file.shared) {
            return known.id;
        }
        if let Some(at) = self
            .mine
            .iter()
            .position(|(_, shared)| Some(*shared) == file.shared)
        {
            // It was added here, before this device was last switched on.
            file.id = self.mine.remove(at).0;
            (file.own, file.here) = (true, true);
        } else {
            file.here = self.copies.contains(&file.id);
        }
        for which in file.only.iter_mut().flatten() {
            which.device = self.group.relative(which.device);
        }
        let id = file.id;
        self.queue.files.push(file);
        id
    }

    fn write_list(&self, package: &Package, first: &[Tally]) -> Vec<u8> {
        let mut files: Vec<u32> = Vec::new();
        for id in package.files() {
            if !files.contains(&id) {
                files.push(id);
            }
        }
        let known = files.iter().filter_map(|id| self.queue.file(*id));
        let known = known.map(|file| {
            let absolute = |only: &Vec<Which>| only.iter().map(|w| self.absolute(*w)).collect();
            let only: Option<Vec<Which>> = file.only.as_ref().map(absolute);
            let like = self.can_do(file.only.as_ref());
            w::File {
                like: like.into_iter().map(wire::from_can).collect(),
                id: 0,
                name: wire::cut(&file.name),
                len: 0,
                needs: Some(wire::from_needs(&file.needs)),
                only: wire::from_only(only.as_ref()),
                shared: file.shared.unwrap_or([0; 68]).into(),
            }
        });
        let parts = package.parts.iter().zip(first).map(|(part, tally)| {
            let place = |id: &u32| files.iter().position(|known| known == id);
            let places = part.files.iter().map(place);
            w::ListPart {
                name: wire::cut(&part.name),
                files: places.map(|at| at.unwrap_or_default() as u32).collect(),
                first: tally.bytes(),
                pieces: wire::from_pieces(&part.pieces),
            }
        });
        let book = package
            .book
            .and_then(|book| files.iter().position(|id| *id == book));
        let list = w::List {
            name: wire::cut(&package.name),
            files: known.collect(),
            parts: parts.collect(),
            book: book.map_or(0, |at| at as u32 + 1),
        };
        list.to_bytes()
    }

    /// What the machines that a file was sliced for can do, each sort once.
    fn can_do(&self, only: Option<&Vec<Which>>) -> Vec<&Can> {
        let mut sorts: Vec<&Can> = Vec::new();
        let only = only.map_or(&[][..], |only| only);
        for view in self.views(false).filter(|v| only.contains(&v.which)) {
            if sorts.len() < SORTS && !view.can.model.is_empty() && !sorts.contains(&view.can) {
                sorts.push(view.can);
            }
        }
        sorts
    }

    /// A machine as all devices name it.
    pub(crate) fn absolute(&self, which: Which) -> Which {
        Which {
            device: self.group.absolute(which.device),
            ..which
        }
    }

    pub(crate) fn absolute_wish(&self, wish: &Wish) -> Wish {
        Wish {
            station: wish.station.map(|which| self.absolute(which)),
            ..wish.clone()
        }
    }

    /// What something that is made is called.
    pub fn names(&self, job: &Job) -> Names {
        let package = self.queue.package_of(job);
        let part = package.and_then(|package| package.parts.get(job.part as usize));
        // What is another group's counts as that one counts it.
        let whole = (job.set, package.map_or(1, |package| package.copies));
        let (set, sets) = match package.and_then(|package| package.origin) {
            None => whole,
            Some(origin) => origin.place(job.set).unwrap_or((0, 1)),
        };
        Names {
            package: package.map(|p| p.name.clone()).unwrap_or_default(),
            part: part.map(|p| p.name.clone()).unwrap_or_default(),
            seconds: self.queue.file(job.file).map_or(0, |f| f.needs.seconds),
            set,
            sets,
        }
    }

    // ---- Who makes what ----

    /// Asks the group for something to make on a machine.
    pub(crate) fn claim(&mut self, i: usize, job: Job) {
        let token = self.queue.new_id();
        let job = Job { token, ..job };
        let station = &mut self.stations[i];
        station.seat.taking = Some(job);
        let by = Which {
            device: self.group.me,
            i: station.no,
        };
        let claim = Claim::new(by, token, &station.config.name);
        let place = Place::Part(key_of(&job), job.part as u16);
        self.group.board.add(place, What::Claim(claim));
    }

    /// Leaves it, if the group has not been asked yet. If it has, and says yes, it is
    /// given back then.
    pub(crate) fn unclaim(&mut self, i: usize) {
        if let Some(job) = self.stations[i].seat.taking.take() {
            self.group.board.unclaim(job.token);
        }
    }

    fn claimed(&mut self, token: u32, granted: bool) {
        let taking = |s: &Station| s.seat.taking.is_some_and(|job| job.token == token);
        let Some(i) = self.stations.iter().position(taking) else {
            return;
        };
        let Some(job) = self.stations[i].seat.taking.take() else {
            return;
        };
        // For which one it is was settled only now.
        let known = self.group.board.known(key_of(&job), job.part as u16);
        let mut claims = known.map_or(&[][..], |tally| &tally.claims).iter();
        let claim = claims.find(|c| (c.by.device, c.token) == (self.group.me, token));
        let job = Job {
            set: claim.and_then(|claim| claim.set).unwrap_or(job.set),
            ..job
        };
        let names = self.names(&job);
        let until = self.group.now.wrapping_add(SHY_FOR);
        let station = &mut self.stations[i];
        if !granted {
            station.seat.shy.push((key_of(&job), job.part, until));
        } else if station.work == Work::Clear && station.guide.is_none() {
            // Off it goes once its file is here.
            (station.work, station.guest) = (Work::Fetching(job), Some(names));
            self.changed();
        }
    }

    /// Whether the group says that a copy is this device's to make.
    fn is_claimed(&self, job: &Job) -> bool {
        let tally = self.group.board.known(key_of(job), job.part as u16);
        let me = self.group.me;
        tally.is_some_and(|tally| {
            let mut claims = tally.claims.iter();
            claims.any(|claim| (claim.by.device, claim.token) == (me, job.token))
        })
    }

    fn look_after_claims(&mut self) {
        if self.group.board.standing.is_none() {
            return;
        }
        let now = self.group.now;
        for i in 0..self.stations.len() {
            self.stations[i]
                .seat
                .shy
                .retain(|(_, _, until)| !is_over(*until, now));
            // Somebody has said that it is not being made, or has taken it out.
            if let Work::Fetching(job) = self.stations[i].work
                && !self.is_claimed(&job)
            {
                let station = &mut self.stations[i];
                (station.work, station.guest) = (Work::Clear, None);
                self.changed();
            }
        }
        // What was forgotten in a power cut, or was granted when the machine had
        // something else to do.
        let mut held: Vec<(Key, u16, u32)> = Vec::new();
        for station in &self.stations {
            let jobs = station.work.job().into_iter().chain(station.seat.taking);
            held.extend(jobs.map(|job| (key_of(&job), job.part as u16, job.token)));
        }
        let owed = self.group.board.owed();
        held.extend(owed.map(|(key, at, token, _)| (key, at, token)));
        for one in self.group.board.mine(self.group.me) {
            if !held.contains(&one) {
                let (key, at, token) = one;
                let what = What::End(token, Outcome::Again);
                self.group.board.add(Place::Part(key, at), what);
                self.refresh(key);
            }
        }
    }

    /// Something is not on a machine of this device any more: whoever's queue it
    /// is in hears how it came out.
    pub(crate) fn settle(&mut self, job: &Job, outcome: Outcome) {
        if job.home == HERE {
            if let Some(part) = self.queue.part(job) {
                part.leave(job.set);
                match outcome {
                    Outcome::Made => part.count(job.set, 1),
                    Outcome::Again => {}
                    Outcome::Held => part.held = true,
                }
            }
        } else {
            let key = key_of(job);
            let place = Place::Part(key, job.part as u16);
            let what = What::End(job.token, outcome);
            self.group.board.add(place, what);
            self.refresh(key);
        }
        self.changed();
    }

    /// Gives a part back that did not get as far as being begun.
    pub(crate) fn give_back(&mut self, i: usize, job: Job) {
        let station = &mut self.stations[i];
        (station.work, station.guest) = (Work::Clear, None);
        self.settle(&job, Outcome::Again);
        self.tidy();
    }

    // ---- What a person changes ----

    /// Whether a package can be changed now: not one that the group cannot decide
    /// about.
    pub(crate) fn may_change(&self, id: u32) -> bool {
        let mut packages = self.queue.packages.iter();
        let share = packages.find(|p| p.id == id).map(|p| p.share);
        share.is_none_or(|share| share == Share::Own) || self.group.board.decides()
    }

    /// Changes a package of the group. False if it is this device's own.
    pub(crate) fn change_package(&mut self, id: u32, what: What) -> bool {
        let key = self.queue.package(id).and_then(|p| p.share.key());
        let Some(key) = key else { return false };
        self.group.board.add(Place::Package(key), what);
        self.refresh(key);
        true
    }

    /// Changes a part of a package of the group. False if it is this device's own.
    pub(crate) fn change_part(&mut self, id: u32, at: usize, what: What) -> bool {
        let key = self.queue.package(id).and_then(|p| p.share.key());
        let Some(key) = key else { return false };
        self.group.board.add(Place::Part(key, at as u16), what);
        self.refresh(key);
        true
    }

    /// One more of a part, as one of those made was no good after all: one of those for a certain
    /// copy of the package, or it does not matter which.
    pub(crate) fn one_more(&mut self, id: u32, at: usize, set: Option<u16>) {
        let me = self.group.me;
        let Some(package) = self.queue.package(id) else {
            return;
        };
        let copies = package.copies;
        let part = &mut package.parts[at];
        let sets = part.for_each(copies);
        // The last that has one.
        let has = |k: &usize| sets.get(*k).is_some_and(|made| *made > 0);
        let last = || (0..sets.len()).rev().find(has).unwrap_or(0) as u16;
        let set = match set {
            Some(set) if !has(&set.into()) => return,
            set => set.unwrap_or_else(last),
        };
        if part.made == 0 {
            return;
        }
        match package.share.key() {
            None => {
                // From now on it is known for all of them.
                part.sets = sets;
                part.count(set, -1);
            }
            Some(key) => {
                let tally = self.group.board.part(me, key, at as u16);
                let (bad, mut bad_sets) =
                    tally.map_or_else(Default::default, |t| (t.bad(me), t.bad_sets(me)));
                add_to(&mut bad_sets, set, 1);
                self.change_part(id, at, What::Bad(bad.saturating_add(1), bad_sets));
            }
        }
    }

    /// The machines of other devices that make a part, and whether each can be
    /// reached.
    pub(crate) fn elsewhere(&self, package: &Package, at: usize) -> Vec<(&Claim, bool)> {
        let tally = package
            .share
            .key()
            .and_then(|key| self.group.board.known(key, at as u16));
        let claims = tally.map_or(&[][..], |tally| &tally.claims);
        claims
            .iter()
            .filter(|claim| claim.by.device != self.group.me)
            .map(|claim| (claim, self.group.is_there(claim.by.device)))
            .collect()
    }

    /// A person says that a part is not being made on devices that are gone. Whether
    /// any was.
    pub(crate) fn forget_gone(&mut self, id: u32, at: usize) -> bool {
        let Some(package) = self.queue.packages.iter().find(|p| p.id == id) else {
            return false;
        };
        let elsewhere = self.elsewhere(package, at).into_iter();
        let gone: Vec<(Member, u32)> = elsewhere
            .filter(|(_, there)| !there)
            .map(|(claim, _)| (claim.by.device, claim.token))
            .collect();
        !gone.is_empty() && self.change_part(id, at, What::Forget(gone))
    }

    // ---- Files ----

    /// Has a file of the group's queue come here, for somebody to look at. False if there is
    /// none.
    pub(crate) fn look_for(&mut self, id: u32) -> bool {
        let Some(file) = self.queue.file(id) else {
            return false;
        };
        if !file.here {
            self.group.looks_for = Some(id);
        }
        true
    }

    /// Makes room for a file, if need be by forgetting copies that can be had again.
    pub(crate) fn create(&mut self, id: u32, len: u32) -> bool {
        self.files.remove(id);
        while !self.files.create(id, len) {
            if !self.forget_one() {
                return false;
            }
        }
        true
    }

    /// Writes to a file, the same way.
    pub(crate) fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        while !self.files.write(id, at, bytes) {
            if !self.forget_one() {
                return false;
            }
        }
        true
    }

    /// Forgets a copy of something to make that is not in use, one of what is made
    /// first.
    fn forget_one(&mut self) -> bool {
        if self.files.keeps() == Keeps::Lost {
            return false;
        }
        let used = |id: u32| {
            self.stations
                .iter()
                .any(|s| s.work.job().is_some_and(|j| j.file == id))
        };
        let copies = self
            .queue
            .files
            .iter()
            .filter(|f| f.here && !f.own && !used(f.id));
        let needed = |id: u32| {
            let open = self.queue.packages.iter().filter(|p| !p.is_made());
            open.flat_map(Package::files).any(|used| used == id)
        };
        // Before those a time lapse of another device, which somebody has looked at.
        let lapse = self.copies.iter().find(|id| {
            let mut all = self.lapses.all();
            all.any(|(_, lapse)| crate::share::number_of(&lapse.shared) == **id)
        });
        let id = lapse.copied();
        let Some(id) = id.or_else(|| copies.map(|f| f.id).min_by_key(|id| needed(*id))) else {
            return false;
        };
        self.forget_copy(id);
        true
    }

    pub(crate) fn forget_copy(&mut self, id: u32) {
        self.files.remove(id);
        self.copies.retain(|copy| *copy != id);
        if let Some(file) = self.queue.files.iter_mut().find(|file| file.id == id) {
            file.here = false;
        }
    }

    /// Whether nobody who can be reached has a file, as far as is known.
    pub(crate) fn is_missing(&self, file: &File) -> bool {
        let missing = |shared| self.group.missing.iter().any(|(known, _)| *known == shared);
        !file.here && file.shared.is_none_or(missing)
    }

    /// Puts packages into the queue that are not in it although all there is to know about
    /// them is here: this device had asked for one to go, and the group had other news.
    fn look_for_packages(&mut self) {
        let lists = self.group.board.lists();
        let here = lists.filter(|(_, list)| self.copies.contains(&number_of(list)));
        let missing = here.filter(|(key, _)| self.at(*key).is_none());
        let missing: Vec<Key> = missing.map(|(key, _)| key).collect();
        for key in missing {
            if self.group.board.package(key).is_some() {
                self.refresh(key);
            }
        }
    }

    fn look_for_files(&mut self) {
        let now = self.group.now;
        self.group
            .missing
            .retain(|(_, until)| !is_over(*until, now));
        let waits = |s: &Station, id| matches!(s.work, Work::Fetching(job) if job.file == id);
        let waiting = self.stations.iter().any(|station| {
            let Work::Fetching(job) = station.work else {
                return false;
            };
            self.queue.file(job.file).is_some_and(|file| !file.here)
        });
        if let Some(coming) = &self.group.coming {
            let wanted = match coming.what {
                // A job does not wait for it.
                Kind::Slicer => !waiting && self.packs_wanted().any(|pack| pack == coming.shared),
                Kind::List(key) => {
                    let mut lists = self.group.board.lists();
                    lists.any(|(known, list)| known == key && *list == coming.shared)
                }
                Kind::Job => self.stations.iter().any(|s| waits(s, coming.id)),
                Kind::Lapse => {
                    let next = self.lapse_to_get().map(|(shared, _)| shared);
                    !waiting && next == Some(coming.shared)
                }
                Kind::Look => !waiting && self.group.looks_for == Some(coming.id),
            };
            if wanted {
                return;
            }
            let id = coming.id;
            self.group.coming = None;
            self.files.remove(id);
        }
        // What a machine waits for, and then what there is to make.
        let file = self.stations.iter().find_map(|station| {
            let Work::Fetching(job) = station.work else {
                return None;
            };
            let file = self.queue.file(job.file).filter(|file| !file.here)?;
            Some((file.shared?, file.id, job.home, Kind::Job))
        });
        let list =
            || {
                self.group.board.lists().find_map(|(key, list)| {
                    let number = number_of(list);
                    let missing = self.group.missing.iter().any(|(known, _)| known == list);
                    (!missing && !self.copies.contains(&number) && self.at(key).is_none())
                        .then_some((*list, number, key.home, Kind::List(key)))
                })
            };
        let slicer = || {
            let missing = |pack: &Shared| self.group.missing.iter().any(|(known, _)| known == pack);
            let pack = self.packs_wanted().find(|pack| !missing(pack))?;
            Some((pack, number_of(&pack), HERE, Kind::Slicer))
        };
        let lapse = || {
            let (shared, home) = self.lapse_to_get()?;
            Some((shared, number_of(&shared), home, Kind::Lapse))
        };
        let look = || {
            let file = self
                .queue
                .file(self.group.looks_for?)
                .filter(|file| !file.here)?;
            Some((file.shared?, file.id, HERE, Kind::Look))
        };
        let next = file
            .or_else(list)
            .or_else(look)
            .or_else(slicer)
            .or_else(lapse);
        let Some((shared, id, home, what)) = next else {
            return;
        };
        let len = length(&shared);
        // Whoever it was added on has it, or once had.
        let others = &self.group.others;
        let from = match others
            .iter()
            .find(|other| other.id == home)
            .or(others.first())
        {
            Some(other) => other.id,
            None => home,
        };
        self.group.coming = Some(Coming {
            shared,
            id,
            from,
            got: 0,
            what,
        });
        if len == 0 || matches!(what, Kind::List(_)) && len > LONGEST || !self.create(id, len) {
            self.arrival_failed();
        }
    }

    /// The file to get now, if any: what devices call it, and who should have it.
    /// The same one until [`Self::arrival_over`]. Others of the group may have it
    /// too.
    pub fn wanted(&self) -> Option<(Shared, Member)> {
        let coming = self.group.coming.as_ref()?;
        Some((coming.shared, coming.from))
    }

    /// The other group that has it too, if there is one.
    pub fn wanted_from(&self) -> Option<u16> {
        let coming = self.group.coming.as_ref()?;
        let origin = |key| self.group.board.package(key)?.origin;
        match coming.what {
            Kind::List(key) => origin(key),
            _ => {
                let has = |p: &&Package| p.files().any(|id| id == coming.id);
                let mut packages = self.queue.packages.iter().filter(has);
                packages.find_map(|package| package.origin)
            }
        }
        .map(|origin| origin.group)
    }

    /// The next bytes of the file that is wanted. From the start again if what there
    /// was is wrong. Whether it is still wanted.
    pub fn arrived(&mut self, id: &[u8; 32], at: u32, bytes: &[u8]) -> bool {
        let Some(coming) = self.group.coming.clone().filter(|c| c.shared[..32] == *id) else {
            return false;
        };
        let mut got = coming.got;
        if at == 0 && got > 0 {
            got = 0;
            if !self.create(coming.id, coming.len()) {
                self.arrival_failed();
                return false;
            }
        }
        let end = at.checked_add(bytes.len() as u32);
        let Some(end) = end.filter(|end| at == got && *end <= coming.len()) else {
            self.arrival_failed();
            return false;
        };
        if !self.write(coming.id, at, bytes) {
            self.arrival_failed();
            return false;
        }
        if let Some(coming) = &mut self.group.coming {
            coming.got = end;
        }
        true
    }

    /// The file that was wanted is all there and what it should be; or nobody that
    /// can be reached has it.
    pub fn arrival_over(&mut self, id: &[u8; 32], whole: bool) {
        let Some(coming) = self.group.coming.as_ref().filter(|c| c.shared[..32] == *id) else {
            return;
        };
        if !whole || coming.got != coming.len() {
            return self.arrival_failed();
        }
        let coming = coming.clone();
        let (id, what) = (coming.id, coming.what);
        self.group.coming = None;
        if id & COPY != 0 {
            self.copies.push(id);
        }
        if let Some(file) = self.queue.files.iter_mut().find(|file| file.id == id) {
            file.here = true;
        }
        match what {
            Kind::List(key) => self.refresh(key),
            Kind::Slicer => self.pack_came(),
            Kind::Lapse => self.lapse_came(&coming.shared),
            Kind::Look => {
                self.group.looks_for = None;
                self.news();
            }
            Kind::Job => self.news(),
        }
    }

    fn arrival_failed(&mut self) {
        let Some(coming) = self.group.coming.take() else {
            return;
        };
        self.files.remove(coming.id);
        let pause = match coming.what {
            // The app may bring it any time.
            Kind::Slicer => {
                for held in &mut self.held {
                    let mut all = [&held.release, &held.newer].into_iter().flatten();
                    held.heard &= all.all(|release| release.pack != coming.shared);
                }
                LOOK_AGAIN
            }
            Kind::Look => {
                self.group.looks_for = None;
                0
            }
            _ => MISSING_FOR,
        };
        let until = self.group.now.wrapping_add(pause);
        self.group.missing.push((coming.shared, until));
        for i in 0..self.stations.len() {
            if let Work::Fetching(job) = self.stations[i].work
                && job.file == coming.id
                && coming.what == Kind::Job
            {
                self.give_back(i, job);
            }
        }
        self.news();
    }

    /// How much of a machine's file is here, and how much there is.
    pub fn fetch_stands(&self, i: usize) -> Option<(u32, u32)> {
        let Work::Fetching(job) = self.stations[i].work else {
            return None;
        };
        let file = self.queue.file(job.file).filter(|file| !file.here)?;
        let coming = self.group.coming.as_ref().filter(|c| c.id == file.id);
        Some((coming.map_or(0, |coming| coming.got), file.len))
    }

    /// Goes on with something that has been claimed.
    pub(crate) fn go_on(&mut self, i: usize, job: Job, drive: &mut dyn Drive) {
        let here = self.queue.file(job.file).is_some_and(|file| file.here);
        if here && self.group.board.decides() && self.is_claimed(&job) {
            self.begin_job(i, job, drive);
        }
    }

    /// What devices call the files of all that there is to make, and the slicer. Others keep copies of
    /// them, and the more devices ask for that, the less it depends on any.
    pub fn own_files(&self) -> impl Iterator<Item = &Shared> {
        let files = self.queue.files.iter();
        let lists = self.group.board.lists().map(|(_, list)| list);
        let slicers = self.releases_here().map(|release| &release.pack);
        let files = files.filter_map(|file| file.shared.as_ref());
        files.chain(lists).chain(slicers).chain(self.lapses.files())
    }

    /// Reads bytes of a file for another device, which asks for it by the start of
    /// what devices call it ([`Shared`]). The key to it, and how many bytes.
    pub fn give(&mut self, id: &[u8; 32], at: u32, out: &mut [u8]) -> Option<([u8; 32], usize)> {
        let is = |shared: &Shared| shared[..32] == *id;
        let files = self.queue.files.iter().filter(|file| file.here);
        let mut files = files.filter_map(|file| Some((file.id, file.shared?)));
        let slicer = || {
            let mut all = self.releases_here().map(|release| release.pack);
            all.find(is).map(|pack| (number_of(&pack), pack))
        };
        let found = files
            .find(|(_, shared)| is(shared))
            .or_else(slicer)
            .or_else(|| {
                let mut lists = self.group.board.lists();
                let (_, list) = lists.find(|(_, list)| is(list))?;
                let number = number_of(list);
                self.copies.contains(&number).then_some((number, *list))
            });
        let lapse = || {
            let mut all = self.lapses.all();
            let (device, lapse) = all.find(|(_, lapse)| is(&lapse.shared))?;
            let (number, here) = self.lapse_stands(device, lapse);
            here.then_some((number, lapse.shared))
        };
        let list = || {
            let mut files = self.lapses.files();
            let list = files.find(|shared| is(shared))?;
            let number = number_of(list);
            self.copies.contains(&number).then_some((number, *list))
        };
        let (file, shared) = found.or_else(lapse).or_else(list)?;
        let key = shared[32..64].try_into().expect("32 bytes");
        Some((key, self.files.read(file, at, out)))
    }

    /// Forgets files that were kept for a queue that is not there any more.
    fn clear_out(&mut self) {
        // While a list is missing nobody knows what was in it.
        let lists: Vec<(Key, u32)> = self
            .group
            .board
            .lists()
            .map(|(key, list)| (key, number_of(list)))
            .collect();
        let hidden = lists
            .iter()
            .any(|(key, _)| self.at(*key).is_none() && self.group.board.package(*key).is_some());
        if hidden || self.group.coming.is_some() {
            return;
        }
        let slicers: Vec<u32> = self.packs().map(number_of).collect();
        let known = |id: u32| {
            slicers.contains(&id)
                || self.lapses.knows(id)
                || lists.iter().any(|(_, list)| *list == id)
                || self.queue.file(id).is_some()
        };
        let gone: Vec<u32> = self
            .copies
            .iter()
            .copied()
            .filter(|id| !known(*id))
            .collect();
        gone.into_iter().for_each(|id| self.forget_copy(id));
        if !self.mine.is_empty() {
            for (id, _) in core::mem::take(&mut self.mine) {
                self.files.remove(id);
            }
            self.changed();
        }
    }
}

impl Group {
    /// How much of the slicer has come from other devices.
    pub(crate) fn pack_got(&self, pack: &Shared) -> u32 {
        let coming = self.coming.as_ref().filter(|c| c.shared == *pack);
        coming.map_or(0, |coming| coming.got)
    }

    /// Whether nobody who can be reached had it a moment ago.
    pub(crate) fn is_missing(&self, shared: &Shared) -> bool {
        self.missing.iter().any(|(missing, _)| missing == shared)
    }

    /// How much of a file has come from other devices, if it is on its way.
    pub(crate) fn got(&self, id: u32) -> Option<u32> {
        let coming = self.coming.as_ref().filter(|coming| coming.id == id);
        coming.map(|coming| coming.got)
    }

    /// Somebody has it, so there is no need to wait before asking for it again.
    pub(crate) fn ask_again(&mut self, pack: &Shared) {
        self.missing.retain(|(missing, _)| missing != pack);
    }

    /// Does not go on getting it from them: the app brings it.
    pub(crate) fn leave_pack(&mut self, pack: &Shared) {
        self.coming.take_if(|coming| coming.shared == *pack);
    }
}

/// The package that a job of the group's queue is for.
pub(crate) fn key_of(job: &Job) -> Key {
    Key {
        home: job.home,
        no: job.package,
    }
}

fn is_over(until: u32, now: u32) -> bool {
    until.wrapping_sub(now) as i32 <= 0
}
