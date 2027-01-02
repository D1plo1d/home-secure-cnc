// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::agree::{Outcome, What};
use crate::group::{Group, Seat};
use crate::keep::Away;
use crate::line::Order;
use crate::rolls::END;
use crate::share::key_of;
use crate::slicer::{Beside, Giving, Held, Role, Slicer};
use crate::stock::Stock;
use crate::{
    Beyond, Can, File, Fit, Guide, HERE, Job, Key, Material, Names, Naming, Never, NewRoll, Ons,
    Package, Queue, Reach, Roll, RollId, Scanner, Shape, Share, Shared, Size, Spot, SpotPlace,
    Step, Want, Which, fit,
};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use hs_boards::Wiring;
use hs_cnc::{
    Answer, Ask, BED, Bed, Command, Ended, Extra, FEEDS, Kind, NOZZLE, Place, Profile, Reason,
    Refusal, Rule, SCREWS, Settings, Shaken, State, Status, What as Is, Wrong, extra_sections,
    setting,
};
use hs_macro::{Finding, Macros, PaletteWants, While};
use hs_shake::Finder;

/// [`Station::bed_rests`] until somebody chooses: hotter than any bed, so as hot as the print had it.
pub const AS_PRINTED: f32 = 1000.0;
/// [`Station::parks`] until somebody chooses: a nozzle is soft enough for a while after that.
pub const PARKS: f32 = 30.0;

/// What gives off fumes that a filter should take out of the air, by Prusa's list.
const FUMES: [&str; 7] = ["ASA", "PC", "ABS", "HIPS", "PP", "FLEX", "TPU"];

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
    /// Where its job could go on from after a restart: `hs_cnc::Controller::place`.
    fn place(&self) -> Option<Place> {
        None
    }
    /// Goes back to there: `hs_cnc::Controller::return_to`. `heights`: how high its bed is where it was measured, for
    /// `Controller::bed_heights`.
    fn return_to(&mut self, _place: &Place, _heights: &[f32]) -> Result<(), Refusal> {
        Err(Refusal::CannotDo)
    }
    /// Takes its nozzle off the print, if it is still at least so many °C:
    /// `hs_cnc::Controller::put_aside`.
    fn put_aside(&mut self, _place: &Place, _heights: &[f32], _warm: f32) -> Result<(), Refusal> {
        Err(Refusal::CannotDo)
    }
    /// How high its bed is where it was measured, if that is another than the one that is known:
    /// `hs_cnc::Controller::bed_measured`.
    fn bed_measured(&self, _known: Option<u16>, _take: &mut dyn FnMut(u16, &Bed, &[f32])) {}
    /// What it has to know of a macro before its job can go on: `hs_cnc::Controller::asks`.
    fn asks(&self) -> Option<Ask> {
        None
    }
    /// Tells it: `hs_cnc::Controller::answer`.
    fn answer(&mut self, _id: u32, _answer: Answer<'_>) {}
    /// Makes it another machine, some of which may be wired to boards of its own. False if it
    /// cannot be, or not now.
    fn set_up(&mut self, _settings: &Settings, _wiring: Wiring) -> bool {
        false
    }
    /// What one of its boards has not got that it would need: a pin, or something that its
    /// Klipper does not know how to do.
    fn lacks(&self) -> Option<&str> {
        None
    }
    /// Hands over what an accelerometer has measured since it was last asked:
    /// `hs_boards::Boards::shake`.
    fn shaken(&mut self, _tell: &mut dyn FnMut(&Shaken)) {}
    /// Hands over what a Palette 2 on its USB port has said since it was last asked. `fast`: bits a second.
    fn palette_says(&mut self, _fast: u32, _hear: &mut dyn FnMut(&[u8])) {}
    /// Tells that a line.
    fn tell_palette(&mut self, _line: &str) {}
    /// What a coil has said that finds out where a nozzle is: `hs_boards::Boards::coil`.
    fn coil(&mut self) -> Option<Vec<i32>> {
        None
    }
    /// What the tag of the spool says that is in front of its reader, if that is not what is known:
    /// `hs_boards::Boards::tag`.
    fn tag(&self, _known: &mut Option<hs_boards::Tag>) {}
    /// So many grams of the one with that number are gone, all in all: `hs_boards::Boards::is_used`.
    fn tag_used(&mut self, _uid: [u8; 8], _grams: f32) {}
    /// What there is at its front, if its own mainboard has a screen: `hs_boards::Boards::front`.
    fn front(&self) -> Option<hs_boards::Front> {
        None
    }
    /// Draws this there: `hs_boards::Boards::draw`.
    fn draw(&mut self, _strokes: Vec<hs_boards::Stroke>, _begun: u32, _light: bool) {}
    /// Which firmware of a board of Prusa's is to be made out, if one asks for that:
    /// `hs_boards::Boards::wants`.
    fn wants_print(&self) -> Option<hs_boards::Salt> {
        None
    }
    /// What has come of that, or that the firmware is not here.
    fn made_out(&mut self, _salt: hs_boards::Salt, _print: Option<hs_boards::Print>) {}
    /// Makes it a printer that keeps its own firmware, or tells it that this one is to be
    /// found elsewhere now. False if it can be no such thing.
    fn reach(&mut self, _to: &Reach) -> bool {
        false
    }
    /// What its next job is called, and how much filament that takes, in millimetres.
    fn called(&mut self, _name: &str, _filament: f32) {}
    /// This device was off and does not know what has become of the job of that name and
    /// length, in bytes. The printer has gone on without it.
    fn find_again(&mut self, _len: u32) {}
    /// How it stands with one that keeps its own firmware, if it is.
    fn beyond(&self) -> Option<&Beyond> {
        None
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
    /// Sees to it that what is written of a file so far outlasts a power cut, but for what is
    /// less than 4080 bytes. False if that failed.
    fn save(&mut self, _id: u32) -> bool {
        true
    }
    /// The files that were being written when the power went, and how much there is of each.
    fn cut(&self) -> Vec<(u32, u32)> {
        Vec::new()
    }
    /// Has one of those be like any other, until the next restart. False if there is none.
    fn rescue(&mut self, _id: u32) -> bool {
        false
    }
    /// Reads from a file that a computer has put on the card, in a directory of its root.
    /// Returns how many bytes: none if there is no such file.
    fn read_beside(&mut self, _directory: &str, _name: &str, _at: u32, _out: &mut [u8]) -> usize {
        0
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
    fn save(&mut self, id: u32) -> bool {
        self.files().save(id)
    }
    fn cut(&self) -> Vec<(u32, u32)> {
        match self {
            Self::Card(card) => card.cut(),
            Self::Memory(memory) => memory.cut(),
        }
    }
    fn rescue(&mut self, id: u32) -> bool {
        self.files().rescue(id)
    }
    fn read_beside(&mut self, directory: &str, name: &str, at: u32, out: &mut [u8]) -> usize {
        self.files().read_beside(directory, name, at, out)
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
    /// There is more in the group's queue than its devices can keep.
    GroupFull,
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
    /// Its laser, if it has one.
    pub laser: Option<hs_cnc::Laser>,
    /// A motor turns its needle.
    pub turns: bool,
    /// For each axis that has no switch, whether a person pushes it to its high end.
    pub corner: [Option<bool>; 3],
    /// Klipper's word for how it moves, if its bed is not simply a box for it.
    pub moves: String,
    /// Whether it can measure how uneven its bed is.
    pub levels: bool,
    /// How wide and deep its bed is, in millimetres, if the machine gets further.
    pub bed: Option<[f32; 2]>,
    /// Somebody has to try it first, so it gets nothing to make.
    pub unchecked: bool,
    /// Somebody is still going to measure how far something of it moves, so it cannot
    /// change its material by itself either.
    pub unmeasured: bool,
    /// Fans, lights and the like that not every machine has.
    pub things: Vec<Thing>,
    /// What it calls the boards that it has of its own.
    pub boards: Vec<String>,
    /// What the screws of its bed are called, and how far one goes in a turn, in millimetres:
    /// down if it is less than nothing.
    pub screws: (Vec<String>, f32),
    /// It keeps its own firmware, and is reached like this.
    pub reach: Option<Reach>,
    /// Where its filament comes from, if there is more than one place. One that keeps its own
    /// firmware says so itself.
    pub places: Vec<SpotPlace>,
    /// Those are print heads, each with a heater and a motor of its own, and not places in a
    /// changer.
    pub heads: bool,
    /// How its models are sliced, for the app: what a person changed of Cura's
    /// own settings for it. The shop only keeps it.
    pub slicing: String,
    /// What the machine is, as [`Settings`] reads it. Nothing for one that was
    /// built in. Its macros are read from there when they are called.
    pub settings: Arc<str>,
}

/// How much of finding out what suits a machine's head is done at once: a few milliseconds.
const FINDS: u32 = 12;

/// What a part's file is called for a Palette 2, if it is for one: the app has taken the end off.
fn for_palette(part: &crate::Part) -> Option<String> {
    let is = part.name.ends_with(".mcf");
    is.then(|| format!("{}.gcode", part.name.replace(' ', "_")))
}

/// The longest slicing profile, in bytes.
pub const LONGEST: usize = 3000;
/// The longest settings of a machine, with its macros.
pub const LONGEST_SETTINGS: usize = 100_000;
/// A device that moves a machine itself cannot speak for another.
const NO_RELAY: Wrong = Wrong {
    section: "relay",
    key: "speaks",
    why: hs_cnc::Why::Unsupported,
};
/// The thinnest layer a printer is trusted with, in micrometres.
const FINEST: u16 = 80;

/// For each axis that has no switch, whether a person pushes it to its high end.
pub fn corner(profile: &hs_cnc::Profile) -> [Option<bool>; 3] {
    let by_hand = profile.by_hand();
    [0, 1, 2].map(|i| by_hand[i].then_some(profile.home[i].at_max))
}

impl StationConfig {
    /// A machine that a person describes: its name, its model in the slicer's
    /// words, Cura's name for it, its slicing profile and its settings.
    pub fn read(
        name: String,
        model: String,
        cura: String,
        slicing: String,
        settings: String,
    ) -> Result<Self, Wrong> {
        if crate::reach::is(&settings) {
            return crate::reach::read(name, model, cura, slicing, settings, FINEST);
        }
        let mut room = Box::new(None);
        let (read, wiring) = Wiring::read(&settings, &mut room)?;
        let limits = &read.profile.engine.limits;
        let heads = read.profile.feeders.iter().flatten().count().max(1);
        // How many filaments a changer has, by the macros that everything calls for them.
        let slots = (0..FEEDS).take_while(|i| read.names.has(format!("T{i}").as_bytes()));
        let slots = slots.count();
        // The macros of several heads have the same names as those of a changer.
        let is_changer = slots > heads;
        let can = Can {
            tools: read.profile.tools,
            model,
            min: limits.min,
            max: limits.max,
            shape: match (limits.round, read.profile.belt) {
                (_, Some(clear)) => Shape::Belt(clear),
                (Some(round), _) if round.is_round() => Shape::Round(round.reach),
                _ => Shape::Square,
            },
            finest: FINEST,
            nozzle: (read.nozzle * 1000.0) as u16,
            heat: [NOZZLE, BED].map(|i| read.profile.heaters[i].map_or(0.0, |h| h.max_temp)),
            spindle: read.profile.spindle,
            scale: read.profile.laser.map_or(0.0, |laser| laser.scale),
            eyes: 0,
        };
        Ok(Self {
            name,
            can,
            cura,
            way: read.path,
            laser: read.profile.laser,
            turns: read.profile.turns,
            corner: corner(&read.profile),
            moves: match limits.round.is_some() || read.profile.more.still {
                true => setting(&settings, "printer", "kinematics")
                    .unwrap_or_default()
                    .into(),
                false => String::new(),
            },
            levels: read.profile.probe.is_some() && read.profile.bed.is_some(),
            bed: read.bed,
            unchecked: read.unchecked,
            unmeasured: read.unmeasured,
            things: things(&settings, &read.profile),
            boards: wiring.boards.into_iter().map(|board| board.name).collect(),
            screws: screws(&settings),
            reach: None,
            places: match is_changer {
                true => SpotPlace::several("Slot", slots as u8),
                false => SpotPlace::several("Head", heads as u8),
            },
            heads: heads > 1 && !is_changer,
            slicing,
            settings: settings.into(),
        })
    }
}

/// Klipper's `[screws_tilt_adjust]`.
fn screws(settings: &str) -> (Vec<String>, f32) {
    let of = |key: &str| setting(settings, "screws_tilt_adjust", key);
    let names = (1..=SCREWS).map_while(|i| {
        let place = of(&format!("screw{i}"))?;
        let name = of(&format!("screw{i}_name"));
        Some(name.map_or_else(|| format!("The one at {place}"), Into::into))
    });
    let thread = of("screw_thread").unwrap_or("CW-M3");
    let turn = match thread.rsplit_once('M').map(|(_, size)| size) {
        Some("4") => 0.7,
        Some("5") => 0.8,
        Some("6") => 1.0,
        _ => 0.5,
    };
    let way = if thread.starts_with("CCW") { -1.0 } else { 1.0 };
    (names.collect(), way * turn)
}

/// Something that not every machine has: `hs_cnc::Extras`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thing {
    /// Its section in the settings, `fan_generic exhaust` say. Nothing for one that sees to
    /// itself.
    pub name: String,
    /// The most that it can be told, and whether there is anything between that and nothing.
    pub most: f32,
    /// See [`Self::most`].
    pub between: bool,
    /// Which of the machine's sensors it has, if it has one: `hs_cnc::SENSORS`.
    pub sensor: Option<u8>,
}

/// All of them, in the order of `hs_cnc::Extras::all`.
fn things(settings: &str, profile: &Profile) -> Vec<Thing> {
    let of = |(name, extra): (&str, &Option<Extra>)| {
        let Some(extra) = extra else {
            return Thing::default();
        };
        let (most, between) = match extra.what {
            Is::Fan(.., Rule::Cools(cooling)) => (cooling.range[1], true),
            Is::Pin(_, scale, shares, _) => (scale, shares),
            Is::Servo(_, _, angle, _) => (angle, true),
            Is::Heater(at, _) => {
                let heater = profile.heaters[at as usize];
                (heater.map_or(0.0, |h| h.max_temp), true)
            }
            _ => (1.0, true),
        };
        let sensor = match extra.what {
            Is::Fan(.., Rule::Cools(cooling)) => Some(cooling.sensor),
            Is::Heater(at, _) | Is::Sensor(at, _) => Some(at),
            _ => None,
        };
        Thing {
            name: name.into(),
            most,
            between,
            sensor,
        }
    };
    extra_sections(settings)
        .zip(&profile.extras.all)
        .map(of)
        .collect()
}

/// The macros in a machine's settings, which were looked at when it was set up.
fn macros(config: &StationConfig) -> Macros {
    Macros::of(&config.settings).unwrap_or_default()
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
    /// A mill waiting for a person to clamp the stock and set the zero, or a laser for one to
    /// put the sheet in, set the zero, and stay with it.
    SetUp(Job),
    /// This is being made.
    Making(Job),
    /// This is done, one way or another, and has to come off.
    Done(Job, Ended),
}

impl Work {
    /// What it is about, if anything.
    pub fn job(&self) -> Option<Job> {
        match self {
            Self::Unknown | Self::Clear => None,
            Self::Fetching(job) | Self::SetUp(job) | Self::Making(job) | Self::Done(job, _) => {
                Some(*job)
            }
        }
    }

    pub(crate) fn set_job(&mut self, new: Job) {
        match self {
            Self::Unknown | Self::Clear => {}
            Self::Fetching(job) | Self::SetUp(job) | Self::Making(job) | Self::Done(job, _) => {
                *job = new;
            }
        }
    }
}

/// A machine in the shop.
#[derive(Clone, Debug)]
pub struct Station {
    /// Its number, which it keeps when others are taken away. Files that were sliced
    /// for it, and people who want something from it, go by this.
    pub no: u8,
    /// What it is.
    pub config: StationConfig,
    /// Where its filament comes from, and what is there. There is always a first.
    pub spots: Vec<Spot>,
    /// See [`SpotPlace::maps`](crate::SpotPlace).
    pub(crate) maps: bool,
    /// Which of them it is from now, as far as it has been counted.
    pub(crate) feeds: usize,
    /// Where each filament of what it makes comes from, in the file's order.
    pub(crate) pairs: Vec<u8>,
    /// The roll that each of the job's filaments was on, by its number in the file, where a
    /// person changes them.
    pub(crate) turns: Vec<(u8, RollId)>,
    /// A person puts another roll on in the middle of a print, so one that will not do for
    /// all of it does not have to come off before.
    pub swaps: bool,
    /// How hot the bed stays while a print waits for somebody and the heaters have gone off,
    /// or for somebody to say whether it goes on after the power went, °C, for a day. Never
    /// hotter than the print had it: [`AS_PRINTED`]. Zero for not at all.
    pub bed_rests: f32,
    /// When the power comes back in the middle of a print, the nozzle goes off that by itself
    /// if it is at most so many °C below what it was meant to be. Zero for never.
    pub parks: f32,
    /// A person starts every job, and nothing goes off a belt before they have seen it.
    pub by_hand: bool,
    /// Its prints are filmed for a time lapse, if there is a camera.
    pub films: bool,
    /// They have just done so.
    pub(crate) go: bool,
    /// What it would start with then.
    pub next: Option<Job>,
    /// The file to begin with although there is too little on the roll.
    pub(crate) anyway: Option<u32>,
    /// The roll whose filament somebody has pulled out without a word.
    pub off: Option<RollId>,
    /// The tag that is in front of its reader, and how much is gone of that by what it was told last, in grams.
    pub tag: Option<hs_boards::Tag>,
    pub(crate) tag_told: Option<f32>,
    /// Its switch sees no filament.
    pub(crate) out: bool,
    /// What its motor had pushed at the last look, and how much of it is not written down
    /// yet, in millimetres.
    pub(crate) fed: Option<f32>,
    pub(crate) unwritten: f32,
    /// What it is taken up with.
    pub work: Work,
    /// Where the print is, or was when the power went.
    pub(crate) trail: Option<crate::trail::Trail>,
    /// The change of material under way.
    pub guide: Option<Guide>,
    /// What it would need loaded to go on with the queue.
    pub wants: Option<Want>,
    /// What it makes is called, if that is of the group's queue.
    pub guest: Option<Names>,
    pub(crate) seat: Seat,
    /// It is free, and there is nothing in the queue that it could begin with as it is.
    pub(crate) idle: bool,
    /// How it stands, for whoever looks at all machines: [`Shop::how`].
    pub(crate) how: (hs_wire::How, u8, u32),
    /// Not to be given anything to do.
    pub resting: bool,
    /// Whether whatever drives it knows its settings.
    pub(crate) installed: bool,
    /// Its macros.
    pub(crate) macros: Macros,
    /// The cameras that it finds its way by.
    pub(crate) sights: crate::sight::Sights,
    /// What finds out what suits how its head shakes.
    pub(crate) finder: Finder,
    /// What was wrong with one of them last.
    pub said: Option<String>,
    /// How it stood last, for what is to happen when that changes: what it did, and whether nobody
    /// had used it for long.
    stood: (State, bool),
    /// When it was last told that there is an errand.
    sent: u32,
}

impl Station {
    /// What a macro of the machine's asks somebody now.
    pub fn prompt(&self) -> Option<&hs_macro::Prompt> {
        let asks = self.macros.says().asks.as_ref();
        asks.filter(|asks| asks.is_shown)
    }

    /// Takes a line as if the machine had said it.
    #[doc(hidden)]
    pub fn hears(&mut self, line: &str) {
        self.macros.say(line);
    }

    /// Whether nobody is there to see to it: what is done goes off the belt, and the next
    /// begins. So there is no sense in asking for another roll before one is empty.
    pub(crate) fn is_alone(&self) -> bool {
        matches!(self.config.can.shape, Shape::Belt(_)) && !self.by_hand
    }

    /// What the G-code that it makes has it tell people, such as what a pause is for (`M117`).
    pub fn shows(&self) -> &str {
        &self.macros.says().shows
    }

    pub(crate) fn new(no: u8, config: StationConfig) -> Self {
        Self {
            no,
            installed: config.settings.is_empty(),
            macros: macros(&config),
            sights: crate::sight::Sights::default(),
            finder: Finder::new(),
            said: None,
            stood: (State::Idle, false),
            sent: 0,
            maps: false,
            spots: match config.places.is_empty() {
                true => [Spot::default()].into(),
                false => config.places.iter().map(SpotPlace::empty).collect(),
            },
            feeds: 0,
            pairs: Vec::new(),
            turns: Vec::new(),
            config,
            swaps: false,
            bed_rests: AS_PRINTED,
            parks: PARKS,
            by_hand: false,
            films: false,
            go: false,
            next: None,
            anyway: None,
            off: None,
            tag: None,
            tag_told: None,
            out: false,
            fed: None,
            unwritten: 0.0,
            work: Work::Unknown,
            trail: None,
            guide: None,
            wants: None,
            guest: None,
            seat: Seat::default(),
            idle: false,
            how: (hs_wire::How::ASKS, 0, 0),
            resting: false,
        }
    }
}

/// A machine, as far as it matters for who makes what: one of this device's or of
/// another's.
pub(crate) struct View<'a> {
    pub(crate) which: Which,
    pub(crate) can: &'a Can,
    /// What is in its places.
    pub(crate) on: Ons<'a>,
    /// How much of it there is does not matter much.
    pub(crate) swaps: bool,
    /// A person starts each of its jobs.
    pub(crate) by_hand: bool,
    /// The file that is to be made whatever is left.
    pub(crate) anyway: Option<u32>,
    pub(crate) resting: bool,
    /// The material being put on, and in which place.
    pub(crate) changing: Option<(usize, &'a Material)>,
    /// The part that it asks for material for, if others know of it.
    pub(crate) asks: Option<(Key, u32)>,
    /// It has nothing to do.
    pub(crate) idle: bool,
}

/// Something in the queue that a machine could make: [`Fit::Ready`], or what it would
/// have to have loaded.
pub(crate) struct Candidate {
    pub(crate) fit: Fit,
    pub(crate) job: Job,
    pub(crate) share: Share,
    /// Where it is in the line.
    pub(crate) order: Order,
}

impl View<'_> {
    /// Whether it could make a part from a file, with this in it.
    fn fit(&self, file: &File, part: &crate::Part, on: &Ons<'_>) -> Fit {
        if let Some(only) = &file.only
            && !only.contains(&self.which)
            && !file.like.iter().any(|can| can.is_same(self.can))
        {
            return Fit::Never(Never::Sliced);
        }
        let goes_on = self.goes_on(file);
        fit(&file.needs, &part.wish, self.which, self.can, on, goes_on)
    }

    /// The same with what is in it now.
    pub(crate) fn fit_now(&self, file: &File, part: &crate::Part) -> Fit {
        self.fit(file, part, &self.on)
    }

    /// Whether it can begin with a file for which there is too little on a roll. Without any it
    /// cannot.
    pub(crate) fn goes_on(&self, file: &File) -> bool {
        self.swaps || self.anyway == Some(file.id)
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
    /// It is an assembly's, and not G-code.
    is_book: bool,
    /// Finds out what devices are to call it.
    naming: Option<Box<dyn Naming>>,
}

/// The most files that can be on their way in at once.
const UPLOADS: usize = 4;
/// How much less than all that can be kept the queue may take before it takes in
/// nothing more: room for what changes about the machines and what is there.
const SPARE: usize = 1500;
/// Barcodes remembered.
const CODES: usize = 60;
/// The most bytes of words in what a person asks for of one part: a record of the group's has
/// room for that.
pub(crate) const WORDS: usize = 200;
/// Packages taken away that can still be had back.
const REMOVED: usize = 3;

/// Starts finding out what devices are to call a file, given 32 random bytes and the
/// file's length.
pub type NameFile = fn([u8; 32], u32) -> Box<dyn Naming>;

/// Fills bytes at random.
pub type Random = fn(&mut [u8]);

/// Machines, files and what there is to make.
#[derive(Debug)]
pub struct Shop<F> {
    /// Who may do what, if admins have said so: see [`Self::set_people`].
    /// What others can do something about, and have not been told.
    pub(crate) happened: Vec<&'static str>,
    pub(crate) people: Option<alloc::boxed::Box<hs_access::People>>,
    /// What has come so far of settings that are too long for one request.
    pub(crate) typed: String,
    /// Somebody at what a board of this machine wants to know: `see_to_stock`.
    stock: Option<(usize, Stock)>,
    /// The machines.
    pub stations: Vec<Station>,
    /// What there is to make.
    pub queue: Queue,
    /// Whether the machine has a screen of its own, and whether nothing can be pressed on it
    /// but what stops everything.
    pub has_screen: bool,
    /// See [`Self::has_screen`].
    pub screen_locked: bool,
    /// What its screen says things in, as `de`, or nothing for English.
    pub tongue: String,
    /// Whether somebody at the screen has seen that nobody has checked how that is translated.
    pub tongue_seen: bool,
    /// The camera that looks at its machines, if there is one: see [`Self::set_camera`].
    pub camera: Option<crate::Camera>,
    /// If that is another device: which. See [`Self::look_through`].
    pub(crate) through: Option<crate::Through>,
    /// The webcam that is plugged in here, whichever that is.
    pub(crate) usb: Option<crate::Camera>,
    pub(crate) lapses: crate::lapse::Lapses,
    /// What sensors have measured, the oldest first.
    pub(crate) tapes: Vec<crate::tape::Recording>,
    pub(crate) files: F,
    /// How long the files lasted when last looked at.
    pub(crate) keeps: Keeps,
    /// The queue from before the restart, if its files are on a card that is
    /// not in: see [`Self::restore_bytes`].
    pub(crate) away: Option<Away>,
    /// How many bytes [`Self::to_bytes`] may give.
    most: usize,
    /// See [`Self::set_slicer`].
    pub(crate) slicer: Option<Slicer>,
    /// The slicers that are here, or should be, by their [`Role`].
    pub(crate) held: [Held; Role::ALL.len()],
    /// The slicer that the app has offered last, and while it brings it.
    pub(crate) offered: Role,
    /// What a computer has put on the card.
    pub(crate) beside: Beside,
    pub(crate) giving: Option<Giving>,
    /// See [`Self::set_naming`].
    pub(crate) naming: Option<(NameFile, Random)>,
    /// The numbers of what is here that is not this device's own: copies of what
    /// others have, and what the group's packages are made of. See
    /// [`number_of`](crate::share::number_of).
    pub(crate) copies: Vec<u32>,
    /// Files that were added here, and what devices call them, that the group's queue
    /// may still have: known from before a restart.
    pub(crate) mine: Vec<(u32, Shared)>,
    pub(crate) uploads: Vec<Upload>,
    /// Finished files not in a package yet.
    pub(crate) loose: Vec<u32>,
    pub(crate) removed: Vec<(usize, Package)>,
    /// The number of the next machine.
    pub(crate) next_no: u8,
    /// The most machines this device can drive.
    pub(crate) most_machines: usize,
    /// It drives none itself, but speaks to printers that keep their own firmware.
    pub relays: bool,
    /// Barcodes of spools that a person has said what they are, the oldest first.
    pub(crate) codes: Vec<(u64, Material, Size)>,
    /// Rolls of filament, the one not used for longest first.
    pub(crate) rolls: Vec<Roll>,
    /// How large the labels are that somebody prints for rolls, in millimetres, if anybody
    /// does.
    pub label: Option<[u8; 2]>,
    /// Goes up whenever anything but the machines' live state changes.
    pub(crate) revision: u32,
    pub(crate) said: Vec<u32>,
    pub(crate) next_event: usize,
    pub(crate) now: u32,
    /// The other devices with which it shares the queue.
    pub(crate) group: Group,
}

impl<F: Files> Shop<F> {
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
            people: None,
            happened: Vec::new(),
            typed: String::new(),
            stock: None,
            most_machines: count,
            relays: false,
            codes: Vec::new(),
            rolls: Vec::new(),
            label: None,
            stations: (0..)
                .zip(stations)
                .map(|(no, s)| Station::new(no, s))
                .collect(),
            next_no: count as u8,
            queue: Queue::default(),
            has_screen: false,
            screen_locked: false,
            tongue: String::new(),
            tongue_seen: false,
            camera: None,
            through: None,
            usb: None,
            lapses: crate::lapse::Lapses::default(),
            tapes: Vec::new(),
            keeps: files.keeps(),
            files,
            away: None,
            most: usize::MAX,
            slicer: None,
            held: Default::default(),
            offered: Role::Prints,
            beside: Beside::New,
            giving: None,
            naming: None,
            copies: Vec::new(),
            mine: Vec::new(),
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
        self.begin(name, len, only, false)
    }

    /// Starts taking in the file of an assembly, for a package that is made from it.
    pub fn begin_book(&mut self, name: &str, len: u32) -> Result<u32, NotTaken> {
        self.begin(name, len, None, true)
    }

    fn begin(
        &mut self,
        name: &str,
        len: u32,
        only: Option<Vec<Which>>,
        is_book: bool,
    ) -> Result<u32, NotTaken> {
        let naming = self.naming.map(|(name, random)| {
            let mut key = [0; 32];
            random(&mut key);
            name(key, len)
        });
        if len == 0 {
            return Err(NotTaken::Incomplete);
        }
        // What is kept about a file is less than this and its name.
        let only_bytes = only.as_ref().map_or(0, |only| 16 * only.len());
        if !self.has_room(230 + name.len() + only_bytes) {
            return Err(NotTaken::QueueFull);
        }
        if self.uploads.len() == UPLOADS {
            // Whoever sent the oldest has most likely gone away.
            let old = self.uploads.remove(0);
            self.files.remove(old.id);
        }
        let id = self.queue.new_id();
        if !self.create(id, len) {
            return Err(self.no_room());
        }
        self.uploads.push(Upload {
            id,
            name: name.into(),
            len,
            got: 0,
            only,
            scanner: Scanner::new(),
            is_book,
            naming,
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
        if !self.write(id, at, bytes) {
            self.uploads.remove(place);
            self.files.remove(id);
            return Err(self.no_room());
        }
        let upload = &mut self.uploads[place];
        if !upload.is_book {
            upload.scanner.feed(bytes);
        }
        if let Some(naming) = &mut upload.naming {
            naming.feed(bytes);
        }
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
            only: upload.only,
            like: Vec::new(),
            own: true,
            here: true,
            shared: upload.naming.map(Naming::finish),
        });
        self.changed();
        self.queue.files.last()
    }

    /// Forgets files nothing uses.
    pub(crate) fn tidy(&mut self) {
        let (loose, removed, stations) = (&self.loose, &self.removed, &self.stations);
        let here = |file: &File| file.here.then_some(file.id);
        let before: Vec<u32> = self.queue.files.iter().filter_map(here).collect();
        let gone = self.queue.tidy(|id| {
            let mut files = removed.iter().flat_map(|(_, package)| package.files());
            loose.contains(&id)
                || files.any(|used| used == id)
                || stations
                    .iter()
                    .any(|s| s.work.job().is_some_and(|job| job.file == id))
        });
        for id in gone.into_iter().filter(|id| before.contains(id)) {
            self.files.remove(id);
            self.copies.retain(|copy| *copy != id);
        }
    }

    // ---- Packages ----

    /// Puts a package at the end of the queue. Its parts' files have to be
    /// here. The numbers in it are given here.
    pub fn add(&mut self, mut package: Package) -> Result<u32, NotTaken> {
        let known = |id: &u32| self.queue.file(*id).is_some();
        let sound = package.copies > 0
            && !package.parts.is_empty()
            && package.book.as_ref().is_none_or(known)
            && package.parts.iter().all(|p| p.wish.words() <= WORDS)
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
            (part.sets, part.taking) = (Vec::new(), Vec::new());
            // Older devices would make them of whatever is on.
            let newer = part.wish.is_newer();
            let files = self.queue.files.iter_mut();
            for file in files.filter(|file| newer && part.files.contains(&file.id)) {
                file.needs.version = file.needs.version.max(2);
            }
        }
        let used: Vec<u32> = package.files().collect();
        self.loose.retain(|id| !used.contains(id));
        // Whatever is given to the group is in its records, and they have only so much
        // room.
        if self.group.board.standing.is_some() && !self.group_has_room() {
            return Err(NotTaken::GroupFull);
        }
        package.rank = self.rank_at(true);
        (package.share, package.origin) = (Share::Own, None);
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
            let package = self.queue.packages[place].clone();
            self.removed.push((place, package));
            if !self.change_package(id, What::Remove) {
                self.queue.packages.remove(place);
            }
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
        let (at, mut package) = self.removed.remove(place);
        if package.share != Share::Own {
            // To the group it is a new one, of which some are made already.
            package.share = Share::Own;
            package.id = self.queue.new_id();
        }
        let at = at.min(self.queue.packages.len());
        self.queue.packages.insert(at, package);
        self.changed();
        true
    }

    // ---- Machines ----

    /// Every machine that counts for this queue: this device's, and what is known
    /// of the others'. `present`: only of devices that are there.
    pub(crate) fn views(&self, present: bool) -> impl Iterator<Item = View<'_>> {
        let ours = self.stations.iter().map(|s| View {
            which: Which::here(s.no.into()),
            can: &s.config.can,
            on: self.ons(s),
            swaps: s.swaps || s.is_alone(),
            by_hand: s.by_hand,
            anyway: s.anyway,
            resting: s.resting || s.config.unchecked,
            changing: s
                .guide
                .as_ref()
                .and_then(|g| Some((g.spot, g.to.as_ref()?))),
            asks: s.wants.as_ref().map(|w| (key_of(&w.job), w.job.part)),
            idle: s.idle,
        });
        ours.chain(self.group.views(present))
    }

    /// How long its files last, as far as is known now.
    pub fn keeps(&self) -> Keeps {
        self.files.keeps()
    }

    /// How much filament a machine of this device has left where it takes it from now, if that is
    /// known.
    pub fn left_on(&self, station: &Station) -> Option<f32> {
        self.left_in(station, station.feeds)
    }

    /// Whether only too little filament keeps a machine from a job.
    pub fn is_short(&self, station: &Station, job: &Job) -> bool {
        let package = self.queue.package_of(job);
        let part = package.and_then(|p| p.parts.get(job.part as usize));
        let (Some(file), Some(part)) = (self.queue.file(job.file), part) else {
            return false;
        };
        let which = Which::here(station.no.into());
        let mut on = self.ons(station);
        let all = on.more.iter_mut().chain([&mut on.first]);
        all.for_each(|on| on.left = None);
        fit(
            &file.needs,
            &part.wish,
            which,
            &station.config.can,
            &on,
            true,
        ) == Fit::Ready
    }

    /// Whether a machine could make a part, and from which of its files.
    pub(crate) fn fit_part(&self, view: &View<'_>, part: &crate::Part) -> (Fit, u32) {
        let mut best = (Fit::Never(Never::Kind), 0);
        for file in part.files.iter().filter_map(|id| self.queue.file(*id)) {
            let fit = view.fit_now(file, part);
            let rank = |fit: &Fit| match fit {
                Fit::Ready => 4,
                Fit::Load(_) => 3,
                Fit::Wait(_) => 2,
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
                (fit @ Fit::Load(_), Fit::Never(_) | Fit::Wait(_))
                | (fit @ Fit::Wait(_), Fit::Never(_)) => best = fit,
                (fit @ Fit::Never(_), Fit::Never(Never::Kind)) => best = fit,
                _ => {}
            }
        }
        best
    }

    /// Whether it could begin, or be made at all, if a person changed filaments during the print.
    pub(crate) fn hands_help(&self, part: &crate::Part, fit: &Fit) -> bool {
        let files = part.files.iter().filter_map(|id| self.queue.file(*id));
        if *fit == Fit::Ready
            || part.wish.by_hand
            || !{ files }.any(|file| file.needs.has_several())
        {
            return false;
        }
        let mut other = part.clone();
        other.wish.by_hand = true;
        match self.best_fit(&other) {
            Fit::Ready => true,
            Fit::Load(_) => matches!(fit, Fit::Never(_)),
            _ => false,
        }
    }

    /// What there is for a machine: the first part that it can make as it is, or else
    /// the first that it could with other material, unless another machine sees to
    /// that.
    fn candidate(&self, i: usize) -> Option<Candidate> {
        let station = &self.stations[i];
        let view = View {
            which: Which::here(station.no.into()),
            can: &station.config.can,
            on: self.ons(station),
            swaps: station.swaps || station.is_alone(),
            by_hand: station.by_hand,
            anyway: station.anyway,
            resting: false,
            changing: None,
            asks: station
                .wants
                .as_ref()
                .map(|want| (key_of(&want.job), want.job.part)),
            idle: station.idle,
        };
        let mut wants = None;
        for (package, at, part) in self.queue.open() {
            let (home, no) = package.called();
            let at = at as u32;
            let may = match package.share {
                Share::Own => true,
                // Not while nobody can say whose it is to make.
                Share::Shared(key) => {
                    let shy = &station.seat.shy;
                    // Another group may have changed its mind.
                    let settled = package.origin.is_none_or(|origin| origin.settled);
                    settled
                        && !self.is_stopped(package)
                        && self.group.board.decides()
                        && !shy.iter().any(|(k, i, _)| (*k, *i) == (key, at))
                }
                Share::Given(_) => false,
            };
            if !may {
                continue;
            }
            let (fit, file) = self.fit_part(&view, part);
            let away = self.queue.file(file).is_none_or(|file| {
                !file.here && (package.share == Share::Own || self.is_missing(file))
            });
            let this = |fit| Candidate {
                fit,
                job: Job {
                    home,
                    token: 0,
                    package: no,
                    part: at,
                    set: part.next_set(package.copies),
                    file,
                },
                share: package.share,
                order: self.order_of(package),
            };
            match fit {
                _ if away => {}
                Fit::Ready => return Some(this(fit)),
                Fit::Load(_) if wants.is_none() && !self.is_seen_to(&view, package, at) => {
                    wants = Some(this(fit));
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
        // Each of these takes from the stack only while it is at work.
        self.see_to_all(drives);
        self.lend();
        self.tend_line();
        self.tend_farm();
        self.answer_asked_far(drives);
        self.group.tell_again();
        self.begin_with_all(drives);
    }

    #[inline(never)]
    fn see_to_all(&mut self, drives: &mut [&mut dyn Drive]) {
        for (i, drive) in drives.iter_mut().enumerate().take(self.stations.len()) {
            self.install(i, *drive);
            self.serve(i, *drive);
            self.stations[i].how = {
                let away = drive.beyond().is_some_and(|beyond| !beyond.there);
                self.how(i, &drive.status(), away)
            };
        }
        self.agree();
    }

    #[inline(never)]
    fn answer_asked_far(&mut self, drives: &mut [&mut dyn Drive]) {
        for (from, number, question) in core::mem::take(&mut self.group.asked) {
            let answer = self.answer_other(from, &question, drives);
            self.answer_far(from, number, answer);
        }
    }

    #[inline(never)]
    fn begin_with_all(&mut self, drives: &mut [&mut dyn Drive]) {
        self.tend_lapses();
        // A machine that is at work needs the card for its job.
        if !self
            .stations
            .iter()
            .any(|s| matches!(s.work, Work::Making(_)))
        {
            self.look_beside();
        }
        for i in 0..drives.len().min(self.stations.len()) {
            self.give_work(i, drives);
        }
    }

    /// Counts the filament that a machine uses, and notices when there is none, or soon.
    fn watch_filament(&mut self, i: usize, drive: &mut dyn Drive) {
        let status = drive.status();
        self.count(i, status.fed, status.moving, status.feed);
        let out = status.filament == Some(false);
        let station = &mut self.stations[i];
        let was = core::mem::replace(&mut station.out, out);
        let making = matches!(station.work, Work::Making(_));
        if out && !was {
            // A changer takes it out itself.
            let feels = station.feels();
            if status.state == State::Idle && station.guide.is_none() && !making && feels {
                // Somebody has taken it out.
                if let Some(material) = station.spots[0].loaded.take() {
                    let roll = self.stations[i].spots[0].roll.take();
                    let roll = roll.unwrap_or_else(|| self.add_roll(material, NewRoll::default()));
                    self.take_off(Some(roll), false);
                    self.stations[i].off = Some(roll);
                }
            }
            self.changed();
        } else if was != out {
            self.changed();
        }
        if let State::Waiting(why) = status.state {
            let station = &self.stations[i];
            // Whatever it waits for, a print comes loose from a cold bed. Only while the power goes is nothing warmed.
            let has_bed = station.config.can.heat[1] > 0.0;
            let rests = match why {
                Reason::Power => 0.0,
                _ if has_bed => station.bed_rests,
                _ => 0.0,
            };
            if status.bed_rests != rests {
                let _ = drive.command(Command::BedRests(rests));
            }
        }
        // Without anything that feels it the count has to do.
        if making
            && status.state == State::Running
            && status.filament.is_none()
            && status.wheel.is_none()
            && self
                .left_on(&self.stations[i])
                .is_some_and(|left| left <= END)
        {
            let _ = drive.command(Command::Low);
        }
    }

    /// Has a machine run what no job calls: `[delayed_gcode]`, what somebody has typed, and what
    /// is to happen when the filament is gone or nobody is there.
    fn send_on_errands(&mut self, i: usize, drive: &mut dyn Drive) {
        let status = drive.status();
        let busy = self.can_go_on(i) || self.stations[i].guide.is_some();
        let station = &mut self.stations[i];
        station.macros.tick(self.now);
        station.macros.press(status.buttons);
        station.macros.warms(&status);
        let was = core::mem::replace(&mut station.stood, (status.state, status.tired));
        let ends = [Reason::RanOut, Reason::Stuck].map(State::Waiting);
        let now = match status.state {
            state if ends.contains(&state) && was.0 != state => While::Pauses,
            State::Running if status.job => While::Prints,
            State::Idle | State::Waiting(_) if !busy => While::Rests,
            _ => While::Busy,
        };
        station.macros.feels(&status, now);
        if status.tired && !was.1 {
            station.macros.tires();
        }
        let looks = self.stations[i].sights.is_at_it();
        let station = &mut self.stations[i];
        let may = !looks
            && match status.state {
                State::Idle => !matches!(station.work, Work::Making(_)) && !busy,
                State::Waiting(_) => !busy,
                State::Running => status.job,
                _ => false,
            };
        for command in station.macros.shows(&status) {
            let _ = drive.command(command);
        }
        let loaded = station.spots.iter().map(|spot| match &spot.loaded {
            Some(material) => (&*material.kind, material.heat()[NOZZLE]),
            None => ("", 0.0),
        });
        station.macros.loads(loaded);
        let (is_new, command) = station.macros.pulls(&status);
        if let Some(command) = command {
            let _ = drive.command(command);
        }
        if is_new {
            self.revision = self.revision.wrapping_add(1);
        }
        let station = &mut self.stations[i];
        let found = match (status.state, status.odd) {
            (State::Idle, _) if !matches!(station.work, Work::Making(_)) => {
                station.macros.take_findings(&status.tuned)
            }
            (State::Stopped(_), Some(odd)) => self.see_to_hotend(i, odd),
            _ => None,
        };
        if let Some(found) = found {
            self.write_down(i, &found, drive);
        }
        let station = &mut self.stations[i];
        // It asks for it as soon as it can.
        let since = self.now.wrapping_sub(station.sent);
        if may && station.macros.wants() && since >= 200 {
            station.sent = self.now;
            let _ = drive.command(Command::Errand);
        }
    }

    /// A printer whose settings are for another one of its `[hotends]` stops as soon as it is on, as what the sensor says
    /// cannot be. If that makes sense to another one, that is it: what is to be written down then.
    #[inline(never)]
    fn see_to_hotend(&mut self, i: usize, odd: f32) -> Option<Vec<Finding>> {
        let station = &mut self.stations[i];
        let settings = hs_cnc::Config::new(&station.config.settings);
        let name = String::from(hs_cnc::other_hotend(&settings, odd)?);
        let says = format!("The nozzle has another sensor: it is the {name} hotend");
        station.macros.say(&says);
        station.macros.choose_hotend(&name).ok()?;
        station.macros.take_findings(&[])
    }

    /// Klipper's `SAVE_CONFIG`: what a machine has found out about itself is among its settings.
    fn write_down(&mut self, i: usize, found: &[Finding], drive: &mut dyn Drive) {
        let station = &mut self.stations[i];
        let config = &station.config;
        let settings = hs_macro::edited(&config.settings, found);
        let of = (
            config.name.clone(),
            config.can.model.clone(),
            config.cura.clone(),
        );
        let new = match settings.len() <= LONGEST_SETTINGS {
            true => StationConfig::read(of.0, of.1, of.2, config.slicing.clone(), settings)
                .map_err(|why| format!("!! [{}] {}: that cannot be", why.section, why.key)),
            false => Err("!! There is no room for that among the settings".into()),
        };
        let mut room = Box::new(None);
        let mut is_new = false;
        let done = new.and_then(|new| {
            let read = Wiring::read(&new.settings, &mut room);
            let done = read.is_ok_and(|(settings, wiring)| drive.set_up(settings, wiring));
            if done {
                station.macros.renew(macros(&new));
                station.config = new;
                station.installed = true;
                // It counts from nothing again.
                station.fed = None;
            }
            is_new = done;
            done.then_some(())
                .ok_or_else(|| "!! The machine is busy".into())
        });
        station
            .macros
            .say(&done.err().unwrap_or_else(|| "Written down".into()));
        if is_new {
            let machine = station.no;
            self.end_tapes(machine);
        }
        self.changed();
    }

    /// Has a machine obey what somebody has typed, or the name of a macro: at once, or between two
    /// lines of what it is making.
    pub fn tell(&mut self, i: usize, lines: &str, drive: &mut dyn Drive) -> Result<(), Refusal> {
        let status = drive.status();
        let busy = self.can_go_on(i) || self.stations[i].guide.is_some();
        let station = &mut self.stations[i];
        let starts = matches!(station.work, Work::Making(_)) && status.state == State::Idle;
        if busy || starts || lines.len() > 1000 || station.macros.wants() {
            return Err(Refusal::Busy);
        }
        if !station.macros.tell(lines) {
            return Err(Refusal::Busy);
        }
        station.sent = self.now;
        let done = drive.command(Command::Errand);
        if done.is_err() {
            station.macros.forget_errands();
        }
        done
    }

    /// Works out what a job calls.
    fn see_to_macros(&mut self, i: usize, drive: &mut dyn Drive) {
        let station = &mut self.stations[i];
        let mut lines = Vec::new();
        let mut last = None;
        drive.bed_measured(station.macros.knows_measured(), &mut |no, bed, heights| {
            station.macros.measured(no, bed, heights);
        });
        // It may ask for more at once, but the queue has to go on as well.
        for _ in 0..8 {
            let ask = drive.asks().filter(|ask| last != Some(ask.id));
            let Some(ask) = ask.filter(|_| !station.sights.is_at_it()) else {
                break;
            };
            last = Some(ask.id);
            let before = (station.macros.kept(), station.macros.says().clone());
            match station.macros.go_on(ask.call(), &ask.stands, &mut lines) {
                Ok(is_last) => drive.answer(ask.id, Answer::Lines(&lines, is_last)),
                Err(why) => {
                    let mut why = why.0;
                    why.truncate(why.floor_char_boundary(200));
                    station.macros.say(&format!("!! {why}"));
                    station.said = Some(why);
                    drive.answer(ask.id, Answer::Wrong);
                }
            }
            if (station.macros.kept(), station.macros.says().clone()) != before {
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    /// What suits how a machine's head shakes, a little at a time.
    fn see_to_shakes(&mut self, i: usize, drive: &mut dyn Drive) {
        self.see_to_tapes(i, drive);
        let station = &mut self.stations[i];
        let Some((what, found)) = (0..FINDS).find_map(|_| station.finder.work()) else {
            return;
        };
        if drive.command(Command::Shaped(what.axis, found)).is_ok()
            && let Some(found) = found
        {
            station.macros.keep_found(&what, &found);
            self.changed();
        }
    }

    /// Says what firmware one of its boards is to have, if that asks.
    fn see_to_stock(&mut self, i: usize, drive: &mut dyn Drive) {
        let mine = self.stock.take_if(|(at, _)| *at == i);
        let Some(salt) = drive.wants_print() else {
            return;
        };
        if self.stock.is_some() {
            // One after the other.
            return;
        }
        let known = mine.map(|(_, stock)| stock).filter(|it| it.salt == salt);
        let mut stock = known.unwrap_or_else(|| Stock::new(salt, &mut self.files));
        match stock.work(&mut self.files) {
            Some(print) => drive.made_out(salt, print),
            None => self.stock = Some((i, stock)),
        }
    }

    /// Has a Palette 2 know what a machine makes, and does what it asks for: `hs_macro::PaletteWants`.
    fn see_to_palette(&mut self, i: usize, drive: &mut dyn Drive) {
        let Some(fast) = self.stations[i].macros.palette() else {
            return;
        };
        let status = drive.status();
        let there = self
            .queue
            .packages
            .iter()
            .flat_map(|package| &package.parts);
        let macros = &mut self.stations[i].macros;
        macros.palette_files(there.filter_map(for_palette));
        drive.palette_says(fast, &mut |bytes| macros.palette_hears(bytes));
        let is_still = matches!(status.state, State::Idle | State::Waiting(_));
        let nozzle = status.nozzle.1[0];
        while let Some(line) = macros.palette_says(is_still, nozzle) {
            drive.tell_palette(&line);
        }
        while let Some(wants) = self.stations[i].macros.palette_wants() {
            let _ = match wants {
                PaletteWants::Pause => drive.command(Command::Pause),
                PaletteWants::Resume if self.has_none(i, drive) => Err(Refusal::Busy),
                PaletteWants::Resume => drive.command(Command::Resume),
                PaletteWants::Cancel => drive.command(Command::Cancel),
                PaletteWants::Print(name) => {
                    self.print_next(i, &name);
                    Ok(())
                }
            };
        }
    }

    /// Has a machine print next what a Palette calls this, as somebody has chosen it on a screen of its own.
    fn print_next(&mut self, i: usize, name: &str) {
        let packages = self.queue.packages.iter_mut();
        let found = packages.filter_map(|package| {
            let mut parts = package.parts.iter_mut();
            let part = parts.find(|part| for_palette(part).as_deref() == Some(name))?;
            (part.held, package.held) = (false, false);
            Some(package.id)
        });
        let Some(id) = found.take(1).next() else {
            return;
        };
        self.move_package(id, 0);
        self.stations[i].go = true;
        self.changed();
    }

    fn serve(&mut self, i: usize, drive: &mut dyn Drive) {
        self.see_to_stock(i, drive);
        self.see_to_tag(i, drive);
        if let Some(beyond) = drive.beyond().filter(|beyond| beyond.there) {
            self.hear_places(i, &beyond.places);
        }
        self.see_to_shakes(i, drive);
        self.watch_filament(i, drive);
        self.see_to_palette(i, drive);
        self.send_on_errands(i, drive);
        self.see_to_sights(i, drive);
        if let Some(samples) = drive.coil() {
            self.stations[i].macros.hears_coil(samples);
        }
        self.see_to_macros(i, drive);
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
                let took = drive.feed(at, &bytes[..count]);
                if took == 0 {
                    break;
                }
                station.macros.sees(at, &bytes[..took]);
            }
            let status = drive.status();
            self.watch(i, &status);
            self.note_place(i, &job, &status, drive);
            if let Some(ended) = status.ended.filter(|_| !status.job) {
                if let Some(beyond) = drive.beyond() {
                    let why = &beyond.why;
                    self.stations[i].said = (!why.is_empty()).then(|| why.clone());
                }
                self.ends_at(i, ended, &status);
                self.stations[i].work = Work::Done(job, ended);
                // Whoever gives something up knows.
                if ended != Ended::Cancelled && self.happened.len() < 8 {
                    self.happened.push(match ended {
                        Ended::Done => crate::access::DONE,
                        _ => crate::access::FAILED,
                    });
                }
                self.changed();
                // A belt carries away what it made and has room for the next.
                // What went wrong a person has to look at.
                if ended == Ended::Done && !self.stations[i].by_hand && self.sweep(i, drive) {
                    self.clear(i, true);
                }
            }
        }
        self.rest_bed(i, drive);
        self.put_aside(i, drive);
        self.goes_on(i, drive);
        let station = &mut self.stations[i];
        let Some(guide) = &mut station.guide else {
            return;
        };
        let state = drive.status().state;
        if !matches!(state, State::Idle | State::Waiting(_)) {
            // It stopped or was sent on.
            self.end_guide(i);
        } else if guide.go_on(station.config.way, drive) {
            if guide.step == Step::TakeAway {
                self.is_out(i, state);
            }
            self.changed();
        }
    }

    /// The old filament is out of a machine: from now on its roll has its name written
    /// on it.
    fn is_out(&mut self, i: usize, state: State) {
        let station = &mut self.stations[i];
        let spot = station.guide.as_ref().map_or(0, |guide| guide.spot);
        let material = station.spots[spot].loaded.take().unwrap_or_default();
        let old = station.spots[spot].roll.take();
        let old = old.unwrap_or_else(|| self.add_roll(material, NewRoll::default()));
        let left = self.roll(old).and_then(|roll| roll.left);
        if let Some(guide) = &mut self.stations[i].guide {
            guide.old = Some(old);
            guide.spent = matches!(state, State::Waiting(Reason::RanOut | Reason::Stuck))
                || left.is_some_and(|left| left <= END);
        }
    }

    /// A change of material is over, wherever it has got to.
    fn end_guide(&mut self, i: usize) {
        let station = &mut self.stations[i];
        let Some(guide) = station.guide.take() else {
            return;
        };
        if guide.is_new_in() {
            // It has hold of the new one, clean or not.
            let spot = &mut station.spots[guide.spot];
            (spot.loaded, spot.roll) = (guide.to.clone(), guide.roll);
        } else if guide.is_out() {
            station.spots[guide.spot].loaded = None;
        }
        self.take_off(guide.old, false);
        if !guide.is_new_in() {
            self.leave_roll(guide.roll);
        }
        self.changed();
    }

    /// Forgets a roll that was to be put on for the first time and was not.
    pub(crate) fn leave_roll(&mut self, id: Option<RollId>) {
        if let Some(id) = id
            && self.roll(id).is_some_and(|roll| !roll.told)
        {
            self.forget_roll(id);
        }
    }

    /// Tells whatever drives a machine what it is, if it does not know yet.
    fn install(&mut self, i: usize, drive: &mut dyn Drive) {
        if !self.stations[i].installed && self.stations[i].config.reach.is_some() {
            return self.reach_again(i, drive);
        }
        let station = &mut self.stations[i];
        let mut room = Box::new(None);
        if !station.installed
            && let Ok((settings, wiring)) = Wiring::read(&station.config.settings, &mut room)
            && drive.set_up(settings, wiring)
        {
            station.installed = true;
            // It counts from nothing again.
            station.fed = None;
            let machine = station.no;
            self.end_tapes(machine);
        }
    }

    /// The same for a printer that keeps its own firmware. If something was being made there
    /// when this device went off, most likely it still is.
    fn reach_again(&mut self, i: usize, drive: &mut dyn Drive) {
        let station = &self.stations[i];
        let Some(reach) = &station.config.reach else {
            return;
        };
        if !drive.reach(reach) {
            return;
        }
        if let Work::Making(job) = station.work {
            let len = self.queue.file(job.file).map_or(0, |file| file.len);
            self.call(i, job, drive);
            drive.find_again(len);
        }
        let station = &mut self.stations[i];
        (station.installed, station.fed) = (true, None);
    }

    /// Tells a machine what a job is called: by that a printer that keeps its own firmware
    /// knows it again, and so does whoever stands before its screen.
    fn call(&self, i: usize, job: Job, drive: &mut dyn Drive) {
        let names = self.stations[i].guest.clone();
        let names = match self.queue.package_of(&job) {
            Some(_) => self.names(&job),
            None => names.unwrap_or_default(),
        };
        let filament = self.queue.file(job.file).map_or(0.0, |f| f.needs.filament);
        let mut name: String = names
            .part
            .chars()
            .map(|c| match c {
                c if c.is_ascii_alphanumeric() => c,
                _ => '-',
            })
            .take(40)
            .collect();
        name.push_str(&format!("-{:x}", job.file));
        drive.called(&name, filament);
    }

    /// Adds a machine, or changes one if `i` is its number. Says its number.
    pub fn set_up_machine(
        &mut self,
        i: Option<usize>,
        config: StationConfig,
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
            // One that is only to be found elsewhere is not disturbed by that.
            let was = (!new).then(|| self.stations[i].config.reach.as_ref());
            let stays = match (was.flatten(), &config.reach) {
                (Some(was), Some(now)) => (was.speaks, &was.serial) == (now.speaks, &now.serial),
                _ => false,
            };
            if !new && !stays && self.is_at_work(i, &*drives[i]) {
                return Err(NotSetUp::Busy);
            }
            if let Some(reach) = &config.reach {
                if !drives[i].reach(reach) {
                    return Err(NotSetUp::Wrong(NO_RELAY));
                }
            } else {
                let mut room = Box::new(None);
                let read = Wiring::read(&config.settings, &mut room);
                let (settings, wiring) = read.map_err(NotSetUp::Wrong)?;
                if !drives[i].set_up(settings, wiring) {
                    return Err(NotSetUp::Busy);
                }
            }
        }
        if new {
            let mut station = Station::new(self.new_number(), config);
            station.installed = true;
            self.stations.push(station);
        } else {
            let station = &mut self.stations[i];
            // It may count from nothing again.
            station.fed = None;
            let kept = station.macros.kept();
            station.macros = macros(&config);
            station.macros.restore(&kept);
            station.config = config;
            station.config.can.eyes = station.sights.eyes();
            station.installed = true;
            // One that keeps its own firmware says so itself.
            if station.config.reach.is_none() {
                let places = station.config.places.clone();
                let gone = station.have(&places);
                gone.into_iter()
                    .for_each(|id| self.take_off(Some(id), false));
            }
        }
        self.changed();
        Ok(i)
    }

    /// A number for a new machine: not one that another had, as long as there are any.
    pub(crate) fn new_number(&mut self) -> u8 {
        let no = self.next_no;
        if no < u8::MAX {
            self.next_no += 1;
            return no;
        }
        let used = |no: &u8| self.stations.iter().any(|station| station.no == *no);
        (0..u8::MAX).find(|no| !used(no)).unwrap_or(no)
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
        self.unclaim(i);
        let _ = self.clear(i, false);
        self.stations.remove(i);
        for station in &mut self.stations[i..] {
            station.installed = false;
        }
        // What is on its way in may be meant for the one that is gone.
        for upload in self.uploads.drain(..) {
            self.files.remove(upload.id);
        }
        self.changed();
        Ok(())
    }

    /// What a person has said that a spool with this barcode is.
    pub fn code(&self, code: u64) -> Option<(&Material, Size)> {
        let known = self.codes.iter().find(|(known, ..)| *known == code);
        known.map(|(_, material, size)| (material, *size))
    }

    /// Remembers what a spool with this barcode is, for the next one.
    pub fn learn_code(&mut self, code: u64, material: Material, size: Size) {
        self.codes.retain(|(known, ..)| *known != code);
        if self.codes.len() == CODES {
            self.codes.remove(0);
        }
        if self.has_room(40 + material.kind.len()) && size.is_sound() {
            self.codes.push((code, material, size));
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
            && drive
                .beyond()
                .is_none_or(|beyond| beyond.there && !beyond.busy)
    }

    /// Whether nobody has to change the material of a machine for a part: another
    /// machine has the right one on, or is about to, or asks already.
    fn is_seen_to(&self, view: &View<'_>, package: &Package, at: u32) -> bool {
        let part = &package.parts[at as usize];
        let left = part.copies.saturating_mul(package.copies) - part.made - part.making;
        let (home, no) = package.called();
        let this = Some((Key { home, no }, at));
        // What only this device knows of, only its machines can make.
        let own = package.share == Share::Own;
        let me = |which: Which| self.absolute(which);
        let mut asking = 0;
        for other in self.views(true).filter(|other| other.which != view.which) {
            if own && other.which.device != HERE {
                continue;
            }
            // One that waits for a person all the same does not help one that does not.
            let begins = !other.resting && (view.by_hand || !other.by_hand);
            if self.fit_part(&other, part).0 == Fit::Ready && begins {
                return true;
            }
            let changing = other.changing.is_some_and(|(spot, to)| {
                let on = other.on.with(spot, to);
                part.files
                    .iter()
                    .filter_map(|id| self.queue.file(*id))
                    // Of several filaments it may lack another one after this.
                    .any(|file| match other.fit(file, part, &on) {
                        Fit::Ready => true,
                        Fit::Load(next) => file.needs.has_several() && next != *to,
                        _ => false,
                    })
            });
            // Of two that began to ask at the same moment, one goes on.
            let first = |a: Which, b: Which| (a.device, a.i) < (b.device, b.i);
            let asks =
                other.asks == this && (view.asks != this || first(me(other.which), me(view.which)));
            asking += u16::from(changing || asks);
        }
        asking >= left
    }

    /// Gives a machine that has nothing to do the first thing in the queue that it can
    /// make.
    fn give_work(&mut self, i: usize, drives: &mut [&mut dyn Drive]) {
        if let Work::Fetching(job) = self.stations[i].work {
            return self.go_on(i, job, drives[i]);
        }
        if self.stations[i].work != Work::Clear {
            self.stations[i].go = false;
        }
        let (mut wants, mut next) = (None, None);
        let mut idle = false;
        if self.keeps == Keeps::Lost || !self.is_free(i, &*drives[i]) {
            // Whatever it asked for is for others.
            self.unclaim(i);
        } else {
            let waits = self.stations[i].seat.taking.is_some();
            // Something further away may come first, and what is there as it is comes before
            // what needs other filament.
            let candidate = self.candidate(i).filter(|candidate| match candidate.share {
                Share::Own => true,
                _ => {
                    let ready = candidate.fit == Fit::Ready;
                    !self.is_behind(i, ready.then_some(candidate.order))
                }
            });
            match candidate {
                Some(Candidate {
                    fit: Fit::Load(_),
                    job,
                    ..
                }) if !waits => (wants, idle) = (self.wanted_for(i, job), true),
                Some(Candidate {
                    fit: Fit::Ready,
                    job,
                    ..
                }) if !waits
                    && (self.stations[i].by_hand && !self.stations[i].go
                        // Somebody has to push it to its end first.
                        || drives[i].status().lost
                            && self.tool_of(i, job) == Some(Kind::Printer)) =>
                {
                    next = Some(job)
                }
                Some(Candidate {
                    fit: Fit::Ready,
                    job,
                    share,
                    ..
                }) => match share {
                    Share::Own => {
                        // There may be no answer for as long as others are gone.
                        if waits && self.group.board.decides() {
                            return;
                        }
                        self.unclaim(i);
                        if !self.begin_job(i, job, drives[i]) {
                            return;
                        }
                        if let Some(part) = self.queue.part(&job) {
                            part.take(job.set);
                        }
                    }
                    // Until it has it, somebody could be needed for it.
                    _ => {
                        idle = true;
                        if !waits {
                            self.claim(i, job);
                        }
                    }
                },
                // Whatever they started it for is made elsewhere, or gone.
                None if !waits => (self.stations[i].go, idle) = (false, true),
                _ => {}
            }
        }
        let station = &mut self.stations[i];
        if core::mem::replace(&mut station.idle, idle) != idle {
            // Whoever looks for work for all of them has to know at once.
            self.group.greet();
        }
        let station = &mut self.stations[i];
        if station.wants != wants || station.next != next {
            (station.wants, station.next) = (wants, next);
            self.changed();
        }
    }

    /// What a machine would have to have loaded for a job.
    fn wanted_for(&self, i: usize, job: Job) -> Option<Want> {
        let station = &self.stations[i];
        let file = self.queue.file(job.file)?;
        let part = self.queue.package_of(&job)?.parts.get(job.part as usize)?;
        let goes_on = station.swaps || station.is_alone() || station.anyway == Some(file.id);
        let (on, can) = (self.ons(station), &station.config.can);
        let lack = crate::spots::lacks(&file.needs, &part.wish, can, &on, goes_on)?;
        Some(Want {
            job,
            spot: lack.spot,
            material: lack.material,
        })
    }

    /// What the file of a job is made with.
    pub(crate) fn tool_of(&self, i: usize, job: Job) -> Option<Kind> {
        let can = &self.stations[i].config.can;
        self.queue.file(job.file).map(|file| can.uses(&file.needs))
    }

    /// Has the machine take the tool of what it is being set up for, so that what a person
    /// does with it is about that: also if somebody warmed the print head up meanwhile.
    pub(crate) fn take_tool(&self, i: usize, drive: &mut dyn Drive) -> Result<(), Refusal> {
        match self.stations[i].work {
            Work::SetUp(job) => {
                let tool = self.tool_of(i, job).ok_or(Refusal::Nothing)?;
                drive.command(Command::Take(tool))
            }
            _ => Ok(()),
        }
    }

    /// Starts on something whose file is here, or has a spindle, a laser or a needle set up for it:
    /// none of these ever begins by itself.
    pub(crate) fn begin_job(&mut self, i: usize, job: Job, drive: &mut dyn Drive) -> bool {
        let Some(tool) = self.tool_of(i, job) else {
            return false;
        };
        if tool != Kind::Printer {
            if drive.command(Command::Take(tool)).is_err() {
                return false;
            }
            self.stations[i].work = Work::SetUp(job);
        } else if self.start(i, job, drive).is_err() {
            return false;
        }
        self.changed();
        true
    }

    fn start(&mut self, i: usize, job: Job, drive: &mut dyn Drive) -> Result<(), Refusal> {
        let file = self.queue.file(job.file).ok_or(Refusal::Nothing)?;
        let tool = self.stations[i].config.can.uses(&file.needs);
        drive.command(Command::Take(tool))?;
        self.call(i, job, drive);
        let pairs = match tool {
            Kind::Printer if self.stations[i].config.can.has_head() => {
                Some(self.pairs(i, &job).ok_or(Refusal::Nothing)?)
            }
            _ => None,
        };
        let feeds = pairs.and_then(|pairs| self.feeds(i, &job, &pairs));
        if let Some(feeds) = feeds {
            drive.command(Command::Feeds(feeds))?;
        }
        // What a filter is for, if there is one.
        let fumes = file.needs.strands().any(|(_, material, _)| {
            // `ABS-GF` is as ABS there.
            let kind = material.kind.split(['-', ' ', '+']).next();
            kind.is_some_and(|kind| FUMES.contains(&kind))
        });
        let _ = drive.command(Command::Fumes(fumes));
        drive.command(Command::Start(file.len))?;
        let count = file.needs.strands().count();
        let station = &mut self.stations[i];
        station.pairs = pairs.map_or(Vec::new(), |pairs| pairs[..count].to_vec());
        if station.config.heads && station.pairs.iter().any(|spot| *spot > 0) {
            // It only feels what goes into the first of them.
            let _ = drive.command(Command::NotWatched);
        }
        station.turns = match (feeds.filter(|feeds| feeds.by_hand), station.roll()) {
            (Some(feeds), Some(roll)) => [(feeds.first, roll)].into(),
            _ => Vec::new(),
        };
        self.forget_place(i);
        self.stations[i].work = Work::Making(job);
        self.stations[i].anyway = None;
        Ok(())
    }

    /// The stock is clamped and the zero is set: off it goes.
    pub fn set_up(&mut self, i: usize, drive: &mut dyn Drive) -> Result<(), Refusal> {
        let Some(Work::SetUp(job)) = self.stations.get(i).map(|s| s.work) else {
            return Err(Refusal::Nothing);
        };
        if drive.status().homed != [true; 3] {
            return Err(Refusal::NotHomed);
        }
        self.take_tool(i, drive)?;
        self.is_inside(i, job, drive)?;
        self.start(i, job, drive)?;
        self.changed();
        Ok(())
    }

    /// Refuses a job of a laser or a needle that would go outside the machine from where its zero
    /// is. It would end there, with the sheet half cut, or half of the parts on the board.
    fn is_inside(&self, i: usize, job: Job, drive: &dyn Drive) -> Result<(), Refusal> {
        let can = &self.stations[i].config.can;
        let Some(needs) = self.queue.file(job.file).map(|file| &file.needs) else {
            return Err(Refusal::Nothing);
        };
        let zero = drive.status().zero;
        let fits = |i: usize| {
            needs.min[i] + zero[i] >= can.min[i] - 0.01
                && needs.max[i] + zero[i] <= can.max[i] + 0.01
        };
        match !matches!(needs.kind, Kind::Laser | Kind::Needle) || (0..3).all(fits) {
            true => Ok(()),
            false => Err(Refusal::OutOfBounds),
        }
    }

    /// Takes a laser round what it is set up for, without light.
    pub fn frame(&mut self, i: usize, drive: &mut dyn Drive) -> Result<(), Refusal> {
        let Some(Work::SetUp(job)) = self.stations.get(i).map(|s| s.work) else {
            return Err(Refusal::Nothing);
        };
        let lit = self.queue.file(job.file).and_then(|file| file.needs.lit);
        let [low, high] = lit.ok_or(Refusal::Nothing)?;
        drive.command(Command::Frame(low, high))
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
        self.forget_place(i);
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

    /// Starts walking a person through loading `to`, of which nothing more is known, or
    /// only unloading.
    pub fn change_material(
        &mut self,
        i: usize,
        to: Option<Material>,
        drive: &mut dyn Drive,
    ) -> bool {
        let roll = to.map(|to| self.add_roll(to, NewRoll::default()));
        let started = self.change_roll(i, 0, roll, drive);
        if !started {
            self.leave_roll(roll);
        }
        started
    }

    /// Starts walking a person through putting on a roll in one of a machine's places, or only
    /// taking off what is there.
    pub fn change_roll(
        &mut self,
        i: usize,
        spot: usize,
        to: Option<RollId>,
        drive: &mut dyn Drive,
    ) -> bool {
        let Some(station) = self.stations.get(i) else {
            return false;
        };
        let Some(on) = station.spots.get(spot) else {
            return false;
        };
        let can = &station.config.can;
        if station.guide.is_some() || !can.tools.has(Kind::Printer) || !can.has_head() {
            return false;
        }
        // It may stick to what is on the bed. When it goes on there is a time for this.
        if self.can_go_on(i) {
            return false;
        }
        // Nobody can take off what is on and put it on.
        if to.is_some_and(|to| on.roll == Some(to) || !self.can_move(to)) {
            return false;
        }
        let is_one = station.spots.len() == 1;
        if !station.is_guided() {
            return self.is_loaded(i, spot, to);
        }
        self.heed_tag(i, to);
        let hot = |id: Option<RollId>| id.and_then(|id| self.roll(id)).map_or(0.0, |roll| roll.hot);
        let hots = [hot(self.stations[i].spots[spot].roll), hot(to)];
        let roll = to.and_then(|id| Some((self.roll(id)?.material.clone(), id)));
        let station = &mut self.stations[i];
        let on = &station.spots[spot];
        let (head, from) = ((!is_one).then_some(on.at), on.loaded.as_ref());
        station.guide = Guide::new((spot, head), from, roll, hots, station.config.way, drive);
        let started = station.guide.is_some();
        if started {
            station.off = None;
            self.leave_others(i, spot, to);
        }
        self.changed();
        started
    }

    /// Starts changing to the filament that a print goes on with: to the roll of it that was on
    /// before, or a new one.
    pub fn change_to_next(&mut self, i: usize, drive: &mut dyn Drive) -> bool {
        let status = drive.status();
        let Some(station) = self.stations.get(i) else {
            return false;
        };
        let Some((no, material)) = self.due(station, &status) else {
            return false;
        };
        let mut turns = station.turns.iter();
        let known = turns.find(|(of, _)| *of == no).map(|(_, id)| *id);
        let known = known.filter(|id| self.can_move(*id));
        let to = match known {
            Some(id) => id,
            None => {
                let material = material.clone();
                self.add_roll(material, NewRoll::default())
            }
        };
        let started = self.change_roll(i, 0, Some(to), drive);
        if !started {
            self.leave_roll(Some(to));
        }
        started
    }

    /// Whether a roll is known, and not in use where it is.
    fn can_move(&self, id: RollId) -> bool {
        let busy = |s: &Station| {
            let coming = s.guide.as_ref().is_some_and(|guide| guide.roll == Some(id));
            coming
                || (s.spots.iter().any(|spot| spot.roll == Some(id))
                    && (s.guide.is_some() || matches!(s.work, Work::Making(_))))
        };
        self.roll(id).is_some() && !self.stations.iter().any(busy)
    }

    /// Takes a roll out of any other place: it can only be in one.
    fn leave_others(&mut self, i: usize, spot: usize, id: Option<RollId>) {
        for (k, station) in self.stations.iter_mut().enumerate() {
            for (s, other) in station.spots.iter_mut().enumerate() {
                if (k, s) != (i, spot) && id.is_some() && other.roll == id {
                    (other.loaded, other.roll) = (None, None);
                }
            }
        }
    }

    /// A person says what is in one of a machine's places already.
    pub fn is_loaded(&mut self, i: usize, spot: usize, id: Option<RollId>) -> bool {
        let station = self.stations.get(i);
        if !station.is_some_and(|s| s.guide.is_none() && spot < s.spots.len()) {
            return false;
        }
        if self.stations[i].spots[spot].roll == id && id.is_some() {
            return true;
        }
        if id.is_some_and(|id| !self.can_move(id)) {
            return false;
        }
        let old = self.stations[i].spots[spot].roll.take();
        self.take_off(old, false);
        self.leave_others(i, spot, id);
        self.heed_tag(i, id);
        let material = id.and_then(|id| self.roll(id)).map(|r| r.material.clone());
        let station = &mut self.stations[i];
        let on = &mut station.spots[spot];
        (on.loaded, on.roll) = (material, id);
        if spot == 0 {
            station.off = None;
        }
        self.changed();
        true
    }

    /// Goes on with what a machine asks for another roll for, with the one it has.
    pub fn start_anyway(&mut self, i: usize) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        let Some(want) = &station.wants else {
            return false;
        };
        station.anyway = Some(want.job.file);
        // They have pressed a button for it.
        station.go = true;
        true
    }

    /// A person has a machine start on its next job, if they start them all.
    pub fn go(&mut self, i: usize) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        station.go = station.next.is_some();
        station.go
    }

    /// Carries on with a print although its switch says that there is no filament or its
    /// wheel that it does not move, or the count that there is hardly any.
    pub fn carry_on(&mut self, i: usize, drive: &mut dyn Drive) -> bool {
        let Some(station) = self.stations.get(i).filter(|s| s.guide.is_none()) else {
            return false;
        };
        let roll = station.spots.get(station.feeds).and_then(|spot| spot.roll);
        match (drive.status().state, roll) {
            (State::Waiting(Reason::RanOut | Reason::Stuck), _) => {
                let _ = drive.command(Command::NotWatched);
            }
            (State::Waiting(Reason::Low), Some(roll)) => {
                self.set_left(roll, None);
            }
            _ => return false,
        }
        drive.command(Command::Resume).is_ok()
    }

    /// Whether a print that waits has no filament to go on with.
    pub(crate) fn has_none(&self, i: usize, drive: &dyn Drive) -> bool {
        let station = &self.stations[i];
        let status = drive.status();
        status.tool == Kind::Printer
            && station.config.can.has_head()
            && matches!(status.state, State::Waiting(_))
            && (station.spots[station.spot_at(status.feed)].loaded.is_none()
                || status.filament == Some(false) && station.feels())
    }

    /// A person has seen what [`Station::off`] says. `empty`: there was nothing on it.
    pub fn off_seen(&mut self, i: usize, empty: bool) -> bool {
        let off = self.stations.get_mut(i).and_then(|s| s.off.take());
        if empty && let Some(off) = off {
            self.forget_roll(off);
        }
        self.changed();
        off.is_some()
    }

    /// A person has taken the old roll away, and says whether it is empty.
    pub fn taken_away(&mut self, i: usize, empty: bool, drive: &mut dyn Drive) -> bool {
        let station = self.stations.get_mut(i);
        if let Some(guide) = station.and_then(|s| s.guide.as_mut()) {
            guide.spent = empty;
        }
        self.guide_done(i, drive)
    }

    /// A person has done their part of the change.
    pub fn guide_done(&mut self, i: usize, drive: &mut dyn Drive) -> bool {
        let Some(station) = self.stations.get_mut(i) else {
            return false;
        };
        let Some(guide) = station.guide.as_mut().filter(|g| g.waits()) else {
            return false;
        };
        let hot = guide.hot;
        let last = guide.done(drive);
        if let Some(old) = guide.old.take() {
            let empty = guide.spent;
            self.take_off(Some(old), empty);
        }
        if last {
            let spot = self.stations[i]
                .guide
                .as_ref()
                .map_or(0, |guide| guide.spot);
            self.end_guide(i);
            let status = drive.status();
            if let State::Waiting(Reason::Feed(no)) = status.state
                && let Some(roll) = self.stations[i].roll()
            {
                let turns = &mut self.stations[i].turns;
                turns.retain(|(of, _)| *of != no);
                turns.push((no, roll));
            }
            // A job that waited for this goes on.
            let waits = matches!(status.state, State::Waiting(_));
            if self.stations[i].spots[spot].loaded.is_some() && waits {
                let _ = drive.command(Command::Resume);
            } else if self.stations[i].spots[spot].loaded.is_some() && status.state == State::Idle {
                self.stations[i].macros.empties(hot);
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
        let Some(guide) = self.stations.get(i).and_then(|s| s.guide.as_ref()) else {
            return false;
        };
        guide.leave(drive);
        self.end_guide(i);
        true
    }
}
