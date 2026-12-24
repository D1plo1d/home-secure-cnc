// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the web app asks of the shop. See `docs/shop.md`.

use crate::agree::What;
use crate::group::hex;
use crate::json::Json;
use crate::keep::In;
use crate::share::number_of;
use crate::shop::{Drive, Files, Keeps, NotSetUp, NotTaken, Work};
use crate::slicer::{PACK, Release};
use crate::{
    Fit, HERE, Job, Material, Names, Needs, Never, NewRoll, Package, Part, Roll, RollId, Shape,
    Share, Shop, Station, StationConfig, Step, Which, Wish, roll_name,
};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{
    Command, Ended, Fault, HeatFault, Kind, Reason, Refusal, State, Status, Trouble, Why, Wrong,
};

const DONE: u8 = 0;
const NOT_UNDERSTOOD: u8 = 1;
const REFUSED: u8 = 2;

/// Milliseconds between two events about the same machine.
const EVENT_EVERY: u32 = 500;

/// The longest piece of a file read at once.
const READ: usize = 32 * 1024;

type Answer = Result<Vec<u8>, &'static str>;

impl<F: Files> Shop<F> {
    /// Answers a request of the web app: a status byte, then the result.
    pub fn request(&mut self, request: &[u8], drives: &mut [&mut dyn Drive]) -> Vec<u8> {
        let mut out = Vec::new();
        match self.answer(&mut In(request), drives) {
            Some(Ok(result)) => {
                out.push(DONE);
                out.extend_from_slice(&result);
            }
            Some(Err(why)) => out = refusal(why),
            None => out.push(NOT_UNDERSTOOD),
        }
        out
    }

    fn answer(&mut self, r: &mut In<'_>, drives: &mut [&mut dyn Drive]) -> Option<Answer> {
        let no = |done: bool, why| {
            Some(match done {
                true => Ok(Vec::new()),
                false => Err(why),
            })
        };
        match r.u8()? {
            0x00 => Some(Ok(self.everything(drives).into_bytes())),
            0x01 => {
                let len = r.u32()?;
                let name = r.text()?;
                // The machines it was sliced for, if it was.
                let only = match r.u8() {
                    None | Some(0) => None,
                    Some(count) => Some(
                        (0..count)
                            .map(|_| self.read_which(r))
                            .collect::<Option<Vec<_>>>()?,
                    ),
                };
                Some(match self.begin_file(&name, len, only) {
                    Ok(id) => Ok(id.to_be_bytes().to_vec()),
                    Err(why) => Err(not_taken(why)),
                })
            }
            0x02 => {
                let (id, at) = (r.u32()?, r.u32()?);
                Some(match self.piece(id, at, r.0) {
                    Ok(()) => Ok(Vec::new()),
                    Err(why) => Err(not_taken(why)),
                })
            }
            0x03 => {
                let id = r.u32()?;
                Some(match self.end_file(id) {
                    Some(file) => {
                        let mut json = Json::new();
                        json.object("", |j| write_needs(j, &file.needs));
                        Ok(json.end().into_bytes())
                    }
                    None => Err("incomplete"),
                })
            }
            0x04 => {
                let package = self.read_package(r)?;
                Some(match self.add(package) {
                    Ok(id) => Ok(id.to_be_bytes().to_vec()),
                    Err(why) => Err(not_taken(why)),
                })
            }
            0x05 => {
                let id = r.u32()?;
                let what = r.u8()?;
                if what != 1 && !self.may_change(id) {
                    return Some(Err("apart"));
                }
                match what {
                    0 => return no(self.remove(id), "busy"),
                    1 => return no(self.restore(id), "gone"),
                    2 => {
                        let to = usize::from(r.u16()?);
                        self.move_package(id, to)?;
                    }
                    3 => {
                        let copies = r.u16()?.max(1);
                        self.queue.package(id)?;
                        if !self.change_package(id, What::Copies(copies)) {
                            self.queue.package(id)?.copies = copies;
                        }
                    }
                    4 => {
                        let held = r.u8()? != 0;
                        self.queue.package(id)?;
                        if !self.change_package(id, What::Hold(held)) {
                            self.queue.package(id)?.held = held;
                        }
                    }
                    _ => return None,
                }
                self.changed();
                Some(Ok(Vec::new()))
            }
            0x06 => {
                let (id, part) = (r.u32()?, r.u32()?);
                let what = r.u8()?;
                let parts = &self.queue.package(id)?.parts;
                let at = parts.iter().position(|p| p.id == part)?;
                if !self.may_change(id) {
                    return Some(Err("apart"));
                }
                let what = match what {
                    // Go on with it after something went wrong.
                    0 => What::Hold(false),
                    1 => What::Copies(r.u16()?.max(1)),
                    2 => {
                        let wish = self.read_wish(r)?;
                        // A record has room for a word or two.
                        if wish.kind.len() + wish.colour.len() > 80
                            || !self.has_room(wish.kind.len() + wish.colour.len())
                        {
                            return Some(Err(not_taken(NotTaken::QueueFull)));
                        }
                        What::Wish(wish)
                    }
                    // One more, as one of those made was no good after all.
                    3 => {
                        self.one_more(id, at);
                        self.changed();
                        return Some(Ok(Vec::new()));
                    }
                    // It is not being made on a device that is gone.
                    4 => return no(self.forget_gone(id, at), "not now"),
                    _ => return None,
                };
                let absolute = match &what {
                    What::Wish(wish) => What::Wish(self.absolute_wish(wish)),
                    what => what.clone(),
                };
                if !self.change_part(id, at, absolute) {
                    let part = &mut self.queue.package(id)?.parts[at];
                    match what {
                        What::Hold(held) => part.held = held,
                        What::Copies(copies) => part.copies = copies,
                        What::Wish(wish) => part.wish = wish,
                        _ => {}
                    }
                }
                self.changed();
                Some(Ok(Vec::new()))
            }
            0x07 => {
                let (i, good) = (usize::from(r.u8()?), r.u8()? != 0);
                let there = matches!(self.stations.get(i)?.work, Work::Done(..));
                let cleared = self.clear(i, good);
                if cleared && there {
                    self.sweep(i, &mut **drives.get_mut(i)?);
                }
                no(cleared, "busy")
            }
            0x08 => {
                let i = usize::from(r.u8()?);
                self.stations.get(i)?;
                let drive = &mut **drives.get_mut(i)?;
                let command = match read_command(r)? {
                    Some(command) => command,
                    None => return Some(self.set_up(i, drive).map_or_else(refused, done)),
                };
                // While a guide is under way the machine is the guide's, but for
                // stopping it.
                if command == Command::Resume && self.has_none(i, drive) {
                    return Some(Err("no filament"));
                }
                let guided = self.stations[i].guide.is_some();
                if guided && !matches!(command, Command::Stop | Command::Cancel) {
                    return Some(Err("busy"));
                }
                Some(drive.command(command).map_or_else(refused, done))
            }
            0x09 => {
                let i = usize::from(r.u8()?);
                let what = r.u8()?;
                let drive = &mut **drives.get_mut(i)?;
                match what {
                    0 | 4 => {
                        if what == 0 && self.stations.get(i)?.config.unmeasured {
                            return Some(Err("not measured"));
                        }
                        let to = match self.read_roll(r)? {
                            Ok(to) => to,
                            Err(why) => return Some(Err(why)),
                        };
                        let done = match what {
                            0 => self.change_roll(i, to, drive),
                            _ => self.is_loaded(i, to),
                        };
                        if !done {
                            self.leave_roll(to);
                            return Some(Err("busy"));
                        }
                        Some(Ok(to.unwrap_or_default().to_vec()))
                    }
                    1 => {
                        let done = match r.u8() {
                            Some(empty) => self.taken_away(i, empty != 0, drive),
                            None => self.guide_done(i, drive),
                        };
                        no(done, "not now")
                    }
                    2 => no(self.guide_more(i), "not now"),
                    3 => no(self.guide_stop(i, drive), "not now"),
                    5 => {
                        self.stations.get_mut(i)?.resting = r.u8()? != 0;
                        self.changed();
                        Some(Ok(Vec::new()))
                    }
                    6 => {
                        self.stations.get_mut(i)?.swaps = r.u8()? != 0;
                        self.changed();
                        Some(Ok(Vec::new()))
                    }
                    7 => no(self.start_anyway(i), "not now"),
                    8 => no(self.carry_on(i, drive), "not now"),
                    9 => no(self.off_seen(i, r.u8()? != 0), "not now"),
                    0x0b => {
                        let by_hand = r.u8()? != 0;
                        let station = self.stations.get_mut(i)?;
                        (station.by_hand, station.go) = (by_hand, false);
                        self.changed();
                        Some(Ok(Vec::new()))
                    }
                    0x0c => no(self.go(i), "not now"),
                    0x0a => {
                        let (to, station) = (r.f32()?, self.stations.get_mut(i)?);
                        if !(0.0..=station.config.can.heat[1]).contains(&to) {
                            return Some(Err("too hot"));
                        }
                        station.bed_rests = to;
                        self.changed();
                        Some(Ok(Vec::new()))
                    }
                    _ => None,
                }
            }
            0x0a => {
                let (id, at) = (r.u32()?, r.u32()?);
                let mut bytes = alloc::vec![0; READ];
                let count = self.files.read(id, at, &mut bytes);
                bytes.truncate(count);
                Some(Ok(bytes))
            }
            0x0b => {
                let at = r.u32()? as usize;
                let name = r.text()?;
                if name == PACK {
                    let Some(pack) = self.pack_here() else {
                        return Some(Err("gone"));
                    };
                    let mut out = Vec::from(&pack[64..]);
                    out.resize(4 + READ, 0);
                    let count = self.files.read(number_of(&pack), at as u32, &mut out[4..]);
                    out.truncate(4 + count);
                    return Some(Ok(out));
                }
                Some(match self.slicer.and_then(|slicer| (slicer.part)(&name)) {
                    Some(file) => {
                        let rest = file.get(at..).unwrap_or_default();
                        let mut out = Vec::from((file.len() as u32).to_be_bytes());
                        out.extend_from_slice(&rest[..rest.len().min(READ)]);
                        Ok(out)
                    }
                    None => Err("gone"),
                })
            }
            0x0c => no(self.forget_away(), "gone"),
            0x0d => {
                let i = Some(usize::from(r.u8()?)).filter(|i| *i != usize::from(u8::MAX));
                let (name, model, cura) = (r.text()?, r.text()?, r.text()?);
                let (slicing, settings) = (r.long()?, r.long()?);
                if name.trim().is_empty() || settings.is_empty() {
                    return None;
                }
                let machine = match StationConfig::read(name, model, cura, slicing, settings) {
                    Ok(machine) => machine,
                    Err(why) => return Some(Ok(write_wrong(why))),
                };
                Some(match self.set_up_machine(i, machine, drives) {
                    Ok(i) => Ok(alloc::vec![0, i as u8]),
                    Err(NotSetUp::Wrong(why)) => Ok(write_wrong(why)),
                    Err(why) => Err(not_set_up(why)),
                })
            }
            0x0e => {
                let i = usize::from(r.u8()?);
                Some(
                    self.remove_machine(i, drives)
                        .map_or_else(|why| Err(not_set_up(why)), done),
                )
            }
            0x0f => {
                let station = self.stations.get(usize::from(r.u8()?))?;
                Some(Ok(station.config.settings.as_bytes().to_vec()))
            }
            0x10 => {
                let code = u64::from(r.u32()?) << 32 | u64::from(r.u32()?);
                match r.0.is_empty() {
                    true => Some(match self.code(code) {
                        Some((material, size)) => {
                            let mut json = Json::new();
                            json.object("", |j| {
                                write_material(j, material);
                                j.number("full", size.full);
                                j.number("weight", size.weight);
                            });
                            Ok(json.end().into_bytes())
                        }
                        None => Err("gone"),
                    }),
                    false => {
                        let material = r.material()?;
                        self.learn_code(code, material, r.size().unwrap_or_default());
                        Some(Ok(Vec::new()))
                    }
                }
            }
            // For another device of the group: a number to ask for the answer with.
            0x11 => {
                let to = r.member()?;
                Some(match self.pass_on(to, r.0) {
                    Some(ticket) => Ok(ticket.to_be_bytes().to_vec()),
                    None => Err("away"),
                })
            }
            0x12 => {
                let ticket = r.u32()?;
                Some(match self.passed_on(ticket) {
                    None => Err("gone"),
                    Some(None) => Err("not yet"),
                    Some(Some(answer)) if answer.is_empty() => Err("away"),
                    Some(Some(answer)) => Ok(answer),
                })
            }
            0x13 => match r.u8()? {
                0 => {
                    let approved = r.u8()? == 1;
                    let wanted = self.offer_slicer(r.0, approved);
                    Some(wanted.map(|wanted| alloc::vec![u8::from(wanted)]))
                }
                1 => {
                    let at = r.u32()?;
                    Some(self.give_pack(at, r.0).map(|()| Vec::new()))
                }
                _ => None,
            },
            0x14 => match r.u8()? {
                0 => {
                    let mut json = Json::new();
                    json.list("", |j| {
                        for roll in &self.rolls {
                            j.object("", |j| {
                                write_roll(j, roll);
                                if self.is_on(roll.id) {
                                    j.yes("on", true);
                                }
                            });
                        }
                    });
                    Some(Ok(json.end().into_bytes()))
                }
                1 => no(self.forget_roll(r.roll()??), "busy"),
                2 => {
                    let (id, left) = (r.roll()??, r.f32()?);
                    no(self.set_left(id, Some(left).filter(|l| *l >= 0.0)), "gone")
                }
                3 => {
                    let label = [r.u8()?, r.u8()?];
                    if label != [0; 2] && !label.iter().all(|mm| (10..=200).contains(mm)) {
                        return Some(Err("cannot"));
                    }
                    self.label = Some(label).filter(|label| *label != [0; 2]);
                    self.changed();
                    Some(Ok(Vec::new()))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// What is to be put on: a material, and then nothing if that is all that is known,
    /// `01` and the name of a roll that is known here, or `02` with a roll's name or
    /// zeros and what there is to say about it.
    fn read_roll(&mut self, r: &mut In<'_>) -> Option<Result<Option<RollId>, &'static str>> {
        let material = r.material()?;
        let new = match r.u8() {
            None => NewRoll::default(),
            Some(1) => {
                let id = r.roll()??;
                return Some(match self.roll(id) {
                    Some(_) => Ok(Some(id)),
                    None => Err("gone"),
                });
            }
            Some(_) => NewRoll {
                id: r.roll()?,
                name: r.text()?,
                size: r.size()?,
                left: Some(r.f32()?).filter(|left| *left >= 0.0),
            },
        };
        if material.kind.is_empty() {
            return Some(Ok(None));
        }
        Some(Ok(Some(self.add_roll(material, new))))
    }

    /// Puts a package in another place: 0 is before everything of every device.
    fn move_package(&mut self, id: u32, to: usize) -> Option<()> {
        let first = self.rank_at(false);
        let packages = &mut self.queue.packages;
        let from = packages.iter().position(|p| p.id == id)?;
        let package = packages.remove(from);
        let to = to.min(packages.len());
        let rank = match (
            to.checked_sub(1).map(|i| packages[i].rank),
            packages.get(to),
        ) {
            (None, _) => first,
            // Between two, or as near as can be if there is nothing between them.
            (Some(before), Some(after)) => before + (after.rank - before) / 2,
            (Some(before), None) => before.saturating_add(crate::group::RANK),
        };
        packages.insert(to, package);
        if !self.change_package(id, What::Rank(rank)) {
            self.queue.packages[to].rank = rank;
            self.sort();
        }
        Some(())
    }

    /// A machine, by the name its device has for the app.
    fn read_which(&self, r: &mut In<'_>) -> Option<Which> {
        let which = r.which()?;
        Some(Which {
            device: self.group.relative(which.device),
            ..which
        })
    }

    fn read_wish(&self, r: &mut In<'_>) -> Option<Wish> {
        let material = r.material()?;
        Some(Wish {
            kind: material.kind,
            colour: material.colour,
            station: match r.u8()? {
                0 => None,
                _ => Some(self.read_which(r)?),
            },
        })
    }

    fn read_package(&self, r: &mut In<'_>) -> Option<Package> {
        let mut package = Package {
            id: 0,
            copies: r.u16()?,
            name: r.text()?,
            parts: Vec::new(),
            held: false,
            rank: 0,
            share: Share::Own,
        };
        for _ in 0..r.u8()? {
            package.parts.push(Part {
                id: 0,
                copies: r.u16()?,
                name: r.text()?,
                wish: self.read_wish(r)?,
                files: (0..r.u8()?).map(|_| r.u32()).collect::<Option<_>>()?,
                made: 0,
                making: 0,
                held: false,
            });
        }
        Some(package)
    }

    /// Goes up whenever anything changes that others see: what [`Self::revision`]
    /// counts, and what the group has.
    pub fn seen(&self) -> u32 {
        self.revision.wrapping_add(self.group.view)
    }

    /// Something for every browser to hear now, if anything: how one of the
    /// machines stands, and which revision everything else is at.
    pub fn event(&mut self, drives: &[&mut dyn Drive]) -> Option<Vec<u8>> {
        if let Some(event) = self.others_event() {
            return Some(event);
        }
        self.said.resize(drives.len(), 0);
        let count = drives.len().min(self.stations.len());
        for _ in 0..count {
            let i = self.next_event % count;
            self.next_event = i + 1;
            let due = self.now.wrapping_sub(self.said[i]) >= EVENT_EVERY;
            if due {
                self.said[i] = self.now;
                let mut json = Json::new();
                json.object("", |j| {
                    j.count("rev", self.seen());
                    j.count("i", i as u32);
                    let left = self.left_on(&self.stations[i]);
                    j.object("live", |j| write_live(j, &drives[i].status(), left));
                });
                let event = json.end();
                self.show_others(&event);
                return Some(event.into_bytes());
            }
        }
        None
    }

    fn everything(&mut self, drives: &mut [&mut dyn Drive]) -> String {
        let mut json = Json::new();
        json.object("", |j| {
            j.count("rev", self.seen());
            self.write_group(j);
            if let Some(slicer) = self.slicer {
                j.yes("slicer", true);
                let (low, high) = slicer.interfaces;
                j.list("interfaces", |j| {
                    j.count("", low.into());
                    j.count("", high.into());
                });
            }
            if let Some(label) = self.label {
                j.list("label", |j| {
                    label.iter().for_each(|mm| j.count("", (*mm).into()))
                });
            }
            let (here, wanted) = (self.release_here(), self.release_wanted());
            if let Some(release) = here.or(wanted) {
                j.object("pack", |j| {
                    j.yes("here", here.is_some());
                    write_release(j, release);
                    if let Some(wanted) = wanted {
                        let (got, coming) = self.pack_stands();
                        j.object("next", |j| {
                            write_release(j, wanted);
                            j.yes("coming", coming);
                            j.count("got", got);
                        });
                    }
                });
            }
            j.count("most", self.most_machines as u32);
            j.text(
                "card",
                match self.files.keeps() {
                    Keeps::ForNow if self.away.is_some() => "away",
                    Keeps::ForNow => "none",
                    Keeps::Lasting => "in",
                    Keeps::Lost => "lost",
                },
            );
            if let Some(away) = &self.away {
                j.count("away", away.len() as u32);
            }
            j.list("stations", |j| {
                for (i, drive) in drives.iter().enumerate().take(self.stations.len()) {
                    j.object("", |j| self.write_station(j, i, &drive.status()));
                }
            });
            j.list("packages", |j| {
                for package in &self.queue.packages {
                    j.object("", |j| self.write_package(j, package));
                }
            });
            j.list("files", |j| {
                for file in &self.queue.files {
                    j.object("", |j| {
                        j.count("id", file.id);
                        j.text("name", &file.name);
                        j.count("len", file.len);
                        j.yes("here", file.here);
                        j.object("needs", |j| write_needs(j, &file.needs));
                    });
                }
            });
        });
        json.end()
    }

    /// Who shares the queue, if anybody does.
    fn write_group(&self, j: &mut Json) {
        if self.group.others.is_empty() {
            return;
        }
        j.object("group", |j| {
            j.text("me", &hex(&self.group.me));
            // Without that nothing that is shared is begun or changed.
            j.yes("decides", self.group.board.decides());
            if self.group.full.is_some() {
                j.yes("full", true);
            }
            j.list("others", |j| {
                for other in &self.group.others {
                    j.object("", |j| {
                        j.text("id", &hex(&other.id));
                        j.yes("up", self.group.is_present(other));
                        // Home Secure notices later, and can go on without it then.
                        j.yes("linked", other.up);
                        // What it was called when it was last heard from.
                        j.list("names", |j| {
                            other.stations.iter().for_each(|s| j.text("", &s.name));
                        });
                    });
                }
            });
        });
    }

    fn write_station(&self, j: &mut Json, i: usize, status: &Status) {
        let station: &Station = &self.stations[i];
        let can = &station.config.can;
        j.count("no", station.no.into());
        j.text("name", &station.config.name);
        j.text("kind", kind(can.kind));
        j.text("model", &can.model);
        j.list("size", |j| {
            (0..3).for_each(|i| j.number("", can.max[i] - can.min[i]));
        });
        j.list("min", |j| can.min.iter().for_each(|v| j.number("", *v)));
        match can.shape {
            Shape::Square => {}
            Shape::Round(reach) => j.number("round", reach),
            Shape::Belt(clear) => j.number("belt", clear),
        }
        j.yes("levels", station.config.levels);
        if let Some(bed) = station.config.bed {
            j.list("area", |j| bed.iter().for_each(|v| j.number("", *v)));
        }
        j.yes("unchecked", station.config.unchecked);
        if station.config.unmeasured {
            j.yes("unmeasured", true);
        }
        j.count("nozzle", can.nozzle.into());
        j.list("heat", |j| can.heat.iter().for_each(|v| j.number("", *v)));
        j.text("cura", &station.config.cura);
        j.text("slicing", &station.config.slicing);
        j.yes("own", !station.config.settings.is_empty());
        j.number("way", station.config.way);
        j.count("finest", can.finest.into());
        j.yes("resting", station.resting);
        if let Some(loaded) = &station.loaded {
            j.object("loaded", |j| write_material(j, loaded));
        }
        for (name, id) in [("roll", station.roll), ("off", station.off)] {
            if let Some(roll) = id.and_then(|id| self.roll(id)) {
                j.object(name, |j| write_roll(j, roll));
            }
        }
        j.yes("swaps", station.swaps);
        j.yes("hand", station.by_hand);
        if let Some(job) = &station.next {
            j.object("next", |j| self.write_job(j, job, None));
        }
        j.number("rests", station.bed_rests);
        j.object("work", |j| {
            let (is, job) = match station.work {
                Work::Unknown => ("unknown", None),
                Work::Clear => ("clear", None),
                Work::Fetching(job) => {
                    if let Some((got, len)) = self.fetch_stands(i) {
                        j.count("got", got);
                        j.count("len", len);
                    }
                    ("fetching", Some(job))
                }
                Work::SetUp(job) => ("setup", Some(job)),
                Work::Making(job) => ("making", Some(job)),
                Work::Done(job, ended) => {
                    write_ended(j, ended);
                    ("done", Some(job))
                }
            };
            j.text("is", is);
            if let Some(job) = job {
                self.write_job(j, &job, station.guest.as_ref());
            }
        });
        if let Some(guide) = &station.guide {
            j.object("guide", |j| {
                j.text(
                    "step",
                    match guide.step {
                        Step::HeatOld => "heat-old",
                        Step::Unload => "unload",
                        Step::TakeAway => "take-away",
                        Step::HeatNew => "heat-new",
                        Step::PushIn => "push-in",
                        Step::Load => "load",
                        Step::Look => "look",
                    },
                );
                j.number("hot", guide.hot);
                if let Some(to) = &guide.to {
                    j.object("to", |j| write_material(j, to));
                }
                for (name, id) in [("roll", guide.roll), ("old", guide.old)] {
                    if let Some(roll) = id.and_then(|id| self.roll(id)) {
                        j.object(name, |j| write_roll(j, roll));
                    }
                }
                j.yes("spent", guide.spent);
            });
        }
        if let Some((job, material)) = &station.wants {
            j.object("wants", |j| {
                self.write_job(j, job, None);
                j.object("material", |j| write_material(j, material));
                if let Some(file) = self.queue.file(job.file) {
                    j.number("need", file.needs.filament);
                }
                // What is on would do, if there were enough of it.
                j.yes("short", self.is_short(station, job));
            });
        }
        j.object("live", |j| write_live(j, status, self.left_on(station)));
    }

    /// `names`: what it was called, in case the group has taken it out.
    fn write_job(&self, j: &mut Json, job: &Job, names: Option<&Names>) {
        j.count("file", job.file);
        if job.home != HERE && job.home != self.group.me {
            j.text("home", &hex(&job.home));
        }
        let mut names = names.cloned();
        if let Some(package) = self.queue.package_of(job) {
            j.count("package", package.id);
            if let Some(part) = package.parts.get(job.part as usize) {
                j.count("part", part.id);
            }
            names = Some(self.names(job));
        }
        if let Some(names) = names {
            j.text("packageName", &names.package);
            j.text("name", &names.part);
            j.count("seconds", names.seconds);
        }
    }

    fn write_package(&self, j: &mut Json, package: &Package) {
        j.count("id", package.id);
        j.text("name", &package.name);
        j.count("copies", package.copies.into());
        j.whole("rank", package.rank);
        j.count("whole", package.whole().into());
        j.yes("made", package.is_made());
        j.yes("held", package.held);
        // Nobody but this device has it, or nobody knows, or the group has.
        let (home, no) = package.called();
        let home = hex(&self.group.absolute(home));
        j.text("key", &alloc::format!("{home}-{no:010}"));
        j.text(
            "share",
            match package.share {
                Share::Own => "own",
                Share::Given(_) => "given",
                Share::Shared(_) => "group",
            },
        );
        j.list("parts", |j| {
            for (at, part) in package.parts.iter().enumerate() {
                j.object("", |j| self.write_part(j, package, at, part));
            }
        });
    }

    fn write_part(&self, j: &mut Json, package: &Package, at: usize, part: &Part) {
        j.count("id", part.id);
        j.text("name", &part.name);
        j.count("copies", part.copies.into());
        j.count("made", part.made.into());
        j.count("making", part.making.into());
        j.yes("held", part.held);
        j.list("files", |j| part.files.iter().for_each(|f| j.count("", *f)));
        j.object("wish", |j| {
            j.text("kind", &part.wish.kind);
            j.text("colour", &part.wish.colour);
            if let Some(which) = part.wish.station {
                j.text("device", &hex(&self.group.absolute(which.device)));
                j.count("station", which.i.into());
            }
        });
        // Machines of other devices that make it.
        j.list("lent", |j| {
            for (claim, there) in self.elsewhere(package, at) {
                j.object("", |j| {
                    j.text("name", &claim.name);
                    j.yes("up", there);
                });
            }
        });
        match self.best_fit(part) {
            Fit::Ready => j.text("fit", "ready"),
            Fit::Load(material) => {
                j.text("fit", "load");
                j.object("load", |j| write_material(j, &material));
            }
            Fit::Never(why) => {
                j.text("fit", "never");
                j.text(
                    "why",
                    match why {
                        Never::Kind => "kind",
                        Never::Model => "model",
                        Never::Elsewhere => "elsewhere",
                        Never::Size => "size",
                        Never::Nozzle => "nozzle",
                        Never::Layer => "layer",
                        Never::Heat => "heat",
                        Never::Spindle => "spindle",
                        Never::Sliced => "sliced",
                    },
                );
            }
        }
    }
}

fn not_taken(why: NotTaken) -> &'static str {
    match why {
        NotTaken::OutOfOrder => "out of order",
        NotTaken::NoRoom => "no room",
        NotTaken::QueueFull => "queue full",
        NotTaken::GroupFull => "group full",
        NotTaken::CardLost => "no card",
        NotTaken::Incomplete => "incomplete",
    }
}

fn not_set_up(why: NotSetUp) -> &'static str {
    match why {
        NotSetUp::Full => "one more",
        NotSetUp::Busy => "busy",
        NotSetUp::Nothing | NotSetUp::Wrong(_) => "nothing",
        NotSetUp::NoRoom => "queue full",
    }
}

/// What is wrong with a machine's settings, for the app to put into words.
fn write_wrong(wrong: Wrong) -> Vec<u8> {
    let why = match wrong.why {
        Why::Missing => "missing",
        Why::Number => "number",
        Why::Unsupported => "unsupported",
        Why::NoSwitch => "no switch",
        Why::Clash => "clash",
    };
    let mut out = alloc::vec![1];
    for word in [wrong.section, "|", wrong.key, "|", why] {
        out.extend_from_slice(word.as_bytes());
    }
    out
}

fn done(_: ()) -> Answer {
    Ok(Vec::new())
}

fn refused(refusal: Refusal) -> Answer {
    Err(match refusal {
        Refusal::Busy => "busy",
        Refusal::Nothing => "nothing",
        Refusal::NotHomed => "not homed",
        Refusal::Cold => "cold",
        Refusal::TooHot => "too hot",
        Refusal::OutOfBounds => "out of bounds",
        Refusal::CannotDo => "cannot",
        Refusal::Unmeasured => "not measured",
    })
}

fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Printer => "printer",
        Kind::Mill => "mill",
    }
}

fn write_material(j: &mut Json, material: &Material) {
    j.text("kind", &material.kind);
    j.text("colour", &material.colour);
}

fn write_roll(j: &mut Json, roll: &Roll) {
    j.text("id", roll_name(&roll.id));
    write_material(j, &roll.material);
    j.text("name", &roll.name);
    j.number("full", roll.size.full);
    j.number("weight", roll.size.weight);
    if let Some(left) = roll.left {
        j.number("left", left);
    }
}

/// What the app hears when it may not have what it asks for.
pub fn refusal(why: &str) -> Vec<u8> {
    let mut out = alloc::vec![REFUSED];
    out.extend_from_slice(why.as_bytes());
    out
}

fn write_release(j: &mut Json, release: &Release) {
    j.text("name", &release.name);
    j.text("version", &release.version);
    j.count("serial", release.serial);
    j.count("interface", release.interface.into());
    j.text("sha", &hex(&release.sha));
    j.count("len", crate::share::length(&release.pack));
}

fn write_needs(j: &mut Json, needs: &Needs) {
    j.text("kind", kind(needs.kind));
    j.text("model", &needs.model);
    j.list("size", |j| {
        (0..3).for_each(|i| j.number("", needs.max[i] - needs.min[i]));
    });
    j.number("reach", needs.reach);
    j.count("layer", needs.layer.into());
    j.count("nozzle", needs.nozzle.into());
    j.object("material", |j| write_material(j, &needs.material));
    j.number("filament", needs.filament);
    j.count("seconds", needs.seconds);
    j.number("spindle", needs.spindle);
    j.count("tools", needs.tools.into());
}

fn write_ended(j: &mut Json, ended: Ended) {
    match ended {
        Ended::Done => j.text("ended", "done"),
        Ended::Cancelled => j.text("ended", "cancelled"),
        Ended::Failed(trouble, line) => {
            j.text("ended", "failed");
            j.count("line", line);
            j.text(
                "trouble",
                match trouble {
                    Trouble::Unreadable => "unreadable",
                    Trouble::OutOfBounds => "out of bounds",
                    Trouble::NotHomed => "not homed",
                    Trouble::Cold => "cold",
                    Trouble::TooHot => "too hot",
                    Trouble::CannotDo => "cannot",
                    Trouble::NoTouch => "no touch",
                },
            );
        }
    }
}

fn write_live(j: &mut Json, status: &Status, left: Option<f32>) {
    let state = match status.state {
        State::Idle => "idle",
        State::Homing => "homing",
        State::Running => "running",
        State::Pausing => "pausing",
        State::Waiting(_) => "waiting",
        State::Resuming => "resuming",
        State::Cancelling => "cancelling",
        State::Stopped(_) => "stopped",
    };
    j.text("state", state);
    match status.state {
        State::Waiting(reason) => {
            if let Reason::Tool(tool) = reason {
                j.count("tool", tool.into());
            }
            j.text(
                "why",
                match reason {
                    Reason::Asked => "asked",
                    Reason::Program => "program",
                    Reason::Filament => "filament",
                    Reason::RanOut => "ran out",
                    Reason::Stuck => "stuck",
                    Reason::Low => "low",
                    Reason::Tool(_) => "tool",
                },
            );
        }
        State::Stopped(fault) => {
            if let Fault::Heat(which, _) | Fault::Switch(which) = fault {
                j.count("which", which as u32);
            }
            j.text(
                "why",
                match fault {
                    Fault::Pressed => "pressed",
                    Fault::Heat(_, HeatFault::Sensor) => "sensor",
                    Fault::Heat(_, HeatFault::TooHot) => "too hot",
                    Fault::Heat(_, HeatFault::NotHeating) => "not heating",
                    Fault::Heat(_, HeatFault::LosingHeat) => "losing heat",
                    Fault::Switch(_) => "switch",
                    Fault::Motion => "motion",
                },
            );
        }
        _ => {}
    }
    j.yes("job", status.job);
    if status.job {
        j.count("at", status.at);
        j.count("len", status.len);
        j.count("layer", status.layer);
        if let Some(minutes) = status.minutes_left {
            j.count("left", minutes.into());
        }
        j.number("used", status.used);
    }
    if let Some(there) = status.filament {
        j.yes("filament", there);
    }
    if let Some(turns) = status.wheel {
        j.count("wheel", turns);
    }
    if let Some(left) = left {
        j.number("roll", left);
    }
    j.list("heat", |j| {
        status.heat.iter().for_each(|h| j.number("", *h))
    });
    j.list("want", |j| {
        status.heat_target.iter().for_each(|h| j.number("", *h));
    });
    j.yes("heating", status.heating);
    j.number("fan", status.fan);
    j.number("spin", status.spindle);
    j.number("speed", status.speed);
    j.yes("homed", status.homed == [true; 3]);
    j.yes("moving", status.moving);
    j.list("pressed", |j| {
        status
            .pressed
            .iter()
            .for_each(|on| j.count("", u32::from(*on)));
    });
    if status.felt {
        j.yes("felt", true);
    }
    j.list("pos", |j| {
        status.position.iter().for_each(|p| j.number("", *p))
    });
    j.list("zero", |j| {
        status.zero.iter().for_each(|p| j.number("", *p))
    });
    if let Some(bed) = status.bed {
        j.list("bed", |j| bed.iter().for_each(|h| j.number("", *h)));
    }
    if status.turned != 0.0 {
        // In thousandths of a turn.
        j.whole("turned", (status.turned * 1000.0) as i32);
    }
    if let Some(axis) = status.found {
        j.count("found", axis as u32);
    }
    if let Some(which) = status.tuning.iter().position(|tuning| *tuning) {
        j.count("tuning", which as u32);
    }
    if status.tuned != [None; 2] {
        j.list("tuned", |j| {
            for tuned in status.tuned {
                let words = tuned.map(|[p, i, d]| alloc::format!("{p:.3} {i:.3} {d:.3}"));
                j.text("", words.as_deref().unwrap_or(""));
            }
        });
    }
}

fn read_axes(r: &mut In<'_>) -> Option<[bool; 3]> {
    let bits = r.u8()?;
    Some([0, 1, 2].map(|i| bits & (1 << i) != 0))
}

/// `Some(None)` is a mill being told that it is set up.
fn read_command(r: &mut In<'_>) -> Option<Option<Command>> {
    Some(Some(match r.u8()? {
        0 => Command::Pause,
        1 => Command::Resume,
        2 => Command::Cancel,
        3 => Command::Stop,
        4 => Command::Clear,
        5 => Command::Home(read_axes(r)?),
        6 => Command::Jog([r.f32()?, r.f32()?, r.f32()?], r.f32()?),
        7 => Command::Extrude(r.f32()?, r.f32()?),
        8 => Command::Heat(usize::from(r.u8()?), r.f32()?),
        9 => Command::Fan(r.f32()?),
        10 => Command::Speed(r.f32()?),
        11 => Command::Zero(read_axes(r)?),
        12 => Command::TouchOff(r.f32()?),
        13 => return Some(None),
        14 => Command::Nudge(usize::from(r.u8()?), r.f32()?),
        15 => Command::Trim(r.f32()?),
        16 => Command::Level,
        17 => Command::Advance(r.f32()?),
        18 => Command::Turn(usize::from(r.u8()?), r.f32()?, r.f32()?),
        19 => Command::Tune(usize::from(r.u8()?), r.f32()?),
        20 => Command::Find(usize::from(r.u8()?), r.f32()?, r.f32()?),
        _ => return None,
    }))
}
