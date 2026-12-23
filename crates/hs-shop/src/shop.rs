// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Can, File, Fit, Guide, Job, Material, Never, Package, Queue, Scanner, Step, fit};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Command, Ended, Kind, Refusal, State, Status};

/// A machine, however it is reached.
pub trait Drive {
    /// How it stands.
    fn status(&self) -> Status;
    /// Asks something of it.
    fn command(&mut self, command: Command) -> Result<(), Refusal>;
    /// Where in its job the next bytes it needs are, and how many it takes.
    fn wants(&self) -> Option<(u32, usize)>;
    /// Gives it bytes of its job. Returns how many it took.
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize;
}

/// Where the files are.
pub trait Files {
    /// Makes room for a file of `len` bytes. False if there is none.
    fn create(&mut self, id: u32, len: u32) -> bool;
    /// Writes bytes at a place. False if that failed.
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool;
    /// Reads bytes from a place. Returns how many it read: none for an error.
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize;
    /// Forgets a file.
    fn remove(&mut self, id: u32);
    /// The files there are, whole: their numbers and lengths. Only asked of files
    /// that last, after a restart.
    fn list(&self) -> Vec<(u32, u32)> {
        Vec::new()
    }
    /// How long they last.
    fn keeps(&self) -> Keeps {
        Keeps::ForNow
    }
}

/// How long files last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeps {
    /// Until the device restarts: they are in memory.
    ForNow,
    /// For good: they are on a card.
    Lasting,
    /// They were on a card, which failed or was taken out. Nothing can be done
    /// with them until the device restarts.
    Lost,
}

/// Files on a card, or in memory if there is none.
#[derive(Clone, Debug)]
pub enum Store<C> {
    /// There is a card.
    Card(C),
    /// There is none.
    Memory(Memory),
}

impl<C: Files> Store<C> {
    fn files(&mut self) -> &mut dyn Files {
        match self {
            Self::Card(card) => card,
            Self::Memory(memory) => memory,
        }
    }
}

impl<C: Files> Files for Store<C> {
    fn create(&mut self, id: u32, len: u32) -> bool {
        self.files().create(id, len)
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        self.files().write(id, at, bytes)
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        self.files().read(id, at, out)
    }
    fn remove(&mut self, id: u32) {
        self.files().remove(id);
    }
    fn list(&self) -> Vec<(u32, u32)> {
        match self {
            Self::Card(card) => card.list(),
            Self::Memory(memory) => memory.list(),
        }
    }
    fn keeps(&self) -> Keeps {
        match self {
            Self::Card(card) => card.keeps(),
            Self::Memory(memory) => memory.keeps(),
        }
    }
}

/// Why a file or a package was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// It is not the piece that comes next, or of no file on its way in.
    OutOfOrder,
    /// The file does not fit any more.
    NoRoom,
    /// There is more in the queue than can be kept.
    QueueFull,
    /// The card with the files is gone.
    CardLost,
    /// The package makes no sense, or its files are not here.
    Incomplete,
}

/// Files in memory, for as long as the device is on.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    files: Vec<(u32, Vec<u8>)>,
    room: usize,
}

impl Memory {
    /// Room for `bytes` of files.
    pub fn new(bytes: usize) -> Self {
        Self {
            files: Vec::new(),
            room: bytes,
        }
    }
}

impl Files for Memory {
    fn create(&mut self, id: u32, len: u32) -> bool {
        let mut bytes = Vec::new();
        if len as usize > self.room || bytes.try_reserve_exact(len as usize).is_err() {
            return false;
        }
        self.room -= len as usize;
        bytes.resize(len as usize, 0);
        self.files.push((id, bytes));
        true
    }

    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        let at = at as usize;
        self.files
            .iter_mut()
            .find(|file| file.0 == id)
            .and_then(|file| file.1.get_mut(at..at.checked_add(bytes.len())?))
            .map(|place| place.copy_from_slice(bytes))
            .is_some()
    }

    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        let Some(bytes) = self
            .files
            .iter()
            .find(|file| file.0 == id)
            .and_then(|file| file.1.get(at as usize..))
        else {
            return 0;
        };
        let count = bytes.len().min(out.len());
        out[..count].copy_from_slice(&bytes[..count]);
        count
    }

    fn remove(&mut self, id: u32) {
        if let Some(place) = self.files.iter().position(|file| file.0 == id) {
            self.room += self.files.swap_remove(place).1.len();
        }
    }
}

/// What a machine is, as the shop needs to know it.
#[derive(Clone, Debug, PartialEq)]
pub struct StationConfig {
    /// What people call it.
    pub name: String,
    /// What it can do.
    pub can: Can,
    /// Cura's name for it, for the app to slice models with: `creality_ender3`,
    /// or `custom` for one that Cura does not know. Nothing for none.
    pub cura: String,
    /// How far filament goes from where it is pushed in to the nozzle, in
    /// millimetres.
    pub way: f32,
}

/// What a machine's bed or table is taken up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    /// Nobody knows: it has just been switched on.
    Unknown,
    /// Nothing: it can start something.
    Clear,
    /// A mill waiting for a person to clamp the stock and set the zero.
    SetUp(Job),
    /// This is being made.
    Making(Job),
    /// This is done, one way or another, and has to come off.
    Done(Job, Ended),
}

/// A machine in the shop.
#[derive(Clone, Debug)]
pub struct Station {
    /// What it is.
    pub config: StationConfig,
    /// What is loaded, if anything.
    pub loaded: Option<Material>,
    /// What it is taken up with.
    pub work: Work,
    /// The change of material under way.
    pub guide: Option<Guide>,
    /// What it would need loaded to go on with the queue.
    pub wants: Option<(Job, Material)>,
    /// Not to be given anything to do.
    pub resting: bool,
}

/// A file on its way in.
#[derive(Clone, Debug)]
struct Upload {
    id: u32,
    name: String,
    len: u32,
    got: u32,
    scanner: Scanner,
}

/// The most files that can be on their way in at once.
const UPLOADS: usize = 4;
/// How much less than all that can be kept the queue may take before it takes in
/// nothing more: room for what changes about the machines and what is there.
const SPARE: usize = 1500;
/// Packages taken away that can still be had back.
const REMOVED: usize = 3;

/// Finds a file of the slicer by its name.
pub type Slicer = fn(&str) -> Option<&'static [u8]>;

/// Machines, files and what there is to make.
#[derive(Debug)]
pub struct Shop<F> {
    /// The machines.
    pub stations: Vec<Station>,
    /// What there is to make.
    pub queue: Queue,
    pub(crate) files: F,
    /// How long the files lasted when last looked at.
    keeps: Keeps,
    /// The queue from before the restart, if its files are on a card that is
    /// not in: see [`Self::restore_bytes`].
    pub(crate) away: Option<Queue>,
    /// How many bytes [`Self::to_bytes`] may give.
    most: usize,
    /// Gives a file of the slicer by its name. See [`Self::set_slicer`].
    pub(crate) slicer: Option<Slicer>,
    uploads: Vec<Upload>,
    /// Finished files not in a package yet.
    loose: Vec<u32>,
    pub(crate) removed: Vec<(usize, Package)>,
    /// Goes up whenever anything but the machines' live state changes.
    pub(crate) revision: u32,
    pub(crate) said: Vec<u32>,
    pub(crate) next_event: usize,
    pub(crate) now: u32,
}

impl<F: Files> Shop<F> {
    /// Gives the app a slicer, so that it takes models as well as G-code. The
    /// app asks for its files by name, as `hs_slicer::part` has them.
    pub fn set_slicer(&mut self, slicer: Slicer) {
        self.slicer = Some(slicer);
    }

    /// How much can be kept, if not without end: from then on [`Self::to_bytes`]
    /// gives no more, and what would make it more is refused.
    pub fn set_most_kept(&mut self, bytes: usize) {
        self.most = bytes;
    }

    /// Whether `more` bytes can still be kept.
    pub(crate) fn has_room(&self, more: usize) -> bool {
        self.most == usize::MAX || self.to_bytes().len() + more + SPARE <= self.most
    }

    /// A shop with these machines and nothing to do.
    pub fn new(stations: Vec<StationConfig>, files: F) -> Self {
        let count = stations.len();
        Self {
            stations: stations
                .into_iter()
                .map(|config| Station {
                    config,
                    loaded: None,
                    work: Work::Unknown,
                    guide: None,
                    wants: None,
                    resting: false,
                })
                .collect(),
            queue: Queue::default(),
            keeps: files.keeps(),
            files,
            away: None,
            most: usize::MAX,
            slicer: None,
            uploads: Vec::new(),
            loose: Vec::new(),
            removed: Vec::new(),
            revision: 1,
            said: alloc::vec![0; count],
            next_event: 0,
            now: 0,
        }
    }

    pub(crate) fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Goes up whenever there is something new to keep: see
    /// [`Self::to_bytes`].
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Whether a machine is at work, so that a restart would do harm.
    pub fn is_busy(&self) -> bool {
        self.stations
            .iter()
            .any(|s| matches!(s.work, Work::Making(_)) || s.guide.is_some())
    }

    // ---- Files ----

    /// Starts taking a file in.
    pub fn begin_file(&mut self, name: &str, len: u32) -> Result<u32, NotTaken> {
        if len == 0 {
            return Err(NotTaken::Incomplete);
        }
        // What is kept about a file is less than this and its name.
        if !self.has_room(150 + name.len()) {
            return Err(NotTaken::QueueFull);
        }
        if self.uploads.len() == UPLOADS {
            // Whoever sent the oldest has most likely gone away.
            let old = self.uploads.remove(0);
            self.files.remove(old.id);
        }
        let id = self.queue.new_id();
        if !self.files.create(id, len) {
            return Err(self.no_room());
        }
        self.uploads.push(Upload {
            id,
            name: name.into(),
            len,
            got: 0,
            scanner: Scanner::new(),
        });
        Ok(id)
    }

    /// Why the files took no more.
    fn no_room(&self) -> NotTaken {
        match self.files.keeps() {
            Keeps::Lost => NotTaken::CardLost,
            _ => NotTaken::NoRoom,
        }
    }

    /// Takes the next piece of a file. Pieces come in order. If there is no room
    /// for it, what there was of the file is gone.
    pub fn piece(&mut self, id: u32, at: u32, bytes: &[u8]) -> Result<(), NotTaken> {
        let Some(place) = self.uploads.iter().position(|u| u.id == id) else {
            return Err(NotTaken::OutOfOrder);
        };
        let upload = &mut self.uploads[place];
        let end = at.checked_add(bytes.len() as u32);
        if at != upload.got || end.is_none_or(|end| end > upload.len) {
            return Err(NotTaken::OutOfOrder);
        }
        if !self.files.write(id, at, bytes) {
            self.uploads.remove(place);
            self.files.remove(id);
            return Err(self.no_room());
        }
        upload.scanner.feed(bytes);
        upload.got += bytes.len() as u32;
        Ok(())
    }

    /// A file is all there: finds out what it needs. `None` if it is not.
    pub fn end_file(&mut self, id: u32) -> Option<&File> {
        let place = self
            .uploads
            .iter()
            .position(|u| u.id == id && u.got == u.len)?;
        let upload = self.uploads.remove(place);
        self.loose.push(id);
        self.queue.files.push(File {
            id,
            name: upload.name,
            len: upload.len,
            needs: upload.scanner.finish(),
        });
        self.changed();
        self.queue.files.last()
    }

    /// Forgets files nothing uses.
    pub(crate) fn tidy(&mut self) {
        let Self {
            loose,
            removed,
            stations,
            ..
        } = self;
        let gone = self.queue.tidy(|id| {
            loose.contains(&id)
                || removed
                    .iter()
                    .any(|(_, p)| p.parts.iter().any(|part| part.files.contains(&id)))
                || stations.iter().any(|s| match s.work {
                    Work::SetUp(job) | Work::Making(job) | Work::Done(job, _) => job.file == id,
                    Work::Unknown | Work::Clear => false,
                })
        });
        for id in gone {
            self.files.remove(id);
        }
    }

    // ---- Packages ----

    /// Puts a package at the end of the queue. Its parts' files have to be
    /// here. The numbers in it are given here.
    pub fn add(&mut self, mut package: Package) -> Result<u32, NotTaken> {
        let known = |id: &u32| self.queue.file(*id).is_some();
        let sound = package.copies > 0
            && !package.parts.is_empty()
            && package
                .parts
                .iter()
                .all(|p| p.copies > 0 && !p.files.is_empty() && p.files.iter().all(known));
        if !sound {
            return Err(NotTaken::Incomplete);
        }
        if !self.has_room(package.kept()) {
            return Err(NotTaken::QueueFull);
        }
        package.id = self.queue.new_id();
        for part in &mut package.parts {
            part.id = self.queue.new_id();
            (part.made, part.making, part.held) = (0, 0, false);
            self.loose.retain(|id| !part.files.contains(id));
        }
        let id = package.id;
        self.queue.packages.push(package);
        self.changed();
        Ok(id)
    }

    /// Takes a package out of the queue; [`Self::restore`] has it back.
    pub fn remove(&mut self, id: u32) -> bool {
        if !self.queue.can_remove(id) {
            return false;
        }
        if let Some(place) = self.queue.packages.iter().position(|p| p.id == id) {
            if self.removed.len() == REMOVED {
                self.removed.remove(0);
            }
            let package = self.queue.packages.remove(place);
            self.removed.push((place, package));
        }
        self.tidy();
        self.changed();
        true
    }

    /// Puts back a package taken out a moment ago.
    pub fn restore(&mut self, id: u32) -> bool {
        let Some(place) = self.removed.iter().position(|(_, p)| p.id == id) else {
            return false;
        };
        let (at, package) = self.removed.remove(place);
        let at = at.min(self.queue.packages.len());
        self.queue.packages.insert(at, package);
        self.changed();
        true
    }

    // ---- Machines ----

    /// Whether a machine could make a part, and from which of its files.
    fn fit_part(&self, station: usize, part: &crate::Part) -> (Fit, u32) {
        let s = &self.stations[station];
        let mut best = (Fit::Never(Never::Kind), 0);
        for file in part.files.iter().filter_map(|id| self.queue.file(*id)) {
            let fit = fit(
                &file.needs,
                &part.wish,
                station as u8,
                &s.config.can,
                s.loaded.as_ref(),
            );
            let rank = |fit: &Fit| match fit {
                Fit::Ready => 3,
                Fit::Load(_) => 2,
                // The nearest miss says most.
                Fit::Never(Never::Kind) => 0,
                Fit::Never(_) => 1,
            };
            if best.1 == 0 || rank(&fit) > rank(&best.0) {
                best = (fit, file.id);
            }
        }
        best
    }

    /// Whether any machine could make a part, by the best of them.
    pub fn best_fit(&self, part: &crate::Part) -> Fit {
        let mut best = Fit::Never(Never::Kind);
        for i in 0..self.stations.len() {
            match (self.fit_part(i, part).0, &best) {
                (Fit::Ready, _) => return Fit::Ready,
                (fit @ Fit::Load(_), Fit::Never(_)) => best = fit,
                (fit @ Fit::Never(_), Fit::Never(Never::Kind)) => best = fit,
                _ => {}
            }
        }
        best
    }

    /// Goes on with everything: gives machines the bytes they need, notices
    /// when they are done, and gives them more to do. Call it often, with the
    /// time in milliseconds, which may wrap round. `drives` are the machines, in
    /// the order of [`Self::stations`].
    pub fn tick(&mut self, now: u32, drives: &mut [&mut dyn Drive]) {
        self.now = now;
        let keeps = self.files.keeps();
        if core::mem::replace(&mut self.keeps, keeps) != keeps {
            self.changed();
        }
        for (i, drive) in drives.iter_mut().enumerate().take(self.stations.len()) {
            self.serve(i, *drive);
        }
        for i in 0..drives.len().min(self.stations.len()) {
            self.give_work(i, drives);
        }
    }

    fn serve(&mut self, i: usize, drive: &mut dyn Drive) {
        let station = &mut self.stations[i];
        if let Work::Making(job) = station.work {
            let mut bytes = [0; 1024];
            for _ in 0..8 {
                let Some((at, room)) = drive.wants() else {
                    break;
                };
                let room = room.min(bytes.len());
                let count = self.files.read(job.file, at, &mut bytes[..room]);
                if count == 0 {
                    // The file is gone or cannot be read. Nothing sensible can
                    // follow.
                    let _ = drive.command(Command::Cancel);
                    break;
                }
                if drive.feed(at, &bytes[..count]) == 0 {
                    break;
                }
            }
            let status = drive.status();
            if let Some(ended) = status.ended.filter(|_| !status.job) {
                self.stations[i].work = Work::Done(job, ended);
                self.changed();
            }
        }
        let station = &mut self.stations[i];
        if let Some(guide) = &mut station.guide {
            if !matches!(drive.status().state, State::Idle | State::Waiting(_)) {
                // It stopped or was sent on.
                if guide.is_out() {
                    station.loaded = None;
                }
                station.guide = None;
                self.changed();
            } else if guide.go_on(station.config.way, drive) {
                if guide.step == Step::TakeAway {
                    station.loaded = None;
                }
                self.changed();
            }
        }
    }

    fn is_free(&self, i: usize, drive: &dyn Drive) -> bool {
        let station = &self.stations[i];
        let status = drive.status();
        station.work == Work::Clear
            && !station.resting
            && station.guide.is_none()
            && status.state == State::Idle
            && !status.moving
    }

    /// Whether nobody has to change the material of machine `i` for a part:
    /// another machine has the right one on, or is about to, or asks already.
    fn is_seen_to(&self, i: usize, package: &Package, part: &crate::Part) -> bool {
        let left = part.copies.saturating_mul(package.copies) - part.made - part.making;
        let mut asking = 0;
        for (j, other) in self.stations.iter().enumerate().filter(|(j, _)| *j != i) {
            if self.fit_part(j, part).0 == Fit::Ready && !other.resting {
                return true;
            }
            let changing = other.guide.as_ref().is_some_and(|guide| {
                let to = guide.to.as_ref();
                part.files
                    .iter()
                    .filter_map(|id| self.queue.file(*id))
                    .any(|file| {
                        fit(&file.needs, &part.wish, j as u8, &other.config.can, to) == Fit::Ready
                    })
            });
            let asks = other
                .wants
                .as_ref()
                .is_some_and(|(job, _)| job.part == part.id);
            asking += u16::from(changing || asks);
        }
        asking >= left
    }

    fn give_work(&mut self, i: usize, drives: &mut [&mut dyn Drive]) {
        let mut wants = None;
        let mut job = None;
        if self.keeps != Keeps::Lost && self.is_free(i, &*drives[i]) {
            for (package, part) in self.queue.open() {
                let (fit, file) = self.fit_part(i, part);
                let this = Job {
                    package: package.id,
                    part: part.id,
                    file,
                };
                match fit {
                    Fit::Ready => {
                        job = Some(this);
                        break;
                    }
                    Fit::Load(material)
                        if wants.is_none() && !self.is_seen_to(i, package, part) =>
                    {
                        wants = Some((this, material));
                    }
                    _ => {}
                }
            }
        }
        if let Some(job) = job {
            wants = None;
            if self.stations[i].config.can.kind == Kind::Mill {
                self.stations[i].work = Work::SetUp(job);
            } else if !self.start(i, job, drives[i]) {
                return;
            }
            if let Some(part) = self.queue.part(&job) {
                part.making += 1;
            }
            self.changed();
        }
        if self.stations[i].wants != wants {
            self.stations[i].wants = wants;
            self.changed();
        }
    }

    fn start(&mut self, i: usize, job: Job, drive: &mut dyn Drive) -> bool {
        let Some(file) = self.queue.file(job.file) else {
            return false;
        };
        if drive.command(Command::Start(file.len)).is_err() {
            return false;
        }
        self.stations[i].work = Work::Making(job);
        true
    }

    /// The stock is clamped and the zero is set: off it goes.
    pub fn set_up(&mut self, i: usize, drive: &mut dyn Drive) -> Result<(), Refusal> {
        let Some(Work::SetUp(job)) = self.stations.get(i).map(|s| s.work) else {
            return Err(Refusal::Nothing);
        };
        if drive.status().homed != [true; 3] {
            return Err(Refusal::NotHomed);
        }
        if !self.start(i, job, drive) {
            return Err(Refusal::Busy);
        }
        self.changed();
        Ok(())
    }

    /// The bed is clear again. `good` says whether what was on it came out well;
    /// if not, it is made again, after a person has let it go if something
    /// was wrong.
    pub fn clear(&mut self, i: usize, good: bool) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        let ended = match station.work {
            Work::Unknown => None,
            Work::Done(job, ended) => Some((job, ended == Ended::Done)),
            Work::SetUp(job) => Some((job, false)),
            Work::Clear | Work::Making(_) => return false,
        };
        station.work = Work::Clear;
        if let Some((job, done)) = ended
            && let Some(part) = self.queue.part(&job)
        {
            part.making = part.making.saturating_sub(1);
            if good && done {
                part.made += 1;
            } else if !done {
                part.held = true;
            }
        }
        self.tidy();
        self.changed();
        true
    }

    /// Starts walking a person through loading `to`, or only unloading.
    pub fn change_material(
        &mut self,
        i: usize,
        to: Option<Material>,
        drive: &mut dyn Drive,
    ) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        if station.guide.is_some() || station.config.can.kind != Kind::Printer {
            return false;
        }
        station.guide = Guide::new(station.loaded.as_ref(), to, station.config.way, drive);
        let started = station.guide.is_some();
        self.changed();
        started
    }

    /// A person has done their part of the change.
    pub fn guide_done(&mut self, i: usize, drive: &mut dyn Drive) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        let Some(guide) = station.guide.as_mut().filter(|g| g.waits()) else {
            return false;
        };
        if guide.done(drive) {
            station.loaded = guide.to.take();
            station.guide = None;
            // A job that waited for this goes on.
            if station.loaded.is_some() && matches!(drive.status().state, State::Waiting(_)) {
                let _ = drive.command(Command::Resume);
            }
        }
        self.changed();
        true
    }

    /// The new material does not come out clean yet.
    pub fn guide_more(&mut self, i: usize) -> bool {
        let Some(guide) = self.stations.get_mut(i).and_then(|s| s.guide.as_mut()) else {
            return false;
        };
        guide.more();
        self.changed();
        true
    }

    /// Leaves a change of material where it is.
    pub fn guide_stop(&mut self, i: usize, drive: &mut dyn Drive) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        let Some(guide) = station.guide.take() else {
            return false;
        };
        guide.leave(drive);
        if guide.is_out() {
            station.loaded = None;
        }
        self.changed();
        true
    }
}
