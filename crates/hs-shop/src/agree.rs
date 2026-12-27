// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the devices of a group agree on about their queue: a few small records,
//! each of which is changed only by whoever has seen what it is, and only once more
//! than half of the group have the change (`home-safe/docs/protocols/records.md`).
//!
//! | A record | its key | what it is, in `proto/shop.proto` |
//! |---|---|---|
//! | of a package | `q` ‖ home[8] ‖ number[4] | `Sheet` |
//! | of a part of it | that ‖ which one[2] | `Tally` |
//!
//! What a package is made of does not change, and is in a file, its *list*
//! (`share.rs`). A part has a record once something has happened to it. Its *claims*
//! say who makes a copy of it now, and are part of the same record as the number that
//! is made: so to claim one is to have seen that one is missing.
//!
//! A newer device may have put something into a record that this one does not know. It is
//! kept as it is (`rest`) when this one changes the record.

use crate::Wish;
use crate::queue::{Key, Member, Shared, Which, add_to, next_set, spread};
use crate::wire;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message};

/// Since when a record has been as it is: `hs_device::Version`.
pub type Version = (u64, u32);

/// Something for the group to agree on: `hs_device::Proposal`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Which record.
    pub key: Vec<u8>,
    /// What it has to be still; `None` if there is not to be one.
    pub was: Option<Version>,
    /// What it is to be; `None` for none.
    pub value: Option<Vec<u8>>,
}

/// What came of a [`Change`]: `hs_device::Outcome`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// It is so.
    Done,
    /// It was something else by then.
    Changed,
    /// There is no room for it.
    Full,
}

/// How many bytes of records a group has room for: what Home Secure has unless told
/// otherwise, as that has to be the same on all devices of a group.
pub(crate) const ROOM: usize = 8 * 1024;
/// What each takes besides its key and what is in it.
const EACH: usize = 16;
/// The longest that one may be.
const LONGEST: usize = 512;
/// The most of a machine's name that a claim has.
const NAME: usize = 20;

/// Which record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    Package(Key),
    Part(Key, u16),
}

impl Place {
    pub(crate) fn key(self) -> Key {
        match self {
            Self::Package(key) | Self::Part(key, _) => key,
        }
    }

    pub(crate) fn bytes(self) -> Vec<u8> {
        let Key { home, no } = self.key();
        let mut out = alloc::vec![b'q'];
        out.extend_from_slice(&home);
        out.extend_from_slice(&no.to_be_bytes());
        if let Self::Part(_, at) = self {
            out.extend_from_slice(&at.to_be_bytes());
        }
        out
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let (home, rest) = bytes.strip_prefix(b"q")?.split_first_chunk()?;
        let (no, rest) = rest.split_first_chunk()?;
        let key = Key {
            home: *home,
            no: u32::from_be_bytes(*no),
        };
        match rest {
            [] => Some(Self::Package(key)),
            [a, b] => Some(Self::Part(key, u16::from_be_bytes([*a, *b]))),
            _ => None,
        }
    }
}

/// What can change about a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sheet {
    pub(crate) rank: i32,
    pub(crate) copies: u16,
    pub(crate) held: bool,
    /// The file that says what it is made of.
    pub(crate) list: Shared,
    /// What a newer device has said of it.
    pub(crate) rest: Vec<u8>,
}

impl Sheet {
    pub(crate) fn to_wire(&self) -> w::Sheet {
        w::Sheet {
            rank: self.rank,
            copies: self.copies.into(),
            held: self.held,
            list: self.list.into(),
        }
    }

    pub(crate) fn from_wire(sheet: &w::Sheet) -> Option<Self> {
        Some(Self {
            rank: sheet.rank,
            copies: wire::u16_of(sheet.copies),
            held: sheet.held,
            list: wire::shared(&sheet.list)?,
            rest: Vec::new(),
        })
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            rest: w::unknown(bytes, w::Sheet::LAST),
            ..Self::from_wire(&w::Sheet::decode(bytes)?)?
        })
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = self.to_wire().to_bytes();
        out.extend_from_slice(&self.rest);
        out
    }
}

/// What one device has made of a part. Only that one changes it, and only upwards:
/// so when two halves of a group that went on apart are one again, the higher of two
/// is right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Count {
    device: Member,
    made: u16,
    /// Those of all that are made which a person said there were no good after all.
    bad: u16,
}

/// A copy that a machine makes. It is that one's until it, or a person, says how it
/// came out, however long that takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Claim {
    pub(crate) by: Which,
    pub(crate) token: u32,
    /// The machine's name, or the start of it.
    pub(crate) name: String,
    /// Which of the package's copies it is for, if anybody knows.
    pub(crate) set: Option<u16>,
}

impl Claim {
    pub(crate) fn new(by: Which, token: u32, name: &str) -> Self {
        let name = &name[..name.floor_char_boundary(NAME)];
        Self {
            by,
            token,
            name: name.into(),
            set: None,
        }
    }

    fn is(&self, device: Member, token: u32) -> bool {
        (self.by.device, self.token) == (device, token)
    }
}

/// The same for each of the package's copies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Placed {
    device: Member,
    made: Vec<u16>,
    bad: Vec<u16>,
}

/// What can change about a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) copies: u16,
    pub(crate) held: bool,
    pub(crate) wish: Wish,
    counts: Vec<Count>,
    pub(crate) claims: Vec<Claim>,
    placed: Vec<Placed>,
    /// What a newer device has said of it.
    rest: Vec<u8>,
}

impl Tally {
    /// Of a part of which one device has made some.
    pub(crate) fn new(
        copies: u16,
        held: bool,
        wish: Wish,
        (device, made, sets): (Member, u16, &[u16]),
        claims: Vec<Claim>,
    ) -> Self {
        let mut tally = Self {
            copies,
            held,
            wish,
            counts: Vec::new(),
            claims,
            placed: Vec::new(),
            rest: Vec::new(),
        };
        if made > 0 {
            tally.of(device).made = made;
            tally.placed_of(device).made = sets.into();
        }
        tally
    }

    /// How many are made for each of so many copies of the package, as far as it is known.
    pub(crate) fn sets(&self) -> Vec<u16> {
        let long = self.placed.iter().map(|placed| placed.made.len()).max();
        let sum = |of: fn(&Placed) -> &Vec<u16>, k: usize| {
            let counts = self.placed.iter().filter_map(|placed| of(placed).get(k));
            counts.copied().fold(0, u16::saturating_add)
        };
        (0..long.unwrap_or(0))
            .map(|k| sum(|placed| &placed.made, k).saturating_sub(sum(|placed| &placed.bad, k)))
            .collect()
    }

    /// Which of so many copies of the package each claim is for.
    pub(crate) fn taking(&self, packages: u16) -> Vec<u16> {
        let mut taking: Vec<u16> = self.claims.iter().filter_map(|claim| claim.set).collect();
        let there = spread(&self.sets(), self.made(), self.copies, packages);
        while taking.len() < self.claims.len() {
            taking.push(next_set(&there, &taking, self.copies, packages));
        }
        taking
    }

    fn placed_of(&mut self, device: Member) -> &mut Placed {
        let there = self.placed.iter().position(|p| p.device == device);
        let at = there.unwrap_or_else(|| {
            self.placed.push(Placed {
                device,
                ..Placed::default()
            });
            self.placed.len() - 1
        });
        &mut self.placed[at]
    }

    /// How many a device has said were no good, for each of the package's copies.
    pub(crate) fn bad_sets(&self, device: Member) -> Vec<u16> {
        let placed = self.placed.iter().find(|placed| placed.device == device);
        placed.map_or_else(Vec::new, |placed| placed.bad.clone())
    }

    pub(crate) fn made(&self) -> u16 {
        let sum = |of: fn(&Count) -> u16| self.counts.iter().map(of).fold(0, u16::saturating_add);
        sum(|count| count.made).saturating_sub(sum(|count| count.bad))
    }

    fn of(&mut self, device: Member) -> &mut Count {
        let there = self.counts.iter().position(|count| count.device == device);
        let at = there.unwrap_or_else(|| {
            self.counts.push(Count {
                device,
                made: 0,
                bad: 0,
            });
            self.counts.len() - 1
        });
        &mut self.counts[at]
    }

    /// How many a device has said were no good.
    pub(crate) fn bad(&self, device: Member) -> u16 {
        let count = self.counts.iter().find(|count| count.device == device);
        count.map_or(0, |count| count.bad)
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let tally = w::Tally::decode(bytes)?;
        let set_of = |by: Which, token| {
            let mut claimed = tally.claimed.iter();
            let claimed = claimed.find(|c| c.device == by.device && c.token == token)?;
            Some(wire::u16_of(claimed.set))
        };
        Some(Self {
            copies: wire::u16_of(tally.copies),
            held: tally.held,
            wish: Wish {
                any: wire::all(tally.any, wire::material)?,
                near: wire::u16_of(tally.near),
                as_loaded: tally.as_loaded,
                ..wire::wish(tally.wish.unwrap_or_default())?
            },
            counts: wire::all(tally.counts, |count| {
                Some(Count {
                    device: wire::member(&count.device)?,
                    made: wire::u16_of(count.made),
                    bad: wire::u16_of(count.bad),
                })
            })?,
            claims: wire::all(tally.claims, |claim| {
                let by = wire::which(&claim.by?)?;
                Some(Claim {
                    by,
                    token: claim.token,
                    name: wire::short(claim.name)?,
                    set: set_of(by, claim.token),
                })
            })?,
            placed: wire::all(tally.placed, |placed| {
                Some(Placed {
                    device: wire::member(&placed.device)?,
                    made: wire::counts(&placed.made),
                    bad: wire::counts(&placed.bad),
                })
            })?,
            rest: w::unknown(bytes, w::Tally::LAST),
        })
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let counts = self.counts.iter().map(|count| w::Count {
            device: count.device.into(),
            made: count.made.into(),
            bad: count.bad.into(),
        });
        let claims = self.claims.iter().map(|claim| w::Claim {
            by: Some(wire::from_which(claim.by)),
            token: claim.token,
            name: claim.name.clone(),
        });
        let claimed = self.claims.iter().filter_map(|claim| {
            Some(w::ClaimedFor {
                device: claim.by.device.into(),
                token: claim.token,
                set: claim.set?.into(),
            })
        });
        let placed = self.placed.iter().map(|placed| w::MadeFor {
            device: placed.device.into(),
            made: wire::from_counts(&placed.made),
            bad: wire::from_counts(&placed.bad),
        });
        // What is newer about a wish stands apart from it, as a device from before that
        // changes this record would leave out what it does not know of what is in it.
        let wish = wire::from_wish(&self.wish);
        let tally = w::Tally {
            copies: self.copies.into(),
            held: self.held,
            wish: Some(w::Wish {
                kind: wish.kind,
                colour: wish.colour,
                machine: wish.machine,
                ..w::Wish::default()
            }),
            counts: counts.collect(),
            claims: claims.collect(),
            claimed: claimed.collect(),
            placed: placed.collect(),
            any: wish.any,
            near: wish.near,
            as_loaded: wish.as_loaded,
        };
        let mut out = tally.to_bytes();
        out.extend_from_slice(&self.rest);
        out
    }

    /// What it is with something done to it: `Err` if that cannot be done, and
    /// `None` if there is nothing to do. `whole`: the package's copies, and whether
    /// it is held.
    fn with(&self, me: Member, whole: (u16, bool), what: &What) -> Result<Option<Self>, ()> {
        let mut new = self.clone();
        match what {
            What::Claim(claim) => {
                let mine = |c: &Claim| c.is(claim.by.device, claim.token);
                if self.claims.iter().any(mine) {
                    return Ok(None);
                }
                let left = usize::from(self.copies) * usize::from(whole.0);
                let taken = usize::from(self.made()) + self.claims.len();
                if self.held || whole.1 || taken >= left {
                    return Err(());
                }
                // Whoever asks may have known of fewer that others make.
                let there = spread(&self.sets(), self.made(), self.copies, whole.0);
                let set = next_set(&there, &self.taking(whole.0), self.copies, whole.0);
                new.claims.push(Claim {
                    set: Some(set),
                    ..claim.clone()
                });
            }
            What::End(token, outcome) => {
                let Some(at) = self.claims.iter().position(|c| c.is(me, *token)) else {
                    // Somebody has said meanwhile that it is not being made. Or this is
                    // done already, and was changed again before it was known here.
                    return Ok(None);
                };
                let claim = new.claims.remove(at);
                match outcome {
                    Outcome::Made => {
                        let count = new.of(me);
                        count.made = count.made.saturating_add(1);
                        if let Some(set) = claim.set {
                            add_to(&mut new.placed_of(me).made, set, 1);
                        }
                    }
                    Outcome::Again => {}
                    Outcome::Held => new.held = true,
                }
            }
            What::Copies(copies) => new.copies = *copies,
            What::Hold(held) => new.held = *held,
            What::Wish(wish) => new.wish.clone_from(wish),
            What::Bad(bad, sets) => {
                new.of(me).bad = *bad;
                if !sets.is_empty() {
                    new.placed_of(me).bad.clone_from(sets);
                }
            }
            What::Forget(gone) => new
                .claims
                .retain(|c| !gone.contains(&(c.by.device, c.token))),
            What::Rank(_) | What::Remove => {}
        }
        if new.bytes().len() > LONGEST {
            // Which one each is for matters less than that it is counted.
            new.placed.clear();
            if new.bytes().len() > LONGEST {
                return Err(());
            }
        }
        Ok((new != *self).then_some(new))
    }
}

/// How something came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Well.
    Made,
    /// It has to be made again.
    Again,
    /// Something went wrong: a person has to say that it may be made again.
    Held,
}

impl Outcome {
    pub(crate) fn to_wire(self) -> w::Outcome {
        match self {
            Self::Made => w::Outcome::MADE,
            Self::Again => w::Outcome::AGAIN,
            Self::Held => w::Outcome::HELD,
        }
    }

    pub(crate) fn from_wire(outcome: w::Outcome) -> Self {
        match outcome {
            w::Outcome::MADE => Self::Made,
            w::Outcome::AGAIN => Self::Again,
            // Or what nobody had thought of yet.
            _ => Self::Held,
        }
    }
}

/// Something that is to be done to a record. Each can be done again without harm if
/// nobody knows whether it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// Make a copy.
    Claim(Claim),
    /// How this device's copy with that token came out.
    End(u32, Outcome),
    Copies(u16),
    Hold(bool),
    Rank(i32),
    Remove,
    Wish(Wish),
    /// So many are no good, by this device's count, and so many of them for each of the
    /// package's copies.
    Bad(u16, Vec<u16>),
    /// These copies are not being made.
    Forget(Vec<(Member, u32)>),
}

#[derive(Clone, Debug)]
struct Todo {
    id: u32,
    place: Place,
    what: What,
    /// Not before then.
    after: Option<u32>,
}

/// The records as this device knows them, and what it wants changed.
#[derive(Clone, Debug, Default)]
pub(crate) struct Board {
    /// Whether the group can decide anything now; `None` in no group.
    pub(crate) standing: Option<bool>,
    packages: BTreeMap<Key, (Version, Sheet)>,
    parts: BTreeMap<(Key, u16), (Version, Tally)>,
    /// What is on its way to the group.
    pub(crate) given: BTreeMap<Key, Sheet>,
    /// Those of them that this device would not know of any more if its power went now.
    /// The group is not told of them: it could have them then without this device
    /// knowing, which would make them by itself.
    pub(crate) unkept: Vec<Key>,
    /// How each part of a package is before anything has happened to it.
    pub(crate) first: BTreeMap<Key, Vec<Tally>>,
    todo: Vec<Todo>,
    /// What the group is asked now, and what it settles.
    asked: Vec<(Place, Vec<u32>)>,
    next: u32,
    /// Since when there are parts of packages that are gone.
    loose: Option<u32>,
}

/// How long to wait before asking again for something there was no room for.
const LATER: u32 = 5_000;
/// How long parts of a package that is gone stay: everything about one package may
/// not be told at the same time.
const LOOSE_FOR: u32 = 3_000;

impl Board {
    /// Whether the group can decide something now.
    pub(crate) fn decides(&self) -> bool {
        self.standing == Some(true)
    }

    pub(crate) fn knows(&self, key: Key) -> bool {
        self.packages.contains_key(&key)
    }

    /// All packages that this device knows of.
    pub(crate) fn keys(&self) -> Vec<Key> {
        let known = self.packages.keys();
        let given = self.given.keys().filter(|key| !self.knows(**key));
        known.chain(given).copied().collect()
    }

    /// The lists of all of them.
    pub(crate) fn lists(&self) -> impl Iterator<Item = (Key, &Shared)> {
        let known = self.packages.iter().map(|(key, (_, sheet))| (*key, sheet));
        known
            .chain(self.given.iter().map(|(key, sheet)| (*key, sheet)))
            .map(|(key, sheet)| (key, &sheet.list))
    }

    /// How many bytes of records there are, about: with what is on its way.
    pub(crate) fn size(&self) -> usize {
        let packages = self.keys().len() * (EACH + 13 + 76);
        let parts = self.parts.values();
        packages
            + parts
                .map(|(_, tally)| EACH + 15 + tally.bytes().len())
                .sum::<usize>()
    }

    /// A package as it will be once everything that is to be done is.
    pub(crate) fn package(&self, key: Key) -> Option<Sheet> {
        let known = self.packages.get(&key).map(|(_, sheet)| sheet);
        let mut sheet = known.or_else(|| self.given.get(&key))?.clone();
        for todo in self.todo.iter().filter(|t| t.place == Place::Package(key)) {
            if !change_sheet(&mut sheet, &todo.what) {
                return None;
            }
        }
        Some(sheet)
    }

    /// A part as the group knows it.
    pub(crate) fn known(&self, key: Key, at: u16) -> Option<&Tally> {
        let first = || self.first.get(&key)?.get(usize::from(at));
        let known = self.parts.get(&(key, at)).map(|(_, tally)| tally);
        known.or_else(first)
    }

    /// A part as it will be once everything that is to be done is, but for what
    /// this device would like to make.
    pub(crate) fn part(&self, me: Member, key: Key, at: u16) -> Option<Tally> {
        let mut tally = self.known(key, at)?.clone();
        for todo in self
            .todo
            .iter()
            .filter(|t| t.place == Place::Part(key, at) && !matches!(t.what, What::Claim(_)))
        {
            if let Ok(Some(new)) = tally.with(me, (0, false), &todo.what) {
                tally = new;
            }
        }
        Some(tally)
    }

    pub(crate) fn add(&mut self, place: Place, what: What) {
        self.next = self.next.wrapping_add(1);
        self.todo.push(Todo {
            id: self.next,
            place,
            what,
            after: None,
        });
    }

    /// How things came out that the group does not know yet: what has to be kept.
    pub(crate) fn owed(&self) -> impl Iterator<Item = (Key, u16, u32, Outcome)> {
        self.todo
            .iter()
            .filter_map(|todo| match (todo.place, &todo.what) {
                (Place::Part(key, at), What::End(token, outcome)) => {
                    Some((key, at, *token, *outcome))
                }
                _ => None,
            })
    }

    /// The copies that the group thinks this device makes.
    pub(crate) fn mine(&self, me: Member) -> Vec<(Key, u16, u32)> {
        let mut mine = Vec::new();
        for (key, first) in &self.first {
            for at in 0..first.len() as u16 {
                let claims = self.known(*key, at).map_or(&[][..], |tally| &tally.claims);
                let ours = claims.iter().filter(|claim| claim.by.device == me);
                mine.extend(ours.map(|claim| (*key, at, claim.token)));
            }
        }
        mine
    }

    /// Takes back what was to be made, if nobody has been asked for it yet.
    pub(crate) fn unclaim(&mut self, token: u32) {
        let asked = &self.asked;
        self.todo.retain(|todo| {
            !matches!(&todo.what, What::Claim(claim) if claim.token == token)
                || asked.iter().any(|(_, ids)| ids.contains(&todo.id))
        });
    }

    /// Forgets a package that was on its way to the group, and what was to be done
    /// with it.
    pub(crate) fn take_back(&mut self, key: Key) {
        self.given.remove(&key);
        self.first.remove(&key);
        self.todo.retain(|todo| todo.place.key() != key);
        self.asked.retain(|(place, _)| place.key() != key);
    }

    /// The package that was on its way is called something else.
    pub(crate) fn rename(&mut self, old: Key, new: Key) {
        if let Some(sheet) = self.given.remove(&old) {
            self.given.insert(new, sheet);
        }
        if let Some(first) = self.first.remove(&old) {
            self.first.insert(new, first);
        }
        for todo in &mut self.todo {
            match &mut todo.place {
                Place::Package(key) | Place::Part(key, _) if *key == old => *key = new,
                _ => {}
            }
        }
    }

    /// A record is something now.
    pub(crate) fn learn(&mut self, place: Place, now: Option<(&[u8], Version)>) {
        match place {
            Place::Package(key) => {
                match now.and_then(|(value, version)| Some((version, Sheet::read(value)?))) {
                    Some(known) => {
                        self.packages.insert(key, known);
                    }
                    None => {
                        self.packages.remove(&key);
                    }
                }
            }
            Place::Part(key, at) => {
                match now.and_then(|(value, version)| Some((version, Tally::read(value)?))) {
                    Some(known) => {
                        self.parts.insert((key, at), known);
                    }
                    None => {
                        self.parts.remove(&(key, at));
                    }
                }
            }
        }
    }

    /// What to ask the group next, and what is settled without asking.
    pub(crate) fn ask(&mut self, now: u32, me: Member) -> (Option<Change>, Vec<Settled>) {
        let mut settled = Vec::new();
        let busy = |asked: &[(Place, Vec<u32>)], place| asked.iter().any(|(p, _)| *p == place);
        // What this device adds.
        for (key, sheet) in &self.given {
            let place = Place::Package(*key);
            let ready = !self.unkept.contains(key) && !busy(&self.asked, place);
            if ready && !self.packages.contains_key(key) {
                self.asked.push((place, Vec::new()));
                let change = Change {
                    key: place.bytes(),
                    was: None,
                    value: Some(sheet.bytes()),
                };
                return (Some(change), settled);
            }
        }
        // What is left of packages that somebody has taken out.
        let packages = &self.packages;
        let mut loose = self
            .parts
            .iter()
            .filter(|((key, _), _)| !packages.contains_key(key));
        match loose.clone().next() {
            None => self.loose = None,
            Some(_) => {
                let since = *self.loose.get_or_insert(now);
                if now.wrapping_sub(since) >= LOOSE_FOR
                    && let Some(((key, at), (version, _))) =
                        loose.find(|((key, at), _)| !busy(&self.asked, Place::Part(*key, *at)))
                {
                    let place = Place::Part(*key, *at);
                    self.asked.push((place, Vec::new()));
                    let change = Change {
                        key: place.bytes(),
                        was: Some(*version),
                        value: None,
                    };
                    return (Some(change), settled);
                }
            }
        }
        let mut places: Vec<Place> = Vec::new();
        for todo in &self.todo {
            let due = todo
                .after
                .is_none_or(|after| after.wrapping_sub(now) as i32 <= 0);
            if due && !places.contains(&todo.place) && !busy(&self.asked, todo.place) {
                places.push(todo.place);
            }
        }
        for place in places {
            if let Some(change) = self.fold(me, place, &mut settled) {
                return (Some(change), settled);
            }
        }
        (None, settled)
    }

    /// Everything that is to be done to one record, as one change.
    fn fold(&mut self, me: Member, place: Place, settled: &mut Vec<Settled>) -> Option<Change> {
        let key = place.key();
        if !self.packages.contains_key(&key) {
            if !self.given.contains_key(&key) {
                // It was taken out.
                self.finish(settled, false, |todo| todo.place.key() == key);
            }
            return None;
        }
        let ours: Vec<Todo> = self
            .todo
            .iter()
            .filter(|todo| todo.place == place)
            .cloned()
            .collect();
        let mut done = Vec::new();
        let (was, value) = match place {
            Place::Package(_) => {
                let (version, before) = self.packages.get(&key)?;
                let mut sheet = before.clone();
                let mut there = true;
                for todo in &ours {
                    there &= change_sheet(&mut sheet, &todo.what);
                    done.push(todo.id);
                }
                let value = there.then_some(sheet);
                let same = value.as_ref() == Some(before);
                (Some(*version), (!same).then(|| value.map(|v| v.bytes())))
            }
            Place::Part(_, at) => {
                let (_, sheet) = self.packages.get(&key)?;
                let whole = (sheet.copies, sheet.held);
                let before = self.known(key, at)?;
                let mut tally = before.clone();
                for todo in &ours {
                    match tally.with(me, whole, &todo.what) {
                        Ok(new) => {
                            tally = new.unwrap_or(tally);
                            done.push(todo.id);
                        }
                        Err(()) => settled.push(Settled::of(todo, false)),
                    }
                }
                self.todo
                    .retain(|todo| todo.place != place || done.contains(&todo.id));
                let before = self.known(key, at)?;
                let version = self.parts.get(&(key, at)).map(|(version, _)| *version);
                (version, (tally != *before).then(|| Some(tally.bytes())))
            }
        };
        match value {
            // It is so already.
            None => {
                self.finish(settled, true, |todo| done.contains(&todo.id));
                None
            }
            Some(value) => {
                self.asked.push((place, done));
                Some(Change {
                    key: place.bytes(),
                    was,
                    value,
                })
            }
        }
    }

    /// What came of something the group was asked. The record has been told of
    /// already.
    pub(crate) fn decided(&mut self, now: u32, place: Place, how: Decision) -> Vec<Settled> {
        let mut settled = Vec::new();
        let Some(at) = self.asked.iter().position(|(asked, _)| *asked == place) else {
            return settled;
        };
        let (_, ids) = self.asked.swap_remove(at);
        match how {
            Decision::Done => {
                self.finish(&mut settled, true, |todo| ids.contains(&todo.id));
            }
            // Looked at again, with what it is now.
            Decision::Changed => {}
            Decision::Full => {
                self.finish(&mut settled, false, |todo| {
                    ids.contains(&todo.id) && matches!(todo.what, What::Claim(_))
                });
                let later = self.todo.iter_mut().filter(|todo| ids.contains(&todo.id));
                later.for_each(|todo| todo.after = Some(now.wrapping_add(LATER)));
            }
        }
        settled
    }

    fn finish(&mut self, settled: &mut Vec<Settled>, done: bool, which: impl Fn(&Todo) -> bool) {
        self.todo.retain(|todo| {
            let over = which(todo);
            if over {
                settled.push(Settled::of(todo, done));
            }
            !over
        });
    }
}

/// Something that needs no more doing.
pub(crate) enum Settled {
    /// Whether a copy is this device's to make.
    Claim(u32, bool),
    /// The group knows how something came out.
    End,
    Other,
}

impl Settled {
    fn of(todo: &Todo, done: bool) -> Self {
        match &todo.what {
            What::Claim(claim) => Self::Claim(claim.token, done),
            What::End(..) => Self::End,
            _ => Self::Other,
        }
    }
}

/// Whether there is one still.
fn change_sheet(sheet: &mut Sheet, what: &What) -> bool {
    match what {
        What::Copies(copies) => sheet.copies = *copies,
        What::Hold(held) => sheet.held = *held,
        What::Rank(rank) => sheet.rank = *rank,
        What::Remove => return false,
        _ => {}
    }
    true
}

/// For `hs_device::Machine::merge`: two halves of the group went on apart, as an admin
/// told them to, and both have changed a record. Nothing that was made or is being made
/// is lost: if both made the last copy, there is one more than was asked for.
///
/// Asked again with what came of it, it says the same.
pub fn merge(key: &[u8], ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Option<Vec<u8>> {
    // What one of them took out is out.
    let (ours, theirs) = (ours?, theirs?);
    let merged = match Place::read(key) {
        Some(Place::Package(_)) => (|| {
            let mut sheet = Sheet::read(ours)?;
            let other = Sheet::read(theirs)?;
            sheet.copies = sheet.copies.max(other.copies);
            sheet.held |= other.held;
            // Of what this device does not know it takes one, and the same on both sides.
            sheet.rest = sheet.rest.max(other.rest);
            Some(sheet.bytes())
        })(),
        Some(Place::Part(..)) => (|| {
            let mut tally = Tally::read(ours)?;
            let other = Tally::read(theirs)?;
            tally.copies = tally.copies.max(other.copies);
            tally.held |= other.held;
            tally.rest = tally.rest.max(other.rest);
            for count in other.counts {
                let known = tally.of(count.device);
                known.made = known.made.max(count.made);
                known.bad = known.bad.max(count.bad);
            }
            for placed in other.placed {
                let known = tally.placed_of(placed.device);
                for (known, other) in [(&mut known.made, placed.made), (&mut known.bad, placed.bad)]
                {
                    known.resize(known.len().max(other.len()), 0);
                    let pairs = known.iter_mut().zip(other);
                    pairs.for_each(|(known, other)| *known = other.max(*known));
                }
            }
            for claim in other.claims {
                // One that has come out on the other side is taken back by its device,
                // which knows that it does not make it.
                if !tally
                    .claims
                    .iter()
                    .any(|c| c.is(claim.by.device, claim.token))
                {
                    tally.claims.push(claim);
                }
            }
            Some(tally.bytes()).filter(|bytes| bytes.len() <= LONGEST)
        })(),
        None => None,
    };
    Some(merged.unwrap_or_else(|| ours.to_vec()))
}
