// SPDX-License-Identifier: AGPL-3.0-or-later

//! Time lapses: a picture of the camera as each layer of a print begins, kept on the card.
//!
//! A file on the card has to be begun with its length, and can be read once it is whole.
//! So while something is printed its pictures go into several files of the same length, its
//! *reels*. Afterwards they are copied into one, a little at a time, and that one gets a
//! name that devices know it by, like a job's file. So other devices of the group keep
//! copies of it too, and it outlasts the printer.
//!
//! Which there are says a list, which is such a file itself. What it is called is in the
//! printer's memory and in a record of the group's (`l` and the device's number), so every
//! device of the group knows of all, also of a printer that is gone. The pictures of
//! others are fetched when somebody wants to see them.
//!
//! None of this keeps a print waiting: nothing is written but a few kilobytes at a time, in
//! between, and what does not fit or comes too late is left out.

use crate::agree::{Change, Decision, Version};
use crate::queue::{HERE, Job, Member, Naming, Shared};
use crate::share::{length, number_of};
use crate::shop::{Files, Keeps, Shop, Work};
use crate::wire;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use hs_cnc::{State, Status};
use hs_wire::{self as w, Message};

/// The most pictures of a print. More would be a film of over half a minute.
const PICTURES: f32 = 400.0;
/// Fewer are not worth keeping: the print was over before it had begun.
const FEWEST: u32 = 8;
/// Bytes in a reel, and in all of a time lapse.
const REEL: u32 = 2 << 20;
const ROOM: u32 = 16 * REEL;
/// Written or copied at a time.
const PIECE: usize = 4096;
/// Pictures that wait to be written. One is written in a second or so.
const WAITING: usize = 3;
/// How many of its own a printer keeps. The oldest goes when there is another.
const MOST: usize = 40;
/// How long to wait for a picture before doing without.
const PATIENCE: u32 = 5_000;
/// What a record of this is called: this, and the device's number.
const RECORD: u8 = b'l';

/// How a file with a film begins, and what is before each picture: `docs/protocols/
/// pictures.md` of Home Secure.
const MAGIC: &[u8; 8] = b"HSFILM1\n";

fn head(kind: u8, len: usize, ms: u32) -> [u8; 9] {
    let mut head = [kind; 9];
    head[1..5].copy_from_slice(&(len as u32).to_be_bytes());
    head[5..].copy_from_slice(&ms.to_be_bytes());
    head
}

/// The camera that looks at this device's machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Camera {
    /// Dots across.
    pub width: u16,
    /// Dots down.
    pub height: u16,
    /// Whether it makes H.264, or else JPEGs.
    pub is_film: bool,
}

/// A camera that is another device of the group's, there to help this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Through {
    /// Which device.
    pub camera: Member,
    /// What its owner calls it.
    pub name: String,
    /// How it stands.
    pub sees: Sees,
}

/// How a camera stands that is another device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sees {
    /// It is not to be reached: off, or somewhere else.
    Away,
    /// Its owner has switched it off.
    Off,
    /// There is something wrong with it.
    Nothing,
    /// It is starting.
    Begins,
    /// It works.
    Well(Camera),
}

/// A time lapse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lapse {
    /// The number of its file on the device that made it.
    pub(crate) file: u32,
    pub(crate) shared: Shared,
    /// What was printed, and on what.
    pub(crate) name: String,
    pub(crate) machine: String,
    pub(crate) pictures: u32,
}

/// Those of another device.
#[derive(Clone, Debug)]
pub(crate) struct Others {
    version: Version,
    pub(crate) list: Shared,
    /// `None` until the list is here.
    pub(crate) lapses: Option<Vec<Lapse>>,
}

/// One that is being made.
#[derive(Debug)]
struct Filming {
    job: Job,
    name: String,
    machine: String,
    /// The files that it is in, in their order.
    reels: Vec<u32>,
    /// How much of it is written.
    at: u32,
    /// What is to be written, and how much of the first is.
    waiting: VecDeque<Arc<Vec<u8>>>,
    done: usize,
    pictures: u32,
    began: u32,
    /// How many layers had begun at the last picture.
    layer: u32,
    /// How far the print has to be for the next picture.
    next: f32,
    /// Since when it waits for one.
    wants: Option<u32>,
    ending: Option<Ending>,
}

/// Copying it into a file that is no larger than need be.
#[derive(Debug)]
struct Ending {
    file: u32,
    at: u32,
    len: u32,
    naming: Box<dyn Naming>,
}

#[derive(Debug, Default)]
pub(crate) struct Lapses {
    /// This device's, the oldest first.
    pub(crate) own: Vec<Lapse>,
    /// What says which those are.
    pub(crate) list: Option<Shared>,
    /// What the group has been told of that, if anything.
    told: Option<(Version, Shared)>,
    /// The group is just being asked.
    asked: bool,
    pub(crate) others: BTreeMap<Member, Others>,
    films: Vec<Filming>,
    /// Devices that are gone, whose time lapses the group is to forget.
    gone: Vec<Member>,
    /// The one that somebody wants to see and that is not here.
    pub(crate) wanted: Option<Shared>,
}

impl Lapses {
    /// All that are known of, and the device that each is of.
    pub(crate) fn all(&self) -> impl Iterator<Item = (Member, &Lapse)> {
        let own = self.own.iter().map(|lapse| (HERE, lapse));
        let others = self.others.iter().flat_map(|(device, others)| {
            let lapses = others.lapses.iter().flatten();
            lapses.map(|lapse| (*device, lapse))
        });
        own.chain(others)
    }

    /// Everything of this that others should keep copies of.
    pub(crate) fn files(&self) -> impl Iterator<Item = &Shared> {
        let lists = self.others.values().map(|others| &others.list);
        let lapses = self.all().map(|(_, lapse)| &lapse.shared);
        lapses.chain(lists).chain(&self.list)
    }

    /// Whether a file with this number is of use here.
    pub(crate) fn knows(&self, id: u32) -> bool {
        self.files().any(|shared| number_of(shared) == id)
            || self.own.iter().any(|lapse| lapse.file == id)
    }

    fn size(&self) -> usize {
        self.others.len() * 93
    }
}

impl Lapse {
    fn read(from: w::Lapse) -> Option<Self> {
        Some(Self {
            file: from.file,
            shared: wire::shared(&from.shared)?,
            name: wire::short(from.name)?,
            machine: wire::short(from.machine)?,
            pictures: from.pictures,
        })
    }

    fn list(bytes: &[u8]) -> Option<Vec<Self>> {
        wire::all(w::Lapses::decode(bytes)?.lapses, Self::read)
    }
}

impl<F: Files> Shop<F> {
    // ---- Taking them ----

    /// Says which camera there is now, if any.
    pub fn set_camera(&mut self, camera: Option<Camera>) {
        if core::mem::replace(&mut self.camera, camera) != camera {
            self.news();
        }
    }

    /// Which other device is the camera, if one is.
    pub fn looks_through(&self) -> Option<Member> {
        self.through.as_ref().map(|through| through.camera)
    }

    /// Looks through another device of the group from now on, or no longer.
    pub(crate) fn look_through(&mut self, camera: Option<(Member, String)>) {
        self.through = camera.map(|(camera, name)| Through {
            camera,
            name,
            sees: Sees::Begins,
        });
        self.camera = None;
        self.changed();
    }

    /// Says how a camera stands that is another device.
    pub fn set_sees(&mut self, camera: Member, sees: Sees) {
        self.set_sight(
            &|by| matches!(by, crate::By::Device(by, _) if *by == camera),
            sees,
        );
        let Some(through) = self.through.as_mut().filter(|it| it.camera == camera) else {
            return;
        };
        if core::mem::replace(&mut through.sees, sees) != sees {
            self.news();
        }
        self.set_camera(match sees {
            Sees::Well(camera) => Some(camera),
            _ => None,
        });
    }

    /// Notices what is printed on a machine, and when it is time for a picture.
    pub(crate) fn watch(&mut self, i: usize, status: &Status) {
        let station = &self.stations[i];
        let Work::Making(job) = station.work else {
            return;
        };
        if self.lapses.films.iter().any(|film| film.job == job) {
            return self.look_at(job, status);
        }
        let can = station.films
            && self.camera.is_some()
            && self.naming.is_some()
            && self.files.keeps() == Keeps::Lasting
            && status.job
            && status.state == State::Running;
        // Not halfway through: that would be half of it.
        if !can || status.len == 0 || status.at > status.len / 8 {
            return;
        }
        let names = station.guest.clone().unwrap_or_else(|| self.names(&job));
        let machine = station.config.name.clone();
        self.lapses.films.push(Filming {
            job,
            name: match names.part.is_empty() {
                true => names.package,
                false => names.part,
            },
            machine,
            reels: Vec::new(),
            at: 0,
            waiting: VecDeque::from([Arc::new(MAGIC.to_vec())]),
            done: 0,
            pictures: 0,
            began: self.now,
            layer: status.laying,
            next: 0.0,
            wants: None,
            ending: None,
        });
        self.changed();
    }

    fn look_at(&mut self, job: Job, status: &Status) {
        let now = self.now;
        let mut films = self.lapses.films.iter_mut();
        let Some(film) = films.find(|film| film.job == job) else {
            return;
        };
        film.wants
            .take_if(|since| now.wrapping_sub(*since) > PATIENCE);
        let part = status.at as f32 / status.len.max(1) as f32;
        // As a layer begins: Z has just gone up, and the head is where the layer starts,
        // which is about the same place on all of them. So it seems to stand still while the
        // print grows. A job that has laid nothing down by now is something else.
        let is_new = film.layer != status.laying || (status.laying == 0 && part > 0.05);
        if film.wants.is_some() || part < film.next || !is_new || status.state != State::Running {
            return;
        }
        film.layer = status.laying;
        film.next = part + 1.0 / PICTURES;
        // There is to be room until the end.
        let waits: usize = film.waiting.iter().map(|bytes| bytes.len()).sum();
        let used = (film.at as usize + waits) as f32 / ROOM as f32;
        if used < part + 0.1 && film.waiting.len() < WAITING {
            film.wants = Some(now);
        }
    }

    /// Whether a picture is wanted now. One that needs no other.
    pub fn wants_picture(&self) -> bool {
        self.lapses.films.iter().any(|film| film.wants.is_some())
    }

    /// Whether anything is being filmed, so that a camera should stay on.
    pub fn is_filming(&self) -> bool {
        self.lapses.films.iter().any(|film| film.ending.is_none())
    }

    /// Takes the picture that was wanted. `kind`: 0 for a JPEG, and 1 for H.264.
    pub fn picture(&mut self, kind: u8, bytes: &Arc<Vec<u8>>) {
        for film in &mut self.lapses.films {
            if film.wants.take().is_none() {
                continue;
            }
            let waits: usize = film.waiting.iter().map(|bytes| bytes.len()).sum();
            if film.at as usize + waits + bytes.len() + 9 > ROOM as usize {
                continue;
            }
            let ms = self.now.wrapping_sub(film.began);
            film.waiting
                .push_back(Arc::new(head(kind, bytes.len(), ms).to_vec()));
            film.waiting.push_back(bytes.clone());
            film.pictures += 1;
        }
    }

    // ---- Keeping them ----

    /// Goes on with a little of what there is to write.
    pub(crate) fn tend_lapses(&mut self) {
        let making = |job: Job| self.stations.iter().any(|s| s.work == Work::Making(job));
        let over: Vec<bool> = {
            let films = self.lapses.films.iter();
            films.map(|film| !making(film.job)).collect()
        };
        let mut films = core::mem::take(&mut self.lapses.films);
        let mut over = over.into_iter();
        let mut wrote = false;
        films.retain_mut(|film| {
            let over = over.next().unwrap_or(true);
            if over {
                film.wants = None;
            }
            if wrote {
                return true;
            }
            wrote = true;
            self.tend_film(film, over)
        });
        self.lapses.films = films;
    }

    fn forget_film(&mut self, film: &Filming) -> bool {
        film.reels.iter().for_each(|reel| self.files.remove(*reel));
        if let Some(ending) = &film.ending {
            self.files.remove(ending.file);
        }
        false
    }

    /// Writes the next bytes of a film, no further than to the end of a reel. Returns how
    /// many, or `None` if the card is full or gone.
    fn write_film(&mut self, film: &mut Filming, bytes: &[u8]) -> Option<usize> {
        let at = film.at % REEL;
        if at == 0 {
            let reel = self.queue.new_id();
            film.reels.push(reel);
            self.files.create(reel, REEL).then_some(())?;
        }
        let count = bytes.len().min((REEL - at) as usize);
        let wrote = self.files.write(*film.reels.last()?, at, &bytes[..count]);
        wrote.then(|| {
            film.at += count as u32;
            count
        })
    }

    /// Returns whether there is more to do with it.
    fn tend_film(&mut self, film: &mut Filming, over: bool) -> bool {
        if let Some(bytes) = film.waiting.front().cloned() {
            let end = (film.done + PIECE).min(bytes.len());
            let Some(count) = self.write_film(film, &bytes[film.done..end]) else {
                return self.forget_film(film);
            };
            film.done += count;
            if film.done == bytes.len() {
                film.waiting.pop_front();
                film.done = 0;
            }
            return true;
        }
        if !over {
            return true;
        }
        if film.ending.is_none() {
            let Some((naming, random)) = self.naming.filter(|_| film.pictures >= FEWEST) else {
                return self.forget_film(film);
            };
            let mut key = [0; 32];
            random(&mut key);
            let file = self.queue.new_id();
            if !self.files.create(file, film.at) {
                return self.forget_film(film);
            }
            film.ending = Some(Ending {
                file,
                at: 0,
                len: film.at,
                naming: naming(key, film.at),
            });
            return true;
        }
        // The last reel can be read once it is as long as the others.
        if !film.at.is_multiple_of(REEL) {
            return match self.write_film(film, &[0; PIECE]) {
                Some(_) => true,
                None => self.forget_film(film),
            };
        }
        let Some(ending) = &mut film.ending else {
            return false;
        };
        let mut bytes = [0; PIECE];
        let count = PIECE.min((ending.len - ending.at) as usize);
        let (reel, at) = ((ending.at / REEL) as usize, ending.at % REEL);
        let count = count.min((REEL - at) as usize);
        let read = self.files.read(film.reels[reel], at, &mut bytes[..count]);
        if read != count || !self.files.write(ending.file, ending.at, &bytes[..count]) {
            return self.forget_film(film);
        }
        ending.naming.feed(&bytes[..count]);
        ending.at += count as u32;
        if ending.at < ending.len {
            return true;
        }
        film.reels.iter().for_each(|reel| self.files.remove(*reel));
        if let Some(ending) = film.ending.take() {
            self.lapses.own.push(Lapse {
                file: ending.file,
                shared: ending.naming.finish(),
                name: core::mem::take(&mut film.name),
                machine: core::mem::take(&mut film.machine),
                pictures: film.pictures,
            });
            while self.lapses.own.len() > MOST {
                let old = self.lapses.own.remove(0);
                self.files.remove(old.file);
            }
            self.write_lapses();
        }
        false
    }

    /// Writes down which there are.
    fn write_lapses(&mut self) {
        self.changed();
        let old = self.lapses.list.take();
        if let Some(old) = old {
            self.forget_copy(number_of(&old));
        }
        let Some((naming, random)) = self.naming.filter(|_| !self.lapses.own.is_empty()) else {
            return;
        };
        let lapses = self.lapses.own.iter().map(|lapse| w::Lapse {
            file: lapse.file,
            shared: lapse.shared.into(),
            name: wire::cut(&lapse.name),
            machine: wire::cut(&lapse.machine),
            pictures: lapse.pictures,
        });
        let list = w::Lapses {
            lapses: lapses.collect(),
        };
        let bytes = list.to_bytes();
        let mut key = [0; 32];
        random(&mut key);
        let mut name = naming(key, bytes.len() as u32);
        name.feed(&bytes);
        let shared = name.finish();
        let number = number_of(&shared);
        if self.create(number, bytes.len() as u32) && self.write(number, 0, &bytes) {
            self.copies.push(number);
            self.lapses.list = Some(shared);
        }
    }

    /// Reads a list that is here.
    fn read_lapses(&mut self, list: &Shared) -> Option<Vec<Lapse>> {
        let mut bytes = alloc::vec![0; length(list) as usize];
        let count = self.files.read(number_of(list), 0, &mut bytes);
        Lapse::list(bytes.get(..count).filter(|b| b.len() == bytes.len())?)
    }

    /// After a restart: what there was, as far as it is still here.
    pub(crate) fn restore_lapses(&mut self, list: Shared, there: &[(u32, u32)]) {
        let Some(mut own) = self.read_lapses(&list) else {
            return;
        };
        self.lapses.list = Some(list);
        let count = own.len();
        own.retain(|lapse| there.contains(&(lapse.file, length(&lapse.shared))));
        let all = own.len() == count;
        self.lapses.own = own;
        if !all && self.naming.is_some() {
            self.write_lapses();
        }
    }

    /// Takes one of this device's away for good, everywhere.
    pub(crate) fn forget_lapse(&mut self, id: u32) -> bool {
        let Some(at) = self.lapses.own.iter().position(|lapse| lapse.file == id) else {
            return false;
        };
        let lapse = self.lapses.own.remove(at);
        self.files.remove(lapse.file);
        self.write_lapses();
        true
    }

    /// Forgets all those of a device that is gone, for the group.
    pub(crate) fn forget_lapses_of(&mut self, device: Member) -> bool {
        let is_there = self.group.is_there(device);
        let Some(others) = self.lapses.others.get_mut(&device) else {
            return false;
        };
        if is_there || !self.group.board.decides() {
            return false;
        }
        // Until the group has said so.
        others.lapses = Some(Vec::new());
        self.lapses.gone.push(device);
        self.changed();
        true
    }

    /// Has one of another device fetched, to be seen here. Whether it is on its way or here.
    pub(crate) fn want_lapse(&mut self, id: u32) -> bool {
        let mut all = self.lapses.all();
        let Some(shared) = all.find_map(|(device, lapse)| {
            (device != HERE && number_of(&lapse.shared) == id).then_some(lapse.shared)
        }) else {
            return false;
        };
        drop(all);
        if !self.copies.contains(&id) {
            self.group.ask_again(&shared);
            self.lapses.wanted = Some(shared);
            self.changed();
        }
        true
    }

    /// The number of a time lapse here, and whether it is here.
    pub(crate) fn lapse_stands(&self, device: Member, lapse: &Lapse) -> (u32, bool) {
        if device == HERE {
            return (lapse.file, true);
        }
        let number = number_of(&lapse.shared);
        (number, self.copies.contains(&number))
    }

    // ---- What the group knows ----

    fn lapse_record(device: Member) -> Vec<u8> {
        let mut key = alloc::vec![RECORD];
        key.extend_from_slice(&device);
        key
    }

    /// What the group should be told of this, if anything.
    pub(crate) fn propose_lapses(&mut self) -> Option<Change> {
        if self.lapses.asked || !self.group.board.decides() {
            return None;
        }
        while let Some(device) = self.lapses.gone.pop() {
            if let Some(others) = self.lapses.others.get(&device) {
                self.lapses.asked = true;
                return Some(Change {
                    key: Self::lapse_record(device),
                    was: Some(others.version),
                    value: None,
                });
            }
        }
        let told = self.lapses.told;
        if told.map(|(_, list)| list) == self.lapses.list || !self.group_has_room() {
            return None;
        }
        self.lapses.asked = true;
        Some(Change {
            key: Self::lapse_record(self.group.me),
            was: told.map(|(version, _)| version),
            value: self.lapses.list.map(Vec::from),
        })
    }

    /// Whether a record is about this, and what it says is taken in then.
    pub(crate) fn record_lapses(&mut self, key: &[u8], now: Option<(&[u8], Version)>) -> bool {
        let Some(device) = lapses_of(key) else {
            return false;
        };
        let now = now.and_then(|(value, version)| Some((version, wire::shared(value)?)));
        if device == self.group.me {
            self.lapses.told = now;
            return true;
        }
        match now {
            None => {
                self.lapses.others.remove(&device);
            }
            Some((version, list)) => {
                let here = self.copies.contains(&number_of(&list));
                let lapses = here.then(|| self.read_lapses(&list)).flatten();
                let was = self.lapses.others.get(&device);
                // The old ones, until it is known which there are now.
                let lapses = lapses.or_else(|| was.and_then(|was| was.lapses.clone()));
                let others = Others {
                    version,
                    list,
                    lapses,
                };
                self.lapses.others.insert(device, others);
            }
        }
        self.changed();
        true
    }

    /// What came of telling the group. Whether it was about this.
    pub(crate) fn decided_lapses(&mut self, key: &[u8], how: Decision) -> bool {
        let is = lapses_of(key).is_some();
        // One that changed meanwhile comes as a record.
        if is && how != Decision::Full {
            self.lapses.asked = false;
        }
        is
    }

    /// The next list or time lapse to get from others, and the device to ask first.
    pub(crate) fn lapse_to_get(&self) -> Option<(Shared, Member)> {
        let missing = |shared: &Shared| self.group.is_missing(shared);
        let here = |shared: &Shared| self.copies.contains(&number_of(shared));
        let get = |shared: &Shared| !missing(shared) && !here(shared);
        if let Some(wanted) = self.lapses.wanted.filter(get) {
            let mut all = self.lapses.all();
            let device = all.find(|(_, lapse)| lapse.shared == wanted)?.0;
            return Some((wanted, device));
        }
        let mut others = self.lapses.others.iter();
        others.find_map(|(device, others)| get(&others.list).then_some((others.list, *device)))
    }

    /// One has come.
    pub(crate) fn lapse_came(&mut self, shared: &Shared) {
        self.lapses.wanted.take_if(|wanted| wanted == shared);
        let mut others = self.lapses.others.iter();
        let device = others.find(|(_, others)| others.list == *shared);
        if let Some(device) = device.map(|(device, _)| *device) {
            let lapses = self.read_lapses(shared);
            if let Some(others) = self.lapses.others.get_mut(&device) {
                others.lapses = Some(lapses.unwrap_or_default());
            }
        }
        self.changed();
    }

    /// How many bytes of records this takes.
    pub(crate) fn lapse_records(&self) -> usize {
        self.lapses.size()
    }
}

/// The device whose time lapses a record is about, if it is about any.
fn lapses_of(key: &[u8]) -> Option<Member> {
    key.strip_prefix(&[RECORD])?.try_into().ok()
}
