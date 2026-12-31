// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who may do what with the printers: what there is to be allowed, and what each request
//! needs. Who has which permission, the admins of the fleet say
//! (`home-safe/docs/protocols/access.md`); the device works it out for each request.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use hs_access::{Asker, People, Who};
use hs_wire::{ChangePartWhat, CommandWhat, RequestWhat as What};

use crate::queue::Package;
use crate::shop::{Station, Work};
use crate::{Files, Shop};

/// Something that can be allowed: what papers call it, what the app calls it, and whether
/// members usually may. The names never change what they mean.
pub type Permission = (&'static str, &'static str, bool);

/// Permissions of every device (`hs_device`).
const SHARE: &str = "device.share";
const CAMERA: &str = "device.camera";
const LOOK: &str = "printer.look";
pub(crate) const ADD: &str = "printer.add";
const QUEUE: &str = "printer.queue";
const RUN: &str = "printer.run";
const TAKE_BACK: &str = "printer.take-back";
const SETTINGS: &str = "printer.settings";

/// All that there is.
pub const PERMISSIONS: [Permission; 6] = [
    (LOOK, "See the queue and the printers", true),
    (ADD, "Add things to make", true),
    (QUEUE, "Change what is in the queue, and its order", true),
    (RUN, "Run the printers, and change filament", true),
    (TAKE_BACK, "Take work back from other printers", false),
    (SETTINGS, "Change how printers are set up", false),
];

/// The most things that a code can be made for, of those in the queue.
const REPEATS: usize = 16;

/// What can happen here, for others to do something about: what papers call it, and the app.
pub const EVENTS: [(&str, &str); 2] = [
    (DONE, "A print or another job is done"),
    (FAILED, "A job went wrong"),
];
pub(crate) const DONE: &str = "printer.done";
pub(crate) const FAILED: &str = "printer.failed";
/// What somebody can be given a code for: make one more of something. It takes [`NEEDS`].
pub const AGAIN: (&str, &str) = ("printer.again", "Make one more");
/// The permission that whoever gives such a code needs.
pub const NEEDS: &str = ADD;

/// Who asks for something.
#[derive(Clone, Copy, Debug)]
pub enum Caller<'a> {
    /// The device's owner, where no admin has said who may do what.
    Owner,
    /// Somebody that the fleet's admins have said something about.
    Asker(&'a Asker<'a>),
    /// Somebody at the machine, on its own screen; or the app of another device's owner,
    /// where no admin has said anything.
    Someone,
    /// Another device did not say for whom it asks, or this one does not know them.
    Nobody,
}

impl Caller<'_> {
    /// Whether they may everything.
    pub(crate) fn is_admin(&self) -> bool {
        match self {
            Self::Owner => true,
            Self::Asker(asker) => asker.is_admin(),
            Self::Someone | Self::Nobody => false,
        }
    }

    fn may(&self, what: &str) -> bool {
        match self {
            Self::Owner | Self::Someone => true,
            Self::Asker(asker) => asker.may(what),
            Self::Nobody => false,
        }
    }

    /// Whether they may ask that. Whoever is to watch one print may look, and be given what
    /// it takes to show them a film.
    pub(crate) fn may_ask(&self, what: &What) -> bool {
        let looks = || match what {
            What::Look => true,
            What::ReadPart(part) => part.name == "film.js",
            _ => false,
        };
        self.may(needs(what)) && (self.thing().is_none() || looks())
    }

    /// The one print that they may watch, if that is all: its key, as the app has it.
    pub(crate) fn thing(&self) -> Option<&[u8]> {
        match self {
            Self::Asker(asker) => asker.thing(),
            _ => None,
        }
    }

    /// Whether they may let somebody else do some of what they may.
    pub(crate) fn shares(&self) -> bool {
        matches!(self, Self::Owner) || self.is_admin() || self.may(SHARE)
    }

    /// Which of all there is they may, for the app; `None`: all of it.
    pub(crate) fn has(&self) -> Option<impl Iterator<Item = &'static str>> {
        let all = PERMISSIONS.iter().map(|(what, ..)| *what);
        if all.clone().all(|what| self.may(what)) {
            return None;
        }
        Some(all.filter(|what| self.may(what)))
    }

    /// For another device to look up who it is.
    pub(crate) fn who(&self) -> Vec<u8> {
        match self {
            Self::Asker(asker) => asker.who().to_bytes(),
            _ => Who::Owner.to_bytes(),
        }
    }
}

/// What it takes to ask something. What is new here has to be named, or it does not compile.
fn needs(what: &What) -> &'static str {
    match what {
        What::Look
        | What::ReadFile(_)
        | What::ReadPart(_)
        | What::Settings(_)
        | What::Barcode(_)
        // The other one sees to who may what there.
        | What::PassOn(_)
        | What::AnswerOf(_)
        | What::GetSlicer(_)
        | What::Rolls
        | What::Lapses
        | What::Recordings
        | What::FetchLapse(_)
        | What::FetchFile(_)
        | What::Line(_)
        | What::Survey(_)
        | What::Surveyed(_) => LOOK,
        What::BeginFile(_)
        | What::FilePiece(_)
        | What::EndFile(_)
        | What::Add(_)
        // Signed ones; any other takes an admin (`Shop::answer_to`).
        | What::OfferSlicer(_)
        | What::GiveSlicer(_) => ADD,
        What::ChangePart(change) => match change.what {
            // Whoever has it may still be printing: both make something twice if that is so.
            Some(ChangePartWhat::TakeBack | ChangePartWhat::NotBeingMade) => TAKE_BACK,
            _ => QUEUE,
        },
        What::ChangePackage(_) | What::ChangeJob(_) => QUEUE,
        // Whoever sees that something goes wrong can stop it.
        What::Command(command) if matches!(command.what, Some(CommandWhat::Stop)) => LOOK,
        What::Command(_)
        | What::Clear(_)
        | What::Filament(_)
        | What::ForgetRecording(_)
        | What::ForgetRoll(_)
        | What::RollLeft(_) => RUN,
        What::SetUp(_)
        | What::TakeAway(_)
        | What::ForgetAway
        | What::Label(_)
        | What::LockScreen(_)
        | What::Tongue(_)
        | What::ForgetLapse(_)
        | What::ForgetLapsesOf(_)
        | What::LookThrough(_)
        // It moves the machine, but to learn what stays: which cameras there are, and how they see.
        | What::Sight(_) => SETTINGS,
    }
}

impl<F> Shop<F> {
    /// The papers that say who may do what, or none: `hs_device::Machine::people`.
    pub fn set_people(&mut self, people: Option<&People>) {
        // Most of the time nobody has said anything.
        let ruled = people.filter(|people| people.is_ruled());
        self.people = ruled.map(|people| Box::new(people.clone()));
    }

    /// Whether somebody who is connected is to hear of what happens. Whoever may watch one
    /// print asks for how that stands.
    pub fn may_hear(&self, asker: &Asker<'_>) -> bool {
        asker.may(LOOK) && asker.thing().is_none()
    }

    /// Whether somebody may see what the camera sees now: one who may watch one print, only
    /// while that is what the first machine makes, which is the one it looks at.
    pub fn may_watch(&self, asker: &Asker<'_>) -> bool {
        let makes = |thing| {
            self.stations
                .first()
                .is_some_and(|s| self.is_making(s, thing))
        };
        asker.may(CAMERA) && asker.thing().is_none_or(makes)
    }

    /// What the camera shows now: what the first machine makes, as the app and passes call it.
    pub fn shown(&self) -> Option<String> {
        let Work::Making(job) = self.stations.first()?.work else {
            return None;
        };
        Some(self.key_of(self.queue.package_of(&job)?))
    }

    /// The package that the app knows by this key.
    pub(crate) fn package_by(&self, key: &[u8]) -> Option<&Package> {
        let mut all = self.queue.packages.iter();
        all.find(|package| self.key_of(package).as_bytes() == key)
    }

    /// What the app knows a package by, the same on every device that has it.
    pub(crate) fn key_of(&self, package: &Package) -> String {
        let (home, no) = package.called();
        let home = crate::group::hex(&self.group.absolute(home));
        alloc::format!("{home}-{no:010}")
    }

    pub(crate) fn is_making(&self, station: &Station, key: &[u8]) -> bool {
        let Work::Making(job) = station.work else {
            return false;
        };
        let package = self.queue.package_of(&job);
        package.is_some_and(|package| self.key_of(package).as_bytes() == key)
    }

    /// What has happened that other devices can be told to do something about
    /// (`hs_device::Machine::happened`): one of [`EVENTS`].
    pub fn happened(&mut self) -> Option<&'static str> {
        (!self.happened.is_empty()).then(|| self.happened.remove(0))
    }

    /// What can be made once more, by name and by what [`Shop::again`] is told.
    pub fn can_repeat(&self) -> Vec<(String, Vec<u8>)> {
        let all = self.queue.packages.iter().filter(|p| p.origin.is_none());
        let all = all.map(|p| (p.name.clone(), self.key_of(p).into_bytes()));
        all.take(REPEATS).collect()
    }
}

impl<F: Files> Shop<F> {
    /// Has one more made of something ([`Shop::can_repeat`]). `false`: it is not in the queue
    /// any more, or there is no room.
    pub fn again(&mut self, key: &[u8]) -> bool {
        let Some(package) = self.package_by(key).filter(|p| p.origin.is_none()) else {
            return false;
        };
        let more = What::ChangePackage(hs_wire::ChangePackage {
            package: package.id,
            what: Some(hs_wire::ChangePackageWhat::Copies(
                u32::from(package.copies) + 1,
            )),
        });
        self.press(more, &mut []).is_ok()
    }
}
