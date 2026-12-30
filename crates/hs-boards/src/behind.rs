// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// What is said on this wire, and when, is as Prusa-Firmware-Buddy 9.2.0 has it (src/puppies/xbuddy_extension.cpp,
// ac_controller.cpp, PuppyBootstrap.cpp and src/module/modbus, https://github.com/prusa3d/Prusa-Firmware-Buddy).
// That the bootloader is handed back what it has made out itself is from hyiger's klippy/extras/stock_extension.py
// (https://github.com/hyiger/coreone-indx-klipper). Rewritten in Rust.

//! Boards of Prusa's that hang behind one of the machine's own, on a wire of their own, and keep the firmware that
//! they have: [`hs_cnc::BEHIND`]. The first sees to the chamber: its fans, its lights, how warm it is. Behind that is
//! another that heats the bed of a CORE One L from the mains, which is told how hot that is to be.
//!
//! Each hears one question at a time, which the machine's own board passes on in one go. While it does it says and
//! hears nothing else, for a few milliseconds.
//!
//! What heats from the mains has to go off when nobody sees to it any more. That is Prusa's doing: the first of
//! them says to the second every second whether whoever is on this wire is well, which it takes from a number that
//! has to have changed since. It is only changed here as long as [`Behind::tend`] is told what to do.

use crate::mmu::{Mmu, Talk};
use crate::tag::{self, Tags};
use crate::wiring::Pin;
use alloc::vec::Vec;
use hs_cnc::{BEHIND_LOST, BEHIND_UNKNOWN, Does, SWITCHES, UNKNOWN};

/// The most bytes that go there and back at a time: `PUPPYBUS_TXRX_MAX`.
pub(crate) const MOST: usize = 140;
/// Where they are on the wire: the first until it has started, and then, and the second.
const LOADER: u8 = 0x11;
const FIRST: u8 = 0x21;
const SECOND: u8 = 0xdb;
/// What the first one's bootloader says that it is.
const KIND: u8 = 44;
/// How many registers there are of each kind that is read or written, all of which go at once.
const STATUS: usize = 15;
const CONFIG: usize = 13;
const NODES: usize = 17;
const BED_STATUS: usize = 8;
const BED_CONFIG: usize = 3;
const BED_LIGHT: usize = 10;
const QUEUE: usize = 122;
/// Where the coil is on the wire that finds out where a nozzle is, and what hears whatever that says.
const COIL: u8 = 0xdf;
/// What it is told: which of its two coils measures. With an INDX it is the second.
const COIL_CONFIG: usize = 2;
/// By which number what that one says is marked.
const COIL_SAYS: u16 = 902;
/// Its firmware is asked for by this number, and it is this one of what hangs on the first.
const BED_FILE: u16 = 1;
const BED_NODE: u16 = 1;
/// The same of the coil.
const COIL_FILE: u16 = 3;
const COIL_NODE: u16 = 3;
/// The same of what reads the tags of spools.
const TAG_FILE: u16 = 2;
const TAG_NODE: u16 = 2;
/// What a node is once it does what it is told.
const READY: u16 = 3;

/// All in microseconds. How often each is asked how things are, and while the machine feels for something.
const LOOKS: [u64; 2] = [250_000, 900_000];
/// How often it is told what it is to do if nothing has changed: Prusa's 300 ms if something has to know that this is
/// still there, or once in a while.
const TELLS: [u64; 2] = [300_000, 2_000_000];
/// A change of a fan or a light waits so long after the last.
const APART: u64 = 50_000;
/// How long the answer may take to come back at all.
const LOST: u64 = 400_000;
/// After nothing, or nothing that makes sense, it is asked again.
const AGAIN: u64 = 50_000;
/// So often in a row, and it is looked for from the start.
const SILENT: u8 = 10;
/// How long the bootloader takes to make out what its firmware is.
const MAKES_OUT: u64 = 1_000_000;
/// How long one that has just been started may be silent.
const STARTS: u64 = 5_000_000;
/// So long after it is there the second may still say that it has heard nothing of anybody: these faults of its.
const SETTLES: u64 = 5_000_000;
const UNHEARD: u32 = 1 << 29 | 1 << 30;
/// What was read longer ago counts for nothing: how warm the chamber is, for as long as the first takes to be
/// started again, and how hot the bed is.
const STALE: [u64; 2] = [5_000_000, 1_500_000];
/// How long the wire is listened on for the first byte, and after each. While motors move there is less time.
const PATIENT: [u32; 2] = [20_000, 8_000];
const GAP: u32 = 2_000;
/// How often what the coil says is fetched. The first has room for two thirds of a second of that, and stops for good
/// if there is more.
const FETCHES: u64 = 50_000;
/// How long all of that may take to come, in microseconds.
pub(crate) const FETCH: u32 = 24_000;
/// So long the coil may take until it is known, and if somebody still makes out its firmware: after that the machine
/// goes on without it.
const COMES: [u64; 2] = [6_000_000, 11_000_000];
/// How long the bootloader may take to start its firmware.
const LONG: u32 = 100_000;

/// What can be said to them, by the name of the pin, in the order of [`Behind::outs`].
const OUTS: [&str; 18] = [
    "stock_extension:fan1",
    "stock_extension:fan2",
    "stock_extension:fan3",
    "stock_extension:white_led",
    "stock_extension:led_red",
    "stock_extension:led_green",
    "stock_extension:led_blue",
    "stock_extension:led_white",
    "stock_extension:usb_power",
    "stock_ac_controller:bed",
    "stock_ac_controller:bed_fan",
    "stock_ac_controller:psu_fan",
    "stock_ac_controller:led_red",
    "stock_ac_controller:led_green",
    "stock_ac_controller:led_blue",
    "stock_ac_controller:led_white",
    "stock_ac_controller:progress",
    // How often its white lights flash in a second, of a thousand. Not at all if that is nothing.
    "stock_extension:strobe",
];
const USB: usize = 8;
const BED: usize = 9;
const BED_FAN: usize = 10;
const LIGHT: usize = 12;
const STROBE: usize = 17;
/// What they say.
const READS: [&str; 9] = [
    "stock_extension:temperature",
    "stock_ac_controller:bed",
    "stock_ac_controller:mcu",
    "stock_extension:fan1",
    "stock_extension:fan2",
    "stock_extension:fan3",
    "stock_ac_controller:bed_fan1",
    "stock_ac_controller:bed_fan2",
    "stock_ac_controller:psu_fan",
];
/// From this one on it is how fast fans turn.
const TURNS: usize = 3;
/// Its sensors for filament: the one by itself, and those of eight tools.
const FEELS: &str = "stock_extension:filament";

/// What may be asked for of that by a job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    /// One of [`OUTS`].
    Out(usize),
    /// One of [`READS`].
    Read(usize),
    /// Which of the sensors for filament.
    Feel(usize),
}

/// Where a job is that is not on a pin of the board itself.
pub(crate) fn place(does: &Does, name: &str) -> Option<Place> {
    let of = |all: &[&str]| all.iter().position(|it| *it == name);
    match does {
        Does::Speaks(..) => of(&READS[..TURNS]).map(Place::Read),
        Does::Turns(..) => of(&READS[TURNS..]).map(|at| Place::Read(TURNS + at)),
        Does::Feels(_) => match name.strip_prefix(FEELS)? {
            "" => Some(Place::Feel(0)),
            which => {
                let which = which.parse().ok()?;
                (1..=8).contains(&which).then_some(Place::Feel(which))
            }
        },
        Does::Heats(_) => (name == OUTS[BED]).then_some(Place::Out(BED)),
        _ => of(&OUTS).filter(|at| *at != BED).map(Place::Out),
    }
}

/// The wire that they hang on: `[puppybus]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Behinds {
    /// The pin that says that the board speaks, and which level that is.
    pub speaks: (Pin, bool),
    /// Bits a second.
    pub baud: u32,
    /// What there is.
    pub set: Set,
}

/// How they are set up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Set {
    /// Whether what hangs on its second plug has power (a tool changer's head).
    pub power: bool,
    /// Whether the second is there.
    pub bed: bool,
    /// Whether a coil is that finds out where a nozzle is.
    pub coil: bool,
    /// Whether an MMU3 is.
    pub mmu: bool,
    /// Whether something may be that reads the tags of spools.
    pub tags: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Is it there already? Since when it may be silent.
    Look(u64),
    /// Its bootloader, and what is asked of that next.
    Boot(Boot),
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Boot {
    Version,
    Kind,
    MakeOut,
    Print,
    Start,
}

impl Boot {
    /// What that is called on the wire.
    fn number(self) -> u8 {
        match self {
            Self::Version => 0x00,
            Self::Kind => 0x03,
            Self::MakeOut => 0x0f,
            Self::Print => 0x0e,
            Self::Start => 0x05,
        }
    }
}

/// What has been asked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Boot(Boot),
    Status,
    Config([u16; CONFIG]),
    Nodes,
    BedStatus,
    BedConfig([u16; BED_CONFIG]),
    BedLight([u16; BED_LIGHT]),
    Digest,
    /// That the coil measures, or not.
    Coil(bool),
    /// What it has said.
    Fetch,
    Mmu(Talk),
    Tag(tag::Talk),
}

/// Something to say, how much of it there is, and how long to listen for the first byte of what comes back, and
/// after each, in microseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Says {
    bytes: [u8; MOST],
    len: u8,
    pub waits: [u32; 2],
    /// It is longer than one message to the board takes, or its answer is.
    pub is_long: bool,
}

impl Says {
    pub fn new() -> Self {
        Self {
            bytes: [0; MOST],
            len: 0,
            waits: [PATIENT[0], GAP],
            is_long: false,
        }
    }

    fn put(&mut self, bytes: &[u8]) {
        let from = usize::from(self.len);
        if let Some(to) = self.bytes.get_mut(from..from + bytes.len()) {
            to.copy_from_slice(bytes);
            self.len += bytes.len() as u8;
        }
    }

    /// Two parts, and how long to wait for the first byte of what comes back, if that is not as usual.
    pub fn of(first: &[u8], second: &[u8], waits: u32) -> Self {
        let mut out = Self::new();
        out.put(first);
        out.put(second);
        if waits > 0 {
            out.waits[0] = waits;
        }
        out.done()
    }

    fn done(mut self) -> Self {
        let crc = crc(self.bytes());
        self.put(&crc.to_le_bytes());
        self
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub fn reads(at: u8, from: u16, count: usize) -> Self {
        Self::asks((at, 4), from, count)
    }

    /// The same of registers of another kind.
    pub fn asks((at, kind): (u8, u8), from: u16, count: usize) -> Self {
        let mut out = Self::new();
        out.put(&[at, kind]);
        out.put(&from.to_be_bytes());
        out.put(&(count as u16).to_be_bytes());
        out.done()
    }

    pub fn writes(at: u8, from: u16, all: &[u16]) -> Self {
        let mut out = Self::new();
        out.put(&[at, 16]);
        out.put(&from.to_be_bytes());
        out.put(&(all.len() as u16).to_be_bytes());
        out.put(&[2 * all.len() as u8]);
        all.iter().for_each(|one| out.put(&one.to_be_bytes()));
        out.done()
    }
}

/// What everything on this wire ends with, the low byte first.
pub(crate) fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 != 0 { 0xa001 } else { 0 }
        })
    })
}

/// The registers that an answer has in it, if it is one to that.
pub(crate) fn registers<const N: usize>(at: u8, bytes: &[u8]) -> Option<[u16; N]> {
    values((at, 4), bytes)
}

/// The same of registers of any kind.
pub(crate) fn values<const N: usize>((at, kind): (u8, u8), bytes: &[u8]) -> Option<[u16; N]> {
    let (all, end) = bytes.split_at_checked(3 + 2 * N)?;
    let is_it = all[..3] == [at, kind, 2 * N as u8] && end == crc(all).to_le_bytes();
    let mut out = [0; N];
    for (to, two) in out.iter_mut().zip(all[3..].as_chunks::<2>().0) {
        *to = u16::from_be_bytes(*two);
    }
    is_it.then_some(out)
}

/// Whether that has been written.
pub(crate) fn is_written(at: u8, from: u16, count: usize, bytes: &[u8]) -> bool {
    let mut out = Says::new();
    out.put(&[at, 16]);
    out.put(&from.to_be_bytes());
    out.put(&(count as u16).to_be_bytes());
    out.done().bytes() == bytes
}

/// What something else has made out of some firmware and some salt.
pub type Print = [u8; 32];

/// Which firmware is asked for, and with which salt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Salt {
    /// What it is for, by Prusa's number.
    file: u16,
    /// What comes before it: four bytes, the lowest first.
    pub salt: u32,
}

impl Salt {
    /// For what heats the bed.
    pub fn bed(salt: u32) -> Self {
        Self {
            file: BED_FILE,
            salt,
        }
    }

    /// What that firmware is called in the file that Prusa's comes in.
    pub fn name(&self) -> &'static str {
        match self.file {
            BED_FILE => "puppies/fw-ac_controller.bin",
            TAG_FILE => "puppies/fw-anfc.bin",
            _ => "puppies/fw-tool_offset_sensor.bin",
        }
    }
}

/// How the coil is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Coil {
    /// Nobody has said that it is there.
    #[default]
    Away,
    /// It says nothing.
    Rests,
    /// What it had to say before is thrown away, until there is no more.
    Empties,
    /// It is to measure, and does.
    Begins,
    Says,
    /// It is told to stop, until it has heard that.
    Ends,
}

/// What it has said.
#[derive(Debug, Default)]
struct Heard {
    samples: Vec<i32>,
    /// Seconds between them, as it says.
    every: f32,
    /// When the first was, at the latest, in microseconds.
    from: f64,
    /// The number of its last message, and whether one is missing.
    last: Option<u8>,
    gaps: bool,
}

/// All that is known of them.
pub(crate) struct Behind {
    set: Set,
    /// What the machine has on them: what it does, and where.
    pub jobs: Vec<(Does, Place, bool)>,
    /// What they are to do: shares of all, but °C for the bed.
    outs: [f32; OUTS.len()],
    step: Step,
    /// What has been asked, and when; and nothing is before then.
    asked: Option<(Ask, u64)>,
    from: u64,
    silent: u8,
    /// The number that has to change, and when it last did here.
    activity: u16,
    status: Option<([u16; STATUS], u64)>,
    bed: Option<([u16; BED_STATUS], u64)>,
    /// Whether the second is there and what it is told gets there. And which list of what is there said so.
    is_bed_there: bool,
    nodes: Option<u16>,
    /// What they were told last, and when.
    told: Option<([u16; CONFIG], u64)>,
    bed_told: Option<[u16; BED_CONFIG]>,
    light_told: Option<[u16; BED_LIGHT]>,
    salt: [u8; 4],
    print: Print,
    /// What was made out for the salt that is asked for, or that nobody can.
    digest: Option<(Salt, Option<Print>)>,
    /// What is wrong with them: `BoardFault::Behind`.
    pub fault: Option<u8>,
    /// Since when the second is there, and whether nobody could say what firmware that is to have.
    there: u64,
    is_unknown: bool,
    /// Which was asked last of what is only read.
    turn: bool,
    /// Since when the first is there. The coil, whether somebody wants it to measure, and when that was last fetched.
    ready: u64,
    coil: Coil,
    listens: bool,
    until: u64,
    settled: bool,
    fetched: u64,
    heard: Heard,
    /// The board is to see to it that the coil stops if nobody fetches that any more, or no longer.
    pub guards: Option<bool>,
    pub mmu: Option<Mmu>,
    /// What reads the tags of spools, and whether it is there.
    pub tags: Option<Tags>,
    reads_tags: bool,
}

impl Behind {
    pub fn new(set: Set) -> Self {
        Self {
            set,
            jobs: Vec::new(),
            outs: [0.0; OUTS.len()],
            step: Step::Look(0),
            asked: None,
            from: 0,
            silent: 0,
            activity: 0,
            status: None,
            bed: None,
            is_bed_there: false,
            nodes: None,
            told: None,
            bed_told: None,
            light_told: None,
            salt: [0x4a, 0x91, 0x2c, 0xe7],
            print: [0; 32],
            digest: None,
            fault: None,
            there: 0,
            is_unknown: false,
            turn: false,
            ready: 0,
            coil: Coil::Away,
            listens: false,
            until: 0,
            settled: false,
            fetched: 0,
            heard: Heard::default(),
            guards: None,
            mmu: set.mmu.then(Mmu::new),
            tags: set.tags.then(Tags::new),
            reads_tags: false,
        }
    }

    /// The board that they hang on knows nothing any more.
    pub fn forget(&mut self) {
        let jobs = core::mem::take(&mut self.jobs);
        *self = Self {
            jobs,
            ..Self::new(self.set)
        };
    }

    /// They are all there, and everything that the machine needs of them is known.
    pub fn is_ready(&self, now: u64) -> bool {
        let reads = |place: &Place| match place {
            Place::Read(which @ ..TURNS) => self.reads(now, *which).is_some(),
            _ => true,
        };
        self.step == Step::Ready
            && self.jobs.iter().all(|(_, place, _)| reads(place))
            && self.has_coil(now)
    }

    /// It is there, or will not be. Before that nothing else may have the wire, as what makes it known is long.
    fn has_coil(&self, now: u64) -> bool {
        let waits = self.asks_for().is_some() || self.digest.is_some();
        !self.set.coil
            || self.settled
            || self.coil != Coil::Away
            || now.saturating_sub(self.ready) > COMES[usize::from(waits)]
    }

    /// Has the coil measure until then, unless somebody says something else before. `false` if there is none.
    pub fn listen(&mut self, until: u64) -> bool {
        self.heard = Heard::default();
        (self.listens, self.until) = (self.coil != Coil::Away, until);
        self.listens
    }

    /// Whether there is one.
    pub fn has(&self) -> bool {
        self.coil != Coil::Away
    }

    /// Whether it does, or is about to.
    pub fn listens(&self) -> bool {
        self.listens
    }

    /// How much it has said since, and whether none of it is missing.
    pub fn hears(&self) -> (usize, bool) {
        (self.heard.samples.len(), !self.heard.gaps)
    }

    /// All of that, how many seconds are between its samples, and when the first was at the latest, in microseconds.
    pub fn take_heard(&mut self) -> (Vec<i32>, f32, u64) {
        self.listens = false;
        let heard = core::mem::take(&mut self.heard);
        (heard.samples, heard.every, heard.from.max(0.0) as u64)
    }

    /// What has the coil stop.
    pub fn quiets() -> Says {
        Says::writes(COIL, 0x9000, &[0; COIL_CONFIG])
    }

    /// Notes what it has said, all of it before `now`.
    fn listens_to(&mut self, now: u64, bytes: &[u8]) {
        let heard = &mut self.heard;
        // A message: how long, by which number, and then what its samples are apart, the first, and the steps from
        // each to the next.
        let mut rest = bytes;
        while let [len, low, high, all @ ..] = rest {
            let Some((says, more)) = all.split_at_checked(usize::from(*len)) else {
                heard.gaps = true;
                return;
            };
            rest = more;
            if u16::from_le_bytes([*low, *high]) != COIL_SAYS {
                continue;
            }
            // Zeros at its end are left out.
            let at = |i: usize| says.get(i).copied().unwrap_or(0);
            let four = |i: usize| u32::from_le_bytes([at(i), at(i + 1), at(i + 2), at(i + 3)]);
            let number = at(0);
            if heard
                .last
                .is_some_and(|last| last.wrapping_add(1) != number)
            {
                heard.gaps = true;
            }
            heard.last = Some(number);
            // In microseconds, or how many there are in a second, 256 times that: the number says which.
            heard.every = match four(0) >> 8 {
                0 => heard.every,
                pace @ 25_600.. => 256.0 / pace as f32,
                pace => pace as f32 * 1e-6,
            };
            let mut sample = four(4) as i32;
            heard.samples.push(sample);
            for i in 0..usize::from(at(8)).min(27) {
                let step = i16::from_le_bytes([at(9 + 2 * i), at(10 + 2 * i)]);
                sample = sample.wrapping_add(step.into());
                heard.samples.push(sample);
            }
            // Nobody listens for longer.
            if heard.samples.len() > 1 << 16 {
                heard.samples.clear();
                heard.gaps = true;
            }
        }
        let from = now as f64 - heard.samples.len() as f64 * f64::from(heard.every) * 1e6;
        heard.from = match heard.from == 0.0 {
            true => from,
            false => heard.from.min(from),
        };
    }

    /// What there is to say to the coil, or to fetch of it.
    fn tends_coil(&mut self, now: u64) -> Option<(Ask, Says)> {
        self.listens &= now < self.until;
        let mut says = Says::reads(FIRST, 0x8100, QUEUE);
        says.waits[0] = FETCH;
        let fetch = (Ask::Fetch, says);
        let tell = |on: bool| {
            let says = Says::writes(COIL, 0x9000, &[0, u16::from(on)]);
            Some((Ask::Coil(on), says))
        };
        let is_due = now.saturating_sub(self.fetched) >= FETCHES;
        match (self.coil, self.listens) {
            (Coil::Rests, true) => {
                self.coil = Coil::Empties;
                Some(fetch)
            }
            (Coil::Empties, _) => Some(fetch),
            (Coil::Begins, _) => {
                // Should its answer get lost, it may say something all the same.
                self.guards = Some(true);
                tell(true)
            }
            (Coil::Says, false) => {
                self.coil = Coil::Ends;
                tell(false)
            }
            (Coil::Says | Coil::Ends, _) if is_due => Some(fetch),
            (Coil::Ends, _) => tell(false),
            _ => None,
        }
    }

    /// Whether anything is there of which the first has a list.
    fn has_nodes(&self) -> bool {
        self.set.bed || self.set.coil || self.set.tags
    }

    /// The board that they hang on cannot say as much at once as that takes.
    pub fn has_no_tags(&mut self) {
        (self.set.tags, self.tags) = (false, None);
    }

    /// The first has heard what it is to do.
    pub fn is_told(&self) -> bool {
        self.told.is_some()
    }

    /// It is waited for one of them.
    pub fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    /// What one of [`READS`] is, °C.
    pub fn reads(&self, now: u64, which: usize) -> Option<f32> {
        let bed = |i: usize| self.bed.map(|(all, at)| (all[i], at));
        let (value, at) = match which {
            0 => self.status.map(|(all, at)| (all[3], at)),
            1 => bed(1),
            2 => bed(0),
            _ => None,
        }?;
        (now.saturating_sub(at) < STALE[which.min(1)]).then_some(f32::from(value as i16) * 0.1)
    }

    /// How fast the fans on them turn, as `hs_cnc::Controller::set_turns` takes it.
    pub fn turns(&self, now: u64) -> impl Iterator<Item = (usize, u16)> {
        self.jobs.iter().filter_map(move |(does, place, _)| {
            let (Does::Turns(fan, _), Place::Read(which)) = (does, place) else {
                return None;
            };
            let (value, at) = match which - TURNS {
                i @ 0..3 => self.status.map(|(all, at)| (all[i], at)),
                i => self.bed.map(|(all, at)| (all[i], at)),
            }?;
            let is_new = now.saturating_sub(at) < STALE[0];
            let turns = value.min(u16::MAX - 1) + 1;
            Some((usize::from(*fan), if is_new { turns } else { UNKNOWN }))
        })
    }

    /// Whether there is filament in one of its sensors, if it says so.
    pub fn feels(&self, now: u64, which: usize) -> Option<bool> {
        let (all, at) = self.status?;
        let said = match which.checked_sub(1) {
            None => all[4],
            Some(tool) => all[5] >> (2 * tool) & 3,
        };
        // One that is not there, or has not been read yet, says nothing.
        let is_there = now.saturating_sub(at) < STALE[0] && (1..=2).contains(&said);
        is_there.then_some(said == 2)
    }

    /// The switches that are on them, for `hs_cnc::SWITCHES`.
    pub fn switches(&self, now: u64) -> impl Iterator<Item = (usize, bool)> {
        let jobs = self.jobs.iter().filter_map(move |(does, place, _)| {
            let (Does::Feels(at), Place::Feel(which)) = (does, place) else {
                return None;
            };
            Some((usize::from(*at), self.feels(now, *which)?))
        });
        jobs.filter(|(at, _)| *at < SWITCHES)
    }

    /// What to say if it takes too long until they are there.
    pub fn why(&self) -> u8 {
        match self.is_unknown {
            true => BEHIND_UNKNOWN,
            false => BEHIND_LOST,
        }
    }

    /// What the first asks for, as far as anybody here would know.
    fn asks_for(&self) -> Option<Salt> {
        let (all, _) = self.status?;
        let salt = Salt {
            file: all[9],
            salt: u32::from(all[10]) | u32::from(all[11]) << 16,
        };
        let is_ours = salt.file == BED_FILE
            || salt.file == COIL_FILE && self.set.coil
            || salt.file == TAG_FILE && self.set.tags;
        is_ours.then_some(salt)
    }

    /// The firmware that is to be made out, if that is waited for: its SHA-256 behind the salt.
    pub fn wants(&self) -> Option<Salt> {
        let is_new = |salt: &Salt| self.digest.is_none_or(|(known, _)| known != *salt);
        self.asks_for().filter(is_new)
    }

    /// What has come of that, or that nobody has that firmware.
    pub fn answer(&mut self, salt: Salt, print: Option<Print>) {
        if salt.file == BED_FILE {
            self.is_unknown = print.is_none();
        }
        self.digest = Some((salt, print));
    }

    /// What one is to do: a share of all, or °C.
    pub fn set(&mut self, at: usize, value: f32) {
        self.outs[at] = value;
    }

    fn config(&self) -> [u16; CONFIG] {
        let mut all = [0; CONFIG];
        for (to, share) in all.iter_mut().zip(&self.outs[..USB]) {
            *to = whole(*share);
        }
        all[8] = u16::from(self.outs[USB] > 0.5);
        all[9] = u16::from(self.set.power || self.set.mmu);
        // It is held in reset otherwise. With an INDX that is something else.
        all[10] = u16::from(self.set.mmu);
        all[11] = (self.outs[STROBE].clamp(0.0, 1.0) * 1000.0 + 0.5) as u16;
        all[12] = self.activity;
        all
    }

    fn bed_config(&self) -> [u16; BED_CONFIG] {
        [
            (self.outs[BED].clamp(0.0, 200.0) * 10.0) as u16,
            whole(self.outs[BED_FAN]),
            whole(self.outs[BED_FAN + 1]),
        ]
    }

    /// One colour, or how far something is in it.
    fn bed_light(&self) -> [u16; BED_LIGHT] {
        let mut all = [0; BED_LIGHT];
        for (to, share) in all[1..5].iter_mut().zip(&self.outs[LIGHT..]) {
            *to = whole(*share);
        }
        let progress = self.outs[LIGHT + 4];
        all[5] = (progress.clamp(0.0, 1.0) * 100.0) as u16;
        all[0] = match () {
            () if progress > 0.0 => 2,
            () => u16::from(all[1..5].iter().any(|colour| *colour > 0)),
        };
        all
    }

    /// What is to be asked now, if it is time for that. `hurries` while motors move, and `hushes` while the
    /// machine feels for something: hardly anything is asked then.
    pub fn next(&mut self, now: u64, hurries: bool, hushes: bool) -> Option<Says> {
        if self
            .asked
            .is_some_and(|(_, at)| now.saturating_sub(at) > LOST)
        {
            self.fails(now);
        }
        if self.asked.is_some() || now < self.from {
            return None;
        }
        self.settled |= self.step == Step::Ready && self.set.coil && self.has_coil(now);
        let (ask, mut says) = self.pick(now, hushes)?;
        if hurries && says.waits[0] == PATIENT[0] {
            says.waits[0] = PATIENT[1];
        }
        self.asked = Some((ask, now));
        Some(says)
    }

    fn pick(&mut self, now: u64, hushes: bool) -> Option<(Ask, Says)> {
        let status = (Ask::Status, Says::reads(FIRST, 0x8000, STATUS));
        match self.step {
            Step::Look(_) => return Some(status),
            Step::Boot(boot) => {
                let mut says = Says::new();
                says.put(&[LOADER, boot.number()]);
                match boot {
                    Boot::MakeOut => says.put(&self.salt),
                    Boot::Print => says.put(&[0, 32]),
                    Boot::Start => {
                        says.put(&self.salt);
                        says.put(&self.print);
                        says.waits[0] = LONG;
                    }
                    _ => {}
                }
                return Some((Ask::Boot(boot), says.done()));
            }
            Step::Ready => {}
        }
        // First what has to be heard by something that heats.
        let config = self.config();
        let since = |at: u64| now.saturating_sub(at);
        let tells = TELLS[usize::from(!self.set.bed)];
        let has_to = self.told.is_none_or(|(told, at)| {
            since(at) > tells || told[..12] != config[..12] && since(at) > APART && !hushes
        });
        if has_to {
            self.activity = self.activity.wrapping_add(1);
            let config = self.config();
            return Some((Ask::Config(config), Says::writes(FIRST, 0x9000, &config)));
        }
        if self.is_bed_there {
            let config = self.bed_config();
            if self.bed_told != Some(config) {
                let says = Says::writes(SECOND, 0x9000, &config);
                return Some((Ask::BedConfig(config), says));
            }
        }
        if let Some(asks) = self.tends_coil(now) {
            return Some(asks);
        }
        let (all, at) = self.status?;
        let every = LOOKS[usize::from(hushes)];
        let looks = since(at) > every;
        let bed_looks = self.is_bed_there && self.bed.is_none_or(|(_, at)| since(at) > every);
        if looks && (!bed_looks || self.turn) {
            self.turn = false;
            return Some(status);
        }
        if bed_looks {
            self.turn = true;
            let says = Says::reads(SECOND, 0x8000, BED_STATUS);
            return Some((Ask::BedStatus, says));
        }
        if hushes {
            return None;
        }
        if let Some((talk, says)) = self.mmu.as_mut().and_then(|mmu| mmu.next(now)) {
            return Some((Ask::Mmu(talk), says));
        }
        if self.has_nodes() && self.nodes != Some(all[14]) {
            return Some((Ask::Nodes, Says::reads(FIRST, 0x8200, NODES)));
        }
        if let Some((known, print)) = self.digest
            && self.asks_for() == Some(known)
            // It is too long for beside the head of an INDX, which has the wire once this is settled.
            && (known.file != COIL_FILE || !self.settled)
        {
            let mut out = [0; 20];
            out[..3].copy_from_slice(&all[9..12]);
            // Nobody has it, or that is what it is.
            out[3] = u16::from(print.is_none());
            let print = print.unwrap_or_default();
            for (to, two) in out[4..].iter_mut().zip(print.as_chunks::<2>().0) {
                *to = u16::from_le_bytes(*two);
            }
            return Some((Ask::Digest, Says::writes(FIRST, 0x9200, &out)));
        }
        if self.is_bed_there {
            let light = self.bed_light();
            if self.light_told != Some(light) {
                let says = Says::writes(SECOND, 0x9100, &light);
                return Some((Ask::BedLight(light), says));
            }
        }
        if self.reads_tags
            && let Some((talk, says)) = self.tags.as_mut().and_then(|tags| tags.next(now))
        {
            return Some((Ask::Tag(talk), says));
        }
        None
    }

    /// Nothing that makes sense has come of it.
    fn fails(&mut self, now: u64) {
        let asked = self.asked.take();
        if let (Some(mmu), Some((Ask::Mmu(_), _))) = (&mut self.mmu, asked) {
            // It may be off, or not be there, and all of the others are.
            return mmu.fails(now);
        }
        if let (Some(tags), Some((Ask::Tag(_), _))) = (&mut self.tags, asked) {
            return tags.fails(now);
        }
        self.silent = self.silent.saturating_add(1);
        self.from = now + AGAIN;
        match (self.step, asked) {
            // It may just have been started; or it waits for that.
            (Step::Look(until), _) if now >= until && self.silent >= 2 => {
                (self.step, self.silent) = (Step::Boot(Boot::Version), 0);
            }
            (Step::Look(_), _) => {}
            // This one is not answered at once, if at all.
            (Step::Boot(Boot::MakeOut), _) => self.goes_on(now, Boot::Print, MAKES_OUT),
            (Step::Boot(_), _) if self.silent >= SILENT => {
                self.begin();
                self.from = now + AGAIN;
                self.fault = Some(BEHIND_LOST);
            }
            (Step::Boot(Boot::Print), _) => self.from = now + 200_000,
            (Step::Boot(_), _) => {}
            // The second may be gone while the first is there.
            (Step::Ready, Some((Ask::BedStatus | Ask::BedConfig(_) | Ask::BedLight(_), _))) => {
                (self.is_bed_there, self.nodes) = (false, None);
                (self.bed_told, self.light_told) = (None, None);
            }
            // It may have stopped, or not.
            (Step::Ready, Some((Ask::Coil(true), _))) => {
                (self.coil, self.listens) = (Coil::Ends, false);
            }
            (Step::Ready, _) if self.silent >= SILENT => self.begin(),
            (Step::Ready, _) => {}
        }
    }

    fn goes_on(&mut self, now: u64, boot: Boot, after: u64) {
        (self.step, self.from, self.silent) = (Step::Boot(boot), now + after, 0);
    }

    /// It is looked for from the start.
    fn begin(&mut self) {
        let (jobs, activity) = (core::mem::take(&mut self.jobs), self.activity);
        *self = Self {
            jobs,
            activity,
            outs: self.outs,
            fault: self.fault,
            is_unknown: self.is_unknown,
            status: self.status,
            settled: self.settled,
            ..Self::new(self.set)
        };
    }

    /// What came back, if anything did.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) {
        let Some((ask, _)) = self.asked else { return };
        if self.takes(now, ask, bytes).is_none() {
            return self.fails(now);
        }
        (self.asked, self.silent) = (None, 0);
    }

    fn takes(&mut self, now: u64, ask: Ask, bytes: &[u8]) -> Option<()> {
        let written = |at, from, count: usize| is_written(at, from, count, bytes).then_some(());
        match ask {
            Ask::Status => {
                self.status = Some((registers(FIRST, bytes)?, now));
                if matches!(self.step, Step::Look(_)) {
                    (self.step, self.ready) = (Step::Ready, now);
                }
            }
            Ask::Config(config) => {
                written(FIRST, 0x9000, CONFIG)?;
                self.told = Some((config, now));
            }
            Ask::Nodes => {
                let all: [u16; NODES] = registers(FIRST, bytes)?;
                self.nodes = Some(all[0]);
                let was = self.is_bed_there;
                self.is_bed_there = all[1..].contains(&(BED_NODE << 8 | READY));
                if self.is_bed_there && !was {
                    self.there = now;
                    (self.bed_told, self.light_told) = (None, None);
                }
                let reads = all[1..].contains(&(TAG_NODE << 8 | READY));
                if reads != self.reads_tags {
                    // It knows nothing any more, or is gone.
                    self.reads_tags = reads;
                    self.tags = self.set.tags.then(Tags::new);
                }
                let has = all[1..].contains(&(COIL_NODE << 8 | READY));
                if !has {
                    (self.coil, self.listens) = (Coil::Away, false);
                } else if self.coil == Coil::Away {
                    // It may still say something that nobody has asked for.
                    self.coil = Coil::Ends;
                }
            }
            Ask::BedStatus => {
                let all: [u16; BED_STATUS] = registers(SECOND, bytes)?;
                self.bed = Some((all, now));
                let mut faults = u32::from(all[6]) | u32::from(all[7]) << 16;
                if now.saturating_sub(self.there) < SETTLES {
                    faults &= !UNHEARD;
                }
                if faults != 0 {
                    self.fault = Some(faults.trailing_zeros() as u8);
                }
            }
            Ask::BedConfig(config) => {
                written(SECOND, 0x9000, BED_CONFIG)?;
                self.bed_told = Some(config);
            }
            Ask::BedLight(light) => {
                written(SECOND, 0x9100, BED_LIGHT)?;
                self.light_told = Some(light);
            }
            Ask::Digest => {
                written(FIRST, 0x9200, 20)?;
                // It is asked for again if that is not enough.
                self.digest = None;
                if let Some((all, _)) = &mut self.status {
                    all[9] = 0;
                }
            }
            Ask::Coil(on) => {
                written(COIL, 0x9000, COIL_CONFIG)?;
                self.fetched = now;
                if on {
                    self.coil = Coil::Says;
                } else {
                    (self.coil, self.guards) = (Coil::Rests, Some(false));
                }
            }
            Ask::Fetch => {
                let all: [u16; QUEUE] = registers(FIRST, bytes)?;
                self.fetched = now;
                let said: Vec<u8> = all[2..].iter().flat_map(|two| two.to_le_bytes()).collect();
                let said = &said[..usize::from(all[1]).min(said.len())];
                match self.coil {
                    Coil::Empties if said.is_empty() => self.coil = Coil::Begins,
                    Coil::Says => {
                        self.listens_to(now, said);
                        self.guards = Some(true);
                    }
                    _ => {}
                }
            }
            Ask::Mmu(talk) => self.mmu.as_mut()?.takes(now, talk, bytes)?,
            Ask::Tag(talk) => self.tags.as_mut()?.takes(now, talk, bytes)?,
            Ask::Boot(boot) => return self.boots(now, boot, bytes),
        }
        Some(())
    }

    /// What its bootloader has said.
    fn boots(&mut self, now: u64, boot: Boot, bytes: &[u8]) -> Option<()> {
        let len = usize::from(*bytes.get(2)?);
        let (all, end) = bytes.split_at_checked(3 + len)?;
        let is_well = all[..2] == [LOADER, 0] && end == crc(all).to_le_bytes();
        let body = is_well.then_some(&all[3..])?;
        match boot {
            Boot::Version => self.goes_on(now, Boot::Kind, 0),
            Boot::Kind => {
                let is_it = body.first() == Some(&KIND);
                // It has something to start, too.
                let has = body.get(7..11)?.iter().any(|byte| *byte != 0);
                (is_it && has).then_some(())?;
                self.goes_on(now, Boot::MakeOut, 0);
            }
            Boot::MakeOut => self.goes_on(now, Boot::Print, MAKES_OUT),
            Boot::Print => {
                self.print = body.try_into().ok()?;
                self.goes_on(now, Boot::Start, 0);
            }
            Boot::Start => {
                (body.first() == Some(&1)).then_some(())?;
                (self.step, self.from) = (Step::Look(now + STARTS), now + AGAIN);
            }
        }
        Some(())
    }
}

/// A share as they take it.
fn whole(share: f32) -> u16 {
    (share.clamp(0.0, 1.0) * 255.0 + 0.5) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both, as Prusa's own code has them: what each has been told, and what they say.
    struct Made {
        /// Whether the first has been started, and what its bootloader is at.
        runs: bool,
        config: [u16; CONFIG],
        bed: [u16; BED_CONFIG],
        nodes: u16,
        wants: Option<u32>,
        said: Vec<u8>,
    }

    fn sealed(bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        out.extend(crc(bytes).to_le_bytes());
        out
    }

    impl Made {
        fn new(runs: bool) -> Self {
            Self {
                runs,
                config: [0; CONFIG],
                bed: [0; BED_CONFIG],
                nodes: 0x101,
                wants: None,
                said: Vec::new(),
            }
        }

        fn says(&mut self, all: &[u8]) -> Vec<u8> {
            let (bytes, end) = all.split_at(all.len() - 2);
            assert_eq!(end, crc(bytes).to_le_bytes());
            self.said.push(bytes[1]);
            let reads = |at: u8, all: &[u16]| {
                let mut out = Vec::from([at, 4, 2 * all.len() as u8]);
                all.iter().for_each(|one| out.extend(one.to_be_bytes()));
                sealed(&out)
            };
            let place = || u16::from_be_bytes([bytes[2], bytes[3]]);
            let two = |i: usize| u16::from_be_bytes([bytes[7 + 2 * i], bytes[8 + 2 * i]]);
            match (bytes[0], bytes[1]) {
                (LOADER, 0) if !self.runs => sealed(&[LOADER, 0, 2, 3, 2]),
                (LOADER, 3) if !self.runs => {
                    sealed(&[LOADER, 0, 11, 44, 0, 37, 0, 3, 0, 3, 0, 1, 0x40, 0])
                }
                (LOADER, 15) if !self.runs => Vec::new(),
                (LOADER, 14) if !self.runs => {
                    let mut out = Vec::from([LOADER, 0, 32]);
                    out.extend([7; 32]);
                    sealed(&out)
                }
                (LOADER, 5) if !self.runs => {
                    self.runs = bytes[6..] == [7; 32];
                    sealed(&[LOADER, 0, 1, u8::from(self.runs)])
                }
                (FIRST, 4) if self.runs => match place() {
                    0x8000 => {
                        let mut all = [0; STATUS];
                        all[3] = 312;
                        all[5] = 0b10_01;
                        if let Some(salt) = self.wants {
                            all[9..12].copy_from_slice(&[1, salt as u16, (salt >> 16) as u16]);
                        }
                        all[14] = self.nodes;
                        reads(FIRST, &all)
                    }
                    _ => {
                        let mut all = [0; NODES];
                        (all[0], all[3]) = (self.nodes, self.nodes);
                        reads(FIRST, &all)
                    }
                },
                (SECOND, 4) if self.nodes == 0x103 => reads(SECOND, &[401, 603, 0, 0, 0, 0, 0, 0]),
                (at, 16) if self.runs => {
                    match (at, place()) {
                        (FIRST, 0x9000) => self.config = core::array::from_fn(two),
                        (SECOND, 0x9000) => self.bed = core::array::from_fn(two),
                        (FIRST, 0x9200) => {
                            assert_eq!([two(0), two(3)], [1, 0]);
                            assert_eq!(two(4), u16::from_le_bytes([9, 9]));
                            self.wants = None;
                            self.nodes = 0x103;
                        }
                        _ => {}
                    }
                    sealed(&bytes[..6])
                }
                _ => Vec::new(),
            }
        }
    }

    fn runs(it: &mut Behind, made: &mut Made, now: &mut u64, ms: u64) {
        for _ in 0..ms {
            *now += 1000;
            if let Some(says) = it.next(*now, false, false) {
                let answer = made.says(says.bytes());
                it.hear(*now, &answer);
            }
        }
    }

    const SET: Set = Set {
        power: false,
        bed: true,
        coil: false,
        mmu: false,
        tags: false,
    };

    #[test]
    fn what_is_said_there_ends_as_it_should() {
        // As in the Modbus specification.
        assert_eq!(crc(&[0x02, 0x07]).to_le_bytes(), [0x41, 0x12]);
        let says = Says::reads(FIRST, 0x8000, STATUS);
        assert_eq!(says.bytes()[..6], [0x21, 4, 0x80, 0, 0, 15]);
    }

    #[test]
    fn it_is_started_and_does_what_it_is_told() {
        let (mut it, mut made, mut now) = (Behind::new(SET), Made::new(false), 0);
        it.jobs
            .push((Does::Speaks(1, [0.0; 2]), Place::Read(1), false));
        runs(&mut it, &mut made, &mut now, 3000);
        assert!(made.runs && !it.is_ready(now) && it.fault.is_none());
        assert_eq!(it.reads(now, 0), Some(31.2));
        assert_eq!(
            (it.feels(now, 1), it.feels(now, 2)),
            (Some(false), Some(true))
        );
        assert_eq!(it.feels(now, 0), None);
        // The second is not listened to before somebody knows its firmware.
        made.wants = Some(0x1234_5678);
        runs(&mut it, &mut made, &mut now, 300);
        assert_eq!(
            (it.wants(), it.reads(now, 1)),
            (Some(Salt::bed(0x1234_5678)), None)
        );
        it.answer(Salt::bed(0x1234_5678), Some([9; 32]));
        it.set(0, 0.5);
        it.set(BED, 60.0);
        runs(&mut it, &mut made, &mut now, 1000);
        assert!(it.is_ready(now) && it.wants().is_none());
        assert_eq!(it.reads(now, 1), Some(60.3));
        assert_eq!((made.config[0], made.bed[0]), (128, 600));
        // It hears that this is still there: more than once a second something changes.
        for _ in 0..20 {
            let before = made.config[12];
            runs(&mut it, &mut made, &mut now, 400);
            assert_ne!(made.config[12], before);
        }
        // Even while the machine feels for something, when nothing else is said.
        made.said.clear();
        for _ in 0..1000 {
            now += 1000;
            if let Some(says) = it.next(now, true, true) {
                let answer = made.says(says.bytes());
                it.hear(now, &answer);
            }
        }
        assert!((4..=7).contains(&made.said.len()), "{:?}", made.said);
    }

    #[test]
    fn it_is_started_again_after_it_was_gone() {
        let (mut it, mut made, mut now) = (Behind::new(SET), Made::new(true), 0);
        made.nodes = 0x103;
        runs(&mut it, &mut made, &mut now, 1000);
        assert_eq!(it.reads(now, 1), Some(60.3));
        it.set(BED, 60.0);
        (made.runs, made.nodes) = (false, 0x101);
        runs(&mut it, &mut made, &mut now, 1600);
        assert_eq!((it.reads(now, 0), it.reads(now, 1)), (Some(31.2), None));
        runs(&mut it, &mut made, &mut now, 3000);
        assert!(made.runs && it.reads(now, 0).is_some());
        // Nobody there at all.
        let mut it = Behind::new(SET);
        for _ in 0..3000 {
            now += 1000;
            if it.next(now, false, false).is_some() {
                it.hear(now, &[]);
            }
        }
        assert_eq!(it.fault, Some(BEHIND_LOST));
    }
}
