// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2021  Adrian Keet <arkeet@gmail.com>
//
// How pulses are counted, and what comes of that, is Klipper's klippy/extras/pulse_counter.py and fan.py
// (https://www.klipper3d.org), rewritten in Rust.

//! How fast fans turn that say so with a pulse or two each turn; and switches that say by their voltage whether they
//! are pressed.
//!
//! Two fans can share one pin. Another one says which of them it is for then, and they have turns.

use hs_cnc::UNKNOWN;

/// How often the pin is looked at, and how often what was counted is said, in seconds: Klipper's.
pub(crate) const POLLS: f32 = 0.0015;
pub(crate) const SAYS: f32 = 1.0;
/// What was heard longer ago counts for nothing, in microseconds.
const STALE: u64 = 7_000_000;

/// A pin that counts.
#[derive(Clone, Debug)]
pub(crate) struct Counter {
    pub oid: u32,
    /// What it calls its pin.
    pub pin: u32,
    /// Which fans it is for, and how many pulses each says a turn; with the level that the other pin is to have.
    pub fans: [Option<(u8, u8, bool)>; 2],
    /// That pin, if there is one.
    pub select: Option<u32>,
    /// It has been asked for.
    pub begun: bool,
    /// Whose turn it is, and how much was counted, and when, since it is.
    pub turn: usize,
    before: Option<(u32, u64)>,
    /// How many turns a minute each makes, and when that was heard.
    said: [Option<(f32, u64)>; 2],
}

impl Counter {
    pub fn new(oid: u32, pin: u32) -> Self {
        Self {
            oid,
            pin,
            fans: [None; 2],
            select: None,
            begun: false,
            turn: 0,
            before: None,
            said: [None; 2],
        }
    }

    pub fn forget(&mut self) {
        (self.begun, self.turn, self.before, self.said) = (false, 0, None, [None; 2]);
    }

    /// So much was counted at this tick of its clock, which makes so many a second. The level that the other pin is
    /// to have from now on, if that changes.
    pub fn hear(&mut self, now: u64, count: u32, clock: u64, speed: f32) -> Option<bool> {
        let (was, at) = self.before.replace((count, clock))?;
        let (_, pulses, _) = self.fans[self.turn]?;
        let seconds = clock.saturating_sub(at) as f32 / speed;
        let both = count.wrapping_sub(was) as f32;
        let turns = match seconds > 0.0 {
            true => both / seconds * 30.0 / f32::from(pulses),
            false => 0.0,
        };
        self.said[self.turn] = Some((turns, now));
        let other = 1 - self.turn;
        let (.., level) = self.fans[other]?;
        (self.turn, self.before) = (other, None);
        Some(level)
    }

    /// Of each fan how fast it turns, as `hs_cnc::Controller::set_turns` takes it.
    pub fn turns(&self, now: u64) -> impl Iterator<Item = (usize, u16)> {
        self.fans
            .iter()
            .zip(&self.said)
            .filter_map(move |(fan, said)| {
                let (fan, ..) = (*fan)?;
                let said = said.filter(|(_, at)| now.saturating_sub(*at) < STALE);
                Some((
                    usize::from(fan),
                    said.map_or(UNKNOWN, |(turns, _)| 1 + turns as u16),
                ))
            })
    }
}

/// A switch that says it by its voltage.
#[derive(Clone, Debug)]
pub(crate) struct Level {
    /// Which it is: `hs_cnc::SWITCHES`. What comes after those measures how thick filament is.
    pub at: u8,
    pub oid: u32,
    /// Between which shares of the supply it is pressed.
    pub range: [f32; 2],
    pub begun: bool,
    /// Whether it is, and since when, and when that was heard last.
    pub is: Option<(bool, u64, u64)>,
    pub share: f32,
}

impl Level {
    pub fn hear(&mut self, now: u64, share: f32) {
        let [low, high] = self.range;
        let pressed = (low..=high).contains(&share);
        let since = match self.is {
            Some((was, since, _)) if was == pressed => since,
            _ => now,
        };
        self.is = Some((pressed, since, now));
        self.share = share;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn two_fans_on_one_pin_have_turns() {
        let mut it = Counter::new(3, 74);
        it.fans = [Some((0, 2, true)), Some((1, 2, false))];
        let turns = |it: &Counter, now| it.turns(now).collect::<Vec<_>>();
        assert_eq!(turns(&it, 0), [(0, UNKNOWN), (1, UNKNOWN)]);
        // The first makes a hundred turns a second, the other none.
        let (mut count, mut now, mut levels) = (0u32, 0, Vec::new());
        for i in 1..=8u64 {
            now = i * 1_000_000;
            if it.turn == 0 {
                count += 400;
            }
            levels.push(it.hear(now, count, i * 64_000_000, 64e6));
        }
        assert_eq!(levels[..4], [None, Some(false), None, Some(true)]);
        assert_eq!(turns(&it, now), [(0, 6001), (1, 1)]);
        assert_eq!(turns(&it, now + STALE), [(0, UNKNOWN), (1, UNKNOWN)]);
    }
}
