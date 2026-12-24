// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shop's memory across restarts, as bytes.

use crate::agree::{Outcome, Place, Sheet, What};
use crate::group::RANK;
use crate::scan::root;
use crate::share::COPY;
use crate::shop::{Files, Keeps, Work};
use crate::slicer::Release;
use crate::{
    File, HERE, Job, Key, Material, Member, Names, Needs, Package, Part, Queue, Roll, RollId,
    Share, Shared, Shop, Size, Station, StationConfig, Which, Wish,
};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Ended, Kind};

/// 1 had no machines that people set up, 2 no other devices, 3 not how far from the
/// middle a file reaches, 4 no names of files among devices, 5 not what is on its way
/// to a group, which was not agreed on then, 6 no rolls of filament, 7 no bed that rests,
/// 8 no labels, 9 no machines that a person starts, and 10 no slicers that change.
pub(crate) const VERSION: u8 = 11;

pub(crate) struct Out(pub(crate) Vec<u8>);

impl Out {
    pub(crate) fn u8(&mut self, value: u8) {
        self.0.push(value);
    }
    pub(crate) fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }
    pub(crate) fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }
    pub(crate) fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }
    pub(crate) fn text(&mut self, value: &str) {
        let end = value.floor_char_boundary(255);
        self.u8(end as u8);
        self.0.extend_from_slice(&value.as_bytes()[..end]);
    }
    pub(crate) fn long(&mut self, value: &str) {
        self.u16(value.len() as u16);
        self.0.extend_from_slice(value.as_bytes());
    }
    pub(crate) fn material(&mut self, value: &Material) {
        self.text(&value.kind);
        self.text(&value.colour);
    }
    pub(crate) fn size(&mut self, value: Size) {
        self.f32(value.full);
        self.f32(value.weight);
    }
    pub(crate) fn member(&mut self, value: Member) {
        self.0.extend_from_slice(&value);
    }
    pub(crate) fn which(&mut self, value: Which) {
        self.member(value.device);
        self.u8(value.i);
    }
    pub(crate) fn key(&mut self, value: Key) {
        self.member(value.home);
        self.u32(value.no);
    }
    pub(crate) fn wish(&mut self, value: &Wish) {
        self.text(&value.kind);
        self.text(&value.colour);
        self.u8(u8::from(value.station.is_some()));
        value
            .station
            .into_iter()
            .for_each(|which| self.which(which));
    }
    pub(crate) fn needs(&mut self, needs: &Needs) {
        self.u8(u8::from(needs.kind == Kind::Mill));
        self.text(&needs.model);
        for value in needs.min.iter().chain(&needs.max).chain(&needs.heat) {
            self.f32(*value);
        }
        self.f32(needs.reach);
        self.u16(needs.layer);
        self.u16(needs.nozzle);
        self.material(&needs.material);
        self.f32(needs.filament);
        self.u32(needs.seconds);
        self.f32(needs.spindle);
        self.u8(needs.tools);
    }
    /// The machines that a file was sliced for, if it was.
    pub(crate) fn only(&mut self, only: Option<Vec<Which>>) {
        self.u8(u8::from(only.is_some()));
        let only = only.unwrap_or_default();
        self.u8(only.len() as u8);
        only.iter().for_each(|which| self.which(*which));
    }
    pub(crate) fn job(&mut self, value: &Job) {
        self.member(value.home);
        for number in [value.token, value.package, value.part, value.file] {
            self.u32(number);
        }
    }
}

/// Reads what [`Out`] writes, and requests of the web app.
pub(crate) struct In<'a>(pub(crate) &'a [u8]);

impl<'a> In<'a> {
    pub(crate) fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub(crate) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    pub(crate) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    pub(crate) fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    pub(crate) fn text(&mut self) -> Option<String> {
        let len = self.u8()?;
        Some(
            core::str::from_utf8(self.take(usize::from(len))?)
                .ok()?
                .into(),
        )
    }
    /// A text of up to [`LONGEST`](crate::LONGEST) bytes.
    pub(crate) fn long(&mut self) -> Option<String> {
        let len = usize::from(self.u16()?);
        let bytes = self.take(len).filter(|_| len <= crate::LONGEST)?;
        Some(core::str::from_utf8(bytes).ok()?.into())
    }
    pub(crate) fn member(&mut self) -> Option<Member> {
        self.take(8)?.try_into().ok()
    }
    pub(crate) fn shared(&mut self) -> Option<Shared> {
        self.take(68)?.try_into().ok()
    }
    pub(crate) fn which(&mut self) -> Option<Which> {
        Some(Which {
            device: self.member()?,
            i: self.u8()?,
        })
    }
    pub(crate) fn key(&mut self) -> Option<Key> {
        Some(Key {
            home: self.member()?,
            no: self.u32()?,
        })
    }
    pub(crate) fn wish(&mut self) -> Option<Wish> {
        Some(Wish {
            kind: self.text()?,
            colour: self.text()?,
            station: match self.u8()? {
                0 => None,
                _ => Some(self.which()?),
            },
        })
    }
    pub(crate) fn only(&mut self) -> Option<Option<Vec<Which>>> {
        let some = self.u8()? != 0;
        let only: Vec<Which> = (0..self.u8()?)
            .map(|_| self.which())
            .collect::<Option<_>>()?;
        Some(some.then_some(only))
    }
    /// What a file needs, as that version kept it.
    pub(crate) fn needs(&mut self, version: u8) -> Option<Needs> {
        let kind = match self.u8()? {
            0 => Kind::Printer,
            _ => Kind::Mill,
        };
        let model = self.text()?;
        let mut numbers = [0.0; 8];
        for number in &mut numbers {
            *number = self.f32()?;
        }
        let [a, b, c, d, e, f, g, h] = numbers;
        Some(Needs {
            kind,
            model,
            min: [a, b, c],
            max: [d, e, f],
            heat: [g, h],
            reach: match version {
                // It was not kept: as far as it can have been.
                1..=3 => {
                    let far = |i: usize| f64::from(numbers[i].abs().max(numbers[i + 3].abs()));
                    root(far(0) * far(0) + far(1) * far(1)) as f32
                }
                _ => self.f32()?,
            },
            layer: self.u16()?,
            nozzle: self.u16()?,
            material: self.material()?,
            filament: self.f32()?,
            seconds: self.u32()?,
            spindle: self.f32()?,
            tools: self.u8()?,
        })
    }
    fn job(&mut self) -> Option<Job> {
        Some(Job {
            home: self.member()?,
            token: self.u32()?,
            package: self.u32()?,
            part: self.u32()?,
            file: self.u32()?,
        })
    }
    pub(crate) fn size(&mut self) -> Option<Size> {
        Some(Size {
            full: self.f32()?,
            weight: self.f32()?,
        })
    }
    /// A roll's name: `Some(None)` for none.
    pub(crate) fn roll(&mut self) -> Option<Option<RollId>> {
        let id: RollId = self.take(4)?.try_into().ok()?;
        Some(Some(id).filter(|id| *id != RollId::default()))
    }
    pub(crate) fn material(&mut self) -> Option<Material> {
        Some(Material {
            kind: self.text()?.to_ascii_uppercase(),
            colour: self.text()?.to_ascii_lowercase(),
        })
    }
}

impl<F: Files> Shop<F> {
    /// Everything worth keeping across a restart: what is loaded where, and the
    /// queue if its files last. The files themselves are [`Files`]' to keep.
    pub fn to_bytes(&self) -> Vec<u8> {
        // What the group has is not kept here, but that it is on its way there is.
        let (mut mine, mut given) = (Vec::new(), Vec::new());
        let queue = match (&self.away, self.files.keeps()) {
            (Some(away), _) => {
                (mine, given) = (away.mine.clone(), away.given.clone());
                &away.queue
            }
            (None, Keeps::ForNow) => &Queue::default(),
            (None, Keeps::Lasting | Keeps::Lost) => {
                mine.clone_from(&self.mine);
                let sheets = &self.group.board.given;
                given.extend(sheets.iter().map(|(key, sheet)| (*key, sheet.clone())));
                &self.queue
            }
        };
        let own: Vec<&Package> = queue
            .packages
            .iter()
            .filter(|package| package.share == Share::Own)
            .collect();
        let used = |id: u32, own: bool| {
            let packages = queue.packages.iter();
            let packages = packages.filter(|p| (p.share == Share::Own) == own);
            let mut parts = packages.flat_map(|package| &package.parts);
            parts.any(|part| part.files.contains(&id))
        };
        let (files, others): (Vec<&File>, _) = queue.files.iter().partition(|f| used(f.id, true));
        let others = others
            .into_iter()
            .filter(|file| file.own && file.here && used(file.id, false));
        mine.extend(others.filter_map(|file| Some((file.id, file.shared?))));
        let mut out = Out(Vec::new());
        out.u8(VERSION);
        out.u32(self.queue.next_id);
        out.u8(self.next_no);
        out.u16(files.len() as u16);
        for file in files {
            out.u32(file.id);
            out.text(&file.name);
            out.u32(file.len);
            out.needs(&file.needs);
            out.only(file.only.clone());
            out.u8(u8::from(file.shared.is_some()));
            file.shared.iter().for_each(|s| out.0.extend_from_slice(s));
        }
        out.u16(own.len() as u16);
        for package in own {
            out.u32(package.id);
            out.text(&package.name);
            out.u16(package.copies);
            out.u8(u8::from(package.held));
            out.u32(package.rank as u32);
            out.u16(package.parts.len() as u16);
            for part in &package.parts {
                out.u32(part.id);
                out.text(&part.name);
                out.u16(part.copies);
                out.u16(part.made);
                out.u8(u8::from(part.held));
                out.text(&part.wish.kind);
                out.text(&part.wish.colour);
                out.u8(u8::from(part.wish.station.is_some()));
                out.which(part.wish.station.unwrap_or(Which::here(0)));
                out.u8(part.files.len() as u8);
                for file in &part.files {
                    out.u32(*file);
                }
            }
        }
        out.u16(mine.len() as u16);
        for (id, shared) in &mine {
            out.u32(*id);
            out.0.extend_from_slice(shared);
        }
        out.u8(given.len() as u8);
        for (key, sheet) in &given {
            out.key(*key);
            sheet.write(&mut out);
        }
        out.u8(self.stations.len() as u8);
        for station in &self.stations {
            let config = &station.config;
            out.u8(station.no);
            // Of one that was built in, only how it stands.
            out.long(&config.settings);
            if !config.settings.is_empty() {
                out.text(&config.name);
                out.text(&config.can.model);
                out.text(&config.cura);
                out.long(&config.slicing);
            }
            out.u8(u8::from(station.loaded.is_some()));
            out.material(&station.loaded.clone().unwrap_or_default());
            out.u8(u8::from(station.resting));
            let on_it = match station.work {
                // A file that was on its way starts again, with whoever has it.
                Work::Unknown | Work::Clear | Work::Fetching(_) => None,
                // Whatever was being made is not any more.
                Work::SetUp(job) | Work::Making(job) => Some((job, false)),
                Work::Done(job, ended) => Some((job, ended == Ended::Done)),
            };
            out.u8(on_it.map_or(0, |(_, done)| 1 + u8::from(done)));
            if let Some((job, _)) = on_it {
                out.job(&job);
                let names = station.guest.clone().unwrap_or_default();
                out.text(&names.package);
                out.text(&names.part);
                out.u32(names.seconds);
            }
        }
        out.u8(self.codes.len() as u8);
        for (code, material, size) in &self.codes {
            out.u32((code >> 32) as u32);
            out.u32(*code as u32);
            out.material(material);
            out.size(*size);
        }
        let owed: Vec<_> = self.group.board.owed().collect();
        out.u8(owed.len() as u8);
        for (key, part, token, outcome) in owed {
            out.key(key);
            out.u16(part);
            out.u32(token);
            out.u8(outcome as u8);
        }
        out.u8(self.rolls.len() as u8);
        for roll in &self.rolls {
            out.0.extend_from_slice(&roll.id);
            out.material(&roll.material);
            out.text(&roll.name);
            out.size(roll.size);
            out.f32(roll.left.unwrap_or(-1.0));
            out.u8(u8::from(roll.told));
        }
        for station in &self.stations {
            // One that is halfway on is not on.
            out.0.extend_from_slice(&station.roll.unwrap_or_default());
            out.0.extend_from_slice(&station.off.unwrap_or_default());
            out.u8(u8::from(station.swaps));
            out.f32(station.bed_rests);
            out.u8(u8::from(station.by_hand));
        }
        out.0.extend_from_slice(&self.label.unwrap_or_default());
        // One that is not here is asked for anew.
        let release = self.release_here().map(Release::to_bytes);
        let release = release.unwrap_or_default();
        out.u8(release.len() as u8);
        out.0.extend_from_slice(&release);
        out.0
    }

    /// Takes back what [`Self::to_bytes`] gave: machines that people set up, and how
    /// those that were built in stand. Call it
    /// before anything else, if there is anything to take back: it also clears
    /// away files that nothing in the queue uses. What was in the queue with a file
    /// that is gone is left out.
    ///
    /// If the files were on a card, and there is none now, the queue is put
    /// aside, and kept as it is for when the card is back.
    ///
    /// Nothing changes if the bytes make no sense.
    pub fn restore_bytes(&mut self, bytes: &[u8]) -> bool {
        let mut bytes = In(bytes);
        let Some(kept) = read(&mut bytes) else {
            return false;
        };
        let (mut queue, mut mine, mut given) = (kept.queue, kept.mine, kept.given);
        if self.files.keeps() == Keeps::ForNow {
            let next_id = queue.next_id;
            let away = Away {
                queue,
                mine: core::mem::take(&mut mine),
                given: core::mem::take(&mut given),
            };
            let empty = away.queue.packages.is_empty() && away.mine.is_empty();
            self.away = (!empty).then_some(away);
            queue = Queue {
                next_id,
                ..Queue::default()
            };
        }
        let there = self.files.list();
        self.queue = queue;
        self.next_no = kept.next_no.max(self.next_no);
        self.queue
            .files
            .retain(|file| there.contains(&(file.id, file.len)));
        let copies = there.iter().map(|(id, _)| *id);
        self.copies = copies.filter(|id| id & COPY != 0).collect();
        mine.retain(|(id, _)| there.iter().any(|(there, _)| there == id));
        self.mine = mine;
        let files = &self.queue.files;
        for package in &mut self.queue.packages {
            for part in &mut package.parts {
                part.files
                    .retain(|id| files.iter().any(|file| file.id == *id));
            }
            package.parts.retain(|part| !part.files.is_empty());
        }
        self.queue.packages.retain(|p| !p.parts.is_empty());
        self.codes = kept.codes;
        self.rolls = kept.rolls;
        self.label = kept.label;
        self.restore_release(kept.release);
        for (key, sheet) in given {
            self.group.board.given.insert(key, sheet);
            self.refresh(key);
        }
        for (key, part, token, outcome) in kept.owed {
            let what = What::End(token, outcome);
            self.group.board.add(Place::Part(key, part), what);
        }
        for (i, station) in kept.stations.into_iter().enumerate() {
            let (no, config, loaded, resting, on_it, guest) = station;
            let more = kept.on.get(i).copied().unwrap_or_default();
            if let Some(config) = config
                && i == self.stations.len()
                && i < self.most_machines
            {
                self.stations.push(Station::new(no, config));
            }
            let Some(station) = self.stations.get_mut(i) else {
                break;
            };
            station.no = no;
            station.loaded = loaded;
            let known = |id: &RollId| self.rolls.iter().any(|roll| roll.id == *id);
            station.roll = more.roll.filter(known).filter(|_| station.loaded.is_some());
            (station.off, station.swaps) = (more.off.filter(known), more.swaps);
            (station.bed_rests, station.by_hand) = (more.bed_rests, more.by_hand);
            station.resting = resting;
            let Some((job, ended)) = on_it else { continue };
            if job.home != HERE {
                (station.work, station.guest) = (Work::Done(job, ended), Some(guest));
                continue;
            }
            // An early one has the part's number.
            let parts = self.queue.package_of(&job).map_or(&[][..], |p| &p.parts);
            let at = match kept.version {
                ..=5 => parts.iter().position(|part| part.id == job.part),
                _ => Some(job.part as usize),
            };
            let job = Job {
                part: at.unwrap_or(usize::MAX) as u32,
                ..job
            };
            if let Some(part) = self.queue.part(&job) {
                part.making += 1;
                station.work = Work::Done(job, ended);
            }
        }
        self.tidy();
        for (id, _) in there {
            // What nobody needs of what is the group's is only known once that is.
            let mine = self.mine.iter().any(|(mine, _)| *mine == id);
            if id & COPY == 0 && !mine && self.queue.file(id).is_none() {
                self.files.remove(id);
            }
        }
        self.changed();
        true
    }

    /// Gives up the queue whose card is not in.
    pub fn forget_away(&mut self) -> bool {
        let was = self.away.take().is_some();
        if was {
            self.changed();
        }
        was
    }
}

/// What is kept of a machine: its number, what it is, what is loaded, whether it
/// rests, what is on it, and what that is called.
type OfStation = (
    u8,
    Option<StationConfig>,
    Option<Material>,
    bool,
    Option<(Job, Ended)>,
    Names,
);

/// The queue of a card that is not in.
#[derive(Clone, Debug)]
pub(crate) struct Away {
    pub(crate) queue: Queue,
    /// Files that were added here and are in the group's queue.
    mine: Vec<(u32, Shared)>,
    /// What was on its way to the group.
    given: Vec<(Key, Sheet)>,
}

impl Away {
    /// How many packages are waiting for it.
    pub(crate) fn len(&self) -> usize {
        self.queue.packages.len() + self.given.len()
    }
}

/// What a person has set up on a machine besides what it is.
#[derive(Clone, Copy, Default)]
struct More {
    roll: Option<RollId>,
    off: Option<RollId>,
    swaps: bool,
    bed_rests: f32,
    by_hand: bool,
}

struct Kept {
    version: u8,
    next_no: u8,
    queue: Queue,
    mine: Vec<(u32, Shared)>,
    given: Vec<(Key, Sheet)>,
    stations: Vec<OfStation>,
    codes: Vec<(u64, Material, Size)>,
    owed: Vec<(Key, u16, u32, Outcome)>,
    rolls: Vec<Roll>,
    label: Option<[u8; 2]>,
    release: Option<Release>,
    /// What else there is to each machine.
    on: Vec<More>,
}

fn read(bytes: &mut In<'_>) -> Option<Kept> {
    let version = bytes.u8()?;
    if !(1..=VERSION).contains(&version) {
        return None;
    }
    let mut queue = Queue {
        next_id: bytes.u32()?,
        ..Queue::default()
    };
    let mut next_no = match version {
        ..=5 => 0,
        _ => bytes.u8()?,
    };
    for _ in 0..bytes.u16()? {
        let (id, name, len) = (bytes.u32()?, bytes.text()?, bytes.u32()?);
        let needs = bytes.needs(version)?;
        queue.files.push(File {
            id,
            name,
            len,
            needs,
            only: match version {
                1 => None,
                2 => {
                    let some = bytes.u8()? != 0;
                    let only = bytes.u32()?;
                    let only = (0..32).filter(|i| only & (1 << i) != 0).map(Which::here);
                    some.then(|| only.collect())
                }
                _ => bytes.only()?,
            },
            // One of another device's was only kept with the machine that made it.
            own: match version {
                3..=5 => {
                    let copy = bytes.u8()? != 0;
                    let _ = (bytes.member()?, bytes.u32()?);
                    !copy
                }
                _ => true,
            },
            here: true,
            shared: if version > 4 && bytes.u8()? != 0 {
                Some(bytes.shared()?)
            } else {
                None
            },
        });
    }
    for _ in 0..bytes.u16()? {
        let mut package = Package {
            id: bytes.u32()?,
            name: bytes.text()?,
            copies: bytes.u16()?,
            held: bytes.u8()? != 0,
            rank: match version {
                1 | 2 => queue.packages.len() as i32 * RANK,
                _ => bytes.u32()? as i32,
            },
            parts: Vec::new(),
            share: Share::Own,
        };
        for _ in 0..bytes.u16()? {
            package.parts.push(Part {
                id: bytes.u32()?,
                name: bytes.text()?,
                copies: bytes.u16()?,
                made: bytes.u16()?,
                making: 0,
                held: bytes.u8()? != 0,
                wish: Wish {
                    kind: bytes.text()?,
                    colour: bytes.text()?,
                    station: match version {
                        1 | 2 => Some(bytes.u8()?)
                            .filter(|s| *s != u8::MAX)
                            .map(|s| Which::here(usize::from(s))),
                        _ => {
                            let some = bytes.u8()? != 0;
                            let which = bytes.which()?;
                            some.then_some(which)
                        }
                    },
                },
                files: (0..bytes.u8()?)
                    .map(|_| bytes.u32())
                    .collect::<Option<_>>()?,
            });
        }
        queue.packages.push(package);
    }
    let (mut mine, mut given) = (Vec::new(), Vec::new());
    if version > 5 {
        for _ in 0..bytes.u16()? {
            mine.push((bytes.u32()?, bytes.shared()?));
        }
        for _ in 0..bytes.u8()? {
            given.push((bytes.key()?, Sheet::read(bytes)?));
        }
    }
    let mut stations = Vec::new();
    for i in 0..bytes.u8()? {
        let no = match version {
            ..=5 => i,
            _ => bytes.u8()?,
        };
        next_no = next_no.max(no.saturating_add(1));
        let settings = match version {
            1 => String::new(),
            _ => bytes.long()?,
        };
        let config = if settings.is_empty() {
            None
        } else {
            let (name, model, cura) = (bytes.text()?, bytes.text()?, bytes.text()?);
            let slicing = bytes.long()?;
            Some(
                StationConfig::read(name, model, cura, slicing, settings)
                    .ok()?
                    .0,
            )
        };
        let has = bytes.u8()? != 0;
        let material = bytes.material()?;
        let loaded = has.then_some(material);
        let resting = bytes.u8()? != 0;
        let on_it = bytes.u8()?;
        let mut names = Names::default();
        let mut job = Job {
            home: HERE,
            token: 0,
            package: 0,
            part: 0,
            file: 0,
        };
        if version < 3 {
            (job.package, job.part, job.file) = (bytes.u32()?, bytes.u32()?, bytes.u32()?);
        } else if on_it != 0 {
            job = bytes.job()?;
            names = Names {
                package: bytes.text()?,
                part: bytes.text()?,
                seconds: bytes.u32()?,
            };
        }
        let on_it = match on_it {
            0 => None,
            1 => Some((job, Ended::Cancelled)),
            _ => Some((job, Ended::Done)),
        };
        stations.push((no, config, loaded, resting, on_it, names));
    }
    let mut codes = Vec::new();
    if version > 1 {
        for _ in 0..bytes.u8()? {
            let code = u64::from(bytes.u32()?) << 32 | u64::from(bytes.u32()?);
            let material = bytes.material()?;
            let size = match version {
                ..=6 => Size::default(),
                _ => bytes.size()?,
            };
            codes.push((code, material, size));
        }
    }
    // What was lent to other devices before queues were agreed on is not made there.
    let mut owed = Vec::new();
    if version > 5 {
        for _ in 0..bytes.u8()? {
            let (key, part, token) = (bytes.key()?, bytes.u16()?, bytes.u32()?);
            owed.push((key, part, token, Outcome::read(bytes.u8()?)));
        }
    }
    let (mut rolls, mut on) = (Vec::new(), Vec::new());
    if version > 6 {
        for _ in 0..bytes.u8()? {
            rolls.push(Roll {
                id: bytes.roll()??,
                material: bytes.material()?,
                name: bytes.text()?,
                size: bytes.size()?,
                left: Some(bytes.f32()?).filter(|left| *left >= 0.0),
                told: bytes.u8()? != 0,
            });
        }
        for _ in &stations {
            on.push(More {
                roll: bytes.roll()?,
                off: bytes.roll()?,
                swaps: bytes.u8()? != 0,
                bed_rests: if version > 7 { bytes.f32()? } else { 0.0 },
                by_hand: version > 9 && bytes.u8()? != 0,
            });
        }
    }
    let label = match version > 8 {
        true => Some([bytes.u8()?, bytes.u8()?]).filter(|label| *label != [0; 2]),
        false => None,
    };
    let release = match version > 10 {
        true => {
            let len = bytes.u8()?;
            Release::read(bytes.take(len.into())?).map(|(release, _)| release)
        }
        false => None,
    };
    Some(Kept {
        version,
        next_no,
        queue,
        mine,
        given,
        stations,
        codes,
        owed,
        rolls,
        label,
        release,
        on,
    })
}
