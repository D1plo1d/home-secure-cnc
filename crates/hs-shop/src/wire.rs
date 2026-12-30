// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shop's things as they are said and kept: `proto/shop.proto`.
//!
//! What comes in may be from a newer device, or make no sense. What is needed to go on is
//! checked here; the rest stands for nothing if it is not there.

use crate::{
    Can, HERE, Key, Material, Member, Needs, Piece, Roll, RollId, Shape, Shared, Size, Strand,
    Which,
};
use crate::{Wish, group::VERSION, roll_id, roll_name};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Kind, Tools};
use hs_wire as w;

/// The longest name or word.
const SHORT: usize = 255;

/// A name, unless it is too long to be one.
pub(crate) fn short(text: String) -> Option<String> {
    (text.len() <= SHORT).then_some(text)
}

/// As much of a name as there may be of it.
pub(crate) fn cut(text: &str) -> String {
    text[..text.floor_char_boundary(SHORT)].into()
}

pub(crate) fn u16_of(number: u32) -> u16 {
    number.try_into().unwrap_or(u16::MAX)
}

pub(crate) fn u8_of(number: u32) -> u8 {
    number.try_into().unwrap_or(u8::MAX)
}

/// So many numbers: zeros for those that are not there.
pub(crate) fn numbers<const N: usize>(from: &[f32]) -> [f32; N] {
    core::array::from_fn(|i| from.get(i).copied().unwrap_or(0.0))
}

pub(crate) fn member(bytes: &[u8]) -> Option<Member> {
    bytes.try_into().ok()
}

/// The camera that is meant, and what it is called.
pub(crate) fn through(from: w::Through) -> Option<(Member, String)> {
    Some((member(&from.camera)?, cut(&from.name)))
}

pub(crate) fn shared(bytes: &[u8]) -> Option<Shared> {
    bytes.try_into().ok()
}

pub(crate) fn from_kind(kind: Kind) -> w::Kind {
    match kind {
        Kind::Printer => w::Kind::PRINTER,
        Kind::Mill => w::Kind::MILL,
        Kind::Laser => w::Kind::LASER,
        Kind::Needle => w::Kind::NEEDLE,
    }
}

/// `None`: something that nobody had thought of yet.
pub(crate) fn kind(kind: w::Kind) -> Option<Kind> {
    Some(match kind {
        w::Kind::PRINTER => Kind::Printer,
        w::Kind::MILL => Kind::Mill,
        w::Kind::LASER => Kind::Laser,
        w::Kind::NEEDLE => Kind::Needle,
        _ => return None,
    })
}

pub(crate) fn from_material(material: &Material) -> w::Material {
    w::Material {
        kind: cut(&material.kind),
        colour: cut(&material.colour),
        finish: cut(&material.finish),
    }
}

pub(crate) fn material(material: w::Material) -> Option<Material> {
    Some(Material {
        kind: short(material.kind)?.to_ascii_uppercase(),
        colour: short(material.colour)?.to_ascii_lowercase(),
        finish: short(material.finish)?.to_ascii_lowercase(),
    })
}

pub(crate) fn from_which(which: Which) -> w::Machine {
    w::Machine {
        device: which.device.into(),
        number: which.i.into(),
    }
}

pub(crate) fn which(which: &w::Machine) -> Option<Which> {
    Some(Which {
        device: member(&which.device)?,
        i: which.number.try_into().ok()?,
    })
}

pub(crate) fn from_only(only: Option<&Vec<Which>>) -> Option<w::Machines> {
    only.map(|only| w::Machines {
        machines: only.iter().map(|which| from_which(*which)).collect(),
    })
}

/// The machines that a file was sliced for, if it was. `None` if that makes no sense.
pub(crate) fn only(only: Option<&w::Machines>) -> Option<Option<Vec<Which>>> {
    only.map(|only| only.machines.iter().map(which).collect())
        .map_or(Some(None), |only: Option<Vec<Which>>| only.map(Some))
}

pub(crate) fn from_key(key: Key) -> w::Key {
    w::Key {
        home: key.home.into(),
        number: key.no,
    }
}

pub(crate) fn key(key: &w::Key) -> Option<Key> {
    Some(Key {
        home: member(&key.home)?,
        no: key.number,
    })
}

pub(crate) fn from_part((package, part): (Key, u32)) -> w::OfPart {
    w::OfPart {
        package: Some(from_key(package)),
        part,
    }
}

pub(crate) fn part(from: &w::OfPart) -> Option<(Key, u32)> {
    Some((key(from.package.as_ref()?)?, from.part))
}

/// Which is the first, counted from 0; as a number, from 1, or 0 if it does not matter.
pub(crate) fn from_first(first: Option<u16>) -> u32 {
    first.map_or(0, |first| u32::from(first) + 1)
}

pub(crate) fn first(from: u32) -> Option<u16> {
    from.checked_sub(1)?.try_into().ok()
}

/// What a machine can do, and nothing else of it.
pub(crate) fn from_can(can: &Can) -> w::Station {
    w::Station {
        kind: from_kind(can.tools.first()),
        tools: can.tools.iter().map(|tool| from_kind(tool).0).collect(),
        model: cut(&can.model),
        min: can.min.into(),
        max: can.max.into(),
        heat: can.heat.into(),
        shape: match can.shape {
            Shape::Square => None,
            Shape::Round(reach) => Some(w::StationShape::Round(reach)),
            Shape::Belt(clear) => Some(w::StationShape::Belt(clear)),
        },
        finest: can.finest.into(),
        nozzle: can.nozzle.into(),
        // Devices of before December 2026 have the number of a laser's full power here.
        spindle: match can.tools == Tools::only(Kind::Laser) {
            true => can.scale,
            false => can.spindle,
        },
        scale: can.scale,
        eyes: can.eyes.into(),
        ..w::Station::default()
    }
}

pub(crate) fn can(from: &w::Station) -> Option<Can> {
    let first = kind(from.kind)?;
    // One of them that this device does not know is one that it need not know of.
    let known = from.tools.iter().filter_map(|tool| kind(w::Kind(*tool)));
    let is_old = from.tools.is_empty() && first == Kind::Laser;
    Some(Can {
        tools: known.fold(Tools::only(first), Tools::with),
        model: short(from.model.clone())?,
        min: numbers(&from.min),
        max: numbers(&from.max),
        heat: numbers(&from.heat),
        shape: match from.shape {
            None => Shape::Square,
            Some(w::StationShape::Round(reach)) => Shape::Round(reach),
            Some(w::StationShape::Belt(clear)) => Shape::Belt(clear),
        },
        finest: u16_of(from.finest),
        nozzle: u16_of(from.nozzle),
        spindle: from.spindle,
        scale: if is_old { from.spindle } else { from.scale },
        eyes: u8_of(from.eyes),
    })
}

pub(crate) fn from_wish(wish: &Wish) -> w::Wish {
    w::Wish {
        kind: cut(&wish.kind),
        colour: cut(&wish.colour),
        machine: wish.station.map(from_which),
        any: wish.any.iter().map(from_material).collect(),
        near: wish.near.into(),
        as_loaded: wish.as_loaded,
        each: wish.each.iter().map(from_material).collect(),
        by_hand: wish.by_hand,
    }
}

pub(crate) fn wish(from: w::Wish) -> Option<Wish> {
    Some(Wish {
        kind: short(from.kind)?,
        colour: short(from.colour)?,
        station: match from.machine {
            None => None,
            Some(machine) => Some(which(&machine)?),
        },
        any: all(from.any, material)?,
        near: u16_of(from.near),
        as_loaded: from.as_loaded,
        each: all(from.each, material)?,
        by_hand: from.by_hand,
    })
}

fn from_strand(strand: &Strand) -> w::Strand {
    w::Strand {
        number: strand.no.into(),
        material: Some(from_material(&strand.material)),
        length: strand.length,
    }
}

fn strand(from: w::Strand) -> Option<Strand> {
    Some(Strand {
        no: u8::try_from(from.number).ok()?,
        material: material(from.material.unwrap_or_default())?,
        length: from.length,
    })
}

pub(crate) fn from_needs(needs: &Needs) -> w::Needs {
    w::Needs {
        version: needs.version,
        kind: from_kind(needs.kind),
        model: cut(&needs.model),
        min: needs.min.into(),
        max: needs.max.into(),
        reach: needs.reach,
        layer: needs.layer.into(),
        nozzle: needs.nozzle.into(),
        material: Some(from_material(&needs.material)),
        heat: needs.heat.into(),
        filament: needs.filament,
        seconds: needs.seconds,
        spindle: needs.spindle,
        tools: needs.tools.into(),
        lit: needs
            .lit
            .map_or(Vec::new(), |[low, high]| [low, high].concat()),
        sheet: cut(&needs.sheet),
        bits: cut(&needs.bits),
        filaments: needs.filaments.iter().map(from_strand).collect(),
        changes: needs.changes,
        tied: needs.tied,
        eyes: needs.eyes.into(),
    }
}

pub(crate) fn needs(from: w::Needs) -> Option<Needs> {
    let known = kind(from.kind);
    Some(Needs {
        // For a kind of machine that this one has not heard of it needs a newer one.
        version: match known {
            Some(_) => from.version,
            None => from.version.max(VERSION + 1),
        },
        kind: known.unwrap_or(Kind::Printer),
        model: short(from.model)?,
        min: numbers(&from.min),
        max: numbers(&from.max),
        reach: from.reach,
        layer: u16_of(from.layer),
        nozzle: u16_of(from.nozzle),
        material: material(from.material.unwrap_or_default())?,
        heat: numbers(&from.heat),
        filament: from.filament,
        seconds: from.seconds,
        spindle: from.spindle,
        tools: u8_of(from.tools),
        lit: match from.lit[..] {
            [left, front, right, back] => Some([[left, front], [right, back]]),
            _ => None,
        },
        sheet: short(from.sheet)?,
        bits: short(from.bits)?,
        filaments: all(from.filaments, strand)?,
        changes: from.changes,
        tied: from.tied,
        eyes: u8_of(from.eyes),
    })
}

pub(crate) fn from_pieces(pieces: &[Piece]) -> Vec<w::OfAssembly> {
    let pieces = pieces.iter().map(|piece| w::OfAssembly {
        part: cut(&piece.part),
        count: piece.count.into(),
    });
    pieces.collect()
}

pub(crate) fn pieces(from: Vec<w::OfAssembly>) -> Option<Vec<Piece>> {
    all(from, |piece| {
        Some(Piece {
            part: short(piece.part)?,
            count: u16_of(piece.count),
        })
    })
}

/// Counts, one for each of a package.
pub(crate) fn from_counts(counts: &[u16]) -> Vec<u32> {
    counts.iter().map(|count| (*count).into()).collect()
}

pub(crate) fn counts(from: &[u32]) -> Vec<u16> {
    from.iter().map(|count| u16_of(*count)).collect()
}

pub(crate) fn from_size(size: Size) -> w::Size {
    w::Size {
        full: size.full,
        weight: size.weight,
    }
}

pub(crate) fn size(size: Option<w::Size>) -> Size {
    size.map_or_else(Size::default, |size| Size {
        full: size.full,
        weight: size.weight,
    })
}

pub(crate) fn from_roll_id(id: Option<RollId>) -> String {
    id.map(|id| roll_name(&id).into()).unwrap_or_default()
}

/// The number of the tag on a roll.
pub(crate) fn tag(bytes: &[u8]) -> Option<[u8; 8]> {
    bytes.try_into().ok()
}

/// How hot for a roll, or nothing if that cannot be.
pub(crate) fn hot(hot: f32) -> f32 {
    if (150.0..=450.0).contains(&hot) {
        hot
    } else {
        0.0
    }
}

pub(crate) fn from_roll(roll: &Roll) -> w::Roll {
    w::Roll {
        id: from_roll_id(Some(roll.id)),
        material: Some(from_material(&roll.material)),
        name: cut(&roll.name),
        size: Some(from_size(roll.size)),
        left: roll.left,
        told: roll.told,
        tag: roll.tag.map(|tag| tag.to_vec()).unwrap_or_default(),
        hot: roll.hot,
    }
}

pub(crate) fn roll(roll: w::Roll) -> Option<Roll> {
    Some(Roll {
        id: roll_id(&roll.id)?,
        material: material(roll.material?)?,
        name: short(roll.name)?,
        size: size(roll.size),
        left: roll.left,
        told: roll.told,
        tag: tag(&roll.tag),
        hot: hot(roll.hot),
    })
}

/// All of them, or nothing if one makes no sense.
pub(crate) fn all<T, U>(from: Vec<T>, of: impl Fn(T) -> Option<U>) -> Option<Vec<U>> {
    from.into_iter().map(of).collect()
}

/// A device in a message of this one's own memory, where most are this one.
pub(crate) fn from_home(home: Member) -> Vec<u8> {
    match home {
        HERE => Vec::new(),
        home => home.into(),
    }
}

pub(crate) fn home(bytes: &[u8]) -> Option<Member> {
    match bytes {
        [] => Some(HERE),
        bytes => member(bytes),
    }
}
