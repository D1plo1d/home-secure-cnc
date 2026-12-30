// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rolls of filament: how much is on each, and the short names by which people know them
//! again. `docs/shop.md`, "Rolls of filament".

use crate::Material;
use crate::shop::{Files, Shop};
use alloc::string::String;

/// The short name of a roll, to be written on it: four letters and digits.
pub type RollId = [u8; 4];

/// What names are made of: nothing that looks like another, and no vowels, so that they
/// are no words.
const LETTERS: &[u8; 18] = b"CDFHJKMNPRTWXY3479";
/// Rolls remembered.
pub(crate) const MOST: usize = 40;
/// The end of a roll that is not counted on, in millimetres: 9 g of PLA. No roll has
/// exactly what its label says, and the end is often fixed to it.
pub const END: f32 = 3000.0;
/// How much is used up before it is worth writing down, in millimetres.
pub(crate) const WRITE_AFTER: f32 = 5000.0;

/// How much filament is on a roll. Zero where nobody has said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// How much a full one has, in millimetres.
    pub full: f32,
    /// What a metre of it weighs, in grams.
    pub weight: f32,
}

/// A roll of filament.
#[derive(Clone, Debug, PartialEq)]
pub struct Roll {
    /// What a person writes on it.
    pub id: RollId,
    /// What is on it.
    pub material: Material,
    /// Who made it and what they call it, if that is known.
    pub name: String,
    /// How much is on a full one.
    pub size: Size,
    /// How much is left, in millimetres, if that is known.
    pub left: Option<f32>,
    /// Whether a person has been told its name.
    pub told: bool,
    /// The number of the tag on it, if it has one.
    pub tag: Option<[u8; 8]>,
    /// How hot the nozzle is to be for it, °C, if its tag says so, or 0.
    pub hot: f32,
}

/// A roll that a person says something about for the first time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewRoll {
    /// See [`Roll::name`].
    pub name: String,
    /// See [`Roll::size`].
    pub size: Size,
    /// See [`Roll::left`].
    pub left: Option<f32>,
    /// Its name, if another device gave it one.
    pub id: Option<RollId>,
    /// See [`Roll::tag`].
    pub tag: Option<[u8; 8]>,
    /// See [`Roll::hot`].
    pub hot: f32,
}

impl Size {
    pub(crate) fn is_sound(&self) -> bool {
        (0.0..=1e8).contains(&self.full) && (0.0..=1000.0).contains(&self.weight)
    }
}

/// A name for a roll as a person types it.
pub fn roll_id(text: &str) -> Option<RollId> {
    let id: RollId = text.trim().as_bytes().try_into().ok()?;
    let id = id.map(|letter| letter.to_ascii_uppercase());
    id.iter().all(u8::is_ascii_alphanumeric).then_some(id)
}

/// The name, to be shown.
pub fn roll_name(id: &RollId) -> &str {
    core::str::from_utf8(id).unwrap_or("")
}

/// How much a tag says is left, in millimetres.
pub(crate) fn left(tag: &hs_boards::Tag) -> Option<f32> {
    (tag.full > 0.0 && tag.length > 0.0)
        .then(|| tag.length * (1.0 - tag.used / tag.full).clamp(0.0, 1.0))
}

impl<F: Files> Shop<F> {
    /// The rolls it knows: those not used for longest come first.
    pub fn rolls(&self) -> &[Roll] {
        &self.rolls
    }

    /// The roll with this name.
    pub fn roll(&self, id: RollId) -> Option<&Roll> {
        self.rolls.iter().find(|roll| roll.id == id)
    }

    pub(crate) fn roll_mut(&mut self, id: RollId) -> Option<&mut Roll> {
        self.rolls.iter_mut().find(|roll| roll.id == id)
    }

    /// Whether a roll is on a machine, or about to be.
    pub(crate) fn is_on(&self, id: RollId) -> bool {
        self.stations.iter().any(|station| {
            let guide = station.guide.as_ref();
            let on = station.spots.iter().any(|spot| spot.roll == Some(id));
            on || guide.is_some_and(|guide| guide.roll == Some(id))
        })
    }

    /// Takes in a roll that is new here. Another that has not been used for long is
    /// forgotten if there are too many.
    pub fn add_roll(&mut self, material: Material, new: NewRoll) -> RollId {
        while self.rolls.len() >= MOST || !self.has_room(96 + new.name.len()) {
            let idle = self.rolls.iter().position(|roll| !self.is_on(roll.id));
            let Some(idle) = idle else { break };
            self.rolls.remove(idle);
        }
        let id = new.id.filter(|id| self.roll(*id).is_none());
        let id = id.unwrap_or_else(|| self.new_roll_id());
        let end = new.name.floor_char_boundary(48);
        self.rolls.push(Roll {
            id,
            material,
            name: new.name[..end].into(),
            size: Some(new.size).filter(Size::is_sound).unwrap_or_default(),
            left: new.left.filter(|left| (0.0..=1e8).contains(left)),
            told: new.id == Some(id),
            tag: new.tag,
            hot: new.hot,
        });
        self.changed();
        id
    }

    fn new_roll_id(&mut self) -> RollId {
        let mut bytes = [0; 4];
        loop {
            match self.naming {
                Some((_, random)) => random(&mut bytes),
                // Not where devices share anything.
                None => bytes = self.queue.new_id().to_le_bytes(),
            }
            let count = LETTERS.len() as u32;
            let mut number = u32::from_le_bytes(bytes);
            let id = [0; 4].map(|_: u8| {
                let letter = LETTERS[(number % count) as usize];
                number /= count;
                letter
            });
            if self.roll(id).is_none() {
                return id;
            }
        }
    }

    /// Forgets a roll, unless it is on a machine.
    pub fn forget_roll(&mut self, id: RollId) -> bool {
        let there = self.roll(id).is_some() && !self.is_on(id);
        if there {
            self.rolls.retain(|roll| roll.id != id);
            self.changed();
        }
        there
    }

    /// Corrects how much is left on a roll, in millimetres; `None` for no idea.
    pub fn set_left(&mut self, id: RollId, left: Option<f32>) -> bool {
        let left = left.filter(|left| (0.0..=1e8).contains(left));
        let Some(roll) = self.roll_mut(id) else {
            return false;
        };
        roll.left = left;
        self.changed();
        true
    }

    /// Goes by what a tag says of how much is left on its roll: it may have been on another printer meanwhile.
    pub(crate) fn heed_tag(&mut self, i: usize, id: Option<RollId>) {
        let tag = self.stations.get(i).and_then(|station| station.tag.clone());
        let roll = id.and_then(|id| self.roll_mut(id));
        if let (Some(tag), Some(roll)) = (tag, roll)
            && roll.tag == Some(tag.uid)
            && let Some(left) = left(&tag)
        {
            (roll.size.full, roll.left) = (tag.length, Some(left));
        }
    }

    /// Sees to the tag of the roll that is in front of a machine's reader: how much of it is gone is written on it.
    pub(crate) fn see_to_tag(&mut self, i: usize, drive: &mut dyn crate::shop::Drive) {
        let station = &mut self.stations[i];
        let was = station.tag.as_ref().map(|tag| tag.uid);
        drive.tag(&mut station.tag);
        let Some(tag) = &station.tag else {
            station.tag_told = None;
            return;
        };
        if was != Some(tag.uid) {
            station.tag_told = None;
        }
        // Only of one that is on it: a hand's breadth away there may be another.
        let on = station.spots.iter().filter_map(|spot| spot.roll);
        let mut on = on.filter_map(|id| self.rolls.iter().find(|roll| roll.id == id));
        let Some(roll) = on.find(|roll| roll.tag == Some(tag.uid)) else {
            return;
        };
        let (Some(left), true) = (roll.left, tag.full > 0.0 && tag.length > 0.0) else {
            return;
        };
        let gone = (tag.full * (1.0 - left / tag.length)).max(0.0);
        let told = station.tag_told.unwrap_or(tag.used);
        // While it prints not every gram: a tag can only be written on so many times.
        let least = match drive.status().state {
            hs_cnc::State::Idle | hs_cnc::State::Waiting(_) => 0.5,
            _ => 10.0,
        };
        if (gone - told).abs() >= least {
            station.tag_told = Some(gone);
            drive.tag_used(tag.uid, gone);
        }
    }

    /// Takes what the motor has pushed since the last look off the roll it came from. `at`: which
    /// place the machine says that filament is from now.
    pub(crate) fn count(&mut self, i: usize, fed: f32, moving: bool, at: u8) {
        let station = &mut self.stations[i];
        let used = station.fed.map_or(0.0, |before| fed - before);
        if at == hs_cnc::Status::NOBODY_KNOWS {
            // Off which roll that came nobody can say.
            station.fed = None;
            return;
        }
        let now = station.spot_at(at);
        // Not in crumbs, which would be rounded off, unless what comes next is from elsewhere.
        if used.abs() < 2.0 && moving && station.fed.is_some() && now == station.feeds {
            return;
        }
        let spot = core::mem::replace(&mut station.feeds, now);
        station.fed = Some(fed);
        if used == 0.0 {
            return;
        }
        let of_guide = station.guide.as_ref().filter(|guide| guide.is_new_in());
        let on = station.spots.get(spot).and_then(|spot| spot.roll);
        let from = of_guide.map_or(on, |guide| guide.roll);
        station.unwritten += used.abs();
        let write = station.unwritten > WRITE_AFTER;
        if write {
            station.unwritten = 0.0;
        }
        let Some(roll) = from.and_then(|id| self.roll_mut(id)) else {
            return;
        };
        let Some(left) = &mut roll.left else { return };
        *left = (*left - used).max(0.0);
        if write {
            self.changed();
        }
    }

    /// A roll comes off its machine. It is forgotten if there is nothing on it any more.
    pub(crate) fn take_off(&mut self, id: Option<RollId>, empty: bool) {
        let Some(place) = self.rolls.iter().position(|roll| Some(roll.id) == id) else {
            return;
        };
        let mut roll = self.rolls.remove(place);
        if !empty {
            // Used last of all.
            roll.told = true;
            self.rolls.push(roll);
        }
    }
}
