// SPDX-License-Identifier: AGPL-3.0-or-later

//! The slicers and lists that the app gets from here: `docs/slicer.md`.
//!
//! They are large and change on their own, so they are not in the firmware but among the files.
//! A [`Release`] says what devices call that file, and which version of the interface
//! between the app and a slicer it was made for. The app offers one that is newer
//! (request `13`), signed by whoever makes the firmware or approved by a person; the other
//! printers of a group take the newest that any of them has. The interface has a semantic
//! version (<https://semver.org>), and a slicer that needs one that the app here does not
//! have is not taken: [`runs`].
//!
//! They are kept on a card, where they may also have been put on a computer
//! ([`Shop::look_beside`]). A device without a card only remembers which there are, and whose
//! word it took for them: each browser gets and keeps them itself then.

use crate::queue::Shared;
use crate::share::number_of;
use crate::shop::{Files, Keeps, Shop};
use crate::{Naming, share, wire};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message};

/// A semantic version of the interface: major, minor and patch.
pub type Interface = (u16, u16, u16);

/// Whether an app that has one version of the interface can do with a slicer that needs
/// another: the same major version, and nothing newer than the app has.
pub fn runs(has: Interface, needs: Interface) -> bool {
    has.0 == needs.0 && has >= needs
}

fn dotted((major, minor, patch): Interface) -> String {
    alloc::format!("{major}.{minor}.{patch}")
}

/// What a device knows of slicers before it has one.
#[derive(Clone, Copy, Debug)]
pub struct Slicer {
    /// Gives one of the app's smaller files by its name: `hs_slicer::part`.
    pub part: fn(&str) -> Option<&'static [u8]>,
    /// The interfaces that the app here has: of each major version that it still speaks, the
    /// newest that it knows. It does with every slicer that [`runs`] with one of them.
    pub interfaces: &'static [Interface],
    /// Whether a signature (the second) of a release (the first) is by whoever makes this
    /// firmware.
    pub signed: fn(&[u8], &[u8]) -> bool,
    /// The releases that this firmware was made with, to ask others for: each a `Release` of
    /// `proto/shop.proto`.
    pub first: &'static [&'static [u8]],
}

/// What a slicer is for. A device has one of each at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It makes models into prints.
    Prints,
    /// It makes models and drawings into the G-code of a mill.
    Mills,
    /// It reads files that others do not, such as STEP, as models.
    Reads,
    /// It makes drawings into the G-code of a laser cutter.
    Cuts,
    /// It does nothing: it is the printers and filaments that the app knows.
    Lists,
    /// It makes the files of a circuit board into the G-code of a mill, and lists of parts into
    /// that of a machine with a needle.
    Boards,
}

impl Role {
    /// All of them.
    pub const ALL: [Self; 6] = [
        Self::Prints,
        Self::Mills,
        Self::Reads,
        Self::Cuts,
        Self::Lists,
        Self::Boards,
    ];

    /// What the app calls the file.
    pub(crate) fn pack(self) -> &'static str {
        match self {
            Self::Prints => "slicer.pack",
            Self::Mills => "mill.pack",
            Self::Reads => "reader.pack",
            Self::Cuts => "laser.pack",
            Self::Lists => "lists.pack",
            Self::Boards => "board.pack",
        }
    }

    /// What such a release is called on a card that was filled on a computer, in the
    /// directory [`BESIDE`].
    pub fn file(self) -> &'static str {
        match self {
            Self::Prints => "PRINTS.SLI",
            Self::Mills => "MILLS.SLI",
            Self::Reads => "READS.SLI",
            Self::Cuts => "CUTS.SLI",
            Self::Lists => "LISTS.SLI",
            Self::Boards => "BOARDS.SLI",
        }
    }

    fn from_wire(role: w::Role) -> Option<Self> {
        match role {
            w::Role::ROLE_PRINTS => Some(Self::Prints),
            w::Role::ROLE_MILLS => Some(Self::Mills),
            w::Role::ROLE_READS => Some(Self::Reads),
            w::Role::ROLE_CUTS => Some(Self::Cuts),
            w::Role::ROLE_LISTS => Some(Self::Lists),
            w::Role::ROLE_BOARDS => Some(Self::Boards),
            _ => None,
        }
    }

    fn to_wire(self) -> w::Role {
        match self {
            Self::Prints => w::Role::ROLE_PRINTS,
            Self::Mills => w::Role::ROLE_MILLS,
            Self::Reads => w::Role::ROLE_READS,
            Self::Cuts => w::Role::ROLE_CUTS,
            Self::Lists => w::Role::ROLE_LISTS,
            Self::Boards => w::Role::ROLE_BOARDS,
        }
    }
}

/// Where on a card a computer puts releases for a printer: a directory of its root.
pub const BESIDE: &str = "PRINTSPL";

/// The one slicer of a [`Role`] that is here, or should be.
#[derive(Debug, Default)]
pub(crate) struct Held {
    pub release: Option<Release>,
    /// A newer one, until that is here too.
    pub newer: Option<Release>,
    /// Whether another device has said that it has the one that is wanted.
    pub heard: bool,
    /// Without a card: one that another device has, and whether somebody has asked for it.
    pub near: Option<Release>,
    pub asked: bool,
}

/// How far this has got with what a computer has put on the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Beside {
    /// Not looked yet.
    #[default]
    New,
    /// This one of [`Role::ALL`] is next.
    Next(usize),
    /// Its pack is being copied: where that begins in the file, how long it is, and how much
    /// is done.
    Copies(usize, u32, u32, u32),
    Done,
}

/// One version of a slicer.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// What it is for.
    pub role: Role,
    /// The oldest version of the interface that it can do with.
    pub interface: Interface,
    /// Newer ones of the same name have a higher number.
    pub serial: u32,
    /// SHA-256 of the file, by which a browser keeps it.
    pub sha: [u8; 32],
    /// What devices call the file.
    pub pack: Shared,
    /// What the slicer is called.
    pub name: String,
    /// What people call the version.
    pub version: String,
}

/// Bytes in a signature: ML-DSA-44.
const SIGNATURE: usize = 2420;

/// Bytes that are copied from the card at a time: some milliseconds.
const PIECE: usize = 4080;

impl Release {
    /// Reads one.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        Self::from_wire(&w::Release::decode(bytes)?)
    }

    pub(crate) fn from_wire(from: &w::Release) -> Option<Self> {
        let number = |number: u32| u16::try_from(number).ok();
        let sound = (1..=40).contains(&from.name.len()) && from.version.len() <= 40;
        sound.then_some(())?;
        Some(Self {
            role: Role::from_wire(from.role)?,
            interface: (
                number(from.major)?,
                number(from.minor)?,
                number(from.patch)?,
            ),
            serial: from.serial,
            sha: from.sha[..].try_into().ok()?,
            pack: wire::shared(&from.pack)?,
            name: from.name.clone(),
            version: from.version.clone(),
        })
    }

    pub(crate) fn to_wire(&self) -> w::Release {
        let (major, minor, patch) = self.interface;
        w::Release {
            major: major.into(),
            minor: minor.into(),
            patch: patch.into(),
            serial: self.serial,
            sha: self.sha.into(),
            pack: self.pack.into(),
            name: self.name.clone(),
            version: self.version.clone(),
            role: self.role.to_wire(),
        }
    }

    /// As [`Self::read`] reads it, for somebody to sign.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.to_wire().to_bytes()
    }

    /// The interface that it needs, for the app.
    pub(crate) fn needs(&self) -> String {
        dotted(self.interface)
    }

    fn is_after(&self, other: &Self) -> bool {
        self.name == other.name && self.serial > other.serial
    }
}

/// The slicer on its way here from the app.
#[derive(Debug)]
pub(crate) struct Giving {
    role: Role,
    pack: Shared,
    got: u32,
    naming: Box<dyn Naming>,
}

impl<F: Files> Shop<F> {
    /// Gives the app a slicer, so that it takes models as well as G-code.
    pub fn set_slicer(&mut self, slicer: Slicer) {
        self.slicer = Some(slicer);
        for first in slicer.first.iter().filter_map(|first| Release::read(first)) {
            if self.takes(&first) {
                let role = first.role as usize;
                self.held[role].release = Some(first);
            }
        }
    }

    /// Whether slicers are kept here. Memory is for what there is to make.
    pub(crate) fn keeps_packs(&self) -> bool {
        self.files.keeps() == Keeps::Lasting
    }

    /// Whether one of this [`Role`] is to be here.
    fn gets(&self, role: Role) -> bool {
        self.keeps_packs() || self.held[role as usize].asked
    }

    /// Whether the app here can do with a slicer.
    pub(crate) fn takes(&self, release: &Release) -> bool {
        let mut has = self.slicer.iter().flat_map(|slicer| slicer.interfaces);
        has.any(|has| runs(*has, release.interface))
    }

    /// The interfaces that the app here has, for the app.
    pub(crate) fn interfaces(&self) -> impl Iterator<Item = String> {
        let has = self.slicer.iter().flat_map(|slicer| slicer.interfaces);
        has.map(|version| dotted(*version))
    }

    /// One that was here before a restart, if this firmware can do with it. One that
    /// newer firmware came with takes its place once it is here.
    pub(crate) fn restore_release(&mut self, kept: Release) {
        if !self.takes(&kept) {
            return;
        }
        let keeps = self.keeps_packs();
        let held = &mut self.held[kept.role as usize];
        let newer = held.release.take().filter(|first| first.is_after(&kept));
        (held.release, held.newer) = match newer {
            // None of them is here, so there is nothing to use until that is.
            Some(newer) if !keeps => (Some(newer), None),
            newer => (Some(kept), newer),
        };
    }

    /// Those to remember over a restart: what is here, and without a card which there are.
    pub(crate) fn releases_kept(&self) -> impl Iterator<Item = &Release> {
        let keeps = self.keeps_packs();
        Role::ALL.into_iter().filter_map(move |role| {
            let known = || self.held[role as usize].release.as_ref();
            self.release_here(role)
                .or_else(|| known().filter(|_| !keeps))
        })
    }

    fn has(&self, pack: &Shared) -> bool {
        self.copies.contains(&number_of(pack))
    }

    /// The slicer that is here.
    pub(crate) fn release_here(&self, role: Role) -> Option<&Release> {
        let release = self.held[role as usize].release.as_ref();
        release.filter(|r| self.has(&r.pack))
    }

    /// All of those.
    pub(crate) fn releases_here(&self) -> impl Iterator<Item = &Release> {
        Role::ALL
            .into_iter()
            .filter_map(|role| self.release_here(role))
    }

    /// The slicer that should be here and is not: any first, and then a newer one.
    pub(crate) fn release_wanted(&self, role: Role) -> Option<&Release> {
        if !self.gets(role) {
            return None;
        }
        let Held { release, newer, .. } = &self.held[role as usize];
        let all = [release, newer].into_iter().flatten();
        all.into_iter().find(|release| !self.has(&release.pack))
    }

    /// The one that is not here, and that a device without a card knows of.
    pub(crate) fn release_known(&self, role: Role) -> Option<&Release> {
        self.held[role as usize].release.as_ref()
    }

    /// Whether another device has one, for a device without a card.
    pub(crate) fn is_near(&self, role: Role) -> bool {
        self.held[role as usize].near.is_some()
    }

    /// Has it brought from another device, although there is only memory for it. False if
    /// none has it.
    pub(crate) fn ask_for(&mut self, role: Role) -> bool {
        let held = &mut self.held[role as usize];
        let Some(near) = held.near.clone() else {
            return false;
        };
        held.asked = true;
        self.want(near);
        true
    }

    /// What devices call those, but for one that the app is bringing.
    pub(crate) fn packs_wanted(&self) -> impl Iterator<Item = Shared> {
        let brings = self.giving.as_ref().map(|giving| giving.role);
        let roles = Role::ALL.into_iter().filter(move |r| Some(*r) != brings);
        roles.filter_map(|role| Some(self.release_wanted(role)?.pack))
    }

    /// How many bytes of the one that is on its way are here, and whether another device
    /// sends it.
    pub(crate) fn pack_stands(&self, role: Role) -> (u32, bool) {
        let from_others = self
            .release_wanted(role)
            .map_or(0, |release| self.group.pack_got(&release.pack));
        match self.giving.as_ref().filter(|giving| giving.role == role) {
            Some(giving) => (giving.got, self.is_copying()),
            None => (from_others, from_others > 0),
        }
    }

    /// All the files that are slicers here.
    pub(crate) fn packs(&self) -> impl Iterator<Item = &Shared> {
        let all = self
            .held
            .iter()
            .flat_map(|held| [&held.release, &held.newer]);
        all.flatten().map(|release| &release.pack)
    }

    /// Another device has this one. Its people trust it, and so do those of this one:
    /// they share everything else as well.
    pub(crate) fn hear_of(&mut self, there: Release) {
        if !self.takes(&there) {
            return;
        }
        if !self.keeps_packs() {
            let near = &mut self.held[there.role as usize].near;
            if near.as_ref().is_none_or(|near| there.is_after(near)) {
                *near = Some(there.clone());
            }
            if !self.gets(there.role) {
                return;
            }
        }
        let held = &self.held[there.role as usize];
        let best = held.newer.as_ref().or(held.release.as_ref());
        let after = best.is_none_or(|best| there.is_after(best));
        // Without any it takes one that there is.
        let takes_any = self.release_here(there.role).is_none() && !held.heard;
        if (after || takes_any) && self.giving.is_none() {
            let role = there.role;
            self.want(there);
            self.held[role as usize].heard = true;
        } else if self.packs_wanted().any(|pack| pack == there.pack) {
            // No need to wait before asking for it again.
            self.group.ask_again(&there.pack);
        }
    }

    fn want(&mut self, release: Release) {
        self.giving = None;
        self.group.ask_again(&release.pack);
        let is_here = self.release_here(release.role).is_some();
        let held = &mut self.held[release.role as usize];
        if is_here {
            held.newer = Some(release);
        } else {
            // A newer one than that is still wanted, after it.
            let old = held.newer.take().or(held.release.take());
            held.newer = old.filter(|old| old.is_after(&release));
            held.release = Some(release);
        }
    }

    /// The app offers a slicer: a release, and its signature. Whether it should go on and
    /// give it, or why not. `approved`: a person wants it whoever has signed it, and
    /// whatever is here.
    pub fn offer_slicer(
        &mut self,
        bytes: &[u8],
        signature: &[u8],
        approved: bool,
    ) -> Result<bool, &'static str> {
        let slicer = self.slicer.ok_or("gone")?;
        let release = Release::read(bytes).ok_or("cannot")?;
        if !self.takes(&release) {
            return Err("interface");
        }
        let signed = signature.len() == SIGNATURE && (slicer.signed)(bytes, signature);
        if !signed && !approved {
            return Err("not signed");
        }
        if let Some(here) = self.release_here(release.role) {
            if here.pack == release.pack {
                return Ok(false);
            }
            if !approved && !release.is_after(here) {
                return Err("not newer");
            }
        }
        if !self.keeps_packs() {
            // The browser keeps it, and others who come here know which one to look for.
            let held = &mut self.held[release.role as usize];
            let pack = release.pack;
            let old = held.release.replace(release);
            if let Some(old) = old.filter(|old| old.pack != pack) {
                held.asked = false;
                self.forget_copy(number_of(&old.pack));
            }
            self.changed();
            self.news();
            return Ok(false);
        }
        self.offered = release.role;
        self.want(release);
        Ok(true)
    }

    /// Whether something that a computer has put on the card is on its way in.
    pub(crate) fn is_copying(&self) -> bool {
        matches!(self.beside, Beside::Copies(..))
    }

    /// Takes in what a computer has put on the card, a piece at a time: releases as they are
    /// published, in the directory [`BESIDE`], each by the name of its [`Role::file`]. They
    /// stay there. One that is not signed or not newer is passed over. Call it often.
    pub(crate) fn look_beside(&mut self) {
        if self.slicer.is_none() || self.naming.is_none() {
            return;
        }
        match self.beside {
            Beside::New => {
                self.beside = match self.keeps_packs() {
                    true => Beside::Next(0),
                    false => Beside::Done,
                }
            }
            // Not while the app brings one.
            Beside::Next(_) if self.giving.is_some() => {}
            Beside::Next(i) => {
                self.beside = match Role::ALL.get(i) {
                    None => Beside::Done,
                    Some(role) => {
                        let copies = self.open_beside(*role);
                        copies.unwrap_or(Beside::Next(i + 1))
                    }
                }
            }
            Beside::Copies(i, start, len, at) => {
                let next = Beside::Next(i + 1);
                let mut piece = alloc::vec![0; PIECE.min((len - at) as usize)];
                let name = Role::ALL[i].file();
                let count = self.files.read_beside(BESIDE, name, start + at, &mut piece);
                let given = count == piece.len() && self.give_pack(at, &piece).is_ok();
                self.beside = match at + count as u32 {
                    _ if !given => {
                        self.giving = None;
                        next
                    }
                    end if end == len => next,
                    end => Beside::Copies(i, start, len, end),
                };
            }
            Beside::Done => {}
        }
    }

    /// Whether what a computer has put there for a [`Role`] is wanted, and then where in it
    /// the pack is.
    fn open_beside(&mut self, role: Role) -> Option<Beside> {
        let mut head = alloc::vec![0; 2 + 1024 + SIGNATURE];
        let count = self.files.read_beside(BESIDE, role.file(), 0, &mut head);
        let (len, rest) = head[..count].split_first_chunk::<2>()?;
        let len = usize::from(u16::from_be_bytes(*len));
        let (bytes, signature) = rest
            .get(..len)?
            .split_at_checked(len.checked_sub(SIGNATURE)?)?;
        let release = Release::read(bytes).filter(|release| release.role == role)?;
        // The signature takes a while to check, and is seldom news.
        let known = |r: &&Release| r.pack == release.pack || r.is_after(&release);
        if self.release_here(role).as_ref().is_some_and(known) {
            return None;
        }
        let wanted = self.offer_slicer(bytes, signature, false) == Ok(true);
        let pack = share::length(&release.pack);
        let copies = Beside::Copies(role as usize, 2 + len as u32, pack, 0);
        (wanted && pack > 0).then_some(copies)
    }

    /// Takes in the next bytes of the slicer that was offered. Why not, if not.
    /// [`Self::set_naming`] comes first.
    pub fn give_pack(&mut self, at: u32, bytes: &[u8]) -> Result<(), &'static str> {
        let Some((naming, _)) = self.naming else {
            return Err("gone");
        };
        let role = self.offered;
        if at == 0 {
            let Some(pack) = self.release_wanted(role).map(|release| release.pack) else {
                // It has come from another device meanwhile.
                return Ok(());
            };
            self.group.leave_pack(&pack);
            self.giving = None;
            let len = share::length(&pack);
            if !self.create(number_of(&pack), len) {
                return Err("no room");
            }
            let key = pack[32..64].try_into().expect("32 bytes");
            self.giving = Some(Giving {
                role,
                pack,
                got: 0,
                naming: naming(key, len),
            });
        }
        let Some(giving) = &mut self.giving else {
            return match self.release_wanted(role) {
                None => Ok(()),
                Some(_) => Err("order"),
            };
        };
        let pack = giving.pack;
        let (number, len) = (number_of(&pack), share::length(&pack));
        let end = at.checked_add(bytes.len() as u32).filter(|end| *end <= len);
        let (true, Some(end)) = (at == giving.got, end) else {
            return Err("order");
        };
        giving.naming.feed(bytes);
        giving.got = end;
        if !self.write(number, at, bytes) {
            self.giving = None;
            self.files.remove(number);
            return Err("no room");
        }
        if end == len
            && let Some(giving) = self.giving.take()
        {
            if giving.naming.finish() != pack {
                self.files.remove(number);
                return Err("not it");
            }
            self.copies.push(number);
            self.pack_came();
        }
        Ok(())
    }

    /// A slicer is here, all of it. The one before it goes.
    pub(crate) fn pack_came(&mut self) {
        for role in Role::ALL {
            let copies = &self.copies;
            let held = &mut self.held[role as usize];
            let is_here = |newer: &mut Release| copies.contains(&number_of(&newer.pack));
            if let Some(newer) = held.newer.take_if(is_here)
                && let Some(old) = held.release.replace(newer)
            {
                self.forget_copy(number_of(&old.pack));
            }
        }
        self.changed();
        self.news();
    }
}
