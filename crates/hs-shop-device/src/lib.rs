// SPDX-License-Identifier: AGPL-3.0-or-later

//! Between a workshop and its device: job files that the printers of a group get
//! from each other. The shop says which file it wants and takes it in; `hs_device`
//! brings it, encrypted, from any device of the group that has it, and checks it
//! (`docs/protocols/files.md` there). Devices with a card keep spare copies of what is
//! in the queue ([`Spares`]), so that a job is there with any two printers off. And who
//! makes what, which the group agrees on in records (`docs/protocols/records.md`).
//!
//! These are what a product's `hs_device::Machine` answers with, one for one.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hs_device::film::{Kind, Reel};
use hs_device::{
    Fetch, FetchProblem, FileId, FileKey, FileNaming, FileRef, Offer, Outcome, Proposal, Showing,
    Standing, Version,
};
use hs_look::Looker;
use hs_mldsa::VerifyingKey;
use hs_screen::{Panel, Setup};
use hs_see::{Seeker, Sought};
use hs_shop::{By, Camera, Change, Decision, Files, Member, Naming, Random, Sees, Shared, Shop};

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

/// For `Machine::events`.
pub fn events() -> Vec<Offer> {
    let of = |(what, title)| Offer {
        what,
        title,
        needs: "",
        choices: Vec::new(),
    };
    hs_shop::EVENTS.into_iter().map(of).collect()
}

/// For `Machine::actions`.
pub fn actions<F: Files>(shop: &Shop<F>) -> Vec<Offer> {
    let choices = shop.can_repeat();
    let (what, title) = hs_shop::AGAIN;
    let again = Offer {
        what,
        title,
        needs: hs_shop::NEEDS,
        choices,
    };
    // Without anything to make again it would be one that does nothing.
    let all = Some(again).filter(|again| !again.choices.is_empty());
    all.into_iter().collect()
}

/// For `Machine::act`.
pub fn act<F: Files>(shop: &mut Shop<F>, what: &str, with: &[u8]) -> bool {
    what == hs_shop::AGAIN.0 && shop.again(with)
}

/// For `Machine::random`: from now on, files that are added can be had by the other
/// devices of the group.
pub fn share<F: Files>(shop: &mut Shop<F>, random: Random) {
    shop.set_naming(|key, len| Box::new(Name(FileNaming::new(key, len))), random);
}

/// What devices call the slicer. Everybody may have it, and all are to call it the same,
/// so its key is made of what is in it.
pub fn name_of_pack(bytes: &[u8]) -> Shared {
    let key = hs_crypto::kdf::sha256(&[b"home-secure-cnc/slicer/v1", bytes]);
    let mut naming = FileNaming::new(key, bytes.len() as u32);
    naming.feed(bytes);
    naming.finish().to_bytes()
}

/// The key that signs releases, of the firmware and of slicers: the project's, from
/// `HS_RELEASE_KEY`, or else the development key, which is no secret.
static RELEASE_KEY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/release-key.bin"));

/// What a slicer's release is signed for.
pub const SLICER: &[u8] = b"home-secure-cnc/slicer/v1";

/// Whether whoever makes this firmware has signed a slicer's release: for
/// `hs_shop::Slicer`.
pub fn signed(release: &[u8], signature: &[u8]) -> bool {
    VerifyingKey::from_bytes(RELEASE_KEY).is_some_and(|key| key.verify(release, SLICER, signature))
}

/// For `Machine::setup`, of a machine with a screen: the code for a phone, and in words what
/// the status light says.
pub fn set_up(panel: &mut Panel, setup: &hs_device::Setup<'_>) {
    let stands = match setup.showing {
        Showing::Waiting | Showing::Address | Showing::Online => Setup::Waiting,
        Showing::Hearing => Setup::Hearing,
        Showing::Joining => Setup::Joining,
        Showing::WrongPassword => Setup::WrongPassword,
        Showing::NetworkNotFound => Setup::NoNetwork,
        Showing::Garbled => Setup::TooQuiet,
        Showing::NotForThisDevice => Setup::NotMine,
    };
    panel.set_up(setup.link, setup.way_back, stands);
}

/// For `Machine::cell`.
pub fn cell<F: Files>(shop: &mut Shop<F>, cell: &hs_device::Cell, random: u64) {
    shop.set_group(cell.me, &cell.others, random);
    shop.set_number(cell.number);
}

/// For `Machine::permissions`: what there is to be allowed on a printer.
pub fn permissions() -> &'static [hs_device::Permission] {
    const fn of(one: hs_shop::Permission) -> hs_device::Permission {
        let (what, title, usual) = one;
        hs_device::Permission { what, title, usual }
    }
    const ALL: [hs_device::Permission; hs_shop::PERMISSIONS.len()] = {
        let mut all = [of(hs_shop::PERMISSIONS[0]); hs_shop::PERMISSIONS.len()];
        let mut i = 0;
        while i < all.len() {
            all[i] = of(hs_shop::PERMISSIONS[i]);
            i += 1;
        }
        all
    };
    &ALL
}

/// For `Machine::say_far`.
pub fn say_far<F: Files>(shop: &mut Shop<F>) -> Option<(hs_device::Far, Vec<u8>)> {
    let (to, message) = shop.say_far()?;
    let to = match to {
        hs_shop::Far::Anyone => hs_device::Far::Anyone,
        hs_shop::Far::Near => hs_device::Far::Near,
        hs_shop::Far::Group(group) => hs_device::Far::Cell(group),
        hs_shop::Far::Device(member) => hs_device::Far::Device(member),
    };
    Some((to, message))
}

/// For `Machine::fetch`.
pub fn fetch<F: Files>(shop: &Shop<F>) -> Option<Fetch> {
    let (shared, home) = shop.wanted()?;
    Some(Fetch {
        file: FileRef::from_bytes(&shared)?,
        // The slicer is nobody's in particular.
        from: Vec::from_iter((home != hs_shop::HERE).then_some(home)),
        cell: shop.wanted_from(),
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

/// For `Machine::standing`.
pub fn standing<F: Files>(shop: &mut Shop<F>, standing: Option<&Standing>) {
    shop.set_standing(standing.map(|standing| standing.decides));
}

/// For `Machine::record`.
pub fn record<F: Files>(shop: &mut Shop<F>, key: &[u8], now: Option<(&[u8], Version)>) {
    shop.record(key, now.map(|(value, v)| (value, (v.term, v.count))));
}

/// For `Machine::propose`.
pub fn propose<F: Files>(shop: &mut Shop<F>) -> Option<Proposal> {
    let change = shop.propose()?;
    Some(Proposal {
        key: change.key,
        was: change.was.map(|(term, count)| Version { term, count }),
        value: change.value,
    })
}

/// For `Machine::decided`.
pub fn decided<F: Files>(shop: &mut Shop<F>, proposal: &Proposal, outcome: Outcome) {
    let change = Change {
        key: proposal.key.clone(),
        was: proposal.was.map(|v| (v.term, v.count)),
        value: None,
    };
    let how = match outcome {
        Outcome::Done => Decision::Done,
        Outcome::Changed => Decision::Changed,
        Outcome::Full => Decision::Full,
    };
    shop.decided(&change, how);
}

/// For `Machine::merge`.
pub use hs_shop::merge;

/// What a camera has to do with the shop: the pictures of a time lapse.
#[derive(Default)]
pub struct Eye {
    /// The newest picture when one was asked for. One that is newer is wanted.
    asked: Option<u32>,
}

impl Eye {
    /// Gives the shop the picture that it wants, if any, once there is one. Call it often.
    /// `made`: what the camera has made lately.
    pub fn tend<F: Files>(&mut self, shop: &mut Shop<F>, made: &mut Reel) {
        if !shop.wants_picture() {
            self.asked = None;
            return;
        }
        let newest = made.newest().map_or(0, |frame| frame.number);
        let asked = *self.asked.get_or_insert_with(|| {
            made.want_key();
            newest
        });
        if let Some(frame) = made.whole_after(asked) {
            shop.picture(frame.kind as u8, &frame.bytes);
            self.asked = None;
        }
    }
}

/// The cameras that are other devices of the group's (`docs/protocols/look.md` in Home Secure): the
/// one that the shop looks through, and those that machines find their way by. For `Machine::say`
/// and `hear`, and to be tended often.
#[derive(Default)]
pub struct Cameras {
    /// Each with since when.
    all: Vec<(Member, Looker, u64)>,
    /// Whose turn it is to say something.
    turn: usize,
    /// What one of them is looking for, by the shop's number.
    seeks: Option<u32>,
}

/// How long the two may take to find each other before it says that the camera is not there,
/// in milliseconds.
const FINDS: u64 = 30_000;

impl Cameras {
    /// Sees to how those cameras stand, and to what the shop wants of them. `now` in milliseconds.
    /// Whether the shop looks through one, and so has no use for another.
    pub fn tend<F: Files>(&mut self, shop: &mut Shop<F>, now: u64, random: Random) -> bool {
        let wanted = shop.looks_at();
        self.all.retain(|(camera, ..)| wanted.contains(camera));
        for camera in wanted {
            if !self.all.iter().any(|(at, ..)| *at == camera) {
                let mut bytes = [0; 4];
                random(&mut bytes);
                let looker = Looker::new(u32::from_be_bytes(bytes));
                self.all.push((camera, looker, now));
            }
        }
        for (camera, looker, since) in &mut self.all {
            let sees = match looker.stands(now) {
                None if now.saturating_sub(*since) < FINDS => Sees::Begins,
                None => Sees::Away,
                Some(stands) => match stands.eye {
                    hs_look::Eye::OFF => Sees::Off,
                    hs_look::Eye::BEGINS => Sees::Begins,
                    hs_look::Eye::WORKS => Sees::Well(Camera {
                        width: stands.width.try_into().unwrap_or(u16::MAX),
                        height: stands.height.try_into().unwrap_or(u16::MAX),
                        is_film: stands.film,
                    }),
                    _ => Sees::Nothing,
                },
            };
            shop.set_sees(*camera, sees);
        }
        self.look(shop, now);
        let Some(through) = shop.looks_through() else {
            return false;
        };
        let mut all = self.all.iter_mut();
        let Some((_, looker, _)) = all.find(|(camera, ..)| *camera == through) else {
            return true;
        };
        looker.stay_awake(shop.is_filming());
        // Whoever may watch that print may see the camera meanwhile.
        let shown = shop.shown().map(|key| key.into_bytes());
        looker.works_on(shown.into_iter().collect());
        match shop.wants_picture() {
            false => looker.enough(),
            true => {
                if let Some(picture) = looker.take() {
                    shop.picture(picture.kind as u8, &Arc::new(picture.bytes));
                } else if !looker.is_looking() {
                    looker.look(now);
                }
            }
        }
        true
    }

    /// Has one of them look for what a machine wants to know the place of.
    fn look<F: Files>(&mut self, shop: &mut Shop<F>, now: u64) {
        let Some(seeks) = shop.seeks() else {
            self.seeks = None;
            return;
        };
        let By::Device(camera, _) = seeks.by else {
            return;
        };
        let mut all = self.all.iter_mut();
        let Some((_, looker, _)) = all.find(|(at, ..)| *at == camera) else {
            return;
        };
        if self.seeks.replace(seeks.number) != Some(seeks.number) {
            looker.seek(now, seeks.seek);
        } else if let Some((sought, size)) = looker.sought() {
            shop.sought(seeks.number, sought, size);
        }
    }

    /// The next thing to say to one of them, if any.
    pub fn say(&mut self, now: u64) -> Option<(Member, Vec<u8>)> {
        for _ in 0..self.all.len() {
            self.turn = (self.turn + 1) % self.all.len();
            let (camera, looker, _) = &mut self.all[self.turn];
            if let Some(says) = looker.say(now) {
                return Some((*camera, says));
            }
        }
        None
    }

    /// Something another device said. Whether it was one of those.
    pub fn hear(&mut self, now: u64, from: Member, message: &[u8]) -> bool {
        let mut all = self.all.iter_mut();
        let Some((_, looker, _)) = all.find(|(camera, ..)| *camera == from) else {
            return false;
        };
        looker.hear(now, message);
        true
    }
}

/// Looks for things in the JPEGs of the webcam that is plugged in here.
#[derive(Default)]
pub struct Sight {
    seeker: Seeker,
    /// What is being looked for, by the shop's number, since when, and the newest picture then.
    seeks: Option<(u32, u64, u32)>,
    /// Until when JPEGs are wanted.
    stills: u64,
}

/// How long to wait for a picture, and how long JPEGs are made after the last look, in
/// milliseconds.
const PATIENCE: u64 = 5_000;
const STILLS: u64 = 60_000;
/// How many dots a picture may have: 1920 x 1200.
const DOTS: usize = 1920 * 1200;

impl Sight {
    /// Whether a webcam that can make both should make JPEGs now: nothing can be found in H.264 on a
    /// small chip.
    pub fn wants_stills(&self, now: u64) -> bool {
        now < self.stills
    }

    /// Looks for what a machine wants to know the place of, once there is a picture that was taken
    /// after it said so. Call it often. This may take a good part of a second. `made`: what the
    /// webcam has made lately; it is only asked for that if there is something to look for.
    pub fn tend<F: Files>(
        &mut self,
        shop: &mut Shop<F>,
        now: u64,
        made: impl FnOnce(&mut dyn FnMut(&mut Reel)),
    ) {
        let seeks = shop.seeks().filter(|seeks| seeks.by == By::Usb);
        let Some(seeks) = seeks else {
            self.seeks = None;
            return;
        };
        self.stills = now + STILLS;
        let (mut newest, mut jpeg, mut film) = (0, None, false);
        let since = self.seeks.filter(|(number, ..)| *number == seeks.number);
        made(&mut |reel| {
            let last = reel.newest();
            newest = last.map_or(0, |frame| frame.number);
            film = last.is_some_and(|frame| frame.kind != Kind::Jpeg);
            // The first one had begun before.
            let whole = since.and_then(|(.., newest)| reel.whole_after(newest + 1));
            let whole = whole.filter(|frame| frame.kind == Kind::Jpeg);
            jpeg = whole.map(|frame| frame.bytes.clone());
        });
        let Some((number, since, _)) = since else {
            self.seeks = Some((seeks.number, now, newest));
            return;
        };
        let picture = jpeg.and_then(|bytes| hs_see::jpeg::grey(&bytes, DOTS).ok());
        let (sought, size) = match picture {
            Some(picture) => {
                let size = [picture.width(), picture.height()];
                let size = size.map(|dots| u16::try_from(dots).unwrap_or(0));
                (self.seeker.look(&seeks.seek, picture), size)
            }
            None if now.saturating_sub(since) < PATIENCE => return,
            None if film => (Sought::Cannot, [0; 2]),
            None => (Sought::Late, [0; 2]),
        };
        shop.sought(number, sought, size);
    }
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
        let now = shop.seen();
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
