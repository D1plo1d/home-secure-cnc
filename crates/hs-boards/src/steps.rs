// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2025  Kevin O'Connor <kevin@koconnor.net>
//
// Steps are put into few words as Klipper's klippy/chelper/stepcompress.c does it
// (https://www.klipper3d.org), rewritten in Rust.

use alloc::vec::Vec;

/// The most steps that are put together: those of five milliseconds of the fastest that an
/// extruder's motor is asked to go.
const MOST: usize = 1000;
/// Words that are looked at together.
const SOME: usize = 8;
/// Ticks between two steps after which the board is told where to count from. What is reckoned
/// here fits 32 bits up to there.
const FAR: u64 = 1 << 24;

/// What a board is told of steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Say {
    /// Whether the direction's pin is high from the next step on.
    Dir(bool),
    /// Count from this moment.
    From(u32),
    /// So many steps, the first so many ticks after the last, and each time so many more.
    Steps { interval: u32, count: u16, add: i16 },
}

/// Finds the steps in pulses and puts them into words for the board.
pub struct Steps {
    /// See [`Self::new`].
    pub error: u8,
    /// The steps that have not been said yet, in ticks from the start of the first piece that had
    /// one.
    held: Vec<i32>,
    len: usize,
    /// When the first of them is, in microseconds from there.
    began: usize,
    /// What the board's clock says at the start of that piece, and how many there were since.
    clock: u64,
    pieces: u8,
    /// How the pins were at the end of the last piece.
    step: bool,
    /// The direction that the board knows.
    dir: Option<bool>,
    /// When its last step was, by its clock.
    last: Option<u64>,
}

/// What is being read: how many microseconds it is of, the board's clock at its beginning and how fast
/// that is, how far its beginning is from that of the first piece, and what was said.
struct Piece {
    slots: usize,
    clock: u64,
    speed: u32,
    from: usize,
    said: usize,
}

/// The times that a step may be at, in ticks from the last.
struct Times<'a> {
    held: &'a [i32],
    /// The clock at the start of the piece less that at the last step, and how much too early
    /// one may be.
    start: i32,
    error: i32,
}

impl Times<'_> {
    fn at(&self, i: usize) -> i32 {
        self.start + self.held[i]
    }

    fn range(&self, i: usize) -> (i32, i32) {
        let at = self.at(i);
        let before = if i > 0 { self.at(i - 1) } else { 0 };
        (at - ((at - before) / 2).min(self.error), at)
    }
}

fn up(n: i32, d: i32) -> i32 {
    if n >= 0 { (n + d - 1) / d } else { n / d }
}

fn down(n: i32, d: i32) -> i32 {
    if n >= 0 { n / d } else { (n - d + 1) / d }
}

/// The longest run of steps from the first on that one word can say.
fn run(times: &Times<'_>) -> (i32, i32, i32) {
    let len = times.held.len() as i32;
    let (mut least, mut most) = times.range(0);
    let (mut add, mut add_min, mut add_max) = (0i32, -0x8000i32, 0x7fffi32);
    let mut best = (0, 1, 1);
    let mut best_reach = i32::MIN;
    let mut even = (0, 0);
    loop {
        // As far as it gets with this `add`.
        let (mut low, mut high) = (least, most);
        let mut interval = high;
        let mut next = 1;
        let (reaches, goal);
        loop {
            next += 1;
            if next > len {
                return (interval, next - 1, add);
            }
            let (from, to) = times.range(next as usize - 1);
            let c = add * (next * (next - 1) / 2);
            if low * next < from - c {
                low = up(from - c, next);
            }
            if high * next > to - c {
                high = down(to - c, next);
            }
            if low > high {
                (reaches, goal) = (c + interval * next, (from, to));
                break;
            }
            interval = high;
        }
        let count = next - 1;
        let reach = add * (count * (count - 1) / 2) + interval * count;
        if reach > best_reach || (reach == best_reach && interval > best.0) {
            (best, best_reach) = ((interval, count, add), reach);
            if add == 0 {
                even = (interval, count);
            }
        }
        // Would more or less get further?
        if reaches < goal.0 {
            add_min = add + 1;
            most = high;
        } else {
            add_max = add - 1;
            least = low;
        }
        if count > 1 {
            let off = times.error * 11 / (count * count);
            add_min = add_min.max(add - off);
            add_max = add_max.min(add + off);
        }
        let factor = next * (next - 1) / 2;
        let c = most * next;
        if i64::from(add_min) * i64::from(factor) < i64::from(goal.0 - c) {
            add_min = up(goal.0 - c, factor);
        }
        let c = least * next;
        if i64::from(add_max) * i64::from(factor) > i64::from(goal.1 - c) {
            add_max = down(goal.1 - c, factor);
        }
        if add_min > add_max {
            break;
        }
        add = add_max - (add_max - add_min) / 4;
    }
    if even.1 + even.1 / 16 >= best.1 {
        return (even.0, even.1, 0);
    }
    best
}

impl Steps {
    /// A step may come so many microseconds too early: with three of them nobody can tell, as
    /// pulses are a microsecond apart at best. With more there are fewer words.
    pub fn new(error: u8) -> Self {
        Self {
            error,
            held: alloc::vec![0; MOST],
            len: 0,
            began: 0,
            clock: 0,
            pieces: 0,
            step: false,
            dir: None,
            last: None,
        }
    }

    /// Begins again: the board's motor is at rest, and may have forgotten all that it was told.
    pub fn begin(&mut self) {
        (self.len, self.pieces, self.step) = (0, 0, false);
        (self.dir, self.last) = (None, None);
    }

    /// Says what is still held, and begins again.
    pub fn end(&mut self, speed: u32, say: &mut impl FnMut(Say)) {
        if self.len > 0 {
            self.flush(speed, say);
        }
        self.begin();
    }

    /// Reads a piece of pulses, a word a microsecond, of which the first is at `clock` by the
    /// board's clock, which makes `speed` ticks in a microsecond, 2^-16 of one at a time.
    /// Says what the board has to be told, for so many pieces at once: the more there are the
    /// fewer words it takes. Returns how many microseconds before the end of this piece the
    /// first step was that it has said. `None` if there are more steps than anything makes.
    pub fn read(
        &mut self,
        words: &[u16],
        [step, dir]: [u16; 2],
        time: (u64, u32),
        together: u8,
        say: &mut impl FnMut(Say),
    ) -> Option<usize> {
        let mut piece = self.piece(words.len(), time);
        // Most have no step in them, and that is quick to see for several at once.
        for (n, some) in words.chunks(SOME).enumerate() {
            if some.iter().fold(0, |all, word| all | word) & step == 0 {
                self.step = false;
                continue;
            }
            for (i, word) in (SOME * n..).zip(some) {
                let high = word & step != 0;
                if high && !self.step {
                    self.add(&mut piece, (i, word & dir != 0), say)?;
                }
                self.step = high;
            }
        }
        Some(self.close(piece, together, say))
    }

    /// The same with only the steps of one piece of so many microseconds: when each is, and whether
    /// the direction's pin is high.
    pub fn read_made(
        &mut self,
        steps: impl Iterator<Item = (usize, bool)>,
        slots: usize,
        time: (u64, u32),
        together: u8,
        say: &mut impl FnMut(Say),
    ) -> Option<usize> {
        let mut piece = self.piece(slots, time);
        for step in steps {
            self.add(&mut piece, step, say)?;
        }
        Some(self.close(piece, together, say))
    }

    fn piece(&self, slots: usize, (clock, speed): (u64, u32)) -> Piece {
        Piece {
            slots,
            clock,
            speed,
            from: usize::from(self.pieces) * slots,
            said: 0,
        }
    }

    fn add(
        &mut self,
        piece: &mut Piece,
        (i, way): (usize, bool),
        say: &mut impl FnMut(Say),
    ) -> Option<()> {
        if self.len == 0 && self.pieces == 0 {
            (self.clock, piece.from) = (piece.clock, 0);
        }
        if self.dir != Some(way) {
            if self.len > 0 {
                piece.said = piece.said.max(piece.from + piece.slots - self.began);
            }
            self.flush(piece.speed, say);
            say(Say::Dir(way));
            self.dir = Some(way);
        }
        if self.len == 0 {
            self.began = piece.from + i;
        }
        let ticks = ((piece.from + i) as u64 * u64::from(piece.speed)) >> 16;
        *self.held.get_mut(self.len)? = ticks as i32;
        self.len += 1;
        Some(())
    }

    fn close(&mut self, mut piece: Piece, together: u8, say: &mut impl FnMut(Say)) -> usize {
        if self.len > 0 || self.pieces > 0 {
            self.pieces += 1;
        }
        if self.pieces >= together {
            if self.len > 0 {
                piece.said = piece.said.max(piece.from + piece.slots - self.began);
            }
            self.flush(piece.speed, say);
            self.pieces = 0;
        }
        piece.said
    }

    fn flush(&mut self, speed: u32, say: &mut impl FnMut(Say)) {
        let clock = self.clock;
        let speed = i64::from(speed);
        let mut from = 0;
        while from < self.len {
            let first = clock.wrapping_add_signed(i64::from(self.held[from]));
            // What is known of its clock may have changed a little since the last.
            let last = match self.last {
                Some(last) if first < last + FAR => last,
                _ => {
                    let last = first.saturating_sub((100 * speed as u64) >> 16);
                    say(Say::From(last as u32));
                    last
                }
            };
            let times = Times {
                held: &self.held[from..self.len],
                // Less than `FAR`, or a little less than nothing.
                start: clock.wrapping_sub(last) as i32,
                error: ((i64::from(self.error) * speed) >> 16) as i32,
            };
            let (interval, count, add) = match times.at(0) {
                // Before the last, which only a clock that was put right does.
                ..=0 => (1, 1, 0),
                _ => run(&times),
            };
            say(Say::Steps {
                interval: interval as u32,
                count: count as u16,
                add: add as i16,
            });
            let passed = interval * count + add * (count * (count - 1) / 2);
            self.last = Some(last + passed as u64);
            from += count as usize;
        }
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// Steps of all kinds are where they were, but for the three microseconds.
    #[test]
    fn steps_stay_where_they_are() {
        let mut seed = 7u32;
        let mut random = |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        let mut steps = Steps::new(3);
        let speed = (64.0 * 1.000_07 * 65536.0) as u32;
        let (mut clock, mut dir) = (5_000_000_000u64, false);
        let (mut wanted, mut got) = (Vec::new(), Vec::new());
        let (mut at, mut way) = (0u64, false);
        let (mut said, mut made) = (0, 0);
        let mut gap = 60.0f64;
        for piece in 0..20_000 {
            let mut words = [0u16; 1000];
            let mut next = random(30) as f64;
            let rest = piece % 7 == 3 || (4000..4800).contains(&piece);
            if random(9) == 0 {
                gap = f64::from(4 + random(400));
            }
            let change = 1.0 + (f64::from(random(100)) - 50.0) / 5000.0;
            if random(5) == 0 {
                dir = !dir;
            }
            words
                .iter_mut()
                .for_each(|word| *word |= u16::from(dir) << 7);
            while !rest && next < 999.0 {
                words[next as usize] |= 1 << 6;
                let tick = clock + ((next as u64 * u64::from(speed)) >> 16);
                wanted.push((tick, dir));
                gap = (gap * change).clamp(3.0, 900.0);
                next += gap;
            }
            let mut hear = |say| match say {
                Say::Dir(to) => way = to,
                Say::From(from) => {
                    let on = from.wrapping_sub(clock as u32) as i32;
                    at = clock.wrapping_add_signed(i64::from(on));
                }
                Say::Steps {
                    mut interval,
                    count,
                    add,
                } => {
                    said += 1;
                    for _ in 0..count {
                        at += u64::from(interval);
                        interval = interval.wrapping_add_signed(i32::from(add));
                        got.push((at, way));
                        made += 1;
                    }
                }
            };
            let together = 1 + (piece / 5000) as u8;
            let time = (clock, speed);
            let read = match piece / 100 % 2 {
                0 => steps.read(&words, [1 << 6, 1 << 7], time, together, &mut hear),
                _ => {
                    let all = words.iter().enumerate();
                    let made = all.filter(|(_, word)| **word & 1 << 6 != 0);
                    let made = made.map(|(at, word)| (at, word & 1 << 7 != 0));
                    steps.read_made(made, words.len(), time, together, &mut hear)
                }
            };
            assert!(read.is_some());
            clock += (1000 * u64::from(speed)) >> 16;
        }
        // The last may still be held.
        assert!(wanted.len() - got.len() < 1000);
        for (i, (wanted, got)) in wanted.iter().zip(&got).enumerate() {
            assert_eq!(wanted.1, got.1, "step {i}");
            let early = wanted.0 as i64 - got.0 as i64;
            // Here the clock of each piece is rounded down.
            assert!(
                (-8..=3 * 65).contains(&early),
                "step {i} is {early} ticks early"
            );
        }
        assert!(made > 4 * said, "{made} steps in {said} words");
    }
}
