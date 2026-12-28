// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2025  Kevin O'Connor <kevin@koconnor.net>
//
// Sending until it has arrived, as Klipper's klippy/chelper/serialqueue.c does it
// (https://www.klipper3d.org), rewritten in Rust.

use crate::wire::{BLOCK, CONTENT, SYNC, block};

/// Bytes that may wait to be sent.
const WAITING: usize = 4096;
/// Blocks that may be on their way. Their numbers have four bits.
const FLYING: usize = 10;
/// How long to wait for a block to be confirmed before it is sent again, in microseconds,
/// at first and at most.
const AGAIN: (u32, u32) = (20_000, 160_000);

/// What has been sent and may have to be again.
#[derive(Clone, Copy)]
struct Flying {
    content: [u8; CONTENT],
    len: u8,
}

/// One way of the line to a board: what is said, in order, until the board has it.
pub struct Line {
    waiting: [u8; WAITING],
    from: usize,
    held: usize,
    flying: [Flying; FLYING],
    /// The number of the first that is not confirmed, and how many there are.
    first: u8,
    count: usize,
    /// How many of them have gone out, since the last time that it began again.
    out: usize,
    /// The one that is going out now.
    frame: [u8; BLOCK],
    frame_len: usize,
    frame_at: usize,
    /// It is to begin with what ends a block, as the board may have lost its place.
    resync: bool,
    /// The board has said which number it expects.
    known: bool,
    /// Bytes that the board has room for.
    window: usize,
    /// When it last went on, and how long it waits.
    moved: u64,
    patience: u32,
    /// Since when nothing has been confirmed that is on its way.
    stalled: Option<u64>,
    /// Up to which it has been sent more than once.
    repeated: usize,
    /// The number of the last empty one that came.
    empty: Option<u8>,
}

impl Line {
    /// Begins with this number. If the board expects the one after it, what it answers looks as
    /// if it had got the first. So whoever gets no other answer begins again with
    /// [`Self::number`], and what may not wait for that is said twice: the board gets one of
    /// them.
    pub fn new(first: u8) -> Self {
        Self {
            waiting: [0; WAITING],
            from: 0,
            held: 0,
            flying: [Flying {
                content: [0; CONTENT],
                len: 0,
            }; FLYING],
            first,
            count: 0,
            out: 0,
            frame: [0; BLOCK],
            frame_len: 0,
            frame_at: 0,
            resync: false,
            known: false,
            window: BLOCK,
            moved: 0,
            patience: AGAIN.0,
            stalled: None,
            repeated: 0,
            empty: None,
        }
    }

    /// The number of the next block that the board has not confirmed.
    pub fn number(&self) -> u8 {
        self.first
    }

    pub fn set_window(&mut self, window: usize) {
        self.window = window.max(BLOCK);
    }

    /// Says something. `false` if there is no room, which is a reason to give up: nothing may
    /// be left out.
    #[must_use]
    pub fn say(&mut self, text: &[u8]) -> bool {
        if self.held + text.len() + 1 > WAITING {
            return false;
        }
        for byte in core::iter::once(text.len() as u8).chain(text.iter().copied()) {
            self.waiting[(self.from + self.held) % WAITING] = byte;
            self.held += 1;
        }
        true
    }

    /// How many bytes there is room for.
    pub fn room(&self) -> usize {
        WAITING - self.held
    }

    /// Whether something that can wait may be said without holding up what cannot.
    pub fn is_free(&self) -> bool {
        self.held == 0 && self.count < 2
    }

    /// Whether nothing is left to be sent, though not all of it may have arrived.
    pub fn is_all_out(&self) -> bool {
        self.held == 0 && self.out == self.count && self.frame_at == self.frame_len
    }

    /// How long the board has not confirmed what it was told, in microseconds.
    pub fn stalled(&self, now: u64) -> u64 {
        self.stalled.map_or(0, |since| now.saturating_sub(since))
    }

    /// Puts what waits into a block, if the board has room for one.
    fn pack(&mut self, now: u64) -> bool {
        let used: usize = self.flying[..self.count]
            .iter()
            .map(|f| usize::from(f.len) + BLOCK - CONTENT)
            .sum();
        // Until it is known which number the board expects, one at a time.
        let most = if self.known { FLYING } else { 1 };
        if self.held == 0 || self.count >= most || (self.count > 0 && used + BLOCK > self.window) {
            return false;
        }
        let mut len = 0;
        while self.held > 0 {
            let next = usize::from(self.waiting[self.from]);
            if len + next > CONTENT {
                break;
            }
            for i in 0..next {
                self.flying[self.count].content[len + i] =
                    self.waiting[(self.from + 1 + i) % WAITING];
            }
            len += next;
            self.from = (self.from + 1 + next) % WAITING;
            self.held -= 1 + next;
            if !self.known {
                // What is said twice then goes in two blocks, see `new`.
                break;
            }
        }
        self.flying[self.count].len = len as u8;
        self.count += 1;
        if self.count == 1 {
            (self.moved, self.stalled) = (now, Some(now));
        }
        true
    }

    /// The next up to eight bytes, and whether they end a block that has not been sent before.
    pub fn next(&mut self, now: u64) -> Option<([u8; 8], usize, bool)> {
        if self.frame_at == self.frame_len {
            if self.out == self.count && !self.pack(now) {
                return None;
            }
            let flying = &self.flying[self.out];
            let number = self.first.wrapping_add(self.out as u8);
            let content = &flying.content[..usize::from(flying.len)];
            self.frame_len = block(number, content, &mut self.frame);
            self.frame_at = 0;
        }
        let mut out = [0; 8];
        let mut len = 0;
        if core::mem::take(&mut self.resync) {
            (out[0], len) = (SYNC, 1);
        }
        let count = (self.frame_len - self.frame_at).min(8 - len);
        out[len..len + count].copy_from_slice(&self.frame[self.frame_at..self.frame_at + count]);
        self.frame_at += count;
        let mut ends = false;
        if self.frame_at == self.frame_len {
            self.out += 1;
            ends = self.repeated < self.out;
            self.moved = now;
        }
        Some((out, len + count, ends))
    }

    fn again(&mut self, now: u64) {
        self.repeated = self.repeated.max(self.out);
        self.out = 0;
        (self.frame_at, self.frame_len) = (0, 0);
        self.resync = true;
        self.moved = now;
    }

    /// The board has sent a block with this number: the one that it expects next. An `empty`
    /// one says nothing else.
    pub fn heard(&mut self, now: u64, number: u8, empty: bool) {
        // One comes after every block that has arrived. Before it may have come what the block
        // was answered with, so only two of them in a row say that the board has got another
        // block than the one that it wants.
        let twice = empty && self.empty == Some(number & 15);
        if empty {
            self.empty = Some(number & 15);
        }
        let have = usize::from(number.wrapping_sub(self.first) & 15);
        if !self.known {
            self.known = true;
            if have > self.count || (have == 0 && self.count > 0) {
                // It counts from elsewhere.
                self.first = number;
                self.again(now);
                return;
            }
        }
        if have > self.count {
            // Old.
            return;
        }
        if have > 0 {
            self.flying.copy_within(have..self.count, 0);
            self.first = number;
            self.count -= have;
            self.repeated = self.repeated.saturating_sub(have);
            // What was going out again has arrived the first time.
            match self.out.checked_sub(have) {
                Some(out) => self.out = out,
                None => {
                    self.out = 0;
                    if self.frame_at < self.frame_len {
                        (self.frame_at, self.frame_len) = (0, 0);
                        self.resync = true;
                    }
                }
            }
            (self.moved, self.patience) = (now, AGAIN.0);
            self.stalled = (self.count > 0).then_some(now);
        } else if twice && self.out > 0 && self.repeated < self.out {
            // It wants that one, and has got another.
            self.again(now);
        }
    }

    /// Sends again what has not arrived for too long.
    pub fn tend(&mut self, now: u64) {
        let all_out = self.out == self.count && self.frame_at == self.frame_len;
        if self.count > 0 && all_out && now.saturating_sub(self.moved) > u64::from(self.patience) {
            self.patience = (2 * self.patience).min(AGAIN.1);
            self.again(now);
        }
    }
}
