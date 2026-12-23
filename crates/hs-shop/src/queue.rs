// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Needs, Wish};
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

/// One part of a package.
#[derive(Clone, Debug, PartialEq)]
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
    /// Left alone after something went wrong, until a person says to go on.
    pub held: bool,
}

/// Parts that belong together, such as everything for one lamp.
#[derive(Clone, Debug, PartialEq)]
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
        self.parts
            .iter()
            .map(|part| part.made / part.copies.max(1))
            .min()
            .unwrap_or(0)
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
            let words = part.name.len() + part.wish.kind.len() + part.wish.colour.len();
            36 + words + 4 * part.files.len()
        });
        20 + self.name.len() + parts.sum::<usize>()
    }

    fn is_making(&self) -> bool {
        self.parts.iter().any(|part| part.making > 0)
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
                parts.sort_by_key(|(_, part)| (part.made + part.making) / part.copies.max(1));
                parts.into_iter().map(move |(at, part)| (package, at, part))
            })
    }

    /// Forgets files that no package needs any more, and says which.
    pub fn tidy(&mut self, keep: impl Fn(u32) -> bool) -> Vec<u32> {
        let mut gone = Vec::new();
        let packages = &self.packages;
        self.files.retain(|file| {
            let used = keep(file.id)
                || packages
                    .iter()
                    .any(|p| p.parts.iter().any(|part| part.files.contains(&file.id)));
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
