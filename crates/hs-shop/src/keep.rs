// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shop's memory across restarts, as bytes.

use crate::group::{Lent, Outcome, Owed, RANK};
use crate::scan::root;
use crate::shop::{Files, Keeps, Work};
use crate::{
    File, HERE, Job, Material, Member, Names, Needs, Package, Part, Queue, Shared, Shop, Station,
    StationConfig, Which, Wish,
};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Ended, Kind};

/// 1 had no machines that people set up, 2 no other devices, 3 not how far from the
/// middle a file reaches, and 4 no names of files among devices.
const VERSION: u8 = 5;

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
    pub(crate) fn member(&mut self, value: Member) {
        self.0.extend_from_slice(&value);
    }
    pub(crate) fn which(&mut self, value: Which) {
        self.member(value.device);
        self.u8(value.i);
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
    fn job(&mut self) -> Option<Job> {
        Some(Job {
            home: self.member()?,
            token: self.u32()?,
            package: self.u32()?,
            part: self.u32()?,
            file: self.u32()?,
        })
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
        let none = Queue::default();
        let queue = match self.files.keeps() {
            Keeps::ForNow => self.away.as_ref().unwrap_or(&none),
            Keeps::Lasting | Keeps::Lost => &self.queue,
        };
        let mut out = Out(Vec::new());
        out.u8(VERSION);
        out.u32(self.queue.next_id);
        out.u16(queue.files.len() as u16);
        for file in &queue.files {
            let needs = &file.needs;
            out.u32(file.id);
            out.text(&file.name);
            out.u32(file.len);
            out.u8(u8::from(needs.kind == Kind::Mill));
            out.text(&needs.model);
            for value in needs.min.iter().chain(&needs.max).chain(&needs.heat) {
                out.f32(*value);
            }
            out.f32(needs.reach);
            out.u16(needs.layer);
            out.u16(needs.nozzle);
            out.material(&needs.material);
            out.f32(needs.filament);
            out.u32(needs.seconds);
            out.f32(needs.spindle);
            out.u8(needs.tools);
            out.u8(u8::from(file.only.is_some()));
            let only = file.only.as_deref().unwrap_or_default();
            out.u8(only.len() as u8);
            only.iter().for_each(|which| out.which(*which));
            out.u8(u8::from(file.from.is_some()));
            let (from, number) = file.from.unwrap_or_default();
            out.member(from);
            out.u32(number);
            out.u8(u8::from(file.shared.is_some()));
            file.shared.iter().for_each(|s| out.0.extend_from_slice(s));
        }
        out.u16(queue.packages.len() as u16);
        for package in &queue.packages {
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
        out.u8(self.stations.len() as u8);
        for station in &self.stations {
            let config = &station.config;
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
        for (code, material) in &self.codes {
            out.u32((code >> 32) as u32);
            out.u32(*code as u32);
            out.material(material);
        }
        let group = &self.group;
        out.u8(group.lent.len() as u8);
        for lent in &group.lent {
            out.which(lent.to);
            out.job(&Job {
                token: lent.token,
                ..lent.job
            });
            out.text(&lent.name);
        }
        out.u8(group.owed.len() as u8);
        for owed in &group.owed {
            out.member(owed.home);
            out.u32(owed.token);
            out.u8(owed.outcome as u8);
        }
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
        let Some((mut queue, stations, codes, lent, owed)) = read(&mut bytes) else {
            return false;
        };
        let kept = !queue.packages.is_empty() || !lent.is_empty();
        if self.files.keeps() == Keeps::ForNow {
            let next_id = queue.next_id;
            self.away = Some(queue).filter(|queue| !queue.packages.is_empty());
            queue = Queue {
                next_id,
                ..Queue::default()
            };
        }
        let there = self.files.list();
        self.queue = queue;
        self.queue
            .files
            .retain(|file| there.contains(&(file.id, file.len)));
        let files = &self.queue.files;
        for package in &mut self.queue.packages {
            for part in &mut package.parts {
                part.files
                    .retain(|id| files.iter().any(|file| file.id == *id));
            }
            package.parts.retain(|part| !part.files.is_empty());
        }
        self.queue.packages.retain(|p| !p.parts.is_empty());
        self.codes = codes;
        // What is made elsewhere goes on being made, if the queue is here.
        let lent = if kept && self.away.is_none() {
            lent
        } else {
            Vec::new()
        };
        for lent in lent {
            if let Some(part) = self.queue.part(&lent.job) {
                part.making += 1;
                self.group.lent.push(lent);
            }
        }
        self.group.owed = owed;
        for (i, (config, loaded, resting, on_it, guest)) in stations.into_iter().enumerate() {
            if let Some(config) = config
                && i == self.stations.len()
                && i < self.most_machines
            {
                self.stations.push(Station::new(config));
            }
            let Some(station) = self.stations.get_mut(i) else {
                break;
            };
            station.loaded = loaded;
            station.resting = resting;
            let Some((job, ended)) = on_it else { continue };
            if job.home != HERE {
                (station.work, station.guest) = (Work::Done(job, ended), Some(guest));
            } else if let Some(part) = self.queue.part(&job) {
                part.making += 1;
                station.work = Work::Done(job, ended);
            }
        }
        self.tidy();
        for (id, _) in there {
            if self.queue.file(id).is_none() {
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

type Kept = (
    Option<StationConfig>,
    Option<Material>,
    bool,
    Option<(Job, Ended)>,
    Names,
);
type Codes = Vec<(u64, Material)>;

type All = (Queue, Vec<Kept>, Codes, Vec<Lent>, Vec<Owed>);

fn read(bytes: &mut In<'_>) -> Option<All> {
    let version = bytes.u8()?;
    if !(1..=VERSION).contains(&version) {
        return None;
    }
    let mut queue = Queue {
        next_id: bytes.u32()?,
        ..Queue::default()
    };
    for _ in 0..bytes.u16()? {
        let (id, name, len) = (bytes.u32()?, bytes.text()?, bytes.u32()?);
        let kind = match bytes.u8()? {
            0 => Kind::Printer,
            _ => Kind::Mill,
        };
        let model = bytes.text()?;
        let mut numbers = [0.0; 8];
        for number in &mut numbers {
            *number = bytes.f32()?;
        }
        let [a, b, c, d, e, f, g, h] = numbers;
        queue.files.push(File {
            id,
            name,
            len,
            needs: Needs {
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
                    _ => bytes.f32()?,
                },
                layer: bytes.u16()?,
                nozzle: bytes.u16()?,
                material: bytes.material()?,
                filament: bytes.f32()?,
                seconds: bytes.u32()?,
                spindle: bytes.f32()?,
                tools: bytes.u8()?,
            },
            only: match version {
                1 => None,
                2 => {
                    let some = bytes.u8()? != 0;
                    let only = bytes.u32()?;
                    let only = (0..32).filter(|i| only & (1 << i) != 0).map(Which::here);
                    some.then(|| only.collect())
                }
                _ => {
                    let some = bytes.u8()? != 0;
                    let only: Vec<Which> = (0..bytes.u8()?)
                        .map(|_| bytes.which())
                        .collect::<Option<_>>()?;
                    some.then_some(only)
                }
            },
            from: match version {
                1 | 2 => None,
                _ => {
                    let some = bytes.u8()? != 0;
                    let from = (bytes.member()?, bytes.u32()?);
                    some.then_some(from)
                }
            },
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
    let mut stations = Vec::new();
    for _ in 0..bytes.u8()? {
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
        stations.push((config, loaded, resting, on_it, names));
    }
    let mut codes = Vec::new();
    if version > 1 {
        for _ in 0..bytes.u8()? {
            let code = u64::from(bytes.u32()?) << 32 | u64::from(bytes.u32()?);
            codes.push((code, bytes.material()?));
        }
    }
    let (mut lent, mut owed) = (Vec::new(), Vec::new());
    if version > 2 {
        for _ in 0..bytes.u8()? {
            let (to, job, name) = (bytes.which()?, bytes.job()?, bytes.text()?);
            lent.push(Lent::new(to, job, name));
        }
        for _ in 0..bytes.u8()? {
            owed.push(Owed {
                home: bytes.member()?,
                token: bytes.u32()?,
                outcome: Outcome::read(bytes.u8()?),
            });
        }
    }
    Some((queue, stations, codes, lent, owed))
}
