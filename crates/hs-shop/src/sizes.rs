// SPDX-License-Identifier: AGPL-3.0-or-later

//! How many devices with machines each group has, so that it is known how many have not
//! answered when all are asked how they stand. (`Surveyed::sizes` in `proto/shop.proto`.)

use alloc::vec::Vec;

/// Groups that work together have the same upper six bits in their numbers.
const GROUPS: usize = 1 << 10;
/// The most devices of a group. What others remember of one is this much more.
const MOST: u8 = 16;

/// By the lower bits of a group's number: 0 if nothing is known, up to 16 what it says itself, and
/// 16 more than that what others remember.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sizes(Vec<u8>);

impl Sizes {
    fn learn(&mut self, group: usize, new: u8) {
        if new == 0 || new > 2 * MOST {
            return;
        }
        if self.0.len() <= group {
            self.0.resize(group + 1, 0);
        }
        let known = &mut self.0[group];
        // The group itself knows best.
        *known = match (*known, new) {
            (0, new) => new,
            (known, new) if (known > MOST) == (new > MOST) => known.max(new),
            (known, new) => known.min(new),
        };
    }

    /// What a group says of itself.
    pub(crate) fn says(&mut self, group: u16, devices: usize) {
        let devices = devices.min(MOST.into()) as u8;
        self.learn(usize::from(group) % GROUPS, devices);
    }

    /// What this device remembers of it.
    pub(crate) fn remember(&mut self, group: u16, devices: u8) {
        if devices > 0 {
            let devices = devices.min(MOST) + MOST;
            self.learn(usize::from(group) % GROUPS, devices);
        }
    }

    pub(crate) fn add(&mut self, other: &Self) {
        for (group, size) in other.0.iter().enumerate() {
            self.learn(group, *size);
        }
    }

    /// How many devices there are.
    pub(crate) fn sum(&self) -> u32 {
        let devices = |size: &u8| u32::from(if *size > MOST { *size - MOST } else { *size });
        self.0.iter().map(devices).sum()
    }

    /// Those of all groups up to the last one, or of a few, whatever is shorter.
    pub(crate) fn to_wire(&self) -> (Vec<u8>, Vec<u8>) {
        let known = || self.0.iter().enumerate().filter(|(_, size)| **size > 0);
        let all = (self.0.len() * 6).div_ceil(8);
        if known().count() * 2 < all {
            let few = known().flat_map(|(group, size)| {
                let both = group as u16 | u16::from(*size) << 10;
                both.to_le_bytes()
            });
            return (Vec::new(), few.collect());
        }
        let mut bytes = alloc::vec![0; all];
        for (group, size) in known() {
            let (at, shift) = (group * 6 / 8, group * 6 % 8);
            let both = u16::from(*size) << shift;
            bytes[at] |= both as u8;
            if let Some(next) = bytes.get_mut(at + 1) {
                *next |= (both >> 8) as u8;
            }
        }
        (bytes, Vec::new())
    }

    pub(crate) fn from_wire(all: &[u8], few: &[u8]) -> Self {
        let mut sizes = Self::default();
        for pair in few.as_chunks::<2>().0 {
            let both = u16::from_le_bytes(*pair);
            sizes.learn(usize::from(both) % GROUPS, (both >> 10) as u8);
        }
        for group in 0..(all.len() * 8 / 6).min(GROUPS) {
            let (at, shift) = (group * 6 / 8, group * 6 % 8);
            let next = all.get(at + 1).copied().unwrap_or(0);
            let both = u16::from_le_bytes([all[at], next]);
            sizes.learn(group, (both >> shift) as u8 & 63);
        }
        sizes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_come_back_as_they_were_and_fit_a_packet() {
        for (groups, step) in [(0, 1), (1, 1), (3, 200), (625, 1), (1024, 1), (300, 3)] {
            let mut sizes = Sizes::default();
            for k in 0..groups {
                let group = 5 << 10 | (k * step) as u16;
                match k % 3 {
                    0 => sizes.says(group, 16),
                    1 => sizes.remember(group, 16),
                    _ => sizes.says(group, k % 16 + 1),
                }
            }
            let (all, few) = sizes.to_wire();
            assert!(all.len() + few.len() <= 768);
            let back = Sizes::from_wire(&all, &few);
            assert_eq!(back.sum(), sizes.sum());
            assert_eq!(back, sizes);
        }
    }

    #[test]
    fn a_group_knows_best_how_large_it_is() {
        let (mut a, mut b) = (Sizes::default(), Sizes::default());
        a.remember(7, 16);
        a.remember(8, 12);
        b.says(7, 12);
        a.add(&b);
        assert_eq!(a.sum(), 24);
        b.remember(7, 16);
        assert_eq!(b.sum(), 12);
    }
}
