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
    /// The machines it was sliced for, by their numbers; `None` for any that can
    /// make it.
    pub only: Option<Stations>,
}

/// Some of the machines, by their numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stations(pub u32);

impl Stations {
    /// Whether a machine is among them.
    pub fn has(self, station: usize) -> bool {
        station < 32 && self.0 & (1 << station) != 0
    }

    /// The same machines, once one is gone and those after it have moved up.
    pub(crate) fn without(self, station: usize) -> Self {
        let below = (1u32 << station.min(31)) - 1;
        Self(self.0 & below | (self.0 >> 1) & !below)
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
}

impl Package {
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
            20 + words + 4 * part.files.len()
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
    /// Its package.
    pub package: u32,
    /// Its part.
    pub part: u32,
    /// The file to make it from.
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

    /// The part a job makes.
    pub fn part(&mut self, job: &Job) -> Option<&mut Part> {
        self.package(job.package)?
            .parts
            .iter_mut()
            .find(|part| part.id == job.part)
    }

    /// What could be started now, the most urgent first.
    ///
    /// Packages go in order. Several of the same package are made one after the
    /// other, so that the first is whole as early as can be: the parts it lacks
    /// come before any of the second's.
    pub fn open(&self) -> impl Iterator<Item = (&Package, &Part)> {
        self.packages
            .iter()
            .filter(|package| !package.held)
            .flat_map(|package| {
                let mut parts: Vec<&Part> = package
                    .parts
                    .iter()
                    .filter(|part| {
                        let wanted = part.copies.saturating_mul(package.copies);
                        !part.held && part.made.saturating_add(part.making) < wanted
                    })
                    .collect();
                // Which package, of several the same, the next one is for.
                parts.sort_by_key(|part| (part.made + part.making) / part.copies.max(1));
                parts.into_iter().map(move |part| (package, part))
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
