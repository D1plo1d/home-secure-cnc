// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018  Florian Heilmann <Florian.Heilmann@gmx.net>
//
// What it is told is as Klipper's klippy/extras/sx1509.py has it (https://www.klipper3d.org),
// rewritten in Rust.

//! A chip with sixteen more pins, told by two wires what they are to do: an SX1509.

/// The numbers of what each pin is on for a share of the time.
const ON: [u8; 16] = [
    0x2a, 0x2d, 0x30, 0x33, 0x36, 0x3b, 0x40, 0x45, 0x4a, 0x4d, 0x50, 0x53, 0x56, 0x5b, 0x5f, 0x65,
];
/// What it is told first: to begin anew, and to share out the time by a clock of its own.
const FIRST: [[u8; 2]; 4] = [[0x7d, 0x12], [0x7d, 0x34], [0x1e, 0x40], [0x1f, 0x10]];
/// Which way its pins go, how they are, what pulls them up and down, which do not listen, and which
/// are shared out.
const WORDS: [u8; 6] = [0x0e, 0x10, 0x06, 0x08, 0x00, 0x20];
/// Some of them, by their places there.
const WAY: usize = 0;
const IS: usize = 1;
const DEAF: usize = 4;
const SHARED: usize = 5;

/// How many things it is told one after the other.
const STEPS: usize = FIRST.len() + WORDS.len() + ON.len();

/// One of them.
#[derive(Debug)]
pub(crate) struct Expander {
    pub oid: u32,
    words: [u16; 6],
    on: [u8; 16],
    /// What it still has to be told, as bits.
    news: u32,
}

impl Expander {
    pub fn new(oid: u32) -> Self {
        Self {
            oid,
            words: [0xffff, 0, 0, 0, 0, 0],
            on: [0; 16],
            news: (1 << STEPS) - 1,
        }
    }

    /// It has a pin, off at first, which can be on for a share of the time if `shares`.
    pub fn add(&mut self, pin: u8, shares: bool, inverted: bool) {
        let bit = 1 << pin;
        self.words[WAY] &= !bit;
        if shares {
            self.words[DEAF] |= bit;
            self.words[SHARED] |= bit;
        }
        self.set(pin, 0.0, inverted);
    }

    /// The board has started anew: all again, with what it is to be now.
    pub fn forget(&mut self) {
        self.news = (1 << STEPS) - 1;
    }

    /// Has a pin be on for that share of the time, or on or off.
    pub fn set(&mut self, pin: u8, share: f32, inverted: bool) {
        let (at, bit) = (usize::from(pin), 1 << pin);
        if self.words[SHARED] & bit != 0 {
            let share = (255.0 * share) as u8;
            let on = if inverted { share } else { !share };
            if core::mem::replace(&mut self.on[at], on) != on {
                self.news |= 1 << (FIRST.len() + WORDS.len() + at);
            }
            return;
        }
        let before = self.words[IS];
        let high = (share >= 0.5) != inverted;
        self.words[IS] = before & !bit | if high { bit } else { 0 };
        if self.words[IS] != before {
            self.news |= 1 << (FIRST.len() + IS);
        }
    }

    /// What it is told next: how many of these bytes.
    pub fn next(&mut self) -> Option<([u8; 3], usize)> {
        let at = (self.news != 0).then(|| self.news.trailing_zeros() as usize)?;
        self.news &= !(1 << at);
        if let Some([a, b]) = FIRST.get(at) {
            return Some(([*a, *b, 0], 2));
        }
        let at = at - FIRST.len();
        if let Some(number) = WORDS.get(at) {
            let [high, low] = self.words[at].to_be_bytes();
            return Some(([*number, high, low], 3));
        }
        let at = at - WORDS.len();
        Some(([ON[at], self.on[at], 0], 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn all(chip: &mut Expander) -> Vec<Vec<u8>> {
        core::iter::from_fn(|| chip.next())
            .map(|(bytes, len)| bytes[..len].to_vec())
            .collect()
    }

    #[test]
    fn tells_what_klipper_does() {
        let mut chip = Expander::new(3);
        chip.add(2, false, false);
        chip.add(9, true, false);
        chip.add(10, true, true);
        chip.set(9, 0.5, false);
        chip.set(10, 0.5, true);
        let told = all(&mut chip);
        let first: [&[u8]; 10] = [
            &[0x7d, 0x12],
            &[0x7d, 0x34],
            &[0x1e, 0x40],
            &[0x1f, 0x10],
            &[0x0e, 0xf9, 0xfb],
            &[0x10, 0, 0],
            &[0x06, 0, 0],
            &[0x08, 0, 0],
            &[0x00, 0x06, 0],
            &[0x20, 0x06, 0],
        ];
        assert_eq!(told[..10], first);
        assert_eq!(told[10], [0x2a, 0]);
        assert_eq!(told[19], [0x4d, 128]);
        assert_eq!(told[20], [0x50, 127]);
        assert_eq!(told.len(), 26);
        // Then only what is new.
        chip.set(2, 1.0, false);
        chip.set(9, 0.5, false);
        chip.set(10, 1.0, true);
        assert_eq!(all(&mut chip), [&[0x10, 0, 4][..], &[0x50, 255]]);
        chip.forget();
        assert_eq!(all(&mut chip).len(), 26);
    }
}
