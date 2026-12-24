// SPDX-License-Identifier: AGPL-3.0-or-later

//! The slicer that the app gets from here: `docs/slicer.md`.
//!
//! It is large and changes on its own, so it is not in the firmware but among the files.
//! A [`Release`] says what devices call that file, and which version of the interface
//! between the app and a slicer it was made for. The app offers one that is newer
//! (request `13`), signed by whoever makes the firmware or approved by a person; the other
//! printers of a group take the newest that any of them has. The interface has a semantic
//! version (<https://semver.org>), and a slicer that needs one that the app here does not
//! have is not taken: [`runs`].

use crate::keep::{In, Out};
use crate::queue::Shared;
use crate::share::number_of;
use crate::shop::{Files, Shop};
use crate::{Naming, share};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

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
    /// The release that this firmware was made with, to ask others for.
    pub first: &'static [u8],
}

/// One version of a slicer.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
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

/// How a release is written. In the first the interface was one number.
const FORMAT: u8 = 2;

/// Bytes in a signature: ML-DSA-44.
const SIGNATURE: usize = 2420;

impl Release {
    /// Reads one, and how many bytes it is. What follows may be its signature.
    pub fn read(bytes: &[u8]) -> Option<(Self, usize)> {
        let mut r = In(bytes);
        if r.u8()? != FORMAT {
            return None;
        }
        let release = Self {
            interface: (r.u16()?, r.u16()?, r.u16()?),
            serial: r.u32()?,
            sha: r.take(32)?.try_into().ok()?,
            pack: r.take(68)?.try_into().ok()?,
            name: r.text()?,
            version: r.text()?,
        };
        let sound = (1..=40).contains(&release.name.len()) && release.version.len() <= 40;
        sound.then_some((release, bytes.len() - r.0.len()))
    }

    /// As [`Self::read`] reads it, for somebody to sign.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Out(alloc::vec![FORMAT]);
        let (major, minor, patch) = self.interface;
        for number in [major, minor, patch] {
            out.u16(number);
        }
        out.u32(self.serial);
        out.0.extend_from_slice(&self.sha);
        out.0.extend_from_slice(&self.pack);
        out.text(&self.name);
        out.text(&self.version);
        out.0
    }

    /// The interface that it needs, for the app.
    pub(crate) fn needs(&self) -> String {
        dotted(self.interface)
    }

    fn is_after(&self, other: &Self) -> bool {
        self.name == other.name && self.serial > other.serial
    }
}

/// What the app calls the file.
pub(crate) const PACK: &str = "slicer.pack";

/// The slicer on its way here from the app.
#[derive(Debug)]
pub(crate) struct Giving {
    pack: Shared,
    got: u32,
    naming: Box<dyn Naming>,
}

impl<F: Files> Shop<F> {
    /// Gives the app a slicer, so that it takes models as well as G-code.
    pub fn set_slicer(&mut self, slicer: Slicer) {
        self.slicer = Some(slicer);
        let first = Release::read(slicer.first).map(|(release, _)| release);
        self.release = first.filter(|first| self.takes(first));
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

    /// The one that was here before a restart, if this firmware can do with it. One that
    /// newer firmware came with takes its place once it is here.
    pub(crate) fn restore_release(&mut self, kept: Option<Release>) {
        let Some(kept) = kept.filter(|kept| self.takes(kept)) else {
            return;
        };
        self.newer = self.release.take().filter(|first| first.is_after(&kept));
        self.release = Some(kept);
    }

    fn has(&self, pack: &Shared) -> bool {
        self.copies.contains(&number_of(pack))
    }

    /// The slicer that is here.
    pub(crate) fn release_here(&self) -> Option<&Release> {
        self.release.as_ref().filter(|r| self.has(&r.pack))
    }

    /// What devices call it.
    pub(crate) fn pack_here(&self) -> Option<Shared> {
        self.release_here().map(|release| release.pack)
    }

    /// The slicer that should be here and is not: any first, and then a newer one.
    pub(crate) fn release_wanted(&self) -> Option<&Release> {
        let all = [&self.release, &self.newer].into_iter().flatten();
        all.into_iter().find(|release| !self.has(&release.pack))
    }

    /// What devices call that, unless the app is bringing it.
    pub(crate) fn pack_wanted(&self) -> Option<Shared> {
        self.release_wanted()
            .filter(|_| self.giving.is_none())
            .map(|release| release.pack)
    }

    /// How many bytes of the one that is on its way are here, and whether another device
    /// sends it.
    pub(crate) fn pack_stands(&self) -> (u32, bool) {
        let from_others = self
            .release_wanted()
            .map_or(0, |release| self.group.pack_got(&release.pack));
        match &self.giving {
            Some(giving) => (giving.got, false),
            None => (from_others, from_others > 0),
        }
    }

    /// All the files that are slicers here.
    pub(crate) fn packs(&self) -> impl Iterator<Item = &Shared> {
        [&self.release, &self.newer]
            .into_iter()
            .flatten()
            .map(|release| &release.pack)
    }

    /// Another device has this one. Its people trust it, and so do those of this one:
    /// they share everything else as well.
    pub(crate) fn hear_of(&mut self, there: Release) {
        if !self.takes(&there) {
            return;
        }
        let best = self.newer.as_ref().or(self.release.as_ref());
        let after = best.is_none_or(|best| there.is_after(best));
        // Without any it takes one that there is.
        if (after || self.release_here().is_none() && !self.heard) && self.giving.is_none() {
            self.want(there);
            self.heard = true;
        } else if let Some(wanted) = self.pack_wanted().filter(|pack| *pack == there.pack) {
            // No need to wait before asking for it again.
            self.group.ask_again(&wanted);
        }
    }

    fn want(&mut self, release: Release) {
        self.giving = None;
        self.group.ask_again(&release.pack);
        if self.release_here().is_some() {
            self.newer = Some(release);
        } else {
            // A newer one than that is still wanted, after it.
            let old = self.newer.take().or(self.release.take());
            self.newer = old.filter(|old| old.is_after(&release));
            self.release = Some(release);
        }
    }

    /// The app offers a slicer: a release, and its signature. Whether it should go on and
    /// give it, or why not. `approved`: a person wants it whoever has signed it, and
    /// whatever is here.
    pub fn offer_slicer(&mut self, bytes: &[u8], approved: bool) -> Result<bool, &'static str> {
        let slicer = self.slicer.ok_or("gone")?;
        let (release, len) = Release::read(bytes).ok_or("cannot")?;
        if !self.takes(&release) {
            return Err("interface");
        }
        let signature = &bytes[len..];
        let signed = signature.len() == SIGNATURE && (slicer.signed)(&bytes[..len], signature);
        if !signed && !approved {
            return Err("not signed");
        }
        if let Some(here) = self.release_here() {
            if here.pack == release.pack {
                return Ok(false);
            }
            if !approved && !release.is_after(here) {
                return Err("not newer");
            }
        }
        self.want(release);
        Ok(true)
    }

    /// Takes in the next bytes of the slicer that was offered. Why not, if not.
    /// [`Self::set_naming`] comes first.
    pub fn give_pack(&mut self, at: u32, bytes: &[u8]) -> Result<(), &'static str> {
        let Some((naming, _)) = self.naming else {
            return Err("gone");
        };
        if at == 0 {
            let Some(pack) = self.release_wanted().map(|release| release.pack) else {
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
                pack,
                got: 0,
                naming: naming(key, len),
            });
        }
        let Some(giving) = &mut self.giving else {
            return match self.release_wanted() {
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
        if let Some(newer) = self.newer.take_if(|newer| {
            let number = number_of(&newer.pack);
            self.copies.contains(&number)
        }) && let Some(old) = self.release.replace(newer)
        {
            self.forget_copy(number_of(&old.pack));
        }
        self.changed();
        self.news();
    }
}
