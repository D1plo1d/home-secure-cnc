// SPDX-License-Identifier: AGPL-3.0-or-later

//! The same pictures for a display that hangs on a printer's own mainboard. There is no room on the way to that for all of the
//! pixels, so it is told of rectangles of one colour, and of letters by how much of each pixel is ink: what the Klipper of
//! github.com/hyiger/coreone-indx-klipper takes for Prusa's display (`src/stm32/display_dma.c` there).

use crate::scene::{BAND, Colour, Scene, colour};
use alloc::vec;
use alloc::vec::Vec;
use hs_boards::Stroke;

/// As many pixels as one byte says something of.
const RUN: u8 = 16;
/// Less than this many pixels across a rectangle of its own is not worth it.
const LEAST: usize = 24;
/// How far a colour may be from the one that it would be, of 255.
const NEAR: i32 = 9;

/// As it is told.
fn parts(Colour(r, g, b): Colour) -> [u8; 3] {
    [r, g, b]
}

/// How much of the ink is in a colour between two, from 0 to 15, if it is between them; and how far off that is.
fn between(ground: Colour, ink: Colour, is: Colour) -> Option<(u8, i32)> {
    let [from, to, is] = [ground, ink, is].map(|colour| parts(colour).map(i32::from));
    let way: [i32; 3] = core::array::from_fn(|i| to[i] - from[i]);
    let far: i32 = way.iter().map(|w| w * w).sum();
    let along: i32 = (0..3).map(|i| way[i] * (is[i] - from[i])).sum();
    let level = ((15 * along + far / 2) / far.max(1)).clamp(0, 15);
    let off: [i32; 3] = core::array::from_fn(|i| (from[i] + way[i] * level / 15 - is[i]).abs());
    let fits = off.iter().all(|off| *off <= NEAR);
    fits.then_some((level as u8, off.iter().sum()))
}

impl Scene {
    /// What to draw for the band with this number.
    pub fn strokes(&self, band: usize) -> Vec<Stroke> {
        let (wide, _) = self.size.pixels();
        let (top, mut rows) = (band * BAND, vec![colour::GROUND; wide * BAND]);
        for (i, row) in rows.chunks_exact_mut(wide).enumerate() {
            self.row((top + i) as i32, row);
        }
        // Whatever is there is one of these colours, or between two.
        let mut colours = vec![colour::GROUND];
        for item in &self.items {
            let is_here = item.at.y < (top + BAND) as i32 && item.at.y + item.at.h > top as i32;
            for colour in item.colours() {
                if is_here && !colours.contains(&colour) {
                    colours.push(colour);
                }
            }
        }
        let column = |x: usize| (0..BAND).map(move |y| y * wide + x);
        // How many columns from this one on are all of its colour.
        let plain = |x: usize| {
            let first = rows[x];
            let is_it = |x: &usize| column(*x).all(|i| rows[i] == first);
            (x..wide).take_while(is_it).count()
        };
        let (mut out, mut x) = (Vec::new(), 0);
        while x < wide {
            let run = plain(x);
            if run >= LEAST || x + run == wide {
                let at = [x, top, run, BAND].map(|v| v as u16);
                out.push(Stroke {
                    at,
                    ground: parts(rows[x]),
                    ink: None,
                });
                x += run;
                continue;
            }
            // Two colours that all is between, as far as that goes.
            let mut pairs = Vec::new();
            for (i, ground) in colours.iter().enumerate() {
                pairs.extend(colours[i + 1..].iter().map(|ink| (*ground, *ink)));
            }
            let mut end = x;
            while end < wide {
                if end > x && (plain(end) >= LEAST) {
                    break;
                }
                let fits = |(ground, ink): &(Colour, Colour)| {
                    // What is all of one colour has to be that one, or one sees where a stroke ends.
                    let most = |i: usize| match colours.contains(&rows[i]) {
                        true => 3,
                        false => i32::MAX,
                    };
                    let fits = |i: usize| {
                        between(*ground, *ink, rows[i]).is_some_and(|(_, off)| off <= most(i))
                    };
                    column(end).all(fits)
                };
                let left: Vec<_> = pairs.iter().copied().filter(fits).collect();
                if left.is_empty() {
                    break;
                }
                (pairs, end) = (left, end + 1);
            }
            // Of those the one that is closest, or a button would not be all of one colour.
            let off = |(ground, ink): &(Colour, Colour)| -> i32 {
                let all = (x..end).flat_map(column);
                all.filter_map(|i| Some(between(*ground, *ink, rows[i])?.1))
                    .sum()
            };
            let best = pairs.iter().copied().min_by_key(off);
            let Some((ground, ink)) = best.filter(|_| end > x) else {
                // Three colours in one column of four pixels, as where something round lies on something else: each its own.
                for y in 0..BAND {
                    let at = [x, top + y, 1, 1].map(|v| v as u16);
                    let ground = parts(rows[y * wide + x]);
                    out.push(Stroke {
                        at,
                        ground,
                        ink: None,
                    });
                }
                x += 1;
                continue;
            };
            let mut bytes: Vec<u8> = Vec::new();
            for y in 0..BAND {
                for is in &rows[y * wide + x..y * wide + end] {
                    let level = between(ground, ink, *is).map_or(0, |(level, _)| level);
                    match bytes.last_mut() {
                        Some(last) if *last >> 4 == level && *last & 15 < RUN - 1 => *last += 1,
                        _ => bytes.push(level << 4),
                    }
                }
            }
            let at = [x, top, end - x, BAND].map(|v| v as u16);
            out.push(Stroke {
                at,
                ground: parts(ground),
                ink: Some((parts(ink), bytes)),
            });
            x = end;
        }
        out
    }
}

/// Puts rectangles of one colour that lie on each other together. What is drawn first stays first.
pub fn joined(all: Vec<Stroke>) -> Vec<Stroke> {
    let mut out: Vec<Stroke> = Vec::with_capacity(all.len());
    for stroke in all {
        let [x, y, w, h] = stroke.at;
        let is_below = |before: &&mut Stroke| {
            let [a, b, c, d] = before.at;
            let same = before.ink.is_none() && before.ground == stroke.ground;
            same && (a, c) == (x, w) && b + d == y
        };
        // Within the band before this one.
        let before = out.iter_mut().rev().take(40).find(is_below);
        match before.filter(|_| stroke.ink.is_none()) {
            Some(before) => before.at[3] += h,
            None => out.push(stroke),
        }
    }
    out
}
