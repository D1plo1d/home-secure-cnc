// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several filaments: where a machine has them, and which of a file's comes from where.
//! `docs/shop.md`, "Several filaments".

use crate::shop::{Files, Shop, Station};
use crate::{Can, Fit, Job, Material, Needs, Never, RollId, Wish};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use hs_cnc::{FEEDS, Feeds, Kind, Reason, State, Status};

use crate::rolls::END;

/// How far a loaded colour may be from what the slicer drew a filament in, if nobody has said:
/// that takes one red for another, and not orange.
const NEAR: u16 = 100;

/// One of the filaments of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strand {
    /// Its number in the file: that behind a `T`.
    pub no: u8,
    /// What it is.
    pub material: Material,
    /// How much of it, in millimetres.
    pub length: f32,
}

/// A place in a machine that filament comes from: a print head, a place in a changer, or a
/// holder. Most have one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// What people call it. Nothing if there is no other.
    pub name: String,
    /// What the machine calls it.
    pub at: u8,
    /// A person has to put filament in and pull it out each time that a print changes to or from
    /// what is there, so it goes together with what is elsewhere only if somebody said so.
    pub alone: bool,
    /// What is loaded, if anything.
    pub loaded: Option<Material>,
    /// The roll that is of.
    pub roll: Option<RollId>,
    /// What a printer that keeps its own firmware said last that was there.
    pub(crate) heard: Holds,
}

/// What such a printer says of one of its places.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Holds {
    /// It does not say.
    #[default]
    Unsaid,
    /// There is nothing in it.
    Nothing,
    /// There is this, or if it has no kind something that the printer does not know.
    This(Material),
}

/// One of the places that such a printer says it has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// See [`Spot::name`].
    pub name: String,
    /// See [`Spot::at`].
    pub at: u8,
    /// See [`Spot::alone`].
    pub alone: bool,
    /// The printer itself sends what the file calls by one number to a place with another, also
    /// what a macro gets to hear.
    pub maps: bool,
    /// What is in it.
    pub holds: Holds,
}

impl Place {
    /// The only one of a machine.
    pub fn only() -> Vec<Self> {
        vec![Self::default()]
    }

    /// So many print heads or places in a changer.
    pub fn several(what: &str, count: u8) -> Vec<Self> {
        let place = |i| Self {
            name: format!("{what} {}", i + 1),
            at: i,
            ..Self::default()
        };
        match count {
            0 | 1 => Self::only(),
            count => (0..count).map(place).collect(),
        }
    }

    pub(crate) fn empty(&self) -> Spot {
        Spot {
            name: self.name.clone(),
            at: self.at,
            alone: self.alone,
            ..Spot::default()
        }
    }
}

/// What is in one of those places, as far as it matters for who makes what.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct On<'a> {
    /// What is loaded, if anything.
    pub loaded: Option<&'a Material>,
    /// How much of it there is, in millimetres, if that is known.
    pub left: Option<f32>,
    /// See [`Spot::alone`].
    pub alone: bool,
    /// What the machine calls it, if that matters: see [`Needs::tied`].
    pub at: Option<u8>,
}

/// What is in all of them. There is always a first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ons<'a> {
    /// In the first.
    pub first: On<'a>,
    /// In the others.
    pub more: Vec<On<'a>>,
}

impl<'a> Ons<'a> {
    /// One place, with that loaded, and nobody knows how much of it.
    pub fn one(loaded: Option<&'a Material>) -> Self {
        Self {
            first: On {
                loaded,
                ..On::default()
            },
            more: Vec::new(),
        }
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        1 + self.more.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &On<'a>> {
        core::iter::once(&self.first).chain(&self.more)
    }

    /// The same once this is loaded there.
    pub(crate) fn with(&self, i: usize, loaded: &'a Material) -> Self {
        let mut new = self.clone();
        let on = match i {
            0 => Some(&mut new.first),
            i => new.more.get_mut(i - 1),
        };
        if let Some(on) = on {
            (on.loaded, on.left) = (Some(loaded), None);
        }
        new
    }
}

/// What has to be loaded, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lack {
    /// Which place, counted from 0.
    pub spot: u8,
    /// What.
    pub material: Material,
}

/// What a machine would need loaded to go on with the queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    /// For this.
    pub job: Job,
    /// In which place, counted from 0.
    pub spot: u8,
    /// What.
    pub material: Material,
}

/// Which place each filament of a file comes from, in the order of [`Needs::strands`].
pub(crate) type Pairs = [u8; FEEDS];

/// Why there is no telling.
pub(crate) enum Unpaired {
    /// This has to be loaded first.
    Lacks(Lack),
    /// It cannot be.
    Never(Never),
}

impl Needs {
    /// The filaments that it prints with, in the order in which it does so first.
    pub(crate) fn strands(&self) -> impl ExactSizeIterator<Item = (u8, &Material, f32)> {
        let one = self.filaments.is_empty();
        let count = if one { 1 } else { self.filaments.len() };
        (0..count.min(FEEDS)).map(move |i| match self.filaments.get(i) {
            Some(strand) => (strand.no, &strand.material, strand.length),
            None => (0, &self.material, self.filament),
        })
    }

    /// Whether it prints with more than one.
    pub fn has_several(&self) -> bool {
        self.filaments.len() > 1
    }
}

/// What will do for each filament of a file, the best first, and how far off its colour may be.
fn wanted(needs: &Needs, wish: &Wish) -> (Vec<Vec<Material>>, u16) {
    if !needs.has_several() {
        let kind = needs.strands().next().map_or("", |(_, m, _)| &m.kind);
        return (vec![wish.options(kind)], wish.near);
    }
    let each = needs.strands().enumerate().map(|(i, (_, own, _))| {
        let other = wish.each.get(i).filter(|m| !m.kind.is_empty());
        let mut material = other.unwrap_or(own).clone();
        material.finish.clear();
        vec![material]
    });
    (each.collect(), wish.near.max(NEAR))
}

/// Finds a place for each filament of a file. `goes_on`: it does not matter whether there is
/// enough on a roll, as somebody puts another one on.
pub(crate) fn pair(
    needs: &Needs,
    wish: &Wish,
    can: &Can,
    on: &Ons<'_>,
    goes_on: bool,
) -> Result<Pairs, Unpaired> {
    let (wanted, near) = wanted(needs, wish);
    let count = wanted.len();
    // One after the other in the same place. How much there has to be of the others nobody asks:
    // they are not on yet.
    let by_hand = count > 1 && on.count() == 1 && wish.by_hand && !can.sees_to_itself();
    let count = if by_hand { 1 } else { count };
    // Without a person if that is possible.
    let itself = can.sees_to_itself() && on.count() > 1;
    let first = pair_with(needs, &wanted, near, count, on, goes_on, [itself, false]);
    let has_more = count > 1 && wish.by_hand && on.iter().any(|on| on.alone);
    if first.is_ok() || !has_more {
        return first;
    }
    match pair_with(needs, &wanted, near, count, on, goes_on, [itself, true]) {
        // Better to load something where nobody is needed later.
        Err(Unpaired::Lacks(_)) if matches!(first, Err(Unpaired::Lacks(_))) => first,
        other => other,
    }
}

/// The same for the first `count` of them. `all`: also from where a person has to see to it.
fn pair_with(
    needs: &Needs,
    wanted: &[Vec<Material>],
    near: u16,
    count: usize,
    on: &Ons<'_>,
    goes_on: bool,
    [sees_to_itself, all]: [bool; 2],
) -> Result<Pairs, Unpaired> {
    let mut lengths = [0.0; FEEDS];
    for (length, (.., needed)) in lengths.iter_mut().zip(needs.strands()) {
        *length = needed;
    }
    let may = |on: &On<'_>| count == 1 || all || !on.alone;
    let mut numbers = [0; FEEDS];
    for (number, (no, ..)) in numbers.iter_mut().zip(needs.strands()) {
        *number = no;
    }
    // Where each has to be, if that cannot be said to the machine. One that keeps its firmware
    // begins with its first, if the file does not say with which.
    let tied = needs.tied || needs.filaments.is_empty() && sees_to_itself;
    let is_right = |on: &On<'_>, i: usize| on.at.is_none_or(|at| at == numbers[i]);
    let can_be = |on: &On<'_>, i: usize| may(on) && (!tied || is_right(on, i));
    let enough = |on: &On<'_>, length: f32| {
        on.left
            .is_none_or(|left| left > 0.0 && (goes_on || left >= length + END))
    };
    // How well something serves, the lower the better.
    let serves = |on: &On<'_>, i: usize| {
        let loaded = on.loaded.filter(|_| can_be(on, i))?;
        let options = wanted[i].iter();
        let fits = options.filter(|m| loaded.serves(m, near));
        let apart = fits.map(|m| loaded.apart(m)).min()?;
        // Rather where the slicer had it.
        Some((apart, !is_right(on, i)))
    };
    if count == 1 {
        let places = on.iter().enumerate();
        let good = places.filter(|(_, on)| enough(on, lengths[0]));
        // If any colour will do, the one that is most like the slicer's.
        let own = needs.strands().next().map(|(_, own, _)| own);
        let like = |on: &On<'_>| on.loaded.zip(own).map_or(0, |(on, own)| on.apart(own));
        let best = good.filter_map(|(i, on)| {
            let (apart, is_wrong) = serves(on, 0)?;
            Some((apart, like(on), is_wrong, i))
        });
        if let Some((.., i)) = best.min() {
            return Ok([i as u8; FEEDS]);
        }
        let group = Group {
            i: 0,
            length: lengths[0],
        };
        return Err(lack(
            on,
            1,
            &[group],
            wanted,
            [&can_be, &is_right],
            &serves,
            &enough,
        ));
    }
    // A place for each, or else those that are the same may come from the same roll.
    let single = |i: usize| Group {
        i,
        length: lengths[i],
    };
    let singles: Vec<Group> = (0..count).map(single).collect();
    let mut merged: Vec<Group> = Vec::new();
    let mut of = [0; FEEDS];
    for one in &singles {
        let same = |known: &Group| !tied && is_same(&wanted[known.i], &wanted[one.i]);
        of[one.i] = match merged.iter().position(same) {
            Some(k) => {
                merged[k].length += one.length;
                k
            }
            None => {
                merged.push(*one);
                merged.len() - 1
            }
        };
    }
    if let Some(places) = match_up(on, &singles, &serves, &enough) {
        return Ok(places);
    }
    if merged.len() < count
        && let Some(places) = match_up(on, &merged, &serves, &enough)
    {
        return Ok(of.map(|k| places[k]));
    }
    let has_room = |group: &Group| on.iter().any(|on| can_be(on, group.i));
    if merged.len() > on.iter().filter(|on| may(on)).count() || !merged.iter().all(has_room) {
        return Err(Unpaired::Never(Never::Filaments));
    }
    Err(lack(
        on,
        count,
        &merged,
        wanted,
        [&can_be, &is_right],
        &serves,
        &enough,
    ))
}

/// Filaments that come from one place: one of them, and how much of all.
#[derive(Clone, Copy)]
struct Group {
    i: usize,
    length: f32,
}

fn is_same(a: &[Material], b: &[Material]) -> bool {
    let known = |of: &[Material]| {
        let mut all = of.iter();
        all.all(|m| !m.kind.is_empty() && !m.colour.is_empty())
    };
    known(a) && a == b
}

type Serves<'f> = &'f dyn Fn(&On<'_>, usize) -> Option<(u32, bool)>;
type Enough<'f> = &'f dyn Fn(&On<'_>, f32) -> bool;
type Is<'f> = &'f dyn Fn(&On<'_>, usize) -> bool;

/// A place of its own for each, if there is a way.
fn match_up(
    on: &Ons<'_>,
    groups: &[Group],
    serves: Serves<'_>,
    enough: Enough<'_>,
) -> Option<Pairs> {
    let mut places = [0; FEEDS];
    let mut found = 0;
    for (k, of) in partners(on, groups, serves, enough).iter().enumerate() {
        if let Some(of) = of {
            places[*of] = k as u8;
            found += 1;
        }
    }
    (found == groups.len()).then_some(places)
}

/// For each place which of them comes from there, for as many as can be: whoever comes later may
/// send an earlier one elsewhere.
fn partners(
    on: &Ons<'_>,
    groups: &[Group],
    serves: Serves<'_>,
    enough: Enough<'_>,
) -> Vec<Option<usize>> {
    fn find(i: usize, ways: &[Vec<u8>], of: &mut [Option<usize>], seen: &mut [bool]) -> bool {
        // One that is free, as good as it may be, rather than send another away.
        for free in [true, false] {
            for k in ways[i].iter().map(|k| usize::from(*k)) {
                if seen[k] || free != of[k].is_none() {
                    continue;
                }
                seen[k] = true;
                if of[k].is_none_or(|other| find(other, ways, of, seen)) {
                    of[k] = Some(i);
                    return true;
                }
            }
        }
        false
    }
    let ways_of = |group: &Group| {
        let places = on.iter().enumerate();
        let good = places.filter(|(_, on)| enough(on, group.length));
        let mut ways: Vec<((u32, bool), bool, u8)> = good
            .filter_map(|(k, on)| Some((serves(on, group.i)?, k != group.i, k as u8)))
            .collect();
        ways.sort_unstable();
        ways.into_iter().map(|(.., k)| k).collect()
    };
    let ways: Vec<Vec<u8>> = groups.iter().map(ways_of).collect();
    let mut of = vec![None; on.count()];
    for i in 0..groups.len() {
        find(i, &ways, &mut of, &mut vec![false; on.count()]);
    }
    of
}

/// What to load first, and where: not where something is that is needed as well.
fn lack(
    on: &Ons<'_>,
    count: usize,
    groups: &[Group],
    wanted: &[Vec<Material>],
    [can_be, is_right]: [Is<'_>; 2],
    serves: Serves<'_>,
    enough: Enough<'_>,
) -> Unpaired {
    let of = partners(on, groups, serves, enough);
    let missing = (0..groups.len()).find(|i| !of.contains(&Some(*i)));
    let Some(i) = missing.map(|i| groups[i].i) else {
        return Unpaired::Never(Never::Filaments);
    };
    let Some(mut material) = wanted[i].first().cloned() else {
        return Unpaired::Never(Never::Sliced);
    };
    if material.kind.is_empty() {
        material.kind = "PLA".into();
    }
    let places = on.iter().enumerate();
    let free = places.filter(|(k, on)| of[*k].is_none() && can_be(on, i));
    let spot = free.min_by_key(|(k, on)| {
        // One with too little of it comes first, and then an empty one.
        let other = count > 1 && *k != i;
        let short = serves(on, i).is_none();
        (short, on.loaded.is_some(), !is_right(on, i), other, *k)
    });
    match spot {
        Some((k, _)) => Unpaired::Lacks(Lack {
            spot: k as u8,
            material,
        }),
        None => Unpaired::Never(Never::Filaments),
    }
}

/// What has to be loaded for a file, and where.
pub(crate) fn lacks(
    needs: &Needs,
    wish: &Wish,
    can: &Can,
    on: &Ons<'_>,
    goes_on: bool,
) -> Option<Lack> {
    match pair(needs, wish, can, on, goes_on) {
        Err(Unpaired::Lacks(lack)) => Some(lack),
        _ => None,
    }
}

/// What a machine that could make a file otherwise says to its filaments.
pub(crate) fn fits(needs: &Needs, wish: &Wish, can: &Can, on: &Ons<'_>, goes_on: bool) -> Fit {
    match pair(needs, wish, can, on, goes_on) {
        Ok(_) => Fit::Ready,
        Err(Unpaired::Never(why)) => Fit::Never(why),
        Err(Unpaired::Lacks(lack)) if wish.as_loaded => Fit::Wait(lack.material),
        Err(Unpaired::Lacks(lack)) => Fit::Load(lack.material),
    }
}

impl Station {
    /// What is loaded in the first place, or the only one.
    pub fn loaded(&self) -> Option<&Material> {
        self.spots[0].loaded.as_ref()
    }

    /// The roll that is of.
    pub fn roll(&self) -> Option<RollId> {
        self.spots[0].roll
    }

    /// Which of its places the machine calls that.
    pub fn spot_at(&self, at: u8) -> usize {
        self.spots.iter().position(|s| s.at == at).unwrap_or(0)
    }

    /// Whether it takes part in a change of filament, and does not only hear of it: into a
    /// changer it is put, and a printer that keeps its own firmware sees to it itself.
    pub fn is_guided(&self) -> bool {
        self.config.reach.is_none() && (self.spots.len() == 1 || self.config.heads)
    }

    /// Whether its sensor feels what is in the first of them, and that alone.
    pub(crate) fn feels(&self) -> bool {
        self.spots.len() == 1 || self.config.heads
    }

    /// Has it have these places. What is in those that stay is kept; the rolls of the others
    /// are said.
    pub(crate) fn have(&mut self, places: &[Place]) -> Vec<RollId> {
        let mut before = core::mem::take(&mut self.spots);
        self.spots = places
            .iter()
            .map(|place| {
                let known = before.iter().position(|spot| spot.at == place.at);
                let known = known.map(|k| before.swap_remove(k)).unwrap_or_default();
                Spot {
                    loaded: known.loaded,
                    roll: known.roll,
                    heard: known.heard,
                    ..place.empty()
                }
            })
            .collect();
        if self.spots.is_empty() {
            self.spots.push(Spot::default());
        }
        before.into_iter().filter_map(|spot| spot.roll).collect()
    }
}

impl Spot {
    pub(crate) fn place(&self) -> Place {
        Place {
            name: self.name.clone(),
            at: self.at,
            alone: self.alone,
            maps: false,
            holds: Holds::Unsaid,
        }
    }
}

impl<F: Files> Shop<F> {
    /// What is in a machine's places.
    pub(crate) fn ons<'a>(&self, station: &'a Station) -> Ons<'a> {
        let on = |i: usize| On {
            loaded: station.spots[i].loaded.as_ref(),
            left: self.left_in(station, i),
            alone: station.spots[i].alone,
            at: (!station.maps && station.spots.len() > 1).then_some(station.spots[i].at),
        };
        Ons {
            first: on(0),
            more: (1..station.spots.len()).map(on).collect(),
        }
    }

    /// How much filament there is in one of a machine's places, if that is known.
    pub fn left_in(&self, station: &Station, spot: usize) -> Option<f32> {
        if station.out && spot == 0 && station.feels() {
            return Some(0.0);
        }
        // What nobody has counted right may be more: that it is all gone the switch says.
        let roll = station.spots.get(spot)?.roll;
        let roll = roll.and_then(|id| self.roll(id))?;
        roll.left.map(|left| left.max(1.0))
    }

    /// Takes in what a printer that keeps its own firmware says of its places.
    pub(crate) fn hear_places(&mut self, i: usize, places: &[Place]) {
        let station = &mut self.stations[i];
        let same = |spot: &Spot, place: &Place| {
            (spot.at, spot.alone, &spot.name) == (place.at, place.alone, &place.name)
        };
        let is_known = station.spots.len() == places.len()
            && station.spots.iter().zip(places).all(|(s, p)| same(s, p));
        if places.is_empty() || station.guide.is_some() {
            return;
        }
        station.maps = places.iter().all(|place| place.maps);
        if !is_known {
            let gone = station.have(places);
            gone.into_iter()
                .for_each(|id| self.take_off(Some(id), false));
            self.changed();
        }
        for (k, place) in places.iter().enumerate() {
            let spot = &mut self.stations[i].spots[k];
            if place.holds == Holds::Unsaid || spot.heard == place.holds {
                continue;
            }
            let before = core::mem::replace(&mut spot.heard, place.holds.clone());
            let loaded = match &place.holds {
                Holds::This(material) if !material.kind.is_empty() => Some(material.clone()),
                // What a person has said of it counts, unless it is another one.
                Holds::This(_) if before != Holds::Nothing => continue,
                _ => None,
            };
            let is_same = match (&spot.loaded, &loaded) {
                (Some(old), Some(new)) => old.kind == new.kind && old.colour == new.colour,
                (old, new) => old.is_none() && new.is_none(),
            };
            if !is_same {
                let roll = spot.roll.take();
                spot.loaded = loaded;
                self.take_off(roll, false);
            }
            self.changed();
        }
    }

    /// How much of what a machine asks for the job takes, in millimetres.
    pub fn need(&self, want: &Want) -> f32 {
        let Some(needs) = self.queue.file(want.job.file).map(|file| &file.needs) else {
            return 0.0;
        };
        let part = self.queue.package_of(&want.job);
        let part = part.and_then(|p| p.parts.get(want.job.part as usize));
        let nobody = Wish::default();
        let (wanted, _) = wanted(needs, part.map_or(&nobody, |part| &part.wish));
        let all = needs.strands().zip(wanted);
        all.filter(|(_, options)| options.contains(&want.material))
            .map(|((.., length), _)| length)
            .next()
            .unwrap_or(needs.filament)
    }

    /// Where the filaments of a job come from on a machine, as things are now.
    pub(crate) fn pairs(&self, i: usize, job: &Job) -> Option<Pairs> {
        let station = &self.stations[i];
        let needs = &self.queue.file(job.file)?.needs;
        let part = self.queue.package_of(job)?.parts.get(job.part as usize)?;
        let on = self.ons(station);
        let of = |goes_on| pair(needs, &part.wish, &station.config.can, &on, goes_on).ok();
        // As good as it gets, if somebody wants it all the same.
        of(false).or_else(|| of(true))
    }

    /// The same, one for each filament of the file.
    pub(crate) fn pairs_of(&self, i: usize, job: &Job) -> Vec<u8> {
        let count = self.queue.file(job.file);
        let count = count.map_or(0, |file| file.needs.strands().len());
        self.pairs(i, job)
            .map_or(Vec::new(), |pairs| pairs[..count].to_vec())
    }

    /// The same in the machine's words. `None` if there is nothing to say.
    pub(crate) fn feeds(&self, i: usize, job: &Job, pairs: &Pairs) -> Option<Feeds> {
        let station = &self.stations[i];
        let needs = &self.queue.file(job.file)?.needs;
        if needs.kind != Kind::Printer || station.spots.len() == 1 && !needs.has_several() {
            return None;
        }
        let by_hand = station.spots.len() == 1 && !station.config.can.sees_to_itself();
        let numbers: Vec<u8> = needs.strands().map(|(no, ..)| no).collect();
        let part = self.queue.package_of(job)?.parts.get(job.part as usize)?;
        let (wanted, _) = wanted(needs, &part.wish);
        let at = |k: usize| match by_hand {
            // Nobody has to change it for another one that is the same.
            true => {
                let same = (0..k).find(|other| is_same(&wanted[*other], &wanted[k]));
                Some(numbers[same.unwrap_or(k)])
            }
            false => station.spots.get(usize::from(pairs[k])).map(|spot| spot.at),
        };
        let mut from = [at(0)?; FEEDS];
        for (k, no) in numbers.iter().enumerate() {
            from[usize::from(*no) % FEEDS] = at(k)?;
        }
        Some(Feeds {
            from,
            first: numbers[0],
            opens: needs.filaments.is_empty(),
            by_hand,
        })
    }

    /// What a print waits for that a person changes the filament of, by its number in the file.
    pub fn due(&self, station: &Station, status: &Status) -> Option<(u8, &Material)> {
        let State::Waiting(Reason::Feed(no)) = status.state else {
            return None;
        };
        Some((no, self.numbered(station, no)?))
    }

    /// What has to be in the nozzle of a print that is about to go on after the power was gone, if
    /// that has one for several filaments.
    pub fn has_in<'a>(&'a self, station: &'a Station, status: &Status) -> Option<&'a Material> {
        let job = station.work.job()?;
        if status.state != State::Waiting(Reason::Returned)
            || !self.queue.file(job.file)?.needs.has_several()
            || station.config.heads
        {
            return None;
        }
        if station.spots.len() == 1 {
            return self.numbered(station, status.feed);
        }
        let spot = station.spots.get(station.spot_at(status.feed))?;
        spot.loaded.as_ref()
    }

    /// The filament of this number in the file that a machine makes, or what somebody wants
    /// in its place.
    fn numbered(&self, station: &Station, no: u8) -> Option<&Material> {
        let job = station.work.job()?;
        let needs = &self.queue.file(job.file)?.needs;
        let mut strands = (0..).zip(needs.strands());
        let (k, (.., own, _)) = strands.find(|(_, (of, ..))| *of == no)?;
        let part = self.queue.package_of(&job);
        let part = part.and_then(|p| p.parts.get(job.part as usize));
        let other = part.and_then(|part| part.wish.each.get::<usize>(k));
        Some(other.filter(|m| !m.kind.is_empty()).unwrap_or(own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn nobody_changes_what_need_not_be_changed() {
        let of = |colour: &str| Material {
            kind: "PLA".to_string(),
            colour: colour.to_string(),
            ..Material::default()
        };
        let mut scanner = crate::Scanner::new();
        scanner.feed(
            b"; filament_type = PLA;PLA\n; filament_colour = #ff0000;#0000ff\nM83\nT0\nG1 X9 E1\nT1\nG1 X1 E1\n",
        );
        let needs = scanner.finish();
        assert_eq!(needs.filaments.len(), 2);
        let settings =
            "[relay]\nspeaks: moonraker\nway: cable\nsize: 270, 270, 270\nnozzle_diameter: 0.4\n";
        let [name, model, cura, slicing] = [(); 4].map(|()| String::new());
        let config = crate::StationConfig::read(name, model, cura, slicing, settings.into());
        let can = config.unwrap().can;
        let wish = Wish {
            by_hand: true,
            ..Wish::default()
        };
        let (red, blue, dark) = (of("#ff0000"), of("#0000ff"), of("#e01010"));
        let on = |loaded, alone| On {
            loaded: Some(loaded),
            alone,
            left: None,
            at: None,
        };
        let paired = |more: Vec<On<'_>>| {
            let first = on(&red, false);
            let paired = pair(&needs, &wish, &can, &Ons { first, more }, false);
            paired.ok().map(|places| [places[0], places[1]])
        };
        let holder = on(&blue, true);
        assert_eq!(paired(vec![holder, on(&blue, false)]), Some([0, 2]));
        // Not even if the red has to come from elsewhere for that.
        let either = [on(&dark, false), holder];
        assert_eq!(paired(either.to_vec()), Some([0, 2]));
        assert_eq!(paired(vec![holder]), Some([0, 1]));
    }
}
