// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// What is said to the reader, and when, is as Prusa-Firmware-Buddy 9.2.0 has it (src/can/data_types/prusa3d/nfc,
// src/module/modbus/anfc, src/puppy/xbuddy_extension/cyphal_nfc_node.cpp and src/feature/openprinttag,
// https://github.com/prusa3d/Prusa-Firmware-Buddy), rewritten in Rust. What the fields are is from
// https://github.com/prusa3d/OpenPrintTag (MIT).

//! The reader for the tags of spools (OpenPrintTag) in a CORE One: `[stock_tag_reader]`. It hangs on the extension board,
//! which passes on what is said to it. It is asked for something, and says later what came of that; and it says by
//! itself that there is a tag, or none any more. Each of these it repeats until it hears that somebody knows.

use crate::behind::{Says, is_written, registers};
use alloc::string::String;
use alloc::vec::Vec;

/// Where it is on the wire, what it says, and what it is told.
const READER: u8 = 0xdd;
const EVENT: u16 = 0x8000;
const ACCEPT: u16 = 0x9000;
const REQUEST: u16 = 0x9100;
/// How long each of these is, in registers: how much is in it, and that.
const LONG: usize = 63;
/// The most that is in it.
const FILLS: usize = 2 * (LONG - 1);

/// What it can be asked for: their places among `prusa3d.nfc.request.RequestData`.
const READ: u8 = 0;
const WRITE: u8 = 1;
const RESET: u8 = 2;
const FORGET: u8 = 4;
const ENABLE: u8 = 10;

/// All in microseconds. How often it is looked whether it says something, while something is waited for and while not:
/// that takes the wire for seven milliseconds.
const LOOKS: [u64; 2] = [100_000, 500_000];
/// What was asked for so long ago is asked for again: `request_timeout_ms`.
const LOST: u64 = 5_000_000;
/// After nothing that makes sense.
const AGAIN: u64 = 1_000_000;
/// How long the extension board may take.
const PATIENT: u32 = 24_000;
/// How often something is tried that may only have been unlucky.
const TRIES: u8 = 4;

/// What went wrong: `prusa3d.nfc.util.ReaderError`. These are for good.
const NOT_THERE: u8 = 0;
const OTHER_KIND: u8 = 1;
const PROTECTED: u8 = 2;
const CORRUPT: u8 = 3;
const NO_SUCH_TAG: u8 = 4;
const TOO_BIG: u8 = 5;
const FINE: u8 = 255;

/// The kinds of values, as they are asked for.
const INT: u8 = 1;
const FLOAT: u8 = 3;
const TEXT: u8 = 5;
const BYTES: u8 = 6;
const LIST: u8 = 7;

/// What is read of a tag, in this order: which part of it (1 what its maker says, 2 what has become of it), which field,
/// and what kind of value that is.
const FIELDS: [(u8, u16, u8); 16] = [
    (1, 9, INT),
    (1, 52, TEXT),
    (1, 10, TEXT),
    (1, 11, TEXT),
    (1, 19, BYTES),
    (1, 28, LIST),
    (1, 16, FLOAT),
    (1, 17, FLOAT),
    (1, 53, FLOAT),
    (1, 54, FLOAT),
    (1, 29, FLOAT),
    (1, 30, FLOAT),
    (1, 34, INT),
    (1, 35, INT),
    USED,
    // Whether it is filament at all.
    (1, 8, INT),
];
const USED: (u8, u16, u8) = (2, 0, FLOAT);

/// What it is made of, by the numbers that tags have for it: `material_type_enum.yaml`.
const KINDS: [&str; 43] = [
    "PLA", "PETG", "TPU", "ABS", "ASA", "PC", "PCTG", "PP", "PA6", "PA11", "PA12", "PA66", "CPE",
    "TPE", "HIPS", "PHA", "PET", "PEI", "PBT", "PVB", "PVA", "PEKK", "PEEK", "BVOH", "TPC", "PPS",
    "PPSU", "PVC", "PEBA", "PVDF", "PPA", "PCL", "PES", "PMMA", "POM", "PPE", "PS", "PSU", "TPI",
    "SBS", "OBC", "EVA", "PA612",
];
/// How it looks, by the numbers of `tags_enum.yaml`, as the app calls that.
const LOOKS_LIKE: [(u16, &str); 9] = [
    (16, "matte"),
    (17, "silk"),
    (18, "clear"),
    (20, "clear"),
    (23, "sparkle"),
    (24, "glow"),
    (57, "marble"),
    (41, "wood"),
    (31, "carbon"),
];

/// What the tag of a spool says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tag {
    /// The number that its chip has from the factory.
    pub uid: [u8; 8],
    /// `PLA` and so on, or nothing if it says nothing that makes sense.
    pub kind: String,
    /// Who made it, and what they call it.
    pub brand: String,
    /// See [`Self::brand`].
    pub name: String,
    /// Red, green and blue.
    pub colour: Option<[u8; 3]>,
    /// `silk` and so on, or nothing.
    pub finish: &'static str,
    /// How much a full one has, in grams. Nothing if it does not say.
    pub full: f32,
    /// How much of that is gone.
    pub used: f32,
    /// How much a full one has, in millimetres.
    pub length: f32,
    /// °C of the nozzle, from and to.
    pub heat: Option<[f32; 2]>,
}

/// What it is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Wish {
    /// All that it knows is forgotten, so that it says again which tags are there.
    Reset,
    Enable,
    Forget(u8),
    Field(usize),
    /// How much is gone, in grams.
    Used(f32),
}

/// What is said on the wire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Talk {
    Wish(u16, Wish),
    Look,
    Accept(u16),
}

/// What it has said of a value.
#[derive(Debug, PartialEq)]
enum Value<'a> {
    Int(i32),
    Float(f32),
    Text(&'a str),
    Bytes(&'a [u8]),
    List(Vec<u16>),
    Wrong(u8),
}

/// Bytes from the front: those that are not there are zeros, as Cyphal has it.
struct Rest<'a>(&'a [u8]);

impl<'a> Rest<'a> {
    fn some<const N: usize>(&mut self) -> [u8; N] {
        let len = N.min(self.0.len());
        let (first, rest) = self.0.split_at(len);
        self.0 = rest;
        let mut out = [0; N];
        out[..len].copy_from_slice(first);
        out
    }

    fn one(&mut self) -> u8 {
        self.some::<1>()[0]
    }

    fn two(&mut self) -> u16 {
        u16::from_le_bytes(self.some())
    }

    fn all(&mut self, len: usize) -> Option<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(first)
    }

    /// `prusa3d.nfc.util.ValueOrError`.
    fn value(&mut self) -> Option<Value<'a>> {
        if self.one() != 0 {
            return Some(Value::Wrong(self.one()));
        }
        Some(match self.one() {
            1 => Value::Int(i32::from_le_bytes(self.some())),
            3 => Value::Float(f32::from_le_bytes(self.some())),
            4 => {
                let len = self.one().into();
                Value::Text(core::str::from_utf8(self.all(len)?).ok()?)
            }
            5 => {
                let len = self.one().into();
                Value::Bytes(self.all(len)?)
            }
            6 => {
                let len = 2 * usize::from(self.one());
                let all = self.all(len)?.as_chunks().0;
                Value::List(all.iter().map(|two| u16::from_le_bytes(*two)).collect())
            }
            _ => return None,
        })
    }
}

/// What is being read, and how often that has failed.
#[derive(Clone, Debug)]
struct Reads {
    tag: Tag,
    at: usize,
    tries: u8,
    /// By which numbers it says how much there is: density, and how thick it is.
    thick: [f32; 2],
}

/// All that is known of it.
pub(crate) struct Tags {
    from: u64,
    looked: u64,
    number: u16,
    /// What is waited for, and since when.
    asked: Option<(u16, Wish, u64)>,
    accept: Option<u16>,
    is_reset: bool,
    is_on: bool,
    /// Those that are there, and those to be forgotten.
    there: Vec<(u8, [u8; 8])>,
    lost: Vec<u8>,
    reads: Option<Reads>,
    /// The first of them, once all of it is known.
    pub is: Option<Tag>,
    /// How much of which is gone, to be written on it, and how often that has failed.
    writes: Option<([u8; 8], f32, u8)>,
}

/// A register file that has so much in it: `anfc::modbus::Request`.
fn fills(at: u16, long: usize, bytes: &[u8]) -> Says {
    let mut all = [0; LONG];
    all[0] = bytes.len() as u16;
    for (to, two) in all[1..].iter_mut().zip(bytes.chunks(2)) {
        *to = u16::from_le_bytes([two[0], two.get(1).copied().unwrap_or(0)]);
    }
    let mut says = Says::writes(READER, at, &all[..long]);
    says.is_long = long == LONG;
    says
}

impl Wish {
    /// `prusa3d.nfc.command.Request`.
    fn says(self, number: u16, tag: u8) -> Says {
        let mut out = Vec::from(number.to_le_bytes());
        let mut put = |bytes: &[u8]| out.extend(bytes);
        match self {
            Self::Reset => put(&[RESET]),
            Self::Enable => put(&[ENABLE]),
            Self::Forget(which) => put(&[FORGET, which]),
            Self::Field(which) => {
                let (part, field, kind) = FIELDS[which];
                let [low, high] = field.to_le_bytes();
                put(&[READ, tag, part, low, high, kind]);
            }
            Self::Used(grams) => {
                let (part, field, _) = USED;
                let [low, high] = field.to_le_bytes();
                put(&[WRITE, tag, part, low, high, 3]);
                put(&grams.to_le_bytes());
            }
        }
        fills(REQUEST, LONG, &out)
    }
}

impl Tags {
    pub fn new() -> Self {
        Self {
            from: 0,
            looked: 0,
            number: 0,
            asked: None,
            accept: None,
            is_reset: false,
            is_on: false,
            there: Vec::new(),
            lost: Vec::new(),
            reads: None,
            is: None,
            writes: None,
        }
    }

    /// So many grams of the one with that number are gone: that is to be written on it.
    pub fn is_used(&mut self, uid: [u8; 8], grams: f32) {
        if grams.is_finite() && self.is.as_ref().is_some_and(|tag| tag.uid == uid) {
            self.writes = Some((uid, grams.max(0.0), 0));
        }
    }

    /// What it is to be asked for next.
    fn wish(&self) -> Option<Wish> {
        Some(match () {
            () if !self.is_reset => Wish::Reset,
            () if !self.is_on => Wish::Enable,
            () if !self.lost.is_empty() => Wish::Forget(self.lost[0]),
            () if self.reads.is_some() => Wish::Field(self.reads.as_ref()?.at),
            () => Wish::Used(self.writes?.1),
        })
    }

    /// What there is to say, if it is time for that.
    pub fn next(&mut self, now: u64) -> Option<(Talk, Says)> {
        if now < self.from {
            return None;
        }
        if let Some(event) = self.accept {
            let mut says = fills(ACCEPT, 2, &event.to_le_bytes());
            says.waits[0] = PATIENT;
            return Some((Talk::Accept(event), says));
        }
        self.asked
            .take_if(|(_, _, since)| now.saturating_sub(*since) > LOST);
        let since = now.saturating_sub(self.looked);
        // Looked at first: it may say that there is another one.
        if since >= LOOKS[usize::from(self.asked.is_none())] || self.looked == 0 {
            let mut says = Says::reads(READER, EVENT, LONG);
            (says.waits[0], says.is_long) = (PATIENT, true);
            return Some((Talk::Look, says));
        }
        let wish = self.wish().filter(|_| self.asked.is_none())?;
        let number = self.number.wrapping_add(1);
        let tag = self.there.first().map_or(0, |(tag, _)| *tag);
        let mut says = wish.says(number, tag);
        says.waits[0] = PATIENT;
        Some((Talk::Wish(number, wish), says))
    }

    /// What has come back.
    pub fn takes(&mut self, now: u64, talk: Talk, bytes: &[u8]) -> Option<()> {
        match talk {
            Talk::Wish(number, wish) => {
                is_written(READER, REQUEST, LONG, bytes).then_some(())?;
                self.number = number;
                self.asked = Some((number, wish, now));
            }
            Talk::Accept(_) => {
                is_written(READER, ACCEPT, 2, bytes).then_some(())?;
                self.accept = None;
            }
            Talk::Look => {
                let all: [u16; LONG] = registers(READER, bytes)?;
                self.looked = now;
                let said: Vec<u8> = all[1..].iter().flat_map(|two| two.to_le_bytes()).collect();
                let len = usize::from(all[0]).min(FILLS);
                if len > 0 {
                    let mut rest = Rest(&said[..len]);
                    self.accept = Some(rest.two());
                    self.hears(rest);
                }
            }
        }
        Some(())
    }

    /// Nothing that makes sense has.
    pub fn fails(&mut self, now: u64) {
        self.from = now + AGAIN;
    }

    /// `prusa3d.nfc.event.EventData`.
    fn hears(&mut self, mut rest: Rest<'_>) {
        match rest.one() {
            0 => {
                let number = rest.two();
                // It repeats what it has said until it hears that somebody knows.
                if let Some((_, wish, _)) = self.asked.take_if(|(asked, _, _)| *asked == number) {
                    self.is_done(wish, rest);
                }
            }
            1 => {
                let (tag, _antenna) = (rest.one(), rest.one());
                let one = (tag, rest.some());
                if !self.there.contains(&one) {
                    self.there.push(one);
                    self.lost.retain(|lost| *lost != tag);
                    self.looks_at_first();
                }
            }
            2 => {
                let tag = rest.one();
                self.there.retain(|(there, _)| *there != tag);
                if !self.lost.contains(&tag) {
                    self.lost.push(tag);
                }
                self.looks_at_first();
            }
            _ => {}
        }
    }

    /// Reads the first that is there, if that is another than it was.
    fn looks_at_first(&mut self) {
        let uid = self.there.first().map(|(_, uid)| *uid);
        let known = (self.is.as_ref()).or(self.reads.as_ref().map(|reads| &reads.tag));
        if known.map(|tag| tag.uid) == uid {
            return;
        }
        (self.is, self.writes) = (None, None);
        self.reads = uid.map(|uid| Reads {
            tag: Tag {
                uid,
                ..Tag::default()
            },
            at: 0,
            tries: 0,
            thick: [1.24, 1.75],
        });
        if self
            .asked
            .is_some_and(|(_, wish, _)| matches!(wish, Wish::Field(_) | Wish::Used(_)))
        {
            // Whatever comes of that is of another one.
            self.asked = None;
        }
    }

    /// `prusa3d.nfc.request.RequestResult`, of what was asked for.
    fn is_done(&mut self, wish: Wish, mut rest: Rest<'_>) {
        let is = rest.one();
        match wish {
            Wish::Reset => self.is_reset = true,
            Wish::Enable => self.is_on = true,
            Wish::Forget(which) => self.lost.retain(|lost| *lost != which),
            Wish::Field(which) => {
                let value = if is == 1 { rest.value() } else { None };
                self.has_read(which, value);
            }
            Wish::Used(grams) => {
                let wrong = if is == 2 { rest.one() } else { FINE - 1 };
                let Some((_, wanted, tries)) = &mut self.writes else {
                    return;
                };
                match wrong {
                    FINE => {
                        if let Some(tag) = &mut self.is {
                            tag.used = grams;
                        }
                        if *wanted == grams {
                            self.writes = None;
                        }
                    }
                    NOT_THERE | OTHER_KIND | PROTECTED | CORRUPT | NO_SUCH_TAG | TOO_BIG => {
                        self.writes = None;
                    }
                    _ if *tries >= TRIES => self.writes = None,
                    _ => *tries += 1,
                }
            }
        }
    }

    fn has_read(&mut self, which: usize, value: Option<Value<'_>>) {
        let Some(reads) = self.reads.as_mut().filter(|reads| reads.at == which) else {
            return;
        };
        let tag = &mut reads.tag;
        let short = |text: &str| -> String {
            let end = text.floor_char_boundary(48);
            text[..end].chars().filter(|c| !c.is_control()).collect()
        };
        // Zero is as nothing, and so is what cannot be.
        let real = |value: f32| {
            if value > 0.0 && value < 1e8 {
                value
            } else {
                0.0
            }
        };
        match (FIELDS[which].1, value) {
            (_, Some(Value::Wrong(NOT_THERE | OTHER_KIND | TOO_BIG))) => {}
            (_, Some(Value::Wrong(CORRUPT | NO_SUCH_TAG))) => {
                // It is one of something else.
                let uid = tag.uid;
                self.is = Some(Tag {
                    uid,
                    ..Tag::default()
                });
                self.reads = None;
                return;
            }
            (_, None | Some(Value::Wrong(_))) if reads.tries < TRIES => {
                reads.tries += 1;
                return;
            }
            (9, Some(Value::Int(kind))) => {
                let known = usize::try_from(kind).ok().and_then(|at| match at {
                    // That one came later.
                    42 => Some(&KINDS[42]),
                    at => KINDS[..42].get(at),
                });
                tag.kind = known.map_or(String::new(), |kind| (*kind).into());
            }
            (52, Some(Value::Text(kind))) if !kind.trim().is_empty() => {
                tag.kind = short(kind.trim()).to_uppercase();
            }
            (10, Some(Value::Text(name))) => tag.name = short(name.trim()),
            (11, Some(Value::Text(brand))) => tag.brand = short(brand.trim()),
            (19, Some(Value::Bytes([red, green, blue, ..]))) => {
                tag.colour = Some([*red, *green, *blue]);
            }
            (28, Some(Value::List(all))) => {
                let first = LOOKS_LIKE.iter().find(|(like, _)| all.contains(like));
                tag.finish = first.map_or("", |(_, name)| name);
            }
            // What was measured counts for more than what is said on the label.
            (16 | 17, Some(Value::Float(grams))) if real(grams) > 0.0 => tag.full = grams,
            (53 | 54, Some(Value::Float(length))) if real(length) > 0.0 => tag.length = length,
            (29, Some(Value::Float(density))) if real(density) > 0.0 => reads.thick[0] = density,
            (30, Some(Value::Float(across))) if real(across) > 0.0 => reads.thick[1] = across,
            (at @ (34 | 35), Some(Value::Int(heat))) if (100..=500).contains(&heat) => {
                let heat = heat as f32;
                let both = tag.heat.get_or_insert([heat; 2]);
                both[usize::from(at == 35)] = heat;
            }
            (0, Some(Value::Float(grams))) => tag.used = real(grams),
            (8, Some(Value::Int(class))) if class != 0 => tag.kind.clear(),
            _ => {}
        }
        (reads.at, reads.tries) = (which + 1, 0);
        if reads.at == FIELDS.len() {
            let [density, across] = reads.thick;
            if tag.length == 0.0 && tag.full > 0.0 {
                let each = density * across * across * 2.5e-4 * core::f32::consts::PI;
                tag.length = real(tag.full / each);
            }
            self.is = self.reads.take().map(|reads| reads.tag);
        }
    }
}
