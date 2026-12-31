// SPDX-License-Identifier: AGPL-3.0-or-later

//! Made from proto/shop.proto by `cargo run -p hs-wire --example make`: change that, not this.

#![allow(missing_docs, clippy::all, unused_imports, unused_variables, unused_mut)]

use alloc::string::String;
use alloc::vec::Vec;

use hs_proto::{Number, Owned, To, put_bytes, put_fixed32, put_fixed64, put_i32, put_length, put_message, put_u64, some_bytes, some_u64, unsigned};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind(pub u32);

impl Kind {
    pub const PRINTER: Self = Self(0);
    pub const MILL: Self = Self(1);
    pub const LASER: Self = Self(2);
    /// Picks parts up and puts them down. Since version 3.
    pub const NEEDLE: Self = Self(3);
}

/// What a slicer is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Role(pub u32);

impl Role {
    /// From models to prints.
    pub const ROLE_PRINTS: Self = Self(0);
    /// From models and drawings to the G-code of a mill.
    pub const ROLE_MILLS: Self = Self(1);
    /// Not one that slices: it reads files that others do not, such as STEP, as models.
    pub const ROLE_READS: Self = Self(2);
    /// From drawings to the G-code of a laser cutter.
    pub const ROLE_CUTS: Self = Self(3);
    /// No program: the printers and the filaments that the app knows.
    pub const ROLE_LISTS: Self = Self(4);
    /// From the files of a circuit board to the G-code of a mill, and from its list of parts to that
    /// of a machine with a needle.
    pub const ROLE_BOARDS: Self = Self(5);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct How(pub u32);

impl How {
    pub const FREE: Self = Self(0);
    pub const WORKS: Self = Self(1);
    /// It is done, and somebody has to take it off.
    pub const EMPTY: Self = Self(2);
    pub const FILAMENT: Self = Self(3);
    /// It has stopped, or something did not come out.
    pub const TROUBLE: Self = Self(4);
    /// Something else that a person has to see to.
    pub const ASKS: Self = Self(5);
    pub const RESTS: Self = Self(6);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome(pub u32);

impl Outcome {
    pub const AGAIN: Self = Self(0);
    pub const MADE: Self = Self(1);
    pub const HELD: Self = Self(2);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    /// `PLA`, `PETG` and so on.
    pub kind: String,
    /// `#rrggbb`, or nothing.
    pub colour: String,
    /// What is special about how it looks: `silk`, `matte` and so on, or nothing.
    pub finish: String,
}

impl Material {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Material {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.kind),
            18 => To::Text(&mut self.colour),
            26 => To::Text(&mut self.finish),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.kind.as_bytes());
        some_bytes(out, 2, self.colour.as_bytes());
        some_bytes(out, 3, self.finish.as_bytes());
    }
}

/// A machine as all devices name it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    /// 8 bytes, or zeros for the device itself.
    pub device: Vec<u8>,
    /// The number that its device gave it.
    pub number: u32,
}

impl Machine {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Machine {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.device),
            16 => To::U32(&mut self.number),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.device);
        some_u64(out, 2, u64::from(self.number));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machines {
    pub machines: Vec<Machine>,
}

impl Machines {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for Machines {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => { self.machines.push(Default::default()); To::Message(self.machines.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        for v in &self.machines { put_message(out, 1, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wish {
    pub kind: String,
    pub colour: String,
    pub machine: Option<Machine>,
    /// Any of these will do, the first one best, in place of the two above. Those of another kind
    /// than a file was sliced for are not for that file.
    pub any: Vec<Material>,
    /// How far a colour may be from the one that is asked for: 0 for that very one.
    pub near: u32,
    /// Only on a machine that has it on. Nobody is asked to change what is on one.
    pub as_loaded: bool,
    /// For a file that prints with several filaments: these in place of its own, in the order of
    /// `Needs.filaments`. An empty one stands for the file's.
    pub each: Vec<Material>,
    /// A machine with one place for filament may make it as well: a person changes it each time.
    pub by_hand: bool,
}

impl Wish {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Wish {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.kind),
            18 => To::Text(&mut self.colour),
            26 => To::Message(self.machine.get_or_insert_with(Default::default)),
            34 => { self.any.push(Default::default()); To::Message(self.any.last_mut()?) }
            40 => To::U32(&mut self.near),
            48 => To::Bool(&mut self.as_loaded),
            58 => { self.each.push(Default::default()); To::Message(self.each.last_mut()?) }
            64 => To::Bool(&mut self.by_hand),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.kind.as_bytes());
        some_bytes(out, 2, self.colour.as_bytes());
        if let Some(v) = &self.machine { put_message(out, 3, v); }
        for v in &self.any { put_message(out, 4, v); }
        some_u64(out, 5, u64::from(self.near));
        some_u64(out, 6, u64::from(self.as_loaded));
        for v in &self.each { put_message(out, 7, v); }
        some_u64(out, 8, u64::from(self.by_hand));
    }
}

/// What a file asks of a machine. Lengths in millimetres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Needs {
    /// The lowest version of this protocol (`Hello.highest`) whose machines know enough to make
    /// it. A machine that is older leaves it to others. So whoever adds something here that must
    /// not be passed over raises this in the files that have it.
    pub version: u32,
    pub kind: Kind,
    pub model: String,
    /// X, Y and Z.
    pub min: Vec<f32>,
    pub max: Vec<f32>,
    pub reach: f32,
    /// Micrometres.
    pub layer: u32,
    pub nozzle: u32,
    pub material: Option<Material>,
    /// The nozzle and the bed, °C.
    pub heat: Vec<f32>,
    pub filament: f32,
    pub seconds: u32,
    /// Turns a minute, or the highest number behind an `S` for a laser.
    pub spindle: f32,
    pub tools: u32,
    /// Where a laser has its beam on: the lowest X and Y, and the highest.
    pub lit: Vec<f32>,
    /// What a laser's sheet is, for whoever lays it in.
    pub sheet: String,
    /// Of a mill: what its tools are called, in their order, each on a line.
    pub bits: String,
    /// Which cameras it looks through: 1 for one that looks up at the needle, 2 for one that looks
    /// down, or both added up.
    pub eyes: u32,
    /// Every filament that it prints with, in the order in which it does so first. Nothing if the
    /// file never says which.
    pub filaments: Vec<Strand>,
    /// How often it goes from one to another.
    pub changes: u32,
    /// It hands the number of a filament to a macro, so each has to be where the file has it.
    pub tied: bool,
}

impl Needs {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 21;
}

impl Owned for Needs {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.version),
            16 => To::U32(&mut self.kind.0),
            26 => To::Text(&mut self.model),
            37 | 34 => To::F32s(&mut self.min),
            45 | 42 => To::F32s(&mut self.max),
            53 => To::F32(&mut self.reach),
            56 => To::U32(&mut self.layer),
            64 => To::U32(&mut self.nozzle),
            74 => To::Message(self.material.get_or_insert_with(Default::default)),
            85 | 82 => To::F32s(&mut self.heat),
            93 => To::F32(&mut self.filament),
            96 => To::U32(&mut self.seconds),
            109 => To::F32(&mut self.spindle),
            112 => To::U32(&mut self.tools),
            125 | 122 => To::F32s(&mut self.lit),
            130 => To::Text(&mut self.sheet),
            138 => To::Text(&mut self.bits),
            144 => To::U32(&mut self.eyes),
            154 => { self.filaments.push(Default::default()); To::Message(self.filaments.last_mut()?) }
            160 => To::U32(&mut self.changes),
            168 => To::Bool(&mut self.tied),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.version));
        some_u64(out, 2, u64::from(self.kind.0));
        some_bytes(out, 3, self.model.as_bytes());
        f32::put_all(out, 4, &self.min);
        f32::put_all(out, 5, &self.max);
        if self.reach.to_bits() != 0 { put_fixed32(out, 6, self.reach.to_bits()); }
        some_u64(out, 7, u64::from(self.layer));
        some_u64(out, 8, u64::from(self.nozzle));
        if let Some(v) = &self.material { put_message(out, 9, v); }
        f32::put_all(out, 10, &self.heat);
        if self.filament.to_bits() != 0 { put_fixed32(out, 11, self.filament.to_bits()); }
        some_u64(out, 12, u64::from(self.seconds));
        if self.spindle.to_bits() != 0 { put_fixed32(out, 13, self.spindle.to_bits()); }
        some_u64(out, 14, u64::from(self.tools));
        f32::put_all(out, 15, &self.lit);
        some_bytes(out, 16, self.sheet.as_bytes());
        some_bytes(out, 17, self.bits.as_bytes());
        some_u64(out, 18, u64::from(self.eyes));
        for v in &self.filaments { put_message(out, 19, v); }
        some_u64(out, 20, u64::from(self.changes));
        some_u64(out, 21, u64::from(self.tied));
    }
}

/// One of the filaments of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strand {
    /// Its number in the file: that behind a `T`.
    pub number: u32,
    pub material: Option<Material>,
    /// In mm.
    pub length: f32,
}

impl Strand {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Strand {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.number),
            18 => To::Message(self.material.get_or_insert_with(Default::default)),
            29 => To::F32(&mut self.length),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.number));
        if let Some(v) = &self.material { put_message(out, 2, v); }
        if self.length.to_bits() != 0 { put_fixed32(out, 3, self.length.to_bits()); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub id: u32,
    pub name: String,
    pub len: u32,
    pub needs: Option<Needs>,
    /// What it was sliced for, if it was.
    pub only: Option<Machines>,
    /// What devices call it: 68 bytes, with its length and the key to it.
    pub shared: Vec<u8>,
    /// What the machines in `only` can do, in a `List`: other groups do not know them, and one
    /// that is the same model and can do the same will do as well.
    pub like: Vec<Station>,
}

impl File {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for File {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.id),
            18 => To::Text(&mut self.name),
            24 => To::U32(&mut self.len),
            34 => To::Message(self.needs.get_or_insert_with(Default::default)),
            42 => To::Message(self.only.get_or_insert_with(Default::default)),
            50 => To::Bytes(&mut self.shared),
            58 => { self.like.push(Default::default()); To::Message(self.like.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.id));
        some_bytes(out, 2, self.name.as_bytes());
        some_u64(out, 3, u64::from(self.len));
        if let Some(v) = &self.needs { put_message(out, 4, v); }
        if let Some(v) = &self.only { put_message(out, 5, v); }
        some_bytes(out, 6, &self.shared);
        for v in &self.like { put_message(out, 7, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub id: u32,
    pub name: String,
    pub copies: u32,
    pub made: u32,
    pub held: bool,
    pub wish: Option<Wish>,
    /// Any one of them makes it.
    pub files: Vec<u32>,
    /// How many are made for each of the package, the first first. What is missing here of `made`
    /// is for the first that lacks one.
    pub sets: Vec<u32>,
    /// Which parts of an assembly each of it is, if several lie on one bed or sheet.
    pub pieces: Vec<OfAssembly>,
}

impl Part {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 9;
}

impl Owned for Part {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.id),
            18 => To::Text(&mut self.name),
            24 => To::U32(&mut self.copies),
            32 => To::U32(&mut self.made),
            40 => To::Bool(&mut self.held),
            50 => To::Message(self.wish.get_or_insert_with(Default::default)),
            56 | 58 => To::U32s(&mut self.files),
            64 | 66 => To::U32s(&mut self.sets),
            74 => { self.pieces.push(Default::default()); To::Message(self.pieces.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.id));
        some_bytes(out, 2, self.name.as_bytes());
        some_u64(out, 3, u64::from(self.copies));
        some_u64(out, 4, u64::from(self.made));
        some_u64(out, 5, u64::from(self.held));
        if let Some(v) = &self.wish { put_message(out, 6, v); }
        u32::put_all(out, 7, &self.files);
        u32::put_all(out, 8, &self.sets);
        for v in &self.pieces { put_message(out, 9, v); }
    }
}

/// Some of one part of an assembly: `docs/assembly.md`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfAssembly {
    /// As the assembly's file calls it.
    pub part: String,
    pub count: u32,
}

impl OfAssembly {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for OfAssembly {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.part),
            16 => To::U32(&mut self.count),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.part.as_bytes());
        some_u64(out, 2, u64::from(self.count));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub id: u32,
    pub name: String,
    pub copies: u32,
    pub held: bool,
    pub rank: i32,
    pub parts: Vec<Part>,
    /// The assembly that it was made from, with its instructions: a file, or 0.
    pub book: u32,
}

impl Package {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for Package {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.id),
            18 => To::Text(&mut self.name),
            24 => To::U32(&mut self.copies),
            32 => To::Bool(&mut self.held),
            40 => To::I32(&mut self.rank),
            50 => { self.parts.push(Default::default()); To::Message(self.parts.last_mut()?) }
            56 => To::U32(&mut self.book),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.id));
        some_bytes(out, 2, self.name.as_bytes());
        some_u64(out, 3, u64::from(self.copies));
        some_u64(out, 4, u64::from(self.held));
        some_u64(out, 5, unsigned(self.rank));
        for v in &self.parts { put_message(out, 6, v); }
        some_u64(out, 7, u64::from(self.book));
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// A full roll, in mm.
    pub full: f32,
    /// Grams a metre.
    pub weight: f32,
}

impl Size {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Size {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::F32(&mut self.full),
            21 => To::F32(&mut self.weight),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.full.to_bits() != 0 { put_fixed32(out, 1, self.full.to_bits()); }
        if self.weight.to_bits() != 0 { put_fixed32(out, 2, self.weight.to_bits()); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roll {
    /// Four letters and digits.
    pub id: String,
    pub material: Option<Material>,
    pub name: String,
    pub size: Option<Size>,
    /// In mm. Not there if nobody knows.
    pub left: Option<f32>,
    pub told: bool,
    /// The number of the tag on it (OpenPrintTag), if there is one: 8 bytes.
    pub tag: Vec<u8>,
    /// How hot the nozzle is to be for it, °C, if its tag says so.
    pub hot: f32,
}

impl Roll {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Roll {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.id),
            18 => To::Message(self.material.get_or_insert_with(Default::default)),
            26 => To::Text(&mut self.name),
            34 => To::Message(self.size.get_or_insert_with(Default::default)),
            45 => To::F32(self.left.get_or_insert_with(Default::default)),
            48 => To::Bool(&mut self.told),
            58 => To::Bytes(&mut self.tag),
            69 => To::F32(&mut self.hot),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.id.as_bytes());
        if let Some(v) = &self.material { put_message(out, 2, v); }
        some_bytes(out, 3, self.name.as_bytes());
        if let Some(v) = &self.size { put_message(out, 4, v); }
        if let Some(v) = &self.left { put_fixed32(out, 5, v.to_bits()); }
        some_u64(out, 6, u64::from(self.told));
        some_bytes(out, 7, &self.tag);
        if self.hot.to_bits() != 0 { put_fixed32(out, 8, self.hot.to_bits()); }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Label {
    /// In mm.
    pub width: u32,
    pub height: u32,
}

impl Label {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Label {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.width),
            16 => To::U32(&mut self.height),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.width));
        some_u64(out, 2, u64::from(self.height));
    }
}

/// One version of a slicer: `docs/slicer.md`. Whoever makes it signs these bytes as they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    /// The oldest interface that it can do with.
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub serial: u32,
    /// SHA-256 of the slicer.
    pub sha: Vec<u8>,
    /// What devices call it.
    pub pack: Vec<u8>,
    pub name: String,
    pub version: String,
    /// There is one of each at most on a device.
    pub role: Role,
}

impl Release {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 9;
}

impl Owned for Release {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.major),
            16 => To::U32(&mut self.minor),
            24 => To::U32(&mut self.patch),
            32 => To::U32(&mut self.serial),
            42 => To::Bytes(&mut self.sha),
            50 => To::Bytes(&mut self.pack),
            58 => To::Text(&mut self.name),
            66 => To::Text(&mut self.version),
            72 => To::U32(&mut self.role.0),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.major));
        some_u64(out, 2, u64::from(self.minor));
        some_u64(out, 3, u64::from(self.patch));
        some_u64(out, 4, u64::from(self.serial));
        some_bytes(out, 5, &self.sha);
        some_bytes(out, 6, &self.pack);
        some_bytes(out, 7, self.name.as_bytes());
        some_bytes(out, 8, self.version.as_bytes());
        some_u64(out, 9, u64::from(self.role.0));
    }
}

/// What `Request::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum RequestWhat {
    /// Answered with JSON: everything there is to show.
    Look,
    /// Answered with a number: the file's.
    BeginFile(BeginFile),
    FilePiece(FilePiece),
    /// Answered with JSON: what it needs.
    EndFile(EndFile),
    /// Answered with a number: the package's.
    Add(Package),
    ChangePackage(ChangePackage),
    ChangePart(ChangePart),
    Clear(Clear),
    Command(Command),
    /// Answered with text if a roll was put on: its name.
    Filament(Filament),
    /// Answered with a piece.
    ReadFile(ReadFile),
    ReadPart(ReadPart),
    /// The queue of a card that is not in.
    ForgetAway,
    /// Answered with a number, the machine's, or with what is wrong.
    SetUp(SetUp),
    TakeAway(OfMachine),
    /// Answered with text.
    Settings(OfMachine),
    /// Answered with JSON, if there is no material in it.
    Barcode(Barcode),
    /// Answered with a number, to ask for the answer with.
    PassOn(PassOn),
    /// Answered with what the other device answered.
    AnswerOf(Ticket),
    /// Answered with a number: 1 if it is wanted.
    OfferSlicer(OfferSlicer),
    GiveSlicer(GiveSlicer),
    /// Answered with JSON.
    Rolls,
    ForgetRoll(OfRoll),
    RollLeft(OfRoll),
    /// Zeros for none.
    Label(Label),
    /// Whether nothing can be pressed on the machine's own screen but what stops everything.
    LockScreen(bool),
    /// Answered with JSON: the time lapses that there are.
    Lapses,
    /// One of this device's, by its file.
    ForgetLapse(u32),
    /// Those of a device that is gone: 8 bytes.
    ForgetLapsesOf(Vec<u8>),
    /// One of another device's: from then on it is on its way here, to be read with
    /// `read_file`.
    FetchLapse(u32),
    /// Another device that is a camera and looks at the first machine; with no `camera`, none.
    LookThrough(Through),
    /// A file of the group's queue that is not here: from then on it is on its way, to be read
    /// with `read_file`.
    FetchFile(u32),
    /// For a device without a card: a slicer that another device has (a `Role`). From then on
    /// it is on its way.
    GetSlicer(u32),
    /// Something about a job, whichever printer it was added on.
    ChangeJob(ChangeJob),
    /// Answered with JSON: the jobs of all printers, in their order.
    Line(Page),
    /// Answered with a number: all printers are asked how they stand.
    Survey(Survey),
    /// Answered with JSON: what has come of that so far.
    Surveyed(u32),
    Sight(Sight),
    /// Answered with JSON: what sensors have measured, sample by sample.
    Recordings,
    /// One of those.
    ForgetRecording(u32),
    Tongue(Tongue),
}

impl RequestWhat {
    pub const LOOK: u32 = 1;
    pub const BEGIN_FILE: u32 = 2;
    pub const FILE_PIECE: u32 = 3;
    pub const END_FILE: u32 = 4;
    pub const ADD: u32 = 5;
    pub const CHANGE_PACKAGE: u32 = 6;
    pub const CHANGE_PART: u32 = 7;
    pub const CLEAR: u32 = 8;
    pub const COMMAND: u32 = 9;
    pub const FILAMENT: u32 = 10;
    pub const READ_FILE: u32 = 11;
    pub const READ_PART: u32 = 12;
    pub const FORGET_AWAY: u32 = 13;
    pub const SET_UP: u32 = 14;
    pub const TAKE_AWAY: u32 = 15;
    pub const SETTINGS: u32 = 16;
    pub const BARCODE: u32 = 17;
    pub const PASS_ON: u32 = 18;
    pub const ANSWER_OF: u32 = 19;
    pub const OFFER_SLICER: u32 = 20;
    pub const GIVE_SLICER: u32 = 21;
    pub const ROLLS: u32 = 22;
    pub const FORGET_ROLL: u32 = 23;
    pub const ROLL_LEFT: u32 = 24;
    pub const LABEL: u32 = 25;
    pub const LOCK_SCREEN: u32 = 26;
    pub const LAPSES: u32 = 27;
    pub const FORGET_LAPSE: u32 = 28;
    pub const FORGET_LAPSES_OF: u32 = 29;
    pub const FETCH_LAPSE: u32 = 30;
    pub const LOOK_THROUGH: u32 = 31;
    pub const FETCH_FILE: u32 = 32;
    pub const GET_SLICER: u32 = 33;
    pub const CHANGE_JOB: u32 = 34;
    pub const LINE: u32 = 35;
    pub const SURVEY: u32 = 36;
    pub const SURVEYED: u32 = 37;
    pub const SIGHT: u32 = 38;
    pub const RECORDINGS: u32 = 39;
    pub const FORGET_RECORDING: u32 = 40;
    pub const TONGUE: u32 = 41;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// `None`: nothing, or something that is not known.
    pub what: Option<RequestWhat>,
}

impl Request {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 41;
}

impl Owned for Request {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => { self.what = Some(RequestWhat::Look); return None }
            18 => {
                if !matches!(self.what, Some(RequestWhat::BeginFile(_))) { self.what = Some(RequestWhat::BeginFile(Default::default())); }
                let Some(RequestWhat::BeginFile(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            26 => {
                if !matches!(self.what, Some(RequestWhat::FilePiece(_))) { self.what = Some(RequestWhat::FilePiece(Default::default())); }
                let Some(RequestWhat::FilePiece(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            34 => {
                if !matches!(self.what, Some(RequestWhat::EndFile(_))) { self.what = Some(RequestWhat::EndFile(Default::default())); }
                let Some(RequestWhat::EndFile(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            42 => {
                if !matches!(self.what, Some(RequestWhat::Add(_))) { self.what = Some(RequestWhat::Add(Default::default())); }
                let Some(RequestWhat::Add(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            50 => {
                if !matches!(self.what, Some(RequestWhat::ChangePackage(_))) { self.what = Some(RequestWhat::ChangePackage(Default::default())); }
                let Some(RequestWhat::ChangePackage(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            58 => {
                if !matches!(self.what, Some(RequestWhat::ChangePart(_))) { self.what = Some(RequestWhat::ChangePart(Default::default())); }
                let Some(RequestWhat::ChangePart(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            66 => {
                if !matches!(self.what, Some(RequestWhat::Clear(_))) { self.what = Some(RequestWhat::Clear(Default::default())); }
                let Some(RequestWhat::Clear(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            74 => {
                if !matches!(self.what, Some(RequestWhat::Command(_))) { self.what = Some(RequestWhat::Command(Default::default())); }
                let Some(RequestWhat::Command(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            82 => {
                if !matches!(self.what, Some(RequestWhat::Filament(_))) { self.what = Some(RequestWhat::Filament(Default::default())); }
                let Some(RequestWhat::Filament(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            90 => {
                if !matches!(self.what, Some(RequestWhat::ReadFile(_))) { self.what = Some(RequestWhat::ReadFile(Default::default())); }
                let Some(RequestWhat::ReadFile(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            98 => {
                if !matches!(self.what, Some(RequestWhat::ReadPart(_))) { self.what = Some(RequestWhat::ReadPart(Default::default())); }
                let Some(RequestWhat::ReadPart(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            106 => { self.what = Some(RequestWhat::ForgetAway); return None }
            114 => {
                if !matches!(self.what, Some(RequestWhat::SetUp(_))) { self.what = Some(RequestWhat::SetUp(Default::default())); }
                let Some(RequestWhat::SetUp(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            122 => {
                if !matches!(self.what, Some(RequestWhat::TakeAway(_))) { self.what = Some(RequestWhat::TakeAway(Default::default())); }
                let Some(RequestWhat::TakeAway(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            130 => {
                if !matches!(self.what, Some(RequestWhat::Settings(_))) { self.what = Some(RequestWhat::Settings(Default::default())); }
                let Some(RequestWhat::Settings(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            138 => {
                if !matches!(self.what, Some(RequestWhat::Barcode(_))) { self.what = Some(RequestWhat::Barcode(Default::default())); }
                let Some(RequestWhat::Barcode(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            146 => {
                if !matches!(self.what, Some(RequestWhat::PassOn(_))) { self.what = Some(RequestWhat::PassOn(Default::default())); }
                let Some(RequestWhat::PassOn(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            154 => {
                if !matches!(self.what, Some(RequestWhat::AnswerOf(_))) { self.what = Some(RequestWhat::AnswerOf(Default::default())); }
                let Some(RequestWhat::AnswerOf(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            162 => {
                if !matches!(self.what, Some(RequestWhat::OfferSlicer(_))) { self.what = Some(RequestWhat::OfferSlicer(Default::default())); }
                let Some(RequestWhat::OfferSlicer(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            170 => {
                if !matches!(self.what, Some(RequestWhat::GiveSlicer(_))) { self.what = Some(RequestWhat::GiveSlicer(Default::default())); }
                let Some(RequestWhat::GiveSlicer(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            178 => { self.what = Some(RequestWhat::Rolls); return None }
            186 => {
                if !matches!(self.what, Some(RequestWhat::ForgetRoll(_))) { self.what = Some(RequestWhat::ForgetRoll(Default::default())); }
                let Some(RequestWhat::ForgetRoll(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            194 => {
                if !matches!(self.what, Some(RequestWhat::RollLeft(_))) { self.what = Some(RequestWhat::RollLeft(Default::default())); }
                let Some(RequestWhat::RollLeft(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            202 => {
                if !matches!(self.what, Some(RequestWhat::Label(_))) { self.what = Some(RequestWhat::Label(Default::default())); }
                let Some(RequestWhat::Label(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            208 => {
                if !matches!(self.what, Some(RequestWhat::LockScreen(_))) { self.what = Some(RequestWhat::LockScreen(Default::default())); }
                let Some(RequestWhat::LockScreen(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            218 => { self.what = Some(RequestWhat::Lapses); return None }
            224 => {
                if !matches!(self.what, Some(RequestWhat::ForgetLapse(_))) { self.what = Some(RequestWhat::ForgetLapse(Default::default())); }
                let Some(RequestWhat::ForgetLapse(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            234 => {
                if !matches!(self.what, Some(RequestWhat::ForgetLapsesOf(_))) { self.what = Some(RequestWhat::ForgetLapsesOf(Default::default())); }
                let Some(RequestWhat::ForgetLapsesOf(v)) = &mut self.what else { return None };
                To::Bytes(v)
            }
            240 => {
                if !matches!(self.what, Some(RequestWhat::FetchLapse(_))) { self.what = Some(RequestWhat::FetchLapse(Default::default())); }
                let Some(RequestWhat::FetchLapse(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            250 => {
                if !matches!(self.what, Some(RequestWhat::LookThrough(_))) { self.what = Some(RequestWhat::LookThrough(Default::default())); }
                let Some(RequestWhat::LookThrough(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            256 => {
                if !matches!(self.what, Some(RequestWhat::FetchFile(_))) { self.what = Some(RequestWhat::FetchFile(Default::default())); }
                let Some(RequestWhat::FetchFile(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            264 => {
                if !matches!(self.what, Some(RequestWhat::GetSlicer(_))) { self.what = Some(RequestWhat::GetSlicer(Default::default())); }
                let Some(RequestWhat::GetSlicer(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            274 => {
                if !matches!(self.what, Some(RequestWhat::ChangeJob(_))) { self.what = Some(RequestWhat::ChangeJob(Default::default())); }
                let Some(RequestWhat::ChangeJob(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            282 => {
                if !matches!(self.what, Some(RequestWhat::Line(_))) { self.what = Some(RequestWhat::Line(Default::default())); }
                let Some(RequestWhat::Line(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            290 => {
                if !matches!(self.what, Some(RequestWhat::Survey(_))) { self.what = Some(RequestWhat::Survey(Default::default())); }
                let Some(RequestWhat::Survey(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            296 => {
                if !matches!(self.what, Some(RequestWhat::Surveyed(_))) { self.what = Some(RequestWhat::Surveyed(Default::default())); }
                let Some(RequestWhat::Surveyed(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            306 => {
                if !matches!(self.what, Some(RequestWhat::Sight(_))) { self.what = Some(RequestWhat::Sight(Default::default())); }
                let Some(RequestWhat::Sight(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            314 => { self.what = Some(RequestWhat::Recordings); return None }
            320 => {
                if !matches!(self.what, Some(RequestWhat::ForgetRecording(_))) { self.what = Some(RequestWhat::ForgetRecording(Default::default())); }
                let Some(RequestWhat::ForgetRecording(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            330 => {
                if !matches!(self.what, Some(RequestWhat::Tongue(_))) { self.what = Some(RequestWhat::Tongue(Default::default())); }
                let Some(RequestWhat::Tongue(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match &self.what {
            None => {}
            Some(RequestWhat::Look) => put_length(out, 1, 0),
            Some(RequestWhat::BeginFile(v)) => { put_message(out, 2, v); }
            Some(RequestWhat::FilePiece(v)) => { put_message(out, 3, v); }
            Some(RequestWhat::EndFile(v)) => { put_message(out, 4, v); }
            Some(RequestWhat::Add(v)) => { put_message(out, 5, v); }
            Some(RequestWhat::ChangePackage(v)) => { put_message(out, 6, v); }
            Some(RequestWhat::ChangePart(v)) => { put_message(out, 7, v); }
            Some(RequestWhat::Clear(v)) => { put_message(out, 8, v); }
            Some(RequestWhat::Command(v)) => { put_message(out, 9, v); }
            Some(RequestWhat::Filament(v)) => { put_message(out, 10, v); }
            Some(RequestWhat::ReadFile(v)) => { put_message(out, 11, v); }
            Some(RequestWhat::ReadPart(v)) => { put_message(out, 12, v); }
            Some(RequestWhat::ForgetAway) => put_length(out, 13, 0),
            Some(RequestWhat::SetUp(v)) => { put_message(out, 14, v); }
            Some(RequestWhat::TakeAway(v)) => { put_message(out, 15, v); }
            Some(RequestWhat::Settings(v)) => { put_message(out, 16, v); }
            Some(RequestWhat::Barcode(v)) => { put_message(out, 17, v); }
            Some(RequestWhat::PassOn(v)) => { put_message(out, 18, v); }
            Some(RequestWhat::AnswerOf(v)) => { put_message(out, 19, v); }
            Some(RequestWhat::OfferSlicer(v)) => { put_message(out, 20, v); }
            Some(RequestWhat::GiveSlicer(v)) => { put_message(out, 21, v); }
            Some(RequestWhat::Rolls) => put_length(out, 22, 0),
            Some(RequestWhat::ForgetRoll(v)) => { put_message(out, 23, v); }
            Some(RequestWhat::RollLeft(v)) => { put_message(out, 24, v); }
            Some(RequestWhat::Label(v)) => { put_message(out, 25, v); }
            Some(RequestWhat::LockScreen(v)) => { put_u64(out, 26, u64::from(*v)); }
            Some(RequestWhat::Lapses) => put_length(out, 27, 0),
            Some(RequestWhat::ForgetLapse(v)) => { put_u64(out, 28, u64::from(*v)); }
            Some(RequestWhat::ForgetLapsesOf(v)) => { put_bytes(out, 29, v); }
            Some(RequestWhat::FetchLapse(v)) => { put_u64(out, 30, u64::from(*v)); }
            Some(RequestWhat::LookThrough(v)) => { put_message(out, 31, v); }
            Some(RequestWhat::FetchFile(v)) => { put_u64(out, 32, u64::from(*v)); }
            Some(RequestWhat::GetSlicer(v)) => { put_u64(out, 33, u64::from(*v)); }
            Some(RequestWhat::ChangeJob(v)) => { put_message(out, 34, v); }
            Some(RequestWhat::Line(v)) => { put_message(out, 35, v); }
            Some(RequestWhat::Survey(v)) => { put_message(out, 36, v); }
            Some(RequestWhat::Surveyed(v)) => { put_u64(out, 37, u64::from(*v)); }
            Some(RequestWhat::Sight(v)) => { put_message(out, 38, v); }
            Some(RequestWhat::Recordings) => put_length(out, 39, 0),
            Some(RequestWhat::ForgetRecording(v)) => { put_u64(out, 40, u64::from(*v)); }
            Some(RequestWhat::Tongue(v)) => { put_message(out, 41, v); }
        }
    }
}

/// What the machine's own screen says things in, and the app if nobody has chosen another there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tongue {
    /// As `de`, or nothing for English.
    pub code: String,
    /// Whether somebody at the screen has seen that nobody has checked it.
    pub seen: bool,
}

impl Tongue {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Tongue {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.code),
            16 => To::Bool(&mut self.seen),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.code.as_bytes());
        some_u64(out, 2, u64::from(self.seen));
    }
}

/// So many from there on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Page {
    pub skip: u32,
    pub most: u32,
    /// Those that are made, in place of those that are not.
    pub made: bool,
}

impl Page {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Page {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.skip),
            16 => To::U32(&mut self.most),
            24 => To::Bool(&mut self.made),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.skip));
        some_u64(out, 2, u64::from(self.most));
        some_u64(out, 3, u64::from(self.made));
    }
}

/// What `ChangeJob::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum ChangeJobWhat {
    Remove,
    /// Before all others.
    First,
    /// Right before that one.
    Before(Key),
    Last,
    Copies(u32),
    Hold(bool),
}

impl ChangeJobWhat {
    pub const REMOVE: u32 = 2;
    pub const FIRST: u32 = 3;
    pub const BEFORE: u32 = 4;
    pub const LAST: u32 = 5;
    pub const COPIES: u32 = 6;
    pub const HOLD: u32 = 7;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeJob {
    pub job: Option<Key>,
    /// `None`: nothing, or something that is not known.
    pub what: Option<ChangeJobWhat>,
}

impl ChangeJob {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for ChangeJob {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.job.get_or_insert_with(Default::default)),
            18 => { self.what = Some(ChangeJobWhat::Remove); return None }
            26 => { self.what = Some(ChangeJobWhat::First); return None }
            34 => {
                if !matches!(self.what, Some(ChangeJobWhat::Before(_))) { self.what = Some(ChangeJobWhat::Before(Default::default())); }
                let Some(ChangeJobWhat::Before(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            42 => { self.what = Some(ChangeJobWhat::Last); return None }
            48 => {
                if !matches!(self.what, Some(ChangeJobWhat::Copies(_))) { self.what = Some(ChangeJobWhat::Copies(Default::default())); }
                let Some(ChangeJobWhat::Copies(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            56 => {
                if !matches!(self.what, Some(ChangeJobWhat::Hold(_))) { self.what = Some(ChangeJobWhat::Hold(Default::default())); }
                let Some(ChangeJobWhat::Hold(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.job { put_message(out, 1, v); }
        match &self.what {
            None => {}
            Some(ChangeJobWhat::Remove) => put_length(out, 2, 0),
            Some(ChangeJobWhat::First) => put_length(out, 3, 0),
            Some(ChangeJobWhat::Before(v)) => { put_message(out, 4, v); }
            Some(ChangeJobWhat::Last) => put_length(out, 5, 0),
            Some(ChangeJobWhat::Copies(v)) => { put_u64(out, 6, u64::from(*v)); }
            Some(ChangeJobWhat::Hold(v)) => { put_u64(out, 7, u64::from(*v)); }
        }
    }
}

/// What `Answer::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum AnswerWhat {
    Done,
    /// Why not, in a word or two for programs.
    Refused(String),
    /// The device does not know that request, or it makes no sense.
    NotUnderstood,
    Number(u32),
    Text(String),
    Json(String),
    Piece(Piece),
    Wrong(Wrong),
    /// An `Answer` of another device.
    PassedOn(Vec<u8>),
}

impl AnswerWhat {
    pub const DONE: u32 = 1;
    pub const REFUSED: u32 = 2;
    pub const NOT_UNDERSTOOD: u32 = 3;
    pub const NUMBER: u32 = 4;
    pub const TEXT: u32 = 5;
    pub const JSON: u32 = 6;
    pub const PIECE: u32 = 7;
    pub const WRONG: u32 = 8;
    pub const PASSED_ON: u32 = 9;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// `None`: nothing, or something that is not known.
    pub what: Option<AnswerWhat>,
}

impl Answer {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 9;
}

impl Owned for Answer {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => { self.what = Some(AnswerWhat::Done); return None }
            18 => {
                if !matches!(self.what, Some(AnswerWhat::Refused(_))) { self.what = Some(AnswerWhat::Refused(Default::default())); }
                let Some(AnswerWhat::Refused(v)) = &mut self.what else { return None };
                To::Text(v)
            }
            26 => { self.what = Some(AnswerWhat::NotUnderstood); return None }
            32 => {
                if !matches!(self.what, Some(AnswerWhat::Number(_))) { self.what = Some(AnswerWhat::Number(Default::default())); }
                let Some(AnswerWhat::Number(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            42 => {
                if !matches!(self.what, Some(AnswerWhat::Text(_))) { self.what = Some(AnswerWhat::Text(Default::default())); }
                let Some(AnswerWhat::Text(v)) = &mut self.what else { return None };
                To::Text(v)
            }
            50 => {
                if !matches!(self.what, Some(AnswerWhat::Json(_))) { self.what = Some(AnswerWhat::Json(Default::default())); }
                let Some(AnswerWhat::Json(v)) = &mut self.what else { return None };
                To::Text(v)
            }
            58 => {
                if !matches!(self.what, Some(AnswerWhat::Piece(_))) { self.what = Some(AnswerWhat::Piece(Default::default())); }
                let Some(AnswerWhat::Piece(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            66 => {
                if !matches!(self.what, Some(AnswerWhat::Wrong(_))) { self.what = Some(AnswerWhat::Wrong(Default::default())); }
                let Some(AnswerWhat::Wrong(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            74 => {
                if !matches!(self.what, Some(AnswerWhat::PassedOn(_))) { self.what = Some(AnswerWhat::PassedOn(Default::default())); }
                let Some(AnswerWhat::PassedOn(v)) = &mut self.what else { return None };
                To::Bytes(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match &self.what {
            None => {}
            Some(AnswerWhat::Done) => put_length(out, 1, 0),
            Some(AnswerWhat::Refused(v)) => { put_bytes(out, 2, v.as_bytes()); }
            Some(AnswerWhat::NotUnderstood) => put_length(out, 3, 0),
            Some(AnswerWhat::Number(v)) => { put_u64(out, 4, u64::from(*v)); }
            Some(AnswerWhat::Text(v)) => { put_bytes(out, 5, v.as_bytes()); }
            Some(AnswerWhat::Json(v)) => { put_bytes(out, 6, v.as_bytes()); }
            Some(AnswerWhat::Piece(v)) => { put_message(out, 7, v); }
            Some(AnswerWhat::Wrong(v)) => { put_message(out, 8, v); }
            Some(AnswerWhat::PassedOn(v)) => { put_bytes(out, 9, v); }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub data: Vec<u8>,
    /// How many bytes the whole has, where that is not known to whoever asks.
    pub size: u32,
}

impl Piece {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Piece {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.data),
            16 => To::U32(&mut self.size),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.data);
        some_u64(out, 2, u64::from(self.size));
    }
}

/// What is wrong with a machine's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wrong {
    pub section: String,
    pub key: String,
    pub why: String,
}

impl Wrong {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Wrong {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.section),
            18 => To::Text(&mut self.key),
            26 => To::Text(&mut self.why),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.section.as_bytes());
        some_bytes(out, 2, self.key.as_bytes());
        some_bytes(out, 3, self.why.as_bytes());
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeginFile {
    pub name: String,
    pub len: u32,
    /// What it was sliced for. None: anything.
    pub only: Vec<Machine>,
    /// It is not to be made, but the assembly's own file.
    pub book: bool,
}

impl BeginFile {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for BeginFile {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 => To::U32(&mut self.len),
            26 => { self.only.push(Default::default()); To::Message(self.only.last_mut()?) }
            32 => To::Bool(&mut self.book),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_u64(out, 2, u64::from(self.len));
        for v in &self.only { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.book));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilePiece {
    pub file: u32,
    pub at: u32,
    pub data: Vec<u8>,
}

impl FilePiece {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for FilePiece {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.file),
            16 => To::U32(&mut self.at),
            26 => To::Bytes(&mut self.data),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.file));
        some_u64(out, 2, u64::from(self.at));
        some_bytes(out, 3, &self.data);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EndFile {
    pub file: u32,
}

impl EndFile {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for EndFile {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.file),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.file));
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReadFile {
    pub file: u32,
    pub at: u32,
}

impl ReadFile {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for ReadFile {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.file),
            16 => To::U32(&mut self.at),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.file));
        some_u64(out, 2, u64::from(self.at));
    }
}

/// The slicer, or one of the app's files that are only fetched when they are needed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadPart {
    pub name: String,
    pub at: u32,
}

impl ReadPart {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for ReadPart {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 => To::U32(&mut self.at),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_u64(out, 2, u64::from(self.at));
    }
}

/// What `ChangePackage::what` is one of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChangePackageWhat {
    Remove,
    PutBack,
    /// 0 is before everything.
    MoveTo(u32),
    Copies(u32),
    Hold(bool),
}

impl ChangePackageWhat {
    pub const REMOVE: u32 = 2;
    pub const PUT_BACK: u32 = 3;
    pub const MOVE_TO: u32 = 4;
    pub const COPIES: u32 = 5;
    pub const HOLD: u32 = 6;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChangePackage {
    pub package: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<ChangePackageWhat>,
}

impl ChangePackage {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for ChangePackage {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.package),
            18 => { self.what = Some(ChangePackageWhat::Remove); return None }
            26 => { self.what = Some(ChangePackageWhat::PutBack); return None }
            32 => {
                if !matches!(self.what, Some(ChangePackageWhat::MoveTo(_))) { self.what = Some(ChangePackageWhat::MoveTo(Default::default())); }
                let Some(ChangePackageWhat::MoveTo(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            40 => {
                if !matches!(self.what, Some(ChangePackageWhat::Copies(_))) { self.what = Some(ChangePackageWhat::Copies(Default::default())); }
                let Some(ChangePackageWhat::Copies(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            48 => {
                if !matches!(self.what, Some(ChangePackageWhat::Hold(_))) { self.what = Some(ChangePackageWhat::Hold(Default::default())); }
                let Some(ChangePackageWhat::Hold(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.package));
        match &self.what {
            None => {}
            Some(ChangePackageWhat::Remove) => put_length(out, 2, 0),
            Some(ChangePackageWhat::PutBack) => put_length(out, 3, 0),
            Some(ChangePackageWhat::MoveTo(v)) => { put_u64(out, 4, u64::from(*v)); }
            Some(ChangePackageWhat::Copies(v)) => { put_u64(out, 5, u64::from(*v)); }
            Some(ChangePackageWhat::Hold(v)) => { put_u64(out, 6, u64::from(*v)); }
        }
    }
}

/// What `ChangePart::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum ChangePartWhat {
    GoOn,
    Copies(u32),
    Wish(Wish),
    /// One of those made was no good after all.
    OneMore,
    /// On a device that is gone.
    NotBeingMade,
    /// One of those made for this one of the package, counted from 0, was no good after all.
    OneMoreFor(u32),
    /// What other groups were to make is this one's again.
    TakeBack,
}

impl ChangePartWhat {
    pub const GO_ON: u32 = 3;
    pub const COPIES: u32 = 4;
    pub const WISH: u32 = 5;
    pub const ONE_MORE: u32 = 6;
    pub const NOT_BEING_MADE: u32 = 7;
    pub const ONE_MORE_FOR: u32 = 8;
    pub const TAKE_BACK: u32 = 9;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangePart {
    pub package: u32,
    pub part: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<ChangePartWhat>,
}

impl ChangePart {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 9;
}

impl Owned for ChangePart {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.package),
            16 => To::U32(&mut self.part),
            26 => { self.what = Some(ChangePartWhat::GoOn); return None }
            32 => {
                if !matches!(self.what, Some(ChangePartWhat::Copies(_))) { self.what = Some(ChangePartWhat::Copies(Default::default())); }
                let Some(ChangePartWhat::Copies(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            42 => {
                if !matches!(self.what, Some(ChangePartWhat::Wish(_))) { self.what = Some(ChangePartWhat::Wish(Default::default())); }
                let Some(ChangePartWhat::Wish(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            50 => { self.what = Some(ChangePartWhat::OneMore); return None }
            58 => { self.what = Some(ChangePartWhat::NotBeingMade); return None }
            64 => {
                if !matches!(self.what, Some(ChangePartWhat::OneMoreFor(_))) { self.what = Some(ChangePartWhat::OneMoreFor(Default::default())); }
                let Some(ChangePartWhat::OneMoreFor(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            74 => { self.what = Some(ChangePartWhat::TakeBack); return None }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.package));
        some_u64(out, 2, u64::from(self.part));
        match &self.what {
            None => {}
            Some(ChangePartWhat::GoOn) => put_length(out, 3, 0),
            Some(ChangePartWhat::Copies(v)) => { put_u64(out, 4, u64::from(*v)); }
            Some(ChangePartWhat::Wish(v)) => { put_message(out, 5, v); }
            Some(ChangePartWhat::OneMore) => put_length(out, 6, 0),
            Some(ChangePartWhat::NotBeingMade) => put_length(out, 7, 0),
            Some(ChangePartWhat::OneMoreFor(v)) => { put_u64(out, 8, u64::from(*v)); }
            Some(ChangePartWhat::TakeBack) => put_length(out, 9, 0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfMachine {
    pub machine: u32,
}

impl OfMachine {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for OfMachine {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.machine),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.machine));
    }
}

/// The bed is empty.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clear {
    pub machine: u32,
    pub good: bool,
}

impl Clear {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Clear {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.machine),
            16 => To::Bool(&mut self.good),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.machine));
        some_u64(out, 2, u64::from(self.good));
    }
}

/// What `Command::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandWhat {
    Pause,
    Resume,
    Cancel,
    Stop,
    /// After a stop.
    Clear,
    /// Which axes: 1 for X, 2 for Y and 4 for Z, added up.
    Home(u32),
    Jog(Jog),
    /// Filament.
    Extrude(Move),
    Heat(Heat),
    Fan(f32),
    Speed(f32),
    /// As for `home`.
    Zero(u32),
    /// How thick the plate is.
    TouchOff(f32),
    /// A person has set the mill or the laser up for the next job.
    IsSetUp,
    Nudge(OfMotor),
    Trim(f32),
    Level,
    /// A belt.
    Advance(f32),
    /// In turns, for a motor of which it is not known how far it goes.
    Turn(OfMotor),
    Tune(Heat),
    /// In turns, until its switch says that it is there.
    Find(OfMotor),
    /// Take the laser once round what it is set up for, without light.
    Frame,
    /// A laser's power, as a share of what the job says.
    Power(f32),
    /// A person has had a look at what was being made when the power went: it goes on.
    GoOn,
    /// The nozzle touches a sheet on it that is so many mm thick.
    Touches(f32),
    /// A person has pushed every axis without a switch to its end by hand.
    Here,
    /// Let the motors go, so that it can be pushed.
    LetGo,
    Set(Set),
    LeaveOut(LeaveOut),
    /// Lines of G-code that somebody has typed, or the name of a macro.
    Say(String),
    /// Goes on although something is not as warm or as cold as the job waits for.
    Skip,
    /// The bed leans: its motors are to slip at its end until it hangs straight.
    Align,
}

impl CommandWhat {
    pub const PAUSE: u32 = 2;
    pub const RESUME: u32 = 3;
    pub const CANCEL: u32 = 4;
    pub const STOP: u32 = 5;
    pub const CLEAR: u32 = 6;
    pub const HOME: u32 = 7;
    pub const JOG: u32 = 8;
    pub const EXTRUDE: u32 = 9;
    pub const HEAT: u32 = 10;
    pub const FAN: u32 = 11;
    pub const SPEED: u32 = 12;
    pub const ZERO: u32 = 13;
    pub const TOUCH_OFF: u32 = 14;
    pub const IS_SET_UP: u32 = 15;
    pub const NUDGE: u32 = 16;
    pub const TRIM: u32 = 17;
    pub const LEVEL: u32 = 18;
    pub const ADVANCE: u32 = 19;
    pub const TURN: u32 = 20;
    pub const TUNE: u32 = 21;
    pub const FIND: u32 = 22;
    pub const FRAME: u32 = 23;
    pub const POWER: u32 = 24;
    pub const GO_ON: u32 = 25;
    pub const TOUCHES: u32 = 26;
    pub const HERE: u32 = 27;
    pub const LET_GO: u32 = 28;
    pub const SET: u32 = 29;
    pub const LEAVE_OUT: u32 = 30;
    pub const SAY: u32 = 31;
    pub const SKIP: u32 = 32;
    pub const ALIGN: u32 = 33;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub machine: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<CommandWhat>,
}

impl Command {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 33;
}

impl Owned for Command {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.machine),
            18 => { self.what = Some(CommandWhat::Pause); return None }
            26 => { self.what = Some(CommandWhat::Resume); return None }
            34 => { self.what = Some(CommandWhat::Cancel); return None }
            42 => { self.what = Some(CommandWhat::Stop); return None }
            50 => { self.what = Some(CommandWhat::Clear); return None }
            56 => {
                if !matches!(self.what, Some(CommandWhat::Home(_))) { self.what = Some(CommandWhat::Home(Default::default())); }
                let Some(CommandWhat::Home(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            66 => {
                if !matches!(self.what, Some(CommandWhat::Jog(_))) { self.what = Some(CommandWhat::Jog(Default::default())); }
                let Some(CommandWhat::Jog(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            74 => {
                if !matches!(self.what, Some(CommandWhat::Extrude(_))) { self.what = Some(CommandWhat::Extrude(Default::default())); }
                let Some(CommandWhat::Extrude(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            82 => {
                if !matches!(self.what, Some(CommandWhat::Heat(_))) { self.what = Some(CommandWhat::Heat(Default::default())); }
                let Some(CommandWhat::Heat(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            93 => {
                if !matches!(self.what, Some(CommandWhat::Fan(_))) { self.what = Some(CommandWhat::Fan(Default::default())); }
                let Some(CommandWhat::Fan(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            101 => {
                if !matches!(self.what, Some(CommandWhat::Speed(_))) { self.what = Some(CommandWhat::Speed(Default::default())); }
                let Some(CommandWhat::Speed(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            104 => {
                if !matches!(self.what, Some(CommandWhat::Zero(_))) { self.what = Some(CommandWhat::Zero(Default::default())); }
                let Some(CommandWhat::Zero(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            117 => {
                if !matches!(self.what, Some(CommandWhat::TouchOff(_))) { self.what = Some(CommandWhat::TouchOff(Default::default())); }
                let Some(CommandWhat::TouchOff(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            122 => { self.what = Some(CommandWhat::IsSetUp); return None }
            130 => {
                if !matches!(self.what, Some(CommandWhat::Nudge(_))) { self.what = Some(CommandWhat::Nudge(Default::default())); }
                let Some(CommandWhat::Nudge(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            141 => {
                if !matches!(self.what, Some(CommandWhat::Trim(_))) { self.what = Some(CommandWhat::Trim(Default::default())); }
                let Some(CommandWhat::Trim(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            146 => { self.what = Some(CommandWhat::Level); return None }
            157 => {
                if !matches!(self.what, Some(CommandWhat::Advance(_))) { self.what = Some(CommandWhat::Advance(Default::default())); }
                let Some(CommandWhat::Advance(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            162 => {
                if !matches!(self.what, Some(CommandWhat::Turn(_))) { self.what = Some(CommandWhat::Turn(Default::default())); }
                let Some(CommandWhat::Turn(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            170 => {
                if !matches!(self.what, Some(CommandWhat::Tune(_))) { self.what = Some(CommandWhat::Tune(Default::default())); }
                let Some(CommandWhat::Tune(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            178 => {
                if !matches!(self.what, Some(CommandWhat::Find(_))) { self.what = Some(CommandWhat::Find(Default::default())); }
                let Some(CommandWhat::Find(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            186 => { self.what = Some(CommandWhat::Frame); return None }
            197 => {
                if !matches!(self.what, Some(CommandWhat::Power(_))) { self.what = Some(CommandWhat::Power(Default::default())); }
                let Some(CommandWhat::Power(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            202 => { self.what = Some(CommandWhat::GoOn); return None }
            213 => {
                if !matches!(self.what, Some(CommandWhat::Touches(_))) { self.what = Some(CommandWhat::Touches(Default::default())); }
                let Some(CommandWhat::Touches(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            218 => { self.what = Some(CommandWhat::Here); return None }
            226 => { self.what = Some(CommandWhat::LetGo); return None }
            234 => {
                if !matches!(self.what, Some(CommandWhat::Set(_))) { self.what = Some(CommandWhat::Set(Default::default())); }
                let Some(CommandWhat::Set(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            242 => {
                if !matches!(self.what, Some(CommandWhat::LeaveOut(_))) { self.what = Some(CommandWhat::LeaveOut(Default::default())); }
                let Some(CommandWhat::LeaveOut(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            250 => {
                if !matches!(self.what, Some(CommandWhat::Say(_))) { self.what = Some(CommandWhat::Say(Default::default())); }
                let Some(CommandWhat::Say(v)) = &mut self.what else { return None };
                To::Text(v)
            }
            258 => { self.what = Some(CommandWhat::Skip); return None }
            266 => { self.what = Some(CommandWhat::Align); return None }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.machine));
        match &self.what {
            None => {}
            Some(CommandWhat::Pause) => put_length(out, 2, 0),
            Some(CommandWhat::Resume) => put_length(out, 3, 0),
            Some(CommandWhat::Cancel) => put_length(out, 4, 0),
            Some(CommandWhat::Stop) => put_length(out, 5, 0),
            Some(CommandWhat::Clear) => put_length(out, 6, 0),
            Some(CommandWhat::Home(v)) => { put_u64(out, 7, u64::from(*v)); }
            Some(CommandWhat::Jog(v)) => { put_message(out, 8, v); }
            Some(CommandWhat::Extrude(v)) => { put_message(out, 9, v); }
            Some(CommandWhat::Heat(v)) => { put_message(out, 10, v); }
            Some(CommandWhat::Fan(v)) => { put_fixed32(out, 11, v.to_bits()); }
            Some(CommandWhat::Speed(v)) => { put_fixed32(out, 12, v.to_bits()); }
            Some(CommandWhat::Zero(v)) => { put_u64(out, 13, u64::from(*v)); }
            Some(CommandWhat::TouchOff(v)) => { put_fixed32(out, 14, v.to_bits()); }
            Some(CommandWhat::IsSetUp) => put_length(out, 15, 0),
            Some(CommandWhat::Nudge(v)) => { put_message(out, 16, v); }
            Some(CommandWhat::Trim(v)) => { put_fixed32(out, 17, v.to_bits()); }
            Some(CommandWhat::Level) => put_length(out, 18, 0),
            Some(CommandWhat::Advance(v)) => { put_fixed32(out, 19, v.to_bits()); }
            Some(CommandWhat::Turn(v)) => { put_message(out, 20, v); }
            Some(CommandWhat::Tune(v)) => { put_message(out, 21, v); }
            Some(CommandWhat::Find(v)) => { put_message(out, 22, v); }
            Some(CommandWhat::Frame) => put_length(out, 23, 0),
            Some(CommandWhat::Power(v)) => { put_fixed32(out, 24, v.to_bits()); }
            Some(CommandWhat::GoOn) => put_length(out, 25, 0),
            Some(CommandWhat::Touches(v)) => { put_fixed32(out, 26, v.to_bits()); }
            Some(CommandWhat::Here) => put_length(out, 27, 0),
            Some(CommandWhat::LetGo) => put_length(out, 28, 0),
            Some(CommandWhat::Set(v)) => { put_message(out, 29, v); }
            Some(CommandWhat::LeaveOut(v)) => { put_message(out, 30, v); }
            Some(CommandWhat::Say(v)) => { put_bytes(out, 31, v.as_bytes()); }
            Some(CommandWhat::Skip) => put_length(out, 32, 0),
            Some(CommandWhat::Align) => put_length(out, 33, 0),
        }
    }
}

/// What is left of an object of the file is not made, or is made after all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LeaveOut {
    /// As the file calls it.
    pub name: String,
    pub out: bool,
}

impl LeaveOut {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for LeaveOut {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 => To::Bool(&mut self.out),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_u64(out, 2, u64::from(self.out));
    }
}

/// Has one of a machine's other things do something: a fan, a light, a pin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    /// Its place among them, as the app is told.
    pub which: u32,
    /// How fast, how much or how hot, or red, green, blue and white.
    pub to: Vec<f32>,
}

impl Set {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Set {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.which),
            21 | 18 => To::F32s(&mut self.to),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.which));
        f32::put_all(out, 2, &self.to);
    }
}

/// What `Sight::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum SightWhat {
    /// It is this one from now on. Without a device: the webcam that is plugged in here.
    Is(Through),
    None,
    /// For the one that looks down: the needle or the tool touches the middle of a round mark now.
    Touches,
    /// Find out how it sees the machine, by a round mark that is so many mm wide. For the one that
    /// looks up it hangs on the needle, on a piece of paper. For the other it is what the needle has
    /// touched. It is about in the middle of the picture now, and sharp.
    Learn(f32),
    /// Once both have learned: the needle is on a part so many mm thick that lies on something flat.
    /// It is looked at from below and, put down again, from above.
    Exact(f32),
}

impl SightWhat {
    pub const IS: u32 = 3;
    pub const NONE: u32 = 4;
    pub const TOUCHES: u32 = 5;
    pub const LEARN: u32 = 6;
    pub const EXACT: u32 = 7;
}

/// A camera that a machine finds its way by: `docs/camera.md`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sight {
    pub machine: u32,
    /// 0: it looks up at what hangs on the needle. 1: it hangs beside the needle or the spindle, and
    /// looks down.
    pub eye: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<SightWhat>,
}

impl Sight {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for Sight {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.machine),
            16 => To::U32(&mut self.eye),
            26 => {
                if !matches!(self.what, Some(SightWhat::Is(_))) { self.what = Some(SightWhat::Is(Default::default())); }
                let Some(SightWhat::Is(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            34 => { self.what = Some(SightWhat::None); return None }
            42 => { self.what = Some(SightWhat::Touches); return None }
            53 => {
                if !matches!(self.what, Some(SightWhat::Learn(_))) { self.what = Some(SightWhat::Learn(Default::default())); }
                let Some(SightWhat::Learn(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            61 => {
                if !matches!(self.what, Some(SightWhat::Exact(_))) { self.what = Some(SightWhat::Exact(Default::default())); }
                let Some(SightWhat::Exact(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.machine));
        some_u64(out, 2, u64::from(self.eye));
        match &self.what {
            None => {}
            Some(SightWhat::Is(v)) => { put_message(out, 3, v); }
            Some(SightWhat::None) => put_length(out, 4, 0),
            Some(SightWhat::Touches) => put_length(out, 5, 0),
            Some(SightWhat::Learn(v)) => { put_fixed32(out, 6, v.to_bits()); }
            Some(SightWhat::Exact(v)) => { put_fixed32(out, 7, v.to_bits()); }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Jog {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// mm a second.
    pub speed: f32,
}

impl Jog {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for Jog {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::F32(&mut self.x),
            21 => To::F32(&mut self.y),
            29 => To::F32(&mut self.z),
            37 => To::F32(&mut self.speed),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.x.to_bits() != 0 { put_fixed32(out, 1, self.x.to_bits()); }
        if self.y.to_bits() != 0 { put_fixed32(out, 2, self.y.to_bits()); }
        if self.z.to_bits() != 0 { put_fixed32(out, 3, self.z.to_bits()); }
        if self.speed.to_bits() != 0 { put_fixed32(out, 4, self.speed.to_bits()); }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Move {
    pub by: f32,
    pub speed: f32,
}

impl Move {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Move {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::F32(&mut self.by),
            21 => To::F32(&mut self.speed),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.by.to_bits() != 0 { put_fixed32(out, 1, self.by.to_bits()); }
        if self.speed.to_bits() != 0 { put_fixed32(out, 2, self.speed.to_bits()); }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heat {
    /// 0 the nozzle, 1 the bed.
    pub which: u32,
    /// °C.
    pub to: f32,
}

impl Heat {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Heat {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.which),
            21 => To::F32(&mut self.to),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.which));
        if self.to.to_bits() != 0 { put_fixed32(out, 2, self.to.to_bits()); }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfMotor {
    pub motor: u32,
    pub by: f32,
    pub speed: f32,
}

impl OfMotor {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for OfMotor {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.motor),
            21 => To::F32(&mut self.by),
            29 => To::F32(&mut self.speed),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.motor));
        if self.by.to_bits() != 0 { put_fixed32(out, 2, self.by.to_bits()); }
        if self.speed.to_bits() != 0 { put_fixed32(out, 3, self.speed.to_bits()); }
    }
}

/// What `Filament::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum FilamentWhat {
    /// Change it to this. Without a kind: take out what is in there.
    Change(PutOn),
    /// This is in there already.
    IsLoaded(PutOn),
    /// A person has done their part of it.
    Done,
    /// The same, and whether the roll that came off is empty.
    TakenAway(bool),
    More,
    LeaveIt,
    /// The machine takes nothing on.
    Resting(bool),
    /// It may change to another roll in the middle of a print.
    Swaps(bool),
    /// Though there may be too little.
    StartAnyway,
    CarryOn,
    /// What to write on a roll that was pulled out has been seen; whether it is empty.
    OffSeen(bool),
    /// How warm the bed rests while a print waits, °C, never warmer than the print had it. 0: off.
    /// 1000: as the print had it.
    BedRests(f32),
    /// A person starts each print.
    ByHand(bool),
    /// The next one, which waits for that.
    Go,
    /// Every print is filmed for a time lapse. (Not filament, but as much a switch of a
    /// machine's as the others here.)
    Films(bool),
    /// After a power cut it takes its nozzle off the print by itself, if that is at most so
    /// many °C below what it was meant to be. 0: never.
    Parks(f32),
    /// Change it to the one of its filaments that the print goes on with.
    Next,
}

impl FilamentWhat {
    pub const CHANGE: u32 = 2;
    pub const IS_LOADED: u32 = 3;
    pub const DONE: u32 = 4;
    pub const TAKEN_AWAY: u32 = 5;
    pub const MORE: u32 = 6;
    pub const LEAVE_IT: u32 = 7;
    pub const RESTING: u32 = 8;
    pub const SWAPS: u32 = 9;
    pub const START_ANYWAY: u32 = 10;
    pub const CARRY_ON: u32 = 11;
    pub const OFF_SEEN: u32 = 12;
    pub const BED_RESTS: u32 = 13;
    pub const BY_HAND: u32 = 14;
    pub const GO: u32 = 15;
    pub const FILMS: u32 = 16;
    pub const PARKS: u32 = 17;
    pub const NEXT: u32 = 18;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filament {
    pub machine: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<FilamentWhat>,
}

impl Filament {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 18;
}

impl Owned for Filament {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.machine),
            18 => {
                if !matches!(self.what, Some(FilamentWhat::Change(_))) { self.what = Some(FilamentWhat::Change(Default::default())); }
                let Some(FilamentWhat::Change(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            26 => {
                if !matches!(self.what, Some(FilamentWhat::IsLoaded(_))) { self.what = Some(FilamentWhat::IsLoaded(Default::default())); }
                let Some(FilamentWhat::IsLoaded(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            34 => { self.what = Some(FilamentWhat::Done); return None }
            40 => {
                if !matches!(self.what, Some(FilamentWhat::TakenAway(_))) { self.what = Some(FilamentWhat::TakenAway(Default::default())); }
                let Some(FilamentWhat::TakenAway(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            50 => { self.what = Some(FilamentWhat::More); return None }
            58 => { self.what = Some(FilamentWhat::LeaveIt); return None }
            64 => {
                if !matches!(self.what, Some(FilamentWhat::Resting(_))) { self.what = Some(FilamentWhat::Resting(Default::default())); }
                let Some(FilamentWhat::Resting(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            72 => {
                if !matches!(self.what, Some(FilamentWhat::Swaps(_))) { self.what = Some(FilamentWhat::Swaps(Default::default())); }
                let Some(FilamentWhat::Swaps(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            82 => { self.what = Some(FilamentWhat::StartAnyway); return None }
            90 => { self.what = Some(FilamentWhat::CarryOn); return None }
            96 => {
                if !matches!(self.what, Some(FilamentWhat::OffSeen(_))) { self.what = Some(FilamentWhat::OffSeen(Default::default())); }
                let Some(FilamentWhat::OffSeen(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            109 => {
                if !matches!(self.what, Some(FilamentWhat::BedRests(_))) { self.what = Some(FilamentWhat::BedRests(Default::default())); }
                let Some(FilamentWhat::BedRests(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            112 => {
                if !matches!(self.what, Some(FilamentWhat::ByHand(_))) { self.what = Some(FilamentWhat::ByHand(Default::default())); }
                let Some(FilamentWhat::ByHand(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            122 => { self.what = Some(FilamentWhat::Go); return None }
            128 => {
                if !matches!(self.what, Some(FilamentWhat::Films(_))) { self.what = Some(FilamentWhat::Films(Default::default())); }
                let Some(FilamentWhat::Films(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            141 => {
                if !matches!(self.what, Some(FilamentWhat::Parks(_))) { self.what = Some(FilamentWhat::Parks(Default::default())); }
                let Some(FilamentWhat::Parks(v)) = &mut self.what else { return None };
                To::F32(v)
            }
            146 => { self.what = Some(FilamentWhat::Next); return None }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.machine));
        match &self.what {
            None => {}
            Some(FilamentWhat::Change(v)) => { put_message(out, 2, v); }
            Some(FilamentWhat::IsLoaded(v)) => { put_message(out, 3, v); }
            Some(FilamentWhat::Done) => put_length(out, 4, 0),
            Some(FilamentWhat::TakenAway(v)) => { put_u64(out, 5, u64::from(*v)); }
            Some(FilamentWhat::More) => put_length(out, 6, 0),
            Some(FilamentWhat::LeaveIt) => put_length(out, 7, 0),
            Some(FilamentWhat::Resting(v)) => { put_u64(out, 8, u64::from(*v)); }
            Some(FilamentWhat::Swaps(v)) => { put_u64(out, 9, u64::from(*v)); }
            Some(FilamentWhat::StartAnyway) => put_length(out, 10, 0),
            Some(FilamentWhat::CarryOn) => put_length(out, 11, 0),
            Some(FilamentWhat::OffSeen(v)) => { put_u64(out, 12, u64::from(*v)); }
            Some(FilamentWhat::BedRests(v)) => { put_fixed32(out, 13, v.to_bits()); }
            Some(FilamentWhat::ByHand(v)) => { put_u64(out, 14, u64::from(*v)); }
            Some(FilamentWhat::Go) => put_length(out, 15, 0),
            Some(FilamentWhat::Films(v)) => { put_u64(out, 16, u64::from(*v)); }
            Some(FilamentWhat::Parks(v)) => { put_fixed32(out, 17, v.to_bits()); }
            Some(FilamentWhat::Next) => put_length(out, 18, 0),
        }
    }
}

/// What `PutOn::roll` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum PutOnRoll {
    /// One that this device knows.
    Known(String),
    /// One that it does not. Its `id`, if another device gave it one.
    New(Roll),
}

impl PutOnRoll {
    pub const KNOWN: u32 = 2;
    pub const NEW: u32 = 3;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PutOn {
    pub material: Option<Material>,
    /// Where in a machine with several places for filament: 0 for the first.
    pub spot: u32,
    /// `None`: nothing, or something that is not known.
    pub roll: Option<PutOnRoll>,
}

impl PutOn {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for PutOn {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.material.get_or_insert_with(Default::default)),
            32 => To::U32(&mut self.spot),
            18 => {
                if !matches!(self.roll, Some(PutOnRoll::Known(_))) { self.roll = Some(PutOnRoll::Known(Default::default())); }
                let Some(PutOnRoll::Known(v)) = &mut self.roll else { return None };
                To::Text(v)
            }
            26 => {
                if !matches!(self.roll, Some(PutOnRoll::New(_))) { self.roll = Some(PutOnRoll::New(Default::default())); }
                let Some(PutOnRoll::New(v)) = &mut self.roll else { return None };
                To::Message(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.material { put_message(out, 1, v); }
        match &self.roll {
            None => {}
            Some(PutOnRoll::Known(v)) => { put_bytes(out, 2, v.as_bytes()); }
            Some(PutOnRoll::New(v)) => { put_message(out, 3, v); }
        }
        some_u64(out, 4, u64::from(self.spot));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetUp {
    /// Not there: a new one.
    pub machine: Option<u32>,
    pub name: String,
    pub model: String,
    /// What Cura calls it.
    pub cura: String,
    /// The slicer's settings for it, which only the slicer reads.
    pub slicing: String,
    /// As in Klipper's `printer.cfg`.
    pub settings: String,
    /// These are not all of its settings: the rest comes with others. One like this has no name, and nothing is done yet.
    pub more: bool,
    /// How many bytes of them came before, with those that said so.
    pub before: u32,
}

impl SetUp {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for SetUp {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(self.machine.get_or_insert_with(Default::default)),
            18 => To::Text(&mut self.name),
            26 => To::Text(&mut self.model),
            34 => To::Text(&mut self.cura),
            42 => To::Text(&mut self.slicing),
            50 => To::Text(&mut self.settings),
            56 => To::Bool(&mut self.more),
            64 => To::U32(&mut self.before),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.machine { put_u64(out, 1, u64::from(*v)); }
        some_bytes(out, 2, self.name.as_bytes());
        some_bytes(out, 3, self.model.as_bytes());
        some_bytes(out, 4, self.cura.as_bytes());
        some_bytes(out, 5, self.slicing.as_bytes());
        some_bytes(out, 6, self.settings.as_bytes());
        some_u64(out, 7, u64::from(self.more));
        some_u64(out, 8, u64::from(self.before));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Barcode {
    pub code: u64,
    /// To remember it.
    pub material: Option<Material>,
    pub size: Option<Size>,
}

impl Barcode {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Barcode {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U64(&mut self.code),
            18 => To::Message(self.material.get_or_insert_with(Default::default)),
            26 => To::Message(self.size.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, self.code);
        if let Some(v) = &self.material { put_message(out, 2, v); }
        if let Some(v) = &self.size { put_message(out, 3, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassOn {
    pub device: Vec<u8>,
    /// A `Request`, as it was written: this device may not know what is in it.
    pub request: Vec<u8>,
    /// The group of a device that is in another one.
    pub group: Option<u32>,
}

impl PassOn {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for PassOn {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.device),
            18 => To::Bytes(&mut self.request),
            24 => To::U32(self.group.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.device);
        some_bytes(out, 2, &self.request);
        if let Some(v) = &self.group { put_u64(out, 3, u64::from(*v)); }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ticket {
    pub number: u32,
}

impl Ticket {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for Ticket {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.number),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.number));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfferSlicer {
    /// A `Release`, as it was signed.
    pub release: Vec<u8>,
    pub signature: Vec<u8>,
    /// The owner wants it whoever has signed it, and whatever is here.
    pub approved: bool,
}

impl OfferSlicer {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for OfferSlicer {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.release),
            18 => To::Bytes(&mut self.signature),
            24 => To::Bool(&mut self.approved),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.release);
        some_bytes(out, 2, &self.signature);
        some_u64(out, 3, u64::from(self.approved));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GiveSlicer {
    pub at: u32,
    pub data: Vec<u8>,
}

impl GiveSlicer {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for GiveSlicer {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.at),
            18 => To::Bytes(&mut self.data),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.at));
        some_bytes(out, 2, &self.data);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfRoll {
    pub id: String,
    /// In mm.
    pub left: Option<f32>,
}

impl OfRoll {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for OfRoll {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.id),
            21 => To::F32(self.left.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.id.as_bytes());
        if let Some(v) = &self.left { put_fixed32(out, 2, v.to_bits()); }
    }
}

/// What `Packet::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum PacketWhat {
    /// Its bytes, put together, are a `Question`.
    Question(Said),
    /// And these an `Answer`.
    Answer(Said),
    Hello(Hello),
    /// For the app of the other device, as JSON.
    Event(String),
    /// Between devices of different groups: `docs/fleet.md`.
    Idle(Idle),
    Offer(Offer),
    Take(Take),
    Taken(Taken),
    Listed(Listed),
    Digest(Digest),
    Known(Known),
    Lacks(Lacks),
    JobChange(JobChange),
    /// Within a group.
    PassedOver(PassedOver),
    /// To all devices, and back.
    Survey(Survey),
    Surveyed(Surveyed),
    Relay(Relay),
    Holds(Holds),
    Got(Got),
}

impl PacketWhat {
    pub const QUESTION: u32 = 1;
    pub const ANSWER: u32 = 2;
    pub const HELLO: u32 = 3;
    pub const EVENT: u32 = 4;
    pub const IDLE: u32 = 5;
    pub const OFFER: u32 = 6;
    pub const TAKE: u32 = 7;
    pub const TAKEN: u32 = 8;
    pub const LISTED: u32 = 10;
    pub const DIGEST: u32 = 11;
    pub const KNOWN: u32 = 12;
    pub const LACKS: u32 = 13;
    pub const JOB_CHANGE: u32 = 14;
    pub const PASSED_OVER: u32 = 15;
    pub const SURVEY: u32 = 16;
    pub const SURVEYED: u32 = 17;
    pub const RELAY: u32 = 18;
    pub const HOLDS: u32 = 19;
    pub const GOT: u32 = 20;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packet {
    /// If that is not 0, whoever hears this says so, with `Got` and this number. Until then it is
    /// said again a few times, with the same number: whoever has it already does nothing more.
    pub wants: u32,
    /// `None`: nothing, or something that is not known.
    pub what: Option<PacketWhat>,
}

impl Packet {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 21;
}

impl Owned for Packet {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            173 => To::U32(&mut self.wants),
            10 => {
                if !matches!(self.what, Some(PacketWhat::Question(_))) { self.what = Some(PacketWhat::Question(Default::default())); }
                let Some(PacketWhat::Question(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            18 => {
                if !matches!(self.what, Some(PacketWhat::Answer(_))) { self.what = Some(PacketWhat::Answer(Default::default())); }
                let Some(PacketWhat::Answer(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            26 => {
                if !matches!(self.what, Some(PacketWhat::Hello(_))) { self.what = Some(PacketWhat::Hello(Default::default())); }
                let Some(PacketWhat::Hello(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            34 => {
                if !matches!(self.what, Some(PacketWhat::Event(_))) { self.what = Some(PacketWhat::Event(Default::default())); }
                let Some(PacketWhat::Event(v)) = &mut self.what else { return None };
                To::Text(v)
            }
            42 => {
                if !matches!(self.what, Some(PacketWhat::Idle(_))) { self.what = Some(PacketWhat::Idle(Default::default())); }
                let Some(PacketWhat::Idle(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            50 => {
                if !matches!(self.what, Some(PacketWhat::Offer(_))) { self.what = Some(PacketWhat::Offer(Default::default())); }
                let Some(PacketWhat::Offer(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            58 => {
                if !matches!(self.what, Some(PacketWhat::Take(_))) { self.what = Some(PacketWhat::Take(Default::default())); }
                let Some(PacketWhat::Take(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            66 => {
                if !matches!(self.what, Some(PacketWhat::Taken(_))) { self.what = Some(PacketWhat::Taken(Default::default())); }
                let Some(PacketWhat::Taken(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            82 => {
                if !matches!(self.what, Some(PacketWhat::Listed(_))) { self.what = Some(PacketWhat::Listed(Default::default())); }
                let Some(PacketWhat::Listed(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            90 => {
                if !matches!(self.what, Some(PacketWhat::Digest(_))) { self.what = Some(PacketWhat::Digest(Default::default())); }
                let Some(PacketWhat::Digest(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            98 => {
                if !matches!(self.what, Some(PacketWhat::Known(_))) { self.what = Some(PacketWhat::Known(Default::default())); }
                let Some(PacketWhat::Known(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            106 => {
                if !matches!(self.what, Some(PacketWhat::Lacks(_))) { self.what = Some(PacketWhat::Lacks(Default::default())); }
                let Some(PacketWhat::Lacks(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            114 => {
                if !matches!(self.what, Some(PacketWhat::JobChange(_))) { self.what = Some(PacketWhat::JobChange(Default::default())); }
                let Some(PacketWhat::JobChange(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            122 => {
                if !matches!(self.what, Some(PacketWhat::PassedOver(_))) { self.what = Some(PacketWhat::PassedOver(Default::default())); }
                let Some(PacketWhat::PassedOver(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            130 => {
                if !matches!(self.what, Some(PacketWhat::Survey(_))) { self.what = Some(PacketWhat::Survey(Default::default())); }
                let Some(PacketWhat::Survey(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            138 => {
                if !matches!(self.what, Some(PacketWhat::Surveyed(_))) { self.what = Some(PacketWhat::Surveyed(Default::default())); }
                let Some(PacketWhat::Surveyed(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            146 => {
                if !matches!(self.what, Some(PacketWhat::Relay(_))) { self.what = Some(PacketWhat::Relay(Default::default())); }
                let Some(PacketWhat::Relay(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            154 => {
                if !matches!(self.what, Some(PacketWhat::Holds(_))) { self.what = Some(PacketWhat::Holds(Default::default())); }
                let Some(PacketWhat::Holds(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            162 => {
                if !matches!(self.what, Some(PacketWhat::Got(_))) { self.what = Some(PacketWhat::Got(Default::default())); }
                let Some(PacketWhat::Got(v)) = &mut self.what else { return None };
                To::Message(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match &self.what {
            None => {}
            Some(PacketWhat::Question(v)) => { put_message(out, 1, v); }
            Some(PacketWhat::Answer(v)) => { put_message(out, 2, v); }
            Some(PacketWhat::Hello(v)) => { put_message(out, 3, v); }
            Some(PacketWhat::Event(v)) => { put_bytes(out, 4, v.as_bytes()); }
            Some(PacketWhat::Idle(v)) => { put_message(out, 5, v); }
            Some(PacketWhat::Offer(v)) => { put_message(out, 6, v); }
            Some(PacketWhat::Take(v)) => { put_message(out, 7, v); }
            Some(PacketWhat::Taken(v)) => { put_message(out, 8, v); }
            Some(PacketWhat::Listed(v)) => { put_message(out, 10, v); }
            Some(PacketWhat::Digest(v)) => { put_message(out, 11, v); }
            Some(PacketWhat::Known(v)) => { put_message(out, 12, v); }
            Some(PacketWhat::Lacks(v)) => { put_message(out, 13, v); }
            Some(PacketWhat::JobChange(v)) => { put_message(out, 14, v); }
            Some(PacketWhat::PassedOver(v)) => { put_message(out, 15, v); }
            Some(PacketWhat::Survey(v)) => { put_message(out, 16, v); }
            Some(PacketWhat::Surveyed(v)) => { put_message(out, 17, v); }
            Some(PacketWhat::Relay(v)) => { put_message(out, 18, v); }
            Some(PacketWhat::Holds(v)) => { put_message(out, 19, v); }
            Some(PacketWhat::Got(v)) => { put_message(out, 20, v); }
        }
        if self.wants != 0 { put_fixed32(out, 21, self.wants); }
    }
}

/// "I have heard that."
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Got {
    pub number: u32,
}

impl Got {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for Got {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::U32(&mut self.number),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.number != 0 { put_fixed32(out, 1, self.number); }
    }
}

/// One packet of something longer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub number: u32,
    pub at: u32,
    pub of: u32,
    pub data: Vec<u8>,
}

impl Said {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for Said {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::U32(&mut self.number),
            16 => To::U32(&mut self.at),
            24 => To::U32(&mut self.of),
            34 => To::Bytes(&mut self.data),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.number != 0 { put_fixed32(out, 1, self.number); }
        some_u64(out, 2, u64::from(self.at));
        some_u64(out, 3, u64::from(self.of));
        some_bytes(out, 4, &self.data);
    }
}

/// What `Question::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum QuestionWhat {
    /// A `Request` of the other device's app.
    PassedOn(Vec<u8>),
}

impl QuestionWhat {
    pub const PASSED_ON: u32 = 1;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    /// Whose: `hs_access::Who`.
    pub by: Vec<u8>,
    /// `None`: nothing, or something that is not known.
    pub what: Option<QuestionWhat>,
}

impl Question {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Question {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            18 => To::Bytes(&mut self.by),
            10 => {
                if !matches!(self.what, Some(QuestionWhat::PassedOn(_))) { self.what = Some(QuestionWhat::PassedOn(Default::default())); }
                let Some(QuestionWhat::PassedOn(v)) = &mut self.what else { return None };
                To::Bytes(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match &self.what {
            None => {}
            Some(QuestionWhat::PassedOn(v)) => { put_bytes(out, 1, v); }
        }
        some_bytes(out, 2, &self.by);
    }
}

/// Every few seconds, and whenever something changes; one for each machine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hello {
    /// Which versions of all this a device speaks. These three fields, and that a hello is
    /// field 3 of a packet, stay as they are for good: so devices that are far apart still
    /// learn that they are, and what to call each other.
    pub lowest: u32,
    pub highest: u32,
    pub name: String,
    pub revision: u32,
    /// The numbers of its machines, so that one that was taken away goes.
    pub machines: Vec<u32>,
    /// The slicer that is here.
    pub release: Option<Release>,
    pub station: Option<Station>,
    /// One of the others that are here, a different one each time.
    pub another: Option<Release>,
}

impl Hello {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Hello {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.lowest),
            16 => To::U32(&mut self.highest),
            26 => To::Text(&mut self.name),
            32 => To::U32(&mut self.revision),
            40 | 42 => To::U32s(&mut self.machines),
            50 => To::Message(self.release.get_or_insert_with(Default::default)),
            58 => To::Message(self.station.get_or_insert_with(Default::default)),
            66 => To::Message(self.another.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.lowest));
        some_u64(out, 2, u64::from(self.highest));
        some_bytes(out, 3, self.name.as_bytes());
        some_u64(out, 4, u64::from(self.revision));
        u32::put_all(out, 5, &self.machines);
        if let Some(v) = &self.release { put_message(out, 6, v); }
        if let Some(v) = &self.station { put_message(out, 7, v); }
        if let Some(v) = &self.another { put_message(out, 8, v); }
    }
}

/// What `Station::shape` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum StationShape {
    /// The radius of a round bed.
    Round(f32),
    /// How far a belt goes on after a print.
    Belt(f32),
}

impl StationShape {
    pub const ROUND: u32 = 7;
    pub const BELT: u32 = 8;
}

/// A machine, and how it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Station {
    pub number: u32,
    pub kind: Kind,
    pub model: String,
    pub min: Vec<f32>,
    pub max: Vec<f32>,
    pub heat: Vec<f32>,
    pub finest: u32,
    pub nozzle: u32,
    /// Turns a minute. For what has a laser alone, the same as `scale`: devices of before the
    /// end of December 2026 look here.
    pub spindle: f32,
    pub resting: bool,
    pub loaded: Option<Material>,
    /// What is being put on.
    pub changing: Option<Material>,
    /// The part that it asks for other material for.
    pub asks: Option<OfPart>,
    /// How much filament there is, in mm, if that is known.
    pub left: Option<f32>,
    /// Too little of it does not keep it from beginning.
    pub swaps: bool,
    pub by_hand: bool,
    /// Everything that it makes things with, by the numbers of `Kind`, `kind` too. None: `kind`
    /// alone.
    pub tools: Vec<u32>,
    /// Which `S` is its laser's full power.
    pub scale: f32,
    /// It has nothing to do, and there is nothing for it.
    pub idle: bool,
    /// Which cameras know how they see it, as in `Needs`.
    pub eyes: u32,
    /// The other places that filament comes from, if there are several: `loaded` and `left` are
    /// of the first.
    pub more: Vec<Spot>,
    /// Where `changing` goes: 0 for the first.
    pub changing_at: u32,
    /// `None`: nothing, or something that is not known.
    pub shape: Option<StationShape>,
}

impl Station {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 24;
}

impl Owned for Station {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.number),
            16 => To::U32(&mut self.kind.0),
            26 => To::Text(&mut self.model),
            37 | 34 => To::F32s(&mut self.min),
            45 | 42 => To::F32s(&mut self.max),
            53 | 50 => To::F32s(&mut self.heat),
            72 => To::U32(&mut self.finest),
            80 => To::U32(&mut self.nozzle),
            93 => To::F32(&mut self.spindle),
            96 => To::Bool(&mut self.resting),
            106 => To::Message(self.loaded.get_or_insert_with(Default::default)),
            114 => To::Message(self.changing.get_or_insert_with(Default::default)),
            122 => To::Message(self.asks.get_or_insert_with(Default::default)),
            133 => To::F32(self.left.get_or_insert_with(Default::default)),
            136 => To::Bool(&mut self.swaps),
            144 => To::Bool(&mut self.by_hand),
            152 | 154 => To::U32s(&mut self.tools),
            165 => To::F32(&mut self.scale),
            168 => To::Bool(&mut self.idle),
            176 => To::U32(&mut self.eyes),
            186 => { self.more.push(Default::default()); To::Message(self.more.last_mut()?) }
            192 => To::U32(&mut self.changing_at),
            61 => {
                if !matches!(self.shape, Some(StationShape::Round(_))) { self.shape = Some(StationShape::Round(Default::default())); }
                let Some(StationShape::Round(v)) = &mut self.shape else { return None };
                To::F32(v)
            }
            69 => {
                if !matches!(self.shape, Some(StationShape::Belt(_))) { self.shape = Some(StationShape::Belt(Default::default())); }
                let Some(StationShape::Belt(v)) = &mut self.shape else { return None };
                To::F32(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.number));
        some_u64(out, 2, u64::from(self.kind.0));
        some_bytes(out, 3, self.model.as_bytes());
        f32::put_all(out, 4, &self.min);
        f32::put_all(out, 5, &self.max);
        f32::put_all(out, 6, &self.heat);
        match &self.shape {
            None => {}
            Some(StationShape::Round(v)) => { put_fixed32(out, 7, v.to_bits()); }
            Some(StationShape::Belt(v)) => { put_fixed32(out, 8, v.to_bits()); }
        }
        some_u64(out, 9, u64::from(self.finest));
        some_u64(out, 10, u64::from(self.nozzle));
        if self.spindle.to_bits() != 0 { put_fixed32(out, 11, self.spindle.to_bits()); }
        some_u64(out, 12, u64::from(self.resting));
        if let Some(v) = &self.loaded { put_message(out, 13, v); }
        if let Some(v) = &self.changing { put_message(out, 14, v); }
        if let Some(v) = &self.asks { put_message(out, 15, v); }
        if let Some(v) = &self.left { put_fixed32(out, 16, v.to_bits()); }
        some_u64(out, 17, u64::from(self.swaps));
        some_u64(out, 18, u64::from(self.by_hand));
        u32::put_all(out, 19, &self.tools);
        if self.scale.to_bits() != 0 { put_fixed32(out, 20, self.scale.to_bits()); }
        some_u64(out, 21, u64::from(self.idle));
        some_u64(out, 22, u64::from(self.eyes));
        for v in &self.more { put_message(out, 23, v); }
        some_u64(out, 24, u64::from(self.changing_at));
    }
}

/// A print head, a place in a changer, or a holder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    pub loaded: Option<Material>,
    /// In mm, if that is known.
    pub left: Option<f32>,
    /// It goes into a print together with what is elsewhere only if somebody changes it by hand.
    pub alone: bool,
}

impl Spot {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Spot {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.loaded.get_or_insert_with(Default::default)),
            21 => To::F32(self.left.get_or_insert_with(Default::default)),
            24 => To::Bool(&mut self.alone),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.loaded { put_message(out, 1, v); }
        if let Some(v) = &self.left { put_fixed32(out, 2, v.to_bits()); }
        some_u64(out, 3, u64::from(self.alone));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key {
    /// The device that a package was added on, and its number there.
    pub home: Vec<u8>,
    pub number: u32,
}

impl Key {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Key {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.home),
            16 => To::U32(&mut self.number),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.home);
        some_u64(out, 2, u64::from(self.number));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfPart {
    pub package: Option<Key>,
    pub part: u32,
}

impl OfPart {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for OfPart {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.package.get_or_insert_with(Default::default)),
            16 => To::U32(&mut self.part),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.package { put_message(out, 1, v); }
        some_u64(out, 2, u64::from(self.part));
    }
}

/// A package. Its key is "q" ‖ home[8] ‖ number[4].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub rank: i32,
    pub copies: u32,
    pub held: bool,
    /// What devices call the file that says what it is made of, a `List`.
    pub list: Vec<u8>,
    /// Only some of one part of it is this group's to make, for another group.
    pub origin: Option<Origin>,
    /// When it was added, in seconds since 1970, if anybody knew.
    pub added: u32,
}

impl Sheet {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for Sheet {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::I32(&mut self.rank),
            16 => To::U32(&mut self.copies),
            24 => To::Bool(&mut self.held),
            34 => To::Bytes(&mut self.list),
            42 => To::Message(self.origin.get_or_insert_with(Default::default)),
            48 => To::U32(&mut self.added),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, unsigned(self.rank));
        some_u64(out, 2, u64::from(self.copies));
        some_u64(out, 3, u64::from(self.held));
        some_bytes(out, 4, &self.list);
        if let Some(v) = &self.origin { put_message(out, 5, v); }
        some_u64(out, 6, u64::from(self.added));
    }
}

/// A part of one. Its key is that ‖ which of its parts[2].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub copies: u32,
    pub held: bool,
    pub wish: Option<Wish>,
    pub counts: Vec<Count>,
    pub claims: Vec<Claim>,
    /// Which one of the package each claim is for. Of one that is not here nobody knows.
    pub claimed: Vec<ClaimedFor>,
    /// How `counts` go over the package's copies.
    pub placed: Vec<MadeFor>,
    /// More of the wish, as in `Wish`.
    pub any: Vec<Material>,
    pub near: u32,
    pub as_loaded: bool,
    /// What other groups make.
    pub lots: Vec<Lot>,
    /// How many those have made whose lots are over.
    pub outside: u32,
    /// And for which of the package's copies, as far as that is known.
    pub outside_sets: Vec<u32>,
    /// The number of the next lot.
    pub next_lot: u32,
    /// The rest of `Wish`.
    pub each: Vec<Material>,
    pub changed_by_hand: bool,
}

impl Tally {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 16;
}

impl Owned for Tally {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.copies),
            16 => To::Bool(&mut self.held),
            26 => To::Message(self.wish.get_or_insert_with(Default::default)),
            34 => { self.counts.push(Default::default()); To::Message(self.counts.last_mut()?) }
            42 => { self.claims.push(Default::default()); To::Message(self.claims.last_mut()?) }
            50 => { self.claimed.push(Default::default()); To::Message(self.claimed.last_mut()?) }
            58 => { self.placed.push(Default::default()); To::Message(self.placed.last_mut()?) }
            66 => { self.any.push(Default::default()); To::Message(self.any.last_mut()?) }
            72 => To::U32(&mut self.near),
            80 => To::Bool(&mut self.as_loaded),
            90 => { self.lots.push(Default::default()); To::Message(self.lots.last_mut()?) }
            96 => To::U32(&mut self.outside),
            104 | 106 => To::U32s(&mut self.outside_sets),
            112 => To::U32(&mut self.next_lot),
            122 => { self.each.push(Default::default()); To::Message(self.each.last_mut()?) }
            128 => To::Bool(&mut self.changed_by_hand),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.copies));
        some_u64(out, 2, u64::from(self.held));
        if let Some(v) = &self.wish { put_message(out, 3, v); }
        for v in &self.counts { put_message(out, 4, v); }
        for v in &self.claims { put_message(out, 5, v); }
        for v in &self.claimed { put_message(out, 6, v); }
        for v in &self.placed { put_message(out, 7, v); }
        for v in &self.any { put_message(out, 8, v); }
        some_u64(out, 9, u64::from(self.near));
        some_u64(out, 10, u64::from(self.as_loaded));
        for v in &self.lots { put_message(out, 11, v); }
        some_u64(out, 12, u64::from(self.outside));
        u32::put_all(out, 13, &self.outside_sets);
        some_u64(out, 14, u64::from(self.next_lot));
        for v in &self.each { put_message(out, 15, v); }
        some_u64(out, 16, u64::from(self.changed_by_hand));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaimedFor {
    pub device: Vec<u8>,
    pub token: u32,
    pub set: u32,
}

impl ClaimedFor {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for ClaimedFor {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.device),
            21 => To::U32(&mut self.token),
            24 => To::U32(&mut self.set),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.device);
        if self.token != 0 { put_fixed32(out, 2, self.token); }
        some_u64(out, 3, u64::from(self.set));
    }
}

/// What one device has made, for each of the package. As with `Count` only that one changes
/// it, and only upwards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MadeFor {
    pub device: Vec<u8>,
    pub made: Vec<u32>,
    pub bad: Vec<u32>,
}

impl MadeFor {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for MadeFor {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.device),
            16 | 18 => To::U32s(&mut self.made),
            24 | 26 => To::U32s(&mut self.bad),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.device);
        u32::put_all(out, 2, &self.made);
        u32::put_all(out, 3, &self.bad);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Count {
    pub device: Vec<u8>,
    pub made: u32,
    /// Those of all that are made which were no good after all.
    pub bad: u32,
}

impl Count {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Count {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.device),
            16 => To::U32(&mut self.made),
            24 => To::U32(&mut self.bad),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.device);
        some_u64(out, 2, u64::from(self.made));
        some_u64(out, 3, u64::from(self.bad));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Claim {
    pub by: Option<Machine>,
    pub token: u32,
    pub name: String,
}

impl Claim {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Claim {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.by.get_or_insert_with(Default::default)),
            21 => To::U32(&mut self.token),
            26 => To::Text(&mut self.name),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.by { put_message(out, 1, v); }
        if self.token != 0 { put_fixed32(out, 2, self.token); }
        some_bytes(out, 3, self.name.as_bytes());
    }
}

/// How the group that gives a lot has it in its `Tally`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lot {
    pub group: u32,
    pub token: u64,
    pub count: u32,
    pub made: u32,
    pub number: u32,
    /// Of all that are to be made of the part, in the order of the package's copies, which one is
    /// the first, counted from 1. 0: it does not matter.
    pub first: u32,
}

impl Lot {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for Lot {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            17 => To::U64(&mut self.token),
            24 => To::U32(&mut self.count),
            32 => To::U32(&mut self.made),
            40 => To::U32(&mut self.number),
            48 => To::U32(&mut self.first),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.token != 0 { put_fixed64(out, 2, self.token); }
        some_u64(out, 3, u64::from(self.count));
        some_u64(out, 4, u64::from(self.made));
        some_u64(out, 5, u64::from(self.number));
        some_u64(out, 6, u64::from(self.first));
    }
}

/// For the group that a job was added in, from each that has some of it: whoever looks for something
/// to make is sent where some of it is not begun. Said when it changes, and now and then. What
/// nobody says that they have is on its way between two groups, and will be somebody's in a moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holds {
    pub group: u32,
    pub job: Option<Key>,
    /// Of each part, how many nobody has begun, and how many there are together with those that
    /// machines of this group are making or have made. None: nothing any more.
    pub left: Vec<u32>,
    pub all: Vec<u32>,
    /// Which device says so, and which time it is: what it said before that comes too late.
    pub device: Vec<u8>,
    pub turn: u32,
}

impl Holds {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for Holds {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            18 => To::Message(self.job.get_or_insert_with(Default::default)),
            24 | 26 => To::U32s(&mut self.left),
            32 | 34 => To::U32s(&mut self.all),
            42 => To::Bytes(&mut self.device),
            48 => To::U32(&mut self.turn),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if let Some(v) = &self.job { put_message(out, 2, v); }
        u32::put_all(out, 3, &self.left);
        u32::put_all(out, 4, &self.all);
        some_bytes(out, 5, &self.device);
        some_u64(out, 6, u64::from(self.turn));
    }
}

/// Where the group that takes it has it from. The package's key there is the token, and 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Origin {
    pub group: u32,
    pub of: Option<OfPart>,
    /// The giver has it in its records. Before that nothing is begun.
    pub settled: bool,
    /// Since when: a device of the giver's that is not as far as that yet cannot say anything.
    pub term: u64,
    pub count: u32,
    /// As in `Lot`.
    pub first: u32,
    /// How many of the part each of the package's copies has, and how many copies there are.
    pub each: u32,
    pub copies: u32,
    /// The package that somebody added, whichever groups this has come through.
    pub job: Option<Key>,
}

impl Origin {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 9;
}

impl Owned for Origin {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            18 => To::Message(self.of.get_or_insert_with(Default::default)),
            24 => To::Bool(&mut self.settled),
            32 => To::U64(&mut self.term),
            40 => To::U32(&mut self.count),
            48 => To::U32(&mut self.first),
            56 => To::U32(&mut self.each),
            64 => To::U32(&mut self.copies),
            74 => To::Message(self.job.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if let Some(v) = &self.of { put_message(out, 2, v); }
        some_u64(out, 3, u64::from(self.settled));
        some_u64(out, 4, self.term);
        some_u64(out, 5, u64::from(self.count));
        some_u64(out, 6, u64::from(self.first));
        some_u64(out, 7, u64::from(self.each));
        some_u64(out, 8, u64::from(self.copies));
        if let Some(v) = &self.job { put_message(out, 9, v); }
    }
}

/// "We have machines that do nothing, and would like to make this."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Idle {
    pub group: u32,
    /// The answer has it too.
    pub number: u32,
    /// One of each sort, and how many of it there are.
    pub machines: Vec<Station>,
    pub count: Vec<u32>,
    /// They would put other filament on for it.
    pub loads: bool,
    /// The first in the line that they could make. What comes before it will do too.
    pub job: Option<Key>,
    /// Within a group: who asks.
    pub device: Vec<u8>,
}

impl Idle {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for Idle {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            21 => To::U32(&mut self.number),
            26 => { self.machines.push(Default::default()); To::Message(self.machines.last_mut()?) }
            32 | 34 => To::U32s(&mut self.count),
            40 => To::Bool(&mut self.loads),
            50 => To::Message(self.job.get_or_insert_with(Default::default)),
            58 => To::Bytes(&mut self.device),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.number != 0 { put_fixed32(out, 2, self.number); }
        for v in &self.machines { put_message(out, 3, v); }
        u32::put_all(out, 4, &self.count);
        some_u64(out, 5, u64::from(self.loads));
        if let Some(v) = &self.job { put_message(out, 6, v); }
        some_bytes(out, 7, &self.device);
    }
}

/// "You could make this." It is kept for them for a moment. Or: "Not here, but there."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub group: u32,
    pub number: u32,
    /// 0: there is nothing.
    pub count: u32,
    pub of: Option<OfPart>,
    pub list: Vec<u8>,
    pub added: u32,
    /// As in `Origin`.
    pub job: Option<Key>,
    pub rank: i32,
    /// Within a group: for whom.
    pub device: Vec<u8>,
    /// Another group has some of it.
    pub go_to: Option<u32>,
    /// All of it is spoken for, and of what comes behind it up to this one, which is not.
    pub go_for: Option<Key>,
    /// It is being settled who has it: ask again in a moment.
    pub wait: bool,
}

impl Offer {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 12;
}

impl Owned for Offer {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            21 => To::U32(&mut self.number),
            24 => To::U32(&mut self.count),
            34 => To::Message(self.of.get_or_insert_with(Default::default)),
            42 => To::Bytes(&mut self.list),
            48 => To::U32(&mut self.added),
            58 => To::Message(self.job.get_or_insert_with(Default::default)),
            64 => To::I32(&mut self.rank),
            74 => To::Bytes(&mut self.device),
            80 => To::U32(self.go_to.get_or_insert_with(Default::default)),
            90 => To::Message(self.go_for.get_or_insert_with(Default::default)),
            96 => To::Bool(&mut self.wait),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.number != 0 { put_fixed32(out, 2, self.number); }
        some_u64(out, 3, u64::from(self.count));
        if let Some(v) = &self.of { put_message(out, 4, v); }
        some_bytes(out, 5, &self.list);
        some_u64(out, 6, u64::from(self.added));
        if let Some(v) = &self.job { put_message(out, 7, v); }
        some_u64(out, 8, unsigned(self.rank));
        some_bytes(out, 9, &self.device);
        if let Some(v) = &self.go_to { put_u64(out, 10, u64::from(*v)); }
        if let Some(v) = &self.go_for { put_message(out, 11, v); }
        some_u64(out, 12, u64::from(self.wait));
    }
}

/// "We have this lot of yours, and it stands so."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Take {
    pub group: u32,
    pub token: u64,
    pub of: Option<OfPart>,
    /// 0: we have no such lot.
    pub count: u32,
    pub made: u32,
    /// All is made, and nothing will change about it any more.
    pub over: bool,
    /// As in `Origin`; 0 while it is not settled.
    pub term: u64,
    pub since: u32,
}

impl Take {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Take {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            17 => To::U64(&mut self.token),
            26 => To::Message(self.of.get_or_insert_with(Default::default)),
            32 => To::U32(&mut self.count),
            40 => To::U32(&mut self.made),
            48 => To::Bool(&mut self.over),
            56 => To::U64(&mut self.term),
            64 => To::U32(&mut self.since),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.token != 0 { put_fixed64(out, 2, self.token); }
        if let Some(v) = &self.of { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.count));
        some_u64(out, 5, u64::from(self.made));
        some_u64(out, 6, u64::from(self.over));
        some_u64(out, 7, self.term);
        some_u64(out, 8, u64::from(self.since));
    }
}

/// "And so it stands with us."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taken {
    pub group: u32,
    pub token: u64,
    /// 0: it is not yours to make, or not any more.
    pub count: u32,
    pub made: u32,
    pub over: bool,
    pub term: u64,
    pub since: u32,
    pub first: u32,
    pub each: u32,
    pub copies: u32,
    pub of: Option<OfPart>,
}

impl Taken {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 11;
}

impl Owned for Taken {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            17 => To::U64(&mut self.token),
            24 => To::U32(&mut self.count),
            32 => To::U32(&mut self.made),
            40 => To::Bool(&mut self.over),
            48 => To::U64(&mut self.term),
            56 => To::U32(&mut self.since),
            64 => To::U32(&mut self.first),
            72 => To::U32(&mut self.each),
            80 => To::U32(&mut self.copies),
            90 => To::Message(self.of.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.token != 0 { put_fixed64(out, 2, self.token); }
        some_u64(out, 3, u64::from(self.count));
        some_u64(out, 4, u64::from(self.made));
        some_u64(out, 5, u64::from(self.over));
        some_u64(out, 6, self.term);
        some_u64(out, 7, u64::from(self.since));
        some_u64(out, 8, u64::from(self.first));
        some_u64(out, 9, u64::from(self.each));
        some_u64(out, 10, u64::from(self.copies));
        if let Some(v) = &self.of { put_message(out, 11, v); }
    }
}

/// A package, as the group that it was added in tells of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub key: Option<Key>,
    pub group: u32,
    /// The higher of two is right: the group's newest record of it, and which half hour it is,
    /// as one that nobody tells of any more goes after a while.
    pub term: u64,
    pub count: u32,
    pub beat: u32,
    pub rank: i32,
    pub copies: u32,
    pub held: bool,
    /// Somebody has taken it out.
    pub gone: bool,
    pub name: String,
    pub added: u32,
    pub parts: Vec<Stands>,
    /// What it asks of machines: there are so many, and together they are this. Not all of them need
    /// to be here.
    pub ways_count: u32,
    pub ways_are: u32,
    pub ways: Vec<Way>,
    /// How often it was told since those three were as they are.
    pub turn: u32,
}

impl Listed {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 16;
}

impl Owned for Listed {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.key.get_or_insert_with(Default::default)),
            16 => To::U32(&mut self.group),
            24 => To::U64(&mut self.term),
            32 => To::U32(&mut self.count),
            40 => To::U32(&mut self.beat),
            48 => To::I32(&mut self.rank),
            56 => To::U32(&mut self.copies),
            64 => To::Bool(&mut self.held),
            72 => To::Bool(&mut self.gone),
            82 => To::Text(&mut self.name),
            88 => To::U32(&mut self.added),
            98 => { self.parts.push(Default::default()); To::Message(self.parts.last_mut()?) }
            104 => To::U32(&mut self.ways_count),
            117 => To::U32(&mut self.ways_are),
            122 => { self.ways.push(Default::default()); To::Message(self.ways.last_mut()?) }
            128 => To::U32(&mut self.turn),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.key { put_message(out, 1, v); }
        some_u64(out, 2, u64::from(self.group));
        some_u64(out, 3, self.term);
        some_u64(out, 4, u64::from(self.count));
        some_u64(out, 5, u64::from(self.beat));
        some_u64(out, 6, unsigned(self.rank));
        some_u64(out, 7, u64::from(self.copies));
        some_u64(out, 8, u64::from(self.held));
        some_u64(out, 9, u64::from(self.gone));
        some_bytes(out, 10, self.name.as_bytes());
        some_u64(out, 11, u64::from(self.added));
        for v in &self.parts { put_message(out, 12, v); }
        some_u64(out, 13, u64::from(self.ways_count));
        if self.ways_are != 0 { put_fixed32(out, 14, self.ways_are); }
        for v in &self.ways { put_message(out, 15, v); }
        some_u64(out, 16, u64::from(self.turn));
    }
}

/// How a part of one stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stands {
    pub name: String,
    /// In each of the package.
    pub copies: u32,
    pub made: u32,
    pub making: u32,
    /// How many nobody has begun, and may.
    pub left: u32,
    pub held: bool,
}

impl Stands {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for Stands {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 => To::U32(&mut self.copies),
            24 => To::U32(&mut self.made),
            32 => To::U32(&mut self.making),
            40 => To::U32(&mut self.left),
            48 => To::Bool(&mut self.held),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_u64(out, 2, u64::from(self.copies));
        some_u64(out, 3, u64::from(self.made));
        some_u64(out, 4, u64::from(self.making));
        some_u64(out, 5, u64::from(self.left));
        some_u64(out, 6, u64::from(self.held));
    }
}

/// One way to make a part: a file, as far as it matters for who can.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Way {
    pub number: u32,
    pub part: u32,
    pub needs: Option<Needs>,
    pub wish: Option<Wish>,
    /// Only for machines that can do the same as one of these.
    pub sliced: bool,
    pub like: Vec<Station>,
}

impl Way {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for Way {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.number),
            16 => To::U32(&mut self.part),
            26 => To::Message(self.needs.get_or_insert_with(Default::default)),
            34 => To::Message(self.wish.get_or_insert_with(Default::default)),
            40 => To::Bool(&mut self.sliced),
            50 => { self.like.push(Default::default()); To::Message(self.like.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.number));
        some_u64(out, 2, u64::from(self.part));
        if let Some(v) = &self.needs { put_message(out, 3, v); }
        if let Some(v) = &self.wish { put_message(out, 4, v); }
        some_u64(out, 5, u64::from(self.sliced));
        for v in &self.like { put_message(out, 6, v); }
    }
}

/// "Is this what you have too?"
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Digest {
    pub group: u32,
    pub count: u32,
    pub sum: u64,
    /// How many devices with machines the group has.
    pub devices: u32,
    /// The jobs are in 32 heaps, by a hash of their keys: the lower half of each heap's sum, four
    /// bytes for each, the lowest first. So only what differs has to be named.
    pub heaps: Vec<u8>,
}

impl Digest {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 5;
}

impl Owned for Digest {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            16 => To::U32(&mut self.count),
            25 => To::U64(&mut self.sum),
            32 => To::U32(&mut self.devices),
            42 => To::Bytes(&mut self.heaps),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        some_u64(out, 2, u64::from(self.count));
        if self.sum != 0 { put_fixed64(out, 3, self.sum); }
        some_u64(out, 4, u64::from(self.devices));
        some_bytes(out, 5, &self.heaps);
    }
}

/// "It is not. We have these."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub group: u32,
    /// By their keys, each behind the one before.
    pub jobs: Vec<KnownJob>,
    /// All behind this one, and up to the last of them, or to the end.
    pub behind: Option<Key>,
    pub end: bool,
    /// Only of these heaps: 1 << the number of each, added up. 0: of all.
    pub heaps: u32,
}

impl Known {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 5;
}

impl Owned for Known {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            18 => { self.jobs.push(Default::default()); To::Message(self.jobs.last_mut()?) }
            26 => To::Message(self.behind.get_or_insert_with(Default::default)),
            32 => To::Bool(&mut self.end),
            40 => To::U32(&mut self.heaps),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        for v in &self.jobs { put_message(out, 2, v); }
        if let Some(v) = &self.behind { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.end));
        some_u64(out, 5, u64::from(self.heaps));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KnownJob {
    pub key: Option<Key>,
    pub term: u64,
    pub count: u32,
    pub beat: u32,
    pub gone: bool,
    pub turn: u32,
}

impl KnownJob {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for KnownJob {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.key.get_or_insert_with(Default::default)),
            16 => To::U64(&mut self.term),
            24 => To::U32(&mut self.count),
            32 => To::U32(&mut self.beat),
            40 => To::Bool(&mut self.gone),
            48 => To::U32(&mut self.turn),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.key { put_message(out, 1, v); }
        some_u64(out, 2, self.term);
        some_u64(out, 3, u64::from(self.count));
        some_u64(out, 4, u64::from(self.beat));
        some_u64(out, 5, u64::from(self.gone));
        some_u64(out, 6, u64::from(self.turn));
    }
}

/// "Then tell us of those."
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lacks {
    pub group: u32,
    pub jobs: Vec<Key>,
}

impl Lacks {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Lacks {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            18 => { self.jobs.push(Default::default()); To::Message(self.jobs.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        for v in &self.jobs { put_message(out, 2, v); }
    }
}

/// What `JobChange::what` is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum JobChangeWhat {
    Remove,
    Rank(i32),
    Copies(u32),
    Hold(bool),
}

impl JobChangeWhat {
    pub const REMOVE: u32 = 4;
    pub const RANK: u32 = 5;
    pub const COPIES: u32 = 6;
    pub const HOLD: u32 = 7;
}

/// For the group that a package was added in. Said until it is so.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobChange {
    pub group: u32,
    pub number: u32,
    pub job: Option<Key>,
    /// `None`: nothing, or something that is not known.
    pub what: Option<JobChangeWhat>,
}

impl JobChange {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 7;
}

impl Owned for JobChange {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            21 => To::U32(&mut self.number),
            26 => To::Message(self.job.get_or_insert_with(Default::default)),
            34 => { self.what = Some(JobChangeWhat::Remove); return None }
            40 => {
                if !matches!(self.what, Some(JobChangeWhat::Rank(_))) { self.what = Some(JobChangeWhat::Rank(Default::default())); }
                let Some(JobChangeWhat::Rank(v)) = &mut self.what else { return None };
                To::I32(v)
            }
            48 => {
                if !matches!(self.what, Some(JobChangeWhat::Copies(_))) { self.what = Some(JobChangeWhat::Copies(Default::default())); }
                let Some(JobChangeWhat::Copies(v)) = &mut self.what else { return None };
                To::U32(v)
            }
            56 => {
                if !matches!(self.what, Some(JobChangeWhat::Hold(_))) { self.what = Some(JobChangeWhat::Hold(Default::default())); }
                let Some(JobChangeWhat::Hold(v)) = &mut self.what else { return None };
                To::Bool(v)
            }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.number != 0 { put_fixed32(out, 2, self.number); }
        if let Some(v) = &self.job { put_message(out, 3, v); }
        match &self.what {
            None => {}
            Some(JobChangeWhat::Remove) => put_length(out, 4, 0),
            Some(JobChangeWhat::Rank(v)) => { put_i32(out, 5, *v); }
            Some(JobChangeWhat::Copies(v)) => { put_u64(out, 6, u64::from(*v)); }
            Some(JobChangeWhat::Hold(v)) => { put_u64(out, 7, u64::from(*v)); }
        }
    }
}

/// "These are spoken for, or cannot be had now." What such a machine could make, from the one in
/// the line until before the other, or that one alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassedOver {
    pub machine: Option<Station>,
    pub from: Option<Key>,
    pub until: Option<Key>,
    /// Milliseconds.
    pub lasts: u32,
}

impl PassedOver {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for PassedOver {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.machine.get_or_insert_with(Default::default)),
            18 => To::Message(self.from.get_or_insert_with(Default::default)),
            26 => To::Message(self.until.get_or_insert_with(Default::default)),
            32 => To::U32(&mut self.lasts),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.machine { put_message(out, 1, v); }
        if let Some(v) = &self.from { put_message(out, 2, v); }
        if let Some(v) = &self.until { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.lasts));
    }
}

/// "How do you stand?" Every device says it to those that it is linked with, once, and gathers
/// what they answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Survey {
    pub group: u32,
    pub number: u32,
    /// Of which machines names are wanted: 1 << their `How`, added up. 0: none.
    pub states: u32,
    /// And only of those with this in their name, in small letters.
    pub text: String,
    /// The first ones behind this one.
    pub behind: Option<Row>,
}

impl Survey {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 5;
}

impl Owned for Survey {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            21 => To::U32(&mut self.number),
            24 => To::U32(&mut self.states),
            34 => To::Text(&mut self.text),
            42 => To::Message(self.behind.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        if self.number != 0 { put_fixed32(out, 2, self.number); }
        some_u64(out, 3, u64::from(self.states));
        some_bytes(out, 4, self.text.as_bytes());
        if let Some(v) = &self.behind { put_message(out, 5, v); }
    }
}

/// All that has been gathered so far, in place of what was said before.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surveyed {
    pub number: u32,
    /// How many machines there are in each `How`.
    pub counts: Vec<u32>,
    /// How many of them were asked for, and the first of those.
    pub found: u32,
    pub rows: Vec<Row>,
    /// How many devices have answered.
    pub devices: u32,
    /// Which time this one says it.
    pub turn: u32,
    /// Only if no names are wanted: how many devices with machines each group has, so that it is
    /// known how many have not answered. 1 to 16 is what the group says itself, 17 to 32 is 16 more
    /// than what others remember of one, and 0 is not known. By the lower ten bits of the group's
    /// number: six bits for each, the lowest first; or for a few of them two bytes, the lower one
    /// first, with that number in the ten lower bits and the size in the others.
    pub sizes: Vec<u8>,
    pub few_sizes: Vec<u8>,
}

impl Surveyed {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Surveyed {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 => To::U32(&mut self.number),
            16 | 18 => To::U32s(&mut self.counts),
            24 => To::U32(&mut self.found),
            34 => { self.rows.push(Default::default()); To::Message(self.rows.last_mut()?) }
            40 => To::U32(&mut self.devices),
            48 => To::U32(&mut self.turn),
            58 => To::Bytes(&mut self.sizes),
            66 => To::Bytes(&mut self.few_sizes),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if self.number != 0 { put_fixed32(out, 1, self.number); }
        u32::put_all(out, 2, &self.counts);
        some_u64(out, 3, u64::from(self.found));
        for v in &self.rows { put_message(out, 4, v); }
        some_u64(out, 5, u64::from(self.devices));
        some_u64(out, 6, u64::from(self.turn));
        some_bytes(out, 7, &self.sizes);
        some_bytes(out, 8, &self.few_sizes);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub name: String,
    pub device: Vec<u8>,
    pub number: u32,
    pub group: u32,
    /// `How`.
    pub how: u32,
    /// What it makes, or has made, how much of that is done, in hundredths, and how many seconds
    /// it takes from now on.
    pub what: String,
    pub done: u32,
    pub seconds: u32,
}

impl Row {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Row {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            18 => To::Bytes(&mut self.device),
            24 => To::U32(&mut self.number),
            32 => To::U32(&mut self.group),
            40 => To::U32(&mut self.how),
            50 => To::Text(&mut self.what),
            56 => To::U32(&mut self.done),
            64 => To::U32(&mut self.seconds),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_bytes(out, 2, &self.device);
        some_u64(out, 3, u64::from(self.number));
        some_u64(out, 4, u64::from(self.group));
        some_u64(out, 5, u64::from(self.how));
        some_bytes(out, 6, self.what.as_bytes());
        some_u64(out, 7, u64::from(self.done));
        some_u64(out, 8, u64::from(self.seconds));
    }
}

/// A packet for a device that whoever sends it has no link with: any device of its group passes
/// it on, and the answer back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Relay {
    pub group: u32,
    pub to: Vec<u8>,
    pub from: Vec<u8>,
    pub question: Option<Said>,
    pub answer: Option<Said>,
}

impl Relay {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 5;
}

impl Owned for Relay {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.group),
            18 => To::Bytes(&mut self.to),
            26 => To::Bytes(&mut self.from),
            34 => To::Message(self.question.get_or_insert_with(Default::default)),
            42 => To::Message(self.answer.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.group));
        some_bytes(out, 2, &self.to);
        some_bytes(out, 3, &self.from);
        if let Some(v) = &self.question { put_message(out, 4, v); }
        if let Some(v) = &self.answer { put_message(out, 5, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    pub name: String,
    pub files: Vec<File>,
    pub parts: Vec<ListPart>,
    /// Which of the files is the assembly's own, counted from 1.
    pub book: u32,
}

impl List {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for List {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            18 => { self.files.push(Default::default()); To::Message(self.files.last_mut()?) }
            26 => { self.parts.push(Default::default()); To::Message(self.parts.last_mut()?) }
            32 => To::U32(&mut self.book),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        for v in &self.files { put_message(out, 2, v); }
        for v in &self.parts { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.book));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListPart {
    pub name: String,
    /// By their place in the list.
    pub files: Vec<u32>,
    /// How it is at first: a `Tally`, as it was written, for whoever makes its record.
    pub first: Vec<u8>,
    pub pieces: Vec<OfAssembly>,
}

impl ListPart {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for ListPart {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 | 18 => To::U32s(&mut self.files),
            26 => To::Bytes(&mut self.first),
            34 => { self.pieces.push(Default::default()); To::Message(self.pieces.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        u32::put_all(out, 2, &self.files);
        some_bytes(out, 3, &self.first);
        for v in &self.pieces { put_message(out, 4, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub next_id: u32,
    pub next_machine: u32,
    pub files: Vec<File>,
    pub packages: Vec<Package>,
    pub mine: Vec<Mine>,
    pub given: Vec<Given>,
    pub machines: Vec<KeptMachine>,
    pub barcodes: Vec<Barcode>,
    pub owed: Vec<Owed>,
    pub rolls: Vec<Roll>,
    pub label: Option<Label>,
    pub release: Option<Release>,
    pub screen_locked: bool,
    /// What devices call the file with this device's `Lapses`: 68 bytes.
    pub lapses: Vec<u8>,
    pub through: Option<Through>,
    /// Those that do not print.
    pub others: Vec<Release>,
    pub tongue: Option<Tongue>,
}

impl State {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 17;
}

impl Owned for State {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.next_id),
            16 => To::U32(&mut self.next_machine),
            26 => { self.files.push(Default::default()); To::Message(self.files.last_mut()?) }
            34 => { self.packages.push(Default::default()); To::Message(self.packages.last_mut()?) }
            42 => { self.mine.push(Default::default()); To::Message(self.mine.last_mut()?) }
            50 => { self.given.push(Default::default()); To::Message(self.given.last_mut()?) }
            58 => { self.machines.push(Default::default()); To::Message(self.machines.last_mut()?) }
            66 => { self.barcodes.push(Default::default()); To::Message(self.barcodes.last_mut()?) }
            74 => { self.owed.push(Default::default()); To::Message(self.owed.last_mut()?) }
            82 => { self.rolls.push(Default::default()); To::Message(self.rolls.last_mut()?) }
            90 => To::Message(self.label.get_or_insert_with(Default::default)),
            98 => To::Message(self.release.get_or_insert_with(Default::default)),
            104 => To::Bool(&mut self.screen_locked),
            114 => To::Bytes(&mut self.lapses),
            122 => To::Message(self.through.get_or_insert_with(Default::default)),
            130 => { self.others.push(Default::default()); To::Message(self.others.last_mut()?) }
            138 => To::Message(self.tongue.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.next_id));
        some_u64(out, 2, u64::from(self.next_machine));
        for v in &self.files { put_message(out, 3, v); }
        for v in &self.packages { put_message(out, 4, v); }
        for v in &self.mine { put_message(out, 5, v); }
        for v in &self.given { put_message(out, 6, v); }
        for v in &self.machines { put_message(out, 7, v); }
        for v in &self.barcodes { put_message(out, 8, v); }
        for v in &self.owed { put_message(out, 9, v); }
        for v in &self.rolls { put_message(out, 10, v); }
        if let Some(v) = &self.label { put_message(out, 11, v); }
        if let Some(v) = &self.release { put_message(out, 12, v); }
        some_u64(out, 13, u64::from(self.screen_locked));
        some_bytes(out, 14, &self.lapses);
        if let Some(v) = &self.through { put_message(out, 15, v); }
        for v in &self.others { put_message(out, 16, v); }
        if let Some(v) = &self.tongue { put_message(out, 17, v); }
    }
}

/// A camera that is a device of its own, in the group only to help.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Through {
    /// 8 bytes, as `Machine.device`.
    pub camera: Vec<u8>,
    /// What its owner calls it.
    pub name: String,
}

impl Through {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Through {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.camera),
            18 => To::Text(&mut self.name),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.camera);
        some_bytes(out, 2, self.name.as_bytes());
    }
}

/// A file: the time lapses of a device, the oldest first. What it is called is the group's
/// record `l` with the device's 8 bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lapses {
    pub lapses: Vec<Lapse>,
}

impl Lapses {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 1;
}

impl Owned for Lapses {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => { self.lapses.push(Default::default()); To::Message(self.lapses.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        for v in &self.lapses { put_message(out, 1, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lapse {
    /// Its number on that device.
    pub file: u32,
    pub shared: Vec<u8>,
    /// What was made, and on what.
    pub name: String,
    pub machine: String,
    pub pictures: u32,
}

impl Lapse {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 5;
}

impl Owned for Lapse {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.file),
            18 => To::Bytes(&mut self.shared),
            26 => To::Text(&mut self.name),
            34 => To::Text(&mut self.machine),
            40 => To::U32(&mut self.pictures),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.file));
        some_bytes(out, 2, &self.shared);
        some_bytes(out, 3, self.name.as_bytes());
        some_bytes(out, 4, self.machine.as_bytes());
        some_u64(out, 5, u64::from(self.pictures));
    }
}

/// A file that was added here and is in the group's queue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mine {
    pub file: u32,
    pub shared: Vec<u8>,
}

impl Mine {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Mine {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.file),
            18 => To::Bytes(&mut self.shared),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.file));
        some_bytes(out, 2, &self.shared);
    }
}

/// A package on its way to the group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Given {
    pub key: Option<Key>,
    pub sheet: Option<Sheet>,
}

impl Given {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 2;
}

impl Owned for Given {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.key.get_or_insert_with(Default::default)),
            18 => To::Message(self.sheet.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.key { put_message(out, 1, v); }
        if let Some(v) = &self.sheet { put_message(out, 2, v); }
    }
}

/// Something for the group to be told.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owed {
    pub part: Option<OfPart>,
    pub token: u32,
    pub outcome: Outcome,
}

impl Owed {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for Owed {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Message(self.part.get_or_insert_with(Default::default)),
            21 => To::U32(&mut self.token),
            24 => To::U32(&mut self.outcome.0),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        if let Some(v) = &self.part { put_message(out, 1, v); }
        if self.token != 0 { put_fixed32(out, 2, self.token); }
        some_u64(out, 3, u64::from(self.outcome.0));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptMachine {
    pub number: u32,
    /// Of one that was built in there are no settings, but only how it stands.
    pub set_up: Option<SetUp>,
    pub loaded: Option<Material>,
    pub resting: bool,
    pub on_bed: Option<OnBed>,
    pub roll: String,
    /// One that came off, whose name a person has not seen yet.
    pub off: String,
    pub swaps: bool,
    /// Without it, as if nobody had chosen.
    pub bed_rests: Option<f32>,
    pub by_hand: bool,
    pub films: bool,
    /// Without it, as if nobody had chosen.
    pub parks: Option<f32>,
    /// What its macros keep with `SAVE_VARIABLE`, as Python writes a dictionary.
    pub variables: String,
    pub sights: Vec<KeptSight>,
    /// All places that filament comes from, if there are several: then `loaded` and `roll` are of
    /// the first.
    pub spots: Vec<KeptSpot>,
}

impl KeptMachine {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 15;
}

impl Owned for KeptMachine {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.number),
            18 => To::Message(self.set_up.get_or_insert_with(Default::default)),
            26 => To::Message(self.loaded.get_or_insert_with(Default::default)),
            32 => To::Bool(&mut self.resting),
            42 => To::Message(self.on_bed.get_or_insert_with(Default::default)),
            50 => To::Text(&mut self.roll),
            58 => To::Text(&mut self.off),
            64 => To::Bool(&mut self.swaps),
            77 => To::F32(self.bed_rests.get_or_insert_with(Default::default)),
            80 => To::Bool(&mut self.by_hand),
            88 => To::Bool(&mut self.films),
            101 => To::F32(self.parks.get_or_insert_with(Default::default)),
            106 => To::Text(&mut self.variables),
            114 => { self.sights.push(Default::default()); To::Message(self.sights.last_mut()?) }
            122 => { self.spots.push(Default::default()); To::Message(self.spots.last_mut()?) }
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.number));
        if let Some(v) = &self.set_up { put_message(out, 2, v); }
        if let Some(v) = &self.loaded { put_message(out, 3, v); }
        some_u64(out, 4, u64::from(self.resting));
        if let Some(v) = &self.on_bed { put_message(out, 5, v); }
        some_bytes(out, 6, self.roll.as_bytes());
        some_bytes(out, 7, self.off.as_bytes());
        some_u64(out, 8, u64::from(self.swaps));
        if let Some(v) = &self.bed_rests { put_fixed32(out, 9, v.to_bits()); }
        some_u64(out, 10, u64::from(self.by_hand));
        some_u64(out, 11, u64::from(self.films));
        if let Some(v) = &self.parks { put_fixed32(out, 12, v.to_bits()); }
        some_bytes(out, 13, self.variables.as_bytes());
        for v in &self.sights { put_message(out, 14, v); }
        for v in &self.spots { put_message(out, 15, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptSight {
    /// As in `Sight`.
    pub eye: u32,
    pub is: Option<Through>,
    pub learned: Option<Learned>,
}

impl KeptSight {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 3;
}

impl Owned for KeptSight {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.eye),
            18 => To::Message(self.is.get_or_insert_with(Default::default)),
            26 => To::Message(self.learned.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.eye));
        if let Some(v) = &self.is { put_message(out, 2, v); }
        if let Some(v) = &self.learned { put_message(out, 3, v); }
    }
}

/// How a camera sees a machine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Learned {
    /// Millimetres along X for a dot to the right and for one down, and along Y.
    pub map: Vec<f32>,
    /// How large its pictures were.
    pub width: u32,
    pub height: u32,
    pub at: Vec<f32>,
    pub dot: Vec<f32>,
    pub off: f32,
    pub turns: bool,
    pub rough: bool,
}

impl Learned {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 8;
}

impl Owned for Learned {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 | 10 => To::F32s(&mut self.map),
            16 => To::U32(&mut self.width),
            24 => To::U32(&mut self.height),
            37 | 34 => To::F32s(&mut self.at),
            45 | 42 => To::F32s(&mut self.dot),
            53 => To::F32(&mut self.off),
            56 => To::Bool(&mut self.turns),
            64 => To::Bool(&mut self.rough),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        f32::put_all(out, 1, &self.map);
        some_u64(out, 2, u64::from(self.width));
        some_u64(out, 3, u64::from(self.height));
        f32::put_all(out, 4, &self.at);
        f32::put_all(out, 5, &self.dot);
        if self.off.to_bits() != 0 { put_fixed32(out, 6, self.off.to_bits()); }
        some_u64(out, 7, u64::from(self.turns));
        some_u64(out, 8, u64::from(self.rough));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptSpot {
    pub name: String,
    /// What the machine calls it.
    pub at: u32,
    pub alone: bool,
    pub loaded: Option<Material>,
    pub roll: String,
    /// What a printer that keeps its own firmware said last that was there. Without it, nothing.
    pub heard: Option<Material>,
}

impl KeptSpot {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 6;
}

impl Owned for KeptSpot {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Text(&mut self.name),
            16 => To::U32(&mut self.at),
            24 => To::Bool(&mut self.alone),
            34 => To::Message(self.loaded.get_or_insert_with(Default::default)),
            42 => To::Text(&mut self.roll),
            50 => To::Message(self.heard.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, self.name.as_bytes());
        some_u64(out, 2, u64::from(self.at));
        some_u64(out, 3, u64::from(self.alone));
        if let Some(v) = &self.loaded { put_message(out, 4, v); }
        some_bytes(out, 5, self.roll.as_bytes());
        if let Some(v) = &self.heard { put_message(out, 6, v); }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnBed {
    /// The device whose number the package has, or zeros.
    pub home: Vec<u8>,
    pub token: u32,
    pub package: u32,
    pub part: u32,
    pub file: u32,
    pub done: bool,
    pub package_name: String,
    pub part_name: String,
    pub seconds: u32,
    /// Which one of the package it is for, and of how many.
    pub set: u32,
    pub sets: u32,
}

impl OnBed {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 11;
}

impl Owned for OnBed {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            10 => To::Bytes(&mut self.home),
            21 => To::U32(&mut self.token),
            24 => To::U32(&mut self.package),
            32 => To::U32(&mut self.part),
            40 => To::U32(&mut self.file),
            48 => To::Bool(&mut self.done),
            58 => To::Text(&mut self.package_name),
            66 => To::Text(&mut self.part_name),
            72 => To::U32(&mut self.seconds),
            80 => To::U32(&mut self.set),
            88 => To::U32(&mut self.sets),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_bytes(out, 1, &self.home);
        if self.token != 0 { put_fixed32(out, 2, self.token); }
        some_u64(out, 3, u64::from(self.package));
        some_u64(out, 4, u64::from(self.part));
        some_u64(out, 5, u64::from(self.file));
        some_u64(out, 6, u64::from(self.done));
        some_bytes(out, 7, self.package_name.as_bytes());
        some_bytes(out, 8, self.part_name.as_bytes());
        some_u64(out, 9, u64::from(self.seconds));
        some_u64(out, 10, u64::from(self.set));
        some_u64(out, 11, u64::from(self.sets));
    }
}

/// Where a print is: one of these about every second in a file of its own, for it to go on
/// after the power has gone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trail {
    /// Goes up by one with each.
    pub count: u32,
    /// As in `OnBed`, to tell it from another.
    pub file: u32,
    pub token: u32,
    /// Bytes of the file that are done, and its length.
    pub at: u32,
    pub len: u32,
    /// Of the nozzle and the bed, °C.
    pub heat: Vec<f32>,
    /// Both 1 for all of it.
    pub fan: f32,
    pub speed: f32,
    /// Where the file's zero was when it began: X, Y and Z.
    pub zero: Vec<f32>,
    /// If it was measured.
    pub bed: Option<BedShape>,
    /// Somebody pressed Stop, or something was wrong: the bed is not to be kept warm.
    pub off: bool,
    /// The corners between which there is something on the bed: X, Y and Z of both.
    pub made: Vec<f32>,
    /// How low the head is, and how much higher it is held next to the print.
    pub z: f32,
    pub raised: f32,
    /// The objects that somebody has left out: which, and from what byte on, one after the
    /// other.
    pub left_out: Vec<u32>,
    /// Which print head was in use, and how hot each of them was meant to be, °C. None: there was
    /// one.
    pub head: u32,
    pub heads: Vec<f32>,
    /// Where the file's filaments came from, if somebody had said so.
    pub feeds: Option<Feeds>,
    /// How high the head itself is, and will be when its motors are switched on again, if that was
    /// found out while the power went.
    pub stands: Option<f32>,
}

impl Trail {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 19;
}

impl Owned for Trail {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 => To::U32(&mut self.count),
            16 => To::U32(&mut self.file),
            29 => To::U32(&mut self.token),
            32 => To::U32(&mut self.at),
            40 => To::U32(&mut self.len),
            53 | 50 => To::F32s(&mut self.heat),
            61 => To::F32(&mut self.fan),
            69 => To::F32(&mut self.speed),
            77 | 74 => To::F32s(&mut self.zero),
            82 => To::Message(self.bed.get_or_insert_with(Default::default)),
            88 => To::Bool(&mut self.off),
            101 | 98 => To::F32s(&mut self.made),
            109 => To::F32(&mut self.z),
            117 => To::F32(&mut self.raised),
            120 | 122 => To::U32s(&mut self.left_out),
            128 => To::U32(&mut self.head),
            141 | 138 => To::F32s(&mut self.heads),
            146 => To::Message(self.feeds.get_or_insert_with(Default::default)),
            157 => To::F32(self.stands.get_or_insert_with(Default::default)),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        some_u64(out, 1, u64::from(self.count));
        some_u64(out, 2, u64::from(self.file));
        if self.token != 0 { put_fixed32(out, 3, self.token); }
        some_u64(out, 4, u64::from(self.at));
        some_u64(out, 5, u64::from(self.len));
        f32::put_all(out, 6, &self.heat);
        if self.fan.to_bits() != 0 { put_fixed32(out, 7, self.fan.to_bits()); }
        if self.speed.to_bits() != 0 { put_fixed32(out, 8, self.speed.to_bits()); }
        f32::put_all(out, 9, &self.zero);
        if let Some(v) = &self.bed { put_message(out, 10, v); }
        some_u64(out, 11, u64::from(self.off));
        f32::put_all(out, 12, &self.made);
        if self.z.to_bits() != 0 { put_fixed32(out, 13, self.z.to_bits()); }
        if self.raised.to_bits() != 0 { put_fixed32(out, 14, self.raised.to_bits()); }
        u32::put_all(out, 15, &self.left_out);
        some_u64(out, 16, u64::from(self.head));
        f32::put_all(out, 17, &self.heads);
        if let Some(v) = &self.feeds { put_message(out, 18, v); }
        if let Some(v) = &self.stands { put_fixed32(out, 19, v.to_bits()); }
    }
}

/// Where the filaments of a file come from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feeds {
    /// For each number that the file may have for one, the print head or the place in a changer.
    pub from: Vec<u32>,
    /// The one that it begins with, by the file's number.
    pub first: u32,
    /// The file never says so.
    pub opens: bool,
    /// A person changes them, all in one place.
    pub by_hand: bool,
}

impl Feeds {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 4;
}

impl Owned for Feeds {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            8 | 10 => To::U32s(&mut self.from),
            16 => To::U32(&mut self.first),
            24 => To::Bool(&mut self.opens),
            32 => To::Bool(&mut self.by_hand),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        u32::put_all(out, 1, &self.from);
        some_u64(out, 2, u64::from(self.first));
        some_u64(out, 3, u64::from(self.opens));
        some_u64(out, 4, u64::from(self.by_hand));
    }
}

/// How uneven a bed is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BedShape {
    /// The first and the last place, X and Y.
    pub min: Vec<f32>,
    pub max: Vec<f32>,
    /// Places along X.
    pub across: u32,
    /// By Y, then X. Those of before 2027; now it is `fine`.
    pub height: Vec<f32>,
    /// Up to where it is followed whole, and from where on not at all.
    pub fade: Vec<f32>,
    /// By Y, then X, with two bytes for each, the lower one first: so many times 0.4 µm, above or below zero.
    pub fine: Vec<u8>,
    /// How many places there are between two along X, and along Y, and how much the curves through them bend, if they do
    /// not go through all of a row.
    pub between: Vec<u32>,
    pub tension: Option<f32>,
    /// What it is followed to further up, if somebody has said so.
    pub target: Option<f32>,
    /// How much further along X and Y, and higher, it is looked up than the nozzle is.
    pub shift: Vec<f32>,
}

impl BedShape {
    /// The highest number of a field, for `hs_proto::unknown`.
    pub const LAST: u32 = 10;
}

impl Owned for BedShape {
    fn field(&mut self, tag: u32) -> Option<To<'_>> {
        Some(match tag {
            13 | 10 => To::F32s(&mut self.min),
            21 | 18 => To::F32s(&mut self.max),
            24 => To::U32(&mut self.across),
            37 | 34 => To::F32s(&mut self.height),
            45 | 42 => To::F32s(&mut self.fade),
            50 => To::Bytes(&mut self.fine),
            56 | 58 => To::U32s(&mut self.between),
            69 => To::F32(self.tension.get_or_insert_with(Default::default)),
            77 => To::F32(self.target.get_or_insert_with(Default::default)),
            85 | 82 => To::F32s(&mut self.shift),
            _ => return None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        f32::put_all(out, 1, &self.min);
        f32::put_all(out, 2, &self.max);
        some_u64(out, 3, u64::from(self.across));
        f32::put_all(out, 4, &self.height);
        f32::put_all(out, 5, &self.fade);
        some_bytes(out, 6, &self.fine);
        u32::put_all(out, 7, &self.between);
        if let Some(v) = &self.tension { put_fixed32(out, 8, v.to_bits()); }
        if let Some(v) = &self.target { put_fixed32(out, 9, v.to_bits()); }
        f32::put_all(out, 10, &self.shift);
    }
}
