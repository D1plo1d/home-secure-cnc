// SPDX-License-Identifier: AGPL-3.0-or-later

//! Between a workshop and its device: job files that the printers of a group get
//! from each other. The shop says which file it wants and takes it in; `hs_device`
//! brings it, encrypted, from any device of the group that has it, and checks it
//! (`docs/protocols/files.md` there). Devices with a card keep spare copies of what is
//! in the queue ([`Spares`]), so that a job is there with any two printers off.
//!
//! These are what a product's `hs_device::Machine` answers with, one for one.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;

use hs_device::{Fetch, FetchProblem, FileId, FileKey, FileNaming, FileRef};
use hs_shop::{Files, Naming, Random, Shared, Shop};

const _: () = assert!(FileRef::LEN == size_of::<Shared>());

/// A file's name among devices, on its way.
struct Name(FileNaming);

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // There is a key in it.
        f.write_str("Name")
    }
}

impl Naming for Name {
    fn feed(&mut self, bytes: &[u8]) {
        self.0.feed(bytes);
    }
    fn finish(self: Box<Self>) -> Shared {
        self.0.finish().to_bytes()
    }
}

/// For `Machine::random`: from now on, files that are added can be had by the other
/// devices of the group.
pub fn share<F: Files>(shop: &mut Shop<F>, random: Random) {
    shop.set_naming(|key, len| Box::new(Name(FileNaming::new(key, len))), random);
}

/// For `Machine::fetch`.
pub fn fetch<F: Files>(shop: &Shop<F>) -> Option<Fetch> {
    let (shared, home) = shop.wanted()?;
    Some(Fetch {
        file: FileRef::from_bytes(&shared)?,
        from: alloc::vec![home],
    })
}

/// For `Machine::fetched`.
pub fn fetched<F: Files>(shop: &mut Shop<F>, id: &FileId, at: u32, bytes: &[u8]) -> bool {
    shop.arrived(id, at, bytes)
}

/// For `Machine::fetch_over`.
pub fn fetch_over<F: Files>(shop: &mut Shop<F>, id: &FileId, how: Result<(), FetchProblem>) {
    shop.arrival_over(id, how.is_ok());
}

/// For `Machine::give`.
pub fn give<F: Files>(
    shop: &mut Shop<F>,
    id: &FileId,
    at: u32,
    out: &mut [u8],
) -> Option<(FileKey, usize)> {
    shop.give(id, at, out)
}

/// Spare copies of the shop's files on other devices.
#[derive(Default)]
pub struct Spares {
    /// The shop's files as of this revision of it.
    revision: Option<u32>,
    known: Vec<Shared>,
    /// Those that nobody needs any more.
    done: Vec<Shared>,
}

impl Spares {
    fn look<F: Files>(&mut self, shop: &Shop<F>) {
        let now = shop.revision();
        if self.revision == Some(now) {
            return;
        }
        self.revision = Some(now);
        let there: Vec<Shared> = shop.own_files().copied().collect();
        let gone = self.known.iter().filter(|file| !there.contains(file));
        self.done.extend(gone);
        self.known = there;
    }

    /// For `Machine::kept_file`: what is in the queue.
    pub fn kept_file<F: Files>(&mut self, shop: &Shop<F>, index: usize) -> Option<FileRef> {
        self.look(shop);
        FileRef::from_bytes(self.known.get(index)?)
    }

    /// For `Machine::file_to_forget`: what was, and is made or taken out. (What goes
    /// while the device is off is forgotten by the others after a month.)
    pub fn file_to_forget<F: Files>(&mut self, shop: &Shop<F>) -> Option<FileRef> {
        self.look(shop);
        FileRef::from_bytes(&self.done.pop()?)
    }
}
