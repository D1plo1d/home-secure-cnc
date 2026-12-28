// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Can, Needs, Origin, Wish};
use alloc::string::String;
use alloc::vec::Vec;

/// A G-code file the shop has.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Its number.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its length in bytes.
    pub len: u32,
    /// What it needs.
    pub needs: Needs,
    /// The machines it was sliced for; `None` for any that can
    /// make it.
    pub only: Option<Vec<Which>>,
    /// What those can do: another of the same model that can do the same will do too.
    pub like: Vec<Can>,
    /// Whether it was added here, and is not a copy of what another device has.
    pub own: bool,
    /// Whether it is here, and not only known from a list ([`Share`]).
    pub here: bool,
    /// What devices call it. `None`: only this one can have it.
    pub shared: Option<Shared>,
}

/// What a file is called among devices, and the key to it: `hs_device::FileRef` as
/// bytes. Whoever has this can get the file and read it, so it is told to nobody
/// but the devices of the group. The first 32 bytes are what it is asked for by, the
/// next 32 the key.
pub type Shared = [u8; 68];

/// Finds out what a file is to be called, while it goes by.
pub trait Naming: core::fmt::Debug + Send {
    /// The next bytes of it.
    fn feed(&mut self, bytes: &[u8]);
    /// That was all.
    fn finish(self: alloc::boxed::Box<Self>) -> Shared;
}

/// A device of the group: the first eight bytes of its identity.
pub type Member = [u8; 8];

/// This device, whichever it is.
pub const HERE: Member = [0; 8];

/// A machine: which device drives it, and its number there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Which {
    /// The device, or [`HERE`].
    pub device: Member,
    /// The machine's number, which stays its own when others are taken away.
    pub i: u8,
}

impl Which {
    /// A machine of this device.
    pub const fn here(i: usize) -> Self {
        Self {
            device: HERE,
            i: i as u8,
        }
    }
}

/// What devices call a package: the one that it was added on, and its number there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    /// The device.
    pub home: Member,
    /// The number.
    pub no: u32,
}

/// Whose a package is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Share {
    /// This device's: no other knows of it.
    #[default]
    Own,
    /// On its way to the group, which may have it already: nobody has said. Nothing
    /// of it is begun until then.
    Given(Key),
    /// The group's.
    Shared(Key),
}

impl Share {
    /// What devices call it, if any but this one may know of it.
    pub fn key(self) -> Option<Key> {
        match self {
            Self::Own => None,
            Self::Given(key) | Self::Shared(key) => Some(key),
        }
    }
}

/// Some of one part of an assembly: `docs/assembly.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// As the assembly's file calls it.
    pub part: String,
    /// How many.
    pub count: u16,
}

/// Of how many copies of a package it is known which of them each thing is for. Those after
/// that get theirs in turn.
pub(crate) const SETS: u16 = 250;

/// How many are made for each of a package's copies, at most [`SETS`] of them, and no more for
/// any than it needs. `sets`: as far as that is known. What nobody knows of, or is over because
/// somebody wants fewer now, is for the first that lacks one, as one is like the other.
pub(crate) fn spread(sets: &[u16], made: u16, copies: u16, packages: u16) -> Vec<u16> {
    let known = |k: u16| sets.get(usize::from(k)).copied().unwrap_or(0);
    let mut out: Vec<u16> = (0..packages.min(SETS))
        .map(|k| known(k).min(copies))
        .collect();
    let sum = out.iter().copied().map(u32::from).sum::<u32>();
    let mut over = sum.saturating_sub(made.into()) as u16;
    for count in out.iter_mut().rev() {
        let less = over.min(*count);
        (*count, over) = (*count - less, over - less);
    }
    let mut left = u32::from(made).saturating_sub(sum) as u16;
    for count in &mut out {
        let more = left.min(copies - *count);
        (*count, left) = (*count + more, left - more);
    }
    out
}

/// Which of a package's copies the next one is for: the first that lacks one, if those that are
/// being made (`taking`) come out well.
pub(crate) fn next_set(there: &[u16], taking: &[u16], copies: u16, packages: u16) -> u16 {
    let coming = |k: u16| taking.iter().filter(|set| **set == k).count();
    let lacks = |k: &u16| usize::from(there[usize::from(*k)]) + coming(*k) < copies.into();
    let last = packages.saturating_sub(1);
    // Or all of those have theirs.
    (0..there.len() as u16)
        .find(lacks)
        .unwrap_or(SETS.min(last))
}

/// One part of a package.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// Its number.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// How many of it one package has.
    pub copies: u16,
    /// Files that make it, any of which will do: one for each model of machine,
    /// say.
    pub files: Vec<u32>,
    /// What a person asks for on top of what the files say.
    pub wish: Wish,
    /// How many are made.
    pub made: u16,
    /// How many are being made.
    pub making: u16,
    /// How many of those other groups are to make.
    pub away: u16,
    /// How many are made for each of the package's copies, as far as anybody knows:
    /// [`Self::for_each`].
    pub sets: Vec<u16>,
    /// Which of the copies those are for that are being made.
    pub taking: Vec<u16>,
    /// Which parts of an assembly each of it is. Several may lie on one bed or one sheet.
    pub pieces: Vec<Piece>,
    /// Left alone after something went wrong, until a person says to go on.
    pub held: bool,
}

impl Part {
    /// How many are made for each of a package's copies, up to the 250th.
    pub fn for_each(&self, packages: u16) -> Vec<u16> {
        spread(&self.sets, self.made, self.copies, packages)
    }

    /// Which of the package's copies the next one is for.
    pub(crate) fn next_set(&self, packages: u16) -> u16 {
        next_set(
            &self.for_each(packages),
            &self.taking,
            self.copies,
            packages,
        )
    }

    /// One more is being made.
    pub(crate) fn take(&mut self, set: u16) {
        self.making += 1;
        self.taking.push(set);
    }

    /// One is not being made any more.
    pub(crate) fn leave(&mut self, set: u16) {
        self.making = self.making.saturating_sub(1);
        if let Some(at) = self.taking.iter().position(|taken| *taken == set) {
            self.taking.swap_remove(at);
        }
    }

    /// One more is made, or `by` less.
    pub(crate) fn count(&mut self, set: u16, by: i32) {
        self.made = self.made.saturating_add_signed(by as i16);
        add_to(&mut self.sets, set, by);
    }
}

/// Counts something for one of a package's copies.
pub(crate) fn add_to(sets: &mut Vec<u16>, set: u16, by: i32) {
    if set < SETS {
        let at = usize::from(set);
        if sets.len() <= at {
            sets.resize(at + 1, 0);
        }
        sets[at] = sets[at].saturating_add_signed(by as i16);
    }
}

/// Parts that belong together, such as everything for one lamp.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    /// Its number.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// How many of it to make.
    pub copies: u16,
    /// What it is made of.
    pub parts: Vec<Part>,
    /// Not to be started for now.
    pub held: bool,
    /// Its place: the lowest is made first.
    pub rank: i32,
    /// Whose it is.
    pub share: Share,
    /// The file of the assembly that it was made from, with its instructions, if it was.
    pub book: Option<u32>,
    /// It is another group's, and this one makes some of one part of it.
    pub origin: Option<Origin>,
}

impl Package {
    /// The home and the number that a [`Job`] of it has.
    pub fn called(&self) -> (Member, u32) {
        self.share
            .key()
            .map_or((HERE, self.id), |key| (key.home, key.no))
    }

    /// How many whole packages are made: every part of them.
    pub fn whole(&self) -> u16 {
        if self.copies > SETS {
            let parts = self.parts.iter().filter(|part| part.copies > 0);
            let whole = parts.map(|part| part.made / part.copies.max(1)).min();
            return whole.unwrap_or(0);
        }
        let parts = self.parts.iter();
        let made: Vec<_> = parts.map(|p| (p.for_each(self.copies), p.copies)).collect();
        let is_whole = |k: &usize| made.iter().all(|(sets, copies)| sets[*k] >= *copies);
        match made.is_empty() {
            true => 0,
            false => (0..self.copies.into()).filter(is_whole).count() as u16,
        }
    }

    /// The files that it needs.
    pub(crate) fn files(&self) -> impl Iterator<Item = u32> {
        let parts = self
            .parts
            .iter()
            .flat_map(|part| part.files.iter().copied());
        parts.chain(self.book)
    }

    /// Whether all of it is made.
    pub fn is_made(&self) -> bool {
        self.parts
            .iter()
            .all(|part| part.made >= part.copies.saturating_mul(self.copies))
    }

    /// About how many bytes it takes to keep it, and no less.
    pub(crate) fn kept(&self) -> usize {
        let parts = self.parts.iter().map(|part| {
            let pieces = part.pieces.iter().map(|piece| piece.part.len() + 7);
            let words = part.name.len() + part.wish.words() + pieces.sum::<usize>();
            // Which of the copies each is for takes a byte or two.
            let sets = usize::from(self.copies.min(SETS)) * if part.copies > 127 { 2 } else { 1 };
            58 + words + 5 * part.files.len() + sets
        });
        30 + self.name.len() + parts.sum::<usize>()
    }

    fn is_making(&self) -> bool {
        self.parts.iter().any(|part| part.making > part.away)
    }
}

/// One thing to make: a part, on a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    /// [`Key::home`] of its package, or [`HERE`] if that is this device's own.
    pub home: Member,
    /// The number that this device claimed it under, if it is of the group's queue.
    pub token: u32,
    /// [`Key::no`] of its package, or the package's number here if it is this
    /// device's own.
    pub package: u32,
    /// Which of the package's parts, counted from 0.
    pub part: u32,
    /// Which of the package's copies it is for, counted from 0.
    pub set: u16,
    /// The file to make it from, here.
    pub file: u32,
}

/// Everything there is to make, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    /// The files.
    pub files: Vec<File>,
    /// The packages, the one to make first first.
    pub packages: Vec<Package>,
    /// The number of the next file, package or part.
    pub next_id: u32,
}

impl Queue {
    /// A number not used before.
    pub fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// A file by its number.
    pub fn file(&self, id: u32) -> Option<&File> {
        self.files.iter().find(|file| file.id == id)
    }

    /// A package by its number.
    pub fn package(&mut self, id: u32) -> Option<&mut Package> {
        self.packages.iter_mut().find(|package| package.id == id)
    }

    /// The package a job is for, if it is there still.
    pub fn package_of(&self, job: &Job) -> Option<&Package> {
        let called = (job.home, job.package);
        self.packages.iter().find(|p| p.called() == called)
    }

    /// The part a job makes, if it is there still.
    pub fn part(&mut self, job: &Job) -> Option<&mut Part> {
        let called = (job.home, job.package);
        let package = self.packages.iter_mut().find(|p| p.called() == called)?;
        package.parts.get_mut(job.part as usize)
    }

    /// What could be started now, the most urgent first.
    ///
    /// Packages go in order. Several of the same package are made one after the
    /// other, so that the first is whole as early as can be: the parts it lacks
    /// come before any of the second's. With each part, which one of its package's it
    /// is.
    pub fn open(&self) -> impl Iterator<Item = (&Package, usize, &Part)> {
        self.packages
            .iter()
            .filter(|package| !package.held)
            .flat_map(|package| {
                let mut parts: Vec<(usize, &Part)> = package
                    .parts
                    .iter()
                    .enumerate()
                    .filter(|(_, part)| {
                        let wanted = part.copies.saturating_mul(package.copies);
                        !part.held && part.made.saturating_add(part.making) < wanted
                    })
                    .collect();
                // Which package, of several the same, the next one is for.
                parts.sort_by_cached_key(|(_, part)| part.next_set(package.copies));
                parts.into_iter().map(move |(at, part)| (package, at, part))
            })
    }

    /// Forgets files that no package needs any more, and says which.
    pub fn tidy(&mut self, keep: impl Fn(u32) -> bool) -> Vec<u32> {
        let mut gone = Vec::new();
        let packages = &self.packages;
        self.files.retain(|file| {
            let used = keep(file.id) || packages.iter().any(|p| p.files().any(|id| id == file.id));
            if !used {
                gone.push(file.id);
            }
            used
        });
        gone
    }

    /// Whether a package can be taken away without pulling the file from under
    /// a machine.
    pub fn can_remove(&self, id: u32) -> bool {
        self.packages.iter().any(|p| p.id == id && !p.is_making())
    }
}
