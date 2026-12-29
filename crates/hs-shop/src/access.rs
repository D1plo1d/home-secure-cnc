// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who may do what with the printers: what there is to be allowed, and what each request
//! needs. Who has which permission, the admins of the fleet say
//! (`home-safe/docs/protocols/access.md`); the device works it out for each request.

use alloc::boxed::Box;
use alloc::vec::Vec;

use hs_access::{Asker, People, Who};
use hs_wire::{ChangePartWhat, CommandWhat, RequestWhat as What};

use crate::Shop;

/// Something that can be allowed: what papers call it, what the app calls it, and whether
/// members usually may. The names never change what they mean.
pub type Permission = (&'static str, &'static str, bool);

const LOOK: &str = "printer.look";
const ADD: &str = "printer.add";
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

    /// Whether they may ask that.
    pub(crate) fn may_ask(&self, what: &What) -> bool {
        self.may(needs(what))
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
        | What::ForgetRoll(_)
        | What::RollLeft(_) => RUN,
        What::SetUp(_)
        | What::TakeAway(_)
        | What::ForgetAway
        | What::Label(_)
        | What::LockScreen(_)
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

    /// Whether somebody who is connected is to hear of what happens.
    pub fn may_hear(&self, asker: &Asker<'_>) -> bool {
        asker.may(LOOK)
    }
}
