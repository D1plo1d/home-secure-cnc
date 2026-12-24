// SPDX-License-Identifier: AGPL-3.0-or-later

//! The slicer that the app gets from here.
//!
//! It is large, so it is not in the firmware but among the files: one file that has the
//! same name on every device that is built with it. So a device that has none gets it
//! from any other of the owner's, like something to print, and devices with a card keep
//! pieces of it for the others. The first one is given it by the app (request `13`),
//! wherever that has it from: nobody has to be trusted, as only the right one has that
//! name.

use crate::queue::Shared;
use crate::share::number_of;
use crate::shop::{Files, Shop};
use crate::{Naming, share};
use alloc::boxed::Box;

/// What a device knows of its slicer.
#[derive(Clone, Copy, Debug)]
pub struct Slicer {
    /// Gives one of the app's smaller files by its name: `hs_slicer::part`.
    pub part: fn(&str) -> Option<&'static [u8]>,
    /// What devices call the large one: `hs_slicer::PACK`.
    pub pack: Shared,
}

/// What the app calls it.
pub(crate) const PACK: &str = "slicer.pack";

/// The slicer on its way here from the app.
#[derive(Debug)]
pub(crate) struct Giving {
    got: u32,
    naming: Box<dyn Naming>,
}

impl<F: Files> Shop<F> {
    /// Gives the app a slicer, so that it takes models as well as G-code.
    pub fn set_slicer(&mut self, slicer: Slicer) {
        self.slicer = Some(slicer);
    }

    /// What devices call the slicer, if it is here.
    pub(crate) fn pack_here(&self) -> Option<Shared> {
        let pack = self.slicer?.pack;
        self.copies.contains(&number_of(&pack)).then_some(pack)
    }

    /// The slicer, if it should be here and is not.
    pub(crate) fn pack_wanted(&self) -> Option<Shared> {
        let pack = self.slicer?.pack;
        (self.pack_here().is_none() && self.giving.is_none()).then_some(pack)
    }

    /// How many bytes of the slicer are here, and how many there are.
    pub(crate) fn pack_stands(&self) -> Option<(u32, u32)> {
        let pack = self.slicer?.pack;
        let len = share::length(&pack);
        let got = match (self.pack_here(), &self.giving) {
            (Some(_), _) => len,
            (None, Some(giving)) => giving.got,
            (None, None) => self.group.pack_got(&pack),
        };
        Some((got, len))
    }

    /// Whether another device is sending it.
    pub(crate) fn pack_comes(&self) -> bool {
        let pack = self.slicer.map(|slicer| slicer.pack);
        pack.is_some_and(|pack| self.group.pack_got(&pack) > 0)
    }

    /// Takes in the next bytes of the slicer. Why not, if not. Nothing if it is here
    /// already. [`Self::set_naming`] comes first.
    pub fn give_pack(&mut self, at: u32, bytes: &[u8]) -> Result<(), &'static str> {
        let (Some(slicer), Some((naming, _))) = (self.slicer, self.naming) else {
            return Err("gone");
        };
        if self.pack_here().is_some() {
            return Ok(());
        }
        let (number, len) = (number_of(&slicer.pack), share::length(&slicer.pack));
        if at == 0 {
            self.group.leave_pack(&slicer.pack);
            self.giving = None;
            if !self.create(number, len) {
                return Err("no room");
            }
            let key = slicer.pack[32..64].try_into().expect("32 bytes");
            self.giving = Some(Giving {
                got: 0,
                naming: naming(key, len),
            });
        }
        let Some(giving) = &mut self.giving else {
            return Err("order");
        };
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
            if giving.naming.finish() != slicer.pack {
                self.files.remove(number);
                return Err("not it");
            }
            self.copies.push(number);
            self.news();
        }
        Ok(())
    }
}
