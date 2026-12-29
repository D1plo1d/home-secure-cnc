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
use crate::queue::{HERE, Key, Member, SETS, Shared, Which, add_to, next_set, spread};
use crate::wire;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use hs_wire::{self as w, Message};

/// In how many lots a part is given out at once, and how many more there may be for a copy that is
/// left over then: a record has room for no more.
const LOTS: usize = 8;
const SPARE_LOTS: usize = 6;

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
const LONGEST: usize = 2048;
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
    /// Only this much of it is the group's to make, for another group.
    pub(crate) origin: Option<Origin>,
    /// When it was added, in seconds since 1970, or 0.
    pub(crate) added: u32,
    /// What a newer device has said of it.
    pub(crate) rest: Vec<u8>,
}

/// Some of one part, that this group makes for another: `docs/fleet.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    /// The other group.
    pub group: u16,
    /// What of it: its package, and which of the parts.
    pub(crate) of: (Key, u32),
    /// The other group has it in its records that this one makes it. Before that nothing is
    /// begun.
    pub settled: bool,
    /// Since when.
    pub(crate) since: Version,
    /// Of all that are to be made of the part, in the order of the package's copies, which one
    /// is the first of these, if that matters.
    pub(crate) first: Option<u16>,
    /// How many of the part each of the package's copies has.
    pub(crate) each: u16,
    /// How many copies there are.
    pub(crate) copies: u16,
    /// The package that somebody added, whichever groups this has come through.
    pub job: Key,
}

impl Origin {
    fn to_wire(self) -> w::Origin {
        w::Origin {
            group: self.group.into(),
            of: Some(wire::from_part(self.of)),
            settled: self.settled,
            term: self.since.0,
            count: self.since.1,
            first: wire::from_first(self.first),
            each: self.each.into(),
            copies: self.copies.into(),
            job: Some(wire::from_key(self.job)),
        }
    }

    fn from_wire(from: &w::Origin) -> Option<Self> {
        let of = wire::part(from.of.as_ref()?)?;
        Some(Self {
            job: from.job.as_ref().map_or(Some(of.0), wire::key)?,
            group: from.group.try_into().ok()?,
            of,
            settled: from.settled,
            since: (from.term, from.count),
            first: wire::first(from.first),
            each: wire::u16_of(from.each),
            copies: wire::u16_of(from.copies),
        })
    }

    /// The same as long as nobody has said yes.
    pub(crate) fn unsettled(self) -> Self {
        Self {
            settled: false,
            ..self
        }
    }

    /// Which of the other group's copies one is for, counted from 0, and of how many: `set`
    /// counts those that this group makes.
    pub(crate) fn place(&self, set: u16) -> Option<(u16, u16)> {
        let at = self.first?.checked_add(set)?;
        Some((at / self.each.max(1), self.copies))
    }
}

impl Sheet {
    pub(crate) fn to_wire(&self) -> w::Sheet {
        w::Sheet {
            rank: self.rank,
            copies: self.copies.into(),
            held: self.held,
            list: self.list.into(),
            origin: self.origin.map(Origin::to_wire),
            added: self.added,
        }
    }

    pub(crate) fn from_wire(sheet: &w::Sheet) -> Option<Self> {
        Some(Self {
            origin: match &sheet.origin {
                None => None,
                Some(origin) => Some(Origin::from_wire(origin)?),
            },
            added: sheet.added,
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

/// Some of a part that another group makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lot {
    pub(crate) group: u16,
    pub(crate) token: u64,
    pub(crate) count: u16,
    pub(crate) made: u16,
    /// Lots of a part are numbered as they are given.
    no: u32,
    /// See [`Origin::first`].
    pub(crate) first: Option<u16>,
}

impl Lot {
    /// Which of the package's copies those from the `from`th to before the `to`th are for, as
    /// far as that is known.
    fn sets(&self, from: u16, to: u16, each: u16) -> impl Iterator<Item = u16> + use<> {
        let first = self.first;
        let sets = (from..to).map_while(move |i| Some(first?.checked_add(i)? / each.max(1)));
        sets.take_while(|set| *set < SETS)
    }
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
    /// What other groups make.
    pub(crate) lots: Vec<Lot>,
    /// How many those have made whose lots are over, and for which of the package's copies.
    outside: u16,
    outside_sets: Vec<u16>,
    next_lot: u32,
    /// What a newer device has said of it.
    rest: Vec<u8>,
}

impl Tally {
    /// Of a part of another group's of which this one makes so many, or none.
    pub(crate) fn for_others(self, some: bool) -> Self {
        let wish = self.wish;
        Self::new(some.into(), false, wish, (HERE, 0, &[]), Vec::new())
    }

    /// How many are other groups' to make, still.
    pub(crate) fn away(&self) -> u16 {
        let lots = self.lots.iter().map(|lot| lot.count - lot.made);
        lots.fold(0, u16::saturating_add)
    }

    /// Whether another lot may be given.
    pub(crate) fn has_room_for_lot(&self) -> bool {
        self.room_for_lots() > 0
    }

    /// How many more lots may be given.
    pub(crate) fn room_for_lots(&self) -> usize {
        let room = LONGEST.saturating_sub(self.bytes().len()) / 48;
        let lots = LOTS.saturating_sub(self.lots.len());
        // What is left over, or has come back from one that failed, goes out in a lot of its own.
        let more = usize::from(self.lots.len() < LOTS + SPARE_LOTS);
        lots.max(more).min(room)
    }

    /// How many of this group's nobody has begun, and may, wherever: `copies` of the package.
    pub(crate) fn left(&self, copies: u16) -> u32 {
        // What cannot be given waits for a machine here.
        if self.held || !self.has_room_for_lot() {
            return 0;
        }
        let all = u32::from(self.copies) * u32::from(copies);
        let taken = u32::from(self.made()) + self.claims.len() as u32 + u32::from(self.away());
        all.saturating_sub(taken)
    }

    /// Which one the first of a lot would be, if that matters, and how many there can be in
    /// it that are for the copies from that one on without a gap.
    fn lot_place(&self, copies: u16, count: u16) -> (Option<u16>, u16) {
        let each = self.copies;
        let there = spread(&self.sets(), self.made(), each, copies);
        let taking = self.taking(copies);
        let coming = |set: u16| taking.iter().filter(|taken| **taken == set).count() as u16;
        let set = next_set(&there, &taking, each, copies);
        if set >= SETS || copies > SETS {
            return (None, count);
        }
        let has = |set: u16| there[usize::from(set)] + coming(set);
        let begun = has(set);
        let mut room = each.saturating_sub(begun);
        for set in set + 1..copies {
            if room >= count || has(set) > 0 {
                break;
            }
            room = room.saturating_add(each);
        }
        let first = set.checked_mul(each).and_then(|at| at.checked_add(begun));
        (first, count.min(room))
    }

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
            lots: Vec::new(),
            outside: 0,
            outside_sets: Vec::new(),
            next_lot: 0,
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
        let mut outside = self.outside_sets.clone();
        for lot in &self.lots {
            lot.sets(0, lot.made, self.copies)
                .for_each(|set| add_to(&mut outside, set, 1));
        }
        let long = self.placed.iter().map(|placed| placed.made.len());
        let long = long.chain([outside.len()]).max();
        let sum = |of: fn(&Placed) -> &Vec<u16>, k: usize| {
            let counts = self.placed.iter().filter_map(|placed| of(placed).get(k));
            counts.copied().fold(0, u16::saturating_add)
        };
        (0..long.unwrap_or(0))
            .map(|k| {
                let made = sum(|placed| &placed.made, k);
                let made = made.saturating_add(outside.get(k).copied().unwrap_or(0));
                made.saturating_sub(sum(|placed| &placed.bad, k))
            })
            .collect()
    }

    /// Which of so many copies of the package each claim is for, and what other groups make,
    /// as far as that matters.
    pub(crate) fn taking(&self, packages: u16) -> Vec<u16> {
        let sets = |lot: &Lot| lot.sets(lot.made, lot.count, self.copies);
        let mut taking: Vec<u16> = self.lots.iter().flat_map(sets).collect();
        taking.extend(self.claims.iter().filter_map(|claim| claim.set));
        let unknown = self.claims.iter().filter(|claim| claim.set.is_none());
        let unknown = unknown.count();
        if unknown > 0 {
            let there = spread(&self.sets(), self.made(), self.copies, packages);
            for _ in 0..unknown {
                taking.push(next_set(&there, &taking, self.copies, packages));
            }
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
        let lots = self.lots.iter().map(|lot| lot.made);
        let outside = lots.fold(self.outside, u16::saturating_add);
        let made = sum(|count| count.made).saturating_add(outside);
        made.saturating_sub(sum(|count| count.bad))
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
                each: wire::all(tally.each, wire::material)?,
                by_hand: tally.changed_by_hand,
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
            lots: wire::all(tally.lots, |lot| {
                let count = wire::u16_of(lot.count);
                Some(Lot {
                    group: lot.group.try_into().ok()?,
                    token: lot.token,
                    count,
                    made: wire::u16_of(lot.made).min(count),
                    no: lot.number,
                    first: wire::first(lot.first),
                })
            })?,
            outside: wire::u16_of(tally.outside),
            outside_sets: wire::counts(&tally.outside_sets),
            next_lot: tally.next_lot,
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
        let lots = self.lots.iter().map(|lot| w::Lot {
            group: lot.group.into(),
            token: lot.token,
            count: lot.count.into(),
            made: lot.made.into(),
            number: lot.no,
            first: wire::from_first(lot.first),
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
            each: wish.each,
            changed_by_hand: wish.by_hand,
            lots: lots.collect(),
            outside: self.outside.into(),
            outside_sets: wire::from_counts(&self.outside_sets),
            next_lot: self.next_lot,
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
                let taken = usize::from(self.made()) + self.claims.len() + usize::from(self.away());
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
            What::Lend(token, group, count) => {
                if self.lots.iter().any(|lot| lot.token == *token) {
                    return Ok(None);
                }
                let all = usize::from(self.copies) * usize::from(whole.0);
                let taken = usize::from(self.made()) + self.claims.len() + usize::from(self.away());
                let left = all.saturating_sub(taken).min(u16::MAX.into()) as u16;
                if self.held || whole.1 || left == 0 || self.lots.len() >= LOTS + SPARE_LOTS {
                    return Err(());
                }
                let (first, count) = self.lot_place(whole.0, left.min(*count));
                if count == 0 {
                    return Err(());
                }
                new.lots.push(Lot {
                    group: *group,
                    token: *token,
                    count,
                    made: 0,
                    no: self.next_lot,
                    first,
                });
                new.next_lot = self.next_lot.wrapping_add(1);
            }
            What::Lent(token, made, over) => {
                let Some(at) = self.lots.iter().position(|lot| lot.token == *token) else {
                    return Ok(None);
                };
                let lot = &mut new.lots[at];
                lot.made = lot.made.max(*made).min(lot.count);
                if *over {
                    let lot = new.lots.remove(at);
                    new.outside = self.outside.saturating_add(lot.made);
                    let sets = lot.sets(0, lot.made, self.copies);
                    sets.for_each(|set| add_to(&mut new.outside_sets, set, 1));
                }
            }
            What::TakeBack(tokens) => {
                for token in tokens {
                    let there = new.lots.iter().find(|lot| lot.token == *token);
                    let Some(lot) = there.copied() else { continue };
                    new.lots.retain(|lot| lot.token != *token);
                    new.outside = new.outside.saturating_add(lot.made);
                    let sets = lot.sets(0, lot.made, self.copies);
                    sets.for_each(|set| add_to(&mut new.outside_sets, set, 1));
                }
            }
            What::Rank(_) | What::Remove | What::Drop | What::Settle { .. } => {}
        }
        if new.bytes().len() > LONGEST {
            // Which one each is for matters less than that it is counted.
            new.placed.clear();
            new.outside_sets.clear();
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
    /// A lot with that token for another group, of so many at most.
    Lend(u64, u16, u16),
    /// Of a lot so many are made, and whether that is all that will come of it.
    Lent(u64, u16, bool),
    /// What other groups were to make in these lots is this group's again.
    TakeBack(Vec<u64>),
    /// Take it out, unless it is settled meanwhile: see [`Origin::settled`].
    Drop,
    /// The other group says that this package, which is of theirs, is this one's to make.
    Settle {
        /// Since when that has been so.
        since: Version,
        /// How many.
        count: u16,
        /// [`Origin::first`], [`Origin::each`] and [`Origin::copies`], if that matters.
        place: Option<(u16, u16, u16)>,
    },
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

    /// Since when a package's record is as it is.
    pub(crate) fn version(&self, key: Key) -> Option<Version> {
        self.packages.get(&key).map(|(version, _)| *version)
    }

    /// Whose a package is by the group's records, if it is another group's.
    pub(crate) fn origin(&self, key: Key) -> Option<Origin> {
        self.packages.get(&key)?.1.origin
    }

    /// Since when a part's record is as it is, if it has one.
    pub(crate) fn since(&self, key: Key, at: u16) -> Option<Version> {
        self.parts.get(&(key, at)).map(|(version, _)| *version)
    }

    /// A part as it will be once everything that is to be done is, but for what
    /// this device would like to make.
    pub(crate) fn part(&self, me: Member, key: Key, at: u16) -> Option<Tally> {
        let mut tally = self.known(key, at)?.clone();
        for todo in self.todo.iter().filter(|t| {
            t.place == Place::Part(key, at) && !matches!(t.what, What::Claim(_) | What::Lend(..))
        }) {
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
    /// Whether another group has a lot now.
    Lent(u64, bool),
    Other,
}

impl Settled {
    fn of(todo: &Todo, done: bool) -> Self {
        match &todo.what {
            What::Claim(claim) => Self::Claim(claim.token, done),
            What::End(..) => Self::End,
            What::Lend(token, ..) => Self::Lent(*token, done),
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
        What::Drop => return sheet.origin.is_some_and(|origin| origin.settled),
        What::Settle {
            since,
            count,
            place,
        } => {
            if let Some(origin) = &mut sheet.origin {
                (origin.settled, origin.since) = (true, *since);
                if let Some((first, each, copies)) = *place {
                    (origin.first, origin.each, origin.copies) = (Some(first), each, copies);
                }
                sheet.copies = sheet.copies.min(*count);
            }
        }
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
            // One that the other side knew and has no more is over, or taken back.
            let (ours, theirs) = (tally.next_lot, other.next_lot);
            let has = |lots: &[Lot], token| lots.iter().any(|lot: &Lot| lot.token == token);
            let kept = |lot: &Lot| lot.no >= theirs || has(&other.lots, lot.token);
            tally.lots.retain(kept);
            for lot in other.lots {
                match tally.lots.iter_mut().find(|l| l.token == lot.token) {
                    Some(known) => known.made = known.made.max(lot.made),
                    None if lot.no >= ours => tally.lots.push(lot),
                    None => {}
                }
            }
            tally.next_lot = ours.max(theirs);
            tally.outside = tally.outside.max(other.outside);
            let long = tally.outside_sets.len().max(other.outside_sets.len());
            tally.outside_sets.resize(long, 0);
            let pairs = tally.outside_sets.iter_mut().zip(other.outside_sets);
            pairs.for_each(|(known, other)| *known = other.max(*known));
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
