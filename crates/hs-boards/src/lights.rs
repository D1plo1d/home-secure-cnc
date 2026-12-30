// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2019-2024  Kevin O'Connor <kevin@koconnor.net>
// Copyright (C) 2021-2022  Marc-Andre Denis <marcadenis@msn.com>
// Copyright (C) 2022  Ricardo Alcantara <ricardo@vulcanolabs.xyz>
//
// What these lights are told is as Klipper's klippy/extras has it (neopixel.py, dotstar.py,
// pca9533.py and pca9632.py, https://www.klipper3d.org), rewritten in Rust.

//! Lights whose colours a board tells them: many in a chain, by one wire or by two, or one behind
//! a chip on two wires.

use alloc::vec::Vec;
use hs_cnc::{Colour, Order};

/// Bytes of colours that are told at once.
const COLOURS: usize = 20;
/// How long an answer may take, in microseconds.
const CALL: u64 = 1_000_000;

/// How they are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shines {
    /// By one wire: `[neopixel]`.
    Wire,
    /// By two, a clock and what is said: `[dotstar]`.
    Dots,
    /// `[pca9533]`: off, a third, two thirds, or all.
    Pca9533,
    /// `[pca9632]`.
    Pca9632,
}

/// What is said to them next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tell {
    /// These of [`Lights::all`] for a chain on one wire, and to show them.
    Colours(usize, usize),
    Show,
    /// These, for those on two.
    Dots(usize, usize),
    /// A chip's number, and what it is to be.
    Chip([u8; 2]),
}

/// Lights that are told together.
pub(crate) struct Lights {
    /// Which of the machine's things they are.
    pub which: u8,
    pub oid: u32,
    how: Shines,
    /// In which order each wants its colours, or all alike.
    orders: Vec<Order>,
    /// What is said for all of them.
    pub all: Vec<u8>,
    /// Bytes from here on have not been told, and whether all have to be shown.
    told: usize,
    pub shown: bool,
    asked: Option<u64>,
    /// What a chip has been told of each of its numbers.
    knows: [Option<u8>; 7],
}

impl Lights {
    pub fn new(which: u8, oid: u32, how: Shines, count: usize, orders: Vec<Order>) -> Self {
        let each = |i: usize| {
            let order = orders.get(i).or(orders.first());
            order.map_or(3, |order| usize::from(order.1))
        };
        let mut all = match how {
            Shines::Wire => alloc::vec![0; (0..count).map(each).sum()],
            Shines::Dots => alloc::vec![0; (count + 2) * 4],
            _ => alloc::vec![0; 4],
        };
        if how == Shines::Dots {
            all[4..].chunks_mut(4).for_each(|light| light[0] = 0xff);
            all[(count + 1) * 4..].fill(0xff);
        }
        Self {
            which,
            oid,
            how,
            orders,
            all,
            told: 0,
            shown: false,
            asked: None,
            knows: [None; 7],
        }
    }

    /// How many bytes there are for a chain on one wire.
    pub fn size(&self) -> u32 {
        self.all.len() as u32
    }

    /// The board has started anew.
    pub fn forget(&mut self) {
        (self.told, self.shown, self.asked) = (0, false, None);
        self.knows = [None; 7];
    }

    /// Takes what one of them is told, or all.
    pub fn set(&mut self, told: &Colour) {
        let is_it = |i: usize| told.light == 0 || usize::from(told.light) == i + 1;
        match self.how {
            Shines::Wire => {
                let (mut i, mut from) = (0, 0);
                while from < self.all.len() {
                    let order = self.orders.get(i).or(self.orders.first());
                    let Some(Order(order, len)) = order else {
                        return;
                    };
                    let end = from + usize::from(*len);
                    if is_it(i)
                        && let Some(light) = self.all.get_mut(from..end)
                    {
                        for (to, part) in light.iter_mut().zip(order) {
                            *to = told.colour[usize::from(*part)];
                        }
                        self.told = self.told.min(from);
                    }
                    (i, from) = (i + 1, end);
                }
            }
            Shines::Dots => {
                let count = self.all.len() / 4 - 2;
                let lights = self.all[4..].chunks_mut(4).take(count);
                for (_, light) in lights.enumerate().filter(|(i, _)| is_it(*i)) {
                    let [red, green, blue, _] = told.colour;
                    light[1..].copy_from_slice(&[blue, green, red]);
                }
            }
            _ if is_it(0) => self.all.copy_from_slice(&told.colour),
            _ => {}
        }
        if told.shows {
            self.shown = false;
            if self.how == Shines::Dots {
                self.told = 0;
            }
        }
    }

    /// The numbers of a chip, and what each has to be.
    fn numbers(&self) -> [Option<[u8; 2]>; 7] {
        let mut out = [None; 7];
        match self.how {
            Shines::Pca9533 => {
                let part = |at: usize| match u16::from(self.all[at]) * 4 / 255 {
                    0 => 0,
                    1 => 2,
                    2 => 3,
                    _ => 1,
                };
                let all = part(3) << 6 | part(2) << 4 | part(1) << 2 | part(0);
                out[..3].copy_from_slice(&[Some([2, 85]), Some([4, 170]), Some([5, all])]);
            }
            Shines::Pca9632 => {
                let order = self.orders.first().map_or([0, 1, 2, 3], |order| order.0);
                let mut on = 0;
                for (i, part) in order.into_iter().enumerate() {
                    let is = self.all[usize::from(part)];
                    out[2 + i] = Some([2 + i as u8, is]);
                    on |= if is > 0 { 2 << (2 * i) } else { 0 };
                }
                (out[0], out[1], out[6]) = (Some([0, 0]), Some([1, 0x15]), Some([8, on]));
            }
            _ => {}
        }
        out
    }

    /// What to say now, if there is anything and nobody waits for an answer.
    pub fn next(&mut self, now: u64) -> Option<Tell> {
        if self.shown || self.asked.is_some_and(|at| now.saturating_sub(at) < CALL) {
            return None;
        }
        let from = self.told;
        let to = (from + COLOURS).min(self.all.len());
        match self.how {
            Shines::Wire => {
                self.told = to;
                if from < to {
                    return Some(Tell::Colours(from, to));
                }
                self.asked = Some(now);
                Some(Tell::Show)
            }
            Shines::Dots => {
                (self.told, self.shown) = (to, to == self.all.len());
                Some(Tell::Dots(from, to))
            }
            _ => {
                let numbers = self.numbers();
                let news = |(i, says): (usize, &Option<[u8; 2]>)| {
                    let says = (*says)?;
                    (self.knows[i] != Some(says[1])).then_some((i, says))
                };
                let Some((i, says)) = numbers.iter().enumerate().find_map(news) else {
                    self.shown = true;
                    return None;
                };
                self.knows[i] = Some(says[1]);
                Some(Tell::Chip(says))
            }
        }
    }

    /// A chain on one wire has shown its colours, or not.
    pub fn answers(&mut self, well: bool) {
        if self.asked.take().is_some() {
            self.shown = well;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRB: Order = Order([1, 0, 2, 3], 3);
    const GRBW: Order = Order([1, 0, 2, 3], 4);

    fn told(light: u16, colour: [u8; 4], shows: bool) -> Colour {
        Colour {
            thing: 0,
            light,
            colour,
            shows,
        }
    }

    fn all(lights: &mut Lights) -> Vec<Tell> {
        core::iter::from_fn(|| lights.next(0)).collect()
    }

    /// Those that want a fourth colour among others that do not.
    #[test]
    fn each_has_an_order_of_its_own() {
        let mut lights = Lights::new(0, 1, Shines::Wire, 3, alloc::vec![GRB, GRBW, GRB]);
        assert_eq!(lights.size(), 10);
        lights.set(&told(2, [1, 2, 3, 4], false));
        lights.set(&told(3, [5, 6, 7, 8], true));
        assert_eq!(lights.all, [0, 0, 0, 2, 1, 3, 4, 6, 5, 7]);
        assert_eq!(all(&mut lights), [Tell::Colours(0, 10), Tell::Show]);
        lights.answers(true);
        lights.set(&told(3, [0; 4], true));
        assert_eq!(all(&mut lights), [Tell::Colours(7, 10), Tell::Show]);
        // Nobody has heard it: again.
        lights.answers(false);
        assert_eq!(all(&mut lights), [Tell::Show]);
    }

    /// What Klipper's `dotstar.py` sends.
    #[test]
    fn dots_are_told_all_at_once() {
        let mut lights = Lights::new(0, 1, Shines::Dots, 4, Vec::new());
        assert_eq!(all(&mut lights), [Tell::Dots(0, 20), Tell::Dots(20, 24)]);
        lights.set(&told(4, [1, 2, 3, 9], false));
        assert_eq!(all(&mut lights), []);
        lights.set(&told(1, [255, 0, 7, 0], true));
        let wants = [
            0, 0, 0, 0, 255, 7, 0, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 3, 2, 1, 255, 255, 255,
            255,
        ];
        assert_eq!(lights.all, wants);
        assert_eq!(all(&mut lights).len(), 2);
    }

    /// And `pca9533.py` and `pca9632.py`.
    #[test]
    fn chips_are_told_what_is_new() {
        let mut lights = Lights::new(0, 1, Shines::Pca9533, 1, Vec::new());
        lights.set(&told(0, [255, 128, 64, 63], true));
        let wants = [[2, 85], [4, 170], [5, 0b00_10_11_01]].map(Tell::Chip);
        assert_eq!(all(&mut lights), wants);
        lights.set(&told(1, [0; 4], true));
        assert_eq!(all(&mut lights), [Tell::Chip([5, 0])]);

        let order = alloc::vec![Order([3, 0, 1, 2], 4)];
        let mut lights = Lights::new(0, 1, Shines::Pca9632, 1, order);
        lights.set(&told(1, [10, 0, 30, 40], true));
        let wants = [
            [0, 0],
            [1, 0x15],
            [2, 40],
            [3, 10],
            [4, 0],
            [5, 30],
            [8, 0b10_00_10_10],
        ];
        assert_eq!(all(&mut lights), wants.map(Tell::Chip));
        lights.set(&told(1, [10, 0, 31, 40], true));
        assert_eq!(all(&mut lights), [Tell::Chip([5, 31])]);
        lights.forget();
        assert_eq!(all(&mut lights).len(), 7);
    }
}
