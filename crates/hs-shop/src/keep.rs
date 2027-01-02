// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shop's memory across restarts, as bytes: `State` in `proto/shop.proto`.

use crate::agree::{Outcome, Place, Sheet, What};
use crate::share::COPY;
use crate::shop::{AS_PRINTED, Files, Keeps, PARKS, Work};
use crate::slicer::{Release, Role};
use crate::trail::is_trail;
use crate::{
    By, File, HERE, Holds, Job, Key, Learned, Material, Member, Names, Package, Part, Queue, Roll,
    RollId, Sees, Share, Shared, Shop, Sight, Size, Spot, Station, StationConfig, wire,
};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::Ended;
use hs_see::Map;
use hs_wire::{self as w, Message};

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
                // What is another group's is asked for again.
                let sheets = sheets.iter().filter(|(_, sheet)| sheet.origin.is_none());
                given.extend(sheets.map(|(key, sheet)| (*key, sheet.clone())));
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
            packages.flat_map(Package::files).any(|used| used == id)
        };
        let (files, others): (Vec<&File>, _) = queue.files.iter().partition(|f| used(f.id, true));
        let others = others
            .into_iter()
            .filter(|file| file.own && file.here && used(file.id, false));
        mine.extend(others.filter_map(|file| Some((file.id, file.shared?))));
        let state = w::State {
            next_id: self.queue.next_id,
            next_machine: self.next_no.into(),
            files: files.into_iter().map(from_file).collect(),
            packages: own.into_iter().map(from_package).collect(),
            mine: mine
                .iter()
                .map(|(file, shared)| w::Mine {
                    file: *file,
                    shared: shared.into(),
                })
                .collect(),
            given: given
                .iter()
                .map(|(key, sheet)| w::Given {
                    key: Some(wire::from_key(*key)),
                    sheet: Some(sheet.to_wire()),
                })
                .collect(),
            machines: self.stations.iter().map(from_station).collect(),
            barcodes: self
                .codes
                .iter()
                .map(|(code, material, size)| w::Barcode {
                    code: *code,
                    material: Some(wire::from_material(material)),
                    size: Some(wire::from_size(*size)),
                })
                .collect(),
            owed: self
                .group
                .board
                .owed()
                .map(|(key, part, token, outcome)| w::Owed {
                    part: Some(w::OfPart {
                        package: Some(wire::from_key(key)),
                        part: part.into(),
                    }),
                    token,
                    outcome: outcome.to_wire(),
                })
                .collect(),
            rolls: self.rolls.iter().map(wire::from_roll).collect(),
            label: self.label.map(|[width, height]| w::Label {
                width: width.into(),
                height: height.into(),
            }),
            // One that is not here is asked for anew.
            release: self
                .releases_kept()
                .find(|release| release.role == Role::Prints)
                .map(Release::to_wire),
            others: self
                .releases_kept()
                .filter(|release| release.role != Role::Prints)
                .map(Release::to_wire)
                .collect(),
            screen_locked: self.screen_locked,
            tongue: (!self.tongue.is_empty()).then(|| w::Tongue {
                code: self.tongue.clone(),
                seen: self.tongue_seen,
            }),
            lapses: self.lapses.list.map(Vec::from).unwrap_or_default(),
            through: self.through.as_ref().map(|through| w::Through {
                camera: through.camera.to_vec(),
                name: through.name.clone(),
            }),
        };
        state.to_delimited()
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
        // Reading goes deep into the stack: what is done after it takes nothing meanwhile.
        match read_all(bytes) {
            Some(kept) => self.go_on_from(kept),
            None => false,
        }
    }

    #[inline(never)]
    fn go_on_from(&mut self, kept: Box<Kept>) -> bool {
        let kept = *kept;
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
            package
                .book
                .take_if(|book| !files.iter().any(|file| file.id == *book));
        }
        self.queue.packages.retain(|p| !p.parts.is_empty());
        self.codes = kept.codes;
        self.rolls = kept.rolls;
        self.label = kept.label;
        self.screen_locked = kept.screen_locked;
        (self.tongue, self.tongue_seen) = kept.tongue;
        if kept.through.is_some() {
            self.look_through(kept.through);
        }
        for release in kept.releases {
            self.restore_release(release);
        }
        if let Some(list) = kept.lapses {
            self.restore_lapses(list, &there);
        }
        for (key, sheet) in given {
            self.group.board.given.insert(key, sheet);
            self.refresh(key);
        }
        for (key, part, token, outcome) in kept.owed {
            let what = What::End(token, outcome);
            self.group.board.add(Place::Part(key, part), what);
        }
        for (i, kept) in kept.stations.into_iter().enumerate() {
            if let Some(config) = kept.config
                && i == self.stations.len()
                && i < self.most_machines
            {
                self.stations.push(Station::new(kept.no, config));
            }
            let Some(station) = self.stations.get_mut(i) else {
                break;
            };
            station.no = kept.no;
            let known = |id: &RollId| self.rolls.iter().any(|roll| roll.id == *id);
            // What it has may be more, or less, by now.
            let places: Vec<_> = station.spots.iter().map(Spot::place).collect();
            station.spots = kept.spots;
            let says = station.config.reach.is_some();
            if !says || station.spots.is_empty() {
                station.have(&places);
            }
            for spot in &mut station.spots {
                spot.roll = spot.roll.filter(known).filter(|_| spot.loaded.is_some());
            }
            (station.off, station.swaps) = (kept.off.filter(known), kept.swaps);
            (station.bed_rests, station.by_hand) = (kept.bed_rests, kept.by_hand);
            station.films = kept.films;
            station.parks = kept.parks;
            station.macros.restore(&kept.variables);
            station.sights.all = kept.sights;
            station.config.can.eyes = station.sights.eyes();
            station.resting = kept.resting;
            let Some((job, ended, guest)) = kept.on_bed else {
                continue;
            };
            // A printer that keeps its own firmware goes on while this device is off, and can
            // be asked what has become of it.
            let goes_on = station.config.reach.is_some() && ended == Ended::Cancelled;
            let work = match goes_on {
                true => Work::Making(job),
                false => Work::Done(job, ended),
            };
            if job.home != HERE {
                (station.work, station.guest) = (work, Some(guest));
            } else if let Some(part) = self.queue.part(&job) {
                part.take(job.set);
                station.work = work;
            } else {
                continue;
            }
            if ended == Ended::Cancelled && !goes_on {
                self.restore_place(i, &job, &there);
            }
        }
        self.tidy();
        for (id, _) in there {
            // What nobody needs of what is the group's is only known once that is.
            let mine = self.mine.iter().any(|(mine, _)| *mine == id);
            let known = mine
                || self.lapses.knows(id)
                || self.tapes.iter().any(|tape| tape.reels.contains(&id))
                || self.queue.file(id).is_some()
                || (is_trail(id) && self.stations.iter().any(|s| s.trail.is_some()));
            if id & COPY == 0 && !known {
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

/// What is kept of a machine.
struct OfStation {
    no: u8,
    /// Of one that was built in, only how it stands.
    config: Option<StationConfig>,
    spots: Vec<Spot>,
    resting: bool,
    on_bed: Option<(Job, Ended, Names)>,
    off: Option<RollId>,
    swaps: bool,
    bed_rests: f32,
    by_hand: bool,
    films: bool,
    parks: f32,
    variables: String,
    sights: [Option<Sight>; 2],
}

struct Kept {
    next_no: u8,
    queue: Queue,
    mine: Vec<(u32, Shared)>,
    given: Vec<(Key, Sheet)>,
    stations: Vec<OfStation>,
    codes: Vec<(u64, Material, Size)>,
    owed: Vec<(Key, u16, u32, Outcome)>,
    rolls: Vec<Roll>,
    label: Option<[u8; 2]>,
    releases: Vec<Release>,
    screen_locked: bool,
    tongue: (String, bool),
    lapses: Option<Shared>,
    through: Option<(Member, String)>,
}

fn from_file(file: &File) -> w::File {
    w::File {
        id: file.id,
        name: wire::cut(&file.name),
        len: file.len,
        needs: Some(wire::from_needs(&file.needs)),
        only: wire::from_only(file.only.as_ref()),
        shared: file.shared.map(Vec::from).unwrap_or_default(),
        like: Vec::new(),
    }
}

fn file(file: w::File) -> Option<File> {
    Some(File {
        id: file.id,
        name: wire::short(file.name)?,
        len: file.len,
        needs: wire::needs(file.needs?)?,
        only: wire::only(file.only.as_ref())?,
        like: Vec::new(),
        own: true,
        here: true,
        shared: match &file.shared[..] {
            [] => None,
            shared => Some(wire::shared(shared)?),
        },
    })
}

fn from_package(package: &Package) -> w::Package {
    let parts = package.parts.iter().map(|part| w::Part {
        id: part.id,
        name: wire::cut(&part.name),
        copies: part.copies.into(),
        made: part.made.into(),
        held: part.held,
        wish: Some(wire::from_wish(&part.wish)),
        files: part.files.clone(),
        sets: wire::from_counts(&part.sets),
        pieces: wire::from_pieces(&part.pieces),
    });
    w::Package {
        id: package.id,
        name: wire::cut(&package.name),
        copies: package.copies.into(),
        held: package.held,
        rank: package.rank,
        parts: parts.collect(),
        book: package.book.unwrap_or(0),
    }
}

/// A package as it is kept, or as the app adds one.
pub(crate) fn package(from: w::Package) -> Option<Package> {
    Some(Package {
        id: from.id,
        name: wire::short(from.name)?,
        copies: wire::u16_of(from.copies),
        held: from.held,
        rank: from.rank,
        parts: wire::all(from.parts, |part| {
            Some(Part {
                id: part.id,
                name: wire::short(part.name)?,
                copies: wire::u16_of(part.copies),
                made: wire::u16_of(part.made),
                making: 0,
                away: 0,
                held: part.held,
                wish: wire::wish(part.wish.unwrap_or_default())?,
                files: part.files,
                sets: wire::counts(&part.sets),
                taking: Vec::new(),
                pieces: wire::pieces(part.pieces)?,
            })
        })?,
        share: Share::Own,
        book: (from.book > 0).then_some(from.book),
        origin: None,
    })
}

fn from_station(station: &Station) -> w::KeptMachine {
    let config = &station.config;
    let on_bed = match station.work {
        // A file that was on its way starts again, with whoever has it.
        Work::Unknown | Work::Clear | Work::Fetching(_) => None,
        // Whatever was being made is not any more.
        Work::SetUp(job) | Work::Making(job) => Some((job, false)),
        Work::Done(job, ended) => Some((job, ended == Ended::Done)),
    };
    w::KeptMachine {
        number: station.no.into(),
        set_up: (!config.settings.is_empty()).then(|| w::SetUp {
            machine: None,
            name: wire::cut(&config.name),
            model: wire::cut(&config.can.model),
            cura: wire::cut(&config.cura),
            slicing: config.slicing.clone(),
            settings: (&*config.settings).into(),
            ..w::SetUp::default()
        }),
        loaded: station.loaded().map(wire::from_material),
        resting: station.resting,
        on_bed: on_bed.map(|(job, done)| {
            let names = station.guest.clone().unwrap_or_default();
            w::OnBed {
                home: wire::from_home(job.home),
                token: job.token,
                package: job.package,
                part: job.part,
                file: job.file,
                done,
                package_name: wire::cut(&names.package),
                part_name: wire::cut(&names.part),
                seconds: names.seconds,
                set: job.set.into(),
                sets: names.sets.into(),
            }
        }),
        // One that is halfway on is not on.
        roll: wire::from_roll_id(station.roll()),
        spots: match station.spots.len() {
            1 if station.config.reach.is_none() => Vec::new(),
            _ => station.spots.iter().map(from_spot).collect(),
        },
        off: wire::from_roll_id(station.off),
        swaps: station.swaps,
        bed_rests: Some(station.bed_rests),
        by_hand: station.by_hand,
        films: station.films,
        parks: Some(station.parks),
        variables: match station.macros.kept() {
            none if none == "{}" => String::new(),
            kept => kept,
        },
        sights: station
            .sights
            .all
            .iter()
            .enumerate()
            .filter_map(from_sight)
            .collect(),
    }
}

fn from_spot(spot: &Spot) -> w::KeptSpot {
    w::KeptSpot {
        name: wire::cut(&spot.name),
        at: spot.at.into(),
        alone: spot.alone,
        loaded: spot.loaded.as_ref().map(wire::from_material),
        roll: wire::from_roll_id(spot.roll),
        heard: match &spot.heard {
            Holds::This(material) => Some(wire::from_material(material)),
            Holds::Unsaid | Holds::Nothing => None,
        },
    }
}

fn spot(kept: w::KeptSpot) -> Option<Spot> {
    let material = |of: Option<w::Material>| match of {
        None => Some(None),
        Some(of) => wire::material(of).map(Some),
    };
    Some(Spot {
        name: wire::short(kept.name)?,
        at: u8::try_from(kept.at).ok()?,
        alone: kept.alone,
        loaded: material(kept.loaded)?,
        roll: crate::roll_id(&kept.roll),
        heard: material(kept.heard)?.map_or(Holds::Unsaid, Holds::This),
    })
}

fn from_sight((eye, sight): (usize, &Option<Sight>)) -> Option<w::KeptSight> {
    let sight = sight.as_ref()?;
    Some(w::KeptSight {
        eye: eye as u32,
        is: Some(match &sight.by {
            By::Usb => w::Through::default(),
            By::Device(camera, name) => w::Through {
                camera: camera.to_vec(),
                name: name.clone(),
            },
        }),
        learned: sight.learned.map(|learned| w::Learned {
            map: learned.map.of.concat(),
            width: learned.size[0].into(),
            height: learned.size[1].into(),
            at: learned.at.into(),
            dot: learned.dot.into(),
            off: learned.off,
            turns: learned.turns,
            rough: learned.rough,
        }),
    })
}

fn sights(kept: Vec<w::KeptSight>) -> Option<[Option<Sight>; 2]> {
    let mut all = [None, None];
    for kept in kept {
        let is = kept.is.unwrap_or_default();
        let by = match is.camera.is_empty() {
            true => By::Usb,
            false => {
                let (camera, name) = wire::through(is)?;
                By::Device(camera, name)
            }
        };
        let learned = kept.learned.map(|from| {
            let [a, b, c, d] = wire::numbers(&from.map);
            Learned {
                map: Map {
                    of: [[a, b], [c, d]],
                },
                size: [from.width, from.height].map(wire::u16_of),
                at: wire::numbers(&from.at),
                dot: wire::numbers(&from.dot),
                off: from.off,
                turns: from.turns,
                rough: from.rough,
            }
        });
        // A device of a later version may have more of them.
        if let Some(place) = all.get_mut(kept.eye as usize) {
            *place = Some(Sight {
                by,
                learned: learned.filter(crate::sight::sound),
                sees: Sees::Begins,
            });
        }
    }
    Some(all)
}

fn station(kept: w::KeptMachine) -> Option<OfStation> {
    let config = match kept.set_up {
        None => None,
        Some(it) => {
            Some(StationConfig::read(it.name, it.model, it.cura, it.slicing, it.settings).ok()?)
        }
    };
    let on_bed = match kept.on_bed {
        None => None,
        Some(on) => {
            let job = Job {
                home: wire::home(&on.home)?,
                token: on.token,
                package: on.package,
                part: on.part,
                set: wire::u16_of(on.set),
                file: on.file,
            };
            let ended = match on.done {
                true => Ended::Done,
                false => Ended::Cancelled,
            };
            let names = Names {
                package: on.package_name,
                part: on.part_name,
                seconds: on.seconds,
                set: job.set,
                sets: wire::u16_of(on.sets),
            };
            Some((job, ended, names))
        }
    };
    Some(OfStation {
        no: u8::try_from(kept.number).ok()?,
        config,
        spots: match kept.spots.is_empty() {
            false => wire::all(kept.spots, spot)?,
            true => {
                let only = w::KeptSpot {
                    loaded: kept.loaded,
                    roll: kept.roll,
                    ..w::KeptSpot::default()
                };
                [spot(only)?].into()
            }
        },
        resting: kept.resting,
        on_bed,
        off: crate::roll_id(&kept.off),
        swaps: kept.swaps,
        bed_rests: kept.bed_rests.unwrap_or(AS_PRINTED),
        parks: kept.parks.unwrap_or(PARKS),
        by_hand: kept.by_hand,
        films: kept.films,
        variables: kept.variables,
        sights: sights(kept.sights)?,
    })
}

#[inline(never)]
fn read_all(bytes: &[u8]) -> Option<Box<Kept>> {
    w::State::decode_delimited(bytes)
        .and_then(read)
        .map(Box::new)
}

fn read(state: w::State) -> Option<Kept> {
    let stations = wire::all(state.machines, station)?;
    let last = stations.iter().map(|station| station.no.saturating_add(1));
    let next_no = last.fold(u8::try_from(state.next_machine).ok()?, u8::max);
    Some(Kept {
        next_no,
        queue: Queue {
            files: wire::all(state.files, file)?,
            packages: wire::all(state.packages, package)?,
            next_id: state.next_id,
        },
        mine: wire::all(state.mine, |mine| {
            Some((mine.file, wire::shared(&mine.shared)?))
        })?,
        given: wire::all(state.given, |given| {
            Some((wire::key(&given.key?)?, Sheet::from_wire(&given.sheet?)?))
        })?,
        stations,
        codes: wire::all(state.barcodes, |it| {
            let material = wire::material(it.material.unwrap_or_default())?;
            Some((it.code, material, wire::size(it.size)))
        })?,
        owed: wire::all(state.owed, |owed| {
            let part = owed.part?;
            let at = u16::try_from(part.part).ok()?;
            let outcome = Outcome::from_wire(owed.outcome);
            Some((wire::key(&part.package?)?, at, owed.token, outcome))
        })?,
        rolls: wire::all(state.rolls, wire::roll)?,
        label: state.label.map(|label| {
            let (width, height) = (label.width, label.height);
            [width, height].map(wire::u8_of)
        }),
        releases: state
            .release
            .iter()
            .chain(&state.others)
            .filter_map(Release::from_wire)
            .collect(),
        screen_locked: state.screen_locked,
        tongue: state
            .tongue
            .map(|it| (it.code, it.seen))
            .unwrap_or_default(),
        lapses: wire::shared(&state.lapses),
        through: state.through.and_then(wire::through),
    })
}
