// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::group::{Candidate, Group, Outcome, Seat};
use crate::{
    Can, File, Fit, Guide, HERE, Job, Material, Names, Naming, Never, Package, Queue, Scanner,
    Shape, Shared, Step, Which, fit,
};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Command, Ended, Kind, Refusal, Settings, State, Status, Wrong};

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
    /// Makes it another machine. False if it cannot be, or not now.
    fn set_up(&mut self, _settings: &Settings) -> bool {
        false
    }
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
    /// Whether it can measure how uneven its bed is.
    pub levels: bool,
    /// How wide and deep its bed is, in millimetres, if the machine gets further.
    pub bed: Option<[f32; 2]>,
    /// Somebody has to try it first, so it gets nothing to make.
    pub unchecked: bool,
    /// Somebody is still going to measure how far something of it moves, so it cannot
    /// change its material by itself either.
    pub unmeasured: bool,
    /// How its models are sliced, for the app: what a person changed of Cura's
    /// own settings for it. The shop only keeps it.
    pub slicing: String,
    /// What the machine is, as [`Settings`] reads it. Nothing for one that was
    /// built in.
    pub settings: String,
}

/// The longest settings of a machine, and the longest slicing profile, in bytes.
pub const LONGEST: usize = 3000;
/// The thinnest layer a printer is trusted with, in micrometres.
const FINEST: u16 = 80;

impl StationConfig {
    /// A machine that a person describes: its name, its model in the slicer's
    /// words, Cura's name for it, its slicing profile and its settings.
    pub fn read(
        name: String,
        model: String,
        cura: String,
        slicing: String,
        settings: String,
    ) -> Result<(Self, Settings), Wrong> {
        let read = Settings::read(&settings)?;
        let limits = &read.profile.engine.limits;
        let can = Can {
            kind: read.profile.kind,
            model,
            min: limits.min,
            max: limits.max,
            shape: match (limits.round, read.profile.belt) {
                (_, Some(clear)) => Shape::Belt(clear),
                (Some(round), _) => Shape::Round(round.reach),
                _ => Shape::Square,
            },
            finest: FINEST,
            nozzle: (read.nozzle * 1000.0) as u16,
            heat: read.profile.heaters.map(|h| h.map_or(0.0, |h| h.max_temp)),
            spindle: read.profile.spindle,
        };
        let config = Self {
            name,
            can,
            cura,
            way: read.path,
            levels: read.profile.probe.is_some() && read.profile.bed.is_some(),
            bed: read.bed,
            unchecked: read.unchecked,
            unmeasured: read.unmeasured,
            slicing,
            settings,
        };
        Ok((config, read))
    }
}

/// Why a machine was not added or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSetUp {
    /// This device drives as many as it can.
    Full,
    /// Not while the machine is doing something.
    Busy,
    /// There is no such machine, or no such thing can be done to it.
    Nothing,
    /// There is too much in the queue for its settings to be kept as well.
    NoRoom,
    /// Its settings make no sense.
    Wrong(Wrong),
}

/// What a machine's bed or table is taken up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    /// Nobody knows: it has just been switched on.
    Unknown,
    /// Nothing: it can start something.
    Clear,
    /// The file for this is on its way from another device.
    Fetching(Job),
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
    /// What it makes is called, if it makes it for another device.
    pub guest: Option<Names>,
    pub(crate) seat: Seat,
    /// Not to be given anything to do.
    pub resting: bool,
    /// Whether whatever drives it knows its settings.
    pub(crate) installed: bool,
}

impl Station {
    pub(crate) fn new(config: StationConfig) -> Self {
        Self {
            installed: config.settings.is_empty(),
            config,
            loaded: None,
            work: Work::Unknown,
            guide: None,
            wants: None,
            guest: None,
            seat: Seat::default(),
            resting: false,
        }
    }
}

/// A machine, as far as it matters for who makes what: one of this device's or of
/// another's.
pub(crate) struct View<'a> {
    pub(crate) which: Which,
    pub(crate) can: &'a Can,
    pub(crate) loaded: Option<&'a Material>,
    pub(crate) resting: bool,
    /// The material being put on.
    pub(crate) changing: Option<&'a Material>,
    /// The part of this queue that it asks for material for.
    pub(crate) asks: Option<u32>,
}

impl View<'_> {
    /// Whether it could make a part from a file, with this loaded.
    fn fit(&self, file: &File, part: &crate::Part, loaded: Option<&Material>) -> Fit {
        if let Some(only) = &file.only
            && !only.contains(&self.which)
        {
            return Fit::Never(Never::Sliced);
        }
        fit(&file.needs, &part.wish, self.which, self.can, loaded)
    }
}

/// A file on its way in.
#[derive(Debug)]
pub(crate) struct Upload {
    pub(crate) id: u32,
    name: String,
    pub(crate) len: u32,
    pub(crate) got: u32,
    only: Option<Vec<Which>>,
    scanner: Scanner,
    /// Finds out its name, or it has one: it comes from another device.
    naming: Option<Box<dyn Naming>>,
    shared: Option<Shared>,
}

/// The most files that can be on their way in at once.
const UPLOADS: usize = 4;
/// How much less than all that can be kept the queue may take before it takes in
/// nothing more: room for what changes about the machines and what is there.
const SPARE: usize = 1500;
/// Barcodes remembered.
const CODES: usize = 60;
/// Packages taken away that can still be had back.
const REMOVED: usize = 3;

/// Finds a file of the slicer by its name.
pub type Slicer = fn(&str) -> Option<&'static [u8]>;

/// Starts finding out what devices are to call a file, given 32 random bytes and the
/// file's length.
pub type NameFile = fn([u8; 32], u32) -> Box<dyn Naming>;

/// Fills bytes at random.
pub type Random = fn(&mut [u8]);

/// Machines, files and what there is to make.
#[derive(Debug)]
pub struct Shop<F> {
    /// The machines.
    pub stations: Vec<Station>,
    /// What there is to make.
    pub queue: Queue,
    pub(crate) files: F,
    /// How long the files lasted when last looked at.
    pub(crate) keeps: Keeps,
    /// The queue from before the restart, if its files are on a card that is
    /// not in: see [`Self::restore_bytes`].
    pub(crate) away: Option<Queue>,
    /// How many bytes [`Self::to_bytes`] may give.
    most: usize,
    /// Gives a file of the slicer by its name. See [`Self::set_slicer`].
    pub(crate) slicer: Option<Slicer>,
    /// See [`Self::set_naming`].
    naming: Option<(NameFile, Random)>,
    pub(crate) uploads: Vec<Upload>,
    /// Finished files not in a package yet.
    pub(crate) loose: Vec<u32>,
    pub(crate) removed: Vec<(usize, Package)>,
    /// The most machines this device can drive.
    pub(crate) most_machines: usize,
    /// Barcodes of spools that a person has said what they are, the oldest first.
    pub(crate) codes: Vec<(u64, Material)>,
    /// Goes up whenever anything but the machines' live state changes.
    pub(crate) revision: u32,
    pub(crate) said: Vec<u32>,
    pub(crate) next_event: usize,
    pub(crate) now: u32,
    /// The other devices with which it shares the queue.
    pub(crate) group: Group,
}

impl<F: Files> Shop<F> {
    /// Gives the app a slicer, so that it takes models as well as G-code. The
    /// app asks for its files by name, as `hs_slicer::part` has them.
    pub fn set_slicer(&mut self, slicer: Slicer) {
        self.slicer = Some(slicer);
    }

    /// Lets other devices have files that are added here, and so make what is in the
    /// queue: how to find out what to call one, and where random bytes come from.
    pub fn set_naming(&mut self, naming: NameFile, random: Random) {
        self.naming = Some((naming, random));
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

    /// How many machines this device can drive: no more than that can be added.
    /// Without it, no more than it was made with.
    pub fn set_most_machines(&mut self, count: usize) {
        self.most_machines = count.min(32);
    }

    /// A shop with these machines and nothing to do.
    pub fn new(stations: Vec<StationConfig>, files: F) -> Self {
        let count = stations.len();
        Self {
            most_machines: count,
            codes: Vec::new(),
            stations: stations.into_iter().map(Station::new).collect(),
            queue: Queue::default(),
            keeps: files.keeps(),
            files,
            away: None,
            most: usize::MAX,
            slicer: None,
            naming: None,
            uploads: Vec::new(),
            loose: Vec::new(),
            removed: Vec::new(),
            revision: 1,
            said: alloc::vec![0; count],
            next_event: 0,
            now: 0,
            group: Group::default(),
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

    /// Starts taking a file in. `only`: the machines it was sliced for.
    pub fn begin_file(
        &mut self,
        name: &str,
        len: u32,
        only: Option<Vec<Which>>,
    ) -> Result<u32, NotTaken> {
        let naming = self.naming.map(|(name, random)| {
            let mut key = [0; 32];
            random(&mut key);
            name(key, len)
        });
        self.take_in(name, len, only, naming, None)
    }

    pub(crate) fn take_in(
        &mut self,
        name: &str,
        len: u32,
        only: Option<Vec<Which>>,
        naming: Option<Box<dyn Naming>>,
        shared: Option<Shared>,
    ) -> Result<u32, NotTaken> {
        if len == 0 {
            return Err(NotTaken::Incomplete);
        }
        // What is kept about a file is less than this and its name.
        let only_bytes = only.as_ref().map_or(0, |only| 9 * only.len());
        if !self.has_room(230 + name.len() + only_bytes) {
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
            only,
            scanner: Scanner::new(),
            naming,
            shared,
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
        if let Some(naming) = &mut upload.naming {
            naming.feed(bytes);
        }
        upload.got += bytes.len() as u32;
        Ok(())
    }

    /// Takes a file in from the start again. Whether it can.
    pub(crate) fn start_over(&mut self, id: u32) -> bool {
        let Some(upload) = self.uploads.iter_mut().find(|u| u.id == id) else {
            return false;
        };
        (upload.got, upload.scanner) = (0, Scanner::new());
        self.files.remove(id);
        self.files.create(id, upload.len)
    }

    /// What devices call the files that were added here and are still of use. Others
    /// keep copies of them.
    pub fn own_files(&self) -> impl Iterator<Item = &Shared> {
        let own = self.queue.files.iter().filter(|file| file.from.is_none());
        own.filter_map(|file| file.shared.as_ref())
    }

    /// Reads bytes of a file for another device, which asks for it by the start of
    /// what devices call it ([`Shared`]). The key to it, and how many bytes.
    pub fn give(&mut self, id: &[u8; 32], at: u32, out: &mut [u8]) -> Option<([u8; 32], usize)> {
        let (file, shared) = self.queue.files.iter().find_map(|file| {
            let shared = file.shared.filter(|shared| shared[..32] == *id)?;
            Some((file.id, shared))
        })?;
        let key = shared[32..64].try_into().expect("32 bytes");
        Some((key, self.files.read(file, at, out)))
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
            only: upload.only,
            from: None,
            shared: upload.naming.map(Naming::finish).or(upload.shared),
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
            group,
            ..
        } = self;
        let gone = self.queue.tidy(|id| {
            loose.contains(&id)
                || group.copy == Some(id)
                || group.lent.iter().any(|lent| lent.job.file == id)
                || removed
                    .iter()
                    .any(|(_, p)| p.parts.iter().any(|part| part.files.contains(&id)))
                || stations.iter().any(|s| match s.work {
                    Work::Fetching(job)
                    | Work::SetUp(job)
                    | Work::Making(job)
                    | Work::Done(job, _) => job.file == id,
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
        package.rank = self.rank_at(true);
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

    /// Every machine that counts for this queue: this device's, and what is known
    /// of the others'. `present`: only of devices that are there.
    fn views(&self, present: bool) -> impl Iterator<Item = View<'_>> {
        let ours = self.stations.iter().enumerate().map(|(i, s)| View {
            which: Which::here(i),
            can: &s.config.can,
            loaded: s.loaded.as_ref(),
            resting: s.resting || s.config.unchecked,
            changing: s.guide.as_ref().and_then(|guide| guide.to.as_ref()),
            asks: s
                .wants
                .as_ref()
                .filter(|(job, _)| job.home == HERE)
                .map(|(job, _)| job.part),
        });
        ours.chain(self.group.views(present))
    }

    /// Whether a machine could make a part, and from which of its files.
    fn fit_part(&self, view: &View<'_>, part: &crate::Part) -> (Fit, u32) {
        let mut best = (Fit::Never(Never::Kind), 0);
        for file in part.files.iter().filter_map(|id| self.queue.file(*id)) {
            let fit = view.fit(file, part, view.loaded);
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
        for view in self.views(false) {
            match (self.fit_part(&view, part).0, &best) {
                (Fit::Ready, _) => return Fit::Ready,
                (fit @ Fit::Load(_), Fit::Never(_)) => best = fit,
                (fit @ Fit::Never(_), Fit::Never(Never::Kind)) => best = fit,
                _ => {}
            }
        }
        best
    }

    /// What there is in this queue for a machine: the first part that it can make
    /// as it is, or else the first that it could with other material, unless
    /// another machine sees to that.
    pub(crate) fn candidate(&self, view: &View<'_>) -> Option<Candidate> {
        let mut wants = None;
        for (package, part) in self.queue.open() {
            let (fit, file) = self.fit_part(view, part);
            let this = |fit| {
                let file = self.queue.file(file)?;
                Some(Candidate {
                    rank: package.rank,
                    fit,
                    job: Job {
                        home: HERE,
                        token: 0,
                        package: package.id,
                        part: part.id,
                        file: file.id,
                    },
                    len: file.len,
                    file_name: file.name.clone(),
                    shared: file.shared,
                    names: Names {
                        package: package.name.clone(),
                        part: part.name.clone(),
                        seconds: file.needs.seconds,
                    },
                })
            };
            match fit {
                Fit::Ready => return this(fit),
                Fit::Load(_) if wants.is_none() && !self.is_seen_to(view.which, package, part) => {
                    wants = this(fit);
                }
                _ => {}
            }
        }
        wants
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
            self.install(i, *drive);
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
                // A belt carries away what it made and has room for the next.
                // What went wrong a person has to look at.
                if ended == Ended::Done && self.sweep(i, drive) {
                    self.clear(i, true);
                }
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

    /// Tells whatever drives a machine what it is, if it does not know yet.
    fn install(&mut self, i: usize, drive: &mut dyn Drive) {
        let station = &mut self.stations[i];
        if !station.installed
            && let Ok(settings) = Settings::read(&station.config.settings)
            && drive.set_up(&settings)
        {
            station.installed = true;
        }
    }

    /// Adds a machine, or changes one if `i` is its number. Says its number.
    pub fn set_up_machine(
        &mut self,
        i: Option<usize>,
        (config, settings): (StationConfig, Settings),
        drives: &mut [&mut dyn Drive],
    ) -> Result<usize, NotSetUp> {
        let i = i.unwrap_or(self.stations.len());
        let new = i == self.stations.len();
        if new && (i >= self.most_machines || i >= drives.len()) {
            return Err(NotSetUp::Full);
        }
        let before = match self.stations.get(i) {
            Some(station) if station.config.settings.is_empty() => return Err(NotSetUp::Nothing),
            Some(station) => {
                let config = &station.config;
                config.settings.len() + config.slicing.len() + config.name.len()
            }
            None if new => 0,
            None => return Err(NotSetUp::Nothing),
        };
        let now = config.settings.len() + config.slicing.len() + config.name.len();
        if !self.has_room((now + 100).saturating_sub(before)) {
            return Err(NotSetUp::NoRoom);
        }
        // Its name and how things are sliced for it can change at any time.
        if new || self.stations[i].config.settings != config.settings {
            if !new && self.is_at_work(i, &*drives[i]) {
                return Err(NotSetUp::Busy);
            }
            if !drives[i].set_up(&settings) {
                return Err(NotSetUp::Busy);
            }
        }
        if new {
            let mut station = Station::new(config);
            station.installed = true;
            self.stations.push(station);
        } else {
            self.stations[i].config = config;
            self.stations[i].installed = true;
        }
        self.changed();
        Ok(i)
    }

    /// Whether something would be disturbed if a machine's settings changed.
    fn is_at_work(&self, i: usize, drive: &dyn Drive) -> bool {
        let station = &self.stations[i];
        let status = drive.status();
        matches!(station.work, Work::Making(_) | Work::SetUp(_))
            || station.guide.is_some()
            || !matches!(status.state, State::Idle | State::Stopped(_))
            || status.moving
    }

    /// Takes a machine away. Those after it move up by one number.
    pub fn remove_machine(
        &mut self,
        i: usize,
        drives: &mut [&mut dyn Drive],
    ) -> Result<(), NotSetUp> {
        match self.stations.get(i) {
            Some(station) if !station.config.settings.is_empty() => {}
            _ => return Err(NotSetUp::Nothing),
        }
        // The others change places, so they have to be at rest too.
        if (i..self.stations.len()).any(|k| self.is_at_work(k, &*drives[k])) {
            return Err(NotSetUp::Busy);
        }
        if let Work::Fetching(job) = self.stations[i].work {
            self.give_back(i, job);
        }
        let _ = self.clear(i, false);
        self.stations.remove(i);
        for station in &mut self.stations[i..] {
            station.installed = false;
        }
        let packages = self.queue.packages.iter_mut();
        for part in packages.flat_map(|package| &mut package.parts) {
            part.wish.station = part.wish.station.and_then(|one| one.without(i));
        }
        for file in &mut self.queue.files {
            if let Some(only) = &mut file.only {
                *only = only.iter().filter_map(|one| one.without(i)).collect();
            }
        }
        // What is on its way in may be meant for machines by their old numbers.
        for upload in self.uploads.drain(..) {
            self.files.remove(upload.id);
        }
        self.changed();
        Ok(())
    }

    /// What a person has said that a spool with this barcode is.
    pub fn code(&self, code: u64) -> Option<&Material> {
        let known = self.codes.iter().find(|(known, _)| *known == code);
        known.map(|(_, material)| material)
    }

    /// Remembers what a spool with this barcode is, for the next one.
    pub fn learn_code(&mut self, code: u64, material: Material) {
        self.codes.retain(|(known, _)| *known != code);
        if self.codes.len() == CODES {
            self.codes.remove(0);
        }
        if self.has_room(30 + material.kind.len()) {
            self.codes.push((code, material));
        }
        self.changed();
    }

    fn is_free(&self, i: usize, drive: &dyn Drive) -> bool {
        let station = &self.stations[i];
        let status = drive.status();
        station.work == Work::Clear
            && station.installed
            && !station.resting
            && !station.config.unchecked
            && station.guide.is_none()
            && status.state == State::Idle
            && !status.moving
    }

    /// Whether nobody has to change the material of a machine for a part:
    /// another machine has the right one on, or is about to, or asks already.
    fn is_seen_to(&self, which: Which, package: &Package, part: &crate::Part) -> bool {
        let left = part.copies.saturating_mul(package.copies) - part.made - part.making;
        let mut asking = 0;
        for other in self.views(true).filter(|other| other.which != which) {
            if self.fit_part(&other, part).0 == Fit::Ready && !other.resting {
                return true;
            }
            let changing = other.changing.is_some_and(|to| {
                part.files
                    .iter()
                    .filter_map(|id| self.queue.file(*id))
                    .any(|file| other.fit(file, part, Some(to)) == Fit::Ready)
            });
            asking += u16::from(changing || other.asks == Some(part.id));
        }
        asking >= left
    }

    /// Gives a machine that has nothing to do the first thing in the order of all
    /// the queues that it can make.
    fn give_work(&mut self, i: usize, drives: &mut [&mut dyn Drive]) {
        // The file for something of another's queue is here.
        if let Work::Fetching(job) = self.stations[i].work
            && !self.stations[i].seat.is_fetching()
        {
            self.begin(i, job, drives[i]);
            return;
        }
        let free = self.is_free(i, &*drives[i]);
        self.stations[i].seat.free = free && self.keeps != Keeps::Lost;
        let mut wants = None;
        if self.stations[i].seat.free && self.stations[i].seat.taking.is_none() {
            // What is more urgent may be with a device that has not said so yet.
            if self.is_waiting_for_offers(i) {
                return;
            }
            let ours = View {
                which: Which::here(i),
                can: &self.stations[i].config.can,
                loaded: self.stations[i].loaded.as_ref(),
                resting: false,
                changing: None,
                asks: None,
            };
            let ours = self.candidate(&ours);
            let theirs = self.stations[i].seat.offers.iter();
            let me = |job: &Job| self.group.absolute(job.home);
            let best = ours
                .iter()
                .chain(theirs.filter_map(|offer| offer.what.as_ref()))
                .min_by_key(|what| (what.fit != Fit::Ready, what.rank, me(&what.job)))
                .cloned();
            match best {
                Some(what) if what.fit != Fit::Ready => {
                    if let Fit::Load(material) = what.fit {
                        wants = Some((what.job, material));
                    }
                }
                Some(what) if what.job.home == HERE => {
                    if !self.begin(i, what.job, drives[i]) {
                        return;
                    }
                    if let Some(part) = self.queue.part(&what.job) {
                        part.making += 1;
                    }
                }
                Some(what) => self.take(i, what),
                None => {}
            }
        }
        if self.stations[i].wants != wants {
            self.stations[i].wants = wants;
            self.changed();
        }
    }

    /// Starts on something whose file is here, or has a mill set up for it.
    fn begin(&mut self, i: usize, job: Job, drive: &mut dyn Drive) -> bool {
        if self.stations[i].config.can.kind == Kind::Mill {
            self.stations[i].work = Work::SetUp(job);
        } else if !self.start(i, job, drive) {
            return false;
        }
        self.changed();
        true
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

    /// Has a belt carry away what is on it. Whether it does.
    pub(crate) fn sweep(&self, i: usize, drive: &mut dyn Drive) -> bool {
        match self.stations[i].config.can.shape {
            Shape::Belt(clear) => drive.command(Command::Advance(clear)).is_ok(),
            _ => false,
        }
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
            Work::Clear | Work::Fetching(_) | Work::Making(_) => return false,
        };
        (station.work, station.guest) = (Work::Clear, None);
        if let Some((job, done)) = ended {
            let outcome = match (good, done) {
                (true, true) => Outcome::Made,
                (false, true) => Outcome::Again,
                (_, false) => Outcome::Held,
            };
            self.settle(&job, outcome);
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
